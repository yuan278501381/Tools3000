#include "capture/CaptureBindings.h"
#include "capture/CaptureToolbarLayout.h"
#include "core/i18n/UiI18n.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureTextEditor.h"
#include "capture/MarkupFontCatalog.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/CaptureActionShortcutsConfig.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/WatermarkRenderer.h"

#include "core/config/ConfigManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <mutex>
#include <unordered_set>
#include <utility>
#include <vector>
#include <format>

namespace tools3000::capture {
namespace {

struct ButtonSpec {
    ToolbarCommand command = ToolbarCommand::SelectTool;
    MarkupTool tool = MarkupTool::Rectangle;
    MarkupColor color = MarkupColor::Red();
    std::wstring label;
    float baseWidth = 30.0f;
    int intParam = 0;
    LineStyle lineStyleParam = LineStyle::Solid;
    ArrowStyle arrowStyleParam = ArrowStyle::Standard;
    bool boolParam = false;
    bool hasDropdown = false;
    bool isSecondary = false;
    bool isSeparatorBefore = false;
    std::wstring tooltipHint;
    bool joinWithPrev = false;
};

bool useChineseLabels() {
    return tools3000::core::isUiLanguageChinese();
}

struct CachedToolbarCustomConfig {
    uint64_t version = 0;
    std::vector<std::string> order;
    std::unordered_set<std::string> hidden;
};

void loadCachedToolbarCustomConfig(std::vector<std::string>& outOrder,
                                   std::unordered_set<std::string>& outHidden) {
    static std::mutex s_cacheMutex;
    static CachedToolbarCustomConfig s_cache;
    const uint64_t curVer = tools3000::core::ConfigManager::instance().version();
    std::lock_guard lock(s_cacheMutex);
    if (s_cache.version != curVer || s_cache.order.empty()) {
        s_cache.order = loadCaptureToolbarOrderFromConfig();
        const auto hiddenList = loadCaptureToolbarHiddenFromConfig();
        s_cache.hidden.clear();
        s_cache.hidden.reserve(hiddenList.size() * 2 + 4);
        for (const auto& id : hiddenList) {
            s_cache.hidden.insert(id);
        }
        s_cache.version = curVer;
    }
    outOrder = s_cache.order;
    outHidden = s_cache.hidden;
}

bool makePrimaryButtonSpecForId(std::string_view id,
                                const CaptureState& state,
                                bool sepBefore,
                                ButtonSpec& out) {
    if (id == "rect") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "ellipse") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Ellipse, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "line") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Line, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "spotlight") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Spotlight, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "pen") {
        out = {ToolbarCommand::SelectTool,
               state.resolvePenSlotTool(),
               {}, L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "arrow") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Arrow, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "text") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Text, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "number") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Number, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "magnifier") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Magnifier, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "mosaic") {
        out = {ToolbarCommand::SelectTool, state.resolvePrivacySlotTool(),
               {}, L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "inpaint") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Inpaint, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "eraser") {
        out = {ToolbarCommand::SelectTool, MarkupTool::Eraser, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "undo") {
        out = {ToolbarCommand::Undo, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "redo") {
        out = {ToolbarCommand::Redo, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "ocr") {
        out = {ToolbarCommand::ExtractText, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "translate") {
        out = {ToolbarCommand::Translate, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "qrcode") {
        out = {ToolbarCommand::ScanQrCode, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, state.qrResultPopup.visible, false, false, sepBefore};
        return true;
    }
    if (id == "pin") {
        out = {ToolbarCommand::PinWindow, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "scroll") {
        if (state.isLongImageMode()) return false;
        out = {ToolbarCommand::ScrollCapture, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "record") {
        if (state.isLongImageMode()) return false;
        out = {ToolbarCommand::StartRecord, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "beauty") {
        out = {ToolbarCommand::ToggleBeautyShell, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, state.beautyShell.enabled, false, false, sepBefore};
        return true;
    }
    if (id == "watermark") {
        const bool wmOn = WatermarkRenderer::isGlobalCaptureWatermarkEnabled();
        out = {ToolbarCommand::ToggleCaptureWatermark, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, wmOn, false, false, sepBefore};
        return true;
    }
    if (id == "aspect_ratio") {
        out = {ToolbarCommand::ToggleAspectRatioPopup, MarkupTool::Rectangle, {}, L"", 32.0f,
               static_cast<int>(state.aspectRatio), LineStyle::Solid, ArrowStyle::Standard,
               state.aspectRatio != AspectRatioPreset::Free || state.aspectRatioPopup.visible,
               false, false, sepBefore};
        return true;
    }
    if (id == "copy") {
        out = {ToolbarCommand::Copy, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    if (id == "save") {
        out = {ToolbarCommand::QuickSave, MarkupTool::Rectangle, {}, L"", 32.0f, 0,
               LineStyle::Solid, ArrowStyle::Standard, false, false, false, sepBefore};
        return true;
    }
    return false;
}

// 1. 主工具栏规格
std::vector<ButtonSpec> primaryButtonSpecs(const CaptureState& state, bool zh) {
    if (state.mode == OverlayMode::RecordRegion) {
        std::vector<ButtonSpec> specs;
        // 0. 录屏范围常驻切换芯片（区域录 / 窗口录 / 全屏录 ▾，始终可见、随时一键切换）
        const bool isWindowLocked = state.recordSetup.lockTargetWindow &&
                                    state.recordSetup.targetWindowHwnd != nullptr &&
                                    IsWindow(state.recordSetup.targetWindowHwnd);
        const bool isFullscreen = (!isWindowLocked && state.recordSetup.scopeMode == RecordScopeMode::Fullscreen);
        const std::wstring modeLabel = isWindowLocked
            ? tools3000::core::trWCstrFor(zh, L"窗口录", L"Window")
            : (isFullscreen
                ? tools3000::core::trWCstrFor(zh, L"全屏录", L"Screen")
                : tools3000::core::trWCstrFor(zh, L"区域录", L"Region"));
        specs.push_back({
            ToolbarCommand::RecordToggleWindowLock, MarkupTool::Rectangle, {},
            modeLabel,
            zh ? 68.0f : 72.0f, isWindowLocked ? 1 : (isFullscreen ? 2 : 0),
            LineStyle::Solid, ArrowStyle::Standard,
            isWindowLocked || isFullscreen, true, false, false,
            state.recordSetup.targetWindowTitle
        });
        // 1. 录制格式 (MP4 / HEVC / WebM / GIF) — 留足充裕水平呼吸内边距
        const std::wstring fmtLabel = (state.recordSetup.format == RecordFormat::GIF) ? L"GIF"
            : (state.recordSetup.format == RecordFormat::MP4_H265 ? L"HEVC"
            : (state.recordSetup.format == RecordFormat::WebM_VP9 ? L"WebM" : L"MP4"));
        specs.push_back({
            ToolbarCommand::RecordToggleFormat, MarkupTool::Rectangle, {},
            fmtLabel,
            54.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, false
        });

        // 2. 录制帧率 (15 / 30 / 60 fps)
        specs.push_back({
            ToolbarCommand::RecordCycleFps, MarkupTool::Rectangle, {},
            std::format(L"{} fps", state.recordSetup.fps),
            62.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, false
        });

        // 3. 码率/画质选择 (4 / 8 / 16 / 32 Mbps)
        const int dispBitrate = state.recordSetup.bitrateMbps > 0
            ? state.recordSetup.bitrateMbps
            : recordQualityLevelToBitrateMbps(state.recordSetup.qualityLevel);
        std::wstring qText = std::format(L"{}M", dispBitrate);
        specs.push_back({
            ToolbarCommand::RecordCycleQuality, MarkupTool::Rectangle, {},
            qText,
            50.0f, state.recordSetup.qualityLevel, LineStyle::Solid, ArrowStyle::Standard, false, false, false, false
        });

        // 4. 单次会话「本次进入演播室」紧凑图标开关 (仅覆盖本次录制，不改全局默认配置)
        const bool isGifFormat = (state.recordSetup.format == RecordFormat::GIF);
        specs.push_back({
            ToolbarCommand::RecordToggleStudio, MarkupTool::Rectangle, {},
            L"", 32.0f, isGifFormat ? 1 : 0, LineStyle::Solid, ArrowStyle::Standard,
            state.recordSetup.studioMode && !isGifFormat, false, false, true // separator
        });

        // 5. 录后输出模式与镜头点击效果切换 (原样直出 / 无效果 / 点击波纹 / 自动运镜 / 波纹+运镜)
        const bool autoZoomOn = state.recordSetup.studioMode && (state.recordSetup.zoomEffectMode != 0);
        std::wstring clickText;
        if (!state.recordSetup.studioMode) {
            clickText = tools3000::core::trWCstrFor(zh, L"原样直出", L"Raw Direct");
        } else if (autoZoomOn && state.recordSetup.showClickEffects) {
            clickText = tools3000::core::trWCstrFor(zh, L"波纹+运镜", L"Ripple+Zoom");
        } else if (autoZoomOn) {
            clickText = tools3000::core::trWCstrFor(zh, L"自动运镜", L"Auto Zoom");
        } else if (state.recordSetup.showClickEffects) {
            clickText = tools3000::core::trWCstrFor(zh, L"点击波纹", L"Click Ripple");
        } else {
            clickText = tools3000::core::trWCstrFor(zh, L"演播室·无特效", L"Studio · Raw");
        }
        specs.push_back({
            ToolbarCommand::RecordCycleClickEffect, MarkupTool::Rectangle, {},
            clickText,
            zh ? 98.0f : 108.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            state.recordSetup.studioMode && (state.recordSetup.showClickEffects || autoZoomOn),
            false, false, false
        });

        // 5. 按键回显 (Keycast) — 标准 32x32 正圆角方形热区
        specs.push_back({
            ToolbarCommand::RecordToggleKeycast, MarkupTool::Rectangle, {},
            L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            state.recordSetup.includeKeycast, false, false, false
        });

        // 6. 系统声音 (GIF 格式下置灰/不可选)
        specs.push_back({
            ToolbarCommand::RecordToggleSystemAudio, MarkupTool::Rectangle, {},
            L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            state.recordSetup.captureSystemAudio && state.recordSetup.format != RecordFormat::GIF,
            false, false, true // separator
        });

        // 7. 麦克风一体化分体双舱胶囊 [ 图标开关 | ▾ 选择来源 ] (GIF 格式下置灰/不可选)
        std::wstring micHint = tools3000::core::trWCstrFor(zh, L"系统默认", L"System Default");
        if (state.recordSetup.microphoneDeviceId.empty()) {
            if (!state.recordSetup.cachedDefaultMicName.empty()) {
                const std::wstring defShort = state.recordSetup.cachedDefaultMicName.size() > 16
                    ? (state.recordSetup.cachedDefaultMicName.substr(0, 15) + L"…")
                    : state.recordSetup.cachedDefaultMicName;
                micHint = zh
                    ? std::format(L"系统默认 · {}", defShort)
                    : std::format(L"Default · {}", defShort);
            }
        } else {
            micHint = tools3000::core::trWCstrFor(zh, L"已选外接设备", L"Custom Device");
            for (const auto& kv : state.recordSetup.cachedMicDevices) {
                if (kv.first == state.recordSetup.microphoneDeviceId && !kv.second.empty()) {
                    micHint = kv.second.size() > 20 ? (kv.second.substr(0, 19) + L"…") : kv.second;
                    break;
                }
            }
        }
        // intParam = 1 表示用户显式锁定了特定外接/独立麦克风（非系统默认），渲染微晶角标提示
        const int explicitMicFlag = (!state.recordSetup.microphoneDeviceId.empty() &&
                                     state.recordSetup.format != RecordFormat::GIF) ? 1 : 0;
        specs.push_back({
            ToolbarCommand::RecordToggleMicrophone, MarkupTool::Rectangle, {},
            L"", 30.0f, explicitMicFlag, LineStyle::Solid, ArrowStyle::Standard,
            state.recordSetup.captureMicrophone && state.recordSetup.format != RecordFormat::GIF,
            false, false, false, micHint, false
        });
        specs.push_back({
            ToolbarCommand::RecordSelectMicSource, MarkupTool::Rectangle, {},
            L"", 18.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            state.dropdownMenu.type == DropdownType::RecordMicSource && state.recordSetup.format != RecordFormat::GIF,
            false, false, false, micHint, true
        });

        // 7.5 录屏高级快捷设置菜单 (缩放效果 / 录制倒计时 / 隐藏桌面图标 / 隐藏任务栏 / 打字自动缩放 / 人声降噪 / 更多设置)
        specs.push_back({
            ToolbarCommand::RecordToggleSettingsMenu, MarkupTool::Rectangle, {},
            L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            state.dropdownMenu.type == DropdownType::RecordMoreSettings,
            false, false, false
        });

        // 8. 取消按钮
        specs.push_back({
            ToolbarCommand::Cancel, MarkupTool::Rectangle, {},
            L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            false, false, false, true // separator
        });

        // 9. 正式开始录制 (纯矢量双层呼吸圆点 + 居中标签，摒弃高低错位的字体符号 ●)
        specs.push_back({
            ToolbarCommand::RecordStartConfirm, MarkupTool::Rectangle, {},
            tools3000::core::trWCstrFor(zh, L"开始录制", L"Start"),
            zh ? 98.0f : 84.0f, 0, LineStyle::Solid, ArrowStyle::Standard,
            true, false, false, false
        });

        return specs;
    }

    std::vector<ButtonSpec> specs;
    std::vector<std::string> order;
    std::unordered_set<std::string> hidden;
    loadCachedToolbarCustomConfig(order, hidden);

    specs.reserve(order.size() + 2);
    int prevGroup = -1;
    for (const auto& id : order) {
        if (hidden.contains(id)) {
            continue;
        }
        const int curGroup = captureToolbarToolGroup(id);
        if (curGroup < 0) {
            continue;
        }
        const bool sepBefore = (!specs.empty() && curGroup != prevGroup);
        ButtonSpec sp{};
        if (!makePrimaryButtonSpecForId(id, state, sepBefore, sp)) {
            continue;
        }
        specs.push_back(std::move(sp));
        prevGroup = curGroup;
    }

    // 永久锁定不可隐藏且固定最右端：现场自定义、取消与确认（若紧邻前一项不属于组 3 输出交付组，则自动补 1 条分隔线）
    const bool tailSepBefore = (!specs.empty() && prevGroup != 3);
    specs.push_back({ToolbarCommand::ToggleToolbarCustomizer, MarkupTool::Rectangle, {}, L"", 30.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, tailSepBefore});
    specs.push_back({ToolbarCommand::Cancel, MarkupTool::Rectangle, {}, L"", 32.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, false});
    specs.push_back({ToolbarCommand::Confirm, MarkupTool::Rectangle, {}, L"", 36.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, false, false});

    if (!specs.empty()) specs.front().isSeparatorBefore = false;
    return specs;
}

// 2. 二级属性栏规格（根据 currentTool 动态变幻，或单独展示美化外壳导出菜单栏）
std::vector<ButtonSpec> secondaryButtonSpecs(const CaptureState& state, bool zh) {
    if (state.mode == OverlayMode::RecordRegion ||
        (!state.isMarkupToolActive && !state.beautyShell.enabled)) {
        return {};
    }

    static const std::array colors{
        MarkupColor::Red(), MarkupColor::Orange(), MarkupColor::Yellow(),
        MarkupColor::Green(), MarkupColor::Blue(), MarkupColor::Black(), MarkupColor::White(),
    };

    std::vector<ButtonSpec> specs;

    auto appendColorPalette = [&](MarkupTool tool) {
        const MarkupColor refColor = state.resolveActivePaletteColor(tool);

        bool needSepBeforeFirst = (tool == MarkupTool::Text ||
                                   tool == MarkupTool::Arrow ||
                                   tool == MarkupTool::Rectangle ||
                                   tool == MarkupTool::Ellipse ||
                                   tool == MarkupTool::Line ||
                                   tool == MarkupTool::Spotlight ||
                                   tool == MarkupTool::Number ||
                                   tool == MarkupTool::Magnifier ||
                                   tool == MarkupTool::Pen ||
                                   tool == MarkupTool::Highlight);

        // 1. 若当前通道支持关闭（矩形/椭圆边框与填充、文字描边/外框/背景填充），最左侧前置「∅ 无色/关闭」块
        if (state.canClearActiveColorChannel(tool)) {
            bool isCurrentlyOff = false;
            if (tool == MarkupTool::Rectangle || tool == MarkupTool::Ellipse) {
                isCurrentlyOff = (state.currentShapeColorChannel == 1)
                    ? !state.effectiveShapeFillEnabled(tool)
                    : !state.effectiveShapeBorderEnabled(tool);
            } else if (tool == MarkupTool::Text) {
                const bool isActiveText = (state.activeElement && state.activeElement->tool == MarkupTool::Text);
                const bool isCurved = isActiveText ? state.activeElement->isCurvedText : state.currentCurvedTextMode;
                if (state.currentTextColorTarget == TextColorTarget::Outline) {
                    isCurrentlyOff = !(isActiveText ? state.activeElement->textOutline : state.currentTextOutline);
                } else if (state.currentTextColorTarget == TextColorTarget::BoxBorder) {
                    isCurrentlyOff = isCurved
                        ? !(isActiveText ? state.activeElement->curvedTextShowPath : state.currentCurvedTextShowPath)
                        : !(isActiveText ? state.activeElement->textBoxBorder : state.currentTextBoxBorder);
                } else if (state.currentTextColorTarget == TextColorTarget::BoxFill) {
                    isCurrentlyOff = !(isActiveText ? (state.activeElement->textBoxFill || state.activeElement->fill)
                                                    : (state.currentTextBoxFill || state.currentFillMode));
                }
            }
            specs.push_back({ToolbarCommand::ClearColorChannel, tool, MarkupColor::Auto(), L"", 22.0f, 0,
                             LineStyle::Solid, ArrowStyle::Standard, isCurrentlyOff, false, true, needSepBeforeFirst});
            needSepBeforeFirst = false;
        }

        // 2. 文字描边通道选中时，紧跟一颗 Auto 自适应反色空心双色环，方便 1 秒切回智能反色
        if (tool == MarkupTool::Text && state.currentTextColorTarget == TextColorTarget::Outline) {
            const bool isActiveText = (state.activeElement && state.activeElement->tool == MarkupTool::Text);
            const bool isAutoSelected = (isActiveText ? state.activeElement->textOutline : state.currentTextOutline) &&
                                        (isActiveText ? state.activeElement->textOutlineColor.isAuto() : state.currentTextOutlineColor.isAuto());
            specs.push_back({ToolbarCommand::SelectTextOutlineColor, tool, MarkupColor::Auto(), L"", 22.0f, 0,
                             LineStyle::Solid, ArrowStyle::Standard, isAutoSelected, false, true, needSepBeforeFirst});
            needSepBeforeFirst = false;
        }

        // 3. 预设颜色色块（+ 已选非预设自定义色块）
        bool firstColor = true;
        for (const auto& color : colors) {
            specs.push_back({ToolbarCommand::SelectColor, tool, color, L"", 20.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, true, firstColor ? needSepBeforeFirst : false});
            firstColor = false;
        }
        if (state.hasCustomColor) {
            bool isPreset = false;
            for (const auto& c : colors) {
                if (c.r == state.customColor.r && c.g == state.customColor.g && c.b == state.customColor.b) {
                    isPreset = true;
                    break;
                }
            }
            if (!isPreset) {
                specs.push_back({ToolbarCommand::SelectColor, tool, state.customColor, L"", 20.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
            }
        }

        // 4. 极简画家调色盘自定义取色入口（独立置于预设色块最右侧并以竖线清晰分隔，彻底实现职责分离）
        specs.push_back({ToolbarCommand::ChooseCustomColor, tool, refColor, L"", 28.0f, 0,
                         LineStyle::Solid, ArrowStyle::Standard, state.hasCustomColor, false, true, true});
    };

    if (state.isMarkupToolActive) {
        switch (state.currentTool) {
            case MarkupTool::Rectangle:
            case MarkupTool::Ellipse: {

                // 2. 方案二独立属性色卡（Figma / Keynote 范式）：[边框色卡 ▾] [填充色卡 ▾]
                //    每枚色卡独立呈现开启真色 / 关闭红斜杠，悬停或点击展开专属微面板（顶栏显式开关 + 颜色 + 专属精调）
                const bool borderOn = state.effectiveShapeBorderEnabled(state.currentTool);
                const bool fillOn = state.effectiveShapeFillEnabled(state.currentTool);
                const MarkupColor borderCol = state.effectiveShapeBorderColor(state.currentTool);
                const MarkupColor fillCol = state.effectiveShapeFillColor(state.currentTool);
                const int dispBorderW = state.effectiveShapeBorderWidth(state.currentTool);

                specs.push_back({ToolbarCommand::SelectColorChannel, state.currentTool, borderCol, L"", 42.0f, 0,
                                 state.currentLineStyle, ArrowStyle::Standard, borderOn, true, true, true});
                specs.push_back({ToolbarCommand::SelectColorChannel, state.currentTool, fillCol, L"", 42.0f, 1,
                                 LineStyle::Solid, ArrowStyle::Standard, fillOn, true, true, false});

                // 3. 粗细与圆角高频快捷胶囊（固定占位零布局跳动）
                specs.push_back({ToolbarCommand::CycleStrokeWidth, state.currentTool, {}, std::format(L"{}", dispBorderW), 46.0f,
                                 dispBorderW, LineStyle::Solid, ArrowStyle::Standard, false, false, true, true});
                if (state.currentTool == MarkupTool::Rectangle) {
                    const float rectRadius = (state.activeElement && state.activeElement->tool == MarkupTool::Rectangle)
                        ? state.activeElement->cornerRadius
                        : state.currentElementCornerRadius;
                    const int dispRectRad = static_cast<int>(std::round(rectRadius));
                    specs.push_back({ToolbarCommand::CycleElementCornerRadius, state.currentTool, {}, std::format(L"{}", dispRectRad), 48.0f,
                                     dispRectRad, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                }
                break;
            }

            case MarkupTool::Pen:
            case MarkupTool::Highlight: {
                specs.push_back({ToolbarCommand::SelectTool, MarkupTool::Pen, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                specs.push_back({ToolbarCommand::SelectTool, MarkupTool::Highlight, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});

                if (state.currentTool == MarkupTool::Pen) {
                    specs.push_back({ToolbarCommand::ToggleCurveMode, MarkupTool::Pen, {}, L"", 30.0f, 0, LineStyle::Solid, ArrowStyle::Standard, state.currentSmoothCurve, false, true, true});
                    specs.push_back({ToolbarCommand::ToggleLineStyleDropdown, state.currentTool, {}, L"", 38.0f, 0, state.currentLineStyle, ArrowStyle::Standard, false, true, true, false});
                    specs.push_back({ToolbarCommand::CycleStrokeWidth, state.currentTool, {}, std::format(L"{}", state.currentStrokeWidth), 46.0f, state.currentStrokeWidth, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                } else {
                    // 智能文字批注四模切换：[文字荧光笔] [文字波浪线] [文字直线] [自由矩形高亮]
                    specs.push_back({ToolbarCommand::SelectTextMarkupMode, MarkupTool::Highlight, state.currentColor, L"", 30.0f, static_cast<int>(TextMarkupMode::Highlight), LineStyle::Solid, ArrowStyle::Standard, false, false, true, true});
                    specs.push_back({ToolbarCommand::SelectTextMarkupMode, MarkupTool::Highlight, state.currentColor, L"", 30.0f, static_cast<int>(TextMarkupMode::WavyUnderline), LineStyle::Wavy, ArrowStyle::Standard, false, false, true, false});
                    specs.push_back({ToolbarCommand::SelectTextMarkupMode, MarkupTool::Highlight, state.currentColor, L"", 30.0f, static_cast<int>(TextMarkupMode::StraightUnderline), LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                    specs.push_back({ToolbarCommand::SelectTextMarkupMode, MarkupTool::Highlight, state.currentColor, L"", 30.0f, static_cast<int>(TextMarkupMode::RectRegion), LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                    if (state.currentTextMarkupMode == TextMarkupMode::WavyUnderline ||
                        state.currentTextMarkupMode == TextMarkupMode::StraightUnderline) {
                        specs.push_back({ToolbarCommand::CycleStrokeWidth, state.currentTool, {}, std::format(L"{}", state.currentStrokeWidth), 46.0f, state.currentStrokeWidth, LineStyle::Solid, ArrowStyle::Standard, false, false, true, true});
                    }
                }

                appendColorPalette(state.currentTool);
                break;
            }

            case MarkupTool::Arrow: {
                const bool isActiveArrow = (state.activeElement && state.activeElement->tool == MarkupTool::Arrow);
                const ArrowStyle effStyle = isActiveArrow ? state.activeElement->arrowStyle : state.currentArrowStyle;
                const bool isArtRibbon = CaptureState::isArtRibbonArrow(effStyle);
                const bool hideLineControls = isArtRibbon || isTaperedArrowStyle(effStyle);
                const bool effArrowShadow = isActiveArrow ? state.activeElement->textShadow : state.currentArrowShadow;
                const int dispArrowOutlineW = isActiveArrow
                    ? (state.activeElement->hasCustomOutline
                           ? std::clamp(static_cast<int>(std::round(state.activeElement->outlineThickness)), 0, 12)
                           : 0)
                    : std::clamp(state.currentArrowOutlineWidth, 0, 12);
                const bool hasAppearanceFx = effArrowShadow || (dispArrowOutlineW > 0);

                // 1. 8 种箭头样式下拉（一等入口，含空心锥形与实心锥形箭头）
                specs.push_back({ToolbarCommand::ToggleArrowStyleDropdown, MarkupTool::Arrow, {}, L"", 38.0f, 0,
                                 LineStyle::Solid, effStyle, false, true, true, false});

                // 2. 智能按需能力裁剪：渐隐弧箭/丝带曲线/空心锥形自带完整自定义轮廓，自动隐藏无效的曲线开关/线型/双端点
                if (!hideLineControls) {
                    specs.push_back({ToolbarCommand::ToggleCurveMode, MarkupTool::Arrow, {}, L"", 30.0f, 0,
                                     LineStyle::Solid, ArrowStyle::Standard, state.currentSmoothCurve, false, true, false});
                    specs.push_back({ToolbarCommand::ToggleLineStyleDropdown, MarkupTool::Arrow, {}, L"", 38.0f, 0,
                                     state.currentLineStyle, ArrowStyle::Standard, false, true, true, true});
                    specs.push_back({ToolbarCommand::ToggleStartCapDropdown, MarkupTool::Arrow, {}, L"", 38.0f,
                                     static_cast<int>(state.currentStartCap), LineStyle::Solid, ArrowStyle::Standard, false, true, true, true});
                    specs.push_back({ToolbarCommand::ToggleEndCapDropdown, MarkupTool::Arrow, {}, L"", 38.0f,
                                     static_cast<int>(state.currentEndCap), LineStyle::Solid, ArrowStyle::Standard, false, true, true, false});
                }

                // 3. 唯一箭身粗细 + [外观 ▾] 弹出微面板（柔和投影 + 箭头描边开关/粗细/颜色，默认双关，与文字样式面板同构）
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Arrow, {}, std::format(L"{}", state.currentStrokeWidth), 46.0f,
                                 state.currentStrokeWidth, LineStyle::Solid, ArrowStyle::Standard, false, false, true, !hideLineControls});
                specs.push_back({ToolbarCommand::ToggleArrowAppearanceDropdown, MarkupTool::Arrow, {}, L"", 38.0f, 0,
                                 LineStyle::Solid, ArrowStyle::Standard,
                                 (state.dropdownMenu.type == DropdownType::ArrowAppearancePanel || hasAppearanceFx), true, true, false});

                // 4. 调色板（永远直观改箭身主色，0 误改串台）
                appendColorPalette(state.currentTool);
                break;
            }

            case MarkupTool::Text: {
                const bool isActiveText = (state.activeElement && state.activeElement->tool == MarkupTool::Text);
                const bool isCurved = isActiveText ? state.activeElement->isCurvedText : state.currentCurvedTextMode;
                const std::string& activeFontUtf8 = isActiveText ? state.activeElement->fontFamily : state.currentTextFontFamily;
                const std::wstring activeFontW = CaptureTextEditor::utf8ToWide(activeFontUtf8);
                const std::wstring fontShortLabel = MarkupFontCatalog::shortDisplayName(activeFontW, zh);

                // 1. [普通 | 曲线] 二选一紧凑模式分段槽（0 新增主栏图标，无缝切换曲线文字）
                specs.push_back({ToolbarCommand::ToggleCurvedTextMode, MarkupTool::Text, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, !isCurved, false, true, false});
                specs.push_back({ToolbarCommand::ToggleCurvedTextMode, MarkupTool::Text, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, isCurved, false, true, false});

                // 2. [字体短名 ▾] 精选置顶 + 懒加载系统字体下拉
                const float fontPillW = std::clamp(static_cast<float>(fontShortLabel.size()) * (zh ? 12.0f : 7.5f) + 24.0f, 52.0f, 84.0f);
                specs.push_back({ToolbarCommand::ToggleTextFontDropdown, MarkupTool::Text, {}, fontShortLabel, fontPillW, 0, LineStyle::Solid, ArrowStyle::Standard, state.dropdownMenu.type == DropdownType::TextFontFamily, true, true, true});

                // 3. [字号] 无级调节胶囊（始终以 DPI 无关的逻辑 DIP 展示，杜绝高分屏下显示物理像素误导用户）
                const int cfgFontSize = std::clamp(
                    static_cast<int>(std::round(tools3000::core::ConfigManager::instance().get<double>(
                        "/capture/markup/text/fontSize", static_cast<double>(kDefaultTextLogicalFontSize)))),
                    10, 144);
                int displayFontSize = (state.currentStrokeWidth >= 10) ? state.currentStrokeWidth : cfgFontSize;
                if (isActiveText && state.activeElement->fontSize > 0.0f) {
                    const float elemDpi = resolveElementDpiScale(
                        state.activeElement->dpiScale > 0.0f ? state.activeElement->dpiScale : state.dpiScale);
                    displayFontSize = std::clamp(
                        static_cast<int>(std::round(resolveLogicalFontSizeFromPhysical(state.activeElement->fontSize, elemDpi))),
                        10, 144);
                }
                const float fontBtnWidth = (displayFontSize >= 100) ? 52.0f : 44.0f;
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Text, {}, std::format(L"{}", displayFontSize), fontBtnWidth, displayFontSize, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});

                // 4. 方案二独立四通道属性色卡：[字色A ▾] [描边A ▾] [外框/底线 ▾] [填充 ▾]
                //    每枚色卡自带开关真色 / 关闭红斜杠 + 专属微面板（开关 + 10色块 + 粗细/透明度/线型/圆角就地调）
                const MarkupColor effTextCol = isActiveText ? state.activeElement->color : state.currentColor;
                const bool effOutlineOn = isActiveText ? state.activeElement->textOutline : state.currentTextOutline;
                const MarkupColor effOutlineCol = isActiveText ? state.activeElement->textOutlineColor : state.currentTextOutlineColor;
                const bool effBorderOn = isCurved
                    ? (isActiveText ? state.activeElement->curvedTextShowPath : state.currentCurvedTextShowPath)
                    : (isActiveText ? state.activeElement->textBoxBorder : state.currentTextBoxBorder);
                const MarkupColor effBorderCol = isActiveText ? state.activeElement->textBoxBorderColor : state.currentTextBoxBorderColor;
                const bool effFillOn = isActiveText ? (state.activeElement->textBoxFill || state.activeElement->fill) : (state.currentTextBoxFill || state.currentFillMode);
                const MarkupColor effFillCol = isActiveText ? state.activeElement->textBoxFillColor : state.currentTextBoxFillColor;

                specs.push_back({ToolbarCommand::SelectTextColorTarget, MarkupTool::Text, effTextCol, L"", 40.0f, static_cast<int>(TextColorTarget::Text), LineStyle::Solid, ArrowStyle::Standard, true, true, true, true});
                specs.push_back({ToolbarCommand::SelectTextColorTarget, MarkupTool::Text, effOutlineCol, L"", 40.0f, static_cast<int>(TextColorTarget::Outline), LineStyle::Solid, ArrowStyle::Standard, effOutlineOn, true, true, false});
                specs.push_back({ToolbarCommand::SelectTextColorTarget, MarkupTool::Text, effBorderCol, L"", 40.0f, static_cast<int>(TextColorTarget::BoxBorder), LineStyle::Solid, ArrowStyle::Standard, effBorderOn, true, true, false, isCurved ? L"curved" : L""});
                if (!isCurved) {
                    specs.push_back({ToolbarCommand::SelectTextColorTarget, MarkupTool::Text, effFillCol, L"", 40.0f, static_cast<int>(TextColorTarget::BoxFill), LineStyle::Solid, ArrowStyle::Standard, effFillOn, true, true, false});
                }

                // 5. [样式与一键预设 ▾]（粗斜下划线 / 投影 / 对齐 / 高频预设）
                specs.push_back({ToolbarCommand::ToggleTextStyleDropdown, MarkupTool::Text, {}, L"", 38.0f, 0, LineStyle::Solid, ArrowStyle::Standard, state.dropdownMenu.type == DropdownType::TextStylePanel, true, true, true});
                break;
            }

            case MarkupTool::Mosaic:
            case MarkupTool::Blur: {
                const MarkupTool effectivePrivacyTool =
                    (state.currentTool == MarkupTool::Blur || state.currentMosaicType == 1)
                        ? MarkupTool::Blur
                        : MarkupTool::Mosaic;
                const bool isFreehand = state.effectFreehandMode;
                const int displayVal = isFreehand
                    ? std::clamp(state.effectBrushWidth, 8, 64)
                    : std::clamp(state.currentStrokeWidth, 2, 32);
                specs.push_back({ToolbarCommand::SelectMosaicType, MarkupTool::Mosaic, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                specs.push_back({ToolbarCommand::SelectMosaicType, MarkupTool::Blur, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                // 形态双态芯片：[矩形框 | 自由涂抹]
                specs.push_back({ToolbarCommand::ToggleEffectBrushMode, effectivePrivacyTool, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, !isFreehand, false, true, true});
                specs.push_back({ToolbarCommand::ToggleEffectBrushMode, effectivePrivacyTool, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, isFreehand, false, true, false});
                specs.push_back({ToolbarCommand::CycleStrokeWidth, effectivePrivacyTool, {}, std::format(L"{}", displayVal), 52.0f, displayVal, LineStyle::Solid, ArrowStyle::Standard, false, true, true, true});
                break;
            }

            case MarkupTool::Inpaint: {
                const bool isFreehand = state.effectFreehandMode;
                const int displayVal = isFreehand
                    ? std::clamp(state.effectBrushWidth, 8, 64)
                    : std::clamp(state.currentStrokeWidth, 2, 32);
                specs.push_back({ToolbarCommand::ToggleEffectBrushMode, MarkupTool::Inpaint, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, !isFreehand, false, true, false});
                specs.push_back({ToolbarCommand::ToggleEffectBrushMode, MarkupTool::Inpaint, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, isFreehand, false, true, false});
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Inpaint, {}, std::format(L"{}", displayVal), 52.0f, displayVal, LineStyle::Solid, ArrowStyle::Standard, false, true, true, true});
                break;
            }

            case MarkupTool::Eraser: {
                const int displayRad = std::clamp(state.eraserRadius, 8, 60);
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Eraser, {}, std::format(L"{}", displayRad), 54.0f, displayRad, LineStyle::Solid, ArrowStyle::Standard, false, true, true, false});
                break;
            }

            case MarkupTool::Spotlight: {
                const bool isEllipse = (state.activeElement && state.activeElement->tool == MarkupTool::Spotlight)
                    ? state.activeElement->spotlightEllipse
                    : state.currentSpotlightEllipse;
                const float spotRadius = (state.activeElement && state.activeElement->tool == MarkupTool::Spotlight)
                    ? state.activeElement->cornerRadius
                    : state.currentElementCornerRadius;
                const float spotDim = (state.activeElement && state.activeElement->tool == MarkupTool::Spotlight)
                    ? state.activeElement->spotlightDimAlpha
                    : state.currentSpotlightDimAlpha;
                const bool spotBorder = (state.activeElement && state.activeElement->tool == MarkupTool::Spotlight)
                    ? state.activeElement->spotlightShowBorder
                    : state.currentSpotlightBorder;
                const int dimPct = std::clamp(static_cast<int>(std::round(spotDim * 100.0f)), 15, 85);


                // 聚光形状并排二选一分段槽：[矩形 | 椭圆]，彻底告别盲猜单图标切换
                specs.push_back({ToolbarCommand::ToggleSpotlightShape, MarkupTool::Spotlight, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, !isEllipse, false, true, true});
                specs.push_back({ToolbarCommand::ToggleSpotlightShape, MarkupTool::Spotlight, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, isEllipse, false, true, false});
                if (!isEllipse) {
                    const int dispSpotRad = static_cast<int>(std::round(spotRadius));
                    specs.push_back({ToolbarCommand::CycleElementCornerRadius, MarkupTool::Spotlight, {}, std::format(L"{}", dispSpotRad), 48.0f, dispSpotRad, LineStyle::Solid, ArrowStyle::Standard, false, false, true, true});
                }
                specs.push_back({ToolbarCommand::CycleSpotlightDim, MarkupTool::Spotlight, {}, std::format(L"{}%", dimPct), 54.0f, dimPct, LineStyle::Solid, ArrowStyle::Standard, false, false, true, isEllipse});
                specs.push_back({ToolbarCommand::ToggleFill, MarkupTool::Spotlight, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, spotBorder, false, true, false});
                appendColorPalette(MarkupTool::Spotlight);
                break;
            }

            case MarkupTool::Watermark: {
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Watermark, {}, std::format(L"{}", state.currentStrokeWidth), 46.0f, state.currentStrokeWidth, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                appendColorPalette(state.currentTool);
                break;
            }

            case MarkupTool::Line: {

                specs.push_back({ToolbarCommand::ToggleCurveMode, state.currentTool, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, !state.currentSmoothCurve, false, true, true});
                specs.push_back({ToolbarCommand::ToggleCurveMode, state.currentTool, {}, L"", 28.0f, 2, LineStyle::Solid, ArrowStyle::Standard, state.currentSmoothCurve, false, true, false});
                specs.push_back({ToolbarCommand::ToggleLineStyleDropdown, state.currentTool, {}, L"", 38.0f, 0, state.currentLineStyle, ArrowStyle::Standard, false, true, true, true});
                specs.push_back({ToolbarCommand::CycleStrokeWidth, state.currentTool, {}, std::format(L"{}", state.currentStrokeWidth), 46.0f, state.currentStrokeWidth, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});

                appendColorPalette(state.currentTool);
                break;
            }

            case MarkupTool::Number: {
                const NumberFormat dispFmt = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                    ? state.activeElement->numberFormat
                    : state.currentNumberFormat;
                const NumberBadgeShape dispShape = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                    ? state.activeElement->numberShape
                    : state.currentNumberShape;
                const bool dispHideLabel = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                    ? state.activeElement->hideNumberLabel
                    : state.currentNumberHideLabel;
                const std::wstring fmtTag = dispHideLabel
                    ? std::wstring(tools3000::core::trWCstrFor(zh, L"圆点", L"Dot"))
                    : numberFormatToolbarTag(dispFmt);
                const bool dispFill = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                    ? state.activeElement->fill
                    : ((state.currentTool == MarkupTool::Number) ? state.currentFillMode : state.fillModeForTool(MarkupTool::Number));
                specs.push_back({ToolbarCommand::ResetNumberCounter, MarkupTool::Number, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});
                // 序号形状并排二选一分段槽：[圆标 | 方标]
                specs.push_back({ToolbarCommand::ToggleNumberShape, MarkupTool::Number, {}, L"", 28.0f, static_cast<int>(NumberBadgeShape::Circle), LineStyle::Solid, ArrowStyle::Standard, dispShape == NumberBadgeShape::Circle, false, true, true});
                specs.push_back({ToolbarCommand::ToggleNumberShape, MarkupTool::Number, {}, L"", 28.0f, static_cast<int>(NumberBadgeShape::RoundedSquare), LineStyle::Solid, ArrowStyle::Standard, dispShape == NumberBadgeShape::RoundedSquare, false, true, false});
                specs.push_back({ToolbarCommand::ToggleFill, MarkupTool::Number, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, dispFill, false, true, true});
                specs.push_back({ToolbarCommand::ToggleNumberFormatDropdown, MarkupTool::Number, {}, fmtTag, 48.0f, dispHideLabel ? kNumberFormatHideLabelMenuId : static_cast<int>(dispFmt), LineStyle::Solid, ArrowStyle::Standard, false, true, true, false});
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Number, {}, std::format(L"{}", state.currentStrokeWidth), 46.0f, state.currentStrokeWidth, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});

                appendColorPalette(state.currentTool);
                break;
            }

            case MarkupTool::Magnifier: {
                const float dispScale = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier && state.activeElement->magnifierScale >= 1.1f)
                    ? state.activeElement->magnifierScale
                    : std::clamp(state.dynamicMagnifierScale, 1.5f, 6.0f);
                const int strokeVal = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                    ? std::clamp(static_cast<int>(std::round(state.activeElement->thickness)), 1, 12)
                    : std::clamp(state.currentStrokeWidth, 1, 12);
                const NumberBadgeShape shapeVal = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                    ? state.activeElement->numberShape
                    : state.currentMagnifierShape;
                const bool badgeVal = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                    ? state.activeElement->fill
                    : state.magnifierShowBadge;
                bool calloutVal = state.magnifierCalloutMode;
                if (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier) {
                    const bool unsetEnd = !state.activeElement->hasLeaderArrow &&
                                          state.activeElement->endPt.x == 0 && state.activeElement->endPt.y == 0 &&
                                          (state.activeElement->startPt.x != 0 || state.activeElement->startPt.y != 0);
                    const cv::Point lc = unsetEnd ? state.activeElement->startPt : state.activeElement->endPt;
                    calloutVal = std::hypot(static_cast<double>(lc.x - state.activeElement->startPt.x),
                                            static_cast<double>(lc.y - state.activeElement->startPt.y)) > 8.0;
                }

                const MagnifierCalloutStyle calloutStyleVal = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                    ? state.activeElement->magnifierCalloutStyle
                    : state.currentMagnifierCalloutStyle;
                auto calloutStyleShortLabel = [&](MagnifierCalloutStyle st) -> std::wstring {
                    switch (st) {
                        case MagnifierCalloutStyle::TangentFrustum: return tools3000::core::trWCstrFor(zh, L"双切线", L"Tangent");
                        case MagnifierCalloutStyle::ElbowLeader:    return tools3000::core::trWCstrFor(zh, L"折线", L"Elbow");
                        case MagnifierCalloutStyle::DashedDirect:   return tools3000::core::trWCstrFor(zh, L"虚线", L"Dashed");
                        case MagnifierCalloutStyle::CenterPointer:  return tools3000::core::trWCstrFor(zh, L"单线", L"Single");
                        default:                                    return tools3000::core::trWCstrFor(zh, L"双切线", L"Tangent");
                    }
                };

                // 1. 放大模式并排分段槽：[原位 | 引出]（仅引出模式按需展开连线样式下拉，原位模式绝不放死按钮）
                specs.push_back({ToolbarCommand::ToggleMagnifierCallout, MarkupTool::Magnifier, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, !calloutVal, false, true, false});
                specs.push_back({ToolbarCommand::ToggleMagnifierCallout, MarkupTool::Magnifier, {}, L"", 28.0f, 1, LineStyle::Solid, ArrowStyle::Standard, calloutVal, false, true, false});
                if (calloutVal) {
                    specs.push_back({ToolbarCommand::ToggleMagnifierCalloutStyleDropdown, MarkupTool::Magnifier, {}, calloutStyleShortLabel(calloutStyleVal), 56.0f, static_cast<int>(calloutStyleVal), LineStyle::Solid, ArrowStyle::Standard, false, true, true, false});
                }
                // 2. 透镜形状并排分段槽：[圆镜 | 方镜]
                specs.push_back({ToolbarCommand::ToggleNumberShape, MarkupTool::Magnifier, {}, L"", 28.0f, static_cast<int>(NumberBadgeShape::Circle), LineStyle::Solid, ArrowStyle::Standard, shapeVal == NumberBadgeShape::Circle, false, true, true});
                specs.push_back({ToolbarCommand::ToggleNumberShape, MarkupTool::Magnifier, {}, L"", 28.0f, static_cast<int>(NumberBadgeShape::RoundedSquare), LineStyle::Solid, ArrowStyle::Standard, shapeVal == NumberBadgeShape::RoundedSquare, false, true, false});
                specs.push_back({ToolbarCommand::CycleMagnifierScale, MarkupTool::Magnifier, {}, std::format(L"{:.1f}x", dispScale), 48.0f, static_cast<int>(std::round(dispScale * 10.0f)), LineStyle::Solid, ArrowStyle::Standard, false, false, true, true});
                specs.push_back({ToolbarCommand::ToggleFill, MarkupTool::Magnifier, {}, L"", 28.0f, 0, LineStyle::Solid, ArrowStyle::Standard, badgeVal, false, true, false});
                specs.push_back({ToolbarCommand::CycleStrokeWidth, MarkupTool::Magnifier, {}, std::format(L"{}", strokeVal), 46.0f, strokeVal, LineStyle::Solid, ArrowStyle::Standard, false, false, true, false});

                appendColorPalette(MarkupTool::Magnifier);
                break;
            }

            default:
                break;
        }
    }

    if (state.beautyShell.enabled && !state.isMarkupToolActive) {
        const BeautyShellStyle shellStyle = state.beautyShell.style;
        const bool isMacWindow = (shellStyle == BeautyShellStyle::MacOsWindow);
        const bool isMinimalFrame = (shellStyle == BeautyShellStyle::MinimalFrame);
        const bool isTornEdge = (shellStyle == BeautyShellStyle::TornEdge);

        // 形态切换按钮（严格四选一互斥：画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘）
        std::wstring styleName;
        float styleWidth = zh ? 94.0f : 90.0f;
        if (isMacWindow) {
            styleName = tools3000::core::trWCstrFor(zh, L"macOS 窗口", L"macOS Window");
            styleWidth = zh ? 108.0f : 128.0f;
        } else if (isMinimalFrame) {
            styleName = tools3000::core::trWCstrFor(zh, L"极简边影", L"Minimal Frame");
            styleWidth = zh ? 94.0f : 124.0f;
        } else if (isTornEdge) {
            styleName = tools3000::core::trWCstrFor(zh, L"撕裂边缘", L"Torn Edge");
            styleWidth = zh ? 94.0f : 104.0f;
        } else {
            styleName = tools3000::core::trWCstrFor(zh, L"画布衬底", L"Canvas");
            styleWidth = zh ? 94.0f : 90.0f;
        }
        specs.push_back({
            ToolbarCommand::CycleBeautyStyle, MarkupTool::Rectangle, {},
            styleName, styleWidth, static_cast<int>(shellStyle),
            LineStyle::Solid, ArrowStyle::Standard, false, true, true, !specs.empty()
        });

        if (isMacWindow) {
            // 模式 B (macOS 窗口)：仅显示窗口顶栏外观 + 圆角，自动隐藏画布背景与留白
            std::wstring macName;
            switch (state.beautyShell.macTheme) {
                case BeautyMacTheme::Light:
                    macName = tools3000::core::trWCstrFor(zh, L"浅色顶栏", L"Light Bar");
                    break;
                case BeautyMacTheme::Dark:
                    macName = tools3000::core::trWCstrFor(zh, L"深色顶栏", L"Dark Bar");
                    break;
                case BeautyMacTheme::Auto:
                default:
                    macName = tools3000::core::trWCstrFor(zh, L"自动外观", L"Auto Theme");
                    break;
            }
            const float macWidth = zh ? 88.0f : 102.0f;
            specs.push_back({
                ToolbarCommand::CycleBeautyMacTheme, MarkupTool::Rectangle, {},
                macName, macWidth, static_cast<int>(state.beautyShell.macTheme),
                LineStyle::Solid, ArrowStyle::Standard, false, true, true, false
            });
        } else if (isMinimalFrame) {
            // 模式 C (极简边影)：白底防粘连样式 + 圆角
            const int modeVal = (state.beautyShell.minimalFrameBorder ? 1 : 0) |
                                (state.beautyShell.minimalFrameShowShadow ? 2 : 0);
            std::wstring minName;
            if (modeVal == 1) {
                minName = tools3000::core::trWCstrFor(zh, L"仅边框", L"Border");
            } else if (modeVal == 2) {
                minName = tools3000::core::trWCstrFor(zh, L"仅柔影", L"Shadow");
            } else {
                minName = tools3000::core::trWCstrFor(zh, L"边框柔影", L"Framed");
            }
            const float minWidth = zh ? 84.0f : 86.0f;
            specs.push_back({
                ToolbarCommand::CycleBeautyMinimalStyle, MarkupTool::Rectangle, {},
                minName, minWidth, modeVal,
                LineStyle::Solid, ArrowStyle::Standard, false, true, true, false
            });
        } else if (isTornEdge) {
            // 模式 D (FastStone 撕裂边缘)：撕裂方向组合 + 未撕裂角圆角
            const uint8_t mask = normalizeBeautyTornEdgesMask(state.beautyShell.tornEdgesMask);
            std::wstring tornLabel;
            if (mask == kBeautyTornBottom) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"底边", L"Bottom");
            } else if (mask == kBeautyTornTop) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"顶边", L"Top");
            } else if (mask == kBeautyTornLeft) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"左边", L"Left");
            } else if (mask == kBeautyTornRight) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"右边", L"Right");
            } else if (mask == kBeautyTornTopBottom) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"上下", L"Top+Btm");
            } else if (mask == kBeautyTornLeftRight) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"左右", L"L+R");
            } else if (mask == kBeautyTornAll) {
                tornLabel = tools3000::core::trWCstrFor(zh, L"四边", L"All");
            } else {
                const int edgeCount = ((mask & kBeautyTornTop) ? 1 : 0) +
                                      ((mask & kBeautyTornBottom) ? 1 : 0) +
                                      ((mask & kBeautyTornLeft) ? 1 : 0) +
                                      ((mask & kBeautyTornRight) ? 1 : 0);
                tornLabel = zh ? std::format(L"{}边", edgeCount) : std::format(L"{} Sides", edgeCount);
            }
            const float tornWidth = zh ? 72.0f : 90.0f;
            specs.push_back({
                ToolbarCommand::CycleBeautyTornEdges, MarkupTool::Rectangle, {},
                tornLabel, tornWidth, static_cast<int>(mask),
                LineStyle::Solid, ArrowStyle::Standard, false, true, true, false
            });
        } else {
            // 模式 A (画布衬底)：显示柔和背景主题 + 留白档位/细线/滑块 + 圆角
            std::wstring bgName;
            switch (state.beautyShell.bgType) {
                case BeautyBackgroundType::StudioSlate:
                    bgName = tools3000::core::trWCstrFor(zh, L"极光紫", L"Aurora Purple");
                    break;
                case BeautyBackgroundType::PaperChalk:
                    bgName = tools3000::core::trWCstrFor(zh, L"日落珊瑚", L"Sunrise Coral");
                    break;
                case BeautyBackgroundType::SilkMist:
                    bgName = tools3000::core::trWCstrFor(zh, L"翡翠海", L"Emerald Sea");
                    break;
                case BeautyBackgroundType::MidnightGraphite:
                    bgName = tools3000::core::trWCstrFor(zh, L"曜石黑", L"Obsidian Dark");
                    break;
                case BeautyBackgroundType::PureMinimal:
                    bgName = tools3000::core::trWCstrFor(zh, L"极简浅灰", L"Minimal Light");
                    break;
                case BeautyBackgroundType::AiryGlacier:
                    bgName = tools3000::core::trWCstrFor(zh, L"晴空薄荷", L"Glacier Mint");
                    break;
                case BeautyBackgroundType::DuskMountains:
                    bgName = tools3000::core::trWCstrFor(zh, L"暮色苍山", L"Dusk Peaks");
                    break;
                case BeautyBackgroundType::MistyLakeDawn:
                    bgName = tools3000::core::trWCstrFor(zh, L"拂晓湖山", L"Misty Lake");
                    break;
                default:
                    bgName = tools3000::core::trWCstrFor(zh, L"美化背景", L"Theme");
                    break;
            }
            const float bgWidth = zh ? 88.0f : 132.0f;
            specs.push_back({
                ToolbarCommand::CycleBeautyBg, MarkupTool::Rectangle, {},
                bgName, bgWidth, static_cast<int>(state.beautyShell.bgType),
                LineStyle::Solid, ArrowStyle::Standard, false, true, true, false
            });
            const std::wstring padLabel = (state.beautyShell.padding == kBeautyPaddingAuto)
                ? tools3000::core::trWCstrFor(zh, L"智能", L"Auto")
                : std::format(L"{}", state.beautyShell.padding);
            const float padWidth = (state.beautyShell.padding == kBeautyPaddingAuto)
                ? (zh ? 60.0f : 64.0f)
                : 54.0f;
            specs.push_back({
                ToolbarCommand::CycleBeautyPadding, MarkupTool::Rectangle, {},
                padLabel, padWidth, state.beautyShell.padding,
                LineStyle::Solid, ArrowStyle::Standard, false, true, true, false
            });
        }

        specs.push_back({
            ToolbarCommand::CycleBeautyRadius, MarkupTool::Rectangle, {},
            std::format(L"{}", static_cast<int>(state.beautyShell.cornerRadius)), 54.0f,
            static_cast<int>(state.beautyShell.cornerRadius),
            LineStyle::Solid, ArrowStyle::Standard, false, true, true, false
        });
    }

    if (!specs.empty()) specs.front().isSeparatorBefore = false;
    return specs;
}

void rebuildSubmenuLayout(CaptureState& state, D2D1_SIZE_F surfaceSize, float scale, const D2D1_RECT_F& vp) {
    state.submenuButtons.clear();
    state.openSubmenuRect = {};
    if (state.openSubmenu == SubmenuType::None || surfaceSize.width <= 0.0f || surfaceSize.height <= 0.0f) {
        return;
    }

    const float vpLeft = vp.left;
    const float vpTop = vp.top;
    const float vpRight = vp.right;
    const float vpBottom = vp.bottom;

    auto resolvePopupRect = [&](ToolbarCommand triggerCmd, float popupW, float popupH) -> D2D1_RECT_F {
        const float margin = 8.0f * scale;
        const float gapY = 6.0f * scale;
        D2D1_RECT_F anchorRect{};
        bool foundAnchor = false;
        for (const auto& btn : state.secondaryToolbarButtons) {
            if (btn.command == triggerCmd && btn.rect.right > btn.rect.left) {
                anchorRect = btn.rect;
                foundAnchor = true;
                break;
            }
        }
        if (!foundAnchor) {
            for (const auto& btn : state.toolbarButtons) {
                if (btn.command == triggerCmd && btn.rect.right > btn.rect.left) {
                    anchorRect = btn.rect;
                    foundAnchor = true;
                    break;
                }
            }
        }
        const bool hasSecondary = (state.secondaryToolbarRect.right > state.secondaryToolbarRect.left &&
                                   state.secondaryToolbarRect.bottom > state.secondaryToolbarRect.top);
        const bool hasPrimary = (state.primaryToolbarRect.right > state.primaryToolbarRect.left &&
                                 state.primaryToolbarRect.bottom > state.primaryToolbarRect.top);
        const D2D1_RECT_F baseBarRect = hasSecondary ? state.secondaryToolbarRect : state.primaryToolbarRect;
        const float minPopupX = vpLeft + margin;
        const float minPopupY = vpTop + margin;
        const float rawX = foundAnchor ? anchorRect.left : (baseBarRect.left + margin);
        const float maxPopupX = (std::max)(minPopupX, vpRight - popupW - margin);
        const float popupX = std::clamp(rawX, minPopupX, maxPopupX);

        float bottomAnchor = baseBarRect.bottom;
        float topAnchor = baseBarRect.top;
        bool secondaryAbovePrimary = false;
        if (hasPrimary && hasSecondary) {
            const bool stacksAdjacent =
                std::abs(state.primaryToolbarRect.bottom - state.secondaryToolbarRect.top) <= 22.0f * scale ||
                std::abs(state.secondaryToolbarRect.bottom - state.primaryToolbarRect.top) <= 22.0f * scale;
            if (stacksAdjacent) {
                bottomAnchor = (std::max)(state.primaryToolbarRect.bottom, state.secondaryToolbarRect.bottom);
                topAnchor = (std::min)(state.primaryToolbarRect.top, state.secondaryToolbarRect.top);
                secondaryAbovePrimary = (state.secondaryToolbarRect.bottom <= state.primaryToolbarRect.top + 4.0f * scale);
            }
        }
        float popupY = 0.0f;
        if (secondaryAbovePrimary) {
            // 二级栏向上生长在主栏上方时，弹出菜单优先继续向开阔的上方展开，绝不反扑压住下方主栏
            popupY = topAnchor - popupH - gapY;
            if (popupY < minPopupY) {
                popupY = bottomAnchor + gapY;
            }
        } else {
            popupY = bottomAnchor + gapY;
            if (popupY + popupH > vpBottom - margin) {
                popupY = topAnchor - popupH - gapY;
            }
        }
        popupY = std::clamp(popupY, minPopupY, (std::max)(minPopupY, vpBottom - popupH - margin));
        return D2D1::RectF(popupX, popupY, popupX + popupW, popupY + popupH);
    };

    if (state.openSubmenu == SubmenuType::LineStyle) {
        const float menuW = 152.0f * scale;
        const float itemH = 32.0f * scale;
        const float itemGap = 4.0f * scale;
        const float padX = 8.0f * scale;
        const float padY = 8.0f * scale;
        const LineStyle styles[] = { LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted, LineStyle::DashDot, LineStyle::Wavy };
        const float menuH = 5.0f * itemH + 4.0f * itemGap + 2.0f * padY;
        state.openSubmenuRect = resolvePopupRect(ToolbarCommand::ToggleLineStyleDropdown, menuW, menuH);
        for (size_t i = 0; i < 5; ++i) {
            const float iy = state.openSubmenuRect.top + padY + i * (itemH + itemGap);
            ToolbarButton sbtn;
            sbtn.command = ToolbarCommand::SelectLineStyle;
            sbtn.lineStyleParam = styles[i];
            sbtn.rect = D2D1::RectF(state.openSubmenuRect.left + padX, iy, state.openSubmenuRect.right - padX, iy + itemH);
            state.submenuButtons.push_back(sbtn);
        }
    } else if (state.openSubmenu == SubmenuType::ArrowStyle) {
        const float menuW = 152.0f * scale;
        const float itemH = 31.0f * scale;
        const float itemGap = 3.5f * scale;
        const float padX = 8.0f * scale;
        const float padY = 8.0f * scale;
        const ArrowStyle styles[] = {
            ArrowStyle::Standard, ArrowStyle::Thin, ArrowStyle::Tech,
            ArrowStyle::DoubleEnded, ArrowStyle::SweepFade, ArrowStyle::CubicRibbon,
            ArrowStyle::HollowTapered, ArrowStyle::SolidTapered
        };
        const float menuH = 8.0f * itemH + 7.0f * itemGap + 2.0f * padY;
        state.openSubmenuRect = resolvePopupRect(ToolbarCommand::ToggleArrowStyleDropdown, menuW, menuH);
        for (size_t i = 0; i < 8; ++i) {
            const float iy = state.openSubmenuRect.top + padY + i * (itemH + itemGap);
            ToolbarButton sbtn;
            sbtn.command = ToolbarCommand::SelectArrowStyle;
            sbtn.arrowStyleParam = styles[i];
            sbtn.rect = D2D1::RectF(state.openSubmenuRect.left + padX, iy, state.openSubmenuRect.right - padX, iy + itemH);
            state.submenuButtons.push_back(sbtn);
        }
    } else if (state.openSubmenu == SubmenuType::StartCapStyle ||
               state.openSubmenu == SubmenuType::EndCapStyle) {
        const bool isStartMenu = (state.openSubmenu == SubmenuType::StartCapStyle);
        const float menuW = 158.0f * scale;
        const float itemH = 29.0f * scale;
        const float itemGap = 3.0f * scale;
        const float padX = 8.0f * scale;
        const float padY = 7.0f * scale;
        const float menuH = 10.0f * itemH + 9.0f * itemGap + 2.0f * padY;
        state.openSubmenuRect = resolvePopupRect(
            isStartMenu ? ToolbarCommand::ToggleStartCapDropdown : ToolbarCommand::ToggleEndCapDropdown,
            menuW, menuH);
        for (int i = 0; i < 10; ++i) {
            const float iy = state.openSubmenuRect.top + padY + i * (itemH + itemGap);
            ToolbarButton sbtn;
            sbtn.command = isStartMenu ? ToolbarCommand::SelectStartCap : ToolbarCommand::SelectEndCap;
            sbtn.intParam = i;
            sbtn.rect = D2D1::RectF(state.openSubmenuRect.left + padX, iy, state.openSubmenuRect.right - padX, iy + itemH);
            state.submenuButtons.push_back(sbtn);
        }
    }
}

}  // namespace

float resolveCaptureToolbarUiScale(const CaptureState& state, const D2D1_RECT_F& vp) noexcept {
    if (state.monitorUiScales.size() == state.monitorCanvasRects.size()) {
        for (size_t i = 0; i < state.monitorUiScales.size(); ++i) {
            const auto& bounds = state.monitorCanvasRects[i];
            if (bounds.left == vp.left && bounds.top == vp.top && bounds.right == vp.right &&
                bounds.bottom == vp.bottom) return state.monitorUiScales[i];
        }
    }
    const float physScale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    const std::string pref = tools3000::core::WinUtils::getUiScalePreference();
    bool isAuto = true;
    float fixedScale = tools3000::core::dpi::DefaultUserUiScale;
    float userMult = tools3000::core::dpi::DefaultUserUiScale;
    if (tools3000::core::dpi::parseUiScalePreference(pref, isAuto, fixedScale) && !isAuto) {
        userMult = fixedScale;
    } else {
        const int physW = (std::max)(1, static_cast<int>(std::lround(vp.right - vp.left)));
        const int physH = (std::max)(1, static_cast<int>(std::lround(vp.bottom - vp.top)));
        const UINT dpi = static_cast<UINT>(
            std::lround(physScale * static_cast<float>(tools3000::core::dpi::DefaultDpi)));
        userMult = tools3000::core::dpi::autoUiScaleForMonitorMetrics(physW, physH, dpi,
            tools3000::core::dpi::querySystemTextScalePercent());
    }
    return std::clamp(physScale * userMult,
                      tools3000::core::dpi::MinUserUiScale,
                      tools3000::core::dpi::MaxEffectiveUiScale);
}

bool captureToolForId(const CaptureState& state, std::string_view id, ToolbarButton& button) {
    if (id == "collage") {
        button = {};
        button.command = ToolbarCommand::StartCollage;
        button.rect = state.primaryToolbarRect;
        return true;
    }
    ButtonSpec sp{};
    if (!makePrimaryButtonSpecForId(id, state, false, sp)) return false;
    button = {};
    button.command = sp.command;
    button.tool = sp.tool;
    button.boolParam = sp.boolParam;
    button.intParam = sp.intParam;
    button.hasDropdown = sp.hasDropdown;
    button.rect = state.primaryToolbarRect;
    return true;
}

D2D1_RECT_F resolveCaptureViewportBounds(const CaptureState& state,
                                         const D2D1_RECT_F& referenceRect,
                                         D2D1_SIZE_F surfaceSize) noexcept {
    if (surfaceSize.width <= 0.0f || surfaceSize.height <= 0.0f) {
        return D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
    }
    const D2D1_RECT_F fullSurface = D2D1::RectF(0.0f, 0.0f, surfaceSize.width, surfaceSize.height);
    if (state.isLongImageMode() || state.monitorCanvasRects.empty()) {
        return fullSurface;
    }

    const float refLeft = (std::min)(referenceRect.left, referenceRect.right);
    const float refRight = (std::max)(referenceRect.left, referenceRect.right);
    const float refTop = (std::min)(referenceRect.top, referenceRect.bottom);
    const float refBottom = (std::max)(referenceRect.top, referenceRect.bottom);
    const bool refIsBox = (refRight - refLeft > 0.5f) && (refBottom - refTop > 0.5f);
    const float refCx = (refLeft + refRight) * 0.5f;
    const float refCy = (refTop + refBottom) * 0.5f;

    bool foundBestArea = false;
    double bestArea = 0.0;
    D2D1_RECT_F bestAreaRect = fullSurface;

    bool foundNearest = false;
    double bestDistSq = 1e30;
    D2D1_RECT_F nearestRect = fullSurface;

    for (const auto& rawMon : state.monitorCanvasRects) {
        const D2D1_RECT_F mon = D2D1::RectF(
            (std::max)(0.0f, (std::min)(rawMon.left, rawMon.right)),
            (std::max)(0.0f, (std::min)(rawMon.top, rawMon.bottom)),
            (std::min)(surfaceSize.width, (std::max)(rawMon.left, rawMon.right)),
            (std::min)(surfaceSize.height, (std::max)(rawMon.top, rawMon.bottom)));
        if (mon.right - mon.left < 64.0f || mon.bottom - mon.top < 64.0f) {
            continue;
        }

        if (refIsBox) {
            const float ox = (std::min)(refRight, mon.right) - (std::max)(refLeft, mon.left);
            const float oy = (std::min)(refBottom, mon.bottom) - (std::max)(refTop, mon.top);
            if (ox > 0.0f && oy > 0.0f) {
                const double area = static_cast<double>(ox) * static_cast<double>(oy);
                if (!foundBestArea || area > bestArea) {
                    foundBestArea = true;
                    bestArea = area;
                    bestAreaRect = mon;
                }
            }
        } else if (refCx >= mon.left && refCx <= mon.right &&
                   refCy >= mon.top && refCy <= mon.bottom) {
            return mon;
        }

        const float clampedX = std::clamp(refCx, mon.left, mon.right);
        const float clampedY = std::clamp(refCy, mon.top, mon.bottom);
        const double dx = static_cast<double>(refCx - clampedX);
        const double dy = static_cast<double>(refCy - clampedY);
        const double distSq = dx * dx + dy * dy;
        if (!foundNearest || distSq < bestDistSq) {
            foundNearest = true;
            bestDistSq = distSq;
            nearestRect = mon;
        }
    }

    if (foundBestArea) return bestAreaRect;
    if (foundNearest) return nearestRect;
    return fullSurface;
}

void rebuildCaptureToolbar(CaptureState& state, const D2D1_RECT_F& selectionRect,
                           D2D1_SIZE_F surfaceSize) {
    const auto close = [](float lhs, float rhs) {
        return std::abs(lhs - rhs) < 0.01f;
    };
    const auto rectClose = [&](const D2D1_RECT_F& a, const D2D1_RECT_F& b) {
        return close(a.left, b.left) && close(a.top, b.top) &&
               close(a.right, b.right) && close(a.bottom, b.bottom);
    };
    const bool isLongImg = state.isLongImageMode();
    const D2D1_RECT_F viewportRef = state.hasCustomToolbarPos
        ? D2D1::RectF(state.customToolbarOrigin.x, state.customToolbarOrigin.y,
                      state.customToolbarOrigin.x, state.customToolbarOrigin.y)
        : selectionRect;
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, viewportRef, surfaceSize);
    const float scale = resolveCaptureToolbarUiScale(state, vp);

    // Same keys drive hit testing and rendering. A cache hit does not copy the registry.
    const bool toolbarConfigMatched = state.toolbarConfigVersion == core::ConfigManager::instance().version();
    const auto alignment = state.mode == OverlayMode::Screenshot && !isLongImg
        ? state.toolbarAlignment : CaptureState::ToolbarAlignment::Left;
    if (!toolbarConfigMatched || state.toolbarLayoutAlignment != alignment) {
        state.hasLockedToolbarAnchor = false;
        state.toolbarLayoutValid = false;
    }

    if (state.toolbarLayoutValid && toolbarConfigMatched && !state.toolbarButtons.empty() &&
        state.toolbarLayoutMode == state.mode &&
        state.toolbarLayoutLongImage == isLongImg &&
        close(state.toolbarLayoutScale, scale) &&
        close(state.toolbarLayoutSurface.width, surfaceSize.width) &&
        close(state.toolbarLayoutSurface.height, surfaceSize.height) &&
        rectClose(state.toolbarLayoutViewport, vp) &&
        close(state.toolbarLayoutSelection.left, selectionRect.left) &&
        close(state.toolbarLayoutSelection.top, selectionRect.top) &&
        close(state.toolbarLayoutSelection.right, selectionRect.right) &&
        close(state.toolbarLayoutSelection.bottom, selectionRect.bottom) &&
        state.toolbarLayoutCustomPos == state.hasCustomToolbarPos &&
        (!state.hasCustomToolbarPos ||
         (close(state.toolbarLayoutCustomOrigin.x, state.customToolbarOrigin.x) &&
          close(state.toolbarLayoutCustomOrigin.y, state.customToolbarOrigin.y)))) {
        rebuildSubmenuLayout(state, surfaceSize, scale, vp);
        return;
    }

    state.toolbarButtons.clear();
    state.secondaryToolbarButtons.clear();
    state.toolbarLayoutValid = false;
    if (surfaceSize.width <= 0.0f || surfaceSize.height <= 0.0f ||
        vp.right <= vp.left || vp.bottom <= vp.top) {
        return;
    }

    const float vpLeft = vp.left;
    const float vpTop = vp.top;
    const float vpRight = vp.right;
    const float vpBottom = vp.bottom;
    const float vpW = vpRight - vpLeft;
    const float vpH = vpBottom - vpTop;

    const float buttonHeight = 32.0f * scale;
    const float gapX = (state.mode == OverlayMode::RecordRegion ? 5.0f : 2.5f) * scale;
    const float sepWidth = 11.5f * scale;
    const float paddingX = 8.5f * scale;
    const float paddingY = 6.0f * scale;
    const float tierGap = 7.5f * scale;
    const float screenMargin = 8.0f * scale;
    const float gripW = 14.0f * scale;
    const float gripGap = 4.5f * scale;
    const bool chinese = useChineseLabels();

    const float minViewportX = vpLeft + screenMargin;
    const float minViewportY = vpTop + screenMargin;

    // 1. 主工具栏布局（含最左侧 2x3 六点灰色拖拽手柄区）
    auto priSpecs = primaryButtonSpecs(state, chinese);
    float priContentW = gripW + gripGap;
    for (const auto& sp : priSpecs) {
        if (sp.joinWithPrev) {
            priContentW -= gapX;
        }
        float extra = sp.isSeparatorBefore ? sepWidth : 0.0f;
        priContentW += extra + sp.baseWidth * scale + gapX;
    }
    if (!priSpecs.empty()) priContentW -= gapX;

    float priPanelW = priContentW + 2.0f * paddingX;
    float priPanelH = buttonHeight + 2.0f * paddingY;

    const float availRight =
        (isLongImg && state.longCanvas.minimapPanelRect.right > state.longCanvas.minimapPanelRect.left)
            ? (std::max)(minViewportX + 40.0f * scale, state.longCanvas.minimapPanelRect.left - screenMargin)
            : (vpRight - screenMargin);

    // 针对极限小屏幕 / 超高 DPI / 150% UI 放大倍率下的响应式宽度自适应压缩 (Responsive Scaling Gate)
    const float maxAvailPriW = (std::max)(1.0f, availRight - minViewportX - 2.0f * paddingX);
    // Overflow is viewport-local. Never rewrite a user's chosen layout to fit a screen.
    state.toolbarOverflowCount = 0;
    state.toolbarConfigVersion = tools3000::core::ConfigManager::instance().version();
    if (state.mode == OverlayMode::Screenshot) {
        while (priContentW > maxAvailPriW && priSpecs.size() > 3) {
            auto it = priSpecs.end() - 4;
            // Preserve both delivery actions until the available width is truly exhausted.
            while (it != priSpecs.begin() && (it->command == ToolbarCommand::QuickSave ||
                   it->command == ToolbarCommand::Copy)) --it;
            priContentW -= it->baseWidth * scale + gapX + (it->isSeparatorBefore ? sepWidth : 0.0f);
            priSpecs.erase(it);
            ++state.toolbarOverflowCount;
        }
        priPanelW = priContentW + 2.0f * paddingX;
    }
    float priShrink = (priContentW > maxAvailPriW && priContentW > 0.0f) ? (maxAvailPriW / priContentW) : 1.0f;
    if (priShrink < 1.0f) {
        priContentW *= priShrink;
        priPanelW = priContentW + 2.0f * paddingX;
    }

    // 2. 二级属性栏布局 (拉开间距与边距，呈现舒展呼吸感与充裕留白)
    const float secGapX = 4.0f * scale;
    const float secPaddingX = 10.0f * scale;
    const auto secSpecs = secondaryButtonSpecs(state, chinese);
    float secContentW = 0.0f;
    for (const auto& sp : secSpecs) {
        float extra = sp.isSeparatorBefore ? sepWidth : 0.0f;
        secContentW += extra + sp.baseWidth * scale + secGapX;
    }
    if (!secSpecs.empty()) secContentW -= secGapX;

    float secPanelW = secSpecs.empty() ? 0.0f : (secContentW + 2.0f * secPaddingX);
    float secPanelH = secSpecs.empty() ? 0.0f : (buttonHeight + 2.0f * paddingY);

    const float maxAvailSecW = (std::max)(1.0f, availRight - minViewportX - 2.0f * secPaddingX);
    float secShrink = (secContentW > maxAvailSecW && secContentW > 0.0f) ? (maxAvailSecW / secContentW) : 1.0f;
    if (secShrink < 1.0f) {
        secContentW *= secShrink;
        secPanelW = secContentW + 2.0f * secPaddingX;
    }

    const float reservedSecH = buttonHeight + 2.0f * paddingY;
    const float reservedTwoTierH = priPanelH + tierGap + reservedSecH;

    // 稳态锚定几何计算：严格约束在当前归属物理显示器视口 vp 内，绝不因多屏不等高跌入 L 型虚拟桌面黑洞；
    // 同时以恒定双层预留高度 (reservedTwoTierH) 一次性为选区确定主栏原点与副栏生长方向，
    // 严格遵守「主工具栏点击零位移」铁律！
    const float selW = selectionRect.right - selectionRect.left;
    const float selH = selectionRect.bottom - selectionRect.top;
    const float gap = 8.0f * scale;
    const float insideMargin = 12.0f * scale;
    const float maxViewportY = (std::max)(minViewportY, vpBottom - screenMargin);
    const float maxPriY = (std::max)(minViewportY, vpBottom - priPanelH - screenMargin);
    const float spaceBelow = maxViewportY - (selectionRect.bottom + gap);
    const float spaceAbove = (selectionRect.top - gap) - minViewportY;

    const float maxPriX = (std::max)(minViewportX, availRight - priPanelW);
    const bool alignRight = alignment == CaptureState::ToolbarAlignment::Right;
    const bool alignCenter = alignment == CaptureState::ToolbarAlignment::Center;
    const float anchor = alignRight ? 1.0f : (alignCenter ? 0.5f : 0.0f);
    float priPanelX = std::clamp(selectionRect.left + anchor * (selW - priPanelW), minViewportX, maxPriX);
    float priPanelY = minViewportY;
    bool secGrowUp = false;

    // 解析当前物理显示器内左下角快捷键提示 HUD 的静态/单向安全区：
    // 1) 必须与当前视口 vp 位于同一物理显示器（重叠面积 > 50%）；
    // 2) 必须真正锚定在该显示器自身的左下象限（绝不能把单屏右下角误判成双屏虚拟桌面左下角！）；
    // 3) 避让结果严格夹紧在 [minViewportX, maxPriX]，绝不把工具栏推出当前物理显示器。
    auto resolveStableBottomLeftHintZone = [&](float& outSafeRight, float& outSafeTop) -> bool {
        bool hasHintRect = false;
        float hLeft = 0.0f, hTop = 0.0f, hRight = 0.0f, hBottom = 0.0f;
        if (state.hasOverrideShortcutHintBounds) {
            const auto& ov = state.overrideShortcutHintBounds;
            if (ov.right > ov.left && ov.bottom > ov.top) {
                hLeft = ov.left;
                hTop = ov.top;
                hRight = ov.right;
                hBottom = ov.bottom;
                hasHintRect = true;
            }
        } else if (ShortcutHintOverlay::instance().isVisible()) {
            const RECT hintBounds = ShortcutHintOverlay::instance().getBounds();
            if (hintBounds.right > hintBounds.left && hintBounds.bottom > hintBounds.top) {
                const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                hLeft = static_cast<float>(hintBounds.left - vx);
                hTop = static_cast<float>(hintBounds.top - vy);
                hRight = static_cast<float>(hintBounds.right - vx);
                hBottom = static_cast<float>(hintBounds.bottom - vy);
                hasHintRect = true;
            }
        }
        if (hasHintRect) {
            const float hW = hRight - hLeft;
            const float hH = hBottom - hTop;
            const float ox = (std::min)(hRight, vpRight) - (std::max)(hLeft, vpLeft);
            const float oy = (std::min)(hBottom, vpBottom) - (std::max)(hTop, vpTop);
            const bool sameMonitor = (ox > 0.0f && oy > 0.0f) &&
                ((ox * oy) >= (hW * hH) * 0.5f);
            if (!sameMonitor) {
                return false;
            }
            const float localLeft = hLeft - vpLeft;
            const float localRight = hRight - vpLeft;
            const float localBottom = hBottom - vpTop;
            const bool anchoredInBottomLeft =
                (localLeft < vpW * 0.40f) &&
                (localRight < vpW * 0.58f) &&
                (localBottom > vpH * 0.55f);
            if (!anchoredInBottomLeft) {
                return false;
            }
            outSafeRight = hRight + 14.0f * scale;
            outSafeTop = hTop - 14.0f * scale;
            return true;
        }
        // 提示卡尚未可见时的保守左下角预留（严格按当前显示器 vp 局部坐标系计算）
        outSafeRight = vpLeft + (std::min)(520.0f * scale, vpW * 0.45f);
        outSafeTop = vpBottom - (std::min)(290.0f * scale, vpH * 0.35f);
        return true;
    };

    const bool canReuseLockedAnchor =
        !state.hasCustomToolbarPos &&
        state.hasLockedToolbarAnchor &&
        state.lockedToolbarMode == state.mode &&
        state.lockedToolbarLongImage == isLongImg &&
        state.lockedToolbarShowHints == state.options.showShortcutHints &&
        close(state.lockedToolbarScale, scale) &&
        close(state.lockedToolbarSurface.width, surfaceSize.width) &&
        close(state.lockedToolbarSurface.height, surfaceSize.height) &&
        rectClose(state.lockedToolbarViewport, vp) &&
        close(state.lockedToolbarSelection.left, selectionRect.left) &&
        close(state.lockedToolbarSelection.top, selectionRect.top) &&
        close(state.lockedToolbarSelection.right, selectionRect.right) &&
        close(state.lockedToolbarSelection.bottom, selectionRect.bottom);

    if (state.hasCustomToolbarPos) {
        state.hasLockedToolbarAnchor = false;
        const float customMaxX = (std::max)(minViewportX, vpRight - priPanelW - screenMargin);
        priPanelX = std::clamp(state.customToolbarOrigin.x, minViewportX, customMaxX);
        priPanelY = std::clamp(state.customToolbarOrigin.y, minViewportY, maxPriY);
        secGrowUp = (priPanelY + priPanelH + tierGap + reservedSecH > maxViewportY) &&
                    (priPanelY - tierGap - reservedSecH >= minViewportY);
    } else if (canReuseLockedAnchor) {
        priPanelX = std::clamp(state.lockedPrimaryOrigin.x, minViewportX, maxPriX);
        priPanelY = std::clamp(state.lockedPrimaryOrigin.y, minViewportY, maxPriY);
        secGrowUp = state.lockedSecondaryGrowUp;
    } else if (isLongImg && state.longCanvas.stageRect.bottom > state.longCanvas.stageRect.top) {
        const float stageCenterX = (state.longCanvas.stageRect.left + state.longCanvas.stageRect.right) * 0.5f;
        priPanelX = std::clamp(stageCenterX - priPanelW * 0.5f, minViewportX, maxPriX);
        const float belowStageY = state.longCanvas.stageRect.bottom + gap;
        if (belowStageY + reservedTwoTierH <= maxViewportY) {
            priPanelY = belowStageY;
            secGrowUp = false;
        } else {
            priPanelY = std::clamp(belowStageY, minViewportY, maxPriY);
            secGrowUp = (priPanelY - tierGap - reservedSecH >= minViewportY);
        }

        float hintSafeRight = 0.0f;
        float hintSafeTop = 0.0f;
        const bool hasBottomLeftHint = state.options.showShortcutHints &&
                                       resolveStableBottomLeftHintZone(hintSafeRight, hintSafeTop);
        const float envelopeBottom = secGrowUp ? (priPanelY + priPanelH) : (priPanelY + reservedTwoTierH);
        if (hasBottomLeftHint &&
            (envelopeBottom > hintSafeTop) &&
            (priPanelX < hintSafeRight) &&
            (maxPriX > priPanelX)) {
            priPanelX = std::clamp((std::min)(hintSafeRight, maxPriX), minViewportX, maxPriX);
        }

        state.hasLockedToolbarAnchor = true;
        state.lockedToolbarSelection = selectionRect;
        state.lockedToolbarSurface = surfaceSize;
        state.lockedToolbarViewport = vp;
        state.lockedToolbarScale = scale;
        state.lockedToolbarMode = state.mode;
        state.lockedToolbarLongImage = isLongImg;
        state.lockedToolbarShowHints = state.options.showShortcutHints;
        state.lockedPrimaryOrigin = D2D1::Point2F(priPanelX, priPanelY);
        state.lockedSecondaryGrowUp = secGrowUp;
    } else {
        if (spaceBelow >= reservedTwoTierH) {
            // Tier 1: 选区下方外部可从容容纳双层工具栏 -> 主栏钉在选区底外，副栏向下生长
            priPanelY = selectionRect.bottom + gap;
            secGrowUp = false;
        } else if (spaceAbove >= reservedTwoTierH) {
            // Tier 2: 选区上方外部可从容容纳双层工具栏 -> 主栏钉在选区顶外，副栏向上生长（开关副栏时主栏 0px 位移）
            priPanelY = selectionRect.top - priPanelH - gap;
            secGrowUp = true;
        } else if (selH >= reservedTwoTierH + 2.0f * insideMargin) {
            // Tier 3: 大选区/全屏 -> 主栏固定钉在选区底内，副栏向上生长（开关副栏时主栏 0px 位移）
            priPanelY = selectionRect.bottom - priPanelH - insideMargin;
            secGrowUp = true;
        } else {
            // Tier 4: 极窄/极小贴边选区 -> 主栏固定在空间较大一侧，副栏向空阔侧生长
            if (spaceAbove > spaceBelow) {
                priPanelY = std::clamp(selectionRect.top - priPanelH - gap, minViewportY, maxPriY);
                secGrowUp = (priPanelY - tierGap - reservedSecH >= minViewportY);
            } else {
                priPanelY = std::clamp(selectionRect.bottom + gap, minViewportY, maxPriY);
                secGrowUp = (priPanelY + priPanelH + tierGap + reservedSecH > maxViewportY) &&
                            (priPanelY - tierGap - reservedSecH >= minViewportY);
            }
        }
        priPanelY = std::clamp(priPanelY, minViewportY, maxPriY);

        // 恒定包络左下角避让：仅在同显示器真正存在左下角提示卡时触发，且严格锁死在当前物理屏 [minViewportX, maxPriX]
        float hintSafeRight = 0.0f;
        float hintSafeTop = 0.0f;
        const bool hasBottomLeftHint = state.options.showShortcutHints &&
                                       resolveStableBottomLeftHintZone(hintSafeRight, hintSafeTop);
        const float envelopeBottom = secGrowUp ? (priPanelY + priPanelH) : (priPanelY + reservedTwoTierH);
        const bool alignedRightToAvoidHint =
            hasBottomLeftHint &&
            (envelopeBottom > hintSafeTop) &&
            (priPanelX < hintSafeRight) &&
            (maxPriX > priPanelX);
        if (alignedRightToAvoidHint) {
            float preferredRightAlignedX = selectionRect.right - priPanelW;
            float targetX = (std::max)(preferredRightAlignedX, (std::min)(hintSafeRight, maxPriX));
            priPanelX = std::clamp(targetX, minViewportX, maxPriX);
        }

        state.hasLockedToolbarAnchor = true;
        state.lockedToolbarSelection = selectionRect;
        state.lockedToolbarSurface = surfaceSize;
        state.lockedToolbarViewport = vp;
        state.lockedToolbarScale = scale;
        state.lockedToolbarMode = state.mode;
        state.lockedToolbarLongImage = isLongImg;
        state.lockedToolbarShowHints = state.options.showShortcutHints;
        state.lockedPrimaryOrigin = D2D1::Point2F(priPanelX, priPanelY);
        state.lockedSecondaryGrowUp = secGrowUp;
    }

    state.primaryToolbarRect = D2D1::RectF(priPanelX, priPanelY, priPanelX + priPanelW, priPanelY + priPanelH);

    // 填充左侧 6 点灰色自由拖拽手柄区与主工具栏按钮
    const float gripLeft = priPanelX + paddingX * 0.65f;
    const float gripRight = gripLeft + gripW * priShrink;
    state.toolbarGripRect = D2D1::RectF(gripLeft, priPanelY + paddingY, gripRight, priPanelY + paddingY + buttonHeight);

    float curX = priPanelX + paddingX + (gripW + gripGap) * priShrink;
    float curY = priPanelY + paddingY;
    state.toolbarButtons.reserve(priSpecs.size());
    for (const auto& sp : priSpecs) {
        if (sp.joinWithPrev) {
            curX -= gapX * priShrink;
        }
        if (sp.isSeparatorBefore) {
            curX += sepWidth * priShrink;
        }
        float w = sp.baseWidth * scale * priShrink;
        ToolbarButton btn;
        btn.command = sp.command;
        btn.tool = sp.tool;
        btn.color = sp.color;
        btn.label = sp.label;
        btn.intParam = sp.intParam;
        btn.lineStyleParam = sp.lineStyleParam;
        btn.arrowStyleParam = sp.arrowStyleParam;
        btn.boolParam = sp.boolParam;
        btn.hasDropdown = sp.hasDropdown;
        btn.isSecondary = false;
        btn.isSeparatorBefore = sp.isSeparatorBefore;
        btn.tooltipHint = sp.tooltipHint;
        btn.rect = D2D1::RectF(curX, curY, curX + w, curY + buttonHeight);
        state.toolbarButtons.push_back(btn);
        curX += w + gapX * priShrink;
    }

    if (!secSpecs.empty()) {
        const float secRightLimit = state.hasCustomToolbarPos ? (vpRight - screenMargin) : availRight;
        const float anchorX = priPanelX + anchor * priPanelW;
        const float roomLeft = anchorX - minViewportX;
        const float roomRight = secRightLimit - anchorX;
        const float alignedWidth = alignCenter ? 2.0f * (std::min)(roomLeft, roomRight)
                                               : (alignRight ? roomLeft : roomRight);
        if (secPanelW > alignedWidth && alignedWidth >= 280.0f * scale && secContentW > 0.0f) {
            const float targetContentW = (std::max)(40.0f * scale, alignedWidth - 2.0f * secPaddingX);
            const float alignShrink = targetContentW / secContentW;
            if (alignShrink >= 0.78f) {
                secShrink *= alignShrink;
                secContentW = targetContentW;
                secPanelW = alignedWidth;
            }
        }
        const float maxSecX = (std::max)(minViewportX, secRightLimit - secPanelW);
        const float secPanelX = std::clamp(anchorX - anchor * secPanelW, minViewportX, maxSecX);
        float secPanelY = secGrowUp
            ? (priPanelY - tierGap - secPanelH)
            : (priPanelY + priPanelH + tierGap);
        if (secGrowUp && secPanelY < minViewportY &&
            priPanelY + priPanelH + tierGap + secPanelH <= maxViewportY) {
            secPanelY = priPanelY + priPanelH + tierGap;
        } else if (!secGrowUp && secPanelY + secPanelH > maxViewportY &&
                   priPanelY - tierGap - secPanelH >= minViewportY) {
            secPanelY = priPanelY - tierGap - secPanelH;
        }
        secPanelY = std::clamp(secPanelY, minViewportY,
                               (std::max)(minViewportY, vpBottom - secPanelH - screenMargin));
        state.secondaryToolbarRect = D2D1::RectF(secPanelX, secPanelY, secPanelX + secPanelW, secPanelY + secPanelH);

        float sCurX = secPanelX + secPaddingX;
        float sCurY = secPanelY + paddingY;
        state.secondaryToolbarButtons.reserve(secSpecs.size());
        for (const auto& sp : secSpecs) {
            if (sp.isSeparatorBefore) {
                sCurX += sepWidth * secShrink;
            }
            float w = sp.baseWidth * scale * secShrink;
            ToolbarButton btn;
            btn.command = sp.command;
            btn.tool = sp.tool;
            btn.color = sp.color;
            btn.label = sp.label;
            btn.intParam = sp.intParam;
            btn.lineStyleParam = sp.lineStyleParam;
            btn.arrowStyleParam = sp.arrowStyleParam;
            btn.boolParam = sp.boolParam;
            btn.hasDropdown = sp.hasDropdown;
            btn.isSecondary = true;
            btn.isSeparatorBefore = sp.isSeparatorBefore;
            btn.tooltipHint = sp.tooltipHint;
            btn.rect = D2D1::RectF(sCurX, sCurY, sCurX + w, sCurY + buttonHeight);
            state.secondaryToolbarButtons.push_back(btn);
            sCurX += w + secGapX * secShrink;
        }
    } else {
        state.secondaryToolbarRect = {};
    }

    // 3. 选区侧边自适应悬浮圆钮布局 (四级确定性零重叠求解器，严格限定在当前物理显示器视口 vp 内)
    state.selectionSideButtons.clear();
    state.selectionSideIsHorizontal = false;
    if (state.mode == OverlayMode::Screenshot && selW >= 20.0f * scale && selH >= 20.0f * scale) {
        const float sideBtnSz = 30.0f * scale;
        const float sideGap = 8.0f * scale;
        const int sideCount = 4; // 1: 圆角, 2: 比例锁定, 3: 反选/全屏扩展, 4: 重置选区圆角与比例
        const float vertW = sideBtnSz;
        const float vertH = sideCount * sideBtnSz + (sideCount - 1) * sideGap;
        const float horizW = vertH;
        const float horizH = sideBtnSz;
        const float outerGap = 10.0f * scale;
        const float avoidPad = 8.0f * scale;

        const float minSideY = (isLongImg && state.longCanvas.stageRect.top > minViewportY)
                                   ? state.longCanvas.stageRect.top + 8.0f * scale
                                   : minViewportY;
        const float maxCanvasY = (std::max)(minSideY, maxViewportY);
        const float maxCanvasX = (std::max)(minViewportX, availRight);

        auto isValidRect = [](const D2D1_RECT_F& r) noexcept {
            return r.right > r.left + 0.5f && r.bottom > r.top + 0.5f;
        };
        auto overlapAreaPadded = [](const D2D1_RECT_F& a, const D2D1_RECT_F& b, float pad) noexcept -> float {
            const float ox = (std::min)(a.right, b.right + pad) - (std::max)(a.left, b.left - pad);
            const float oy = (std::min)(a.bottom, b.bottom + pad) - (std::max)(a.top, b.top - pad);
            return (ox > 0.0f && oy > 0.0f) ? (ox * oy) : 0.0f;
        };

        std::vector<D2D1_RECT_F> toolbarObstacles;
        if (isValidRect(state.primaryToolbarRect)) {
            toolbarObstacles.push_back(state.primaryToolbarRect);
            // 始终为选区侧边圆钮预留双层（主+副）工具栏的恒定垂直外包络，
            // 彻底杜绝开启/切换/关闭二级工具栏时侧边 4 颗圆钮突然跳边变向！
            const float reservedSecTop = secGrowUp
                ? (priPanelY - tierGap - reservedSecH)
                : (priPanelY + priPanelH + tierGap);
            const float clampedSecTop = std::clamp(
                reservedSecTop, minViewportY, (std::max)(minViewportY, vpBottom - reservedSecH - screenMargin));
            const D2D1_RECT_F reservedSecEnvelope = D2D1::RectF(
                state.primaryToolbarRect.left,
                clampedSecTop,
                state.primaryToolbarRect.right,
                (std::min)(maxViewportY, clampedSecTop + reservedSecH));
            if (isValidRect(reservedSecEnvelope)) {
                toolbarObstacles.push_back(reservedSecEnvelope);
            }
        }
        if (isValidRect(state.secondaryToolbarRect)) toolbarObstacles.push_back(state.secondaryToolbarRect);

        std::vector<D2D1_RECT_F> hudObstacles;
        if (isValidRect(state.sizeHudRect)) hudObstacles.push_back(state.sizeHudRect);
        if (isLongImg) {
            if (isValidRect(state.longCanvas.minimapPanelRect)) hudObstacles.push_back(state.longCanvas.minimapPanelRect);
            if (isValidRect(state.longCanvas.topHeaderRect)) hudObstacles.push_back(state.longCanvas.topHeaderRect);
        }

        struct SideCandidate {
            D2D1_RECT_F rect{};
            bool horizontal = false;
            bool inside = false;
            int priority = 0;
        };
        std::vector<SideCandidate> candidates;
        candidates.reserve(16);

        auto pushCandidate = [&](float x, float y, float w, float h, bool horizontal, bool inside, int priority) {
            if (x < minViewportX - 0.5f || x + w > maxCanvasX + 0.5f ||
                y < minSideY - 0.5f || y + h > maxCanvasY + 0.5f) {
                return;
            }
            candidates.push_back(SideCandidate{
                D2D1::RectF(x, y, x + w, y + h), horizontal, inside, priority});
        };

        auto addVerticalColumnCandidates = [&](float colX, bool inside, int basePriority) {
            if (colX < minViewportX - 0.5f || colX + vertW > maxCanvasX + 0.5f) return;
            const float maxY = (std::max)(minSideY, maxCanvasY - vertH);
            // 1) 首选：与选区顶边对齐
            pushCandidate(colX, std::clamp(selectionRect.top, minSideY, maxY), vertW, vertH, false, inside, basePriority);

            // 2) 若该列水平方向投影落入下方主/二级工具栏，尝试紧贴最上侧工具栏上方整体上提避让
            float minTbTop = FLT_MAX;
            float maxTbBottom = -FLT_MAX;
            bool xHitsToolbar = false;
            for (const auto& tb : toolbarObstacles) {
                if (colX < tb.right + avoidPad && colX + vertW > tb.left - avoidPad) {
                    xHitsToolbar = true;
                    minTbTop = (std::min)(minTbTop, tb.top);
                    maxTbBottom = (std::max)(maxTbBottom, tb.bottom);
                }
            }
            if (xHitsToolbar) {
                const float liftedY = minTbTop - avoidPad - vertH;
                if (liftedY >= minSideY - 0.5f) {
                    pushCandidate(colX, std::clamp(liftedY, minSideY, maxY), vertW, vertH, false, inside, basePriority + 1);
                }
                const float loweredY = maxTbBottom + avoidPad;
                if (loweredY + vertH <= maxCanvasY + 0.5f) {
                    pushCandidate(colX, std::clamp(loweredY, minSideY, maxY), vertW, vertH, false, inside, basePriority + 2);
                }
            }
            // 3) 避让顶部 sizeHudRect（如全屏内嵌或紧贴顶部时下移至 sizeHudRect 下方）
            for (const auto& hud : hudObstacles) {
                if (colX < hud.right + avoidPad && colX + vertW > hud.left - avoidPad) {
                    const float belowHudY = hud.bottom + avoidPad;
                    if (belowHudY + vertH <= maxCanvasY + 0.5f) {
                        pushCandidate(colX, std::clamp(belowHudY, minSideY, maxY), vertW, vertH, false, inside, basePriority + 3);
                    }
                }
            }
        };

        // 级别 1：选区右侧外沿（黄金位 -> 上提避让工具栏 -> 下移避让上方工具栏）
        addVerticalColumnCandidates(selectionRect.right + outerGap, false, 10);
        // 级别 2：选区左侧外沿（平滑镜像避让）
        addVerticalColumnCandidates(selectionRect.left - vertW - outerGap, false, 20);

        // 级别 3：水平单排紧凑微胶囊变体（专治靠屏顶/屏角微型小选区，挂选区上方/下方外沿，避让 sizeHudRect）
        {
            const float maxHorizX = (std::max)(minViewportX, maxCanvasX - horizW);
            const float topRowY = selectionRect.top - horizH - avoidPad;
            const float botRowY = selectionRect.bottom + avoidPad;
            const float rightAlignedX = std::clamp(selectionRect.right - horizW, minViewportX, maxHorizX);
            const float leftAlignedX = std::clamp(selectionRect.left, minViewportX, maxHorizX);
            if (topRowY >= minSideY - 0.5f) {
                pushCandidate(rightAlignedX, topRowY, horizW, horizH, true, false, 30);
                if (isValidRect(state.sizeHudRect)) {
                    const float afterHudX = state.sizeHudRect.right + avoidPad;
                    if (afterHudX + horizW <= maxCanvasX + 0.5f) {
                        pushCandidate(afterHudX, topRowY, horizW, horizH, true, false, 31);
                    }
                    const float beforeHudX = state.sizeHudRect.left - avoidPad - horizW;
                    if (beforeHudX >= minViewportX - 0.5f) {
                        pushCandidate(beforeHudX, topRowY, horizW, horizH, true, false, 32);
                    }
                }
                pushCandidate(leftAlignedX, topRowY, horizW, horizH, true, false, 33);
            }
            if (botRowY + horizH <= maxCanvasY + 0.5f) {
                pushCandidate(rightAlignedX, botRowY, horizW, horizH, true, false, 34);
                pushCandidate(leftAlignedX, botRowY, horizW, horizH, true, false, 35);
            }
        }

        // 级别 4：全屏或两侧触边选区 -> 优雅内嵌至选区右上角/左上角内侧（纵向优先，其次水平）
        {
            const float inRightX = std::clamp(selectionRect.right - vertW - outerGap, minViewportX,
                                              (std::max)(minViewportX, maxCanvasX - vertW));
            addVerticalColumnCandidates(inRightX, true, 40);
            const float inLeftX = std::clamp(selectionRect.left + outerGap, minViewportX,
                                             (std::max)(minViewportX, maxCanvasX - vertW));
            addVerticalColumnCandidates(inLeftX, true, 45);
            const float inHorizX = std::clamp(selectionRect.right - horizW - outerGap, minViewportX,
                                              (std::max)(minViewportX, maxCanvasX - horizW));
            const float inHorizY = std::clamp(selectionRect.top + outerGap, minSideY,
                                              (std::max)(minSideY, maxCanvasY - horizH));
            pushCandidate(inHorizX, inHorizY, horizW, horizH, true, true, 50);
        }

        // 综合评分挑选零重叠最优候选（工具栏重叠惩罚最高 -> HUD 重叠次之 -> 内嵌遮选区次之 -> 优先级序号）
        const SideCandidate* bestCand = nullptr;
        double bestPenalty = 1e30;
        for (const auto& cand : candidates) {
            float tbOverlap = 0.0f;
            for (const auto& tb : toolbarObstacles) {
                tbOverlap += overlapAreaPadded(cand.rect, tb, 2.0f * scale);
            }
            float hudOverlap = 0.0f;
            for (const auto& hud : hudObstacles) {
                hudOverlap += overlapAreaPadded(cand.rect, hud, 2.0f * scale);
            }
            float selOverlap = cand.inside ? 0.0f : overlapAreaPadded(cand.rect, selectionRect, 0.0f);
            // 严禁候选矩形遮挡任何主/二级工具栏按钮：给工具栏重叠施加决定性权重
            const double penalty =
                static_cast<double>(tbOverlap) * 1'000'000.0 +
                static_cast<double>(hudOverlap) * 10'000.0 +
                static_cast<double>(selOverlap) * 500.0 +
                (cand.inside ? 5000.0 : 0.0) +
                static_cast<double>(cand.priority);
            if (!bestCand || penalty < bestPenalty) {
                bestPenalty = penalty;
                bestCand = &cand;
            }
        }

        D2D1_RECT_F chosenRect{};
        bool chosenHorizontal = false;
        if (bestCand) {
            chosenRect = bestCand->rect;
            chosenHorizontal = bestCand->horizontal;
        } else {
            const float fallbackX = std::clamp(selectionRect.right - vertW - outerGap, minViewportX,
                                               (std::max)(minViewportX, maxCanvasX - vertW));
            const float fallbackY = std::clamp(selectionRect.top, minSideY, (std::max)(minSideY, maxCanvasY - vertH));
            chosenRect = D2D1::RectF(fallbackX, fallbackY, fallbackX + vertW, fallbackY + vertH);
            chosenHorizontal = false;
        }

        state.selectionSideRect = chosenRect;
        state.selectionSideIsHorizontal = chosenHorizontal;

        auto makeSideBtnRect = [&](int idx) -> D2D1_RECT_F {
            const float offset = static_cast<float>(idx) * (sideBtnSz + sideGap);
            if (chosenHorizontal) {
                const float bx = chosenRect.left + offset;
                return D2D1::RectF(bx, chosenRect.top, bx + sideBtnSz, chosenRect.top + sideBtnSz);
            }
            const float by = chosenRect.top + offset;
            return D2D1::RectF(chosenRect.left, by, chosenRect.left + sideBtnSz, by + sideBtnSz);
        };

        // 按钮 1: 调节选区圆角
        ToolbarButton btnCorner;
        btnCorner.command = ToolbarCommand::SideToggleCornerRadius;
        btnCorner.tool = MarkupTool::Rectangle;
        btnCorner.rect = makeSideBtnRect(0);
        state.selectionSideButtons.push_back(btnCorner);

        // 按钮 2: 选区固定比例 (自由/16:9/4:3/1:1/黄金比例)
        ToolbarButton btnAspect;
        btnAspect.command = ToolbarCommand::SideCycleAspectRatio;
        btnAspect.tool = MarkupTool::Rectangle;
        btnAspect.intParam = static_cast<int>(state.aspectRatio);
        btnAspect.rect = makeSideBtnRect(1);
        state.selectionSideButtons.push_back(btnAspect);

        // 按钮 3: 反向选择 / 选区扩展
        ToolbarButton btnInvert;
        btnInvert.command = ToolbarCommand::SideInvertSelection;
        btnInvert.tool = MarkupTool::Rectangle;
        btnInvert.rect = makeSideBtnRect(2);
        state.selectionSideButtons.push_back(btnInvert);

        // 按钮 4: 重置选区圆角与比例状态
        ToolbarButton btnReset;
        btnReset.command = ToolbarCommand::SideResetSelection;
        btnReset.tool = MarkupTool::Rectangle;
        btnReset.rect = makeSideBtnRect(3);
        state.selectionSideButtons.push_back(btnReset);
    } else {
        state.selectionSideRect = {};
        state.selectionSideIsHorizontal = false;
    }

    // 4. 展开态下拉子菜单几何与按钮预计算（确保在下一渲染帧前及无头测试中即可精确命中）
    rebuildSubmenuLayout(state, surfaceSize, scale, vp);

    state.toolbarLayoutSelection = selectionRect;
    state.toolbarLayoutSurface = surfaceSize;
    state.toolbarLayoutViewport = vp;
    state.toolbarLayoutScale = scale;
    state.toolbarLayoutMode = state.mode;
    state.toolbarLayoutChinese = chinese;
    state.toolbarLayoutLongImage = isLongImg;
    state.toolbarLayoutAlignment = alignment;
    state.toolbarLayoutCustomPos = state.hasCustomToolbarPos;
    state.toolbarLayoutCustomOrigin = state.customToolbarOrigin;
    state.toolbarLayoutValid = true;
}

