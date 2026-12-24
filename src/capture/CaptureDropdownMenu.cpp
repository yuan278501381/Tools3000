#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureStylePopover.h"
#include "core/i18n/UiI18n.h"

#include "capture/AudioCapture.h"
#include "capture/CaptureTextEditor.h"
#include "capture/MarkupFontCatalog.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/WgcWindowCaptureBackend.h"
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
    if (state.recordSetup.lockTargetWindow && state.recordSetup.targetWindowHwnd != nullptr) {
        state.dropdownMenu.items.push_back({ 305, tools3000::core::trWCstrFor(isZh, L"仅录目标窗口声音", L"Target Window Audio Only"), L"", state.recordSetup.captureTargetAppAudioOnly });
    }

    DropdownItem sep2{};
    sep2.isSeparator = true;
    state.dropdownMenu.items.push_back(sep2);

    state.dropdownMenu.items.push_back({9001, core::trWCstrFor(isZh, L"编辑录屏快捷键", L"Recording shortcuts"), L"", false});
    state.dropdownMenu.items.push_back({ 400, tools3000::core::trWCstrFor(isZh, L"更多设置", L"More Settings"), L"", false });
}

std::wstring formatRecordWindowLabel(const RecordWindowCandidate& cand, bool isZh) {
    std::wstring title = cand.title.empty()
        ? (cand.processName.empty()
            ? std::wstring(tools3000::core::trWCstrFor(isZh, L"未命名窗口", L"Untitled Window"))
            : cand.processName)
        : cand.title;
    if (title.size() > 28) {
        title.resize(27);
        title += L"…";
    }
    return title;
}

std::wstring formatRecordWindowHint(const RecordWindowCandidate& cand) {
    if (!cand.processName.empty()) {
        std::wstring proc = cand.processName;
        if (proc.size() > 4) {
            std::wstring tail = proc.substr(proc.size() - 4);
            std::transform(tail.begin(), tail.end(), tail.begin(), ::towlower);
            if (tail == L".exe") {
                proc.resize(proc.size() - 4);
            }
        }
        if (proc.size() > 14) {
            proc.resize(13);
            proc += L"…";
        }
        return proc;
    }
    const int w = (std::max)(0, static_cast<int>(cand.screenBounds.right - cand.screenBounds.left));
    const int h = (std::max)(0, static_cast<int>(cand.screenBounds.bottom - cand.screenBounds.top));
    return (w > 0 && h > 0) ? std::format(L"{}×{}", w, h) : L"";
}

