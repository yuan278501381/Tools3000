#include "capture/core/CaptureBindings.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "core/i18n/UiI18n.h"
#include "core/accessibility/OverlayAnnouncement.h"
#include "core/accessibility/OverlayUiaProvider.h"
#include "capture/core/ShortcutHintStyle.h"
#include "capture/core/CaptureHudPalette.h"
#include "capture/core/CaptureRegionHistory.h"
#include "capture/core/CaptureActionShortcutsConfig.h"
#include "capture/core/CaptureState.h"
#include "capture/core/FloatingGlassBar.h"

#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <tuple>

#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dwrite.lib")

namespace tools3000::capture {

namespace {
constexpr const wchar_t* WindowClass = L"Tools3000_ShortcutHintOverlay";
constexpr UINT_PTR kWatchdogTimerId = 1;
constexpr UINT_PTR kAnimTimerId = 2;
constexpr UINT kAnimIntervalMs = 16;

// Compact 默认单行黑曜石胶囊度量（统一引用 ShortcutHintStyle SSOT，96-DPI 逻辑高 42px）
constexpr float kCompactKeyFont = ShortcutHintStyle::CompactKeyFont;
constexpr float kCompactLabelFont = ShortcutHintStyle::CompactLabelFont;
constexpr float kCompactKeyHeight = ShortcutHintStyle::CompactKeyHeight;
constexpr float kCompactKeyMinWidth = ShortcutHintStyle::CompactKeyMinWidth;
constexpr float kCompactKeyPadX = ShortcutHintStyle::CompactKeyPadX;
constexpr float kCompactKeyCornerRadius = ShortcutHintStyle::CompactKeyCornerRadius;
constexpr float kCompactPadX = ShortcutHintStyle::CompactPadX;
constexpr float kCompactPadY = ShortcutHintStyle::CompactPadY;
constexpr float kCompactCornerRadius = ShortcutHintStyle::CompactCornerRadius;
constexpr float kCompactLabelGap = ShortcutHintStyle::CompactLabelGap;
constexpr float kCompactItemGap = ShortcutHintStyle::CompactItemGap;
constexpr float kCompactDotRadius = ShortcutHintStyle::CompactDotRadius;
constexpr float kCompactToggleGap = ShortcutHintStyle::CompactToggleGap;
constexpr float kCompactChipPadX = ShortcutHintStyle::CompactChipPadX;
constexpr float kCompactChipHeight = ShortcutHintStyle::CompactChipHeight;
constexpr float kCompactChipCornerRadius = ShortcutHintStyle::CompactChipCornerRadius;
constexpr float kCompactShadowPadding = ShortcutHintStyle::CompactShadowPadding;

// Expanded 展开态底部「? 收起为极简条」页脚度量
constexpr float kExpandedFooterGap = 10.0f;
constexpr float kExpandedFooterHeight = 24.0f;

bool useChineseLabels() {
    return tools3000::core::isUiLanguageChinese();
}

std::wstring configuredShortcut(const char* name, const wchar_t* fallback) {
    for (const auto& entry : tools3000::core::HotkeyManager::instance().getAllHotkeys()) {
        if (entry.name == name) {
            const auto text = entry.def.toString();
            return text.empty() ? std::wstring{} : tools3000::core::WinUtils::utf8ToWstring(text);
        }
    }
    return fallback;
}

bool highContrastEnabled() {
    HIGHCONTRASTW highContrast{sizeof(highContrast)};
    return SystemParametersInfoW(
               SPI_GETHIGHCONTRAST, sizeof(highContrast), &highContrast, 0) &&
           (highContrast.dwFlags & HCF_HIGHCONTRASTON) != 0;
}

D2D1_COLOR_F systemColor(int colorIndex, float alpha = 1.0f) {
    const COLORREF color = GetSysColor(colorIndex);
    return D2D1::ColorF(
        GetRValue(color) / 255.0f,
        GetGValue(color) / 255.0f,
        GetBValue(color) / 255.0f,
        alpha);
}
}  // namespace

ShortcutHintOverlay& ShortcutHintOverlay::instance() {
    static ShortcutHintOverlay overlay;
    return overlay;
}

bool ShortcutHintOverlay::hasExplicitCheckerFor(ShortcutHintContext context) const noexcept {
    if (context == ShortcutHintContext::Recording ||
        context == ShortcutHintContext::RecordingPaused) {
        return m_recordingActiveChecker.load(std::memory_order_acquire) != nullptr ||
               m_ownerActiveChecker != nullptr;
    }
    return m_ownerActiveChecker != nullptr;
}

bool ShortcutHintOverlay::checkOwnerActive(ShortcutHintContext context) const {
    if (context == ShortcutHintContext::Recording ||
        context == ShortcutHintContext::RecordingPaused) {
        if (const auto recChecker = m_recordingActiveChecker.load(std::memory_order_acquire)) {
            return recChecker();
        }
    }
    if (m_ownerActiveChecker) {
        return m_ownerActiveChecker(context);
    }
    switch (context) {
        case ShortcutHintContext::CaptureSelecting:
        case ShortcutHintContext::CaptureDragging:
        case ShortcutHintContext::CaptureSelected:
        case ShortcutHintContext::CaptureMarking:
        case ShortcutHintContext::CaptureMarkingNumber:
        case ShortcutHintContext::CaptureEditingText:
        case ShortcutHintContext::RecordSelecting: {
            HWND captureHwnd = FindWindowW(L"Tools3000_CaptureOverlay", nullptr);
            return captureHwnd != nullptr && IsWindowVisible(captureHwnd) != FALSE;
        }
        case ShortcutHintContext::ScrollCapture: {
            HWND scrollHwnd = FindWindowW(L"Tools3000_ScrollCaptureOverlay", nullptr);
            return scrollHwnd != nullptr && IsWindowVisible(scrollHwnd) != FALSE;
        }
        case ShortcutHintContext::Recording:
        case ShortcutHintContext::RecordingPaused: {
            HWND recHwnd = FindWindowW(L"Tools3000_RecordingIndicator", nullptr);
            return recHwnd != nullptr && IsWindowVisible(recHwnd) != FALSE;
        }
        default:
            return false;
    }
}

bool ShortcutHintOverlay::isVisible() const {
    return m_hasContext && m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd);
}

RECT ShortcutHintOverlay::getBounds() const {
    if (!isVisible()) return {};
    if (m_width > 0 && m_height > 0) {
        return RECT{m_targetPos.x, m_targetPos.y, m_targetPos.x + m_width, m_targetPos.y + m_height};
    }
    RECT r{};
    GetWindowRect(m_hwnd, &r);
    return r;
}

RECT ShortcutHintOverlay::getAnimatedWindowBounds() const {
    if (!isVisible()) return {};
    RECT r{};
    GetWindowRect(m_hwnd, &r);
    return r;
}

void ShortcutHintOverlay::stepAnimationForTest(float dtSeconds) {
    if (!isVisible() || !m_animating) return;
    advanceAnimation(dtSeconds);
}

std::wstring ShortcutHintOverlay::headerTitleFor(ShortcutHintContext context) const {
    const bool zh = useChineseLabels();
    switch (context) {
        case ShortcutHintContext::CaptureSelecting:
            return tools3000::core::trWCstrFor(zh, L"智能寻窗与像素取色", L"Window Snap & Pixel Color");
        case ShortcutHintContext::CaptureDragging:
            return tools3000::core::trWCstrFor(zh, L"拖拽框选区域", L"Drag Region Selection");
        case ShortcutHintContext::CaptureSelected:
            return tools3000::core::trWCstrFor(zh, L"选区微调与快捷标注", L"Selection & Quick Markup");
        case ShortcutHintContext::CaptureMarking:
            return tools3000::core::trWCstrFor(zh, L"图形绘制与几何约束", L"Drawing & Snap Modifiers");
        case ShortcutHintContext::CaptureMarkingNumber:
            return tools3000::core::trWCstrFor(zh, L"序号标记与引线模式", L"Step Badge & Leader Arrow");
        case ShortcutHintContext::CaptureEditingText:
            return tools3000::core::trWCstrFor(zh, L"富文本原地编辑", L"Rich Text In-Place Editing");
        case ShortcutHintContext::RecordSelecting:
            return tools3000::core::trWCstrFor(zh, L"区域录屏取景", L"Screen Recording Region");
        case ShortcutHintContext::ScrollCapture:
            return tools3000::core::trWCstrFor(zh, L"智能滚动长截图", L"Scrolling Long Capture");
        case ShortcutHintContext::Recording:
            return tools3000::core::trWCstrFor(zh, L"屏幕录制进行中", L"Recording Active");
        case ShortcutHintContext::RecordingPaused:
            return tools3000::core::trWCstrFor(zh, L"屏幕录制已暂停", L"Recording Paused");
    }
    return tools3000::core::trWCstrFor(zh, L"快捷键指引", L"Shortcuts");
}

std::wstring configuredRegionHistoryHintPair() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const int limit = cfg.get<int>(
        "/capture/regionHistoryLimit",
        static_cast<int>(CaptureRegionHistory::kDefaultMaxEntries));
    if (limit <= 0 && !CaptureRegionHistory::instance().hasHistory()) {
        return {};
    }
    const std::string keyName = cfg.get<std::string>("/capture/regionHistoryKey", "R");
    return CaptureRegionHistory::formatCycleHintPair(keyName);
}