std::wstring tooltipForButton(
    const ToolbarButton& button,
    bool chinese,
    const CaptureOptions* options) {
    const auto id = bindings::buttonId(button);
    auto withKey = [&](std::wstring title) {
        auto key = bindings::label(id,chinese);
        if (!key.empty()) title += L" (" + key + L")";
        return title;
    };
    if (const auto* cmd = bindings::command(id); cmd && id!="confirm") {
        std::wstring title = cmd->title(chinese);
        if (id=="spotlight") title += chinese ? L" · 右键切换几何图形" : L" · Right-click for shapes";
        if (id=="rect" && button.hasDropdown) title += chinese ? L" · 右键切换聚光灯" : L" · Right-click for spotlight";
        if (id=="save") return bindings::saveDescription(chinese);
        if (id=="eraser") title = chinese ? L"标注橡皮擦 · 滚轮调大小" : L"Annotation Eraser · Wheel for size";
        if (button.command==ToolbarCommand::SelectTool && button.tool==MarkupTool::Blur)
            title = chinese ? L"高斯模糊" : L"Gaussian Blur";
        return withKey(title);
    }
    if (button.command == ToolbarCommand::SelectTool) {
        switch (button.tool) {
            case MarkupTool::Watermark: return chinese ? L"水印图章" : L"Watermark";
            default: return chinese ? L"标注工具" : L"Tool";
        }
    }
    if (button.command == ToolbarCommand::SelectColor) {
        if (button.color.r == 244 && button.color.g == 63 && button.color.b == 94) return chinese ? L"珊瑚红" : L"Coral Red";
        if (button.color.r == 245 && button.color.g == 158 && button.color.b == 11) return chinese ? L"曜石橙" : L"Amber Orange";
        if (button.color.r == 234 && button.color.g == 179 && button.color.b == 8) return chinese ? L"明快黄" : L"Yellow";
        if (button.color.r == 16 && button.color.g == 185 && button.color.b == 129) return chinese ? L"薄荷绿" : L"Mint Green";
        if (button.color.r == 59 && button.color.g == 130 && button.color.b == 246) return chinese ? L"科技蓝" : L"Tech Blue";
        if (button.color.r == 30 && button.color.g == 41 && button.color.b == 59) return chinese ? L"曜石黑" : L"Black";
        if (button.color.r == 255 && button.color.g == 255 && button.color.b == 255) return chinese ? L"纯洁白" : L"White";
        wchar_t hexBuf[32];
        swprintf_s(hexBuf, L"#%02X%02X%02X", button.color.r, button.color.g, button.color.b);
        return chinese ? (std::wstring(L"自定义色 (") + hexBuf + L")") : (std::wstring(L"Custom Color (") + hexBuf + L")");
    }
    switch (button.command) {
        case ToolbarCommand::ChooseCustomColor:
            return chinese ? L"点击设置颜色，滚轮调整不透明度，Ctrl+滚轮调整亮度"
                           : L"Click to pick color, Scroll for opacity, Ctrl+Scroll for brightness";
        case ToolbarCommand::Clear: return chinese ? L"清空所有标注" : L"Clear all annotations";
        case ToolbarCommand::ToggleCornerRadius: return chinese ? L"调节选区圆角 ([ / ])" : L"Corner radius ([ / ])";
        case ToolbarCommand::SideToggleCornerRadius: return chinese ? L"调节选区圆角半径" : L"Selection Corner Radius";
        case ToolbarCommand::SideInvertSelection: return chinese ? L"全屏选区 / 还原原选区" : L"Full Screen / Restore Selection";
        case ToolbarCommand::SideResetSelection: return chinese ? L"重置选区直角与自由比例" : L"Reset Sharp Corners & Free Ratio";
        case ToolbarCommand::SideCycleAspectRatio: return chinese ? L"选区固定比例 (Shift+1..5)" : L"Aspect Ratio (Shift+1..5)";
        case ToolbarCommand::ToggleNumberShape:
            if (button.tool == MarkupTool::Magnifier) {
                return button.intParam == static_cast<int>(NumberBadgeShape::RoundedSquare)
                    ? tools3000::core::trWCstrFor(chinese, L"圆角方镜 · 放大镜轮廓", L"Rounded Square Lens")
                    : tools3000::core::trWCstrFor(chinese, L"圆形透镜 · 放大镜轮廓", L"Circle Lens");
            }
            return button.intParam == static_cast<int>(NumberBadgeShape::RoundedSquare)
                ? tools3000::core::trWCstrFor(chinese, L"圆角方标 · 序号外形", L"Rounded Square Badge")
                : tools3000::core::trWCstrFor(chinese, L"圆形徽标 · 序号外形", L"Circle Badge");
        case ToolbarCommand::ToggleNumberFormatDropdown:
            return chinese ? L"序号样式 (1,2,3 / ABC / I,II,III / 一,二,三 / 隐藏序号)" : L"Number Style (1,2,3 / ABC / I,II,III / CJK / Dot Only)";
        case ToolbarCommand::ToggleSpotlightShape:
            return button.intParam == 1
                ? tools3000::core::trWCstrFor(chinese, L"椭圆聚光灯 · 柔和聚焦区域", L"Ellipse Spotlight")
                : tools3000::core::trWCstrFor(chinese, L"矩形聚光灯 · 支持调节圆角", L"Rectangle Spotlight · Supports Radius");
        case ToolbarCommand::CycleSpotlightDim:
            return chinese ? L"背景弱化浓度 (滚轮调节)" : L"Background Dimming (Scroll to adjust)";
        case ToolbarCommand::CycleMagnifierScale:
            return chinese ? L"切换放大倍率 (1.5x / 2.0x / 3.0x / 4.0x)" : L"Magnification (1.5x / 2.0x / 3.0x / 4.0x)";
        case ToolbarCommand::ToggleMagnifierCallout:
            return button.intParam == 1
                ? tools3000::core::trWCstrFor(chinese, L"引出式放大 · 旁路显示不遮挡原位文字", L"Callout Magnifier · Offset lens without obscuring text")
                : tools3000::core::trWCstrFor(chinese, L"原位放大 · 同心原地放大细节", L"In-Place Magnifier · Magnify directly in place");
        case ToolbarCommand::ToggleMagnifierCalloutStyleDropdown:
            return chinese ? L"连线样式 (双切线 / 折线 / 虚线 / 单线)" : L"Line Style (Tangent / Elbow / Dashed / Single)";
        case ToolbarCommand::CycleBeautyStyle: return chinese ? L"外壳形态 (画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘)" : L"Shell Style (Canvas / macOS / Minimal / Torn)";
        case ToolbarCommand::CycleBeautyMacTheme: return chinese ? L"窗口顶栏外观 (自动 / 浅色 / 深色)" : L"Window Bar Theme (Auto / Light / Dark)";
        case ToolbarCommand::CycleBeautyBg: return chinese ? L"外壳质感风格 (Shift+B)" : L"Shell Background Theme (Shift+B)";
        case ToolbarCommand::CycleBeautyPadding: return chinese ? L"外壳留白边距 (Alt+B / 细线 4·6px / 0~96px 滑块)" : L"Shell Padding (Alt+B / 4·6px / 0-96px Slider)";
        case ToolbarCommand::CycleBeautyRadius: return chinese ? L"外壳圆角弧度 (滚轮微调)" : L"Shell Corner Radius (Scroll)";
        case ToolbarCommand::CycleBeautyTornEdges: return chinese ? L"撕裂边缘方向 (底边 / 上下 / 左右 / 四边)" : L"Torn Edge Sides (Bottom / Top+Btm / L+R / All)";
        case ToolbarCommand::CycleBeautyMinimalStyle: return chinese ? L"极简白底防粘连样式 (边框+柔影 / 仅边框 / 仅柔影)" : L"Minimal Frame Style (Border+Shadow / Border / Shadow)";
        case ToolbarCommand::Confirm: {
            const CaptureOptions effectiveOpts = options ? *options : CaptureOptions{};
            const auto decision = resolveCaptureDeliveryDecision(
                effectiveOpts, CaptureCompletion{CaptureCompletionAction::Default});
            if (decision.shouldCopyToClipboard && decision.shouldSaveAutomatically) {
                return withKey(tools3000::core::trWCstrFor(
                    chinese,
                    L"完成 · 复制并保存",
                    L"Done · Copy & Save"));
            }
            if (decision.shouldSaveAutomatically && !decision.shouldCopyToClipboard) {
                return withKey(tools3000::core::trWCstrFor(
                    chinese,
                    L"完成并保存",
                    L"Done & Save"));
            }
            if (decision.shouldCopyToClipboard) {
                return withKey(tools3000::core::trWCstrFor(
                    chinese,
                    L"完成并复制",
                    L"Done & Copy"));
            }
            return withKey(tools3000::core::trWCstrFor(
                chinese,
                L"完成并关闭",
                L"Done & Close"));
        }
        case ToolbarCommand::ToggleToolbarCustomizer:
            return tools3000::core::trWCstrFor(chinese, L"更多工具", L"More tools");
        case ToolbarCommand::Cancel: return chinese ? L"取消 (Esc)" : L"Cancel (Esc)";
        case ToolbarCommand::ToggleFill:
            if (button.tool == MarkupTool::Text) {
                return chinese ? L"文字背景底衬 (开/关)" : L"Text Background Pill (On/Off)";
            }
            if (button.tool == MarkupTool::Magnifier) {
                return chinese ? L"显示/隐藏倍率角标" : L"Show/Hide Magnification Badge";
            }
            if (button.tool == MarkupTool::Spotlight) {
                return chinese ? L"显示/隐藏聚光区域描边" : L"Show/Hide Spotlight Border";
            }
            return chinese ? L"切换填充模式 (空心/实心)" : L"Toggle Fill (Outline/Solid)";
        case ToolbarCommand::ToggleTextOutline:
            if (button.tool == MarkupTool::Text) {
                return chinese ? L"文字高反差描边 (开/关 · 滚轮调描边粗细 · Shift+点击改描边色)"
                               : L"Text High-Contrast Outline (On/Off · Scroll for width · Shift+Click for color)";
            }
            return chinese ? L"边框粗细与颜色 (点击切换改边框色 · 滚轮调边框粗细)"
                           : L"Border Width & Color (Click to pick border color · Scroll for width)";
        case ToolbarCommand::SelectTextOutlineColor: {
            if (button.color.isAuto()) return chinese ? L"自适应高对比描边 (按背景自动反色)" : L"Adaptive High-Contrast Outline";
            if (button.color == MarkupColor::Black()) return chinese ? L"曜石黑描边" : L"Obsidian Black Outline";
            if (button.color == MarkupColor::White()) return chinese ? L"纯白描边" : L"Pure White Outline";
            return chinese ? L"描边颜色" : L"Outline Color";
        }
        case ToolbarCommand::ToggleCurvedTextMode:
            return button.intParam == 1
                ? tools3000::core::trWCstrFor(chinese, L"曲线文字 · 沿贝塞尔弧线排字，拖绿柄调弧度", L"Curved Text · Type along arc, drag green handles")
                : tools3000::core::trWCstrFor(chinese, L"普通文本框 · 多行排版、外框与背景填充", L"Regular Text · Multiline, frame & background fill");
        case ToolbarCommand::ToggleTextFontDropdown:
            return tools3000::core::trWCstrFor(chinese, L"选择字体 · 精选置顶 + 系统字体实时预览", L"Font Family · Curated & live-preview system fonts");
        case ToolbarCommand::ToggleTextStyleDropdown:
            return tools3000::core::trWCstrFor(chinese, L"样式与预设 · 一键预设 / 粗斜下划线 / 对齐 / 圆角 / 投影", L"Style & Presets · Presets, B/I/U, Align, Radius & Shadow");
        case ToolbarCommand::SelectTextColorTarget:
            switch (static_cast<TextColorTarget>(button.intParam)) {
                case TextColorTarget::Outline:
                    return button.boolParam
                        ? tools3000::core::trWCstrFor(chinese, L"文字描边 · 已开启 · 悬停或点击调颜色与粗细", L"Text Outline · ON · Hover or click for color & width")
                        : tools3000::core::trWCstrFor(chinese, L"文字描边 · 已关闭 · 悬停或点击开启并配色", L"Text Outline · OFF · Hover or click to enable");
                case TextColorTarget::BoxBorder:
                    if (button.tooltipHint == L"curved") {
                        return button.boolParam
                            ? tools3000::core::trWCstrFor(chinese, L"曲线底线 · 已显示 · 悬停或点击调颜色与线型", L"Curve Path · Shown · Hover or click for color & style")
                            : tools3000::core::trWCstrFor(chinese, L"曲线底线 · 已隐藏 · 悬停或点击显示并配色", L"Curve Path · Hidden · Hover or click to show");
                    }
                    return button.boolParam
                        ? tools3000::core::trWCstrFor(chinese, L"文字外框 · 已开启 · 悬停或点击调颜色、线型与圆角", L"Text Border · ON · Hover or click for color, style & radius")
                        : tools3000::core::trWCstrFor(chinese, L"文字外框 · 已关闭 · 悬停或点击开启并配色", L"Text Border · OFF · Hover or click to enable");
                case TextColorTarget::BoxFill:
                    return button.boolParam
                        ? tools3000::core::trWCstrFor(chinese, L"背景填充 · 已开启 · 悬停或点击调填充色与不透明度", L"Background Fill · ON · Hover or click for color & opacity")
                        : tools3000::core::trWCstrFor(chinese, L"背景填充 · 已关闭 · 悬停或点击开启并选底色", L"Background Fill · OFF · Hover or click to enable");
                default:
                    return tools3000::core::trWCstrFor(chinese, L"文字颜色 · 悬停或点击选色与不透明度", L"Text Color · Hover or click for color & opacity");
            }
        case ToolbarCommand::SelectColorChannel:
            if (button.tool == MarkupTool::Arrow) {
                if (button.intParam == 1) {
                    return button.boolParam
                        ? tools3000::core::trWCstrFor(chinese, L"箭头描边 · 已开启 · 再点关闭 · 滚轮调粗细", L"Arrow Outline · ON · Click again to turn off · Scroll width")
                        : tools3000::core::trWCstrFor(chinese, L"箭头描边 · 已关闭 · 点击开启并选描边色", L"Arrow Outline · OFF · Click to enable & pick color");
                }
                return tools3000::core::trWCstrFor(chinese, L"箭身主色 · 点击后在右侧选色", L"Arrow Main Color · Pick color on right");
            }
            if (button.intParam == 1) {
                return button.boolParam
                    ? tools3000::core::trWCstrFor(chinese, L"填充 · 已开启 · 悬停或点击设置开关、颜色与不透明度", L"Fill · ON · Hover or click for toggle, color & opacity")
                    : tools3000::core::trWCstrFor(chinese, L"填充 · 已关闭 · 悬停或点击开启并选填充色", L"Fill · OFF · Hover or click to enable & pick fill color");
            }
            return button.boolParam
                ? tools3000::core::trWCstrFor(chinese, L"边框 · 已开启 · 悬停或点击设置开关、颜色、线型与粗细", L"Border · ON · Hover or click for toggle, color, style & width")
                : tools3000::core::trWCstrFor(chinese, L"边框 · 已关闭 · 悬停或点击开启并选边框色", L"Border · OFF · Hover or click to enable & pick border color");
        case ToolbarCommand::ClearColorChannel:
            return tools3000::core::trWCstrFor(chinese, L"无色 · 一键关闭当前边框 / 填充 / 描边通道", L"None · Turn off current border, fill, or outline channel");
        case ToolbarCommand::ToggleArrowShadow:
            return button.boolParam
                ? tools3000::core::trWCstrFor(chinese, L"箭头投影 · 已开启 · 点击关闭阴影", L"Arrow Shadow · ON · Click to disable shadow")
                : tools3000::core::trWCstrFor(chinese, L"箭头投影 · 已关闭 · 点击开启柔和阴影", L"Arrow Shadow · OFF · Click to enable soft shadow");
        case ToolbarCommand::ToggleArrowAppearanceDropdown:
            return tools3000::core::trWCstrFor(chinese, L"箭头外观 · 柔和投影与外描边开关 / 粗细 / 颜色", L"Arrow Appearance · Soft shadow & outline width/color");
        case ToolbarCommand::CycleStrokeWidth:
            switch (button.tool) {
                case MarkupTool::Text:
                    return chinese ? L"调节文本字号 (滚轮微调)" : L"Font Size (Scroll to adjust)";
                case MarkupTool::Mosaic:
                    return chinese ? L"调节马赛克粒度 (滚轮微调)" : L"Mosaic Size (Scroll to adjust)";
                case MarkupTool::Blur:
                    return chinese ? L"调节模糊强度 (滚轮微调)" : L"Blur Strength (Scroll to adjust)";
                case MarkupTool::Inpaint:
                    return tools3000::core::trWCstrFor(chinese, L"调节消除笔刷与形态 (滚轮微调)", L"Inpaint Mode & Brush (Scroll to adjust)");
                case MarkupTool::Eraser:
                    return tools3000::core::trWCstrFor(
                        chinese,
                        L"调节橡皮擦半径 (滚轮微调)",
                        L"Eraser Radius (Scroll to adjust)");
                case MarkupTool::Number:
                    return chinese ? L"调节序号尺寸 (滚轮微调)" : L"Badge Size (Scroll to adjust)";
                case MarkupTool::Magnifier:
                    return chinese ? L"调节镜框粗细 (滚轮微调)" : L"Rim Thickness (Scroll to adjust)";
                default:
                    return chinese ? L"调节线条粗细 (滚轮微调)" : L"Stroke Width (Scroll to adjust)";
            }
        case ToolbarCommand::CycleElementCornerRadius: return chinese ? L"调节标注圆角 (滚轮可直接微调)" : L"Corner Radius (Scroll to adjust)";
        case ToolbarCommand::ToggleLineStyleDropdown:
            return tools3000::core::trWCstrFor(chinese, L"线条样式 · 实线 / 虚线 / 点线 / 点划线 / 波浪线", L"Line Style · Solid / Dashed / Dotted / Dash-Dot / Wavy");
        case ToolbarCommand::SelectLineStyle:
            switch (button.lineStyleParam) {
                case LineStyle::Dashed:
                    return tools3000::core::trWCstrFor(chinese, L"长虚线 · 端点自适应对齐，收尾不残缺", L"Dashed · Phase-locked crisp ends");
                case LineStyle::Dotted:
                    return tools3000::core::trWCstrFor(chinese, L"点虚线 · 等距圆点阵列，缩放不粘连", L"Dotted · Even round dots at any size");
                case LineStyle::DashDot:
                    return tools3000::core::trWCstrFor(chinese, L"点划线 · 工程标注交替节拍", L"Dash-Dot · Technical alternating rhythm");
                case LineStyle::Wavy:
                    return tools3000::core::trWCstrFor(chinese, L"波浪线 · 自由缩放等幅流畅波形", L"Wavy · Smooth phase-locked wave");
                default:
                    return tools3000::core::trWCstrFor(chinese, L"实线 · 连续锐利矢量线条", L"Solid · Clean continuous vector line");
            }
        case ToolbarCommand::ToggleArrowStyleDropdown:
            return tools3000::core::trWCstrFor(chinese, L"箭头样式 · 含渐隐弧箭与 S 弯丝带曲线", L"Arrow Style · Includes Sweep Fade & S-Curve Ribbon");
        case ToolbarCommand::SelectArrowStyle:
            switch (button.arrowStyleParam) {
                case ArrowStyle::Thin:
                    return tools3000::core::trWCstrFor(chinese, L"细线箭头 · 轻盈开放翼尖，适合精细指引", L"Thin Arrow · Crisp open-wing pointer");
                case ArrowStyle::Tech:
                    return tools3000::core::trWCstrFor(chinese, L"燕尾箭头 · 锐利内凹尾翼，现代科技质感", L"Stealth Arrow · Sharp notched tail wing");
                case ArrowStyle::DoubleEnded:
                    return tools3000::core::trWCstrFor(chinese, L"双向箭头 · 两端对称标尺与区间对比", L"Double Arrow · Dual-ended range indicator");
                case ArrowStyle::SweepFade:
                    return tools3000::core::trWCstrFor(chinese, L"渐隐弧箭 · 拖绿柄指哪弯哪，尾端自然渐隐", L"Sweep Fade · Drag green handle to bend, soft fading tail");
                case ArrowStyle::CubicRibbon:
                    return tools3000::core::trWCstrFor(chinese, L"丝带曲线 · 双绿柄调 S 弯，按住 Shift 切线对齐", L"S-Curve Ribbon · Dual green handles, hold Shift to align");
                case ArrowStyle::HollowTapered:
                    return tools3000::core::trWCstrFor(chinese, L"空心锥形 · 尖尾渐宽倒钩轮廓，内部完全镂空", L"Hollow Tapered · Sharp tapered hollow outline");
                case ArrowStyle::SolidTapered:
                    return tools3000::core::trWCstrFor(chinese, L"实心锥形 · 尖尾渐宽倒钩实心箭头，醒目利落", L"Solid Tapered · Sharp tapered solid arrow");
                default:
                    return tools3000::core::trWCstrFor(chinese, L"标准箭头 · 经典实心三角箭头", L"Standard Arrow · Classic solid triangle tip");
            }
        case ToolbarCommand::ToggleCurveMode:
            if (button.intParam == 1) {
                return chinese ? L"折线连接 (可连续点击多点，双击/右键完成)" : L"Straight Polyline (Click multiple points, double/right-click to finish)";
            }
            if (button.intParam == 2) {
                return chinese ? L"美感曲线连接 (可连续点击多点，双击/右键完成)" : L"Smooth Curve (Click multiple points, double/right-click to finish)";
            }
            return chinese ? L"折线 / 平滑曲线切换" : L"Toggle Smooth Curve";
        case ToolbarCommand::ToggleLineArrow: return chinese ? L"启用端点箭头样式" : L"Enable Endpoint Caps";
        case ToolbarCommand::ToggleStartCapDropdown: return chinese ? L"起点端点样式 (10种)" : L"Start Endpoint Style (10 types)";
        case ToolbarCommand::SelectStartCap: return chinese ? L"选择起点端点样式" : L"Select Start Cap";
        case ToolbarCommand::ToggleEndCapDropdown: return chinese ? L"终点端点样式 (10种)" : L"End Endpoint Style (10 types)";
        case ToolbarCommand::SelectEndCap: return chinese ? L"选择终点端点样式" : L"Select End Cap";
        case ToolbarCommand::SelectMosaicType: return chinese ? (button.intParam == 0 ? L"像素马赛克" : L"高斯模糊") : (button.intParam == 0 ? L"Pixel Mosaic" : L"Gaussian Blur");
        case ToolbarCommand::ToggleEffectBrushMode:
            return button.intParam == 1
                ? tools3000::core::trWCstrFor(chinese, L"自由画笔涂抹 · 沿笔刷路径精准打码或消除", L"Freehand Brush · Paint along cursor path")
                : tools3000::core::trWCstrFor(chinese, L"矩形框选 · 拖拽矩形覆盖区域", L"Rectangle Box · Drag rectangular region");
        case ToolbarCommand::SelectTextMarkupMode: {
            switch (static_cast<TextMarkupMode>(button.intParam)) {
                case TextMarkupMode::Highlight:
                    return tools3000::core::trWCstrFor(chinese, L"智能划词荧光 · 自动吸附识别文字行高亮", L"Smart Text Highlight · Auto-snaps to OCR text lines");
                case TextMarkupMode::WavyUnderline:
                    return tools3000::core::trWCstrFor(chinese, L"智能划词波浪线 · 自动贴合文字底边", L"Smart Wavy Underline · Auto-snaps under OCR text");
                case TextMarkupMode::StraightUnderline:
                    return tools3000::core::trWCstrFor(chinese, L"智能划词下划线 · 自动贴合文字底边", L"Smart Underline · Auto-snaps under OCR text");
                default:
                    return tools3000::core::trWCstrFor(chinese, L"自由矩形高亮 · 拖绘任意半透明高亮区", L"Free Region Highlight · Drag translucent highlight box");
            }
        }
        case ToolbarCommand::ResetNumberCounter: return chinese ? L"重置序号起始编号为 1" : L"Reset Number Counter (1)";
        case ToolbarCommand::RecordToggleWindowLock:
            if (button.intParam == 1) {
                return tools3000::core::trWCstrFor(
                    chinese,
                    L"独立窗口录制 (WGC 遮挡不穿帮) · 点击切换范围或更换窗口",
                    L"Window Capture (Occlusion-proof WGC) · Click to switch scope or window");
            }
            if (button.intParam == 2) {
                return tools3000::core::trWCstrFor(
                    chinese,
                    L"全屏录制 · 点击切换区域/窗口或更换显示器",
                    L"Fullscreen Capture · Click to switch region/window or display");
            }
            return tools3000::core::trWCstrFor(
                chinese,
                L"区域录制 · 点击切换独立窗口 (WGC) 或全屏录制",
                L"Region Capture · Click to switch to Window (WGC) or Fullscreen");
        case ToolbarCommand::RecordToggleFormat: return chinese ? L"录制格式 (MP4 / GIF)" : L"Recording Format (MP4 / GIF)";
        case ToolbarCommand::RecordCycleFps: return chinese ? L"录制帧率" : L"Frame Rate";
        case ToolbarCommand::RecordCycleQuality: return chinese ? L"录制画质" : L"Video Quality";
        case ToolbarCommand::RecordToggleStudio:
            if (button.intParam == 1) {
                return tools3000::core::trWCstrFor(chinese, L"GIF 格式直接保存，不进入演播室", L"GIF saves directly without Studio");
            }
            return button.boolParam
                ? tools3000::core::trWCstrFor(chinese, L"本次录完进入演播室（已开 · 仅本次生效）", L"Enter Studio after this recording (ON · This session only)")
                : tools3000::core::trWCstrFor(chinese, L"本次录完进入演播室（已关 · 仅本次生效）", L"Enter Studio after this recording (OFF · This session only)");
        case ToolbarCommand::RecordCycleClickEffect: return chinese ? L"鼠标自动运镜与点击波纹" : L"Auto Zoom & Click Ripple";
        case ToolbarCommand::RecordToggleKeycast: return chinese ? L"按键回显 (Keycast)" : L"Keycast Overlay";
        case ToolbarCommand::RecordToggleSystemAudio:
            return button.boolParam
                ? (chinese ? L"系统声音: 已开启 (点击静音)" : L"System Audio: ON (Click to mute)")
                : (chinese ? L"系统声音: 已静音 (点击开启)" : L"System Audio: Muted (Click to enable)");
        case ToolbarCommand::RecordToggleMicrophone: {
            const std::wstring srcTag = button.tooltipHint.empty()
                ? (chinese ? L"系统默认" : L"System Default")
                : button.tooltipHint;
            return button.boolParam
                ? (chinese ? std::format(L"麦克风: 已开启 · {} (点击静音)", srcTag)
                           : std::format(L"Microphone: ON · {} (Click to mute)", srcTag))
                : (chinese ? L"麦克风: 已静音 (点击开启)" : L"Microphone: Muted (Click to enable)");
        }
        case ToolbarCommand::RecordSelectMicSource: {
            const std::wstring srcTag = button.tooltipHint.empty()
                ? (chinese ? L"系统默认" : L"System Default")
                : button.tooltipHint;
            return chinese
                ? std::format(L"选择麦克风来源 (当前: {})", srcTag)
                : std::format(L"Select Microphone Source (Current: {})", srcTag);
        }
        case ToolbarCommand::RecordToggleSettingsMenu:
            return chinese ? L"更多录屏选项 (自动运镜 / 倒计时 / 降噪)" : L"Recording Options (Auto Zoom / Countdown / Noise Suppression)";
        case ToolbarCommand::RecordStartConfirm: return chinese ? L"开始录制 (Enter)" : L"Start Recording (Enter)";
        default: return L"";
    }
}

