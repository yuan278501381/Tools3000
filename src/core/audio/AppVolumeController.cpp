// ─────────────────────────────────────────────────────────────────────────────
// AppVolumeController.cpp — 前台应用独立音量与静音原生 WASAPI 控制引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/audio/AppVolumeController.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/WinUtils.h"

#include <audiopolicy.h>
#include <endpointvolume.h>
#include <mmdeviceapi.h>
#include <wrl/client.h>

#include <array>
#include <cwctype>
#include <unordered_set>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace tools3000::core {

namespace {

class ScopedMtaComInit final {
public:
    ScopedMtaComInit() noexcept {
        const HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (SUCCEEDED(hr)) {
            m_shouldUninit = true;
            m_ok = true;
        } else if (hr == RPC_E_CHANGED_MODE) {
            m_ok = true;
        }
    }
    ~ScopedMtaComInit() noexcept {
        if (m_shouldUninit) {
            CoUninitialize();
        }
    }
    bool ok() const noexcept { return m_ok; }

private:
    bool m_ok = false;
    bool m_shouldUninit = false;
};

bool isGenericHostProcessLower(std::wstring_view exeNameLower) noexcept {
    static constexpr std::array<std::wstring_view, 7> kGenericHosts = {
        L"svchost.exe",
        L"rundll32.exe",
        L"dllhost.exe",
        L"conhost.exe",
        L"applicationframehost.exe",
        L"taskhostw.exe",
        L"sihost.exe",
    };
    for (const auto host : kGenericHosts) {
        if (exeNameLower == host) {
            return true;
        }
    }
    return false;
}

bool isShellOrInternalSkipWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return true;
    }
    wchar_t cls[128]{};
    const int len = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    if (len <= 0) {
        return false;
    }
    const std::wstring_view clsView(cls, static_cast<size_t>(len));
    if (clsView == L"Shell_TrayWnd" ||
        clsView == L"Shell_SecondaryTrayWnd" ||
        clsView == L"Progman" ||
        clsView == L"WorkerW" ||
        clsView == L"NotifyIconOverflowWindow" ||
        clsView == L"TopLevelWindowForOverflowXamlIsland" ||
        clsView == L"Windows.UI.Core.CoreWindow") {
        // 注意：仅跳过桌面/任务栏；顶级 CoreWindow 若为 UWP 仍交由后续校验，但顶层壳类直接跳过
        if (clsView != L"Windows.UI.Core.CoreWindow") {
            return true;
        }
    }
    if (clsView.starts_with(L"Tools3000_")) {
        // 仅放行带音轨的独立录屏工作室窗口，其余透明/提示/截屏浮层自动穿透跳过
        if (clsView != L"Tools3000_StudioPreviewWindow") {
            return true;
        }
    }
    return false;
}

struct UwpChildSearchCtx {
    DWORD hostPid = 0;
    DWORD foundPid = 0;
};

BOOL CALLBACK enumUwpChildWindowProc(HWND child, LPARAM lParam) {
    auto* ctx = reinterpret_cast<UwpChildSearchCtx*>(lParam);
    if (!ctx) return FALSE;
    DWORD childPid = 0;
    GetWindowThreadProcessId(child, &childPid);
    if (childPid != 0 && childPid != ctx->hostPid) {
        wchar_t cls[64]{};
        const int len = GetClassNameW(child, cls, static_cast<int>(std::size(cls)));
        if (len > 0 && std::wstring_view(cls, static_cast<size_t>(len)) == L"Windows.UI.Core.CoreWindow") {
            ctx->foundPid = childPid;
            return FALSE;
        }
        if (ctx->foundPid == 0) {
            ctx->foundPid = childPid;
        }
    }
    return TRUE;
}

struct MatchedSession {
    ComPtr<ISimpleAudioVolume> volume;
    AudioSessionState state = AudioSessionStateInactive;
    float scalar = 1.0f;
    bool muted = false;
};

