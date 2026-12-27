// CaptureFeedbackSound.cpp — 截图流程音效反馈实现
#include "capture/core/CaptureFeedbackSound.h"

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

/// 全局唯一的音效文件名（所有场景共用）
constexpr wchar_t kSoundFileName[] = L"screenshot.wav";

/// 开关位掩码（原子存储，便于配置热更新与播放路径无锁读取）
constexpr uint64_t kBitEnabled = 1ULL << 0;
constexpr uint64_t kBitPaste = 1ULL << 1;
constexpr uint64_t kBitCopy = 1ULL << 2;
constexpr uint64_t kBitSave = 1ULL << 3;
constexpr uint64_t kBitQuickSave = 1ULL << 4;

/// 音效开关状态缓存（配置变更时热更新）
struct FeedbackSoundState {
    /// 开关位掩码（主开关默认关闭，子场景默认开启）
    std::atomic<uint64_t> switchMask{kBitPaste | kBitCopy | kBitSave | kBitQuickSave};
    /// 同一音效的最小重复间隔，避免快速连续操作时叠加爆音
    std::atomic<uint64_t> lastTickMs{0};
    std::mutex pathMutex;
    std::vector<std::filesystem::path> cachedSoundDirs;
};

FeedbackSoundState& state() {
    static FeedbackSoundState instance;
    return instance;
}

uint64_t encodeSwitches(const CaptureFeedbackSoundSwitches& switches) {
    uint64_t mask = 0;
    if (switches.enabled) mask |= kBitEnabled;
    if (switches.paste) mask |= kBitPaste;
    if (switches.copy) mask |= kBitCopy;
    if (switches.save) mask |= kBitSave;
    if (switches.quickSave) mask |= kBitQuickSave;
    return mask;
}

CaptureFeedbackSoundSwitches decodeSwitches(uint64_t mask) {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = (mask & kBitEnabled) != 0;
    switches.paste = (mask & kBitPaste) != 0;
    switches.copy = (mask & kBitCopy) != 0;
    switches.save = (mask & kBitSave) != 0;
    switches.quickSave = (mask & kBitQuickSave) != 0;
    return switches;
}

bool readBool(const char* key, bool fallback) {
    try {
        return tools3000::core::ConfigManager::instance().get<bool>(key, fallback);
    } catch (...) {
        return fallback;
    }
}

CaptureFeedbackSoundSwitches currentSwitches() {
    return decodeSwitches(state().switchMask.load(std::memory_order_acquire));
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

/// 查找唯一音效文件（首次命中后缓存结果）
std::wstring resolveSoundPath() {
    for (const auto& dir : soundDirs()) {
        std::error_code ec;
        const std::filesystem::path candidate = dir / kSoundFileName;
        if (std::filesystem::exists(candidate, ec) && !ec) {
            return candidate.wstring();
        }
    }
    return {};
}

} // namespace

bool captureFeedbackCueEnabled(CaptureFeedbackCue cue, const CaptureFeedbackSoundSwitches& switches) {
    if (!switches.enabled) {
        return false;
    }
    switch (cue) {
    case CaptureFeedbackCue::Paste:
        return switches.paste;
    case CaptureFeedbackCue::Copy:
        return switches.copy;
    case CaptureFeedbackCue::QuickSave:
        return switches.quickSave;
    case CaptureFeedbackCue::Save:
    default:
        return switches.save;
    }
}

bool captureFeedbackShouldPlay(CaptureFeedbackCue cue,
                               const CaptureFeedbackSoundSwitches& switches,
                               uint64_t nowMs,
                               uint64_t lastPlayMs) {
    if (!captureFeedbackCueEnabled(cue, switches)) {
        return false;
    }
    // 从未播放过时不受节流限制
    if (lastPlayMs == 0) {
        return true;
    }
    const uint64_t elapsedMs = nowMs >= lastPlayMs ? nowMs - lastPlayMs : 0;
    return elapsedMs >= kCaptureFeedbackMinIntervalMs;
}

CaptureFeedbackSoundSwitches loadCaptureFeedbackSoundSwitches() {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = readBool(capture_feedback_sound_keys::kEnabled, false);
    switches.paste = readBool(capture_feedback_sound_keys::kPaste, true);
    switches.copy = readBool(capture_feedback_sound_keys::kCopy, true);
    switches.save = readBool(capture_feedback_sound_keys::kSave, true);
    switches.quickSave = readBool(capture_feedback_sound_keys::kQuickSave, true);
    return switches;
}

void reloadCaptureFeedbackSoundConfig() {
    const auto switches = loadCaptureFeedbackSoundSwitches();
    state().switchMask.store(encodeSwitches(switches), std::memory_order_release);
    // 资源目录可能被重新部署，清空缓存以便下次重新探测
    auto& st = state();
    std::lock_guard lock(st.pathMutex);
    st.cachedSoundDirs.clear();
}

bool playCaptureFeedbackSound(CaptureFeedbackCue cue) {
    try {
        auto& st = state();
        const auto switches = currentSwitches();

        // 节流：快速连按时不叠加播放
        const uint64_t nowMs = GetTickCount64();
        uint64_t prevMs = st.lastTickMs.load(std::memory_order_acquire);
        while (true) {
            if (!captureFeedbackShouldPlay(cue, switches, nowMs, prevMs)) {
                return false;
            }
            if (st.lastTickMs.compare_exchange_weak(
                    prevMs, nowMs, std::memory_order_acq_rel, std::memory_order_acquire)) {
                break;
            }
        }

        const std::wstring path = resolveSoundPath();
        if (path.empty()) {
            return false;
        }

        // 异步非阻塞播放，播放失败静默降级
        return PlaySoundW(path.c_str(), nullptr, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) != FALSE;
    } catch (...) {
        // 音效永远不能影响截图主流程
        return false;
    }
}

} // namespace tools3000::capture