D2D1_RECT_F calculateTooltipRect(const D2D1_RECT_F& buttonRect, float tw, float th, float scale,
                                 D2D1_SIZE_F surfaceSize, const D2D1_RECT_F& selRect,
                                 const D2D1_RECT_F& secondaryRect,
                                 const D2D1_RECT_F& primaryRect,
                                 bool isVerticalSideBar,
                                 const D2D1_RECT_F* viewportBounds) {
    const float safeScale = (scale > 0.0f) ? scale : 1.0f;
    const float edgePad = 4.0f * safeScale;
    const float gap = 6.0f * safeScale;
    const bool selValid = (selRect.right > selRect.left && selRect.bottom > selRect.top);
    const bool useVp = (viewportBounds != nullptr &&
                        viewportBounds->right > viewportBounds->left + 32.0f &&
                        viewportBounds->bottom > viewportBounds->top + 32.0f);
    const float vpLeft = useVp ? viewportBounds->left : 0.0f;
    const float vpTop = useVp ? viewportBounds->top : 0.0f;
    const float vpRight = useVp ? viewportBounds->right : surfaceSize.width;
    const float vpBottom = useVp ? viewportBounds->bottom : surfaceSize.height;

    // 1. 选区侧边竖排圆钮专属侧向水平弹出（彻底杜绝上下遮挡相邻侧边圆钮）
    if (isVerticalSideBar) {
        const float bcy = (buttonRect.top + buttonRect.bottom) * 0.5f;
        const float minTy = vpTop + edgePad;
        const float maxTy = (std::max)(minTy, vpBottom - th - edgePad);
        const float ty = std::clamp(bcy - th * 0.5f, minTy, maxTy);
        const float sideGap = 8.0f * safeScale;

        const bool preferRight = !selValid || buttonRect.left >= selRect.right - 2.0f * safeScale;
        float tx = preferRight ? (buttonRect.right + sideGap) : (buttonRect.left - tw - sideGap);
        if (preferRight && tx + tw > vpRight - edgePad) {
            tx = buttonRect.left - tw - sideGap;
        } else if (!preferRight && tx < vpLeft + edgePad) {
            tx = buttonRect.right + sideGap;
        }
        const float minTx = vpLeft + edgePad;
        const float maxTx = (std::max)(minTx, vpRight - tw - edgePad);
        tx = std::clamp(tx, minTx, maxTx);
        return D2D1::RectF(tx, ty, tx + tw, ty + th);
    }

    // 2. 水平主/副工具栏跨栏双向防遮挡弹出（保留清晰呼吸间隙，优先不覆盖选区边线与内部边缘）
    float bcx = (buttonRect.left + buttonRect.right) * 0.5f;
    float minTx = vpLeft + 8.0f * safeScale;
    float maxTx = (std::max)(minTx, vpRight - tw - 8.0f * safeScale);
    float tx = std::clamp(bcx - tw * 0.5f, minTx, maxTx);

    const bool hasPrimary = (primaryRect.right > primaryRect.left && primaryRect.bottom > primaryRect.top);
    const bool hasSecondary = (secondaryRect.right > secondaryRect.left && secondaryRect.bottom > secondaryRect.top);

    auto horizOverlaps = [&](const D2D1_RECT_F& bar) {
        return (tx < bar.right + 4.0f * safeScale) && (tx + tw > bar.left - 4.0f * safeScale);
    };
    auto containsButton = [&](const D2D1_RECT_F& bar) {
        if (bar.right <= bar.left || bar.bottom <= bar.top) return false;
        const float bcy = (buttonRect.top + buttonRect.bottom) * 0.5f;
        return (bcx >= bar.left - 4.0f * safeScale && bcx <= bar.right + 4.0f * safeScale &&
                bcy >= bar.top - 4.0f * safeScale && bcy <= bar.bottom + 4.0f * safeScale);
    };

    // 定位按钮所属宿主工具栏的外框顶/底边，以面板真实外缘计呼吸间隙（避免贴死面板圆角边）
    float hostTop = buttonRect.top;
    float hostBottom = buttonRect.bottom;
    bool hasHostBar = false;
    if (hasPrimary && containsButton(primaryRect)) {
        hostTop = (std::min)(hostTop, primaryRect.top);
        hostBottom = (std::max)(hostBottom, primaryRect.bottom);
        hasHostBar = true;
    } else if (hasSecondary && containsButton(secondaryRect)) {
        hostTop = (std::min)(hostTop, secondaryRect.top);
        hostBottom = (std::max)(hostBottom, secondaryRect.bottom);
        hasHostBar = true;
    }

    // 检查按钮正上方/正下方是否紧贴着另一条工具栏（主栏或二级属性栏）
    bool barImmediatelyAbove = false;
    bool barImmediatelyBelow = false;
    float combinedTop = hostTop;
    float combinedBottom = hostBottom;

    auto inspectBar = [&](const D2D1_RECT_F& bar) {
        if (bar.right <= bar.left || bar.bottom <= bar.top) return;
        combinedTop = (std::min)(combinedTop, bar.top);
        combinedBottom = (std::max)(combinedBottom, bar.bottom);
        if (!horizOverlaps(bar)) return;
        // 若该 bar 位于当前按钮正上方紧邻区域（距离 <= 22*scale）
        if (bar.bottom <= buttonRect.top + 4.0f * safeScale &&
            buttonRect.top - bar.bottom <= 22.0f * safeScale) {
            barImmediatelyAbove = true;
        }
        // 若该 bar 位于当前按钮正下方紧邻区域
        if (bar.top >= buttonRect.bottom - 4.0f * safeScale &&
            bar.top - buttonRect.bottom <= 22.0f * safeScale) {
            barImmediatelyBelow = true;
        }
    };
    if (hasPrimary) inspectBar(primaryRect);
    if (hasSecondary) inspectBar(secondaryRect);

    const float outerGap = hasHostBar ? (7.0f * safeScale) : gap;
    const float safeEdgePad = (hasHostBar || hasPrimary || hasSecondary) ? (8.0f * safeScale) : edgePad;
    const float minTy = vpTop + safeEdgePad;
    const float maxTy = (std::max)(minTy, vpBottom - th - safeEdgePad);

    const float upwardY = barImmediatelyAbove ? (combinedTop - th - outerGap) : (hostTop - th - outerGap);
    const float downwardY = barImmediatelyBelow ? (combinedBottom + outerGap) : (hostBottom + outerGap);
    const bool upwardFits = (upwardY >= minTy);
    const bool downwardFits = (downwardY + th <= vpBottom - safeEdgePad);

    const bool toolbarBelowSelection = selValid && (hostTop >= selRect.bottom - 4.0f * safeScale);
    const bool toolbarAboveSelection = selValid && (hostBottom <= selRect.top + 4.0f * safeScale);
    const bool upwardInvadesSelection = selValid &&
        (upwardY < selRect.bottom + 2.0f * safeScale) &&
        (upwardY + th > selRect.top - 2.0f * safeScale);

    float ty = 0.0f;
    if (barImmediatelyAbove && !barImmediatelyBelow) {
        // 二级属性栏位于主工具栏正下方（或主栏在上方栏下方） -> 优先向下弹出，绝不遮挡上方工具栏
        ty = downwardFits ? downwardY : upwardY;
    } else if (toolbarBelowSelection && (!hasSecondary || upwardInvadesSelection)) {
        // 主栏位于选区正下方：下方无二级栏，或向上弹出会切进选区底边/选区内部时，
        // 若下方（跨过二级栏后）留有充裕屏幕空间则优先朝外向下弹出，彻底不压选区边线与屏幕顶边
        if (downwardFits) {
            ty = downwardY;
        } else if (upwardFits) {
            ty = upwardY;
        } else {
            ty = downwardY;
        }
    } else if (toolbarAboveSelection && !barImmediatelyAbove) {
        // 工具栏位于选区正上方 -> 优先朝外向上弹出，避免切入选区顶边；顶边不足再翻转跨栏向下
        ty = upwardFits ? upwardY : downwardY;
    } else if (barImmediatelyBelow && !barImmediatelyAbove) {
        // 无选区约束且下方紧贴二级栏 -> 优先向上弹出；顶部空间不足翻转时跨过二级栏底边
        ty = upwardFits ? upwardY : downwardY;
    } else {
        ty = upwardFits ? upwardY : downwardY;
    }

    ty = std::clamp(ty, minTy, maxTy);
    return D2D1::RectF(tx, ty, tx + tw, ty + th);
}