void collectMatchingSessionsOnDevice(
    IMMDevice* device,
    DWORD targetPid,
    std::wstring_view targetExePathLower,
    std::wstring_view targetExeNameLower,
    std::vector<MatchedSession>& outSessions) {
    if (!device) return;

    ComPtr<IAudioSessionManager2> sessionMgr;
    if (FAILED(device->Activate(
            __uuidof(IAudioSessionManager2),
            CLSCTX_ALL,
            nullptr,
            reinterpret_cast<void**>(sessionMgr.GetAddressOf()))) ||
        !sessionMgr) {
        return;
    }

    ComPtr<IAudioSessionEnumerator> enumerator;
    if (FAILED(sessionMgr->GetSessionEnumerator(enumerator.GetAddressOf())) || !enumerator) {
        return;
    }

    int count = 0;
    if (FAILED(enumerator->GetCount(&count)) || count <= 0) {
        return;
    }

    for (int i = 0; i < count; ++i) {
        ComPtr<IAudioSessionControl> ctrl;
        if (FAILED(enumerator->GetSession(i, ctrl.GetAddressOf())) || !ctrl) {
            continue;
        }
        ComPtr<IAudioSessionControl2> ctrl2;
        if (FAILED(ctrl.As(&ctrl2)) || !ctrl2) {
            continue;
        }
        if (ctrl2->IsSystemSoundsSession() == S_OK) {
            continue;
        }
        AudioSessionState state = AudioSessionStateInactive;
        (void)ctrl->GetState(&state);
        if (state == AudioSessionStateExpired) {
            continue;
        }

        DWORD sessionPid = 0;
        if (FAILED(ctrl2->GetProcessId(&sessionPid)) || sessionPid == 0) {
            continue;
        }

        bool matched = (sessionPid == targetPid);
        if (!matched) {
            std::wstring rawPath;
            HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, sessionPid);
            if (hProc) {
                wchar_t buf[1024]{};
                DWORD cap = static_cast<DWORD>(std::size(buf));
                if (QueryFullProcessImageNameW(hProc, 0, buf, &cap) && cap > 0) {
                    rawPath.assign(buf, cap);
                }
                CloseHandle(hProc);
            }
            const std::wstring sessionPathLower = AppVolumeController::normalizeExecutablePath(rawPath);
            const std::wstring sessionNameLower = AppVolumeController::extractExecutableNameLower(sessionPathLower);
            matched = AppVolumeController::matchesTargetAppProcess(
                targetPid,
                targetExePathLower,
                targetExeNameLower,
                sessionPid,
                sessionPathLower,
                sessionNameLower);
        }

        if (!matched) {
            continue;
        }

        ComPtr<ISimpleAudioVolume> simpleVol;
        if (FAILED(ctrl.As(&simpleVol)) || !simpleVol) {
            continue;
        }

        float scalar = 1.0f;
        BOOL muted = FALSE;
        (void)simpleVol->GetMasterVolume(&scalar);
        (void)simpleVol->GetMute(&muted);

        outSessions.push_back(MatchedSession{
            std::move(simpleVol),
            state,
            std::clamp(scalar, 0.0f, 1.0f),
            muted != FALSE
        });
    }
}

}  // namespace

AppVolumeController& AppVolumeController::instance() {
    static AppVolumeController inst;
    return inst;
}

AppVolumeController::~AppVolumeController() {
    shutdown();
}

int AppVolumeController::clampVolumePercent(int value) noexcept {
    return std::clamp(value, 0, 100);
}

int AppVolumeController::scalarToPercent(float scalar) noexcept {
    if (!std::isfinite(scalar)) {
        return 0;
    }
    const float clamped = std::clamp(scalar, 0.0f, 1.0f);
    return clampVolumePercent(static_cast<int>(std::lround(clamped * 100.0f)));
}

float AppVolumeController::percentToScalar(int percent) noexcept {
    return static_cast<float>(clampVolumePercent(percent)) / 100.0f;
}