std::vector<ShortcutHintItem>
ShortcutHintOverlay::itemsFor(ShortcutHintContext context) const {
    const bool zh = useChineseLabels();
    const std::wstring regionHintKey = configuredRegionHistoryHintPair();
    auto insertRegionHintAfter = [&](std::vector<ShortcutHintItem>& items, size_t pos) {
        if (regionHintKey.empty()) return;
        const size_t idx = (std::min)(pos, items.size());
        items.insert(
            items.begin() + static_cast<std::ptrdiff_t>(idx),
            ShortcutHintItem{
                regionHintKey,
                tools3000::core::trWCstrFor(zh, L"复用历史截图区域", L"Reuse recent capture region")});
    };
    switch (context) {
        case ShortcutHintContext::CaptureSelecting: {
            std::vector<ShortcutHintItem> items = zh
                ? std::vector<ShortcutHintItem>{
                      {L"拖拽", L"框选区域"},
                      {L"单击", L"智能选窗"},
                      {L"Tab / 滚轮", L"切换窗口层级"},
                      {L"WASD", L"1px 像素微调"},
                      {L"C", L"复制色值 (C / K)"},
                      {L"Shift", L"单按切换色制"},
                      {L"Space", L"按住平移"},
                      {L"Ctrl+A / Esc", L"全屏 / 退出"}}
                : std::vector<ShortcutHintItem>{
                      {L"Drag", L"Select area"},
                      {L"Click", L"Auto window"},
                      {L"Tab / Wheel", L"Window hierarchy"},
                      {L"WASD", L"1px cursor nudge"},
                      {L"C", L"Copy color (C / K)"},
                      {L"Shift", L"Tap to cycle format"},
                      {L"Space", L"Hold to pan"},
                      {L"Ctrl+A / Esc", L"Full screen / Exit"}};
            insertRegionHintAfter(items, 3);
            return items;
        }
        case ShortcutHintContext::CaptureDragging:
            return zh
                ? std::vector<ShortcutHintItem>{{L"W/A/S/D", L"移动鼠标光标"}, {L"Shift / Tab", L"切换吸附 / 辅助微调"},
                                                {L"Space", L"按住平移选区"}, {L"Esc", L"取消"}}
                : std::vector<ShortcutHintItem>{{L"W/A/S/D", L"Move cursor"}, {L"Shift / Tab", L"Toggle snap / nudge"},
                                                {L"Space", L"Hold to pan"}, {L"Esc", L"Cancel"}};
        case ShortcutHintContext::CaptureSelected: {
            auto& cfg = tools3000::core::ConfigManager::instance();
            CaptureOptions cfgOpts{};
            cfgOpts.copyToClipboard = cfg.get<bool>("/capture/copyToClipboard", true);
            cfgOpts.saveToFile = cfg.get<bool>("/capture/saveToFile", true);
            const auto confirmDecision = resolveCaptureDeliveryDecision(
                cfgOpts, CaptureCompletion{CaptureCompletionAction::Default});
            const std::wstring enterActionLabel =
                (confirmDecision.shouldCopyToClipboard && confirmDecision.shouldSaveAutomatically)
                    ? tools3000::core::trWCstrFor(zh, L"复制并保存", L"Copy & save")
                    : (confirmDecision.shouldSaveAutomatically && !confirmDecision.shouldCopyToClipboard)
                        ? tools3000::core::trWCstrFor(zh, L"保存并完成", L"Save & finish")
                        : confirmDecision.shouldCopyToClipboard
                            ? tools3000::core::trWCstrFor(zh, L"完成并复制", L"Copy & finish")
                            : tools3000::core::trWCstrFor(zh, L"完成", L"Done");
            const auto actionShortcuts = loadCaptureActionShortcutsFromConfig();
            std::vector<ShortcutHintItem> items;
            items.reserve(14);
            if (auto key = bindings::label("confirm",zh); !key.empty()) items.push_back({key, enterActionLabel});
            items.push_back(zh ? ShortcutHintItem{L"Ctrl+框外拖动", L"多区拼图"}
                               : ShortcutHintItem{L"Ctrl+Drag outside", L"Collage"});
            if (const auto kOcr = actionShortcuts.ocr.toDisplayWString(zh); !kOcr.empty()) {
                items.push_back({kOcr, tools3000::core::trWCstrFor(zh, L"提取文字 (OCR)", L"Extract text (OCR)")});
            }
            if (const auto kTr = actionShortcuts.translate.toDisplayWString(zh); !kTr.empty()) {
                items.push_back({kTr, tools3000::core::trWCstrFor(zh, L"原位翻译", L"Translate in-place")});
            }
            if (const auto kQr = actionShortcuts.qrCode.toDisplayWString(zh); !kQr.empty()) {
                items.push_back({kQr, tools3000::core::trWCstrFor(zh, L"识别二维码", L"Scan QR code")});
            }
            if (const auto kPin = actionShortcuts.pin.toDisplayWString(zh); !kPin.empty()) {
                items.push_back({kPin, tools3000::core::trWCstrFor(zh, L"贴图置顶", L"Pin to screen")});
            }
            if (const auto kScroll = actionShortcuts.scrollCapture.toDisplayWString(zh); !kScroll.empty()) {
                items.push_back({kScroll, tools3000::core::trWCstrFor(zh, L"开始长截图", L"Scrolling capture")});
            }
            for (auto id : {"save","quick","copy","record"}) {
                if (auto key = bindings::label(id,zh); !key.empty())
                    items.push_back({key,bindings::command(id)->title(zh)});
            }
            std::wstring tools, labels;
            for (auto id : {"ellipse","arrow","text","number"}) {
                if (auto key = bindings::label(id,zh); !key.empty()) {
                    if (!tools.empty()) { tools+=L" / "; labels+=L"/"; }
                    tools+=key;
                    labels+=bindings::command(id)->title(zh);
                }
            }
            if (zh) {
                items.push_back({L"WASD", L"1px 微调移动"});
                items.push_back({L"Shift+WASD", L"尺寸微调"});
                items.push_back({L"[ / ]", L"圆角调节"});
                items.push_back({L"C / K", L"吸取像素色"});
                if (!tools.empty()) items.push_back({tools,labels});
                items.push_back({L"右键 / Esc", L"重选 / 退出"});
            } else {
                items.push_back({L"WASD", L"1px nudge"});
                items.push_back({L"Shift+WASD", L"Resize"});
                items.push_back({L"[ / ]", L"Corner radius"});
                items.push_back({L"C / K", L"Pick pixel color"});
                if (!tools.empty()) items.push_back({tools,labels});
                items.push_back({L"R-Click / Esc", L"Reselect / Exit"});
            }
            insertRegionHintAfter(items, 5);
            return items;
        }
        case ShortcutHintContext::CaptureMarking:
            return zh
                ? std::vector<ShortcutHintItem>{
                      {L"滚轮 / + -", L"调节笔触粗细"},
                      {L"Shift", L"约束正圆 / 45°"},
                      {L"1 ~ 7", L"切换预设画笔色"},
                      {bindings::label("undo",zh) + L" / " + bindings::label("redo",zh), L"撤销 / 重做"},
                      {L"Delete", L"删除选中标注"},
                      {L"Esc", L"退出当前工具"}}
                : std::vector<ShortcutHintItem>{
                      {L"Wheel / + -", L"Stroke width"},
                      {L"Shift", L"Snap 0°/45°/90°"},
                      {L"1 ~ 7", L"Preset colors"},
                      {bindings::label("undo",zh) + L" / " + bindings::label("redo",zh), L"Undo / Redo"},
                      {L"Delete", L"Delete element"},
                      {L"Esc", L"Exit current tool"}};
        case ShortcutHintContext::CaptureMarkingNumber:
            return zh
                ? std::vector<ShortcutHintItem>{
                      {L"单击", L"放置序号徽章"},
                      {L"按住拖拽", L"引出指示箭头"},
                      {L"[ / ]", L"递减 / 递增序号"},
                      {L"+ / -", L"缩放序号尺寸"},
                      {bindings::label("undo",zh), L"撤销上一步"},
                      {L"Esc", L"退出序号模式"}}
                : std::vector<ShortcutHintItem>{
                      {L"Click", L"Place badge"},
                      {L"Drag", L"Leader arrow"},
                      {L"[ / ]", L"Number - / +"},
                      {L"+ / -", L"Scale badge"},
                      {bindings::label("undo",zh), L"Undo"},
                      {L"Esc", L"Exit step mode"}};
        case ShortcutHintContext::CaptureEditingText:
            return zh
                ? std::vector<ShortcutHintItem>{
                      {L"Enter", L"插入换行"},
                      {L"Ctrl+Enter", L"完成文本编辑"},
                      {L"Ctrl+A / 拖拽", L"选中文本片段"},
                      {L"Ctrl+C / V", L"复制 / 粘贴"},
                      {L"Esc", L"退出编辑"}}
                : std::vector<ShortcutHintItem>{
                      {L"Enter", L"Insert newline"},
                      {L"Ctrl+Enter", L"Finish editing"},
                      {L"Ctrl+A / Drag", L"Select text"},
                      {L"Ctrl+C / V", L"Copy / Paste"},
                      {L"Esc", L"Exit editing"}};
        case ShortcutHintContext::RecordSelecting: {
            std::vector<ShortcutHintItem> items = zh
                ? std::vector<ShortcutHintItem>{
                      {L"拖拽", L"框选录制区域"},
                      {L"Tab / 滚轮", L"切换窗口层级"},
                      {L"WASD", L"1px 像素微调"},
                      {L"Space", L"按住平移"},
                      {L"Ctrl+A", L"全屏录制区域"},
                      {L"Enter", L"确认录制区域"},
                      {L"Shift+1~5", L"锁定宽高比例"},
                      {L"右键 / Esc", L"重选 / 退出"}}
                : std::vector<ShortcutHintItem>{
                      {L"Drag", L"Select area"},
                      {L"Tab / Wheel", L"Window hierarchy"},
                      {L"WASD", L"1px nudge"},
                      {L"Space", L"Hold to pan"},
                      {L"Ctrl+A", L"Full screen"},
                      {L"Enter", L"Confirm area"},
                      {L"Shift+1~5", L"Aspect ratio"},
                      {L"R-Click / Esc", L"Reselect / Exit"}};
            insertRegionHintAfter(items, 2);
            return items;
        }
        case ShortcutHintContext::ScrollCapture: {
            const auto pinSc = bindings::get("long.pin");
            const auto kPin = pinSc.isMouseButton() ? std::wstring{} : pinSc.toDisplayWString(zh);
            std::vector<ShortcutHintItem> items;
            items.reserve(6);
            if (auto key=bindings::label("long.pause",zh); !key.empty()) items.push_back({key, tools3000::core::trWCstrFor(zh, L"暂停自动滚动", L"Pause auto-scroll")});
            items.push_back({L"↑↓←→", tools3000::core::trWCstrFor(zh, L"方向键平移抓帧", L"Arrow keys pan & capture")});
            if (!kPin.empty()) {
                items.push_back({kPin, tools3000::core::trWCstrFor(zh, L"完成并贴图", L"Finish and pin")});
            }
            if (auto key=bindings::label("long.save",zh); !key.empty()) items.push_back({key, tools3000::core::trWCstrFor(zh, L"完成并另存为", L"Finish and save as")});
            if (auto key=bindings::label("long.copy",zh); !key.empty()) items.push_back({key, tools3000::core::trWCstrFor(zh, L"完成并复制", L"Finish and copy")});
            if (auto key=bindings::label("long.done",zh); !key.empty()) items.push_back({key, tools3000::core::trWCstrFor(zh, L"完成长截图", L"Finish capture")});
            items.push_back({L"Esc", tools3000::core::trWCstrFor(zh, L"取消", L"Cancel")});
            return items;
        }
        case ShortcutHintContext::Recording:
        case ShortcutHintContext::RecordingPaused: {
            std::vector<ShortcutHintItem> items;
            if (const auto pause = configuredShortcut("Record Pause", L"Ctrl+Shift+P"); !pause.empty()) {
                items.push_back({pause, zh
                    ? (context == ShortcutHintContext::RecordingPaused ? L"继续录制" : L"暂停录制")
                    : (context == ShortcutHintContext::RecordingPaused ? L"Resume" : L"Pause")});
            }
            if (const auto stop = configuredShortcut("Record", L"Alt+Shift+R"); !stop.empty()) {
                items.push_back({stop, tools3000::core::trWCstrFor(zh, L"停止并保存", L"Stop and save")});
            }
            if (const auto mute = configuredShortcut("Mute Microphone", L""); !mute.empty()) {
                items.push_back({mute, tools3000::core::trWCstrFor(zh, L"麦克风静音", L"Mute microphone")});
            }
            return items;
        }
    }
    return {};
}

bool ShortcutHintOverlay::contextSupportsExpand(ShortcutHintContext context) const {
    return context != ShortcutHintContext::Recording &&
           context != ShortcutHintContext::RecordingPaused;
}

std::vector<ShortcutHintItem>
ShortcutHintOverlay::compactItemsFor(ShortcutHintContext context) const {
    const bool zh = useChineseLabels();
    switch (context) {
        case ShortcutHintContext::CaptureSelecting:
            return {
                {tools3000::core::trWCstrFor(zh, L"拖拽", L"Drag"),
                 tools3000::core::trWCstrFor(zh, L"框选", L"Select")},
                {tools3000::core::trWCstrFor(zh, L"单击", L"Click"),
                 tools3000::core::trWCstrFor(zh, L"选窗口", L"Window")},
                {L"C",
                 tools3000::core::trWCstrFor(zh, L"取色", L"Color")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"退出", L"Exit")},
            };
        case ShortcutHintContext::CaptureDragging:
            return {
                {L"WASD",
                 tools3000::core::trWCstrFor(zh, L"微调", L"Nudge")},
                {L"Shift",
                 tools3000::core::trWCstrFor(zh, L"对齐", L"Snap")},
                {L"Space",
                 tools3000::core::trWCstrFor(zh, L"平移", L"Pan")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"取消", L"Cancel")},
            };
        case ShortcutHintContext::CaptureSelected: {
            auto& cfg = tools3000::core::ConfigManager::instance();
            CaptureOptions cfgOpts{};
            cfgOpts.copyToClipboard = cfg.get<bool>("/capture/copyToClipboard", true);
            cfgOpts.saveToFile = cfg.get<bool>("/capture/saveToFile", true);
            const auto confirmDecision = resolveCaptureDeliveryDecision(
                cfgOpts, CaptureCompletion{CaptureCompletionAction::Default});
            const std::wstring enterActionLabel =
                (confirmDecision.shouldCopyToClipboard && confirmDecision.shouldSaveAutomatically)
                    ? tools3000::core::trWCstrFor(zh, L"复制并保存", L"Copy & save")
                    : (confirmDecision.shouldSaveAutomatically && !confirmDecision.shouldCopyToClipboard)
                        ? tools3000::core::trWCstrFor(zh, L"保存并完成", L"Save & finish")
                        : confirmDecision.shouldCopyToClipboard
                            ? tools3000::core::trWCstrFor(zh, L"完成并复制", L"Copy & finish")
                            : tools3000::core::trWCstrFor(zh, L"完成", L"Done");
            std::vector<ShortcutHintItem> items;
            items.reserve(5);
            if (auto key = bindings::label("confirm",zh); !key.empty()) items.push_back({key, enterActionLabel});
            items.push_back({L"WASD", tools3000::core::trWCstrFor(zh, L"1px 微调", L"1px nudge")});
            items.push_back({tools3000::core::trWCstrFor(zh, L"Ctrl+框外拖", L"Ctrl+Drag"),
                             tools3000::core::trWCstrFor(zh, L"拼图", L"Collage")});
            items.push_back({L"[ / ]", tools3000::core::trWCstrFor(zh, L"圆角", L"Radius")});
            items.push_back({L"Esc", tools3000::core::trWCstrFor(zh, L"退出", L"Exit")});
            return items;
        }
        case ShortcutHintContext::CaptureMarking:
            return {
                {tools3000::core::trWCstrFor(zh, L"滚轮", L"Wheel"),
                 tools3000::core::trWCstrFor(zh, L"粗细", L"Size")},
                {L"Shift",
                 tools3000::core::trWCstrFor(zh, L"正圆/45°", L"Snap 45°")},
                {bindings::label("undo",zh),
                 tools3000::core::trWCstrFor(zh, L"撤销", L"Undo")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"退出工具", L"Exit tool")},
            };
        case ShortcutHintContext::CaptureMarkingNumber:
            return {
                {tools3000::core::trWCstrFor(zh, L"单击", L"Click"),
                 tools3000::core::trWCstrFor(zh, L"序号", L"Badge")},
                {tools3000::core::trWCstrFor(zh, L"拖拽", L"Drag"),
                 tools3000::core::trWCstrFor(zh, L"引线", L"Leader")},
                {L"[ / ]",
                 tools3000::core::trWCstrFor(zh, L"增减", L"- / +")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"退出", L"Exit")},
            };
        case ShortcutHintContext::CaptureEditingText:
            return {
                {L"Enter",
                 tools3000::core::trWCstrFor(zh, L"换行", L"Newline")},
                {L"Ctrl+Enter",
                 tools3000::core::trWCstrFor(zh, L"完成", L"Done")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"退出", L"Exit")},
            };
        case ShortcutHintContext::RecordSelecting:
            return {
                {tools3000::core::trWCstrFor(zh, L"拖拽", L"Drag"),
                 tools3000::core::trWCstrFor(zh, L"框选", L"Select")},
                {L"Space",
                 tools3000::core::trWCstrFor(zh, L"平移", L"Pan")},
                {L"Enter",
                 tools3000::core::trWCstrFor(zh, L"确认", L"Confirm")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"退出", L"Exit")},
            };
        case ShortcutHintContext::ScrollCapture:
            return {
                {L"Space",
                 tools3000::core::trWCstrFor(zh, L"暂停", L"Pause")},
                {L"↑↓←→",
                 tools3000::core::trWCstrFor(zh, L"平移抓帧", L"Pan")},
                {L"Enter",
                 tools3000::core::trWCstrFor(zh, L"完成", L"Done")},
                {L"Esc",
                 tools3000::core::trWCstrFor(zh, L"取消", L"Cancel")},
            };
        case ShortcutHintContext::Recording:
        case ShortcutHintContext::RecordingPaused:
            return itemsFor(context);
    }
    return {};
}

std::vector<ShortcutHintItem>
ShortcutHintOverlay::getVisibleItemsForContext(ShortcutHintContext context, bool expanded) const {
    return expanded ? itemsFor(context) : compactItemsFor(context);
}

bool ShortcutHintOverlay::createWindow() {
    if (!GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(&ShortcutHintOverlay::wndProc), &m_module)) {
        return false;
    }
    WNDCLASSEXW windowClass{sizeof(windowClass)};
    windowClass.lpfnWndProc = wndProc;
    windowClass.hInstance = m_module;
    windowClass.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    windowClass.lpszClassName = WindowClass;
    if (!RegisterClassExW(&windowClass) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
        m_module = nullptr;
        return false;
    }

    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        WindowClass, L"", WS_POPUP, 0, 0, 1, 1,
        nullptr, nullptr, windowClass.hInstance, this);
    if (!m_hwnd) return false;
    // 零隐私防截策略 (Zero WDA_EXCLUDEFROMCAPTURE)：保证快捷键指引 HUD 能够被 Windows 截图管线正常截取
    SetWindowDisplayAffinity(m_hwnd, WDA_NONE);
    return true;
}

