#include "capture/CaptureDropdownMenu.h"
#include "core/i18n/UiI18n.h"

#include "capture/AudioCapture.h"
#include "core/config/ConfigManager.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <format>
#include <string>

namespace tools3000::capture {

namespace {

const char* recordFormatConfigId(RecordFormat fmt) noexcept {
    switch (fmt) {
        case RecordFormat::MP4_H265: return "mp4_h265";
        case RecordFormat::WebM_VP9: return "webm_vp9";
        case RecordFormat::GIF:      return "gif";
        default:                     return "mp4_h264";
    }
}

RecordFormat resolveRememberedVideoFormat(const CaptureState& state) {
    if (state.recordSetup.format != RecordFormat::GIF) {
        return state.recordSetup.format;
    }
    const std::string saved = tools3000::core::ConfigManager::instance().get<std::string>(
        "/recording/videoFormat", "");
    if (saved == "mp4_h265") return RecordFormat::MP4_H265;
    if (saved == "webm_vp9") return RecordFormat::WebM_VP9;
    if (saved == "mp4_h264") return RecordFormat::MP4_H264;
    if (state.recordSetup.preferredVideoFormat != RecordFormat::GIF) {
        return state.recordSetup.preferredVideoFormat;
    }
    return RecordFormat::MP4_H264;
}

std::wstring truncateMicLabel(std::wstring text, std::size_t maxChars = 30) {
    if (text.size() > maxChars && maxChars > 3) {
        text.resize(maxChars - 1);
        text += L"…";
    }
    return text;
}

std::wstring cleanAudioDeviceTokens(std::wstring s) {
    auto eraseAll = [&](std::wstring_view needle) {
        std::size_t pos = 0;
        while ((pos = s.find(needle, pos)) != std::wstring::npos) {
            s.erase(pos, needle.size());
        }
    };
    eraseAll(L"(R)");
    eraseAll(L"(r)");
    eraseAll(L"(TM)");
    eraseAll(L"(tm)");
    eraseAll(L"®");
    eraseAll(L"™");

    // 折叠连续空格并修剪首尾空白
    std::wstring compact;
    compact.reserve(s.size());
    bool prevSpace = true;
    for (wchar_t ch : s) {
        const bool isSp = (ch == L' ' || ch == L'\t');
        if (isSp) {
            if (!prevSpace) compact.push_back(L' ');
            prevSpace = true;
        } else {
            compact.push_back(ch);
            prevSpace = false;
        }
    }
    if (!compact.empty() && compact.back() == L' ') {
        compact.pop_back();
    }
    return compact;
}

// 将 Windows 驱动冗长名称拆分为「清爽主名称 + 硬件/声卡副标签」双列结构
// 例如: "麦克风阵列 (2- Realtek(R) Audio)" -> {"麦克风阵列", "Realtek Audio"}
std::pair<std::wstring, std::wstring> splitCleanMicDeviceName(const std::wstring& raw) {
    std::wstring cleaned = cleanAudioDeviceTokens(raw);
    if (cleaned.size() >= 4 && cleaned.back() == L')') {
        int depth = 0;
        std::size_t openPos = std::wstring::npos;
        for (std::size_t i = cleaned.size(); i-- > 0;) {
            if (cleaned[i] == L')') {
                ++depth;
            } else if (cleaned[i] == L'(') {
                --depth;
                if (depth == 0) {
                    openPos = i;
                    break;
                }
            }
        }
        if (openPos != std::wstring::npos && openPos > 0) {
            std::wstring mainPart = cleanAudioDeviceTokens(cleaned.substr(0, openPos));
            std::wstring subPart = cleanAudioDeviceTokens(cleaned.substr(openPos + 1, cleaned.size() - openPos - 2));
            // 剥离 Windows 多实例数字前缀，如 "2- Realtek Audio" -> "Realtek Audio"
            std::size_t d = 0;
            while (d < subPart.size() && subPart[d] >= L'0' && subPart[d] <= L'9') ++d;
            if (d > 0 && d < subPart.size()) {
                while (d < subPart.size() && (subPart[d] == L' ' || subPart[d] == L'-')) ++d;
                subPart = cleanAudioDeviceTokens(subPart.substr(d));
            }
            if (!mainPart.empty()) {
                return { truncateMicLabel(mainPart, 22), truncateMicLabel(subPart, 22) };
            }
        }
    }
    return { truncateMicLabel(cleaned, 28), L"" };
}

std::vector<DropdownItem> buildMicSourceDropdownItems(CaptureState& state, bool isZh, bool refreshDevices) {
    if (refreshDevices || state.recordSetup.cachedMicDevices.empty()) {
        state.recordSetup.cachedMicDevices.clear();
        state.recordSetup.cachedDefaultMicName.clear();
        const auto allDevs = AudioCapture::devices();
        for (const auto& dev : allDevs) {
            if (dev.systemAudio) continue;
            std::wstring wname = tools3000::core::WinUtils::utf8ToWstring(dev.name);
            if (wname.empty()) {
                wname = tools3000::core::trWCstrFor(isZh, L"未知麦克风设备", L"Microphone Device");
            }
            if (dev.defaultDevice && state.recordSetup.cachedDefaultMicName.empty()) {
                state.recordSetup.cachedDefaultMicName = wname;
            }
            state.recordSetup.cachedMicDevices.emplace_back(dev.id, std::move(wname));
            if (state.recordSetup.cachedMicDevices.size() >= 12) break;
        }
    }

    bool matchedExplicit = false;
    if (!state.recordSetup.microphoneDeviceId.empty()) {
        for (const auto& kv : state.recordSetup.cachedMicDevices) {
            if (kv.first == state.recordSetup.microphoneDeviceId) {
                matchedExplicit = true;
                break;
            }
        }
    }

    const bool micEnabled = state.recordSetup.captureMicrophone;
    std::wstring defHint;
    if (!state.recordSetup.cachedDefaultMicName.empty()) {
        const auto [defMain, defSub] = splitCleanMicDeviceName(state.recordSetup.cachedDefaultMicName);
        defHint = (!defSub.empty() && (defMain == L"麦克风" || defMain == L"Microphone"))
            ? defSub
            : defMain;
        defHint = truncateMicLabel(defHint, 20);
    }

    std::vector<DropdownItem> items;
    items.push_back({
        500,
        tools3000::core::trWCstrFor(isZh, L"系统默认", L"System Default"),
        defHint,
        micEnabled && (state.recordSetup.microphoneDeviceId.empty() || !matchedExplicit)
    });
    for (std::size_t i = 0; i < state.recordSetup.cachedMicDevices.size(); ++i) {
        const auto& kv = state.recordSetup.cachedMicDevices[i];
        const auto [devMain, devSub] = splitCleanMicDeviceName(kv.second);
        items.push_back({
            static_cast<int>(501 + i),
            devMain,
            devSub,
            micEnabled && matchedExplicit && (kv.first == state.recordSetup.microphoneDeviceId)
        });
    }

    DropdownItem sep{};
    sep.isSeparator = true;
    items.push_back(sep);

    items.push_back({
        499,
        tools3000::core::trWCstrFor(isZh, L"不使用麦克风", L"Mute Microphone"),
        tools3000::core::trWCstrFor(isZh, L"静音", L"Off"),
        !micEnabled
    });
    return items;
}

bool applyMicSourceDropdownSelection(CaptureState& state, int id, bool isZh) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    if (id == 499) {
        state.recordSetup.captureMicrophone = false;
        cfg.set<bool>("/recording/captureMicrophone", false);
        state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"麦克风: 已静音", L"Microphone: Muted");
        return true;
    }
    if (id == 500) {
        state.recordSetup.microphoneDeviceId.clear();
        cfg.set<std::string>("/recording/microphoneDeviceId", "");
        if (state.recordSetup.format != RecordFormat::GIF) {
            state.recordSetup.captureMicrophone = true;
            cfg.set<bool>("/recording/captureMicrophone", true);
        }
        state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"麦克风: 系统默认", L"Microphone: System Default");
        return true;
    }
    if (id >= 501) {
        const std::size_t idx = static_cast<std::size_t>(id - 501);
        if (idx < state.recordSetup.cachedMicDevices.size()) {
            const auto& chosen = state.recordSetup.cachedMicDevices[idx];
            state.recordSetup.microphoneDeviceId = chosen.first;
            cfg.set<std::string>("/recording/microphoneDeviceId", chosen.first);
            if (state.recordSetup.format != RecordFormat::GIF) {
                state.recordSetup.captureMicrophone = true;
                cfg.set<bool>("/recording/captureMicrophone", true);
            }
            const auto [devMain, devSub] = splitCleanMicDeviceName(chosen.second);
            const std::wstring disp = devSub.empty() ? devMain : std::format(L"{} ({})", devMain, devSub);
            state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"麦克风: ", L"Microphone: ")) + truncateMicLabel(disp, 26);
            return true;
        }
    }
    return false;
}

