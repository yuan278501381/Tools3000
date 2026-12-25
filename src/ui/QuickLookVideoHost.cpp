#include "ui/QuickLookVideoHost.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <mfplay.h>
#include <evr.h>
#include <propvarutil.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <fstream>

namespace tools3000::ui {

namespace {

constexpr wchar_t kVideoHostWndClass[] = L"Tools3000_QuickLookVideoHost";
constexpr uint64_t kVideoHostLaunchTimeoutMs = 5000;
constexpr UINT_PTR kVideoProgressTimerId = 0x5101;
constexpr UINT kVideoProgressTimerIntervalMs = 200;

using PfnMFPCreateMediaPlayer = HRESULT(STDAPICALLTYPE*)(
    LPCWSTR pwszURL,
    BOOL fStartPlayback,
    MFP_CREATION_OPTIONS creationOptions,
    IMFPMediaPlayerCallback* pCallback,
    HWND hWnd,
    IMFPMediaPlayer** ppMediaPlayer);

constexpr UINT WM_VIDEO_INTERNAL_MFP_EVENT = WM_APP + 95;

struct VideoHostWorkerState {
    HWND hostHwnd = nullptr;
    HWND notifyHwnd = nullptr;
    HWND ownerHwnd = nullptr;
    uint32_t sessionId = 0;
    IMFPMediaPlayer* player = nullptr;
    bool ready = false;
    bool failed = false;
    bool ended = false;
    bool autoPlay = true;
    bool playing = false;
    bool muted = false;
    uint32_t volumePct = 80;
    uint64_t durationMs = 0;
    uint64_t lastReportedPosMs = UINT64_MAX;
    bool lastReportedPlaying = false;
    bool lastReportedMuted = false;
    uint32_t lastReportedVolume = 999;

    void notifyStatus(int code) const {
        if (notifyHwnd && IsWindow(notifyHwnd)) {
            PostMessageW(notifyHwnd, WM_QL_VIDEO_HOST_STATUS,
                         static_cast<WPARAM>(sessionId), static_cast<LPARAM>(code));
        }
    }

    void notifyDuration(uint64_t durMs) const {
        if (notifyHwnd && IsWindow(notifyHwnd)) {
            PostMessageW(notifyHwnd, WM_QL_VIDEO_HOST_DURATION,
                         static_cast<WPARAM>(sessionId), static_cast<LPARAM>(durMs));
        }
    }

    void notifyDimensions(uint32_t w, uint32_t h) const {
        if (notifyHwnd && IsWindow(notifyHwnd) && w > 0 && h > 0) {
            PostMessageW(notifyHwnd, WM_QL_VIDEO_HOST_DIMENSIONS,
                         static_cast<WPARAM>(sessionId),
                         static_cast<LPARAM>(MAKELPARAM(
                             static_cast<uint16_t>((std::min<uint32_t>)(w, 65535u)),
                             static_cast<uint16_t>((std::min<uint32_t>)(h, 65535u)))));
        }
    }

    void queryAndReportProgress(bool force) {
        if (!player || !ready || !notifyHwnd || !IsWindow(notifyHwnd)) return;

        MFP_MEDIAPLAYER_STATE st = MFP_MEDIAPLAYER_STATE_EMPTY;
        if (SUCCEEDED(player->GetState(&st))) {
            playing = (st == MFP_MEDIAPLAYER_STATE_PLAYING);
        }

        uint64_t posMs = lastReportedPosMs == UINT64_MAX ? 0 : lastReportedPosMs;
        PROPVARIANT pv{};
        PropVariantInit(&pv);
        if (SUCCEEDED(player->GetPosition(GUID_NULL, &pv))) {
            if (pv.vt == VT_I8 && pv.hVal.QuadPart >= 0) {
                posMs = static_cast<uint64_t>(pv.hVal.QuadPart / 10000LL);
            } else if (pv.vt == VT_UI8) {
                posMs = static_cast<uint64_t>(pv.uhVal.QuadPart / 10000ULL);
            }
        }
        PropVariantClear(&pv);

        if (durationMs > 0 && posMs > durationMs) {
            posMs = durationMs;
        }

        if (force ||
            posMs != lastReportedPosMs ||
            playing != lastReportedPlaying ||
            muted != lastReportedMuted ||
            volumePct != lastReportedVolume) {
            lastReportedPosMs = posMs;
            lastReportedPlaying = playing;
            lastReportedMuted = muted;
            lastReportedVolume = volumePct;
            PostMessageW(
                notifyHwnd,
                WM_QL_VIDEO_HOST_PROGRESS,
                packVideoProgressWParam(sessionId, playing, muted, volumePct),
                static_cast<LPARAM>(posMs));
        }
    }