bool ShortcutHintOverlay::createResources(float scale) {
    if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.ReleaseAndGetAddressOf()))) return false;
    if (FAILED(DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.ReleaseAndGetAddressOf())))) return false;

    const auto properties = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);
    if (FAILED(m_d2dFactory->CreateDCRenderTarget(
            &properties, m_renderTarget.ReleaseAndGetAddressOf()))) return false;
    m_renderTarget->SetDpi(96.0f, 96.0f);

    const float keySize = ShortcutHintStyle::BaseKeyFont * scale;
    const float labelSize = ShortcutHintStyle::BaseLabelFont * scale;
    const float compactKeySize = kCompactKeyFont * scale;
    const float compactLabelSize = kCompactLabelFont * scale;
    const float headerSize = ShortcutHintStyle::BaseHeaderFont * scale;
    const float badgeSize = ShortcutHintStyle::BaseBadgeFont * scale;
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, keySize, localeName, m_keyFormat.ReleaseAndGetAddressOf()))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, labelSize, localeName, m_labelFormat.ReleaseAndGetAddressOf()))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, compactKeySize, localeName, m_compactKeyFormat.ReleaseAndGetAddressOf()))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, compactLabelSize, localeName, m_compactLabelFormat.ReleaseAndGetAddressOf()))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, headerSize, localeName, m_headerFormat.ReleaseAndGetAddressOf()))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, badgeSize, localeName, m_badgeFormat.ReleaseAndGetAddressOf()))) return false;

    m_keyFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_keyFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_keyFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

    m_labelFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_labelFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_labelFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_labelFormat.Get());

    m_compactKeyFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_compactKeyFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_compactKeyFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

    m_compactLabelFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_compactLabelFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_compactLabelFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_compactLabelFormat.Get());

    m_headerFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_headerFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_headerFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_headerFormat.Get());

    m_badgeFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_badgeFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_badgeFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_badgeFormat.Get());

    if (highContrastEnabled()) {
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOW), &m_panelBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_outerBorderBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_borderBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_HIGHLIGHT), &m_keyBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_keyBevelBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_keyBorderBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_HIGHLIGHTTEXT), &m_keyTextBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_labelBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_dividerBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOW), &m_toggleChipBgBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_toggleChipBorderBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_toggleChipTextBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_headerBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_HIGHLIGHT), &m_accentBrush);
        m_renderTarget->CreateSolidColorBrush(systemColor(COLOR_WINDOWTEXT), &m_sheenBrush);
    } else {
        // Obsidian Ink 高定黑曜石视觉体系 (CleanShot X / Raycast / macOS 原生 HUD 标杆)：
        // 无论桌面浅色还是深色，恒定采用纯粹曜石黑底板 (#0B0D11 @ 0.90) + 双层微光刃口边 +
        // 深炭黑微凸键帽 (#1E222A) + 高级亮白字 (#FFFFFF / #F8FAFC)，彻底摒弃发灰发脏观感。
        const auto pal = FloatingGlassBar::resolveHudPalette();
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutPanelBg, &m_panelBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutPanelOuterBorder, &m_outerBorderBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutPanelBorder, &m_borderBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutKeyBg, &m_keyBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutKeyBevel, &m_keyBevelBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutKeyBorder, &m_keyBorderBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutKeyText, &m_keyTextBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutLabelText, &m_labelBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutDivider, &m_dividerBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutToggleChipBg, &m_toggleChipBgBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutToggleChipBorder, &m_toggleChipBorderBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutToggleChipText, &m_toggleChipTextBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutHeaderText, &m_headerBrush);
        m_renderTarget->CreateSolidColorBrush(pal.accent, &m_accentBrush);
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kShortcutPanelBorder, &m_sheenBrush);
    }
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f), &m_scratchBrush);
    return m_panelBrush && m_keyBrush && m_keyBorderBrush && m_keyTextBrush && m_labelBrush &&
           m_headerBrush && m_compactKeyFormat && m_compactLabelFormat;
}

float ShortcutHintOverlay::measureText(const std::wstring& text, IDWriteTextFormat* format) const {
    if (!m_dwriteFactory || !format || text.empty()) return 0.0f;
    const float safeScale = (std::max)(1.0f, m_scale);
    Microsoft::WRL::ComPtr<IDWriteTextLayout> textLayout;
    if (FAILED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), format,
            4096.0f * safeScale, 256.0f * safeScale, &textLayout))) return 0.0f;
    DWRITE_TEXT_METRICS metrics{};
    return SUCCEEDED(textLayout->GetMetrics(&metrics)) ? std::ceil(metrics.widthIncludingTrailingWhitespace) : 0.0f;
}

bool ShortcutHintOverlay::layout(ShortcutHintContext context,
                                 const std::vector<ShortcutHintItem>& items,
                                 int workWidth, float scale, int& width, int& height) {
    if (isExpanded()) {
        return layoutExpanded(context, items, workWidth, scale, width, height);
    }
    return layoutCompact(context, items, workWidth, scale, width, height);
}

bool ShortcutHintOverlay::layoutCompact(ShortcutHintContext context,
                                        const std::vector<ShortcutHintItem>& items,
                                        int workWidth, float scale, int& width, int& height) {
    m_items.clear();
    m_compactDotXs.clear();
    m_compactLayout = true;
    m_twoColumnLayout = false;
    m_columnDividerX = 0.0f;
    m_headerDividerY = 0.0f;
    m_footerDividerY = 0.0f;
    m_hasToggleBadge = false;
    m_toggleItem = {};
    m_toggleChipRect = {};
    m_toggleDividerX = 0.0f;
    if (items.empty()) return false;

    const float padX = kCompactPadX * scale;
    const float padY = kCompactPadY * scale;
    const float keyPadX = kCompactKeyPadX * scale;
    const float keyMinW = kCompactKeyMinWidth * scale;
    const float keyH = kCompactKeyHeight * scale;
    const float labelGap = kCompactLabelGap * scale;
    const float itemGap = kCompactItemGap * scale;
    const float toggleGap = kCompactToggleGap * scale;
    const float chipPadX = kCompactChipPadX * scale;
    const float chipH = kCompactChipHeight * scale;
    const float shadowPad = kCompactShadowPadding * scale;
    const float screenMargin = ShortcutHintStyle::BaseScreenMargin * scale;

    m_headerTitle = headerTitleFor(context);
    m_headerBadge.clear();

    IDWriteTextFormat* keyFmt = m_compactKeyFormat ? m_compactKeyFormat.Get() : m_keyFormat.Get();
    IDWriteTextFormat* labelFmt = m_compactLabelFormat ? m_compactLabelFormat.Get() : m_labelFormat.Get();

    struct CompactMetric {
        ShortcutHintItem item;
        float keyW = 0.0f;
        float labelW = 0.0f;
        float totalW = 0.0f;
    };

    std::vector<CompactMetric> metrics;
    metrics.reserve(items.size());
    for (const auto& it : items) {
        const float kw = (std::max)(keyMinW, measureText(it.key, keyFmt) + keyPadX * 2.0f);
        const float lw = measureText(it.label, labelFmt);
        metrics.push_back({it, kw, lw, kw + labelGap + lw});
    }

    const bool zh = useChineseLabels();
    const bool showToggleChip = contextSupportsExpand(context);
    ShortcutHintItem toggleHint{
        L"?",
        tools3000::core::trWCstrFor(zh, L"全部快捷键", L"All shortcuts")
    };
    float toggleKeyW = 0.0f;
    float toggleLabelW = 0.0f;
    float toggleChipW = 0.0f;
    float toggleExtraW = 0.0f;
    auto recomputeToggleMetrics = [&]() {
        if (!showToggleChip) {
            toggleKeyW = toggleLabelW = toggleChipW = toggleExtraW = 0.0f;
            return;
        }
        toggleKeyW = (std::max)(18.0f * scale, measureText(toggleHint.key, keyFmt) + 5.0f * scale * 2.0f);
        toggleLabelW = measureText(toggleHint.label, labelFmt);
        toggleChipW = chipPadX + toggleKeyW + (5.0f * scale) + toggleLabelW + chipPadX;
        toggleExtraW = toggleGap + (1.0f * scale) + toggleGap + toggleChipW;
    };
    recomputeToggleMetrics();

    auto computeItemsWidth = [&](const std::vector<CompactMetric>& list) -> float {
        float sum = 0.0f;
        for (size_t i = 0; i < list.size(); ++i) {
            if (i > 0) sum += itemGap;
            sum += list[i].totalW;
        }
        return sum;
    };

    // 窄屏宽度自愈：若显示器过窄，优先缩窄末端芯片文案再依次省略靠后非 Esc 项，确保永不出屏
    const float maxAllowedCardW = (workWidth > 0)
        ? (std::max)(240.0f * scale, static_cast<float>(workWidth) - screenMargin * 2.0f - shadowPad * 2.0f)
        : 100000.0f;
    if (showToggleChip && (padX * 2.0f + computeItemsWidth(metrics) + toggleExtraW) > maxAllowedCardW) {
        toggleHint.label = tools3000::core::trWCstrFor(zh, L"全部", L"All");
        recomputeToggleMetrics();
    }
    while (metrics.size() > 2 &&
           (padX * 2.0f + computeItemsWidth(metrics) + toggleExtraW) > maxAllowedCardW) {
        // 保留首项（核心确认/框选）与末项（Esc 退出），优先裁掉倒数第二项
        metrics.erase(metrics.end() - 2);
    }

    const float itemsTotalW = computeItemsWidth(metrics);
    const float cardW = padX * 2.0f + itemsTotalW + toggleExtraW;
    const float cardH = padY * 2.0f + keyH;

    m_cardRect = D2D1::RectF(shadowPad, shadowPad, shadowPad + cardW, shadowPad + cardH);

    float curX = m_cardRect.left + padX;
    const float rowY = m_cardRect.top + padY;
    for (size_t i = 0; i < metrics.size(); ++i) {
        if (i > 0) {
            m_compactDotXs.push_back(curX + itemGap * 0.5f);
            curX += itemGap;
        }
        const float lblX = curX + metrics[i].keyW + labelGap;
        m_items.push_back({metrics[i].item, curX, rowY, metrics[i].keyW, metrics[i].labelW, lblX});
        curX += metrics[i].totalW;
    }

    if (showToggleChip) {
        m_hasToggleBadge = true;
        m_toggleDividerX = curX + toggleGap;
        const float chipLeft = m_toggleDividerX + (1.0f * scale) + toggleGap;
        const float chipTop = m_cardRect.top + (cardH - chipH) * 0.5f;
        m_toggleChipRect = D2D1::RectF(chipLeft, chipTop, chipLeft + toggleChipW, chipTop + chipH);
        const float keyX = chipLeft + chipPadX;
        const float lblX = keyX + toggleKeyW + 5.0f * scale;
        m_toggleItem = {toggleHint, keyX, rowY, toggleKeyW, toggleLabelW, lblX};
    }

    const float totalW = (m_cardRect.right - m_cardRect.left) + shadowPad * 2.0f;
    const float totalH = (m_cardRect.bottom - m_cardRect.top) + shadowPad * 2.0f;
    width = static_cast<int>(std::ceil(totalW));
    height = static_cast<int>(std::ceil(totalH));
    return width > 0 && height > 0;
}