void populateRecordMoreSettingsItems(CaptureState& state, bool isZh) {
    state.dropdownMenu.items.clear();

    DropdownItem zoomParent{};
    zoomParent.id = 10;
    zoomParent.label = tools3000::core::trWCstrFor(isZh, L"自动运镜", L"Auto Zoom");
    zoomParent.hasChildMenu = true;
    zoomParent.childItems = {
        { 100, tools3000::core::trWCstrFor(isZh, L"关闭", L"Off"),       L"", state.recordSetup.zoomEffectMode == 0 },
        { 101, tools3000::core::trWCstrFor(isZh, L"2D 运镜", L"2D Zoom"),   L"", state.recordSetup.zoomEffectMode == 1 },
        { 102, tools3000::core::trWCstrFor(isZh, L"3D 运镜", L"3D Motion"), L"", state.recordSetup.zoomEffectMode == 2 }
    };
    state.dropdownMenu.items.push_back(std::move(zoomParent));

    DropdownItem outputParent{};
    outputParent.id = 5;
    outputParent.label = tools3000::core::trWCstrFor(isZh, L"录后输出模式", L"After Recording");
    outputParent.hasChildMenu = true;
    outputParent.childItems = {
        { 50, tools3000::core::trWCstrFor(isZh, L"原样直接保存（无运镜/无边框）", L"Save Raw Directly (No Studio)"), L"", !state.recordSetup.studioMode },
        { 51, tools3000::core::trWCstrFor(isZh, L"进入演播室精修（可调背景/运镜）", L"Open Studio Editor"),             L"", state.recordSetup.studioMode }
    };
    state.dropdownMenu.items.push_back(std::move(outputParent));

    DropdownItem cdParent{};
    cdParent.id = 20;
    cdParent.label = tools3000::core::trWCstrFor(isZh, L"录制倒计时", L"Countdown");
    cdParent.hasChildMenu = true;
    cdParent.childItems = {
        { 200, tools3000::core::trWCstrFor(isZh, L"无", L"None"), L"", state.recordSetup.countdownSeconds <= 0 },
        { 203, tools3000::core::trWCstrFor(isZh, L"3 秒", L"3 s"),  L"", state.recordSetup.countdownSeconds == 3 },
        { 205, tools3000::core::trWCstrFor(isZh, L"5 秒", L"5 s"),  L"", state.recordSetup.countdownSeconds >= 5 }
    };
    state.dropdownMenu.items.push_back(std::move(cdParent));

    DropdownItem sep1{};
    sep1.isSeparator = true;
    state.dropdownMenu.items.push_back(sep1);

    state.dropdownMenu.items.push_back({ 301, tools3000::core::trWCstrFor(isZh, L"隐藏桌面图标", L"Hide Desktop Icons"),   L"", state.recordSetup.hideDesktopIcons });
    state.dropdownMenu.items.push_back({ 302, tools3000::core::trWCstrFor(isZh, L"隐藏任务栏", L"Hide Taskbar"),         L"", state.recordSetup.hideTaskbar });
    state.dropdownMenu.items.push_back({ 303, tools3000::core::trWCstrFor(isZh, L"打字自动运镜", L"Auto Zoom on Typing"),  L"", state.recordSetup.typingAutoZoom });
    state.dropdownMenu.items.push_back({ 304, tools3000::core::trWCstrFor(isZh, L"麦克风人声降噪", L"Mic Noise Suppression"), L"", state.recordSetup.voiceEnhance });

    DropdownItem sep2{};
    sep2.isSeparator = true;
    state.dropdownMenu.items.push_back(sep2);

    state.dropdownMenu.items.push_back({ 400, tools3000::core::trWCstrFor(isZh, L"更多设置", L"More Settings"), L"", false });
}

} // namespace