    void applyVolumeAndMute() {
        if (!player) return;
        const float vol = std::clamp(static_cast<float>(volumePct) / 100.0f, 0.0f, 1.0f);
        (void)player->SetVolume(vol);
        (void)player->SetMute(muted ? TRUE : FALSE);
    }

    void seekToMs(uint64_t targetMs) {
        if (!player || !ready) return;
        if (durationMs > 0 && targetMs > durationMs) {
            targetMs = durationMs;
        }
        PROPVARIANT pv{};
        PropVariantInit(&pv);
        pv.vt = VT_I8;
        pv.hVal.QuadPart = static_cast<LONGLONG>(targetMs) * 10000LL;
        if (SUCCEEDED(player->SetPosition(GUID_NULL, &pv))) {
            ended = false;
            lastReportedPosMs = targetMs;
            queryAndReportProgress(true);
        }
        PropVariantClear(&pv);
    }
};

// COM 回调对象：在 MFPlay 回调线程或主 STA 线程接收媒体事件，统一安全 PostMessage 到窗口线程处理
class VideoPlayerCallback final : public IMFPMediaPlayerCallback {
public:
    explicit VideoPlayerCallback(HWND hostHwnd) noexcept : m_hostHwnd(hostHwnd) {}

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IMFPMediaPlayerCallback)) {
            *ppv = static_cast<IMFPMediaPlayerCallback*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return static_cast<ULONG>(m_refCount.fetch_add(1, std::memory_order_relaxed) + 1);
    }

    STDMETHODIMP_(ULONG) Release() override {
        const long next = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (next == 0) {
            delete this;
            return 0;
        }
        return static_cast<ULONG>(next);
    }

    void STDMETHODCALLTYPE OnMediaPlayerEvent(MFP_EVENT_HEADER* pEventHeader) override {
        if (!pEventHeader || !m_hostHwnd || !IsWindow(m_hostHwnd)) return;
        PostMessageW(
            m_hostHwnd,
            WM_VIDEO_INTERNAL_MFP_EVENT,
            static_cast<WPARAM>(pEventHeader->eEventType),
            static_cast<LPARAM>(pEventHeader->hrEvent));
    }

private:
    std::atomic<long> m_refCount{1};
    HWND m_hostHwnd = nullptr;
};