bool ShortcutHintOverlay::layoutExpanded(ShortcutHintContext context,
                                         const std::vector<ShortcutHintItem>& items,
                                         int workWidth, float scale, int& width, int& height) {
    m_items.clear();
    m_compactDotXs.clear();
    m_compactLayout = false;
    m_hasToggleBadge = false;
    m_toggleItem = {};
    m_toggleChipRect = {};
    m_toggleDividerX = 0.0f;
    m_footerDividerY = 0.0f;
    if (items.empty()) return false;

    const float padX = ShortcutHintStyle::BaseHorizontalPadding * scale;
    const float padY = ShortcutHintStyle::BaseVerticalPadding * scale;
    const float keyPad = ShortcutHintStyle::BaseKeyHorizontalPadding * scale;
    const float keyMinW = ShortcutHintStyle::BaseKeyMinWidth * scale;
    const float keyHeight = ShortcutHintStyle::BaseKeyHeight * scale;
    const float labelGap = ShortcutHintStyle::BaseLabelGap * scale;
    const float rowGap = ShortcutHintStyle::BaseRowGap * scale;
    const float colGap = ShortcutHintStyle::BaseColumnGap * scale;
    const float shadowPad = ShortcutHintStyle::BaseShadowPadding * scale;

    m_headerTitle = headerTitleFor(context);
    m_headerBadge.clear();

    struct ItemMetric {
        ShortcutHintItem item;
        float keyW;
        float labelW;
    };
    std::vector<ItemMetric> metrics;
    metrics.reserve(items.size());

    for (const auto& it : items) {
        const float kw = (std::max)(keyMinW,
            measureText(it.key, m_keyFormat.Get()) + keyPad * 2.0f);
        const float lw = measureText(it.label, m_labelFormat.Get());
        metrics.push_back({it, kw, lw});
    }

    const bool showCollapseFooter = contextSupportsExpand(context);
    const float footerBlockH = showCollapseFooter
        ? (kExpandedFooterGap * scale + 1.0f * scale + kExpandedFooterGap * scale + kExpandedFooterHeight * scale)
        : 0.0f;

    // 自适应双栏 Bento 网格判定：条目数 >= 5 且显示器工作区足以舒展容纳双栏
    const bool wantTwoCols = (items.size() >= ShortcutHintStyle::TwoColumnMinItems) &&
                             (workWidth <= 0 || static_cast<float>(workWidth) >= 680.0f * scale);
    m_twoColumnLayout = wantTwoCols;
    m_columnDividerX = 0.0f;

    float bodyContentW = 0.0f;
    std::size_t rowCount = items.size();

    if (m_twoColumnLayout) {
        const std::size_t leftCount = (metrics.size() + 1) / 2;
        rowCount = leftCount;

        float col0MaxKeyW = 0.0f;
        float col0MaxLabelW = 0.0f;
        float col1MaxKeyW = 0.0f;
        float col1MaxLabelW = 0.0f;

        for (std::size_t i = 0; i < metrics.size(); ++i) {
            if (i < leftCount) {
                col0MaxKeyW = (std::max)(col0MaxKeyW, metrics[i].keyW);
                col0MaxLabelW = (std::max)(col0MaxLabelW, metrics[i].labelW);
            } else {
                col1MaxKeyW = (std::max)(col1MaxKeyW, metrics[i].keyW);
                col1MaxLabelW = (std::max)(col1MaxLabelW, metrics[i].labelW);
            }
        }

        const float col0W = col0MaxKeyW + labelGap + col0MaxLabelW;
        const float col1W = col1MaxKeyW + labelGap + col1MaxLabelW;
        bodyContentW = col0W + colGap + col1W + 4.0f * scale;

        const float cardW = padX * 2.0f + bodyContentW;
        const float bodyH = static_cast<float>(rowCount) * keyHeight +
                            static_cast<float>(rowCount > 0 ? rowCount - 1 : 0) * rowGap;
        const float cardH = padY * 2.0f + bodyH + footerBlockH;

        m_cardRect = D2D1::RectF(shadowPad, shadowPad, shadowPad + cardW, shadowPad + cardH);
        m_headerDividerY = m_cardRect.top + padY;

        const float extraW = (std::max)(0.0f, bodyContentW - (col0W + colGap + col1W));
        const float col0StartX = m_cardRect.left + padX;
        const float col0LabelX = col0StartX + col0MaxKeyW + labelGap;
        const float effectiveColGap = colGap + extraW * 0.5f;
        const float col1StartX = col0StartX + col0W + effectiveColGap;
        const float col1LabelX = col1StartX + col1MaxKeyW + labelGap;
        m_columnDividerX = col0StartX + col0W + effectiveColGap * 0.5f;

        const float bodyStartY = m_cardRect.top + padY;
        for (std::size_t i = 0; i < metrics.size(); ++i) {
            const bool isRightCol = (i >= leftCount);
            const std::size_t rowIdx = isRightCol ? (i - leftCount) : i;
            const float itemX = isRightCol ? col1StartX : col0StartX;
            const float itemLabelX = isRightCol ? col1LabelX : col0LabelX;
            const float itemY = bodyStartY + static_cast<float>(rowIdx) * (keyHeight + rowGap);
            m_items.push_back({metrics[i].item, itemX, itemY, metrics[i].keyW, metrics[i].labelW, itemLabelX});
        }
    } else {
        float maxKeyWidth = 0.0f;
        float maxLabelWidth = 0.0f;
        for (const auto& m : metrics) {
            maxKeyWidth = (std::max)(maxKeyWidth, m.keyW);
            maxLabelWidth = (std::max)(maxLabelWidth, m.labelW);
        }

        bodyContentW = maxKeyWidth + labelGap + maxLabelWidth + 4.0f * scale;
        const float cardW = padX * 2.0f + bodyContentW;
        const float bodyH = static_cast<float>(metrics.size()) * keyHeight +
                            static_cast<float>(metrics.size() > 0 ? metrics.size() - 1 : 0) * rowGap;
        const float cardH = padY * 2.0f + bodyH + footerBlockH;

        m_cardRect = D2D1::RectF(shadowPad, shadowPad, shadowPad + cardW, shadowPad + cardH);
        m_headerDividerY = m_cardRect.top + padY;

        float curY = m_cardRect.top + padY;
        const float labelStartX = m_cardRect.left + padX + maxKeyWidth + labelGap;
        for (const auto& m : metrics) {
            m_items.push_back({m.item, m_cardRect.left + padX, curY, m.keyW, m.labelW, labelStartX});
            curY += keyHeight + rowGap;
        }
    }

    if (showCollapseFooter) {
        const bool zh = useChineseLabels();
        IDWriteTextFormat* cKeyFmt = m_compactKeyFormat ? m_compactKeyFormat.Get() : m_keyFormat.Get();
        IDWriteTextFormat* cLblFmt = m_compactLabelFormat ? m_compactLabelFormat.Get() : m_labelFormat.Get();
        ShortcutHintItem collapseHint{
            L"?",
            tools3000::core::trWCstrFor(zh, L"收起为极简条", L"Compact view")
        };
        const float cKeyW = (std::max)(20.0f * scale, measureText(collapseHint.key, cKeyFmt) + 6.0f * scale * 2.0f);
        const float cLblW = measureText(collapseHint.label, cLblFmt);
        const float cGap = 7.0f * scale;
        const float chipPad = 8.0f * scale;
        const float chipW = chipPad + cKeyW + cGap + cLblW + chipPad;
        const float chipH = kExpandedFooterHeight * scale;
        m_footerDividerY = m_cardRect.bottom - padY - chipH - kExpandedFooterGap * scale;
        const float chipLeft = m_cardRect.left + (m_cardRect.right - m_cardRect.left - chipW) * 0.5f;
        const float chipTop = m_footerDividerY + kExpandedFooterGap * scale;
        m_hasToggleBadge = true;
        m_toggleChipRect = D2D1::RectF(chipLeft, chipTop, chipLeft + chipW, chipTop + chipH);
        m_toggleItem = {collapseHint, chipLeft + chipPad, chipTop, cKeyW, cLblW, chipLeft + chipPad + cKeyW + cGap};
    }

    const float totalW = (m_cardRect.right - m_cardRect.left) + shadowPad * 2.0f;
    const float totalH = (m_cardRect.bottom - m_cardRect.top) + shadowPad * 2.0f;

    width = static_cast<int>(std::ceil(totalW));
    height = static_cast<int>(std::ceil(totalH));
    return width > 0 && height > 0;
}

namespace {
long long rectIntersectionArea(const RECT& r1, const RECT& r2) noexcept {
    const LONG left = (std::max)(r1.left, r2.left);
    const LONG top = (std::max)(r1.top, r2.top);
    const LONG right = (std::min)(r1.right, r2.right);
    const LONG bottom = (std::min)(r1.bottom, r2.bottom);
    if (left < right && top < bottom) {
        return static_cast<long long>(right - left) * static_cast<long long>(bottom - top);
    }
    return 0;
}

/// 将旧版未分级裸 RECT 列表转换为兼容障碍物列表（保留既有全局四角豁免与局部透视语义，零破坏向后兼容）
std::vector<ShortcutAvoidObstacle> wrapLegacyAvoidRects(const std::vector<RECT>& avoidRects) {
    std::vector<ShortcutAvoidObstacle> obstacles;
    obstacles.reserve(avoidRects.size());
    for (const auto& r : avoidRects) {
        obstacles.push_back(ShortcutAvoidObstacle{r, ShortcutAvoidPriority::Soft});
    }
    return obstacles;
}
}  // namespace

bool ShortcutHintOverlay::isGlobalCoverageObstacle(const RECT& avoid, const RECT& workArea,
                                                   int width, int height, float scale) noexcept {
    if (avoid.right <= avoid.left || avoid.bottom <= avoid.top) return false;
    if (workArea.right <= workArea.left || workArea.bottom <= workArea.top) return false;
    if (width <= 0 || height <= 0) return false;

    const float safeScale = (scale > 0.0f) ? scale : 1.0f;
    const int margin = static_cast<int>(ShortcutHintStyle::BaseScreenMargin * safeScale);
    const int minX = static_cast<int>(workArea.left) + margin;
    const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - width - margin);
    const int minY = static_cast<int>(workArea.top) + margin;
    const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - height - margin);
    const int pad = (std::max)(8, static_cast<int>(std::lround(10.0f * safeScale)));
    const RECT paddedAvoid{avoid.left - pad, avoid.top - pad, avoid.right + pad, avoid.bottom + pad};

    const RECT cornerBL{minX, maxY, minX + width, maxY + height};
    const RECT cornerTL{minX, minY, minX + width, minY + height};
    const RECT cornerBR{maxX, maxY, maxX + width, maxY + height};
    const RECT cornerTR{maxX, minY, maxX + width, minY + height};

    const long long aBL = rectIntersectionArea(cornerBL, paddedAvoid);
    const long long aTL = rectIntersectionArea(cornerTL, paddedAvoid);
    const long long aBR = rectIntersectionArea(cornerBR, paddedAvoid);
    const long long aTR = rectIntersectionArea(cornerTR, paddedAvoid);
    const long long minCorner = std::min({aBL, aTL, aBR, aTR});
    const long long maxCorner = std::max({aBL, aTL, aBR, aTR});
    return minCorner > 0 && minCorner * 2 >= maxCorner;
}

POINT ShortcutHintOverlay::computeOptimalPosition(int width, int height, const RECT& workArea, float scale,
                                                  const std::vector<RECT>& avoidRects) {
    return computeOptimalPositionObstacles(width, height, workArea, scale, wrapLegacyAvoidRects(avoidRects));
}

POINT ShortcutHintOverlay::computeOptimalPositionObstacles(int width, int height, const RECT& workArea, float scale,
                                                           const std::vector<ShortcutAvoidObstacle>& obstacles) {
    const float safeScale = (scale > 0.0f) ? scale : 1.0f;
    const int margin = static_cast<int>(ShortcutHintStyle::BaseScreenMargin * safeScale);
    const int workLeft = static_cast<int>(workArea.left);
    const int workTop = static_cast<int>(workArea.top);
    const int workRight = static_cast<int>(workArea.right);
    const int workBottom = static_cast<int>(workArea.bottom);
    const int workWidth = workRight - workLeft;
    const int workHeight = workBottom - workTop;
    const int minX = workLeft + margin;
    const int maxX = (std::max)(minX, workRight - width - margin);
    const int minY = workTop + margin;
    const int maxY = (std::max)(minY, workBottom - height - margin);

    // 默认首选左下角 (PixPin / CleanShot 桌面级交互规范)
    const POINT defaultPos{
        std::clamp(workLeft + margin, minX, maxX),
        std::clamp(workBottom - height - margin, minY, maxY)
    };
    if (obstacles.empty()) {
        return defaultPos;
    }

    const int centerX = std::clamp(workLeft + (std::max)(margin, (workWidth - width) / 2), minX, maxX);
    const int centerY = std::clamp(workTop + (std::max)(margin, (workHeight - height) / 2), minY, maxY);
    const std::vector<POINT> candidates = {
        {minX, maxY},       // 1. 左下角 (默认最优)
        {minX, minY},       // 2. 左上角
        {maxX, maxY},       // 3. 右下角
        {maxX, minY},       // 4. 右上角
        {centerX, maxY},    // 5. 底部居中
        {centerX, minY},    // 6. 顶部居中
        {minX, centerY},    // 7. 左侧居中
        {maxX, centerY},    // 8. 右侧居中
    };

    const int pad = (std::max)(8, static_cast<int>(std::lround(10.0f * safeScale)));
    std::vector<RECT> hardLocalObstacles;
    std::vector<RECT> softLocalObstacles;
    std::vector<RECT> globalObstacles;
    hardLocalObstacles.reserve(obstacles.size());
    softLocalObstacles.reserve(obstacles.size());

    for (const auto& obs : obstacles) {
        if (obs.rect.right <= obs.rect.left || obs.rect.bottom <= obs.rect.top) continue;
        const RECT paddedAvoid{
            obs.rect.left - pad,
            obs.rect.top - pad,
            obs.rect.right + pad,
            obs.rect.bottom + pad
        };
        if (obs.priority == ShortcutAvoidPriority::Hard) {
            // Hard 活跃交互浮层绝不允许因尺寸大而被 isGlobalCoverageObstacle 豁免为全局背景
            hardLocalObstacles.push_back(paddedAvoid);
        } else if (isGlobalCoverageObstacle(obs.rect, workArea, width, height, safeScale)) {
            globalObstacles.push_back(paddedAvoid);
        } else {
            softLocalObstacles.push_back(paddedAvoid);
        }
    }

    if (hardLocalObstacles.empty() && softLocalObstacles.empty()) {
        return defaultPos;
    }

    auto computeAreaSum = [](const RECT& candRect, const std::vector<RECT>& rects) noexcept -> long long {
        long long total = 0;
        for (const auto& obs : rects) {
            total += rectIntersectionArea(candRect, obs);
        }
        return total;
    };

    const RECT defaultRect{defaultPos.x, defaultPos.y, defaultPos.x + width, defaultPos.y + height};
    const long long defaultHardCol = computeAreaSum(defaultRect, hardLocalObstacles);
    const long long defaultSoftCol = computeAreaSum(defaultRect, softLocalObstacles);
    // 只有当默认左下角同时满足零 Hard 冲突与零 Soft 冲突时才提前返回；
    // 只要存在任何 Hard 冲突（如样式微面板向下弹出撞击左下角），立即触发分级逃逸。
    if (defaultHardCol == 0 && defaultSoftCol == 0) {
        return defaultPos;
    }

    POINT bestPos = defaultPos;
    long long bestHardCol = defaultHardCol;
    long long bestSoftCol = defaultSoftCol;
    long long bestGlobalCol = computeAreaSum(defaultRect, globalObstacles);
    int bestGroup = 0;
    long long bestMetric = 0;
    bool hasAlternative = false;

    auto considerCandidate = [&](const POINT& cand, int group, long long metric) {
        const RECT candRect{cand.x, cand.y, cand.x + width, cand.y + height};
        const long long hardCol = computeAreaSum(candRect, hardLocalObstacles);
        const long long softCol = computeAreaSum(candRect, softLocalObstacles);
        const long long globalCol = computeAreaSum(candRect, globalObstacles);
        if (!hasAlternative ||
            std::tie(hardCol, softCol, globalCol, group, metric) <
                std::tie(bestHardCol, bestSoftCol, bestGlobalCol, bestGroup, bestMetric)) {
            hasAlternative = true;
            bestHardCol = hardCol;
            bestSoftCol = softCol;
            bestGlobalCol = globalCol;
            bestGroup = group;
            bestMetric = metric;
            bestPos = cand;
        }
    };

    for (size_t i = 1; i < candidates.size(); ++i) {
        considerCandidate(candidates[i], 0, static_cast<long long>(i));
    }

    if (bestHardCol > 0 || bestSoftCol > 0) {
        std::vector<POINT> dynamicCandidates;
        dynamicCandidates.reserve((hardLocalObstacles.size() + softLocalObstacles.size()) * 8);
        auto appendEdgeCandidates = [&](const std::vector<RECT>& rects) {
            for (const auto& obs : rects) {
                const int rx = std::clamp(static_cast<int>(obs.right + margin), minX, maxX);
                dynamicCandidates.push_back({rx, maxY});
                dynamicCandidates.push_back({rx, minY});

                const int lx = std::clamp(static_cast<int>(obs.left - width - margin), minX, maxX);
                dynamicCandidates.push_back({lx, maxY});
                dynamicCandidates.push_back({lx, minY});

                const int ty = std::clamp(static_cast<int>(obs.top - height - margin), minY, maxY);
                dynamicCandidates.push_back({minX, ty});
                dynamicCandidates.push_back({maxX, ty});

                const int by = std::clamp(static_cast<int>(obs.bottom + margin), minY, maxY);
                dynamicCandidates.push_back({minX, by});
                dynamicCandidates.push_back({maxX, by});
            }
        };
        appendEdgeCandidates(hardLocalObstacles);
        appendEdgeCandidates(softLocalObstacles);

        for (const auto& cand : dynamicCandidates) {
            const long long manhattanDist =
                static_cast<long long>(std::abs(cand.x - defaultPos.x)) +
                static_cast<long long>(std::abs(cand.y - defaultPos.y));
            considerCandidate(cand, 1, manhattanDist);
        }
    }

    // 仅当最优替代位在 (hardCol, softCol) 字典序上严格优于默认左下角时迁移，
    // 保证哪怕目标角覆盖一部分 Soft 选区，只要能降低/消除 Hard 冲突，就果断逃离左下角！
    if (!hasAlternative ||
        std::tie(bestHardCol, bestSoftCol) >= std::tie(defaultHardCol, defaultSoftCol)) {
        return defaultPos;
    }

    return bestPos;
}