void applyRecordWindowCandidate(CaptureState& state, const RecordWindowCandidate& cand, bool isZh) {
    if (!cand.hwnd || !IsWindow(cand.hwnd)) {
        state.loupeToastMessage = tools3000::core::trWCstrFor(
            isZh, L"该窗口已关闭，请重新选择", L"Window is no longer available");
        return;
    }
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = (std::max)(1, GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = (std::max)(1, GetSystemMetrics(SM_CYVIRTUALSCREEN));

    RECT rc = cand.screenBounds;
    if (IsIconic(cand.hwnd) || rc.right <= rc.left || rc.bottom <= rc.top) {
        // 最小化窗口回退居中预览框，实际录制仍由 WGC 按 HWND 硬件直捕
        const int pw = (std::min)(960, vw - 80);
        const int ph = (std::min)(600, vh - 120);
        rc = { vx + (vw - pw) / 2, vy + (vh - ph) / 2, vx + (vw + pw) / 2, vy + (vh + ph) / 2 };
    }

    const int left = std::clamp(static_cast<int>(rc.left) - vx, 0, vw - 2);
    const int top = std::clamp(static_cast<int>(rc.top) - vy, 0, vh - 2);
    const int right = std::clamp(static_cast<int>(rc.right) - vx, left + 2, vw);
    const int bottom = std::clamp(static_cast<int>(rc.bottom) - vy, top + 2, vh);

    state.dragStart = { left, top };
    state.dragEnd = { right, bottom };
    state.aspectRatio = AspectRatioPreset::Free;
    state.cornerRadius = 0.0f;
    state.recordSetup.scopeMode = RecordScopeMode::Window;
    state.recordSetup.targetWindowHwnd = cand.hwnd;
    state.recordSetup.targetWindowTitle = cand.title;
    state.recordSetup.lockTargetWindow = isWgcWindowCaptureSupported();
    state.state = OverlayState::Selected;
    state.isMarkupToolActive = false;
    state.hasCustomToolbarPos = false;
    state.toolbarLayoutValid = false;

    const std::wstring disp = formatRecordWindowLabel(cand, isZh);
    state.loupeToastMessage = isZh
        ? std::format(L"已锁定独立窗口 (WGC): {}", disp)
        : std::format(L"Window locked (WGC): {}", disp);
}

void applyRecordMonitorSelection(CaptureState& state, int monitorChoiceId, bool isZh) {
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = (std::max)(1, GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = (std::max)(1, GetSystemMetrics(SM_CYVIRTUALSCREEN));

    RECT targetRc{ vx, vy, vx + vw, vy + vh };
    std::wstring label = tools3000::core::trWCstrFor(isZh, L"当前屏幕", L"Current Display");

    if (monitorChoiceId == 2099) {
        // 全部显示器合并虚拟桌面
        targetRc = { vx, vy, vx + vw, vy + vh };
        label = tools3000::core::trWCstrFor(isZh, L"全部显示器", L"All Displays");
    } else if (monitorChoiceId >= 2001) {
        const size_t idx = static_cast<size_t>(monitorChoiceId - 2001);
        if (idx < state.recordSetup.cachedMonitors.size()) {
            targetRc = state.recordSetup.cachedMonitors[idx].screenBounds;
            label = state.recordSetup.cachedMonitors[idx].label;
        }
    } else {
        // 2000: 当前鼠标所在屏幕
        POINT curScreen{ state.currentCursor.x + vx, state.currentCursor.y + vy };
        HMONITOR hMon = MonitorFromPoint(curScreen, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (hMon && GetMonitorInfoW(hMon, &mi)) {
            targetRc = mi.rcMonitor;
        }
    }

    state.dragStart = {
        std::clamp<int>(static_cast<int>(targetRc.left) - vx, 0, vw - 2),
        std::clamp<int>(static_cast<int>(targetRc.top) - vy, 0, vh - 2)
    };
    state.dragEnd = {
        std::clamp<int>(static_cast<int>(targetRc.right) - vx, static_cast<int>(state.dragStart.x) + 2, vw),
        std::clamp<int>(static_cast<int>(targetRc.bottom) - vy, static_cast<int>(state.dragStart.y) + 2, vh)
    };
    state.aspectRatio = AspectRatioPreset::Free;
    state.cornerRadius = 0.0f;
    state.recordSetup.scopeMode = RecordScopeMode::Fullscreen;
    state.recordSetup.lockTargetWindow = false;
    state.recordSetup.targetWindowHwnd = nullptr;
    state.recordSetup.targetWindowTitle.clear();
    state.state = OverlayState::Selected;
    state.isMarkupToolActive = false;
    state.hasCustomToolbarPos = false;
    state.toolbarLayoutValid = false;

    state.loupeToastMessage = isZh
        ? std::format(L"已切换全屏录制: {}", label)
        : std::format(L"Fullscreen capture: {}", label);
}

std::vector<DropdownItem> buildRecordWindowDropdownItems(const CaptureState& state, bool isZh, bool includeDirectPickHint) {
    std::vector<DropdownItem> items;
    if (includeDirectPickHint) {
        items.push_back({
            999,
            tools3000::core::trWCstrFor(isZh, L"在屏幕上直接单击目标窗口", L"Click any window on screen"),
            tools3000::core::trWCstrFor(isZh, L"推荐", L"Tip"),
            state.recordSetup.scopeMode == RecordScopeMode::Window && state.recordSetup.targetWindowHwnd == nullptr
        });
        DropdownItem sep{};
        sep.isSeparator = true;
        items.push_back(sep);
    }
    const size_t limit = (std::min)(state.recordSetup.cachedWindows.size(), size_t{12});
    for (size_t i = 0; i < limit; ++i) {
        const auto& w = state.recordSetup.cachedWindows[i];
        items.push_back({
            1000 + static_cast<int>(i),
            formatRecordWindowLabel(w, isZh),
            formatRecordWindowHint(w),
            state.recordSetup.lockTargetWindow && state.recordSetup.targetWindowHwnd == w.hwnd
        });
    }
    if (limit == 0) {
        items.push_back({
            -1,
            tools3000::core::trWCstrFor(isZh, L"未发现可录制应用窗口", L"No capturable windows found"),
            L"",
            false
        });
    }
    return items;
}

std::vector<DropdownItem> buildRecordMonitorDropdownItems(const CaptureState& state, bool isZh) {
    std::vector<DropdownItem> items;
    items.push_back({
        2000,
        tools3000::core::trWCstrFor(isZh, L"当前屏幕全屏", L"Current Display"),
        L"Ctrl+A",
        state.recordSetup.scopeMode == RecordScopeMode::Fullscreen && state.recordSetup.cachedMonitors.size() <= 1
    });
    if (state.recordSetup.cachedMonitors.size() > 1) {
        DropdownItem sep{};
        sep.isSeparator = true;
        items.push_back(sep);
        for (size_t i = 0; i < state.recordSetup.cachedMonitors.size(); ++i) {
            items.push_back({
                2001 + static_cast<int>(i),
                state.recordSetup.cachedMonitors[i].label,
                L"",
                false
            });
        }
        items.push_back({
            2099,
            tools3000::core::trWCstrFor(isZh, L"全部屏幕合并", L"All Displays Combined"),
            L"",
            false
        });
    }
    return items;
}

void populateRecordScopePickerItems(CaptureState& state, bool isZh) {
    state.dropdownMenu.items.clear();

    state.dropdownMenu.items.push_back({
        1,
        tools3000::core::trWCstrFor(isZh, L"重新自由框选区域", L"Redraw Custom Region"),
        L"",
        false
    });

    if (state.recordSetup.lockTargetWindow || state.recordSetup.scopeMode == RecordScopeMode::Fullscreen) {
        state.dropdownMenu.items.push_back({
            2,
            tools3000::core::trWCstrFor(isZh, L"按当前框改为区域录制", L"Use Current Box as Region"),
            L"",
            false
        });
    }

    if (state.recordSetup.targetWindowHwnd != nullptr &&
        IsWindow(state.recordSetup.targetWindowHwnd) &&
        !state.recordSetup.lockTargetWindow &&
        isWgcWindowCaptureSupported()) {
        state.dropdownMenu.items.push_back({
            3,
            tools3000::core::trWCstrFor(isZh, L"锁定当前窗口防遮挡录制 (WGC)", L"Lock Current Window (WGC)"),
            L"",
            false
        });
    }

    DropdownItem sep{};
    sep.isSeparator = true;
    state.dropdownMenu.items.push_back(sep);

    if (isWgcWindowCaptureSupported()) {
        DropdownItem winParent{};
        winParent.id = 10;
        winParent.label = tools3000::core::trWCstrFor(isZh, L"选择独立窗口 (WGC)", L"Pick Window (WGC)");
        winParent.isSelected = state.recordSetup.lockTargetWindow;
        winParent.hasChildMenu = true;
        winParent.childItems = buildRecordWindowDropdownItems(state, isZh, false);
        state.dropdownMenu.items.push_back(std::move(winParent));
    }

    if (state.recordSetup.cachedMonitors.size() > 1) {
        DropdownItem monParent{};
        monParent.id = 20;
        monParent.label = tools3000::core::trWCstrFor(isZh, L"全屏录制 (选择屏幕)", L"Fullscreen (Pick Display)");
        monParent.isSelected = (state.recordSetup.scopeMode == RecordScopeMode::Fullscreen);
        monParent.hasChildMenu = true;
        monParent.childItems = buildRecordMonitorDropdownItems(state, isZh);
        state.dropdownMenu.items.push_back(std::move(monParent));
    } else {
        state.dropdownMenu.items.push_back({
            2000,
            tools3000::core::trWCstrFor(isZh, L"全屏录制", L"Fullscreen Capture"),
            L"Ctrl+A",
            state.recordSetup.scopeMode == RecordScopeMode::Fullscreen
        });
    }
}

std::string wideToUtf8Str(const std::wstring& wstr) {
    if (wstr.empty()) return {};
    const int len = WideCharToMultiByte(CP_UTF8, 0, wstr.c_str(), -1, nullptr, 0, nullptr, nullptr);
    if (len <= 1) return {};
    std::string out(static_cast<size_t>(len - 1), '\0');
    WideCharToMultiByte(CP_UTF8, 0, wstr.c_str(), -1, out.data(), len, nullptr, nullptr);
    return out;
}

void populateTextFontDropdownItems(CaptureState& state, bool isZh) {
    state.dropdownMenu.items.clear();
    const std::string activeFontUtf8 =
        (state.activeElement && state.activeElement->tool == MarkupTool::Text)
            ? state.activeElement->fontFamily
            : state.currentTextFontFamily;
    const std::wstring activeFontW = CaptureTextEditor::utf8ToWide(activeFontUtf8);

    const auto& curated = MarkupFontCatalog::curatedFonts();
    for (size_t i = 0; i < curated.size(); ++i) {
        const auto& entry = curated[i];
        DropdownItem item{};
        item.id = static_cast<int>(i);
        item.label = isZh ? entry.displayLabelZh : entry.displayLabelEn;
        item.hint = (i == 0) ? tools3000::core::trWCstrFor(isZh, L"推荐", L"Default") : L"";
        item.isSelected = (_wcsicmp(activeFontW.c_str(), entry.familyName.c_str()) == 0);
        item.previewFontFamily = entry.familyName;
        state.dropdownMenu.items.push_back(std::move(item));
    }

    DropdownItem sep{};
    sep.isSeparator = true;
    state.dropdownMenu.items.push_back(sep);

    if (!state.textFontMenuExpanded) {
        DropdownItem moreItem{};
        moreItem.id = -100;
        moreItem.label = tools3000::core::trWCstrFor(isZh, L"更多系统字体...", L"More System Fonts...");
        moreItem.hint = tools3000::core::trWCstrFor(isZh, L"点击加载", L"Expand");
        state.dropdownMenu.items.push_back(std::move(moreItem));
    } else {
        const auto& extras = MarkupFontCatalog::extraSystemFonts();
        for (size_t i = 0; i < extras.size(); ++i) {
            DropdownItem item{};
            item.id = 1000 + static_cast<int>(i);
            item.label = extras[i];
            item.isSelected = (_wcsicmp(activeFontW.c_str(), extras[i].c_str()) == 0);
            item.previewFontFamily = extras[i];
            state.dropdownMenu.items.push_back(std::move(item));
        }
    }
}

void populateTextStylePanelItems(CaptureState& state, bool isZh) {
    state.dropdownMenu.items.clear();
    const bool isActiveText = (state.activeElement && state.activeElement->tool == MarkupTool::Text);
    const bool isCurved = isActiveText ? state.activeElement->isCurvedText : state.currentCurvedTextMode;
    const bool bold = isActiveText ? state.activeElement->fontBold : state.currentTextBold;
    const bool italic = isActiveText ? state.activeElement->fontItalic : state.currentTextItalic;
    const bool underline = isActiveText ? state.activeElement->fontUnderline : state.currentTextUnderline;
    const bool shadow = isActiveText ? state.activeElement->textShadow : state.currentTextShadow;
    const TextAlign align = isActiveText ? state.activeElement->textAlign : state.currentTextAlign;
    const float cornerR = isActiveText ? state.activeElement->textBoxCornerRadius : state.currentTextBoxCornerRadius;
    const LineStyle boxStyle = isActiveText ? state.activeElement->textBoxBorderStyle : state.currentTextBoxBorderStyle;
    const float boxBorderW = isActiveText ? state.activeElement->textBoxBorderWidth : state.currentTextBoxBorderWidth;
    const bool curvedShowPath = isActiveText ? state.activeElement->curvedTextShowPath : state.currentCurvedTextShowPath;
    const bool curvedDots = isActiveText ? state.activeElement->curvedTextShowEndDots : state.currentCurvedTextShowEndDots;
    const LineStyle curvedStyle = isActiveText ? state.activeElement->curvedTextPathStyle : state.currentCurvedTextPathStyle;

    // 1. 一键预设区（普通文字 4 套高频场景 1 秒直达；曲线文字 2 套艺术字 / 曲线标注预设）
    if (!isCurved) {
        DropdownItem p1{};
        p1.id = 10;
        p1.label = tools3000::core::trWCstrFor(isZh, L"纯净文字", L"Clean Text");
        p1.hint = tools3000::core::trWCstrFor(isZh, L"无框无描边", L"Plain");
        p1.hasSwatch = true;
        p1.swatchColor1 = D2D1::ColorF(0.96f, 0.25f, 0.37f, 1.0f);
        p1.swatchColor2 = D2D1::ColorF(0.96f, 0.25f, 0.37f, 0.65f);
        state.dropdownMenu.items.push_back(std::move(p1));

        DropdownItem p2{};
        p2.id = 11;
        p2.label = tools3000::core::trWCstrFor(isZh, L"白字黑描边", L"White + Dark Outline");
        p2.hint = tools3000::core::trWCstrFor(isZh, L"高反差", L"High Contrast");
        p2.hasSwatch = true;
        p2.swatchColor1 = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        p2.swatchColor2 = D2D1::ColorF(0.08f, 0.10f, 0.14f, 1.0f);
        state.dropdownMenu.items.push_back(std::move(p2));

        DropdownItem p3{};
        p3.id = 12;
        p3.label = tools3000::core::trWCstrFor(isZh, L"红框白底黑字", L"Red Frame · White Fill");
        p3.hint = tools3000::core::trWCstrFor(isZh, L"公文标注", L"Callout Box");
        p3.hasSwatch = true;
        p3.swatchColor1 = D2D1::ColorF(0.96f, 0.25f, 0.37f, 1.0f);
        p3.swatchColor2 = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        state.dropdownMenu.items.push_back(std::move(p3));

        DropdownItem p4{};
        p4.id = 13;
        p4.label = tools3000::core::trWCstrFor(isZh, L"黄底黑字便签", L"Yellow Sticky Note");
        p4.hint = tools3000::core::trWCstrFor(isZh, L"高亮批注", L"Sticky");
        p4.hasSwatch = true;
        p4.swatchColor1 = D2D1::ColorF(0.996f, 0.941f, 0.541f, 1.0f);
        p4.swatchColor2 = D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f);
        state.dropdownMenu.items.push_back(std::move(p4));
    } else {
        DropdownItem c1{};
        c1.id = 14;
        c1.label = tools3000::core::trWCstrFor(isZh, L"拱形艺术字", L"Arched Art Text");
        c1.hint = tools3000::core::trWCstrFor(isZh, L"无底线 · 描边投影", L"No Line");
        c1.hasSwatch = true;
        c1.swatchColor1 = D2D1::ColorF(0.32f, 0.78f, 0.24f, 1.0f);
        c1.swatchColor2 = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        state.dropdownMenu.items.push_back(std::move(c1));

        DropdownItem c2{};
        c2.id = 15;
        c2.label = tools3000::core::trWCstrFor(isZh, L"曲线标注字", L"Curved Line Label");
        c2.hint = tools3000::core::trWCstrFor(isZh, L"点划线 · 两端圆点", L"With Path");
        c2.hasSwatch = true;
        c2.swatchColor1 = D2D1::ColorF(0.94f, 0.27f, 0.27f, 1.0f);
        c2.swatchColor2 = D2D1::ColorF(0.18f, 0.22f, 0.28f, 1.0f);
        state.dropdownMenu.items.push_back(std::move(c2));
    }

    DropdownItem sep1{};
    sep1.isSeparator = true;
    state.dropdownMenu.items.push_back(sep1);

    // 2. 字体装饰开关 (B / I / U / Shadow)
    state.dropdownMenu.items.push_back({ 20, tools3000::core::trWCstrFor(isZh, L"粗体", L"Bold"), L"B", bold });
    state.dropdownMenu.items.push_back({ 21, tools3000::core::trWCstrFor(isZh, L"斜体", L"Italic"), L"I", italic });
    state.dropdownMenu.items.push_back({ 22, tools3000::core::trWCstrFor(isZh, L"下划线", L"Underline"), L"U", underline });
    state.dropdownMenu.items.push_back({ 23, tools3000::core::trWCstrFor(isZh, L"柔和微投影", L"Soft Drop Shadow"), L"", shadow });

    DropdownItem sep2{};
    sep2.isSeparator = true;
    state.dropdownMenu.items.push_back(sep2);

    // 3. 水平对齐级联子菜单
    DropdownItem alignParent{};
    alignParent.id = 30;
    alignParent.label = tools3000::core::trWCstrFor(isZh, L"水平对齐", L"Alignment");
    alignParent.hasChildMenu = true;
    alignParent.childItems = {
        { 300, tools3000::core::trWCstrFor(isZh, L"左对齐", L"Left"),   L"", align == TextAlign::Left },
        { 301, tools3000::core::trWCstrFor(isZh, L"居中对齐", L"Center"), L"", align == TextAlign::Center },
        { 302, tools3000::core::trWCstrFor(isZh, L"右对齐", L"Right"),  L"", align == TextAlign::Right }
    };
    state.dropdownMenu.items.push_back(std::move(alignParent));

    // 3.5 文字描边粗细级联子菜单（补齐文字描边粗细精细调节入口，选中即启用描边）
    const int owInt = (isActiveText && state.activeElement->hasCustomOutline)
        ? std::clamp(static_cast<int>(std::lround(state.activeElement->outlineThickness)), 1, 8)
        : std::clamp(state.currentOutlineWidth, 1, 8);
    DropdownItem outlineWParent{};
    outlineWParent.id = 90;
    outlineWParent.label = tools3000::core::trWCstrFor(isZh, L"描边粗细", L"Outline Width");
    outlineWParent.hasChildMenu = true;
    outlineWParent.childItems = {
        { 901, L"1 px", tools3000::core::trWCstrFor(isZh, L"纤细", L"Thin"),   owInt <= 1 },
        { 902, L"2 px", tools3000::core::trWCstrFor(isZh, L"标准", L"Normal"), owInt == 2 },
        { 903, L"3 px", tools3000::core::trWCstrFor(isZh, L"加粗", L"Medium"), owInt == 3 },
        { 904, L"4 px", tools3000::core::trWCstrFor(isZh, L"厚重", L"Thick"),  owInt >= 4 }
    };
    state.dropdownMenu.items.push_back(std::move(outlineWParent));

    if (!isCurved) {
        // 4. 外框圆角级联子菜单
        const int rInt = static_cast<int>(std::round(cornerR));
        DropdownItem radiusParent{};
        radiusParent.id = 40;
        radiusParent.label = tools3000::core::trWCstrFor(isZh, L"外框圆角", L"Box Radius");
        radiusParent.hasChildMenu = true;
        radiusParent.childItems = {
            { 400, tools3000::core::trWCstrFor(isZh, L"直角", L"Sharp"),  L"0 px",  rInt <= 1 },
            { 404, tools3000::core::trWCstrFor(isZh, L"微圆", L"Subtle"), L"4 px",  rInt > 1 && rInt <= 6 },
            { 408, tools3000::core::trWCstrFor(isZh, L"标准", L"Medium"), L"8 px",  rInt > 6 && rInt <= 10 },
            { 412, tools3000::core::trWCstrFor(isZh, L"大圆", L"Round"),  L"12 px", rInt > 10 }
        };
        state.dropdownMenu.items.push_back(std::move(radiusParent));

        // 5. 外框线型级联子菜单
        DropdownItem borderStyleParent{};
        borderStyleParent.id = 50;
        borderStyleParent.label = tools3000::core::trWCstrFor(isZh, L"外框线型", L"Border Style");
        borderStyleParent.hasChildMenu = true;
        borderStyleParent.childItems = {
            { 500, tools3000::core::trWCstrFor(isZh, L"实线", L"Solid"),    L"", boxStyle == LineStyle::Solid },
            { 501, tools3000::core::trWCstrFor(isZh, L"虚线", L"Dashed"),   L"", boxStyle == LineStyle::Dashed },
            { 502, tools3000::core::trWCstrFor(isZh, L"点线", L"Dotted"),   L"", boxStyle == LineStyle::Dotted },
            { 503, tools3000::core::trWCstrFor(isZh, L"点划线", L"Dash-Dot"), L"", boxStyle == LineStyle::DashDot }
        };
        state.dropdownMenu.items.push_back(std::move(borderStyleParent));

        // 6. 外框线宽级联子菜单
        const int bwInt = static_cast<int>(std::round(boxBorderW));
        DropdownItem borderWidthParent{};
        borderWidthParent.id = 60;
        borderWidthParent.label = tools3000::core::trWCstrFor(isZh, L"外框粗细", L"Border Width");
        borderWidthParent.hasChildMenu = true;
        borderWidthParent.childItems = {
            { 601, L"1 px", tools3000::core::trWCstrFor(isZh, L"纤细", L"Thin"),   bwInt <= 1 },
            { 602, L"2 px", tools3000::core::trWCstrFor(isZh, L"标准", L"Normal"), bwInt == 2 },
            { 603, L"3 px", tools3000::core::trWCstrFor(isZh, L"加粗", L"Medium"), bwInt == 3 },
            { 605, L"5 px", tools3000::core::trWCstrFor(isZh, L"厚重", L"Thick"),  bwInt >= 4 }
        };
        state.dropdownMenu.items.push_back(std::move(borderWidthParent));
    } else {
        // 曲线文字专属底线配置
        state.dropdownMenu.items.push_back({ 70, tools3000::core::trWCstrFor(isZh, L"显示曲线底线", L"Show Curve Line"), L"", curvedShowPath });
        state.dropdownMenu.items.push_back({ 71, tools3000::core::trWCstrFor(isZh, L"两端实心圆点", L"Endpoint Dots"), L"", curvedDots });

        DropdownItem curvedStyleParent{};
        curvedStyleParent.id = 80;
        curvedStyleParent.label = tools3000::core::trWCstrFor(isZh, L"底线线型", L"Curve Style");
        curvedStyleParent.hasChildMenu = true;
        curvedStyleParent.childItems = {
            { 800, tools3000::core::trWCstrFor(isZh, L"实线", L"Solid"),    L"", curvedStyle == LineStyle::Solid },
            { 801, tools3000::core::trWCstrFor(isZh, L"虚线", L"Dashed"),   L"", curvedStyle == LineStyle::Dashed },
            { 802, tools3000::core::trWCstrFor(isZh, L"点线", L"Dotted"),   L"", curvedStyle == LineStyle::Dotted },
            { 803, tools3000::core::trWCstrFor(isZh, L"点划线", L"Dash-Dot"), L"", curvedStyle == LineStyle::DashDot }
        };
        state.dropdownMenu.items.push_back(std::move(curvedStyleParent));
    }
}

void populateArrowAppearancePanelItems(CaptureState& state, bool isZh) {
    state.dropdownMenu.items.clear();
    const bool isActiveArrow = (state.activeElement && state.activeElement->tool == MarkupTool::Arrow);
    const bool shadowOn = isActiveArrow ? state.activeElement->textShadow : state.currentArrowShadow;
    const int outlineW = isActiveArrow
        ? (state.activeElement->hasCustomOutline
               ? std::clamp(static_cast<int>(std::lround(state.activeElement->outlineThickness)), 0, 12)
               : 0)
        : std::clamp(state.currentArrowOutlineWidth, 0, 12);
    const bool outlineOn = (outlineW > 0);
    const MarkupColor outlineCol = (isActiveArrow && state.activeElement->hasCustomOutline &&
                                    !state.activeElement->textOutlineColor.isAuto())
        ? state.activeElement->textOutlineColor
        : state.currentArrowOutlineColor;

    state.dropdownMenu.items.push_back({
        10,
        tools3000::core::trWCstrFor(isZh, L"柔和投影", L"Soft Drop Shadow"),
        shadowOn ? tools3000::core::trWCstrFor(isZh, L"开", L"On") : tools3000::core::trWCstrFor(isZh, L"关", L"Off"),
        shadowOn
    });
    state.dropdownMenu.items.push_back({
        11,
        tools3000::core::trWCstrFor(isZh, L"箭头外描边", L"Arrow Outline"),
        outlineOn ? std::format(L"{} px", outlineW) : tools3000::core::trWCstrFor(isZh, L"关", L"Off"),
        outlineOn
    });

    DropdownItem sep{};
    sep.isSeparator = true;
    state.dropdownMenu.items.push_back(sep);

    const int dispW = outlineOn ? outlineW : 2;
    DropdownItem wParent{};
    wParent.id = 20;
    wParent.label = tools3000::core::trWCstrFor(isZh, L"描边粗细", L"Outline Width");
    wParent.hasChildMenu = true;
    wParent.childItems = {
        { 201, L"1 px", tools3000::core::trWCstrFor(isZh, L"纤细", L"Thin"),   outlineOn && dispW <= 1 },
        { 202, L"2 px", tools3000::core::trWCstrFor(isZh, L"标准", L"Normal"), outlineOn && dispW == 2 },
        { 203, L"3 px", tools3000::core::trWCstrFor(isZh, L"加粗", L"Medium"), outlineOn && dispW == 3 },
        { 204, L"4 px", tools3000::core::trWCstrFor(isZh, L"厚重", L"Thick"),  outlineOn && dispW >= 4 }
    };
    state.dropdownMenu.items.push_back(std::move(wParent));

    struct ColorPresetItem {
        int id;
        const wchar_t* zh;
        const wchar_t* en;
        MarkupColor c;
    };
    static const std::array<ColorPresetItem, 7> outlinePresets{{
        { 300, L"纯洁白", L"White",        MarkupColor::White() },
        { 301, L"曜石黑", L"Black",        MarkupColor::Black() },
        { 302, L"珊瑚红", L"Coral Red",    MarkupColor::Red() },
        { 303, L"曜石橙", L"Amber Orange", MarkupColor::Orange() },
        { 304, L"明快黄", L"Yellow",       MarkupColor::Yellow() },
        { 305, L"薄荷绿", L"Mint Green",   MarkupColor::Green() },
        { 306, L"科技蓝", L"Tech Blue",    MarkupColor::Blue() }
    }};
    DropdownItem cParent{};
    cParent.id = 30;
    cParent.label = tools3000::core::trWCstrFor(isZh, L"描边颜色", L"Outline Color");
    cParent.hasChildMenu = true;
    for (const auto& cp : outlinePresets) {
        DropdownItem ci{};
        ci.id = cp.id;
        ci.label = tools3000::core::trWCstrFor(isZh, cp.zh, cp.en);
        ci.isSelected = outlineOn && (outlineCol.r == cp.c.r && outlineCol.g == cp.c.g && outlineCol.b == cp.c.b);
        ci.hasSwatch = true;
        ci.swatchColor1 = D2D1::ColorF(cp.c.r / 255.0f, cp.c.g / 255.0f, cp.c.b / 255.0f, 1.0f);
        ci.swatchColor2 = ci.swatchColor1;
        cParent.childItems.push_back(std::move(ci));
    }
    state.dropdownMenu.items.push_back(std::move(cParent));
}

void populateBeautyTornEdgesDropdownItems(CaptureState& state, bool isZh) {
    state.dropdownMenu.items.clear();
    const uint8_t curMask = normalizeBeautyTornEdgesMask(state.beautyShell.tornEdgesMask);

    state.dropdownMenu.items.push_back({
        100 + static_cast<int>(kBeautyTornBottom),
        tools3000::core::trWCstrFor(isZh, L"底边撕裂", L"Bottom Edge"),
        tools3000::core::trWCstrFor(isZh, L"长文截断", L"Article"),
        curMask == kBeautyTornBottom
    });
    state.dropdownMenu.items.push_back({
        100 + static_cast<int>(kBeautyTornTopBottom),
        tools3000::core::trWCstrFor(isZh, L"上下撕裂", L"Top & Bottom"),
        tools3000::core::trWCstrFor(isZh, L"中间节选", L"Excerpt"),
        curMask == kBeautyTornTopBottom
    });
    state.dropdownMenu.items.push_back({
        100 + static_cast<int>(kBeautyTornLeftRight),
        tools3000::core::trWCstrFor(isZh, L"左右撕裂", L"Left & Right"),
        L"",
        curMask == kBeautyTornLeftRight
    });
    state.dropdownMenu.items.push_back({
        100 + static_cast<int>(kBeautyTornAll),
        tools3000::core::trWCstrFor(isZh, L"四边撕裂", L"All Edges"),
        L"",
        curMask == kBeautyTornAll
    });

    DropdownItem sep{};
    sep.isSeparator = true;
    state.dropdownMenu.items.push_back(sep);

    state.dropdownMenu.items.push_back({
        200,
        tools3000::core::trWCstrFor(isZh, L"顶边", L"Top"),
        (curMask & kBeautyTornTop) ? tools3000::core::trWCstrFor(isZh, L"开", L"On") : L"",
        (curMask & kBeautyTornTop) != 0
    });
    state.dropdownMenu.items.push_back({
        201,
        tools3000::core::trWCstrFor(isZh, L"底边", L"Bottom"),
        (curMask & kBeautyTornBottom) ? tools3000::core::trWCstrFor(isZh, L"开", L"On") : L"",
        (curMask & kBeautyTornBottom) != 0
    });
    state.dropdownMenu.items.push_back({
        202,
        tools3000::core::trWCstrFor(isZh, L"左边", L"Left"),
        (curMask & kBeautyTornLeft) ? tools3000::core::trWCstrFor(isZh, L"开", L"On") : L"",
        (curMask & kBeautyTornLeft) != 0
    });
    state.dropdownMenu.items.push_back({
        203,
        tools3000::core::trWCstrFor(isZh, L"右边", L"Right"),
        (curMask & kBeautyTornRight) ? tools3000::core::trWCstrFor(isZh, L"开", L"On") : L"",
        (curMask & kBeautyTornRight) != 0
    });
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
        } else if (type == DropdownType::BeautyShellTornEdges) {
            static constexpr std::array<uint8_t, 4> kMasks = {
                kBeautyTornBottom, kBeautyTornTopBottom, kBeautyTornLeftRight, kBeautyTornAll
            };
            const uint8_t cur = normalizeBeautyTornEdgesMask(state.beautyShell.tornEdgesMask);
            uint8_t nextMask = kMasks[0];
            for (size_t i = 0; i < kMasks.size(); ++i) {
                if (kMasks[i] == cur) {
                    nextMask = kMasks[(i + 1) % kMasks.size()];
                    break;
                }
            }
            commitDropdownSelection(state, DropdownType::BeautyShellTornEdges, 100 + static_cast<int>(nextMask));
            return;
        } else if (type == DropdownType::BeautyShellMinimalStyle) {
            const int curMode = (state.beautyShell.minimalFrameBorder ? 1 : 0) |
                                (state.beautyShell.minimalFrameShowShadow ? 2 : 0);
            const int nextMode = (curMode == 3) ? 1 : (curMode == 1 ? 2 : 3);
            commitDropdownSelection(state, DropdownType::BeautyShellMinimalStyle, nextMode);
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

    // 互斥收起其他已展开的滑块、子菜单、属性微面板或尺寸菜单，杜绝多弹出面板叠压
    state.sliderPopup.type = SliderPopupType::None;
    state.sliderPopup.isDragging = false;
    state.openSubmenu = SubmenuType::None;
    state.isSizeMenuOpen = false;
    state.aspectRatioPopup.reset();
    state.sizeInlineEdit.reset();
    state.qrResultPopup.reset();
    if (state.stylePopover.type != StylePopoverType::None) {
        closeStylePopover(state);
    }

    state.dropdownMenu.type = type;
    state.dropdownMenu.anchorButtonRect = anchorRect;
    state.dropdownMenu.hoveredIndex = -1;
    state.dropdownMenu.activeParentIndex = -1;
    state.dropdownMenu.hoveredChildIndex = -1;
    state.dropdownMenu.childMenuRect = {};
    state.dropdownMenu.scrollOffset = 0;
    state.dropdownMenu.visibleItemCount = 0;
    state.dropdownMenu.items.clear();
    state.dropdownMenu.hasEmbeddedSlider = false;
    state.dropdownMenu.sliderSectionRect = {};
    state.dropdownMenu.sliderTrackRect = {};
    state.dropdownMenu.sliderMin = kBeautyPaddingSliderMin;
    state.dropdownMenu.sliderMax = kBeautyPaddingSliderMax;
    state.dropdownMenu.sliderValue = 0;
    state.dropdownMenu.isDraggingSlider = false;
    state.dropdownMenu.originalBgType = state.beautyShell.bgType;
    state.dropdownMenu.originalShellStyle = state.beautyShell.style;
    state.dropdownMenu.originalMacTheme = state.beautyShell.macTheme;
    state.dropdownMenu.originalPadding = state.beautyShell.padding;
    state.dropdownMenu.originalTornEdgesMask = normalizeBeautyTornEdgesMask(state.beautyShell.tornEdgesMask);
    state.dropdownMenu.originalMinimalShadow = state.beautyShell.minimalFrameShowShadow;
    state.dropdownMenu.originalMinimalBorder = state.beautyShell.minimalFrameBorder;
    const bool isZh = tools3000::core::isUiLanguageChinese();
    auto toD2dColor = [](BeautyRgbColor c) -> D2D1_COLOR_F {
        return D2D1::ColorF(c.r / 255.0f, c.g / 255.0f, c.b / 255.0f, 1.0f);
    };

    switch (type) {
        case DropdownType::BeautyShellStyle: {
            state.dropdownMenu.items = {
                { static_cast<int>(BeautyShellStyle::Canvas),
                  tools3000::core::trWCstrFor(isZh, L"画布衬底", L"Canvas Backdrop"),
                  tools3000::core::trWCstrFor(isZh, L"渐变与细线衬边", L"Gradient & thin border"),
                  state.beautyShell.style == BeautyShellStyle::Canvas },
                { static_cast<int>(BeautyShellStyle::MacOsWindow),
                  tools3000::core::trWCstrFor(isZh, L"macOS 窗口", L"macOS Window"),
                  tools3000::core::trWCstrFor(isZh, L"适合小图 / 卡片", L"Best for compact shots"),
                  state.beautyShell.style == BeautyShellStyle::MacOsWindow },
                { static_cast<int>(BeautyShellStyle::MinimalFrame),
                  tools3000::core::trWCstrFor(isZh, L"极简边影", L"Minimal Frame"),
                  tools3000::core::trWCstrFor(isZh, L"白底防粘连细框", L"Anti-blend hairline border"),
                  state.beautyShell.style == BeautyShellStyle::MinimalFrame },
                { static_cast<int>(BeautyShellStyle::TornEdge),
                  tools3000::core::trWCstrFor(isZh, L"撕裂边缘", L"Torn Edge"),
                  tools3000::core::trWCstrFor(isZh, L"纸张锯齿撕口", L"Paper torn cutout"),
                  state.beautyShell.style == BeautyShellStyle::TornEdge }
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
                { 4,  tools3000::core::trWCstrFor(isZh, L"超细线", L"Hairline"), L"4 px",  state.beautyShell.padding == 4 },
                { 6,  tools3000::core::trWCstrFor(isZh, L"细线", L"Thin"),       L"6 px",  state.beautyShell.padding == 6 },
                { 12, tools3000::core::trWCstrFor(isZh, L"极窄", L"Micro"),      L"12 px", state.beautyShell.padding == 12 },
                { 24, tools3000::core::trWCstrFor(isZh, L"紧凑", L"Compact"),    L"24 px", state.beautyShell.padding == 24 },
                { 48, tools3000::core::trWCstrFor(isZh, L"舒适", L"Relaxed"),    L"48 px", state.beautyShell.padding == 48 },
                { 64, tools3000::core::trWCstrFor(isZh, L"宽阔", L"Wide"),       L"64 px", state.beautyShell.padding == 64 }
            };
            // 内嵌 0 ~ 96px 手动连续微调滑块，兼顾一键细线预设与像素级自由调节
            state.dropdownMenu.hasEmbeddedSlider = true;
            state.dropdownMenu.sliderMin = kBeautyPaddingSliderMin;
            state.dropdownMenu.sliderMax = kBeautyPaddingSliderMax;
            if (state.beautyShell.padding == kBeautyPaddingAuto) {
                const int selW = (std::max)(1, static_cast<int>(std::abs(state.dragEnd.x - state.dragStart.x)));
                const int selH = (std::max)(1, static_cast<int>(std::abs(state.dragEnd.y - state.dragStart.y)));
                state.dropdownMenu.sliderValue = std::clamp(
                    resolveEffectiveBeautyPadding(kBeautyPaddingAuto, selW, selH),
                    kBeautyPaddingSliderMin, kBeautyPaddingSliderMax);
            } else {
                state.dropdownMenu.sliderValue = std::clamp(
                    state.beautyShell.padding, kBeautyPaddingSliderMin, kBeautyPaddingSliderMax);
            }
            break;
        }

        case DropdownType::BeautyShellTornEdges: {
            populateBeautyTornEdgesDropdownItems(state, isZh);
            break;
        }

        case DropdownType::BeautyShellMinimalStyle: {
            const int curMode = (state.beautyShell.minimalFrameBorder ? 1 : 0) |
                                (state.beautyShell.minimalFrameShowShadow ? 2 : 0);
            state.dropdownMenu.items = {
                { 3, tools3000::core::trWCstrFor(isZh, L"边框 + 柔影", L"Border + Shadow"),
                  tools3000::core::trWCstrFor(isZh, L"推荐", L"Default"), curMode == 3 },
                { 1, tools3000::core::trWCstrFor(isZh, L"仅发丝边框", L"Hairline Border"),
                  tools3000::core::trWCstrFor(isZh, L"超紧凑", L"Compact"), curMode == 1 },
                { 2, tools3000::core::trWCstrFor(isZh, L"仅悬浮柔影", L"Soft Shadow Only"),
                  L"", curMode == 2 }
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

        case DropdownType::RecordWindowPicker: {
            state.dropdownMenu.items = buildRecordWindowDropdownItems(state, isZh, true);
            break;
        }

        case DropdownType::RecordMonitorPicker: {
            state.dropdownMenu.items = buildRecordMonitorDropdownItems(state, isZh);
            break;
        }

        case DropdownType::RecordScopePicker: {
            populateRecordScopePickerItems(state, isZh);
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
            const bool activeHideLabel = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                ? state.activeElement->hideNumberLabel
                : state.currentNumberHideLabel;
            const NumberFormat activeFmt = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                ? state.activeElement->numberFormat
                : state.currentNumberFormat;
            auto fmtSubLabel = [&](NumberFormat fmt, const wchar_t* sample) -> std::wstring {
                const int nextVal = state.markup.currentNumber(fmt);
                if (nextVal > 1) {
                    return isZh
                        ? std::format(L"下一项: {}", formatNumberBadgeLabel(nextVal, fmt))
                        : std::format(L"Next: {}", formatNumberBadgeLabel(nextVal, fmt));
                }
                return sample;
            };
            DropdownItem sep;
            sep.isSeparator = true;
            state.dropdownMenu.items = {
                { static_cast<int>(NumberFormat::Arabic),     numberFormatMenuLabel(NumberFormat::Arabic, isZh),     fmtSubLabel(NumberFormat::Arabic, L"1, 2, 3"),  !activeHideLabel && activeFmt == NumberFormat::Arabic },
                { static_cast<int>(NumberFormat::UpperAlpha), numberFormatMenuLabel(NumberFormat::UpperAlpha, isZh), fmtSubLabel(NumberFormat::UpperAlpha, L"A, B, C"),  !activeHideLabel && activeFmt == NumberFormat::UpperAlpha },
                { static_cast<int>(NumberFormat::LowerAlpha), numberFormatMenuLabel(NumberFormat::LowerAlpha, isZh), fmtSubLabel(NumberFormat::LowerAlpha, L"a, b, c"),  !activeHideLabel && activeFmt == NumberFormat::LowerAlpha },
                { static_cast<int>(NumberFormat::Roman),      numberFormatMenuLabel(NumberFormat::Roman, isZh),      fmtSubLabel(NumberFormat::Roman, L"I, II, III"), !activeHideLabel && activeFmt == NumberFormat::Roman },
                { static_cast<int>(NumberFormat::Chinese),    numberFormatMenuLabel(NumberFormat::Chinese, isZh),    fmtSubLabel(NumberFormat::Chinese, tools3000::core::trWCstrFor(isZh, L"一, 二, 三", L"一, 二, 三")), !activeHideLabel && activeFmt == NumberFormat::Chinese },
                sep,
                { kNumberFormatHideLabelMenuId,
                  tools3000::core::trWCstrFor(isZh, L"隐藏序号（仅显示徽章圆点）", L"Hide Numbers (Dot Only)"),
                  activeHideLabel ? tools3000::core::trWCstrFor(isZh, L"开", L"On")
                                  : tools3000::core::trWCstrFor(isZh, L"仅圆点", L"Dot Only"),
                  activeHideLabel }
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

        case DropdownType::TextFontFamily: {
            populateTextFontDropdownItems(state, isZh);
            break;
        }

        case DropdownType::TextStylePanel: {
            populateTextStylePanelItems(state, isZh);
            break;
        }

        case DropdownType::ArrowAppearancePanel: {
            populateArrowAppearancePanelItems(state, isZh);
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
                saveBeautyShellPreferences(state.beautyShell);
                switch (state.beautyShell.style) {
                    case BeautyShellStyle::MacOsWindow:
                        state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"外壳形态: macOS 窗口", L"Shell Style: macOS Window");
                        break;
                    case BeautyShellStyle::MinimalFrame:
                        state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"外壳形态: 极简边影", L"Shell Style: Minimal Frame");
                        break;
                    case BeautyShellStyle::TornEdge:
                        state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"外壳形态: 撕裂边缘", L"Shell Style: Torn Edge");
                        break;
                    case BeautyShellStyle::Canvas:
                    default:
                        state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"外壳形态: 画布衬底", L"Shell Style: Canvas Backdrop");
                        break;
                }
            }
            break;
        }

        case DropdownType::BeautyShellMacTheme: {
            if (id >= 0 && id < static_cast<int>(BeautyMacTheme::COUNT)) {
                state.beautyShell.macTheme = static_cast<BeautyMacTheme>(id);
                state.beautyShell.style = BeautyShellStyle::MacOsWindow;
                state.beautyShell.enabled = true;
                state.dropdownMenu.originalMacTheme = state.beautyShell.macTheme;
                saveBeautyShellPreferences(state.beautyShell);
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
                saveBeautyShellPreferences(state.beautyShell);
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
            const int normalizedPad = (id <= kBeautyPaddingAuto)
                ? kBeautyPaddingAuto
                : std::clamp(id, 0, 128);
            state.beautyShell.padding = normalizedPad;
            state.beautyShell.enabled = true;
            state.dropdownMenu.originalPadding = normalizedPad;
            saveBeautyShellPreferences(state.beautyShell);
            if (normalizedPad == kBeautyPaddingAuto) {
                state.loupeToastMessage = tools3000::core::trWCstrFor(
                    isZh, L"外壳留白: 智能 (按画幅)", L"Shell Padding: Auto (Adaptive)");
            } else {
                const std::wstring idStr = std::to_wstring(normalizedPad);
                state.loupeToastMessage = tools3000::core::trFmtW(L"外壳留白: {0} px", L"Shell Padding: {0} px", {idStr});
            }
            break;
        }

        case DropdownType::BeautyShellRadius: {
            const int clampedR = std::clamp(id, 0, 64);
            state.beautyShell.cornerRadius = static_cast<float>(clampedR);
            state.beautyShell.enabled = true;
            saveBeautyShellPreferences(state.beautyShell);
            const std::wstring idStr = std::to_wstring(clampedR);
            state.loupeToastMessage = tools3000::core::trFmtW(L"外壳圆角: {0} px", L"Shell Radius: {0} px", {idStr});
            break;
        }

        case DropdownType::BeautyShellTornEdges: {
            state.beautyShell.style = BeautyShellStyle::TornEdge;
            state.beautyShell.enabled = true;
            if (id >= 100 && id <= 100 + static_cast<int>(kBeautyTornAll)) {
                const uint8_t mask = normalizeBeautyTornEdgesMask(static_cast<uint8_t>(id - 100));
                state.beautyShell.tornEdgesMask = mask;
                state.dropdownMenu.originalTornEdgesMask = mask;
                saveBeautyShellPreferences(state.beautyShell);
                if (mask == kBeautyTornBottom) {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"撕裂边缘: 底边撕裂", L"Torn Edge: Bottom");
                } else if (mask == kBeautyTornTopBottom) {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"撕裂边缘: 上下撕裂", L"Torn Edge: Top & Bottom");
                } else if (mask == kBeautyTornLeftRight) {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"撕裂边缘: 左右撕裂", L"Torn Edge: Left & Right");
                } else {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"撕裂边缘: 四边撕裂", L"Torn Edge: All Edges");
                }
                break;
            }
            if (id >= 200 && id <= 203) {
                const uint8_t bit = static_cast<uint8_t>(1u << (id - 200));
                const uint8_t cur = normalizeBeautyTornEdgesMask(state.beautyShell.tornEdgesMask);
                const uint8_t toggled = static_cast<uint8_t>(cur ^ bit);
                if (toggled != kBeautyTornNone) {
                    state.beautyShell.tornEdgesMask = toggled;
                    state.dropdownMenu.originalTornEdgesMask = toggled;
                    saveBeautyShellPreferences(state.beautyShell);
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已更新撕裂边组合", L"Torn edges updated");
                } else {
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"至少保留一条撕裂边", L"Keep at least one torn edge");
                }
                // 保持多选面板展开，方便连续组合四边
                populateBeautyTornEdgesDropdownItems(state, isZh);
                state.toolbarLayoutValid = false;
                return;
            }
            break;
        }

        case DropdownType::BeautyShellMinimalStyle: {
            const int mode = (id == 1 || id == 2 || id == 3) ? id : 3;
            state.beautyShell.style = BeautyShellStyle::MinimalFrame;
            state.beautyShell.enabled = true;
            state.beautyShell.minimalFrameBorder = (mode & 1) != 0;
            state.beautyShell.minimalFrameShowShadow = (mode & 2) != 0;
            state.dropdownMenu.originalMinimalBorder = state.beautyShell.minimalFrameBorder;
            state.dropdownMenu.originalMinimalShadow = state.beautyShell.minimalFrameShowShadow;
            saveBeautyShellPreferences(state.beautyShell);
            if (mode == 1) {
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"极简边影: 仅发丝边框", L"Minimal Frame: Hairline Border");
            } else if (mode == 2) {
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"极简边影: 仅悬浮柔影", L"Minimal Frame: Soft Shadow");
            } else {
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"极简边影: 边框 + 柔影", L"Minimal Frame: Border + Shadow");
            }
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
            } else if (id == 305) {
                state.recordSetup.captureTargetAppAudioOnly = !state.recordSetup.captureTargetAppAudioOnly;
                cfg.set<bool>("/recording/captureTargetAppAudioOnly", state.recordSetup.captureTargetAppAudioOnly);
                state.loupeToastMessage = state.recordSetup.captureTargetAppAudioOnly
                    ? (tools3000::core::trWCstrFor(isZh, L"仅录目标窗口声音: 已开启", L"Target Window Audio Only: ON"))
                    : (tools3000::core::trWCstrFor(isZh, L"仅录目标窗口声音: 已关闭", L"Target Window Audio Only: OFF"));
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

        case DropdownType::RecordWindowPicker:
        case DropdownType::RecordMonitorPicker:
        case DropdownType::RecordScopePicker: {
            if (id == 1) {
                state.recordSetup.scopeMode = RecordScopeMode::Region;
                state.recordSetup.lockTargetWindow = false;
                state.recordSetup.targetWindowHwnd = nullptr;
                state.recordSetup.targetWindowTitle.clear();
                state.recordSetup.requestReselectRegion = true;
                state.loupeToastMessage = tools3000::core::trWCstrFor(
                    isZh, L"请拖拽重新框选录制区域", L"Drag to select a new recording region");
            } else if (id == 2) {
                state.recordSetup.scopeMode = RecordScopeMode::Region;
                state.recordSetup.lockTargetWindow = false;
                state.loupeToastMessage = tools3000::core::trWCstrFor(
                    isZh, L"已切换为区域录制", L"Switched to Region Capture");
            } else if (id == 3) {
                if (state.recordSetup.targetWindowHwnd && IsWindow(state.recordSetup.targetWindowHwnd) &&
                    isWgcWindowCaptureSupported()) {
                    state.recordSetup.lockTargetWindow = true;
                    state.recordSetup.scopeMode = RecordScopeMode::Window;
                    state.loupeToastMessage = tools3000::core::trWCstrFor(
                        isZh, L"独立窗口录制 (WGC): 已开启", L"Window Capture (WGC): ON");
                }
            } else if (id == 999) {
                state.recordSetup.scopeMode = RecordScopeMode::Window;
                state.loupeToastMessage = tools3000::core::trWCstrFor(
                    isZh, L"请直接单击屏幕上的目标窗口", L"Click any window directly on screen");
            } else if (id >= 1000 && id < 2000) {
                const size_t idx = static_cast<size_t>(id - 1000);
                if (idx < state.recordSetup.cachedWindows.size()) {
                    applyRecordWindowCandidate(state, state.recordSetup.cachedWindows[idx], isZh);
                }
            } else if (id >= 2000 && id <= 2099) {
                applyRecordMonitorSelection(state, id, isZh);
            }
            state.toolbarLayoutValid = false;
            break;
        }

        case DropdownType::ShapeMode: {
            const MarkupTool prevTool = state.currentTool;
            const MarkupTool nextTool = (id == 1) ? MarkupTool::Spotlight : MarkupTool::Rectangle;
            state.switchToolFamily(prevTool, nextTool);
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
            if (id == kNumberFormatHideLabelMenuId) {
                const bool hasActiveNumber = (state.activeElement && state.activeElement->tool == MarkupTool::Number);
                const bool curHide = hasActiveNumber
                    ? state.activeElement->hideNumberLabel
                    : state.currentNumberHideLabel;
                const bool nextHide = !curHide;
                if (hasActiveNumber && state.activeElement->hideNumberLabel != nextHide) {
                    state.markup.pushUndoSnapshot();
                    state.activeElement->hideNumberLabel = nextHide;
                }
                state.currentNumberHideLabel = nextHide;
                saveUserMarkupPreferences(state);
                state.loupeToastMessage = nextHide
                    ? tools3000::core::trWCstrFor(isZh, L"序号样式: 仅显示徽章圆点（隐藏序号）", L"Number Badge: Dot Only (Numbers Hidden)")
                    : tools3000::core::trWCstrFor(isZh, L"序号样式: 已恢复显示序号", L"Number Badge: Show Numbers");
                break;
            }
            const int clamped = std::clamp(id, 0, static_cast<int>(NumberFormat::COUNT) - 1);
            const NumberFormat fmt = static_cast<NumberFormat>(clamped);
            state.currentNumberFormat = fmt;
            state.currentNumberHideLabel = false;
            // 切换序号制式用于开启/续接对应制式的独立编号序列，自动解除上一枚落笔序号的激活态，防止误篡改已标好的旧序号
            if (state.activeElement && state.activeElement->tool == MarkupTool::Number) {
                state.activeElement->isActive = false;
                state.activeElement = nullptr;
            }
            saveUserMarkupPreferences(state);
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
            saveUserMarkupPreferences(state);
            static const wchar_t* stNamesZh[] = { L"双切线", L"折线", L"虚线", L"单线" };
            static const wchar_t* stNamesEn[] = { L"Tangent", L"Elbow", L"Dashed", L"Single" };
            state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"连线样式: ", L"Line Style: ")) + std::wstring(tools3000::core::trWCstrFor(isZh, stNamesZh[clamped], stNamesEn[clamped]));
            break;
        }

        case DropdownType::TextFontFamily: {
            if (id == -100) {
                // 首次点击「更多系统字体...」：懒枚举系统字体并就地刷新展开列表，不关闭菜单
                state.textFontMenuExpanded = true;
                populateTextFontDropdownItems(state, isZh);
                state.dropdownMenu.hoveredIndex = -1;
                state.toolbarLayoutValid = false;
                state.loupeToastUntil = 0;
                return;
            }
            std::wstring chosenFamilyW;
            std::wstring displayLabel;
            const auto& curated = MarkupFontCatalog::curatedFonts();
            if (id >= 0 && static_cast<size_t>(id) < curated.size()) {
                chosenFamilyW = curated[static_cast<size_t>(id)].familyName;
                displayLabel = isZh ? curated[static_cast<size_t>(id)].displayLabelZh
                                    : curated[static_cast<size_t>(id)].displayLabelEn;
            } else if (id >= 1000) {
                const auto& extras = MarkupFontCatalog::extraSystemFonts();
                const size_t idx = static_cast<size_t>(id - 1000);
                if (idx < extras.size()) {
                    chosenFamilyW = extras[idx];
                    displayLabel = extras[idx];
                }
            }
            const std::string chosenUtf8 = wideToUtf8Str(chosenFamilyW);
            state.currentTextFontFamily = chosenUtf8;
            saveUserMarkupPreferences(state);
            if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
                state.markup.pushUndoSnapshot();
                state.activeElement->fontFamily = chosenUtf8;
                state.activeElement->textRenderSize = cv::Size(0, 0);
            }
            state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"文字字体: ", L"Text Font: ")) +
                (displayLabel.empty() ? std::wstring(tools3000::core::trWCstrFor(isZh, L"默认", L"Default")) : displayLabel);
            break;
        }

        case DropdownType::TextStylePanel: {
            auto applyToActiveText = [&](auto&& fn) {
                if (state.activeElement && state.activeElement->tool == MarkupTool::Text) {
                    state.markup.pushUndoSnapshot();
                    fn(*state.activeElement);
                    state.activeElement->textRenderSize = cv::Size(0, 0);
                }
            };
            bool keepMenuOpen = true;

            if (id >= 10 && id <= 15) {
                // 1 秒一键预设（选完即收起面板，爽快利落）
                keepMenuOpen = false;
                if (id == 10) {
                    // 纯净文字：无框无填充无描边
                    state.currentTextOutline = false;
                    state.currentTextBoxBorder = false;
                    state.currentTextBoxFill = false;
                    state.currentFillMode = false;
                    state.currentTextShadow = false;
                    state.currentTextColorTarget = TextColorTarget::Text;
                    applyToActiveText([&](MarkupElement& el) {
                        el.textOutline = false;
                        el.textBoxBorder = false;
                        el.textBoxFill = false;
                        el.fill = false;
                        el.textShadow = false;
                    });
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已应用预设: 纯净文字", L"Preset: Clean Text");
                } else if (id == 11) {
                    // 白字黑描边：经典高反差字幕
                    state.currentColor = MarkupColor::White();
                    state.currentTextOutline = true;
                    state.currentTextOutlineColor = MarkupColor{15, 23, 42, 255};
                    state.currentTextBoxBorder = false;
                    state.currentTextBoxFill = false;
                    state.currentFillMode = false;
                    state.currentTextShadow = true;
                    state.currentTextColorTarget = TextColorTarget::Text;
                    applyToActiveText([&](MarkupElement& el) {
                        el.color = state.currentColor;
                        el.textOutline = true;
                        el.textOutlineColor = state.currentTextOutlineColor;
                        el.hasCustomOutline = true;
                        el.textBoxBorder = false;
                        el.textBoxFill = false;
                        el.fill = false;
                        el.textShadow = true;
                    });
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已应用预设: 白字黑描边", L"Preset: White + Dark Outline");
                } else if (id == 12) {
                    // 红框白底黑字：公文/重点批注卡片
                    state.currentColor = MarkupColor::Black();
                    state.currentTextOutline = false;
                    state.currentTextBoxBorder = true;
                    state.currentTextBoxBorderColor = MarkupColor::Red();
                    state.currentTextBoxBorderWidth = 2.0f;
                    state.currentTextBoxBorderStyle = LineStyle::Solid;
                    state.currentTextBoxCornerRadius = 6.0f;
                    state.currentTextBoxFill = true;
                    state.currentTextBoxFillColor = MarkupColor::White();
                    state.currentFillMode = false;
                    state.currentTextShadow = true;
                    state.currentTextColorTarget = TextColorTarget::Text;
                    applyToActiveText([&](MarkupElement& el) {
                        el.color = state.currentColor;
                        el.textOutline = false;
                        el.textBoxBorder = true;
                        el.textBoxBorderColor = state.currentTextBoxBorderColor;
                        el.textBoxBorderWidth = state.currentTextBoxBorderWidth;
                        el.textBoxBorderStyle = state.currentTextBoxBorderStyle;
                        el.textBoxCornerRadius = state.currentTextBoxCornerRadius;
                        el.textBoxFill = true;
                        el.textBoxFillColor = state.currentTextBoxFillColor;
                        el.fill = false;
                        el.textShadow = true;
                    });
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已应用预设: 红框白底黑字", L"Preset: Red Frame · White Fill");
                } else if (id == 13) {
                    // 黄底黑字便签
                    state.currentColor = MarkupColor::Black();
                    state.currentTextOutline = false;
                    state.currentTextBoxBorder = true;
                    state.currentTextBoxBorderColor = MarkupColor{217, 119, 6, 255};
                    state.currentTextBoxBorderWidth = 1.5f;
                    state.currentTextBoxBorderStyle = LineStyle::Solid;
                    state.currentTextBoxCornerRadius = 8.0f;
                    state.currentTextBoxFill = true;
                    state.currentTextBoxFillColor = MarkupColor{254, 243, 199, 245};
                    state.currentFillMode = false;
                    state.currentTextShadow = true;
                    state.currentTextColorTarget = TextColorTarget::Text;
                    applyToActiveText([&](MarkupElement& el) {
                        el.color = state.currentColor;
                        el.textOutline = false;
                        el.textBoxBorder = true;
                        el.textBoxBorderColor = state.currentTextBoxBorderColor;
                        el.textBoxBorderWidth = state.currentTextBoxBorderWidth;
                        el.textBoxBorderStyle = state.currentTextBoxBorderStyle;
                        el.textBoxCornerRadius = state.currentTextBoxCornerRadius;
                        el.textBoxFill = true;
                        el.textBoxFillColor = state.currentTextBoxFillColor;
                        el.fill = false;
                        el.textShadow = true;
                    });
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已应用预设: 黄底黑字便签", L"Preset: Yellow Sticky Note");
                } else if (id == 14) {
                    // 拱形艺术字（隐藏底线 + 粗绿/白描边 + 投影，1:1 呼应图一顶部）
                    state.currentCurvedTextShowPath = false;
                    state.currentTextOutline = true;
                    state.currentTextOutlineColor = MarkupColor::White();
                    state.currentTextShadow = true;
                    state.currentTextAlign = TextAlign::Center;
                    applyToActiveText([&](MarkupElement& el) {
                        el.curvedTextShowPath = false;
                        el.textOutline = true;
                        el.textOutlineColor = MarkupColor::White();
                        el.hasCustomOutline = true;
                        el.textShadow = true;
                        el.textAlign = TextAlign::Center;
                    });
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已应用预设: 拱形艺术字", L"Preset: Arched Art Text");
                } else if (id == 15) {
                    // 曲线标注字（显示红点划线 + 两端实心圆点 + 深色字白描边，1:1 呼应图一底部）
                    state.currentColor = MarkupColor{45, 55, 72, 255};
                    state.currentTextOutline = true;
                    state.currentTextOutlineColor = MarkupColor::White();
                    state.currentTextBoxBorder = true;
                    state.currentTextBoxBorderColor = MarkupColor::Red();
                    state.currentCurvedTextShowPath = true;
                    state.currentCurvedTextShowEndDots = true;
                    state.currentCurvedTextPathStyle = LineStyle::DashDot;
                    state.currentTextShadow = true;
                    state.currentTextAlign = TextAlign::Center;
                    applyToActiveText([&](MarkupElement& el) {
                        el.color = state.currentColor;
                        el.textOutline = true;
                        el.textOutlineColor = MarkupColor::White();
                        el.hasCustomOutline = true;
                        el.textBoxBorder = true;
                        el.textBoxBorderColor = MarkupColor::Red();
                        el.curvedTextShowPath = true;
                        el.curvedTextShowEndDots = true;
                        el.curvedTextPathStyle = LineStyle::DashDot;
                        el.textShadow = true;
                        el.textAlign = TextAlign::Center;
                    });
                    state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已应用预设: 曲线标注字", L"Preset: Curved Line Label");
                }
            } else if (id == 20) {
                state.currentTextBold = !state.currentTextBold;
                applyToActiveText([&](MarkupElement& el) { el.fontBold = state.currentTextBold; });
                state.loupeToastMessage = state.currentTextBold
                    ? tools3000::core::trWCstrFor(isZh, L"文字粗体: 开", L"Text Bold: ON")
                    : tools3000::core::trWCstrFor(isZh, L"文字粗体: 关", L"Text Bold: OFF");
            } else if (id == 21) {
                state.currentTextItalic = !state.currentTextItalic;
                applyToActiveText([&](MarkupElement& el) { el.fontItalic = state.currentTextItalic; });
                state.loupeToastMessage = state.currentTextItalic
                    ? tools3000::core::trWCstrFor(isZh, L"文字斜体: 开", L"Text Italic: ON")
                    : tools3000::core::trWCstrFor(isZh, L"文字斜体: 关", L"Text Italic: OFF");
            } else if (id == 22) {
                state.currentTextUnderline = !state.currentTextUnderline;
                applyToActiveText([&](MarkupElement& el) { el.fontUnderline = state.currentTextUnderline; });
                state.loupeToastMessage = state.currentTextUnderline
                    ? tools3000::core::trWCstrFor(isZh, L"文字下划线: 开", L"Text Underline: ON")
                    : tools3000::core::trWCstrFor(isZh, L"文字下划线: 关", L"Text Underline: OFF");
            } else if (id == 23) {
                state.currentTextShadow = !state.currentTextShadow;
                applyToActiveText([&](MarkupElement& el) { el.textShadow = state.currentTextShadow; });
                state.loupeToastMessage = state.currentTextShadow
                    ? tools3000::core::trWCstrFor(isZh, L"柔和微投影: 开", L"Soft Shadow: ON")
                    : tools3000::core::trWCstrFor(isZh, L"柔和微投影: 关", L"Soft Shadow: OFF");
            } else if (id >= 300 && id <= 302) {
                state.currentTextAlign = static_cast<TextAlign>(id - 300);
                applyToActiveText([&](MarkupElement& el) { el.textAlign = state.currentTextAlign; });
                static const wchar_t* alZh[] = { L"左对齐", L"居中对齐", L"右对齐" };
                static const wchar_t* alEn[] = { L"Left", L"Center", L"Right" };
                state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"水平对齐: ", L"Alignment: ")) +
                    std::wstring(tools3000::core::trWCstrFor(isZh, alZh[id - 300], alEn[id - 300]));
            } else if (id == 400 || id == 404 || id == 408 || id == 412) {
                const float rVal = static_cast<float>(id - 400);
                state.currentTextBoxCornerRadius = rVal;
                applyToActiveText([&](MarkupElement& el) { el.textBoxCornerRadius = rVal; });
                state.loupeToastMessage = tools3000::core::trFmtW(L"外框圆角: {0} px", L"Box Radius: {0} px", {std::to_wstring(id - 400)});
            } else if (id >= 500 && id <= 503) {
                const LineStyle st = static_cast<LineStyle>(id - 500);
                state.currentTextBoxBorderStyle = st;
                state.currentTextBoxBorder = true;
                applyToActiveText([&](MarkupElement& el) {
                    el.textBoxBorder = true;
                    el.textBoxBorderStyle = st;
                });
                static const wchar_t* lsZh[] = { L"实线", L"虚线", L"点线", L"点划线" };
                static const wchar_t* lsEn[] = { L"Solid", L"Dashed", L"Dotted", L"Dash-Dot" };
                state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"外框线型: ", L"Border Style: ")) +
                    std::wstring(tools3000::core::trWCstrFor(isZh, lsZh[id - 500], lsEn[id - 500]));
            } else if (id == 601 || id == 602 || id == 603 || id == 605) {
                const float bw = static_cast<float>(id - 600);
                state.currentTextBoxBorderWidth = bw;
                state.currentTextBoxBorder = true;
                applyToActiveText([&](MarkupElement& el) {
                    el.textBoxBorder = true;
                    el.textBoxBorderWidth = bw;
                });
                state.loupeToastMessage = tools3000::core::trFmtW(L"外框粗细: {0} px", L"Border Width: {0} px", {std::to_wstring(id - 600)});
            } else if (id == 70) {
                state.currentCurvedTextShowPath = !state.currentCurvedTextShowPath;
                applyToActiveText([&](MarkupElement& el) { el.curvedTextShowPath = state.currentCurvedTextShowPath; });
                state.loupeToastMessage = state.currentCurvedTextShowPath
                    ? tools3000::core::trWCstrFor(isZh, L"曲线底线: 显示", L"Curve Line: Shown")
                    : tools3000::core::trWCstrFor(isZh, L"曲线底线: 隐藏 (拱形艺术字)", L"Curve Line: Hidden (Arched Art)");
            } else if (id == 71) {
                state.currentCurvedTextShowEndDots = !state.currentCurvedTextShowEndDots;
                applyToActiveText([&](MarkupElement& el) { el.curvedTextShowEndDots = state.currentCurvedTextShowEndDots; });
                state.loupeToastMessage = state.currentCurvedTextShowEndDots
                    ? tools3000::core::trWCstrFor(isZh, L"曲线端点圆点: 开", L"Curve Endpoint Dots: ON")
                    : tools3000::core::trWCstrFor(isZh, L"曲线端点圆点: 关", L"Curve Endpoint Dots: OFF");
            } else if (id >= 901 && id <= 904) {
                const int ow = id - 900;
                state.currentOutlineWidth = ow;
                state.currentTextOutline = true;
                applyToActiveText([&](MarkupElement& el) {
                    el.textOutline = true;
                    el.hasCustomOutline = true;
                    el.outlineThickness = static_cast<float>(ow);
                });
                state.loupeToastMessage = tools3000::core::trFmtW(L"文字描边粗细: {0} px", L"Text Outline Width: {0} px", {std::to_wstring(ow)});
            } else if (id >= 800 && id <= 803) {
                const LineStyle st = static_cast<LineStyle>(id - 800);
                state.currentCurvedTextPathStyle = st;
                state.currentCurvedTextShowPath = true;
                applyToActiveText([&](MarkupElement& el) {
                    el.curvedTextShowPath = true;
                    el.curvedTextPathStyle = st;
                });
                static const wchar_t* csZh[] = { L"实线", L"虚线", L"点线", L"点划线" };
                static const wchar_t* csEn[] = { L"Solid", L"Dashed", L"Dotted", L"Dash-Dot" };
                state.loupeToastMessage = (tools3000::core::trWCstrFor(isZh, L"曲线线型: ", L"Curve Style: ")) +
                    std::wstring(tools3000::core::trWCstrFor(isZh, csZh[id - 800], csEn[id - 800]));
            }

            state.saveCurrentToToolFamily(MarkupTool::Text);
            // 单次原子合并落盘：完整记住 6 套预设的全部四通道颜色/对齐/圆角/曲线参数及全部样式开关
            saveUserMarkupPreferences(state);

            if (keepMenuOpen) {
                populateTextStylePanelItems(state, isZh);
                state.toolbarLayoutValid = false;
                return;
            }
            break;
        }

        case DropdownType::ArrowAppearancePanel: {
            auto applyToActiveArrow = [&](auto&& fn) {
                if (state.activeElement && state.activeElement->tool == MarkupTool::Arrow) {
                    state.markup.pushUndoSnapshot();
                    fn(*state.activeElement);
                }
            };
            if (id == 10) {
                const bool curShadow = (state.activeElement && state.activeElement->tool == MarkupTool::Arrow)
                    ? state.activeElement->textShadow
                    : state.currentArrowShadow;
                state.currentArrowShadow = !curShadow;
                applyToActiveArrow([&](MarkupElement& el) { el.textShadow = state.currentArrowShadow; });
                state.loupeToastMessage = state.currentArrowShadow
                    ? tools3000::core::trWCstrFor(isZh, L"箭头柔和投影: 已开启", L"Arrow Drop Shadow: ON")
                    : tools3000::core::trWCstrFor(isZh, L"箭头柔和投影: 已关闭", L"Arrow Drop Shadow: OFF");
            } else if (id == 11) {
                const bool curOn = (state.activeElement && state.activeElement->tool == MarkupTool::Arrow)
                    ? (state.activeElement->hasCustomOutline && state.activeElement->outlineThickness > 0.05f)
                    : (state.currentArrowOutlineWidth > 0);
                state.currentArrowOutlineWidth = curOn ? 0 : 2;
                applyToActiveArrow([&](MarkupElement& el) {
                    el.hasCustomOutline = (state.currentArrowOutlineWidth > 0);
                    el.outlineThickness = static_cast<float>(state.currentArrowOutlineWidth);
                    el.textOutlineColor = state.currentArrowOutlineColor;
                });
                state.loupeToastMessage = (state.currentArrowOutlineWidth > 0)
                    ? tools3000::core::trWCstrFor(isZh, L"箭头外描边: 已开启", L"Arrow Outline: ON")
                    : tools3000::core::trWCstrFor(isZh, L"箭头描边已关闭", L"Arrow Outline OFF");
            } else if (id >= 201 && id <= 204) {
                const int w = id - 200;
                state.currentArrowOutlineWidth = w;
                applyToActiveArrow([&](MarkupElement& el) {
                    el.hasCustomOutline = true;
                    el.outlineThickness = static_cast<float>(w);
                    el.textOutlineColor = state.currentArrowOutlineColor;
                });
                state.loupeToastMessage = tools3000::core::trFmtW(L"箭头描边粗细: {0} px", L"Arrow Outline Width: {0} px", {std::to_wstring(w)});
            } else if (id >= 300 && id <= 306) {
                static const std::array<MarkupColor, 7> presetCols{{
                    MarkupColor::White(), MarkupColor::Black(), MarkupColor::Red(),
                    MarkupColor::Orange(), MarkupColor::Yellow(), MarkupColor::Green(), MarkupColor::Blue()
                }};
                state.currentArrowOutlineColor = presetCols[static_cast<size_t>(id - 300)];
                if (state.currentArrowOutlineWidth <= 0) {
                    state.currentArrowOutlineWidth = 2;
                }
                applyToActiveArrow([&](MarkupElement& el) {
                    el.hasCustomOutline = true;
                    el.outlineThickness = static_cast<float>(state.currentArrowOutlineWidth);
                    el.textOutlineColor = state.currentArrowOutlineColor;
                });
                state.loupeToastMessage = tools3000::core::trWCstrFor(isZh, L"已更新箭头描边颜色", L"Arrow outline color updated");
            }
            saveUserMarkupPreferences(state);
            populateArrowAppearancePanelItems(state, isZh);
            state.toolbarLayoutValid = false;
            return;
        }

        default:
            break;
    }

    state.dropdownMenu.type = DropdownType::None;
    state.dropdownMenu.items.clear();
    state.dropdownMenu.scrollOffset = 0;
    state.dropdownMenu.visibleItemCount = 0;
    state.dropdownMenu.hasEmbeddedSlider = false;
    state.dropdownMenu.sliderSectionRect = {};
    state.dropdownMenu.sliderTrackRect = {};
    state.dropdownMenu.isDraggingSlider = false;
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
    } else if (state.dropdownMenu.type == DropdownType::BeautyShellPadding && !state.dropdownMenu.isDraggingSlider) {
        if (hoverIndex >= 0 && hoverIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            const int previewPad = state.dropdownMenu.items[hoverIndex].id;
            state.beautyShell.padding = previewPad;
            if (previewPad >= kBeautyPaddingSliderMin) {
                state.dropdownMenu.sliderValue = std::clamp(previewPad, kBeautyPaddingSliderMin, kBeautyPaddingSliderMax);
            }
        } else {
            state.beautyShell.padding = state.dropdownMenu.originalPadding;
            if (state.dropdownMenu.originalPadding >= kBeautyPaddingSliderMin) {
                state.dropdownMenu.sliderValue = std::clamp(
                    state.dropdownMenu.originalPadding, kBeautyPaddingSliderMin, kBeautyPaddingSliderMax);
            }
        }
    } else if (state.dropdownMenu.type == DropdownType::BeautyShellTornEdges) {
        if (hoverIndex >= 0 && hoverIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            const int hid = state.dropdownMenu.items[hoverIndex].id;
            if (hid >= 100 && hid <= 100 + static_cast<int>(kBeautyTornAll)) {
                state.beautyShell.tornEdgesMask = normalizeBeautyTornEdgesMask(static_cast<uint8_t>(hid - 100));
            } else {
                state.beautyShell.tornEdgesMask = state.dropdownMenu.originalTornEdgesMask;
            }
        } else {
            state.beautyShell.tornEdgesMask = state.dropdownMenu.originalTornEdgesMask;
        }
    } else if (state.dropdownMenu.type == DropdownType::BeautyShellMinimalStyle) {
        if (hoverIndex >= 0 && hoverIndex < static_cast<int>(state.dropdownMenu.items.size())) {
            const int mode = state.dropdownMenu.items[hoverIndex].id;
            state.beautyShell.minimalFrameBorder = (mode & 1) != 0;
            state.beautyShell.minimalFrameShowShadow = (mode & 2) != 0;
        } else {
            state.beautyShell.minimalFrameBorder = state.dropdownMenu.originalMinimalBorder;
            state.beautyShell.minimalFrameShowShadow = state.dropdownMenu.originalMinimalShadow;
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
        } else if (state.dropdownMenu.type == DropdownType::BeautyShellPadding) {
            state.beautyShell.padding = state.dropdownMenu.originalPadding;
        } else if (state.dropdownMenu.type == DropdownType::BeautyShellTornEdges) {
            state.beautyShell.tornEdgesMask = state.dropdownMenu.originalTornEdgesMask;
        } else if (state.dropdownMenu.type == DropdownType::BeautyShellMinimalStyle) {
            state.beautyShell.minimalFrameBorder = state.dropdownMenu.originalMinimalBorder;
            state.beautyShell.minimalFrameShowShadow = state.dropdownMenu.originalMinimalShadow;
        }
    }
    state.dropdownMenu.type = DropdownType::None;
    state.dropdownMenu.items.clear();
    state.dropdownMenu.hoveredIndex = -1;
    state.dropdownMenu.activeParentIndex = -1;
    state.dropdownMenu.hoveredChildIndex = -1;
    state.dropdownMenu.childMenuRect = {};
    state.dropdownMenu.scrollOffset = 0;
    state.dropdownMenu.visibleItemCount = 0;
    state.dropdownMenu.hasEmbeddedSlider = false;
    state.dropdownMenu.sliderSectionRect = {};
    state.dropdownMenu.sliderTrackRect = {};
    state.dropdownMenu.isDraggingSlider = false;
    state.toolbarLayoutValid = false;
}