void handleMfpEventOnUiThread(VideoHostWorkerState& state, MFP_EVENT_TYPE evType, HRESULT hrEvent) {
    if (!state.player) return;

    if (FAILED(hrEvent) || evType == MFP_EVENT_TYPE_ERROR) {
        if (!state.ready && !state.failed) {
            state.failed = true;
            state.notifyStatus(0);
            PostQuitMessage(1);
        }
        return;
    }

    switch (evType) {
        case MFP_EVENT_TYPE_MEDIAITEM_SET: {
            // 校验确实包含视频流（防止纯音频或无法解码黑屏误报 ready）
            IMFPMediaItem* item = nullptr;
            bool hasVideo = false;
            if (SUCCEEDED(state.player->GetMediaItem(&item)) && item) {
                BOOL hv = FALSE, sel = FALSE;
                if (SUCCEEDED(item->HasVideo(&hv, &sel)) && hv) {
                    hasVideo = true;
                }
                PROPVARIANT durPv{};
                PropVariantInit(&durPv);
                if (SUCCEEDED(item->GetDuration(GUID_NULL, &durPv))) {
                    if (durPv.vt == VT_I8 && durPv.hVal.QuadPart > 0) {
                        state.durationMs = static_cast<uint64_t>(durPv.hVal.QuadPart / 10000LL);
                    } else if (durPv.vt == VT_UI8 && durPv.uhVal.QuadPart > 0) {
                        state.durationMs = static_cast<uint64_t>(durPv.uhVal.QuadPart / 10000ULL);
                    }
                }
                PropVariantClear(&durPv);
                item->Release();
            }

            if (!hasVideo) {
                state.failed = true;
                state.notifyStatus(0);
                PostQuitMessage(2);
                return;
            }

            (void)state.player->SetAspectRatioMode(MFVideoARMode_PreservePicture);
            (void)state.player->SetBorderColor(RGB(10, 12, 16));
            state.applyVolumeAndMute();

            SIZE nativeSz{};
            SIZE arSz{};
            if (SUCCEEDED(state.player->GetNativeVideoSize(&nativeSz, &arSz))) {
                const uint32_t w = static_cast<uint32_t>((std::max<LONG>)(0, arSz.cx > 0 ? arSz.cx : nativeSz.cx));
                const uint32_t h = static_cast<uint32_t>((std::max<LONG>)(0, arSz.cy > 0 ? arSz.cy : nativeSz.cy));
                if (w > 0 && h > 0) {
                    state.notifyDimensions(w, h);
                }
            }
            if (state.durationMs > 0) {
                state.notifyDuration(state.durationMs);
            }

            state.ready = true;
            state.ended = false;
            if (state.autoPlay) {
                (void)state.player->Play();
                state.playing = true;
            } else {
                (void)state.player->Pause();
                state.playing = false;
            }
            (void)state.player->UpdateVideo();
            ShowWindow(state.hostHwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(state.hostHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            state.notifyStatus(1);
            state.queryAndReportProgress(true);
            SetTimer(state.hostHwnd, kVideoProgressTimerId, kVideoProgressTimerIntervalMs, nullptr);
            break;
        }
        case MFP_EVENT_TYPE_PLAY:
            state.ended = false;
            state.playing = true;
            state.queryAndReportProgress(true);
            break;
        case MFP_EVENT_TYPE_PAUSE:
        case MFP_EVENT_TYPE_STOP:
            state.playing = false;
            state.queryAndReportProgress(true);
            break;
        case MFP_EVENT_TYPE_POSITION_SET:
            state.queryAndReportProgress(true);
            break;
        case MFP_EVENT_TYPE_PLAYBACK_ENDED:
            state.playing = false;
            state.ended = true;
            state.notifyStatus(2);
            state.queryAndReportProgress(true);
            break;
        default:
            break;
    }
}

LRESULT CALLBACK videoHostWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* state = reinterpret_cast<VideoHostWorkerState*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            HDC hdc = BeginPaint(hwnd, &ps);
            if (state && state->player && state->ready) {
                (void)state->player->UpdateVideo();
            } else {
                HBRUSH br = CreateSolidBrush(RGB(10, 12, 16));
                if (br) {
                    FillRect(hdc, &ps.rcPaint, br);
                    DeleteObject(br);
                }
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_SIZE: {
            if (state && state->player) {
                (void)state->player->UpdateVideo();
            }
            return 0;
        }
        case WM_LBUTTONUP: {
            if (state && state->ready) {
                if (state->playing) {
                    (void)state->player->Pause();
                    state->playing = false;
                } else {
                    if (state->ended) {
                        state->seekToMs(0);
                    }
                    (void)state->player->Play();
                    state->playing = true;
                }
                state->queryAndReportProgress(true);
                if (state->notifyHwnd && IsWindow(state->notifyHwnd)) {
                    PostMessageW(state->notifyHwnd, WM_QL_VIDEO_HOST_CLICK,
                                 static_cast<WPARAM>(state->sessionId), 0);
                }
            }
            return 0;
        }
        case WM_TIMER: {
            if (wParam == kVideoProgressTimerId && state && state->ready) {
                state->queryAndReportProgress(false);
            }
            return 0;
        }
        case WM_VIDEO_INTERNAL_MFP_EVENT: {
            if (state) {
                handleMfpEventOnUiThread(
                    *state,
                    static_cast<MFP_EVENT_TYPE>(wParam),
                    static_cast<HRESULT>(lParam));
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_PLAY: {
            if (state && state->player && state->ready) {
                if (state->ended) {
                    state->seekToMs(0);
                }
                (void)state->player->Play();
                state->playing = true;
                state->queryAndReportProgress(true);
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_PAUSE: {
            if (state && state->player && state->ready) {
                (void)state->player->Pause();
                state->playing = false;
                state->queryAndReportProgress(true);
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_TOGGLE: {
            if (state && state->player && state->ready) {
                if (state->playing) {
                    (void)state->player->Pause();
                    state->playing = false;
                } else {
                    if (state->ended) {
                        state->seekToMs(0);
                    }
                    (void)state->player->Play();
                    state->playing = true;
                }
                state->queryAndReportProgress(true);
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_SEEK: {
            if (state && state->player && state->ready) {
                state->seekToMs(static_cast<uint64_t>(wParam));
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_VOLUME: {
            if (state) {
                state->volumePct = (std::min<uint32_t>)(100u, static_cast<uint32_t>(wParam));
                if (state->volumePct > 0 && state->muted) {
                    state->muted = false;
                }
                state->applyVolumeAndMute();
                state->queryAndReportProgress(true);
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_MUTE: {
            if (state) {
                state->muted = (wParam != 0);
                state->applyVolumeAndMute();
                state->queryAndReportProgress(true);
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_HIDE: {
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        case WM_QL_VIDEO_CTRL_SHOW: {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if (state && state->player) {
                (void)state->player->UpdateVideo();
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_UPDATE: {
            if (state && state->player) {
                (void)state->player->UpdateVideo();
            }
            return 0;
        }
        case WM_QL_VIDEO_CTRL_CLOSE:
        case WM_CLOSE: {
            DestroyWindow(hwnd);
            return 0;
        }
        case WM_DESTROY: {
            KillTimer(hwnd, kVideoProgressTimerId);
            if (state && state->player) {
                (void)state->player->Shutdown();
                state->player->Release();
                state->player = nullptr;
            }
            PostQuitMessage(0);
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace

bool isNativeVideoPlayableExtension(std::string_view lowerExtNoDot) noexcept {
    // Windows Media Foundation MFPlay 原生支持的主流容器；
    // mkv/webm 在 Win10/11 内置扩展下亦通常可用，失败会自动无缝退回 FFmpeg 5 帧视图。
    return lowerExtNoDot == "mp4" || lowerExtNoDot == "m4v" || lowerExtNoDot == "mov" ||
           lowerExtNoDot == "wmv" || lowerExtNoDot == "avi" || lowerExtNoDot == "asf" ||
           lowerExtNoDot == "3gp" || lowerExtNoDot == "mpg" || lowerExtNoDot == "mpeg" ||
           lowerExtNoDot == "mkv" || lowerExtNoDot == "webm" || lowerExtNoDot == "ts" ||
           lowerExtNoDot == "m2ts" || lowerExtNoDot == "mts";
}

int runQuickLookVideoPlayerWorker(const std::filesystem::path& jobJsonPath) {
    std::ifstream ifs(jobJsonPath, std::ios::binary);
    if (!ifs) return 2;
    const auto job = nlohmann::json::parse(ifs, nullptr, false);
    if (!job.is_object()) return 3;

    const DWORD parentPid = job.value("parentPid", static_cast<DWORD>(0));
    const auto notifyHwndVal = job.value("notifyHwnd", static_cast<uint64_t>(0));
    const auto ownerHwndVal = job.value("ownerHwnd", static_cast<uint64_t>(0));
    const uint32_t sessionId = job.value("sessionId", static_cast<uint32_t>(0));
    const std::wstring filePath = tools3000::core::WinUtils::utf8ToWstring(job.value("filePath", ""));
    const bool autoPlay = job.value("autoPlay", true);
    const uint32_t volumePct = (std::min<uint32_t>)(100u, job.value("volumePct", static_cast<uint32_t>(80)));
    const bool muted = job.value("muted", false);
    const int left = job.value("left", 100);
    const int top = job.value("top", 100);
    const int right = job.value("right", 800);
    const int bottom = job.value("bottom", 500);

    HWND notifyHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(notifyHwndVal));
    HWND ownerHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(ownerHwndVal));
    auto notifyFail = [&]() {
        if (notifyHwnd && IsWindow(notifyHwnd)) {
            PostMessageW(notifyHwnd, WM_QL_VIDEO_HOST_STATUS,
                         static_cast<WPARAM>(sessionId), 0);
        }
    };

    if (!notifyHwnd || !IsWindow(notifyHwnd) || filePath.empty()) {
        notifyFail();
        return 4;
    }

    // 动态加载 mfplay.dll，避免在精简版 Windows N 上引入静态链接依赖
    HMODULE hMfPlay = LoadLibraryExW(L"mfplay.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!hMfPlay) {
        hMfPlay = LoadLibraryW(L"mfplay.dll");
    }
    if (!hMfPlay) {
        notifyFail();
        return 5;
    }
    auto* pCreatePlayer = reinterpret_cast<PfnMFPCreateMediaPlayer>(
        GetProcAddress(hMfPlay, "MFPCreateMediaPlayer"));
    if (!pCreatePlayer) {
        FreeLibrary(hMfPlay);
        notifyFail();
        return 6;
    }

    HANDLE hParentProc = parentPid ? OpenProcess(SYNCHRONIZE, FALSE, parentPid) : nullptr;

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = videoHostWndProc;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.hCursor = LoadCursorW(nullptr, IDC_HAND);
    wc.lpszClassName = kVideoHostWndClass;
    RegisterClassExW(&wc);

    const int width = (std::max)(160, right - left);
    const int height = (std::max)(100, bottom - top);

    VideoHostWorkerState state{};
    state.notifyHwnd = notifyHwnd;
    state.ownerHwnd = ownerHwnd;
    state.sessionId = sessionId;
    state.autoPlay = autoPlay;
    state.volumePct = volumePct;
    state.muted = muted;

    HWND hostHwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        kVideoHostWndClass,
        L"",
        WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        left, top, width, height,
        nullptr,
        nullptr,
        wc.hInstance,
        nullptr);
    if (!hostHwnd) {
        if (hParentProc) CloseHandle(hParentProc);
        FreeLibrary(hMfPlay);
        notifyFail();
        return 7;
    }
    SetPropW(hostHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    state.hostHwnd = hostHwnd;
    SetWindowLongPtrW(hostHwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&state));

    PostMessageW(notifyHwnd, WM_QL_VIDEO_HOST_HWND,
                 static_cast<WPARAM>(sessionId), reinterpret_cast<LPARAM>(hostHwnd));

    auto* callback = new VideoPlayerCallback(hostHwnd);
    IMFPMediaPlayer* player = nullptr;
    const HRESULT hr = pCreatePlayer(
        filePath.c_str(),
        FALSE,
        MFP_OPTION_NONE,
        callback,
        hostHwnd,
        &player);
    callback->Release();

    if (FAILED(hr) || !player) {
        DestroyWindow(hostHwnd);
        if (hParentProc) CloseHandle(hParentProc);
        FreeLibrary(hMfPlay);
        notifyFail();
        return 8;
    }
    state.player = player;

    bool running = true;
    while (running) {
        const DWORD handleCount = hParentProc ? 1u : 0u;
        const DWORD waitRes = MsgWaitForMultipleObjects(
            handleCount,
            hParentProc ? &hParentProc : nullptr,
            FALSE,
            200,
            QS_ALLINPUT);
        if (hParentProc && waitRes == WAIT_OBJECT_0) {
            break;
        }
        if (!IsWindow(notifyHwnd)) {
            break;
        }
        if (ownerHwnd && !IsWindow(ownerHwnd)) {
            break;
        }
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) {
                running = false;
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    if (IsWindow(hostHwnd)) {
        DestroyWindow(hostHwnd);
    }
    if (state.player) {
        (void)state.player->Shutdown();
        state.player->Release();
        state.player = nullptr;
    }
    if (hParentProc) {
        CloseHandle(hParentProc);
    }
    FreeLibrary(hMfPlay);
    return state.failed ? 9 : 0;
}

QuickLookVideoHostClient::~QuickLookVideoHostClient() {
    stop();
}

void QuickLookVideoHostClient::cleanupJobFile() {
    if (!m_jobFilePath.empty()) {
        std::error_code ec;
        std::filesystem::remove(m_jobFilePath, ec);
        m_jobFilePath.clear();
    }
}

uint32_t QuickLookVideoHostClient::startPlayback(
    HWND notifyRelayHwnd,
    HWND ownerQuickLookHwnd,
    const std::wstring& filePath,
    const RECT& screenRect,
    bool autoPlay,
    uint32_t volumePct,
    bool muted) {
    stop();

    if (!notifyRelayHwnd || !IsWindow(notifyRelayHwnd) || filePath.empty()) {
        return 0;
    }
    const std::filesystem::path exePath = tools3000::core::WinUtils::getExePath();
    if (exePath.empty()) return 0;

    std::error_code ec;
    const std::filesystem::path tempDir = std::filesystem::temp_directory_path(ec) / L"Tools3000_VideoHost";
    std::filesystem::create_directories(tempDir, ec);

    const uint32_t sid = m_nextSessionId++;
    if (m_nextSessionId == 0) m_nextSessionId = 1;
    const std::wstring fname = L"vjob_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(sid) + L".json";
    const std::filesystem::path jobPath = tempDir / fname;

    const uint32_t clampedVol = (std::min<uint32_t>)(100u, volumePct);
    const nlohmann::json job = {
        {"parentPid", static_cast<uint32_t>(GetCurrentProcessId())},
        {"notifyHwnd", static_cast<uint64_t>(reinterpret_cast<uintptr_t>(notifyRelayHwnd))},
        {"ownerHwnd", static_cast<uint64_t>(reinterpret_cast<uintptr_t>(ownerQuickLookHwnd))},
        {"sessionId", sid},
        {"filePath", tools3000::core::WinUtils::wstringToUtf8(filePath)},
        {"autoPlay", autoPlay},
        {"volumePct", clampedVol},
        {"muted", muted},
        {"left", static_cast<int>(screenRect.left)},
        {"top", static_cast<int>(screenRect.top)},
        {"right", static_cast<int>(screenRect.right)},
        {"bottom", static_cast<int>(screenRect.bottom)}
    };
    if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), job.dump())) {
        return 0;
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};

    std::wstring cmdLine = L"\"" + exePath.wstring() + L"\" --worker=video-player --job=\"" + jobPath.wstring() + L"\"";
    if (!CreateProcessW(
            exePath.wstring().c_str(),
            cmdLine.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | NORMAL_PRIORITY_CLASS,
            nullptr,
            exePath.parent_path().wstring().c_str(),
            &si,
            &pi)) {
        std::filesystem::remove(jobPath, ec);
        LOG_WARN("QuickLookVideoHost: failed to spawn isolated video worker, err={}", GetLastError());
        return 0;
    }

    tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
    CloseHandle(pi.hThread);

    m_process = pi.hProcess;
    m_workerPid = pi.dwProcessId;
    m_workerHwnd = nullptr;
    m_launchTickMs = GetTickCount64();
    m_visible = true;
    m_lastScreenRect = screenRect;
    m_jobFilePath = jobPath;

    m_state = QuickLookVideoHostState{};
    m_state.sessionId = sid;
    m_state.active = true;
    m_state.volumePct = clampedVol;
    m_state.muted = muted;
    return sid;
}

void QuickLookVideoHostClient::syncScreenRect(const RECT& screenRect, bool visible) {
    m_lastScreenRect = screenRect;
    m_visible = visible;
    if (!m_process || !m_workerHwnd || !IsWindow(m_workerHwnd)) return;

    const int w = (std::max)(1, static_cast<int>(screenRect.right - screenRect.left));
    const int h = (std::max)(1, static_cast<int>(screenRect.bottom - screenRect.top));
    if (visible && m_state.ready) {
        SetWindowPos(m_workerHwnd, HWND_TOPMOST,
                     screenRect.left, screenRect.top, w, h,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS);
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_UPDATE, 0, 0);
    } else {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_HIDE, 0, 0);
    }
}

void QuickLookVideoHostClient::setVisible(bool visible) {
    m_visible = visible;
    if (!m_process || !m_workerHwnd || !IsWindow(m_workerHwnd)) return;
    if (visible && m_state.ready) {
        syncScreenRect(m_lastScreenRect, true);
    } else {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_HIDE, 0, 0);
    }
}

void QuickLookVideoHostClient::play() {
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_PLAY, 0, 0);
    }
}

void QuickLookVideoHostClient::pause() {
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_PAUSE, 0, 0);
    }
}

void QuickLookVideoHostClient::togglePlayPause() {
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_TOGGLE, 0, 0);
    }
}

void QuickLookVideoHostClient::seekMs(uint64_t targetMs) {
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        m_state.positionMs = targetMs;
        m_state.ended = false;
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_SEEK, static_cast<WPARAM>(targetMs), 0);
    }
}

void QuickLookVideoHostClient::setVolumePct(uint32_t volumePct) {
    const uint32_t clamped = (std::min<uint32_t>)(100u, volumePct);
    m_state.volumePct = clamped;
    if (clamped > 0) m_state.muted = false;
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_VOLUME, static_cast<WPARAM>(clamped), 0);
    }
}

void QuickLookVideoHostClient::setMuted(bool muted) {
    m_state.muted = muted;
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_MUTE, muted ? 1 : 0, 0);
    }
}

void QuickLookVideoHostClient::handleWorkerHwndMessage(uint32_t sessionId, HWND workerHwnd) {
    if (!m_process || sessionId != m_state.sessionId) return;
    m_workerHwnd = workerHwnd;
    if (m_state.ready) {
        syncScreenRect(m_lastScreenRect, m_visible);
    }
}

bool QuickLookVideoHostClient::handleWorkerStatusMessage(uint32_t sessionId, int statusCode, bool& outChanged) {
    outChanged = false;
    if (!m_process || sessionId != m_state.sessionId) {
        return false;
    }
    if (statusCode == 1) {
        m_state.ready = true;
        m_state.failed = false;
        m_state.ended = false;
        outChanged = true;
        if (m_visible && m_workerHwnd && IsWindow(m_workerHwnd)) {
            syncScreenRect(m_lastScreenRect, true);
        } else if (m_workerHwnd && IsWindow(m_workerHwnd)) {
            PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_HIDE, 0, 0);
        }
        return true;
    }
    if (statusCode == 2) {
        m_state.playing = false;
        m_state.ended = true;
        outChanged = true;
        return true;
    }
    // statusCode == 0: 加载或解码失败，退场并标记 failed 供 GPUI 无缝回退 5 帧视图
    stop();
    m_state.failed = true;
    outChanged = true;
    return true;
}

