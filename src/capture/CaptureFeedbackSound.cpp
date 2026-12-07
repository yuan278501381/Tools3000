// CaptureFeedbackSound.cpp — 截图流程音效反馈实现
#include "capture/CaptureFeedbackSound.h"

#include "core/config/ConfigManager.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <mmsystem.h>

#include <atomic>
#include <filesystem>
#include <mutex>
#include <string>
#include <vector>

namespace tools3000::capture {

namespace {

/// 音效开关状态缓存（配置变更时热更新）
struct FeedbackSoundState {
    std::atomic<bool> enabled{false};
    std::atomic<bool> pasteEnabled{false};
    std::atomic<bool> copyEnabled{false};
    std::atomic<bool> saveEnabled{false};
    std::atomic<bool> quickSaveEnabled{false};
    /// 同一音效的最小重复间隔，避免快速连续操作时叠加爆音
    std::atomic<uint64_t> lastTickMs{0};
    std::mutex pathMutex;
    std::vector<std::filesystem::path> cachedSoundDirs;
};

FeedbackSoundState& state() {
    static FeedbackSoundState instance;
    return instance;
}

constexpr uint64_t kMinIntervalMs = 120;

bool readBool(const char* key, bool fallback) {
    try {
        return tools3000::core::ConfigManager::instance().get<bool>(key, fallback);
    } catch (...) {
        return fallback;
    }
}

void refreshState() {
    auto& st = state();
    st.enabled.store(readBool("/capture/feedbackSoundEnabled", true), std::memory_order_release);
    st.pasteEnabled.store(readBool("/capture/feedbackSoundPaste", true), std::memory_order_release);
    st.copyEnabled.store(readBool("/capture/feedbackSoundCopy", true), std::memory_order_release);
    st.saveEnabled.store(readBool("/capture/feedbackSoundSave", true), std::memory_order_release);
    st.quickSaveEnabled.store(readBool("/capture/feedbackSoundQuickSave", true), std::memory_order_release);
}

/// 解析音效文件所在目录（与 i18n 的资源定位策略保持一致）
const std::vector<std::filesystem::path>& soundDirs() {
    auto& st = state();
    std::lock_guard lock(st.pathMutex);
    if (!st.cachedSoundDirs.empty()) {
        return st.cachedSoundDirs;
    }

    std::vector<std::filesystem::path> dirs;
    const std::filesystem::path exeDir = tools3000::core::WinUtils::getExeDirectory();
    dirs.push_back(exeDir / L"resources" / L"sounds");
    dirs.push_back(exeDir / L"sounds");
    dirs.push_back(exeDir.parent_path() / L"resources" / L"sounds");
    dirs.push_back(exeDir.parent_path().parent_path() / L"resources" / L"sounds");
    dirs.push_back(std::filesystem::current_path() / L"resources" / L"sounds");
    dirs.push_back(std::filesystem::current_path() / L"sounds");

    st.cachedSoundDirs = std::move(dirs);
    return st.cachedSoundDirs;
}

/// 音效文件相对路径
const wchar_t* cueFileName(CaptureFeedbackCue cue) {
    switch (cue) {
    case CaptureFeedbackCue::Paste:
        return L"paste.wav";
    case CaptureFeedbackCue::Copy:
        return L"copy.wav";
    case CaptureFeedbackCue::QuickSave:
        return L"quick_save.wav";
    case CaptureFeedbackCue::Save:
    default:
        return L"save.wav";
    }
}

bool cueEnabled(CaptureFeedbackCue cue) {
    auto& st = state();
    switch (cue) {
    case CaptureFeedbackCue::Paste:
        return st.pasteEnabled.load(std::memory_order_acquire);
    case CaptureFeedbackCue::Copy:
        return st.copyEnabled.load(std::memory_order_acquire);
    case CaptureFeedbackCue::QuickSave:
        return st.quickSaveEnabled.load(std::memory_order_acquire);
    case CaptureFeedbackCue::Save:
    default:
        return st.saveEnabled.load(std::memory_order_acquire);
    }
}

/// 查找音效文件（首次命中后缓存结果）
std::wstring resolveCuePath(CaptureFeedbackCue cue) {
    const wchar_t* fileName = cueFileName(cue);
    for (const auto& dir : soundDirs()) {
        std::error_code ec;
        const std::filesystem::path candidate = dir / fileName;
        if (std::filesystem::exists(candidate, ec) && !ec) {
            return candidate.wstring();
        }
    }
    return {};
}

} // namespace

void reloadCaptureFeedbackSoundConfig() {
    refreshState();
    // 资源目录可能被重新部署，清空缓存以便下次重新探测
    auto& st = state();
    std::lock_guard lock(st.pathMutex);
    st.cachedSoundDirs.clear();
}

void playCaptureFeedbackSound(CaptureFeedbackCue cue) {
    try {
        auto& st = state();
        if (!st.enabled.load(std::memory_order_acquire)) {
            return;
        }
        if (!cueEnabled(cue)) {
            return;
        }

        // 节流：快速连按时不叠加播放
        const uint64_t nowMs = GetTickCount64();
        uint64_t prevMs = st.lastTickMs.load(std::memory_order_acquire);
        while (true) {
            if (nowMs - prevMs < kMinIntervalMs) {
                return;
            }
            if (st.lastTickMs.compare_exchange_weak(
                    prevMs, nowMs, std::memory_order_acq_rel, std::memory_order_acquire)) {
                break;
            }
        }

        const std::wstring path = resolveCuePath(cue);
        if (path.empty()) {
            return;
        }

        // 异步非阻塞播放，播放失败静默降级
        PlaySoundW(path.c_str(), nullptr, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    } catch (...) {
        // 音效永远不能影响截图主流程
    }
}

} // namespace tools3000::capture