bool hasAnyCapturePopupOpen(const CaptureState& state) noexcept {
    return state.toolbarCustomizer.visible ||
           state.dropdownMenu.type != DropdownType::None ||
           state.stylePopover.type != StylePopoverType::None ||
           state.sliderPopup.type != SliderPopupType::None ||
           state.openSubmenu != SubmenuType::None ||
           state.isSizeMenuOpen ||
           state.aspectRatioPopup.visible ||
           state.qrResultPopup.visible;
}

void closeAllCapturePopups(CaptureState& state, bool restoreDropdownPreview) {
    if (state.toolbarCustomizer.visible) {
        closeToolbarCustomizerPopover(state);
    }
    if (state.dropdownMenu.type != DropdownType::None) {
        closeDropdownMenu(state, restoreDropdownPreview);
    }
    if (state.stylePopover.type != StylePopoverType::None) {
        closeStylePopover(state);
    }
    state.sliderPopup.type = SliderPopupType::None;
    state.sliderPopup.isDragging = false;
    state.openSubmenu = SubmenuType::None;
    state.isSizeMenuOpen = false;
    state.aspectRatioPopup.reset();
    state.sizeInlineEdit.reset();
    state.qrResultPopup.reset();
    state.hoverMenu.active = false;
    state.hoverMenu.openedByHover = false;
    state.hoverMenu.pendingOpen = false;
    state.hoverMenu.pendingClose = false;
}

}  // namespace tools3000::capture