void transitionToRecordMode(CaptureState& state) {
    if (state.mode == OverlayMode::RecordRegion) return;
    state.mode = OverlayMode::RecordRegion;
    state.markup.clearAll();
    state.activeElement = nullptr;
    closeAllCapturePopups(state, false);
    state.toolbarLayoutValid = false;
    if (state.options.showShortcutHints && state.state.load() != OverlayState::Idle) {
        ShortcutHintOverlay::instance().show(ShortcutHintContext::RecordSelecting);
    }
    const bool zh = tools3000::core::isUiLanguageChinese();
    state.loupeToastUntil = GetTickCount() + 1500;
    state.loupeToastMessage = tools3000::core::trWCstrFor(zh, L"已切换至区域录屏模式", L"Switched to Record Mode");
}

SizeMenuLayout computeSizeMenuLayoutFromRect(const D2D1_RECT_F& menuRect, float scale) {
    const float s = std::clamp(scale > 0.0f ? scale : 1.0f, 1.0f, 5.0f);
    SizeMenuLayout out{};
    out.menuRect = menuRect;

    const float menuX = menuRect.left;
    const float menuY = menuRect.top;
    const float menuW = menuRect.right - menuRect.left;
    const float padX = 14.0f * s;

    // 1. 顶部 px / dp 双联分段滑块胶囊 (Segmented Pill Switcher)
    const float segTop = menuY + 12.0f * s;
    const float segH = 30.0f * s;
    out.segmentTrackRect = D2D1::RectF(menuX + padX, segTop, menuX + menuW - padX, segTop + segH);

    const float inset = 2.5f * s;
    const float midX = (out.segmentTrackRect.left + out.segmentTrackRect.right) * 0.5f;
    out.pxSegmentRect = D2D1::RectF(out.segmentTrackRect.left + inset, segTop + inset, midX - 1.0f * s, segTop + segH - inset);
    out.dpSegmentRect = D2D1::RectF(midX + 1.0f * s, segTop + inset, out.segmentTrackRect.right - inset, segTop + segH - inset);

    // 2. 单行换算关系说明条 + 微晶细分隔线
    const float formulaTop = segTop + segH + 6.0f * s;
    const float formulaH = 20.0f * s;
    out.formulaRect = D2D1::RectF(menuX + padX + 2.0f * s, formulaTop, menuX + menuW - padX, formulaTop + formulaH);
    out.dividerY = formulaTop + formulaH + 5.0f * s;

    // 3. 显示坐标行 + 4. 显示单位行 (整行对齐 + 右侧胶囊 Toggle 开关垂直中心绝对同轴)
    const float rowPadX = 8.0f * s;
    const float rowH = 30.0f * s;
    const float swW = 32.0f * s;
    const float swH = 18.0f * s;
    const float swX = menuX + menuW - padX - swW;

    const float row3Top = out.dividerY + 6.0f * s;
    const float sw3Y = row3Top + (rowH - swH) * 0.5f;
    out.positionRowRect = D2D1::RectF(menuX + rowPadX, row3Top, menuX + menuW - rowPadX, row3Top + rowH);
    out.positionSwitchRect = D2D1::RectF(swX, sw3Y, swX + swW, sw3Y + swH);

    const float row4Top = row3Top + rowH + 2.0f * s;
    const float sw4Y = row4Top + (rowH - swH) * 0.5f;
    out.unitRowRect = D2D1::RectF(menuX + rowPadX, row4Top, menuX + menuW - rowPadX, row4Top + rowH);
    out.unitSwitchRect = D2D1::RectF(swX, sw4Y, swX + swW, sw4Y + swH);

    // 5. 常用固定像素尺寸预设 + 自定义精确尺寸 (W × H)
    out.presetsDividerY = row4Top + rowH + 6.0f * s;
    const float headerTop = out.presetsDividerY + 5.0f * s;
    const float headerH = 18.0f * s;
    out.presetsHeaderRect = D2D1::RectF(menuX + padX, headerTop, menuX + menuW - padX, headerTop + headerH);

    const float chipGap = 5.0f * s;
    const float chipH = 24.0f * s;
    const float innerW = menuW - padX * 2.0f;
    const float row1Y = headerTop + headerH + 4.0f * s;
    const float row1W = (innerW - chipGap) * 0.5f;
    out.presetChipRects[0] = D2D1::RectF(menuX + padX, row1Y, menuX + padX + row1W, row1Y + chipH);
    out.presetChipRects[1] = D2D1::RectF(menuX + padX + row1W + chipGap, row1Y, menuX + padX + innerW, row1Y + chipH);

    const float row2Y = row1Y + chipH + chipGap;
    const float row2W = (innerW - chipGap * 2.0f) / 3.0f;
    out.presetChipRects[2] = D2D1::RectF(menuX + padX, row2Y, menuX + padX + row2W, row2Y + chipH);
    out.presetChipRects[3] = D2D1::RectF(menuX + padX + row2W + chipGap, row2Y, menuX + padX + row2W * 2.0f + chipGap, row2Y + chipH);
    out.presetChipRects[4] = D2D1::RectF(menuX + padX + (row2W + chipGap) * 2.0f, row2Y, menuX + padX + innerW, row2Y + chipH);

    const float customTop = row2Y + chipH + 7.0f * s;
    const float customH = 28.0f * s;
    out.customSizeRowRect = D2D1::RectF(menuX + rowPadX, customTop, menuX + menuW - rowPadX, customTop + customH);

    return out;
}