void AppVolumeController::computeAdjustedState(
    int currentPercent,
    bool currentMuted,
    int deltaPercent,
    int& outPercent,
    bool& outMuted) noexcept {
    outPercent = clampVolumePercent(clampVolumePercent(currentPercent) + deltaPercent);
    // 现代桌面直觉：当前应用处于静音态时上调音量，自动解除静音并提升音量
    outMuted = (deltaPercent > 0) ? false : currentMuted;
}

std::wstring AppVolumeController::normalizeExecutablePath(std::wstring_view rawPath) {
    std::wstring out;
    out.reserve(rawPath.size());
    for (wchar_t ch : rawPath) {
        if (ch == L'/') ch = L'\\';
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

std::wstring AppVolumeController::extractExecutableNameLower(std::wstring_view normalizedPath) {
    if (normalizedPath.empty()) {
        return {};
    }
    const size_t pos = normalizedPath.find_last_of(L"\\/");
    const std::wstring_view tail = (pos == std::wstring_view::npos)
        ? normalizedPath
        : normalizedPath.substr(pos + 1);
    std::wstring out;
    out.reserve(tail.size());
    for (wchar_t ch : tail) {
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

bool AppVolumeController::matchesTargetAppProcess(
    DWORD targetPid,
    std::wstring_view targetExePathLower,
    std::wstring_view targetExeNameLower,
    DWORD sessionPid,
    std::wstring_view sessionExePathLower,
    std::wstring_view sessionExeNameLower) noexcept {
    if (targetPid == 0 || sessionPid == 0) {
        return false;
    }
    if (sessionPid == targetPid) {
        return true;
    }
    if (!targetExePathLower.empty() && !sessionExePathLower.empty()) {
        if (targetExePathLower == sessionExePathLower) {
            return !isGenericHostProcessLower(targetExeNameLower);
        }
        return false;
    }
    if (!targetExeNameLower.empty() && !sessionExeNameLower.empty() &&
        targetExeNameLower == sessionExeNameLower &&
        !isGenericHostProcessLower(targetExeNameLower)) {
        return true;
    }
    return false;
}

std::string AppVolumeController::formatFriendlyAppName(std::wstring_view exeNameOrPath) {
    const std::wstring lower = extractExecutableNameLower(exeNameOrPath);
    if (lower.empty()) {
        return UiI18n::trUtf8("当前应用", "Active App");
    }

    static constexpr std::array<std::pair<std::wstring_view, const char*>, 20> kPrettyNames = {{
        {L"chrome.exe", "Chrome"},
        {L"msedge.exe", "Edge"},
        {L"firefox.exe", "Firefox"},
        {L"brave.exe", "Brave"},
        {L"opera.exe", "Opera"},
        {L"vivaldi.exe", "Vivaldi"},
        {L"code.exe", "VS Code"},
        {L"spotify.exe", "Spotify"},
        {L"discord.exe", "Discord"},
        {L"vlc.exe", "VLC"},
        {L"potplayermini64.exe", "PotPlayer"},
        {L"potplayermini.exe", "PotPlayer"},
        {L"cloudmusic.exe", "CloudMusic"},
        {L"qqmusic.exe", "QQMusic"},
        {L"wechat.exe", "WeChat"},
        {L"weixin.exe", "WeChat"},
        {L"qq.exe", "QQ"},
        {L"telegram.exe", "Telegram"},
        {L"bilibili.exe", "Bilibili"},
        {L"obs64.exe", "OBS"},
    }};
    for (const auto& [key, label] : kPrettyNames) {
        if (lower == key) {
            return label;
        }
    }

    std::wstring stem = lower;
    if (stem.size() > 4 && stem.ends_with(L".exe")) {
        stem.resize(stem.size() - 4);
    }
    if (!stem.empty()) {
        stem[0] = static_cast<wchar_t>(std::towupper(stem[0]));
    }
    if (stem.size() > 24) {
        stem.resize(24);
    }
    return WinUtils::wstringToUtf8(stem);
}

std::string AppVolumeController::formatFeedbackText(const AppVolumeResult& result) {
    const std::string app = result.appName.empty()
        ? UiI18n::trUtf8("当前应用", "Active App")
        : result.appName;

    if (!result.foundSession) {
        return UiI18n::trFmtUtf8(
            "{0} · 当前无活跃音频",
            "{0} · No active audio",
            {app});
    }

    if (result.muted) {
        return UiI18n::trFmtUtf8(
            "{0} · 已静音",
            "{0} · Muted",
            {app});
    }

    const std::string pctStr = std::to_string(clampVolumePercent(result.volumePercent));
    if (result.wasToggleMute) {
        return UiI18n::trFmtUtf8(
            "{0} · 已取消静音 ({1}%)",
            "{0} · Unmuted ({1}%)",
            {app, pctStr});
    }
    return UiI18n::trFmtUtf8(
        "{0} · 音量 {1}%",
        "{0} · Volume {1}%",
        {app, pctStr});
}

HWND AppVolumeController::resolveEffectiveTargetWindow(HWND candidateHwnd) noexcept {
    auto normalizeRoot = [](HWND h) noexcept -> HWND {
        if (!h || !IsWindow(h)) return nullptr;
        HWND root = GetAncestor(h, GA_ROOT);
        return (root && IsWindow(root)) ? root : h;
    };

    HWND root = normalizeRoot(candidateHwnd);
    if (root && !isShellOrInternalSkipWindow(root)) {
        return root;
    }

    HWND fg = normalizeRoot(GetForegroundWindow());
    if (fg && !isShellOrInternalSkipWindow(fg)) {
        return fg;
    }

    // 兜底：若当前前景恰好是任务栏/浮层，沿 Z-order 向下取第一个可见应用窗口
    for (HWND cur = GetTopWindow(nullptr); cur != nullptr; cur = GetWindow(cur, GW_HWNDNEXT)) {
        if (!IsWindowVisible(cur) || IsIconic(cur)) {
            continue;
        }
        const LONG_PTR ex = GetWindowLongPtrW(cur, GWL_EXSTYLE);
        if ((ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) != 0) {
            continue;
        }
        if (!isShellOrInternalSkipWindow(cur)) {
            return cur;
        }
    }
    return nullptr;
}

DWORD AppVolumeController::resolveRealProcessId(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return 0;
    }
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0) {
        return 0;
    }

    const std::wstring imgPath = queryProcessImagePath(pid);
    const std::wstring nameLower = extractExecutableNameLower(normalizeExecutablePath(imgPath));
    if (nameLower == L"applicationframehost.exe") {
        UwpChildSearchCtx ctx{pid, 0};
        EnumChildWindows(hwnd, &enumUwpChildWindowProc, reinterpret_cast<LPARAM>(&ctx));
        if (ctx.foundPid != 0) {
            return ctx.foundPid;
        }
    }
    return pid;
}

std::wstring AppVolumeController::queryProcessImagePath(DWORD pid) {
    if (pid == 0) {
        return {};
    }
    HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProc) {
        return {};
    }
    wchar_t buf[1024]{};
    DWORD cap = static_cast<DWORD>(std::size(buf));
    std::wstring path;
    if (QueryFullProcessImageNameW(hProc, 0, buf, &cap) && cap > 0) {
        path.assign(buf, cap);
    }
    CloseHandle(hProc);
    return path;
}

AppVolumeResult AppVolumeController::executeSync(HWND targetHwnd, AppVolumeActionKind kind, int deltaPercent) {
    AppVolumeResult result{};
    result.wasToggleMute = (kind == AppVolumeActionKind::ToggleMute);

    HWND effectiveHwnd = resolveEffectiveTargetWindow(targetHwnd);
    if (!effectiveHwnd) {
        return result;
    }

    const DWORD targetPid = resolveRealProcessId(effectiveHwnd);
    if (targetPid == 0) {
        return result;
    }

    const std::wstring rawPath = queryProcessImagePath(targetPid);
    const std::wstring normPath = normalizeExecutablePath(rawPath);
    const std::wstring exeNameLower = extractExecutableNameLower(normPath);
    result.appName = formatFriendlyAppName(normPath);

    ScopedMtaComInit comInit;
    if (!comInit.ok()) {
        LOG_WARN("AppVolumeController: COM initialization failed");
        return result;
    }

    ComPtr<IMMDeviceEnumerator> enumerator;
    if (FAILED(CoCreateInstance(
            __uuidof(MMDeviceEnumerator),
            nullptr,
            CLSCTX_ALL,
            __uuidof(IMMDeviceEnumerator),
            reinterpret_cast<void**>(enumerator.GetAddressOf()))) ||
        !enumerator) {
        LOG_WARN("AppVolumeController: failed to create IMMDeviceEnumerator");
        return result;
    }

    std::vector<MatchedSession> sessions;
    std::unordered_set<std::wstring> visitedDeviceIds;

    auto scanDevice = [&](IMMDevice* dev) {
        if (!dev) return;
        LPWSTR rawId = nullptr;
        if (SUCCEEDED(dev->GetId(&rawId)) && rawId) {
            std::wstring id(rawId);
            CoTaskMemFree(rawId);
            if (!visitedDeviceIds.insert(id).second) {
                return;
            }
        }
        collectMatchingSessionsOnDevice(dev, targetPid, normPath, exeNameLower, sessions);
    };

    // 1. 优先扫描默认多媒体输出设备
    ComPtr<IMMDevice> defaultDev;
    if (SUCCEEDED(enumerator->GetDefaultAudioEndpoint(eRender, eMultimedia, defaultDev.GetAddressOf())) && defaultDev) {
        scanDevice(defaultDev.Get());
    }

    // 2. 扫描其余所有活跃输出端点（解决应用分流到耳机/副声卡的场景）
    ComPtr<IMMDeviceCollection> collection;
    if (SUCCEEDED(enumerator->EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE, collection.GetAddressOf())) && collection) {
        UINT devCount = 0;
        if (SUCCEEDED(collection->GetCount(&devCount))) {
            for (UINT i = 0; i < devCount; ++i) {
                ComPtr<IMMDevice> dev;
                if (SUCCEEDED(collection->Item(i, dev.GetAddressOf())) && dev) {
                    scanDevice(dev.Get());
                }
            }
        }
    }

    if (sessions.empty()) {
        LOG_DEBUG("AppVolumeController: no active audio session for target app (app={}, pid={})",
                  result.appName, targetPid);
        return result;
    }

    result.foundSession = true;
    result.matchedSessionCount = static_cast<int>(sessions.size());

    // 优先以正在发声 (Active) 的会话作为基准读数
    const MatchedSession* anchor = &sessions.front();
    for (const auto& s : sessions) {
        if (s.state == AudioSessionStateActive) {
            anchor = &s;
            break;
        }
    }

    const int currentPercent = scalarToPercent(anchor->scalar);
    bool anyUnmuted = false;
    for (const auto& s : sessions) {
        if (!s.muted) {
            anyUnmuted = true;
            break;
        }
    }

    int targetPercent = currentPercent;
    bool targetMuted = anchor->muted;

    if (kind == AppVolumeActionKind::ToggleMute) {
        targetMuted = anyUnmuted;  // 只要存在未静音会话则统一静音；若全静音则统一取消静音
    } else {
        computeAdjustedState(currentPercent, !anyUnmuted, deltaPercent, targetPercent, targetMuted);
    }

    const float targetScalar = percentToScalar(targetPercent);
    bool anyApplied = false;
    for (auto& s : sessions) {
        if (!s.volume) continue;
        if (kind == AppVolumeActionKind::ToggleMute) {
            if (SUCCEEDED(s.volume->SetMute(targetMuted ? TRUE : FALSE, nullptr))) {
                anyApplied = true;
            }
        } else {
            const HRESULT hrVol = s.volume->SetMasterVolume(targetScalar, nullptr);
            if (deltaPercent > 0 && s.muted) {
                (void)s.volume->SetMute(FALSE, nullptr);
            }
            if (SUCCEEDED(hrVol)) {
                anyApplied = true;
            }
        }
    }

    result.succeeded = anyApplied;
    result.volumePercent = targetPercent;
    result.muted = targetMuted;
    LOG_DEBUG("AppVolumeController: adjusted target app volume (app={}, sessions={}, vol={}%, muted={})",
              result.appName, result.matchedSessionCount, result.volumePercent, result.muted);
    return result;
}