BYTE ShortcutHintOverlay::computeTargetAlpha(const RECT& hudBounds,
                                             const RECT& workArea,
                                             const std::vector<RECT>& avoidRects,
                                             POINT cursorPos,
                                             bool hasCursor,
                                             float scale) noexcept {
    if (hudBounds.right <= hudBounds.left || hudBounds.bottom <= hudBounds.top) {
        return kOpaqueLayeredAlpha;
    }
    const float safeScale = (scale > 0.0f) ? scale : 1.0f;

    // 1. 鼠标光标近场侵入判定（含 24px 缓冲）
    if (hasCursor && cursorPos.x != LONG_MIN && cursorPos.y != LONG_MIN) {
        const LONG cursorPad = static_cast<LONG>(std::lround(kCursorFadeBufferDip * safeScale));
        if (cursorPos.x >= hudBounds.left - cursorPad &&
            cursorPos.x <= hudBounds.right + cursorPad &&
            cursorPos.y >= hudBounds.top - cursorPad &&
            cursorPos.y <= hudBounds.bottom + cursorPad) {
            return kGhostLayeredAlpha;
        }
    }

    // 2. 旧版裸 RECT 兼容路径：全屏/覆盖四角选区恒定 255，局部残余重叠返回 kGhostLayeredAlpha
    const int hudW = static_cast<int>(hudBounds.right - hudBounds.left);
    const int hudH = static_cast<int>(hudBounds.bottom - hudBounds.top);
    const bool hasValidWorkArea = (workArea.right > workArea.left && workArea.bottom > workArea.top);
    for (const auto& avoid : avoidRects) {
        if (avoid.right <= avoid.left || avoid.bottom <= avoid.top) continue;
        if (hasValidWorkArea && isGlobalCoverageObstacle(avoid, workArea, hudW, hudH, safeScale)) {
            continue;
        }
        if (rectIntersectionArea(hudBounds, avoid) > 0) {
            return kGhostLayeredAlpha;
        }
    }

    return kOpaqueLayeredAlpha;
}

BYTE ShortcutHintOverlay::computeTargetAlpha(const RECT& hudBounds,
                                             const std::vector<RECT>& avoidRects,
                                             POINT cursorPos,
                                             bool hasCursor,
                                             float scale) noexcept {
    return computeTargetAlpha(hudBounds, RECT{0, 0, 0, 0}, avoidRects, cursorPos, hasCursor, scale);
}

BYTE ShortcutHintOverlay::computeTargetAlphaObstacles(const RECT& hudBounds,
                                                      const RECT& workArea,
                                                      const std::vector<ShortcutAvoidObstacle>& obstacles,
                                                      POINT cursorPos,
                                                      bool hasCursor,
                                                      float scale) noexcept {
    if (hudBounds.right <= hudBounds.left || hudBounds.bottom <= hudBounds.top) {
        return kOpaqueLayeredAlpha;
    }
    const float safeScale = (scale > 0.0f) ? scale : 1.0f;

    // 1. 最高优先级（方案 H1 零残影兜底）：只要与任意 Hard 交互浮层（如样式弹窗/滑块/工具栏）
    //    仍发生实际相交（例如极窄屏所有停靠位均无法避让），直接完全透明淡出 (0)，
    //    彻底杜绝在白底弹窗滑块上残留 alpha=30 黑灰雾气！
    for (const auto& obs : obstacles) {
        if (obs.priority != ShortcutAvoidPriority::Hard) continue;
        if (obs.rect.right <= obs.rect.left || obs.rect.bottom <= obs.rect.top) continue;
        if (rectIntersectionArea(hudBounds, obs.rect) > 0) {
            return kHiddenLayeredAlpha;
        }
    }

    // 2. 次优先级：无 Hard 控件压盖时，鼠标光标进入 24px 近场缓冲带保留轻透视感 (kGhostLayeredAlpha)
    if (hasCursor && cursorPos.x != LONG_MIN && cursorPos.y != LONG_MIN) {
        const LONG cursorPad = static_cast<LONG>(std::lround(kCursorFadeBufferDip * safeScale));
        if (cursorPos.x >= hudBounds.left - cursorPad &&
            cursorPos.x <= hudBounds.right + cursorPad &&
            cursorPos.y >= hudBounds.top - cursorPad &&
            cursorPos.y <= hudBounds.bottom + cursorPad) {
            return kGhostLayeredAlpha;
        }
    }

    // 3. 第三优先级：仅对局部 Soft 障碍物（非覆盖四角全屏选区）在残余重叠时返回轻透视；
    //    覆盖全部 4 角的全屏截图选区、最大化窗口选区或全屏录屏区恒定保持 255 满清晰。
    const int hudW = static_cast<int>(hudBounds.right - hudBounds.left);
    const int hudH = static_cast<int>(hudBounds.bottom - hudBounds.top);
    const bool hasValidWorkArea = (workArea.right > workArea.left && workArea.bottom > workArea.top);
    for (const auto& obs : obstacles) {
        if (obs.priority != ShortcutAvoidPriority::Soft) continue;
        if (obs.rect.right <= obs.rect.left || obs.rect.bottom <= obs.rect.top) continue;
        if (hasValidWorkArea && isGlobalCoverageObstacle(obs.rect, workArea, hudW, hudH, safeScale)) {
            continue;
        }
        if (rectIntersectionArea(hudBounds, obs.rect) > 0) {
            return kGhostLayeredAlpha;
        }
    }

    return kOpaqueLayeredAlpha;
}

bool ShortcutHintOverlay::isSyntheticCursorAvoidObstacle(
    const ShortcutAvoidObstacle& obstacle,
    POINT cursorPos,
    bool hasCursor,
    float scale) noexcept {
    if (!hasCursor || cursorPos.x == LONG_MIN || cursorPos.y == LONG_MIN) {
        return false;
    }
    if (obstacle.priority != ShortcutAvoidPriority::Hard) {
        return false;
    }
    const LONG w = obstacle.rect.right - obstacle.rect.left;
    const LONG h = obstacle.rect.bottom - obstacle.rect.top;
    if (w <= 0 || h <= 0) {
        return false;
    }
    if (std::abs(w - h) > 4) {
        return false;
    }
    const float safeScale = (scale > 0.0f) ? scale : 1.0f;
    const LONG minHalf = (std::max)(40L, static_cast<LONG>(std::lround(54.0f * safeScale)));
    const LONG maxHalf = static_cast<LONG>(std::lround(80.0f * safeScale));
    const LONG halfW = w / 2;
    if (halfW < minHalf || halfW > maxHalf) {
        return false;
    }
    const LONG centerX = (obstacle.rect.left + obstacle.rect.right) / 2;
    const LONG centerY = (obstacle.rect.top + obstacle.rect.bottom) / 2;
    const LONG centerTol = (std::max)(8L, static_cast<LONG>(std::lround(8.0f * safeScale)));
    return std::abs(centerX - cursorPos.x) <= centerTol &&
           std::abs(centerY - cursorPos.y) <= centerTol;
}

std::vector<ShortcutAvoidObstacle> ShortcutHintOverlay::filterPositionAvoidObstacles(
    const std::vector<ShortcutAvoidObstacle>& obstacles,
    POINT cursorPos,
    bool hasCursor,
    float scale) {
    std::vector<ShortcutAvoidObstacle> filtered;
    filtered.reserve(obstacles.size());
    for (const auto& obs : obstacles) {
        if (isSyntheticCursorAvoidObstacle(obs, cursorPos, hasCursor, scale)) {
            continue;
        }
        filtered.push_back(obs);
    }
    return filtered;
}

std::vector<ShortcutAvoidObstacle> ShortcutHintOverlay::rawAvoidObstaclesSnapshot() const {
    std::lock_guard<std::mutex> lock(m_avoidMutex);
    return m_avoidObstacles;
}

std::vector<ShortcutAvoidObstacle> ShortcutHintOverlay::effectiveAvoidObstacles() const {
    // #509: 自由移动的鼠标光标绝不作为驱动胶囊满屏瞬移的 Hard 障碍物，
    // 同时过滤渲染端夹带的纯合成光标盒，仅保留真实 UI 控件与选区障碍物；
    // 光标靠近时的视觉防遮挡交由 updateProximityFadeTarget 原地平滑透视淡隐负责。
    POINT filterCursor{LONG_MIN, LONG_MIN};
    bool hasFilterCursor = false;
    if (m_hasTrackedCursor && m_trackedCursorPos.x != LONG_MIN && m_trackedCursorPos.y != LONG_MIN) {
        filterCursor = m_trackedCursorPos;
        hasFilterCursor = true;
    } else if (GetCursorPos(&filterCursor)) {
        hasFilterCursor = true;
    }
    return filterPositionAvoidObstacles(rawAvoidObstaclesSnapshot(), filterCursor, hasFilterCursor, m_scale);
}