SizeMenuLayout computeSizeMenuLayout(const D2D1_RECT_F& hudRect, D2D1_SIZE_F surfaceSize, float scale,
                                     const D2D1_RECT_F* viewportBounds) {
    const float s = std::clamp(scale > 0.0f ? scale : 1.0f, 1.0f, 5.0f);
    const float menuW = 248.0f * s;
    const float menuH = 266.0f * s;
    const float margin = 6.0f * s;
    const float gap = 8.0f * s;

    const bool useVp = (viewportBounds != nullptr &&
                        viewportBounds->right > viewportBounds->left + 32.0f &&
                        viewportBounds->bottom > viewportBounds->top + 32.0f);
    const float vpLeft = useVp ? viewportBounds->left : 0.0f;
    const float vpTop = useVp ? viewportBounds->top : 0.0f;
    const float vpRight = useVp ? viewportBounds->right : surfaceSize.width;
    const float vpBottom = useVp ? viewportBounds->bottom : surfaceSize.height;

    const float minX = vpLeft + margin;
    const float minY = vpTop + margin;
    float menuX = std::clamp(hudRect.left, minX, (std::max)(minX, vpRight - menuW - margin));
    float menuY = hudRect.top - menuH - gap;
    if (menuY < minY) {
        menuY = hudRect.bottom + gap;
    }
    if (menuY + menuH > vpBottom - margin) {
        menuY = hudRect.top - menuH - gap;
    }
    menuY = std::clamp(menuY, minY, (std::max)(minY, vpBottom - menuH - margin));

    return computeSizeMenuLayoutFromRect(D2D1::RectF(menuX, menuY, menuX + menuW, menuY + menuH), s);
}