void QuickLookVideoHostClient::handleWorkerDurationMessage(uint32_t sessionId, uint64_t durationMs) {
    if (!m_process || sessionId != m_state.sessionId) return;
    m_state.durationMs = durationMs;
}

void QuickLookVideoHostClient::handleWorkerProgressMessage(WPARAM packedWParam, uint64_t positionMs) {
    if (!m_process) return;
    uint16_t sidLow = 0;
    bool playing = false;
    bool muted = false;
    uint32_t vol = 80;
    unpackVideoProgressWParam(packedWParam, sidLow, playing, muted, vol);
    if (sidLow != static_cast<uint16_t>(m_state.sessionId & 0xFFFFu)) return;
    m_state.playing = playing;
    m_state.muted = muted;
    m_state.volumePct = vol;
    m_state.positionMs = positionMs;
    if (playing) m_state.ended = false;
}

void QuickLookVideoHostClient::handleWorkerDimensionsMessage(uint32_t sessionId, uint32_t width, uint32_t height) {
    if (!m_process || sessionId != m_state.sessionId) return;
    m_state.videoWidth = width;
    m_state.videoHeight = height;
}

bool QuickLookVideoHostClient::handleWorkerClickMessage(uint32_t sessionId) {
    return m_process != nullptr && sessionId == m_state.sessionId;
}