void openDropdownMenu(CaptureState& state, DropdownType type, const D2D1_RECT_F& anchorRect) {
    if (anchorRect.right <= anchorRect.left) {
        // 纯快捷键触发，无按钮物理矩形：直接轮转下一项
        if (type == DropdownType::BeautyShellStyle) {
            int cur = static_cast<int>(state.beautyShell.style);
            int next = (cur + 1) % static_cast<int>(BeautyShellStyle::COUNT);
            commitDropdownSelection(state, DropdownType::BeautyShellStyle, next);
            return;
        } else if (type == DropdownType::BeautyShellMacTheme) {
            int cur = static_cast<int>(state.beautyShell.macTheme);
            int next = (cur + 1) % static_cast<int>(BeautyMacTheme::COUNT);
            commitDropdownSelection(state, DropdownType::BeautyShellMacTheme, next);
            return;
        } else if (type == DropdownType::BeautyShellBg) {
            int cur = static_cast<int>(state.beautyShell.bgType);
            int next = (cur + 1) % static_cast<int>(BeautyBackgroundType::COUNT);
            commitDropdownSelection(state, DropdownType::BeautyShellBg, next);
            return;
        } else if (type == DropdownType::BeautyShellPadding) {
            int curPad = state.beautyShell.padding;
            int nextPad = kBeautyPaddingPresets[0];
            for (size_t i = 0; i < kBeautyPaddingPresets.size(); ++i) {
                if (kBeautyPaddingPresets[i] == curPad) {
                    nextPad = kBeautyPaddingPresets[(i + 1) % kBeautyPaddingPresets.size()];
                    break;
                }
                if (kBeautyPaddingPresets[i] > curPad) {
                    nextPad = kBeautyPaddingPresets[i];
                    break;
                }
            }
            commitDropdownSelection(state, DropdownType::BeautyShellPadding, nextPad);
            return;
        } else if (type == DropdownType::BeautyShellRadius) {
            static const std::array<float, 7> radiuses = { 0.0f, 8.0f, 10.0f, 12.0f, 16.0f, 24.0f, 32.0f };
            float cur = state.beautyShell.cornerRadius;
            int nextIdx = 0;
            for (size_t i = 0; i < radiuses.size(); ++i) {
                if (radiuses[i] > cur + 0.5f) { nextIdx = static_cast<int>(i); break; }
            }
            commitDropdownSelection(state, DropdownType::BeautyShellRadius, static_cast<int>(radiuses[nextIdx]));
            return;
        } else if (type == DropdownType::NumberFormat) {
            int cur = static_cast<int>(state.currentNumberFormat);
            int next = (cur + 1) % static_cast<int>(NumberFormat::COUNT);
            commitDropdownSelection(state, DropdownType::NumberFormat, next);
            return;
        } else if (type == DropdownType::MagnifierCalloutStyle) {
            int cur = static_cast<int>(state.currentMagnifierCalloutStyle);
            int next = (cur + 1) % static_cast<int>(MagnifierCalloutStyle::COUNT);
            commitDropdownSelection(state, DropdownType::MagnifierCalloutStyle, next);
            return;
        } else if (type == DropdownType::ShapeMode) {
            int next = (state.currentTool == MarkupTool::Spotlight) ? 0 : 1;
            commitDropdownSelection(state, DropdownType::ShapeMode, next);
            return;
        }
    }

    if (state.dropdownMenu.type == type) {
        closeDropdownMenu(state, true);
        return;
    }

    // 互斥收起其他已展开的滑块、子菜单或尺寸菜单，杜绝多弹出面板叠压
    state.sliderPopup.type = SliderPopupType::None;
    state.sliderPopup.isDragging = false;
    state.openSubmenu = SubmenuType::None;
    state.isSizeMenuOpen = false;

    state.dropdownMenu.type = type;
    state.dropdownMenu.anchorButtonRect = anchorRect;
    state.dropdownMenu.hoveredIndex = -1;
    state.dropdownMenu.activeParentIndex = -1;
    state.dropdownMenu.hoveredChildIndex = -1;
    state.dropdownMenu.childMenuRect = {};
    state.dropdownMenu.items.clear();
    state.dropdownMenu.originalBgType = state.beautyShell.bgType;
    state.dropdownMenu.originalShellStyle = state.beautyShell.style;
    state.dropdownMenu.originalMacTheme = state.beautyShell.macTheme;
    const bool isZh = tools3000::core::isUiLanguageChinese();
    auto toD2dColor = [](BeautyRgbColor c) -> D2D1_COLOR_F {
        return D2D1::ColorF(c.r / 255.0f, c.g / 255.0f, c.b / 255.0f, 1.0f);
    };

    switch (type) {
        case DropdownType::BeautyShellStyle: {
            state.dropdownMenu.items = {
                { static_cast<int>(BeautyShellStyle::Canvas),
                  tools3000::core::trWCstrFor(isZh, L"画布衬底", L"Canvas Backdrop"),
                  tools3000::core::trWCstrFor(isZh, L"适合大图 / 整窗", L"Best for large shots"),
                  state.beautyShell.style == BeautyShellStyle::Canvas },
                { static_cast<int>(BeautyShellStyle::MacOsWindow),
                  tools3000::core::trWCstrFor(isZh, L"macOS 窗口", L"macOS Window"),
                  tools3000::core::trWCstrFor(isZh, L"适合小图 / 卡片", L"Best for compact shots"),
                  state.beautyShell.style == BeautyShellStyle::MacOsWindow }
            };
            break;
        }

        case DropdownType::BeautyShellMacTheme: {
            state.dropdownMenu.items = {
                { static_cast<int>(BeautyMacTheme::Auto),
                  tools3000::core::trWCstrFor(isZh, L"自动外观", L"Auto Theme"),
                  tools3000::core::trWCstrFor(isZh, L"自适应亮暗", L"Adaptive"),
                  state.beautyShell.macTheme == BeautyMacTheme::Auto },
                { static_cast<int>(BeautyMacTheme::Light),
                  tools3000::core::trWCstrFor(isZh, L"浅色顶栏", L"Light Bar"),
                  L"",
                  state.beautyShell.macTheme == BeautyMacTheme::Light },
                { static_cast<int>(BeautyMacTheme::Dark),
                  tools3000::core::trWCstrFor(isZh, L"深色顶栏", L"Dark Bar"),
                  L"",
                  state.beautyShell.macTheme == BeautyMacTheme::Dark }
            };
            break;
        }

        case DropdownType::BeautyShellBg: {
            const auto p0 = resolveBeautyPaletteRgb(BeautyBackgroundType::StudioSlate);
            const auto p1 = resolveBeautyPaletteRgb(BeautyBackgroundType::PaperChalk);
            const auto p2 = resolveBeautyPaletteRgb(BeautyBackgroundType::SilkMist);
            const auto p3 = resolveBeautyPaletteRgb(BeautyBackgroundType::MidnightGraphite);
            const auto p4 = resolveBeautyPaletteRgb(BeautyBackgroundType::PureMinimal);
            const auto p5 = resolveBeautyPaletteRgb(BeautyBackgroundType::AiryGlacier);
            const auto p6 = resolveBeautyPaletteRgb(BeautyBackgroundType::DuskMountains);
            const auto p7 = resolveBeautyPaletteRgb(BeautyBackgroundType::MistyLakeDawn);
            state.dropdownMenu.items = {
                { 0, tools3000::core::trWCstrFor(isZh, L"极光紫", L"Aurora"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::StudioSlate, false, {},
                  true, toD2dColor(p0.c1), toD2dColor(p0.c3) },
                { 1, tools3000::core::trWCstrFor(isZh, L"日落珊瑚", L"Coral"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::PaperChalk, false, {},
                  true, toD2dColor(p1.c1), toD2dColor(p1.c3) },
                { 2, tools3000::core::trWCstrFor(isZh, L"翡翠海", L"Emerald"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::SilkMist, false, {},
                  true, toD2dColor(p2.c1), toD2dColor(p2.c3) },
                { 3, tools3000::core::trWCstrFor(isZh, L"曜石黑", L"Obsidian"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::MidnightGraphite, false, {},
                  true, toD2dColor(p3.c1), toD2dColor(p3.c3) },
                { 4, tools3000::core::trWCstrFor(isZh, L"极简浅灰", L"Minimal"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::PureMinimal, false, {},
                  true, toD2dColor(p4.c1), toD2dColor(p4.c3) },
                { 5, tools3000::core::trWCstrFor(isZh, L"晴空薄荷", L"Glacier Mint"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::AiryGlacier, false, {},
                  true, toD2dColor(p5.c1), toD2dColor(p5.c3) },
                { 6, tools3000::core::trWCstrFor(isZh, L"暮色苍山", L"Dusk Peaks"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::DuskMountains, false, {},
                  true, toD2dColor(p6.c1), toD2dColor(p6.c3) },
                { 7, tools3000::core::trWCstrFor(isZh, L"拂晓湖山", L"Misty Lake"), L"",
                  state.beautyShell.bgType == BeautyBackgroundType::MistyLakeDawn, false, {},
                  true, toD2dColor(p7.c1), toD2dColor(p7.c3) }
            };
            break;
        }

        case DropdownType::BeautyShellPadding: {
            state.dropdownMenu.items = {
                { kBeautyPaddingAuto, tools3000::core::trWCstrFor(isZh, L"智能", L"Auto"),
                  tools3000::core::trWCstrFor(isZh, L"按画幅", L"Adaptive"),
                  state.beautyShell.padding == kBeautyPaddingAuto },
                { 12, tools3000::core::trWCstrFor(isZh, L"极窄", L"Micro"),    L"12 px", state.beautyShell.padding == 12 },
                { 20, tools3000::core::trWCstrFor(isZh, L"紧凑", L"Compact"),  L"20 px", state.beautyShell.padding == 20 },
                { 32, tools3000::core::trWCstrFor(isZh, L"标准", L"Standard"), L"32 px", state.beautyShell.padding == 32 },
                { 48, tools3000::core::trWCstrFor(isZh, L"舒适", L"Relaxed"),  L"48 px", state.beautyShell.padding == 48 },
                { 64, tools3000::core::trWCstrFor(isZh, L"宽阔", L"Wide"),     L"64 px", state.beautyShell.padding == 64 }
            };
            break;
        }

        case DropdownType::BeautyShellRadius: {
            int curR = static_cast<int>(std::round(state.beautyShell.cornerRadius));
            state.dropdownMenu.items = {
                { 0,  tools3000::core::trWCstrFor(isZh, L"直角", L"Sharp"),    L"0 px",  curR == 0 },
                { 8,  tools3000::core::trWCstrFor(isZh, L"微圆", L"Crisp"),    L"8 px",  curR == 8 },
                { 10, tools3000::core::trWCstrFor(isZh, L"小圆", L"Subtle"),   L"10 px", curR == 10 },
                { 12, tools3000::core::trWCstrFor(isZh, L"柔和", L"Soft"),     L"12 px", curR == 12 },
                { 16, tools3000::core::trWCstrFor(isZh, L"标准", L"Standard"), L"16 px", curR == 16 },
                { 24, tools3000::core::trWCstrFor(isZh, L"大圆", L"Rounded"),  L"24 px", curR == 24 },
                { 32, tools3000::core::trWCstrFor(isZh, L"超大", L"Curved"),   L"32 px", curR == 32 }
            };
            break;
        }

        case DropdownType::RecordFormat: {
            const RecordFormat prefVideo = resolveRememberedVideoFormat(state);
            std::wstring videoLabel = tools3000::core::trWCstrFor(isZh, L"MP4 视频", L"MP4 Video");
            std::wstring videoHint = L"H.264";
            if (prefVideo == RecordFormat::MP4_H265) {
                videoLabel = tools3000::core::trWCstrFor(isZh, L"MP4 (HEVC)", L"MP4 (HEVC)");
                videoHint = L"H.265";
            } else if (prefVideo == RecordFormat::WebM_VP9) {
                videoLabel = tools3000::core::trWCstrFor(isZh, L"WebM 视频", L"WebM Video");
                videoHint = L"VP9";
            }
            state.dropdownMenu.items = {
                { 0, videoLabel, videoHint, state.recordSetup.format != RecordFormat::GIF },
                { 1, tools3000::core::trWCstrFor(isZh, L"GIF 动图", L"GIF"), L"", state.recordSetup.format == RecordFormat::GIF }
            };
            break;
        }

        case DropdownType::RecordFps: {
            state.dropdownMenu.items = {
                { 15, L"15 fps", tools3000::core::trWCstrFor(isZh, L"省流", L"Low"),      state.recordSetup.fps == 15 },
                { 30, L"30 fps", tools3000::core::trWCstrFor(isZh, L"标准", L"Standard"), state.recordSetup.fps == 30 },
                { 60, L"60 fps", tools3000::core::trWCstrFor(isZh, L"高刷", L"Smooth"),   state.recordSetup.fps == 60 }
            };
            break;
        }

        case DropdownType::RecordQuality: {
            const int curMbps = state.recordSetup.bitrateMbps;
            state.dropdownMenu.items = {
                { 0, tools3000::core::trWCstrFor(isZh, L"流畅", L"Smooth"),   L"4 Mbps",  curMbps == 4 || (curMbps <= 0 && state.recordSetup.qualityLevel == 0) },
                { 1, tools3000::core::trWCstrFor(isZh, L"高清", L"HD"),       L"8 Mbps",  curMbps == 8 || (curMbps <= 0 && state.recordSetup.qualityLevel == 1) },
                { 2, tools3000::core::trWCstrFor(isZh, L"超清", L"Ultra HD"), L"16 Mbps", curMbps == 16 || (curMbps <= 0 && state.recordSetup.qualityLevel == 2) },
                { 3, tools3000::core::trWCstrFor(isZh, L"原画", L"Lossless"), L"32 Mbps", curMbps == 32 || (curMbps <= 0 && state.recordSetup.qualityLevel >= 3) }
            };
            break;
        }

        case DropdownType::RecordClickEffect: {
            const bool studioOn = state.recordSetup.studioMode;
            const bool ripple = state.recordSetup.showClickEffects;
            const bool zoom = studioOn && (state.recordSetup.zoomEffectMode != 0);
            const int curMode = !studioOn ? -1 : ((!ripple && !zoom) ? 0 : (ripple && !zoom ? 1 : (!ripple && zoom ? 2 : 3)));
            state.dropdownMenu.items = {
                { -1, tools3000::core::trWCstrFor(isZh, L"原样直出（跳过演播室）", L"Raw Direct (Skip Studio)"), L"", curMode == -1 },
                {  0, tools3000::core::trWCstrFor(isZh, L"演播室 · 无特效", L"Studio · No FX"),           L"", curMode == 0 },
                {  1, tools3000::core::trWCstrFor(isZh, L"点击波纹", L"Click Ripple"),             L"", curMode == 1 },
                {  2, tools3000::core::trWCstrFor(isZh, L"自动运镜", L"Auto Zoom"),                L"", curMode == 2 },
                {  3, tools3000::core::trWCstrFor(isZh, L"波纹+运镜", L"Ripple + Zoom"),            L"", curMode == 3 }
            };
            break;
        }

        case DropdownType::RecordMoreSettings: {
            populateRecordMoreSettingsItems(state, isZh);
            break;
        }

        case DropdownType::RecordMicSource: {
            state.dropdownMenu.items = buildMicSourceDropdownItems(state, isZh, true);
            break;
        }

        case DropdownType::ShapeMode: {
            const bool isSpotlight = (state.isMarkupToolActive && state.currentTool == MarkupTool::Spotlight);
            const bool isGeoShape = (state.isMarkupToolActive &&
                (state.currentTool == MarkupTool::Rectangle ||
                 state.currentTool == MarkupTool::Ellipse ||
                 state.currentTool == MarkupTool::Line));
            state.dropdownMenu.items = {
                { 0, tools3000::core::trWCstrFor(isZh, L"几何图形", L"Shapes"),    L"Shift+1", isGeoShape },
                { 1, tools3000::core::trWCstrFor(isZh, L"聚光灯", L"Spotlight"), L"Shift+0", isSpotlight }
            };
            break;
        }

        case DropdownType::NumberFormat: {
            auto fmtSubLabel = [&](NumberFormat fmt, const wchar_t* sample) -> std::wstring {
                const int nextVal = state.markup.currentNumber(fmt);
                if (nextVal > 1) {
                    return isZh
                        ? std::format(L"下一项: {}", formatNumberBadgeLabel(nextVal, fmt))
                        : std::format(L"Next: {}", formatNumberBadgeLabel(nextVal, fmt));
                }
                return sample;
            };
            state.dropdownMenu.items = {
                { static_cast<int>(NumberFormat::Arabic),     numberFormatMenuLabel(NumberFormat::Arabic, isZh),     fmtSubLabel(NumberFormat::Arabic, L"1, 2, 3"),  state.currentNumberFormat == NumberFormat::Arabic },
                { static_cast<int>(NumberFormat::UpperAlpha), numberFormatMenuLabel(NumberFormat::UpperAlpha, isZh), fmtSubLabel(NumberFormat::UpperAlpha, L"A, B, C"),  state.currentNumberFormat == NumberFormat::UpperAlpha },
                { static_cast<int>(NumberFormat::LowerAlpha), numberFormatMenuLabel(NumberFormat::LowerAlpha, isZh), fmtSubLabel(NumberFormat::LowerAlpha, L"a, b, c"),  state.currentNumberFormat == NumberFormat::LowerAlpha },
                { static_cast<int>(NumberFormat::Roman),      numberFormatMenuLabel(NumberFormat::Roman, isZh),      fmtSubLabel(NumberFormat::Roman, L"I, II, III"), state.currentNumberFormat == NumberFormat::Roman },
                { static_cast<int>(NumberFormat::Chinese),    numberFormatMenuLabel(NumberFormat::Chinese, isZh),    fmtSubLabel(NumberFormat::Chinese, tools3000::core::trWCstrFor(isZh, L"一, 二, 三", L"一, 二, 三")), state.currentNumberFormat == NumberFormat::Chinese }
            };
            break;
        }

        case DropdownType::MagnifierCalloutStyle: {
            const MagnifierCalloutStyle curStyle = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                ? state.activeElement->magnifierCalloutStyle
                : state.currentMagnifierCalloutStyle;
            state.dropdownMenu.items = {
                { static_cast<int>(MagnifierCalloutStyle::DashedDirect),
                  tools3000::core::trWCstrFor(isZh, L"虚线", L"Dashed"),
                  L"",
                  curStyle == MagnifierCalloutStyle::DashedDirect },
                { static_cast<int>(MagnifierCalloutStyle::TangentFrustum),
                  tools3000::core::trWCstrFor(isZh, L"双切线", L"Tangent"),
                  L"",
                  curStyle == MagnifierCalloutStyle::TangentFrustum },
                { static_cast<int>(MagnifierCalloutStyle::ElbowLeader),
                  tools3000::core::trWCstrFor(isZh, L"折线", L"Elbow"),
                  L"",
                  curStyle == MagnifierCalloutStyle::ElbowLeader },
                { static_cast<int>(MagnifierCalloutStyle::CenterPointer),
                  tools3000::core::trWCstrFor(isZh, L"单线", L"Single"),
                  L"",
                  curStyle == MagnifierCalloutStyle::CenterPointer }
            };
            break;
        }

        default:
            break;
    }

    state.toolbarLayoutValid = false;
}

void commitDropdownSelection(CaptureState& state, DropdownType type, int id) {
    const bool isZh = tools3000::core::isUiLanguageChinese();
    state.loupeToastUntil = GetTickCount() + 1400;

    switch (type) {
        case DropdownType::BeautyShellStyle: {
            if (id >= 0 && id < static_cast<int>(BeautyShellStyle::COUNT)) {
                state.beautyShell.style = static_cast<BeautyShellStyle>(id);
                state.beautyShell.enabled = true;
                state.dropdownMenu.originalShellStyle = state.beautyShell.style;
                tools3000::core::ConfigManager::instance().set<std::string>(
                    "/capture/beautyShellStyle", beautyShellStyleToString(state.beautyShell.style));
                tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
                state.loupeToastMessage = (state.beautyShell.style == BeautyShellStyle::MacOsWindow)
                    ? tools3000::core::trWCstrFor(isZh, L"外壳形态: macOS 窗口", L"Shell Style: macOS Window")
                    : tools3000::core::trWCstrFor(isZh, L"外壳形态: 画布衬底", L"Shell Style: Canvas Backdrop");
            }
            break;
        }

        case DropdownType::BeautyShellMacTheme: {
            if (id >= 0 && id < static_cast<int>(BeautyMacTheme::COUNT)) {
                state.beautyShell.macTheme = static_cast<BeautyMacTheme>(id);
                state.beautyShell.style = BeautyShellStyle::MacOsWindow;
                state.beautyShell.enabled = true;
                state.dropdownMenu.originalMacTheme = state.beautyShell.macTheme;
                tools3000::core::ConfigManager::instance().set<std::string>(
                    "/capture/beautyShellMacTheme", beautyMacThemeToString(state.beautyShell.macTheme));
                tools3000::core::ConfigManager::instance().set<std::string>("/capture/beautyShellStyle", "macos_window");
                tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
                static const wchar_t* themeZh[] = { L"自动外观", L"浅色顶栏", L"深色顶栏" };
                static const wchar_t* themeEn[] = { L"Auto Theme", L"Light Bar", L"Dark Bar" };
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"窗口外观: ", L"Window Bar: ") +
                    std::wstring(tools3000::core::trWCstrFor(isZh, themeZh[id], themeEn[id]));
            }
            break;
        }

        case DropdownType::BeautyShellBg: {
            if (id >= 0 && id < static_cast<int>(BeautyBackgroundType::COUNT)) {
                state.beautyShell.bgType = static_cast<BeautyBackgroundType>(id);
                state.beautyShell.enabled = true;
                state.dropdownMenu.originalBgType = state.beautyShell.bgType;
                const char* themeName = "sunrise_coral";
                switch (state.beautyShell.bgType) {
                    case BeautyBackgroundType::StudioSlate:      themeName = "aurora_purple"; break;
                    case BeautyBackgroundType::PaperChalk:       themeName = "sunrise_coral"; break;
                    case BeautyBackgroundType::SilkMist:         themeName = "emerald_sea"; break;
                    case BeautyBackgroundType::MidnightGraphite: themeName = "obsidian_dark"; break;
                    case BeautyBackgroundType::PureMinimal:      themeName = "minimal_light"; break;
                    case BeautyBackgroundType::AiryGlacier:      themeName = "airy_glacier"; break;
                    case BeautyBackgroundType::DuskMountains:    themeName = "dusk_mountains"; break;
                    case BeautyBackgroundType::MistyLakeDawn:    themeName = "misty_lake_dawn"; break;
                    default: break;
                }
                tools3000::core::ConfigManager::instance().set<std::string>("/capture/beautyShellTheme", themeName);
                tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
                static constexpr std::array<const wchar_t*, 8> bgNames = {
                    L"极光紫", L"日落珊瑚", L"翡翠海", L"曜石黑",
                    L"极简浅灰", L"晴空薄荷", L"暮色苍山", L"拂晓湖山"
                };
                static constexpr std::array<const wchar_t*, 8> bgNamesEn = {
                    L"Aurora Purple", L"Sunrise Coral", L"Emerald Sea", L"Obsidian Dark",
                    L"Minimal Light", L"Glacier Mint", L"Dusk Peaks", L"Misty Lake"
                };
                const size_t safeIdx = (id >= 0 && static_cast<size_t>(id) < bgNames.size())
                    ? static_cast<size_t>(id) : 1u;
                state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"外壳质感: ", L"Shell Theme: ")) +
                    std::wstring(tools3000::core::trWCstrFor(isZh, bgNames[safeIdx], bgNamesEn[safeIdx]));
            }
            break;
        }

        case DropdownType::BeautyShellPadding: {
            state.beautyShell.padding = id;
            state.beautyShell.enabled = true;
            tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellPadding", id);
            tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
            if (id == kBeautyPaddingAuto) {
                state.loupeToastMessage = tools3000::core::trWCstrFor(
                    isZh, L"外壳留白: 智能 (按画幅)", L"Shell Padding: Auto (Adaptive)");
            } else {
                const std::wstring idStr = std::to_wstring(id);
                state.loupeToastMessage = tools3000::core::trFmtW(L"外壳留白: {0} px", L"Shell Padding: {0} px", {idStr});
            }
            break;
        }

        case DropdownType::BeautyShellRadius: {
            state.beautyShell.cornerRadius = static_cast<float>(id);
            state.beautyShell.enabled = true;
            tools3000::core::ConfigManager::instance().set<int>("/capture/beautyShellRadius", id);
            tools3000::core::ConfigManager::instance().set<bool>("/capture/beautyShellEnabled", true);
            const std::wstring idStr = std::to_wstring(id);
            state.loupeToastMessage = tools3000::core::trFmtW(L"外壳圆角: {0} px", L"Shell Radius: {0} px", {idStr});
            break;
        }

        case DropdownType::RecordFormat: {
            auto& cfg = tools3000::core::ConfigManager::instance();
            if (id == 1) {
                if (state.recordSetup.format != RecordFormat::GIF) {
                    state.recordSetup.preferredVideoFormat = state.recordSetup.format;
                    cfg.set<std::string>("/recording/videoFormat", recordFormatConfigId(state.recordSetup.format));
                }
                state.recordSetup.format = RecordFormat::GIF;
                cfg.set<std::string>("/recording/format", "gif");
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"录屏格式: GIF 动图", L"Format: GIF");
            } else {
                const RecordFormat restored = resolveRememberedVideoFormat(state);
                state.recordSetup.preferredVideoFormat = restored;
                state.recordSetup.format = restored;
                cfg.set<std::string>("/recording/format", recordFormatConfigId(restored));
                if (restored == RecordFormat::MP4_H265) {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"录屏格式: MP4 (HEVC)", L"Format: MP4 (HEVC)");
                } else if (restored == RecordFormat::WebM_VP9) {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"录屏格式: WebM (VP9)", L"Format: WebM (VP9)");
                } else {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"录屏格式: MP4 视频", L"Format: MP4");
                }
            }
            break;
        }

        case DropdownType::RecordFps: {
            state.recordSetup.fps = id;
            tools3000::core::ConfigManager::instance().set<int>("/recording/fps", id);
            const std::wstring idStr = std::to_wstring(id);
            state.loupeToastMessage = tools3000::core::trFmtW(L"录制帧率: {0} fps", L"Frame Rate: {0} fps", {idStr});
            break;
        }

        case DropdownType::RecordQuality: {
            const int clampedLevel = std::clamp(id, 0, 3);
            const int bitrate = recordQualityLevelToBitrateMbps(clampedLevel);
            state.recordSetup.qualityLevel = clampedLevel;
            state.recordSetup.bitrateMbps = bitrate;
            tools3000::core::ConfigManager::instance().set<int>("/recording/bitrate", bitrate);
            static const wchar_t* qNames[] = { L"流畅 4Mbps", L"高清 8Mbps", L"超清 16Mbps", L"原画 32Mbps" };
            static const wchar_t* qNamesEn[] = { L"4 Mbps", L"8 Mbps", L"16 Mbps", L"32 Mbps" };
            state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"录制码率: ", L"Bitrate: ")) + std::wstring(tools3000::core::trWCstrFor(isZh, qNames[clampedLevel], qNamesEn[clampedLevel]));
            break;
        }

        case DropdownType::RecordClickEffect: {
            auto& cfg = tools3000::core::ConfigManager::instance();
            const int savedMode = std::clamp(cfg.get<int>("/recording/studioZoomMode", 1), 1, 2);
            if (id == -1) {
                state.recordSetup.studioMode = false;
                state.recordSetup.showClickEffects = false;
                state.recordSetup.showClickZoom = false;
                state.recordSetup.zoomEffectMode = 0;
                cfg.set<bool>("/recording/studioMode", false);
                cfg.set<bool>("/recording/studioAutoZoom", false);
                cfg.set<int>("/recording/studioZoomMode", 0);
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已切换并记住：原样直出（录完直接保存原片）", L"Saved preference: Raw Direct (Skip Studio)");
            } else if (id == 0) {
                state.recordSetup.studioMode = true;
                state.recordSetup.showClickEffects = false;
                state.recordSetup.showClickZoom = false;
                state.recordSetup.zoomEffectMode = 0;
                cfg.set<bool>("/recording/studioMode", true);
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"演播室模式：已关闭运镜与波纹", L"Studio Mode: No FX");
            } else if (id == 1) {
                state.recordSetup.studioMode = true;
                state.recordSetup.showClickEffects = true;
                state.recordSetup.showClickZoom = false;
                state.recordSetup.zoomEffectMode = 0;
                cfg.set<bool>("/recording/studioMode", true);
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"点击效果: 点击波纹", L"Click Effect: Click Ripple");
            } else if (id == 2) {
                state.recordSetup.studioMode = true;
                state.recordSetup.showClickEffects = false;
                state.recordSetup.showClickZoom = true;
                if (state.recordSetup.zoomEffectMode == 0) {
                    state.recordSetup.zoomEffectMode = savedMode;
                }
                cfg.set<bool>("/recording/studioMode", true);
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"鼠标自动运镜: 已开启", L"Auto Zoom: ON");
            } else {
                state.recordSetup.studioMode = true;
                state.recordSetup.showClickEffects = true;
                state.recordSetup.showClickZoom = true;
                if (state.recordSetup.zoomEffectMode == 0) {
                    state.recordSetup.zoomEffectMode = savedMode;
                }
                cfg.set<bool>("/recording/studioMode", true);
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已开启: 点击波纹 + 自动运镜", L"Ripple + Auto Zoom: ON");
            }
            cfg.set<bool>("/recording/showClickEffects", state.recordSetup.showClickEffects);
            cfg.set<bool>("/recording/showClickZoom", state.recordSetup.showClickZoom);
            cfg.set<bool>("/recording/studioAutoZoom", state.recordSetup.studioMode && state.recordSetup.zoomEffectMode != 0);
            if (state.recordSetup.studioMode && state.recordSetup.zoomEffectMode != 0) {
                cfg.set<int>("/recording/studioZoomMode", state.recordSetup.zoomEffectMode);
            }
            break;
        }

        case DropdownType::RecordMoreSettings: {
            auto& cfg = tools3000::core::ConfigManager::instance();
            bool keepMenuOpen = true;
            if (id == 50 || id == 51) {
                const bool useStudio = (id == 51);
                state.recordSetup.studioMode = useStudio;
                cfg.set<bool>("/recording/studioMode", useStudio);
                if (!useStudio) {
                    state.recordSetup.zoomEffectMode = 0;
                    state.recordSetup.showClickZoom = false;
                    cfg.set<bool>("/recording/studioAutoZoom", false);
                    cfg.set<int>("/recording/studioZoomMode", 0);
                    cfg.set<bool>("/recording/showClickZoom", false);
                }
                state.loupeToastMessage = useStudio
                    ? (tools3000::core::trWCstrFor(isZh, L"已记住：录后进入演播室精修", L"Saved: Open Studio Editor"))
                    : (tools3000::core::trWCstrFor(isZh, L"已记住：录后原样直接保存", L"Saved: Save Raw Directly"));
            } else if (id >= 100 && id <= 102) {
                const int mode = id - 100;
                state.recordSetup.zoomEffectMode = mode;
                state.recordSetup.showClickZoom = (mode != 0);
                cfg.set<int>("/recording/studioZoomMode", mode);
                cfg.set<bool>("/recording/studioAutoZoom", mode != 0);
                cfg.set<bool>("/recording/showClickZoom", state.recordSetup.showClickZoom);
                if (mode != 0) {
                    state.recordSetup.studioMode = true;
                    cfg.set<bool>("/recording/studioMode", true);
                }
                static const wchar_t* zNamesZh[] = { L"关闭", L"2D 运镜", L"3D 运镜" };
                static const wchar_t* zNamesEn[] = { L"Off", L"2D Zoom", L"3D Motion" };
                state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"自动运镜: ", L"Auto Zoom: ")) + std::wstring(tools3000::core::trWCstrFor(isZh, zNamesZh[mode], zNamesEn[mode]));
            } else if (id == 200 || id == 203 || id == 205) {
                const int sec = id - 200;
                state.recordSetup.countdownSeconds = sec;
                cfg.set<int>("/recording/countdownSeconds", sec);
                const std::wstring secStr = std::to_wstring(sec);
                state.loupeToastMessage = (sec <= 0)
                    ? std::wstring(tools3000::core::trWCstrFor(isZh, L"录制倒计时: 无", L"Countdown: Off"))
                    : tools3000::core::trFmtW(L"录制倒计时: {0} 秒", L"Countdown: {0} s", {secStr});
            } else if (id == 301) {
                state.recordSetup.hideDesktopIcons = !state.recordSetup.hideDesktopIcons;
                cfg.set<bool>("/recording/hideDesktopIcons", state.recordSetup.hideDesktopIcons);
                state.loupeToastMessage = state.recordSetup.hideDesktopIcons
                    ? (tools3000::core::trWCstrFor(isZh, L"隐藏桌面图标: 已开启", L"Hide Desktop Icons: ON"))
                    : (tools3000::core::trWCstrFor(isZh, L"隐藏桌面图标: 已关闭", L"Hide Desktop Icons: OFF"));
            } else if (id == 302) {
                state.recordSetup.hideTaskbar = !state.recordSetup.hideTaskbar;
                cfg.set<bool>("/recording/hideTaskbar", state.recordSetup.hideTaskbar);
                state.loupeToastMessage = state.recordSetup.hideTaskbar
                    ? (tools3000::core::trWCstrFor(isZh, L"隐藏任务栏: 已开启", L"Hide Taskbar: ON"))
                    : (tools3000::core::trWCstrFor(isZh, L"隐藏任务栏: 已关闭", L"Hide Taskbar: OFF"));
            } else if (id == 303) {
                state.recordSetup.typingAutoZoom = !state.recordSetup.typingAutoZoom;
                cfg.set<bool>("/recording/typingAutoZoom", state.recordSetup.typingAutoZoom);
                state.loupeToastMessage = state.recordSetup.typingAutoZoom
                    ? (tools3000::core::trWCstrFor(isZh, L"打字自动运镜: 已开启", L"Auto Zoom on Typing: ON"))
                    : (tools3000::core::trWCstrFor(isZh, L"打字自动运镜: 已关闭", L"Auto Zoom on Typing: OFF"));
            } else if (id == 304) {
                state.recordSetup.voiceEnhance = !state.recordSetup.voiceEnhance;
                cfg.set<bool>("/recording/voiceEnhance", state.recordSetup.voiceEnhance);
                state.loupeToastMessage = state.recordSetup.voiceEnhance
                    ? (tools3000::core::trWCstrFor(isZh, L"麦克风人声降噪: 已开启", L"Mic Noise Suppression: ON"))
                    : (tools3000::core::trWCstrFor(isZh, L"麦克风人声降噪: 已关闭", L"Mic Noise Suppression: OFF"));
            } else if (id == 400) {
                state.recordSetup.requestOpenMoreSettings = true;
                state.loupeToastUntil = 0;
                keepMenuOpen = false;
            }
            if (keepMenuOpen) {
                populateRecordMoreSettingsItems(state, isZh);
                state.toolbarLayoutValid = false;
                return;
            }
            break;
        }

        case DropdownType::RecordMicSource: {
            applyMicSourceDropdownSelection(state, id, isZh);
            state.toolbarLayoutValid = false;
            break;
        }

        case DropdownType::ShapeMode: {
            const MarkupTool nextTool = (id == 1) ? MarkupTool::Spotlight : MarkupTool::Rectangle;
            state.currentTool = nextTool;
            state.isMarkupToolActive = true;
            if (state.activeElement && state.activeElement->tool != nextTool) {
                state.activeElement = nullptr;
            }
            state.sliderPopup.type = SliderPopupType::None;
            state.openSubmenu = SubmenuType::None;
            state.loupeToastMessage = (id == 1)
                ? (tools3000::core::trWCstrFor(isZh, L"聚光灯模式 (Shift+0)", L"Spotlight Mode (Shift+0)"))
                : (tools3000::core::trWCstrFor(isZh, L"几何图形模式 (Shift+1)", L"Shapes Mode (Shift+1)"));
            break;
        }

        case DropdownType::NumberFormat: {
            const int clamped = std::clamp(id, 0, static_cast<int>(NumberFormat::COUNT) - 1);
            const NumberFormat fmt = static_cast<NumberFormat>(clamped);
            state.currentNumberFormat = fmt;
            // 切换序号制式用于开启/续接对应制式的独立编号序列，自动解除上一枚落笔序号的激活态，防止误篡改已标好的旧序号
            if (state.activeElement && state.activeElement->tool == MarkupTool::Number) {
                state.activeElement->isActive = false;
                state.activeElement = nullptr;
            }
            tools3000::core::ConfigManager::instance().set<int>("/capture/markup/numberFormat", clamped);
            const std::wstring nextLabel = formatNumberBadgeLabel(state.markup.currentNumber(fmt), fmt);
            state.loupeToastMessage = isZh
                ? std::format(L"序号样式: {} (下一项: {})", numberFormatMenuLabel(fmt, true), nextLabel)
                : std::format(L"Number Style: {} (Next: {})", numberFormatMenuLabel(fmt, false), nextLabel);
            break;
        }

        case DropdownType::MagnifierCalloutStyle: {
            const int clamped = std::clamp(id, 0, static_cast<int>(MagnifierCalloutStyle::COUNT) - 1);
            const MagnifierCalloutStyle st = static_cast<MagnifierCalloutStyle>(clamped);
            state.currentMagnifierCalloutStyle = st;
            state.magnifierCalloutMode = true;
            if (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier &&
                state.activeElement->magnifierCalloutStyle != st) {
                state.markup.pushUndoSnapshot();
                state.activeElement->magnifierCalloutStyle = st;
            }
            tools3000::core::ConfigManager::instance().set<int>("/capture/markup/magnifier/calloutStyle", clamped);
            static const wchar_t* stNamesZh[] = { L"双切线", L"折线", L"虚线", L"单线" };
            static const wchar_t* stNamesEn[] = { L"Tangent", L"Elbow", L"Dashed", L"Single" };
            state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"连线样式: ", L"Line Style: ")) + std::wstring(tools3000::core::trWCstrFor(isZh, stNamesZh[clamped], stNamesEn[clamped]));
            break;
        }

        default:
            break;
    }

    state.dropdownMenu.type = DropdownType::None;
    state.dropdownMenu.items.clear();
    state.toolbarLayoutValid = false;
}