void ShortcutHintOverlay::applyLayeredPositionAndAlpha(int x, int y, BYTE alpha) {
    if (!m_hwnd || !IsWindowVisible(m_hwnd)) return;
    m_currentLayeredAlpha.store(alpha, std::memory_order_release);
    POINT destination{x, y};
    BLENDFUNCTION blend{AC_SRC_OVER, 0, alpha, AC_SRC_ALPHA};
    if (!UpdateLayeredWindow(m_hwnd, nullptr, &destination, nullptr, nullptr,
                             nullptr, 0, &blend, ULW_ALPHA)) {
        SetWindowPos(m_hwnd, nullptr, x, y, 0, 0,
                     SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
        render();
    }
}

void ShortcutHintOverlay::updateProximityFadeTarget(bool allowAnimate) {
    if (!m_hwnd || m_width <= 0 || m_height <= 0) return;

    const RECT targetRect{
        m_targetPos.x,
        m_targetPos.y,
        m_targetPos.x + m_width,
        m_targetPos.y + m_height
    };
    // 展开完整速查表时属于用户主动按 '?' 查阅：免除 Soft 选区重叠淡隐，但若与真实 Hard 交互浮层撞车仍必须零残影让路；
    // 默认极简胶囊态下，与真实 Hard 活跃交互浮层撞车直接 0 淡出，全屏 Soft 选区恒定 255 满清晰，光标近场平滑透视淡隐。
    // 使用 effectiveAvoidObstacles() 自动过滤自由光标合成框，避免鼠标靠近时误触 Hard alpha=0 硬闪烁。
    std::vector<ShortcutAvoidObstacle> overlapObstacles = effectiveAvoidObstacles();
    if (isExpanded()) {
        std::erase_if(overlapObstacles, [](const ShortcutAvoidObstacle& obs) {
            return obs.priority != ShortcutAvoidPriority::Hard;
        });
    }
    const BYTE desiredAlpha = computeTargetAlphaObstacles(
        targetRect, m_workArea, overlapObstacles, m_trackedCursorPos, m_hasTrackedCursor, m_scale);
    m_targetLayeredAlpha.store(desiredAlpha, std::memory_order_release);

    if (!allowAnimate || !IsWindowVisible(m_hwnd)) {
        m_animAlpha = static_cast<float>(desiredAlpha);
        m_currentLayeredAlpha.store(desiredAlpha, std::memory_order_release);
        if (IsWindowVisible(m_hwnd)) {
            applyLayeredPositionAndAlpha(
                static_cast<int>(std::lround(m_animX)),
                static_cast<int>(std::lround(m_animY)),
                desiredAlpha);
        }
        return;
    }

    const float diff = std::abs(static_cast<float>(desiredAlpha) - m_animAlpha);
    if (diff <= 0.8f) {
        m_animAlpha = static_cast<float>(desiredAlpha);
        if (m_currentLayeredAlpha.load(std::memory_order_acquire) != desiredAlpha) {
            applyLayeredPositionAndAlpha(
                static_cast<int>(std::lround(m_animX)),
                static_cast<int>(std::lround(m_animY)),
                desiredAlpha);
        }
        return;
    }

    m_lastAnimTick = GetTickCount64();
    if (!m_animating.load(std::memory_order_relaxed)) {
        m_animating.store(true, std::memory_order_release);
        SetTimer(m_hwnd, kAnimTimerId, kAnimIntervalMs, nullptr);
    }
}

void ShortcutHintOverlay::startOrSnapToTarget(POINT targetPos, bool allowAnimate) {
    m_targetPos = targetPos;
    const float targetAlphaF = static_cast<float>(m_targetLayeredAlpha.load(std::memory_order_acquire));
    const bool alphaNeedsAnim = std::abs(targetAlphaF - m_animAlpha) > 0.8f;

    if (!allowAnimate || !m_hwnd || !IsWindowVisible(m_hwnd)) {
        m_animX = static_cast<float>(targetPos.x);
        m_animY = static_cast<float>(targetPos.y);
        m_animAlpha = targetAlphaF;
        if (m_animating.load(std::memory_order_relaxed) && m_hwnd) {
            KillTimer(m_hwnd, kAnimTimerId);
            m_animating.store(false, std::memory_order_release);
        }
        if (m_hwnd && IsWindowVisible(m_hwnd)) {
            applyLayeredPositionAndAlpha(
                targetPos.x, targetPos.y,
                static_cast<BYTE>(std::clamp<int>(static_cast<int>(std::lround(m_animAlpha)), 0, 255)));
        }
        return;
    }

    const float dx = static_cast<float>(targetPos.x) - m_animX;
    const float dy = static_cast<float>(targetPos.y) - m_animY;
    if (dx * dx + dy * dy <= 0.64f) {
        m_animX = static_cast<float>(targetPos.x);
        m_animY = static_cast<float>(targetPos.y);
        if (!alphaNeedsAnim) {
            if (m_animating.load(std::memory_order_relaxed)) {
                KillTimer(m_hwnd, kAnimTimerId);
                m_animating.store(false, std::memory_order_release);
            }
            applyLayeredPositionAndAlpha(
                targetPos.x, targetPos.y,
                static_cast<BYTE>(std::clamp<int>(static_cast<int>(std::lround(m_animAlpha)), 0, 255)));
            return;
        }
    }

    m_lastAnimTick = GetTickCount64();
    if (!m_animating.load(std::memory_order_relaxed)) {
        m_animating.store(true, std::memory_order_release);
        SetTimer(m_hwnd, kAnimTimerId, kAnimIntervalMs, nullptr);
    }
}

void ShortcutHintOverlay::advanceAnimation(float dtSeconds) {
    if (!m_animating.load(std::memory_order_relaxed)) return;
    const float clampedDt = std::clamp(dtSeconds, 0.001f, 0.08f);
    // 60fps 指数阻尼平滑位移与透明淡隐 (Ease-Out)：16ms 步进约推进 25%，到位即停表零 CPU 开销
    const float factor = 1.0f - std::exp(-18.0f * clampedDt);
    const float tx = static_cast<float>(m_targetPos.x);
    const float ty = static_cast<float>(m_targetPos.y);
    const float ta = static_cast<float>(m_targetLayeredAlpha.load(std::memory_order_acquire));

    m_animX += (tx - m_animX) * factor;
    m_animY += (ty - m_animY) * factor;
    m_animAlpha += (ta - m_animAlpha) * factor;

    const float remX = tx - m_animX;
    const float remY = ty - m_animY;
    const bool posSettled = (remX * remX + remY * remY <= 0.64f);
    if (posSettled) {
        m_animX = tx;
        m_animY = ty;
    }

    const bool alphaSettled = (std::abs(ta - m_animAlpha) <= 0.8f);
    if (alphaSettled) {
        m_animAlpha = ta;
    }

    if (posSettled && alphaSettled) {
        m_animating.store(false, std::memory_order_release);
        if (m_hwnd) {
            KillTimer(m_hwnd, kAnimTimerId);
        }
    }

    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        const BYTE curAlpha = static_cast<BYTE>(std::clamp<int>(
            static_cast<int>(std::lround(m_animAlpha)), 0, 255));
        applyLayeredPositionAndAlpha(
            static_cast<int>(std::lround(m_animX)),
            static_cast<int>(std::lround(m_animY)),
            curAlpha);
    }
}

void ShortcutHintOverlay::syncPosition() {
    if (!m_hwnd || !IsWindowVisible(m_hwnd) || m_width <= 0 || m_height <= 0) return;
    const auto combined = effectiveAvoidObstacles();
    POINT pos = computeOptimalPositionObstacles(m_width, m_height, m_workArea, m_scale, combined);
    const RECT curRect{m_targetPos.x, m_targetPos.y, m_targetPos.x + m_width, m_targetPos.y + m_height};

    // 分级迟滞防抖 (Tiered Hysteresis Anti-Jitter)：
    // - 默认左下角存在任何 Hard 障碍物近场侵入时，绝不允许回弹；
    // - 当前停靠位一旦遭遇任何 Hard 障碍物冲突，立刻解除迟滞迁移至零硬冲突位。
    const float safeScale = (m_scale > 0.0f) ? m_scale : 1.0f;
    const int margin = static_cast<int>(ShortcutHintStyle::BaseScreenMargin * safeScale);
    const int minX = static_cast<int>(m_workArea.left) + margin;
    const int maxX = (std::max)(minX, static_cast<int>(m_workArea.right) - m_width - margin);
    const int minY = static_cast<int>(m_workArea.top) + margin;
    const int maxY = (std::max)(minY, static_cast<int>(m_workArea.bottom) - m_height - margin);
    const POINT defaultPos{
        std::clamp(static_cast<int>(m_workArea.left) + margin, minX, maxX),
        std::clamp(static_cast<int>(m_workArea.bottom) - m_height - margin, minY, maxY)
    };
    const bool currentlyDisplaced = (curRect.left != defaultPos.x || curRect.top != defaultPos.y);
    if (currentlyDisplaced && pos.x == defaultPos.x && pos.y == defaultPos.y && !combined.empty()) {
        const int pad = (std::max)(8, static_cast<int>(std::lround(10.0f * safeScale)));
        const int hystPad = (std::max)(20, static_cast<int>(std::lround(28.0f * safeScale)));
        const RECT hystDefaultRect{
            defaultPos.x - hystPad,
            defaultPos.y - hystPad,
            defaultPos.x + m_width + hystPad,
            defaultPos.y + m_height + hystPad
        };
        bool defaultHasNearHard = false;
        bool defaultHasNearSoft = false;
        for (const auto& obs : combined) {
            if (obs.rect.right <= obs.rect.left || obs.rect.bottom <= obs.rect.top) continue;
            if (obs.priority == ShortcutAvoidPriority::Hard) {
                if (rectIntersectionArea(hystDefaultRect, obs.rect) > 0) {
                    defaultHasNearHard = true;
                }
            } else {
                if (isGlobalCoverageObstacle(obs.rect, m_workArea, m_width, m_height, safeScale)) {
                    continue;
                }
                if (rectIntersectionArea(hystDefaultRect, obs.rect) > 0) {
                    defaultHasNearSoft = true;
                }
            }
        }
        if (defaultHasNearHard || defaultHasNearSoft) {
            const RECT stayRect{curRect.left, curRect.top, curRect.left + m_width, curRect.top + m_height};
            const RECT paddedStayRect{
                stayRect.left - pad,
                stayRect.top - pad,
                stayRect.right + pad,
                stayRect.bottom + pad
            };
            bool stayHardClear = true;
            bool staySoftClear = true;
            for (const auto& obs : combined) {
                if (obs.rect.right <= obs.rect.left || obs.rect.bottom <= obs.rect.top) continue;
                if (obs.priority == ShortcutAvoidPriority::Hard) {
                    if (rectIntersectionArea(paddedStayRect, obs.rect) > 0) {
                        stayHardClear = false;
                        break;
                    }
                } else {
                    if (isGlobalCoverageObstacle(obs.rect, m_workArea, m_width, m_height, safeScale)) {
                        continue;
                    }
                    if (rectIntersectionArea(stayRect, obs.rect) > 0) {
                        staySoftClear = false;
                    }
                }
            }
            const bool allowStay = defaultHasNearHard ? stayHardClear : (stayHardClear && staySoftClear);
            if (allowStay) {
                updateProximityFadeTarget(true);
                return;
            }
        }
    }

    if (curRect.left != pos.x || curRect.top != pos.y) {
        startOrSnapToTarget(pos, true);
    }
    updateProximityFadeTarget(true);
}

void ShortcutHintOverlay::setExpanded(bool expanded) {
    if ((m_hwnd && IsWindow(m_hwnd) && GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) ||
        (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
         !tools3000::core::MainThreadDispatcher::instance().isOwnerThread())) {
        tools3000::core::MainThreadDispatcher::instance().post([expanded]() {
            ShortcutHintOverlay::instance().setExpanded(expanded);
        });
        return;
    }

    const bool prev = m_expanded.exchange(expanded, std::memory_order_acq_rel);
    if (prev == expanded) return;
    refreshBindings();
}

void ShortcutHintOverlay::refreshBindings() {
    auto& dispatcher = core::MainThreadDispatcher::instance();
    if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
        dispatcher.post([]{ ShortcutHintOverlay::instance().refreshBindings(); });
        return;
    }
    const bool expanded = isExpanded();
    if (!isVisible() || !m_hasContext.load(std::memory_order_acquire)) return;

    const auto items = getVisibleItemsForContext(m_context, expanded);
    if (items.empty()) return;
    if (!layout(m_context, items, m_workArea.right - m_workArea.left, m_scale, m_width, m_height)) {
        return;
    }

    POINT pos = computeOptimalPositionObstacles(m_width, m_height, m_workArea, m_scale, effectiveAvoidObstacles());
    m_targetPos = pos;
    m_animX = static_cast<float>(pos.x);
    m_animY = static_cast<float>(pos.y);
    if (m_animating.load(std::memory_order_relaxed) && m_hwnd) {
        KillTimer(m_hwnd, kAnimTimerId);
        m_animating.store(false, std::memory_order_release);
    }
    updateProximityFadeTarget(/*allowAnimate=*/false);
    SetWindowPos(m_hwnd, HWND_TOPMOST, pos.x, pos.y, m_width, m_height,
                 SWP_NOACTIVATE | SWP_SHOWWINDOW);
    render();
}

void ShortcutHintOverlay::toggleExpanded() {
    setExpanded(!isExpanded());
}

void ShortcutHintOverlay::updateAvoidance(const std::vector<RECT>& avoidRects) {
    updateAvoidanceObstacles(wrapLegacyAvoidRects(avoidRects));
}

void ShortcutHintOverlay::updateAvoidanceObstacles(const std::vector<ShortcutAvoidObstacle>& obstacles) {
    if (!m_hwnd || !IsWindowVisible(m_hwnd)) return;
    if (GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) {
        if (tools3000::core::MainThreadDispatcher::instance().isInitialized()) {
            tools3000::core::MainThreadDispatcher::instance().post([obstacles]() {
                ShortcutHintOverlay::instance().updateAvoidance(obstacles);
            });
        }
        return;
    }
    const bool ownerActiveNow = checkOwnerActive(m_context);
    if (!m_observedOwnerActive && ownerActiveNow) {
        m_observedOwnerActive = true;
    } else if ((hasExplicitCheckerFor(m_context) || m_observedOwnerActive) && !ownerActiveNow) {
        hide();
        return;
    }
    {
        std::lock_guard<std::mutex> lock(m_avoidMutex);
        m_avoidObstacles = obstacles;
    }
    m_hasTrackedCursor = false;
    GetCursorPos(&m_initialCursorPos);
    syncPosition();
}

void ShortcutHintOverlay::show(ShortcutHintContext context, POINT anchor,
                               const std::vector<RECT>& avoidRects) {
    showObstacles(context, anchor, wrapLegacyAvoidRects(avoidRects));
}

void ShortcutHintOverlay::showObstacles(ShortcutHintContext context, POINT anchor,
                                        const std::vector<ShortcutAvoidObstacle>& obstacles) {
    if ((m_hwnd && IsWindow(m_hwnd) && GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) ||
        (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
         !tools3000::core::MainThreadDispatcher::instance().isOwnerThread())) {
        tools3000::core::MainThreadDispatcher::instance().post([context, anchor, obstacles]() {
            ShortcutHintOverlay::instance().show(context, anchor, obstacles);
        });
        return;
    }
    if (!tools3000::core::ConfigManager::instance().get<bool>(
            "/capture/showShortcutHints", true)) {
        hide();
        return;
    }
    auto items = getVisibleItemsForContext(context, isExpanded());
    if (items.empty()) {
        hide();
        return;
    }
    const bool hasCtx = m_hasContext.load(std::memory_order_acquire);
    const bool ownerActiveNow = checkOwnerActive(context);
    if ((hasExplicitCheckerFor(context) || (hasCtx && m_context == context && m_observedOwnerActive)) &&
        !ownerActiveNow) {
        hide();
        return;
    }
    const bool wasAlreadyVisible = isVisible();
    const bool isContextSwitchOnly =
        (anchor.x == LONG_MIN && anchor.y == LONG_MIN && obstacles.empty() && hasCtx && wasAlreadyVisible);
    if (anchor.x == LONG_MIN || anchor.y == LONG_MIN) {
        if (!GetCursorPos(&anchor)) anchor = {0, 0};
    }
    MONITORINFO monitorInfo{sizeof(monitorInfo)};
    const auto monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    if (!GetMonitorInfoW(monitor, &monitorInfo)) return;
    m_workArea = monitorInfo.rcWork;

    const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(monitor);
    if (!isContextSwitchOnly) {
        {
            std::lock_guard<std::mutex> lock(m_avoidMutex);
            m_avoidObstacles = obstacles;
        }
        m_hasTrackedCursor = false;
        if (!GetCursorPos(&m_initialCursorPos)) {
            m_initialCursorPos = {LONG_MIN, LONG_MIN};
        }
        m_trackedCursorPos = m_initialCursorPos;
    }
    if (hasCtx && m_context == context && wasAlreadyVisible &&
        std::abs(scale - m_scale) <= 0.01f &&
        m_compactLayout == !isExpanded()) {
        if (ownerActiveNow) m_observedOwnerActive = true;
        if (!isContextSwitchOnly) {
            updateAvoidanceObstacles(obstacles);
        } else {
            syncPosition();
        }
        return;
    }
    if (m_hwnd && !IsWindow(m_hwnd)) {
        m_hwnd = nullptr;
    }
    if (!m_hwnd && !createWindow()) return;
    if (!m_renderTarget || std::abs(scale - m_scale) > 0.01f) {
        discardResources();
        m_scale = scale;
        if (!createResources(scale)) {
            hide();
            return;
        }
    }
    if (!layout(context, items, m_workArea.right - m_workArea.left, scale, m_width, m_height)) {
        hide();
        return;
    }

    m_context = context;
    m_hasContext.store(true, std::memory_order_release);
    m_observedOwnerActive = ownerActiveNow;

    POINT pos = computeOptimalPositionObstacles(m_width, m_height, m_workArea, scale, effectiveAvoidObstacles());
    if (!wasAlreadyVisible) {
        m_targetPos = pos;
        m_animX = static_cast<float>(pos.x);
        m_animY = static_cast<float>(pos.y);
        m_animating.store(false, std::memory_order_release);
        updateProximityFadeTarget(/*allowAnimate=*/false);
        SetWindowPos(m_hwnd, HWND_TOPMOST, pos.x, pos.y, m_width, m_height,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW);
        render();
    } else {
        const int curX = static_cast<int>(std::lround(m_animX));
        const int curY = static_cast<int>(std::lround(m_animY));
        SetWindowPos(m_hwnd, HWND_TOPMOST, curX, curY, m_width, m_height,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW);
        render();
        startOrSnapToTarget(pos, true);
        updateProximityFadeTarget(/*allowAnimate=*/true);
    }

    const bool isZh = tools3000::core::isUiLanguageChinese();
    std::wstring accessibleName = (tools3000::core::trWCstrFor(isZh, L"快捷键提示：", L"Shortcut Hints: ")) + m_headerTitle + (tools3000::core::trWCstrFor(isZh, L"；", L"; "));
    for (const auto& item : items) {
        if (accessibleName.size() > 1024) break;
        accessibleName += item.key;
        accessibleName += L" ";
        accessibleName += item.label;
        accessibleName += tools3000::core::trWCstrFor(isZh, L"；", L"; ");
    }
    tools3000::core::accessibility::announceOverlay(m_hwnd, accessibleName);
    SetTimer(m_hwnd, kWatchdogTimerId, 45, nullptr);
}