bool QuickLookVideoHostClient::pollHealthAndTimeout(uint64_t nowTickMs) {
    if (!m_process) return false;
    const DWORD waitRes = WaitForSingleObject(m_process, 0);
    if (waitRes == WAIT_OBJECT_0) {
        LOG_WARN("QuickLookVideoHost: isolated video worker exited unexpectedly, falling back to storyboard");
        stop();
        m_state.failed = true;
        return true;
    }
    if (!m_state.ready && nowTickMs >= m_launchTickMs && (nowTickMs - m_launchTickMs) > kVideoHostLaunchTimeoutMs) {
        LOG_WARN("QuickLookVideoHost: video player init timeout ({}ms), terminating worker",
                 static_cast<unsigned long long>(nowTickMs - m_launchTickMs));
        stop();
        m_state.failed = true;
        return true;
    }
    return false;
}

bool QuickLookVideoHostClient::isOwnedByActiveWorker(HWND hwnd) const noexcept {
    if (!m_process || m_workerPid == 0 || !hwnd) return false;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    return pid == m_workerPid;
}

void QuickLookVideoHostClient::stop() {
    if (m_workerHwnd && IsWindow(m_workerHwnd)) {
        PostMessageW(m_workerHwnd, WM_QL_VIDEO_CTRL_CLOSE, 0, 0);
    }
    if (m_process) {
        if (WaitForSingleObject(m_process, 180) != WAIT_OBJECT_0) {
            TerminateProcess(m_process, 1);
            WaitForSingleObject(m_process, 120);
        }
        CloseHandle(m_process);
        m_process = nullptr;
    }
    m_workerPid = 0;
    m_workerHwnd = nullptr;
    m_visible = false;
    m_state.active = false;
    m_state.ready = false;
    m_state.playing = false;
    cleanupJobFile();
}

} // namespace tools3000::ui