void AppVolumeController::ensureWorkerStartedLocked() {
    if (!m_worker.joinable()) {
        m_worker = std::jthread([this](std::stop_token st) {
            workerLoop(st);
        });
    }
}

void AppVolumeController::adjustVolumeAsync(HWND targetHwnd, int deltaPercent, FeedbackCallback onDone) {
    if (deltaPercent == 0) {
        return;
    }
    HWND resolved = resolveEffectiveTargetWindow(targetHwnd);
    {
        std::lock_guard lock(m_mutex);
        ensureWorkerStartedLocked();
        // 高频滚轮合并：同一目标窗口的连续音量增量就地累加，杜绝积压延迟
        if (!m_queue.empty() &&
            m_queue.back().kind == AppVolumeActionKind::AdjustDelta &&
            m_queue.back().targetHwnd == resolved) {
            m_queue.back().deltaPercent = std::clamp(m_queue.back().deltaPercent + deltaPercent, -100, 100);
            if (onDone) {
                m_queue.back().callback = std::move(onDone);
            }
        } else {
            m_queue.push_back(PendingTask{resolved, AppVolumeActionKind::AdjustDelta, deltaPercent, std::move(onDone)});
        }
    }
    m_cv.notify_one();
}

void AppVolumeController::toggleMuteAsync(HWND targetHwnd, FeedbackCallback onDone) {
    HWND resolved = resolveEffectiveTargetWindow(targetHwnd);
    {
        std::lock_guard lock(m_mutex);
        ensureWorkerStartedLocked();
        m_queue.push_back(PendingTask{resolved, AppVolumeActionKind::ToggleMute, 0, std::move(onDone)});
    }
    m_cv.notify_one();
}