void adjustPaletteColorByWheel(CaptureState& state, MarkupTool btnTool, int delta, bool adjustBrightness) {
    const int stepSign = (delta > 0) ? 1 : (delta < 0 ? -1 : 0);
    if (stepSign == 0) return;

    auto applyAdjust = [&](MarkupColor& col) {
        if (adjustBrightness) {
            const float rf = col.r / 255.0f;
            const float gf = col.g / 255.0f;
            const float bf = col.b / 255.0f;
            const float cmax = (std::max)({rf, gf, bf});
            const float cmin = (std::min)({rf, gf, bf});
            const float diff = cmax - cmin;
            float h = 0.0f;
            if (diff > 1e-5f) {
                if (cmax == rf) {
                    h = std::fmod((gf - bf) / diff, 6.0f);
                    if (h < 0.0f) h += 6.0f;
                } else if (cmax == gf) {
                    h = (bf - rf) / diff + 2.0f;
                } else {
                    h = (rf - gf) / diff + 4.0f;
                }
                h *= 60.0f;
            }
            float s = (cmax > 1e-5f) ? (diff / cmax) : 0.0f;
            float v = cmax;
            const float step = static_cast<float>(stepSign) * 0.06f;
            if (stepSign > 0 && v >= 0.999f && s > 0.0f) {
                s = std::clamp(s - 0.06f, 0.0f, 1.0f);
            } else {
                v = std::clamp(v + step, 0.0f, 1.0f);
            }
            const float c = v * s;
            const float x = c * (1.0f - std::abs(std::fmod(h / 60.0f, 2.0f) - 1.0f));
            const float m = v - c;
            float r1 = 0.0f, g1 = 0.0f, b1 = 0.0f;
            if (h < 60.0f)       { r1 = c;    g1 = x;    b1 = 0.0f; }
            else if (h < 120.0f) { r1 = x;    g1 = c;    b1 = 0.0f; }
            else if (h < 180.0f) { r1 = 0.0f; g1 = c;    b1 = x;    }
            else if (h < 240.0f) { r1 = 0.0f; g1 = x;    b1 = c;    }
            else if (h < 300.0f) { r1 = x;    g1 = 0.0f; b1 = c;    }
            else                 { r1 = c;    g1 = 0.0f; b1 = x;    }
            col.r = static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround((r1 + m) * 255.0f)), 0, 255));
            col.g = static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround((g1 + m) * 255.0f)), 0, 255));
            col.b = static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround((b1 + m) * 255.0f)), 0, 255));
        } else {
            const int curA = (col.a > 0) ? static_cast<int>(col.a) : 255;
            col.a = static_cast<uint8_t>(std::clamp(curA + stepSign * 15, 30, 255));
        }
    };

    const bool forMagnifier = (btnTool == MarkupTool::Magnifier || state.currentTool == MarkupTool::Magnifier ||
                               (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier));
    const bool forText = (btnTool == MarkupTool::Text || state.currentTool == MarkupTool::Text ||
                          (state.activeElement && state.activeElement->tool == MarkupTool::Text));
    if (forText && !forMagnifier && state.currentTextColorTarget != TextColorTarget::Text) {
        MarkupColor* targetStateCol = nullptr;
        if (state.currentTextColorTarget == TextColorTarget::Outline) {
            if (state.activeElement && state.activeElement->tool == MarkupTool::Text && !state.activeElement->textOutlineColor.isAuto()) {
                state.currentTextOutlineColor = state.activeElement->textOutlineColor;
            } else if (state.currentTextOutlineColor.isAuto()) {
                state.currentTextOutlineColor = MarkupColor::White();
            }
            targetStateCol = &state.currentTextOutlineColor;
        } else if (state.currentTextColorTarget == TextColorTarget::BoxBorder) {
            if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
                state.currentTextBoxBorderColor = state.activeElement->textBoxBorderColor;
            }
            targetStateCol = &state.currentTextBoxBorderColor;
        } else if (state.currentTextColorTarget == TextColorTarget::BoxFill) {
            if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
                state.currentTextBoxFillColor = state.activeElement->textBoxFillColor;
            }
            targetStateCol = &state.currentTextBoxFillColor;
        }
        if (targetStateCol) {
            applyAdjust(*targetStateCol);
            if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
                if (state.currentTextColorTarget == TextColorTarget::Outline) {
                    state.activeElement->textOutlineColor = *targetStateCol;
                    state.activeElement->textOutline = true;
                    state.activeElement->hasCustomOutline = true;
                } else if (state.currentTextColorTarget == TextColorTarget::BoxBorder) {
                    state.activeElement->textBoxBorderColor = *targetStateCol;
                    if (state.activeElement->isCurvedText) state.activeElement->curvedTextShowPath = true;
                    else state.activeElement->textBoxBorder = true;
                } else if (state.currentTextColorTarget == TextColorTarget::BoxFill) {
                    state.activeElement->textBoxFillColor = *targetStateCol;
                    state.activeElement->textBoxFill = true;
                }
                state.activeElement->textRenderSize = cv::Size(0, 0);
            }
            for (auto& btn : state.secondaryToolbarButtons) {
                if (btn.command == ToolbarCommand::ChooseCustomColor) {
                    btn.color = *targetStateCol;
                }
            }
            saveUserMarkupPreferences(state);
            state.toolbarLayoutValid = false;
            return;
        }
    }
    const bool forShape = (btnTool == MarkupTool::Rectangle || btnTool == MarkupTool::Ellipse ||
                           state.currentTool == MarkupTool::Rectangle || state.currentTool == MarkupTool::Ellipse);
    if (forShape && !forMagnifier && !forText) {
        if (state.currentShapeColorChannel == 1) {
            if (state.activeElement && (state.activeElement->tool == MarkupTool::Rectangle || state.activeElement->tool == MarkupTool::Ellipse) &&
                state.activeElement->fill && !state.activeElement->color.isAuto()) {
                state.currentShapeFillColor = state.activeElement->color;
            }
            applyAdjust(state.currentShapeFillColor);
            state.currentFillMode = true;
            const MarkupTool shapeTool =
                (state.activeElement &&
                 (state.activeElement->tool == MarkupTool::Rectangle || state.activeElement->tool == MarkupTool::Ellipse))
                    ? state.activeElement->tool
                    : state.currentTool;
            state.saveFillStyleForTool(shapeTool);
            if (state.activeElement && (state.activeElement->tool == MarkupTool::Rectangle || state.activeElement->tool == MarkupTool::Ellipse)) {
                if (!state.activeElement->fill) {
                    state.activeElement->textOutlineColor = state.activeElement->color;
                    state.activeElement->outlineThickness = state.currentShapeBorderEnabled ? state.activeElement->thickness : 0.0f;
                    state.activeElement->hasCustomOutline = true;
                    state.activeElement->fill = true;
                }
                state.activeElement->color = state.currentShapeFillColor;
            }
            for (auto& btn : state.secondaryToolbarButtons) {
                if (btn.command == ToolbarCommand::ChooseCustomColor) {
                    btn.color = state.currentShapeFillColor;
                }
            }
        } else {
            if (state.activeElement && (state.activeElement->tool == MarkupTool::Rectangle || state.activeElement->tool == MarkupTool::Ellipse)) {
                state.currentColor = state.effectiveShapeBorderColor(state.activeElement->tool);
            }
            applyAdjust(state.currentColor);
            state.currentShapeBorderEnabled = true;
            state.saveCurrentToToolFamily(state.currentTool);
            if (state.activeElement && (state.activeElement->tool == MarkupTool::Rectangle || state.activeElement->tool == MarkupTool::Ellipse)) {
                if (state.activeElement->fill) {
                    state.activeElement->textOutlineColor = state.currentColor;
                    state.activeElement->hasCustomOutline = true;
                    if (state.activeElement->outlineThickness <= 0.05f) {
                        state.activeElement->outlineThickness = static_cast<float>(std::clamp(state.currentStrokeWidth, 1, 30));
                    }
                } else {
                    state.activeElement->color = state.currentColor;
                }
            }
            for (auto& btn : state.secondaryToolbarButtons) {
                if (btn.command == ToolbarCommand::ChooseCustomColor) {
                    btn.color = state.currentColor;
                }
            }
        }
        saveUserMarkupPreferences(state);
        state.toolbarLayoutValid = false;
        return;
    }

    if (state.isEditingOutlineColor && !forMagnifier) {
        const bool isArrowTarget = (btnTool == MarkupTool::Arrow || state.currentTool == MarkupTool::Arrow ||
                                    (state.activeElement && state.activeElement->tool == MarkupTool::Arrow));
        const bool isShapeTarget = (btnTool == MarkupTool::Rectangle || btnTool == MarkupTool::Ellipse ||
                                    state.currentTool == MarkupTool::Rectangle || state.currentTool == MarkupTool::Ellipse ||
                                    (state.activeElement && (state.activeElement->tool == MarkupTool::Rectangle ||
                                                             state.activeElement->tool == MarkupTool::Ellipse)));
        MarkupColor* borderTargetCol = &state.currentTextOutlineColor;
        if (isArrowTarget) {
            if (state.activeElement && state.activeElement->tool == MarkupTool::Arrow &&
                state.activeElement->hasCustomOutline && !state.activeElement->textOutlineColor.isAuto()) {
                state.currentArrowOutlineColor = state.activeElement->textOutlineColor;
            }
            if (state.currentArrowOutlineWidth <= 0) {
                state.currentArrowOutlineWidth = 2;
            }
            borderTargetCol = &state.currentArrowOutlineColor;
        } else if (isShapeTarget) {
            if (state.activeElement && !state.activeElement->textOutlineColor.isAuto()) {
                state.currentShapeBorderColor = state.activeElement->textOutlineColor;
            } else if (state.currentShapeBorderColor.isAuto()) {
                state.currentShapeBorderColor = state.currentColor;
            }
            if (state.currentShapeBorderWidth <= 0) {
                state.currentShapeBorderWidth = 2;
            }
            borderTargetCol = &state.currentShapeBorderColor;
        } else {
            if (state.activeElement && !state.activeElement->textOutlineColor.isAuto()) {
                state.currentTextOutlineColor = state.activeElement->textOutlineColor;
            } else if (state.currentTextOutlineColor.isAuto()) {
                state.currentTextOutlineColor = MarkupColor::White();
            }
        }
        applyAdjust(*borderTargetCol);
        if (state.activeElement) {
            state.activeElement->textOutlineColor = *borderTargetCol;
            state.activeElement->hasCustomOutline = true;
            if (isArrowTarget) {
                if (state.activeElement->outlineThickness <= 0.05f) {
                    state.activeElement->outlineThickness = static_cast<float>(state.currentArrowOutlineWidth);
                }
            } else if (isShapeTarget) {
                if (state.activeElement->outlineThickness <= 0.05f) {
                    state.activeElement->outlineThickness = static_cast<float>(state.currentShapeBorderWidth);
                }
            } else {
                state.activeElement->textOutline = true;
            }
            if (state.activeElement->tool == MarkupTool::Text) {
                state.activeElement->textRenderSize = cv::Size(0, 0);
            }
        }
        for (auto& btn : state.secondaryToolbarButtons) {
            if (btn.command == ToolbarCommand::ChooseCustomColor) {
                btn.color = *borderTargetCol;
            }
        }
        saveUserMarkupPreferences(state);
        state.toolbarLayoutValid = false;
        return;
    }

    if (state.activeElement && !state.activeElement->color.isAuto()) {
        if (forMagnifier) {
            state.currentMagnifierColor = state.activeElement->color;
        } else {
            state.currentColor = state.activeElement->color;
        }
    }

    if (forMagnifier) {
        applyAdjust(state.currentMagnifierColor);
        state.currentColor = state.currentMagnifierColor;
    } else {
        applyAdjust(state.currentColor);
    }
    if (state.activeElement) {
        state.activeElement->color =
            (state.activeElement->tool == MarkupTool::Magnifier)
                ? state.currentMagnifierColor
                : state.currentColor;
        if (state.activeElement->tool == MarkupTool::Text) {
            state.activeElement->textRenderSize = cv::Size(0, 0);
        }
    }
    for (auto& btn : state.secondaryToolbarButtons) {
        if (btn.command == ToolbarCommand::ChooseCustomColor) {
            btn.color = (btn.tool == MarkupTool::Magnifier)
                ? state.currentMagnifierColor
                : state.currentColor;
        }
    }
    saveUserMarkupPreferences(state);
    state.toolbarLayoutValid = false;
}

}  // namespace tools3000::capture