void updateDropdownHover(CaptureState& state, int hoverIndex) {
    if (hoverIndex == state.dropdownMenu.hoveredIndex) return;
    state.dropdownMenu.hoveredIndex = hoverIndex;

    if (state.dropdownMenu.type == DropdownType::BeautyShellBg) {
        if (hoverIndex >= 0 && hoverIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            state.beautyShell.bgType = static_cast<BeautyBackgroundType>(state.dropdownMenu.items[hoverIndex].id);
        } else {
            state.beautyShell.bgType = state.dropdownMenu.originalBgType;
        }
    } else if (state.dropdownMenu.type == DropdownType::BeautyShellStyle) {
        if (hoverIndex >= 0 && hoverIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            state.beautyShell.style = static_cast<BeautyShellStyle>(state.dropdownMenu.items[hoverIndex].id);
        } else {
            state.beautyShell.style = state.dropdownMenu.originalShellStyle;
        }
    } else if (state.dropdownMenu.type == DropdownType::BeautyShellMacTheme) {
        if (hoverIndex >= 0 && hoverIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            state.beautyShell.macTheme = static_cast<BeautyMacTheme>(state.dropdownMenu.items[hoverIndex].id);
        } else {
            state.beautyShell.macTheme = state.dropdownMenu.originalMacTheme;
        }
    }
}