void AppVolumeController::workerLoop(std::stop_token stopToken) {
    ScopedMtaComInit comInit;
    while (!stopToken.stop_requested()) {
        PendingTask task{};
        {
            std::unique_lock lock(m_mutex);
            m_cv.wait(lock, stopToken, [this]() { return !m_queue.empty(); });
            if (stopToken.stop_requested()) {
                break;
            }
            task = std::move(m_queue.front());
            m_queue.pop_front();
        }

        try {
            const AppVolumeResult res = executeSync(task.targetHwnd, task.kind, task.deltaPercent);
            if (task.callback) {
                task.callback(res);
            }
        } catch (const std::exception& e) {
            LOG_ERROR("AppVolumeController: async audio task exception: {}", e.what());
        } catch (...) {
            LOG_ERROR("AppVolumeController: unknown async audio task exception");
        }
    }
}

void AppVolumeController::shutdown() {
    std::jthread workerToJoin;
    {
        std::lock_guard lock(m_mutex);
        m_queue.clear();
        if (m_worker.joinable()) {
            m_worker.request_stop();
            workerToJoin = std::move(m_worker);
        }
    }
    m_cv.notify_all();
    if (workerToJoin.joinable()) {
        joinWorkerWhilePumpingSentMessages(workerToJoin, 3000);
    }
}

}  // namespace tools3000::core