void ShortcutHintOverlay::render(int retryDepth) {
    if (!m_hwnd || !m_renderTarget || m_width <= 0 || m_height <= 0) return;
    HDC screen = GetDC(nullptr);
    HDC memory = CreateCompatibleDC(screen);
    BITMAPINFO bitmapInfo{};
    bitmapInfo.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bitmapInfo.bmiHeader.biWidth = m_width;
    bitmapInfo.bmiHeader.biHeight = -m_height;
    bitmapInfo.bmiHeader.biPlanes = 1;
    bitmapInfo.bmiHeader.biBitCount = 32;
    bitmapInfo.bmiHeader.biCompression = BI_RGB;
    void* pixels = nullptr;
    HBITMAP bitmap = CreateDIBSection(screen, &bitmapInfo, DIB_RGB_COLORS, &pixels, nullptr, 0);
    if (!memory || !bitmap || !pixels) {
        if (bitmap) DeleteObject(bitmap);
        if (memory) DeleteDC(memory);
        ReleaseDC(nullptr, screen);
        return;
    }
    const auto previous = SelectObject(memory, bitmap);
    RECT bounds{0, 0, m_width, m_height};
    m_renderTarget->BindDC(memory, &bounds);
    m_renderTarget->BeginDraw();
    m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));

    const float cornerR = (m_compactLayout ? kCompactCornerRadius : ShortcutHintStyle::BaseCornerRadius) * m_scale;
    const float padY = (m_compactLayout ? kCompactPadY : ShortcutHintStyle::BaseVerticalPadding) * m_scale;
    const bool isHC = highContrastEnabled();

    // 1. 克制柔和底层微阴影（浅/深主题间仅微调外阴影强度，底板恒定高级曜石纯黑）
    if (!isHC) {
        struct ShadowStep {
            float dx;
            float dy;
            float expand;
            float alpha;
        };

        const float themeShadowScale = FloatingGlassBar::isEffectiveDarkMode() ? 1.15f : 0.85f;
        static const ShadowStep compactShadows[] = {
            { 0.0f, 1.0f, 0.8f, 0.11f },
            { 0.0f, 2.2f, 2.4f, 0.065f },
            { 0.0f, 3.6f, 5.2f, 0.032f },
        };
        static const ShadowStep expandedShadows[] = {
            { 0.0f, 1.2f, 0.8f, 0.10f },
            { 0.0f, 2.5f, 2.8f, 0.060f },
            { 0.0f, 4.5f, 6.2f, 0.034f },
            { 0.0f, 6.5f, 9.6f, 0.018f },
        };

        if (!m_scratchBrush) {
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f), &m_scratchBrush);
        }
        if (m_scratchBrush) {
            const ShadowStep* steps = m_compactLayout ? compactShadows : expandedShadows;
            const size_t stepCount = m_compactLayout ? std::size(compactShadows) : std::size(expandedShadows);
            for (size_t i = 0; i < stepCount; ++i) {
                const auto& step = steps[i];
                m_scratchBrush->SetColor(D2D1::ColorF(
                    0.0f, 0.0f, 0.0f, std::clamp(step.alpha * themeShadowScale, 0.0f, 0.45f)));
                const float exp = step.expand * m_scale;
                const auto sRect = D2D1::RectF(
                    m_cardRect.left - exp + step.dx * m_scale,
                    m_cardRect.top - exp + step.dy * m_scale,
                    m_cardRect.right + exp + step.dx * m_scale,
                    m_cardRect.bottom + exp + step.dy * m_scale);
                m_renderTarget->FillRoundedRectangle(
                    D2D1::RoundedRect(sRect, cornerR + exp, cornerR + exp), m_scratchBrush.Get());
            }
        }
    }

    // 2. Obsidian Ink 高级曜石纯黑底板 + 双层微光刃口边（外层收敛微暗边 + 内层 1px 清脆微白高光描边）
    const auto panel = D2D1::RoundedRect(m_cardRect, cornerR, cornerR);
    if (m_panelBrush) {
        m_renderTarget->FillRoundedRectangle(panel, m_panelBrush.Get());
    }
    if (!isHC && m_outerBorderBrush) {
        const float outOff = 0.5f * m_scale;
        const auto outerRect = D2D1::RectF(
            m_cardRect.left - outOff,
            m_cardRect.top - outOff,
            m_cardRect.right + outOff,
            m_cardRect.bottom + outOff);
        m_renderTarget->DrawRoundedRectangle(
            D2D1::RoundedRect(outerRect, cornerR + outOff, cornerR + outOff),
            m_outerBorderBrush.Get(), 1.0f * m_scale);
    }
    if (m_borderBrush) {
        const float inset = 0.5f * m_scale;
        const auto innerRect = D2D1::RectF(
            m_cardRect.left + inset,
            m_cardRect.top + inset,
            m_cardRect.right - inset,
            m_cardRect.bottom - inset);
        m_renderTarget->DrawRoundedRectangle(
            D2D1::RoundedRect(innerRect, (std::max)(1.0f, cornerR - inset), (std::max)(1.0f, cornerR - inset)),
            m_borderBrush.Get(), isHC ? 1.5f : (1.0f * m_scale));
    }

    // 辅助：绘制高定深炭黑微凸键帽 (#1E222A) + 1px 清脆微白边 + 亮白粗体键字
    auto drawKeycap = [&](const D2D1_RECT_F& rect, const std::wstring& keyText,
                          float radius, IDWriteTextFormat* fmt) {
        const auto rr = D2D1::RoundedRect(rect, radius, radius);
        if (m_keyBevelBrush) {
            const auto bevelRect = D2D1::RectF(
                rect.left,
                rect.top + 0.8f * m_scale,
                rect.right,
                rect.bottom + 1.2f * m_scale);
            m_renderTarget->FillRoundedRectangle(
                D2D1::RoundedRect(bevelRect, radius, radius), m_keyBevelBrush.Get());
        }
        if (m_keyBrush) {
            m_renderTarget->FillRoundedRectangle(rr, m_keyBrush.Get());
        }
        if (m_keyBorderBrush) {
            m_renderTarget->DrawRoundedRectangle(rr, m_keyBorderBrush.Get(), 0.9f * m_scale);
        }
        if (fmt && m_keyTextBrush) {
            m_renderTarget->DrawTextW(
                keyText.c_str(), static_cast<UINT32>(keyText.size()),
                fmt, rect, m_keyTextBrush.Get());
        }
    };

    if (m_compactLayout) {
        // 3A. Compact 默认极简单行黑曜石胶囊渲染
        const float keyH = kCompactKeyHeight * m_scale;
        const float keyCornerR = kCompactKeyCornerRadius * m_scale;
        const float labelGap = kCompactLabelGap * m_scale;
        IDWriteTextFormat* keyFmt = m_compactKeyFormat ? m_compactKeyFormat.Get() : m_keyFormat.Get();
        IDWriteTextFormat* labelFmt = m_compactLabelFormat ? m_compactLabelFormat.Get() : m_labelFormat.Get();

        for (const auto& positioned : m_items) {
            const auto keyFaceRect = D2D1::RectF(
                positioned.x, positioned.y,
                positioned.x + positioned.keyWidth, positioned.y + keyH);
            drawKeycap(keyFaceRect, positioned.item.key, keyCornerR, keyFmt);

            const float labelStartX = positioned.labelX > 0.0f
                ? positioned.labelX
                : (positioned.x + positioned.keyWidth + labelGap);
            const auto labelRect = D2D1::RectF(
                labelStartX, positioned.y,
                labelStartX + positioned.labelWidth + 4.0f * m_scale, positioned.y + keyH);
            m_renderTarget->DrawTextW(
                positioned.item.label.c_str(), static_cast<UINT32>(positioned.item.label.size()),
                labelFmt, labelRect, m_labelBrush.Get());
        }

        // 条目间极克制微白圆点分隔 (#FFFFFF @ 0.18)
        if (m_dividerBrush && !m_compactDotXs.empty()) {
            const float cy = (m_cardRect.top + m_cardRect.bottom) * 0.5f;
            const float dotR = kCompactDotRadius * m_scale;
            for (float dx : m_compactDotXs) {
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dx, cy), dotR, dotR), m_dividerBrush.Get());
            }
        }

        // 右端极简「? 全部快捷键」微晶芯片
        if (m_hasToggleBadge) {
            if (m_dividerBrush && m_toggleDividerX > m_cardRect.left) {
                const float divPad = 9.0f * m_scale;
                m_renderTarget->DrawLine(
                    D2D1::Point2F(m_toggleDividerX, m_cardRect.top + divPad),
                    D2D1::Point2F(m_toggleDividerX, m_cardRect.bottom - divPad),
                    m_dividerBrush.Get(), 1.0f * m_scale);
            }
            const float chipR = kCompactChipCornerRadius * m_scale;
            const auto chipRR = D2D1::RoundedRect(m_toggleChipRect, chipR, chipR);
            if (m_toggleChipBgBrush) {
                m_renderTarget->FillRoundedRectangle(chipRR, m_toggleChipBgBrush.Get());
            }
            if (m_toggleChipBorderBrush) {
                m_renderTarget->DrawRoundedRectangle(chipRR, m_toggleChipBorderBrush.Get(), 0.9f * m_scale);
            }
            const float qInset = 2.0f * m_scale;
            const auto qRect = D2D1::RectF(
                m_toggleItem.x,
                m_toggleChipRect.top + qInset,
                m_toggleItem.x + m_toggleItem.keyWidth,
                m_toggleChipRect.bottom - qInset);
            drawKeycap(qRect, m_toggleItem.item.key, 4.0f * m_scale, keyFmt);

            const auto lblRect = D2D1::RectF(
                m_toggleItem.labelX,
                m_toggleChipRect.top,
                m_toggleItem.labelX + m_toggleItem.labelWidth + 4.0f * m_scale,
                m_toggleChipRect.bottom);
            m_renderTarget->DrawTextW(
                m_toggleItem.item.label.c_str(), static_cast<UINT32>(m_toggleItem.item.label.size()),
                labelFmt, lblRect, m_toggleChipTextBrush ? m_toggleChipTextBrush.Get() : m_labelBrush.Get());
        }
    } else {
        // 3B. Expanded 展开完整速查卡片渲染（延续同一套曜石纯黑 + 亮白字高定体系）
        ID2D1SolidColorBrush* divBrush = isHC ? m_borderBrush.Get() : m_dividerBrush.Get();
        if (m_twoColumnLayout && m_columnDividerX > m_cardRect.left && divBrush) {
            const float colDivTop = m_cardRect.top + padY + 2.0f * m_scale;
            const float colDivBottom = (m_hasToggleBadge && m_footerDividerY > colDivTop)
                ? (m_footerDividerY - 8.0f * m_scale)
                : (m_cardRect.bottom - padY - 2.0f * m_scale);
            if (colDivBottom > colDivTop) {
                m_renderTarget->DrawLine(
                    D2D1::Point2F(m_columnDividerX, colDivTop),
                    D2D1::Point2F(m_columnDividerX, colDivBottom),
                    divBrush, 1.0f * m_scale);
            }
        }

        const float keyHeight = ShortcutHintStyle::BaseKeyHeight * m_scale;
        const float keyCornerR = ShortcutHintStyle::BaseKeyCornerRadius * m_scale;
        const float labelGap = ShortcutHintStyle::BaseLabelGap * m_scale;

        for (const auto& positioned : m_items) {
            const auto keyFaceRect = D2D1::RectF(
                positioned.x, positioned.y,
                positioned.x + positioned.keyWidth, positioned.y + keyHeight);
            drawKeycap(keyFaceRect, positioned.item.key, keyCornerR, m_keyFormat.Get());

            const float labelStartX = positioned.labelX > 0.0f
                ? positioned.labelX
                : (positioned.x + positioned.keyWidth + labelGap);
            const auto labelRect = D2D1::RectF(
                labelStartX, positioned.y,
                labelStartX + positioned.labelWidth + 6.0f * m_scale, positioned.y + keyHeight);
            m_renderTarget->DrawTextW(
                positioned.item.label.c_str(), static_cast<UINT32>(positioned.item.label.size()),
                m_labelFormat.Get(), labelRect, m_labelBrush.Get());
        }

        // 页脚极简「? 收起为极简条」引导芯片
        if (m_hasToggleBadge && m_footerDividerY > m_cardRect.top) {
            if (divBrush) {
                const float hPad = ShortcutHintStyle::BaseHorizontalPadding * m_scale;
                m_renderTarget->DrawLine(
                    D2D1::Point2F(m_cardRect.left + hPad, m_footerDividerY),
                    D2D1::Point2F(m_cardRect.right - hPad, m_footerDividerY),
                    divBrush, 1.0f * m_scale);
            }
            IDWriteTextFormat* cKeyFmt = m_compactKeyFormat ? m_compactKeyFormat.Get() : m_keyFormat.Get();
            IDWriteTextFormat* cLblFmt = m_compactLabelFormat ? m_compactLabelFormat.Get() : m_labelFormat.Get();
            const float chipR = kCompactChipCornerRadius * m_scale;
            const auto chipRR = D2D1::RoundedRect(m_toggleChipRect, chipR, chipR);
            if (m_toggleChipBgBrush) {
                m_renderTarget->FillRoundedRectangle(chipRR, m_toggleChipBgBrush.Get());
            }
            if (m_toggleChipBorderBrush) {
                m_renderTarget->DrawRoundedRectangle(chipRR, m_toggleChipBorderBrush.Get(), 0.9f * m_scale);
            }
            const float qInset = 2.0f * m_scale;
            const auto qRect = D2D1::RectF(
                m_toggleItem.x,
                m_toggleChipRect.top + qInset,
                m_toggleItem.x + m_toggleItem.keyWidth,
                m_toggleChipRect.bottom - qInset);
            drawKeycap(qRect, m_toggleItem.item.key, 4.0f * m_scale, cKeyFmt);

            const auto lblRect = D2D1::RectF(
                m_toggleItem.labelX,
                m_toggleChipRect.top,
                m_toggleItem.labelX + m_toggleItem.labelWidth + 6.0f * m_scale,
                m_toggleChipRect.bottom);
            m_renderTarget->DrawTextW(
                m_toggleItem.item.label.c_str(), static_cast<UINT32>(m_toggleItem.item.label.size()),
                cLblFmt, lblRect, m_toggleChipTextBrush ? m_toggleChipTextBrush.Get() : m_labelBrush.Get());
        }
    }

    const HRESULT drawResult = m_renderTarget->EndDraw();
    if (SUCCEEDED(drawResult)) {
        POINT source{0, 0};
        SIZE size{m_width, m_height};
        POINT destination{
            static_cast<LONG>(std::lround(m_animX)),
            static_cast<LONG>(std::lround(m_animY))
        };
        const BYTE curAlpha = static_cast<BYTE>(std::clamp<int>(
            static_cast<int>(std::lround(m_animAlpha)), 0, 255));
        m_currentLayeredAlpha.store(curAlpha, std::memory_order_release);
        BLENDFUNCTION blend{AC_SRC_OVER, 0, curAlpha, AC_SRC_ALPHA};
        UpdateLayeredWindow(m_hwnd, screen, &destination, &size, memory,
                            &source, 0, &blend, ULW_ALPHA);
    }
    SelectObject(memory, previous);
    DeleteObject(bitmap);
    DeleteDC(memory);
    ReleaseDC(nullptr, screen);

    if (drawResult == D2DERR_RECREATE_TARGET) {
        discardResources();
        if (retryDepth < 1 && createResources(m_scale)) {
            render(retryDepth + 1);
        }
    }
}