void closeDropdownMenu(CaptureState& state, bool restorePreview) {
    if (restorePreview) {
        if (state.dropdownMenu.type == DropdownType::BeautyShellBg) {
            state.beautyShell.bgType = state.dropdownMenu.originalBgType;
        } else if (state.dropdownMenu.type == DropdownType::BeautyShellStyle) {
            state.beautyShell.style = state.dropdownMenu.originalShellStyle;
        } else if (state.dropdownMenu.type == DropdownType::BeautyShellMacTheme) {
            state.beautyShell.macTheme = state.dropdownMenu.originalMacTheme;
        }
    }
    state.dropdownMenu.type = DropdownType::None;
    state.dropdownMenu.items.clear();
    state.dropdownMenu.hoveredIndex = -1;
    state.dropdownMenu.activeParentIndex = -1;
    state.dropdownMenu.hoveredChildIndex = -1;
    state.dropdownMenu.childMenuRect = {};
    state.toolbarLayoutValid = false;
}

bool hasAnyCapturePopupOpen(const CaptureState& state) noexcept {
    return state.dropdownMenu.type != DropdownType::None ||
           state.sliderPopup.type != SliderPopupType::None ||
           state.openSubmenu != SubmenuType::None ||
           state.isSizeMenuOpen;
}

void closeAllCapturePopups(CaptureState& state, bool restoreDropdownPreview) {
    if (state.dropdownMenu.type != DropdownType::None) {
        closeDropdownMenu(state, restoreDropdownPreview);
    }
    state.sliderPopup.type = SliderPopupType::None;
    state.sliderPopup.isDragging = false;
    state.openSubmenu = SubmenuType::None;
    state.isSizeMenuOpen = false;
}

}  // namespace tools3000::capture