void ShortcutHintOverlay::discardResources() {
    m_scratchBrush.Reset();
    m_sheenBrush.Reset();
    m_accentBrush.Reset();
    m_headerBrush.Reset();
    m_toggleChipTextBrush.Reset();
    m_toggleChipBorderBrush.Reset();
    m_toggleChipBgBrush.Reset();
    m_dividerBrush.Reset();
    m_labelBrush.Reset();
    m_keyTextBrush.Reset();
    m_keyBorderBrush.Reset();
    m_keyBevelBrush.Reset();
    m_keyBrush.Reset();
    m_borderBrush.Reset();
    m_outerBorderBrush.Reset();
    m_panelBrush.Reset();
    m_badgeFormat.Reset();
    m_headerFormat.Reset();
    m_compactLabelFormat.Reset();
    m_compactKeyFormat.Reset();
    m_labelFormat.Reset();
    m_keyFormat.Reset();
    m_renderTarget.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
}

void ShortcutHintOverlay::reloadTheme() {
    if (!isVisible()) return;
    discardResources();
    if (createResources(m_scale)) {
        render();
    }
}

void ShortcutHintOverlay::hide() {
    m_hasContext.store(false, std::memory_order_release);
    // 隐藏退出时自动复位为默认极简胶囊态与满清晰透明度，避免下次截图残留展开大卡片
    m_expanded.store(false, std::memory_order_release);
    m_targetLayeredAlpha.store(kOpaqueLayeredAlpha, std::memory_order_release);
    m_currentLayeredAlpha.store(kOpaqueLayeredAlpha, std::memory_order_release);
    m_animAlpha = static_cast<float>(kOpaqueLayeredAlpha);
    {
        std::lock_guard<std::mutex> lock(m_avoidMutex);
        m_avoidObstacles.clear();
    }
    HWND currentHwnd = m_hwnd;
    if (currentHwnd && IsWindow(currentHwnd) &&
        GetWindowThreadProcessId(currentHwnd, nullptr) != GetCurrentThreadId()) {
        ShowWindowAsync(currentHwnd, SW_HIDE);
        PostMessageW(currentHwnd, WM_APP + 1, 0, 0);
        if (tools3000::core::MainThreadDispatcher::instance().isInitialized()) {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                if (!ShortcutHintOverlay::instance().isVisible()) {
                    ShortcutHintOverlay::instance().hide();
                }
            });
        }
        return;
    }
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            ShortcutHintOverlay::instance().hide();
        });
        return;
    }
    m_observedOwnerActive = false;
    m_hasTrackedCursor = false;
    m_animating.store(false, std::memory_order_release);
    if (m_hwnd && !IsWindow(m_hwnd)) {
        m_hwnd = nullptr;
    }
    m_items.clear();
    m_compactDotXs.clear();
    m_hasToggleBadge = false;
    discardResources();
    if (m_hwnd) {
        HWND hwndToDestroy = m_hwnd;
        m_hwnd = nullptr;
        KillTimer(hwndToDestroy, kWatchdogTimerId);
        KillTimer(hwndToDestroy, kAnimTimerId);
        tools3000::core::accessibility::hideOverlay(hwndToDestroy);
        ShowWindow(hwndToDestroy, SW_HIDE);
        DestroyWindow(hwndToDestroy);
    }
    if (m_module) {
        UnregisterClassW(WindowClass, m_module);
        m_module = nullptr;
    }
}

std::vector<tools3000::core::accessibility::OverlayUiaAction>
ShortcutHintOverlay::accessibilityActions() const {
    std::vector<tools3000::core::accessibility::OverlayUiaAction> actions;
    if (!m_hwnd || m_items.empty()) return actions;
    const RECT window = getBounds();
    const float labelGap = (m_compactLayout ? kCompactLabelGap : ShortcutHintStyle::BaseLabelGap) * m_scale;
    const float itemHeight = (m_compactLayout ? kCompactKeyHeight : ShortcutHintStyle::BaseKeyHeight) * m_scale;
    actions.reserve(m_items.size());
    for (std::size_t index = 0; index < m_items.size(); ++index) {
        const auto& item = m_items[index];
        const LONG left = window.left + static_cast<LONG>(std::lround(item.x));
        const LONG top = window.top + static_cast<LONG>(std::lround(item.y));
        const LONG right = left + static_cast<LONG>(std::lround(item.keyWidth + labelGap + item.labelWidth));
        const LONG bottom = top + static_cast<LONG>(std::lround(itemHeight));
        actions.push_back({
            L"Tools3000.ShortcutHint." + std::to_wstring(index),
            item.item.key + L"：" + item.item.label,
            L"Contextual keyboard shortcut", item.item.key,
            {left, top, right, bottom}, true, false,
            tools3000::core::accessibility::OverlayUiaActionRole::Text, 0, 0,
        });
    }
    return actions;
}

LRESULT CALLBACK ShortcutHintOverlay::wndProc(
    HWND hwnd, UINT message, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "ShortcutHintOverlay::wndProc", hwnd, message, wParam, lParam,
        [&]() -> LRESULT {
            auto* overlay = reinterpret_cast<ShortcutHintOverlay*>(
                GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (message == WM_NCCREATE) {
        const auto create = reinterpret_cast<CREATESTRUCTW*>(lParam);
        overlay = static_cast<ShortcutHintOverlay*>(create->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(overlay));
    }
    if (message == WM_APP + 1) {
        if (overlay && !overlay->m_hasContext.load(std::memory_order_acquire)) {
            overlay->hide();
        }
        return 0;
    }
    if (message == WM_TIMER && wParam == kAnimTimerId) {
        if (!overlay || !overlay->m_hasContext.load(std::memory_order_acquire) ||
            !overlay->m_animating.load(std::memory_order_acquire)) {
            KillTimer(hwnd, kAnimTimerId);
            if (overlay) overlay->m_animating.store(false, std::memory_order_release);
            return 0;
        }
        const ULONGLONG now = GetTickCount64();
        const float dtSec = (overlay->m_lastAnimTick > 0 && now >= overlay->m_lastAnimTick)
            ? static_cast<float>(now - overlay->m_lastAnimTick) * 0.001f
            : 0.016f;
        overlay->m_lastAnimTick = now;
        overlay->advanceAnimation(dtSec);
        return 0;
    }
    if (message == WM_TIMER && wParam == kWatchdogTimerId) {
        if (!overlay || !overlay->m_hasContext.load(std::memory_order_acquire)) {
            KillTimer(hwnd, kWatchdogTimerId);
            KillTimer(hwnd, kAnimTimerId);
            if (overlay) overlay->hide();
            return 0;
        }
        const bool ownerActiveNow = overlay->checkOwnerActive(overlay->m_context);
        if (!overlay->m_observedOwnerActive && ownerActiveNow) {
            overlay->m_observedOwnerActive = true;
        } else if ((overlay->hasExplicitCheckerFor(overlay->m_context) || overlay->m_observedOwnerActive) && !ownerActiveNow) {
            overlay->hide();
            return 0;
        }
        POINT curPt{};
        if (GetCursorPos(&curPt)) {
            const bool movedSinceInit = (overlay->m_initialCursorPos.x == LONG_MIN) ||
                (std::abs(curPt.x - overlay->m_initialCursorPos.x) > 4) ||
                (std::abs(curPt.y - overlay->m_initialCursorPos.y) > 4);
            if (movedSinceInit || overlay->m_hasTrackedCursor) {
                if (!overlay->m_hasTrackedCursor ||
                    std::abs(curPt.x - overlay->m_trackedCursorPos.x) > 2 ||
                    std::abs(curPt.y - overlay->m_trackedCursorPos.y) > 2) {
                    overlay->m_hasTrackedCursor = true;
                    overlay->m_trackedCursorPos = curPt;
                    // 光标自由移动仅驱动原地平滑近场透视淡隐，绝不触发胶囊满屏跳动逃逸 (#509)
                    overlay->updateProximityFadeTarget(/*allowAnimate=*/true);
                }
            }
        }
        return 0;
    }
    if (message == WM_CLOSE) {
        if (overlay && overlay->m_hwnd == hwnd) {
            overlay->hide();
        } else {
            KillTimer(hwnd, kWatchdogTimerId);
            KillTimer(hwnd, kAnimTimerId);
            tools3000::core::accessibility::hideOverlay(hwnd);
            ShowWindow(hwnd, SW_HIDE);
            DestroyWindow(hwnd);
        }
        return 0;
    }
    if (message == WM_GETOBJECT) {
        return tools3000::core::accessibility::respondToOverlayUiaGetObject(
            hwnd, wParam, lParam,
            {L"Tools3000.ShortcutHints", L"Contextual Tools3000 keyboard shortcut guide",
             tools3000::core::accessibility::OverlayUiaRole::Text, true},
            overlay ? overlay->accessibilityActions()
                    : std::vector<tools3000::core::accessibility::OverlayUiaAction>{});
    }
    if (message == WM_NCDESTROY) {
        if (overlay && overlay->m_hwnd == hwnd) {
            overlay->m_hwnd = nullptr;
            overlay->m_hasContext.store(false, std::memory_order_release);
            overlay->m_observedOwnerActive = false;
            overlay->m_animating.store(false, std::memory_order_release);
        }
        tools3000::core::accessibility::disconnectOverlayUiaProvider(hwnd);
    }
    if (overlay && (message == WM_SETTINGCHANGE || message == WM_THEMECHANGED ||
                    message == WM_SYSCOLORCHANGE)) {
        overlay->discardResources();
        if (overlay->createResources(overlay->m_scale)) overlay->render();
        return 0;
    }
    if (overlay && overlay->m_hasContext.load(std::memory_order_acquire) &&
        (message == WM_DPICHANGED || message == WM_DISPLAYCHANGE)) {
        if ((overlay->hasExplicitCheckerFor(overlay->m_context) || overlay->m_observedOwnerActive) &&
            !overlay->checkOwnerActive(overlay->m_context)) {
            overlay->hide();
            return 0;
        }
        POINT anchor{
            (overlay->m_workArea.left + overlay->m_workArea.right) / 2,
            (overlay->m_workArea.top + overlay->m_workArea.bottom) / 2};
        if (message == WM_DPICHANGED && lParam) {
            const auto* suggested = reinterpret_cast<const RECT*>(lParam);
            anchor = {(suggested->left + suggested->right) / 2,
                      (suggested->top + suggested->bottom) / 2};
        }
        const auto context = overlay->m_context;
        overlay->m_hasContext.store(false, std::memory_order_release);
        overlay->show(context, anchor);
        return 0;
    }
    if (message == WM_NCHITTEST) return HTTRANSPARENT;
    if (message == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(hwnd, message, wParam, lParam);
        });
}

}  // namespace tools3000::capture
