// CaptureFeedbackSound.h — 截图流程音效反馈
//
// 目的：在截图完成后的关键节点（贴图/复制/保存/快速保存）播放统一的轻量提示音，
// 让用户获得即时听觉确认。
//
// 设计要点：
//  - 复用 Windows 原生 PlaySoundW（异步、非阻塞、零常驻线程）；
//  - 全局仅使用一个音效文件（resources/sounds/screenshot.wav），所有场景共用；
//  - 音效文件优先从 <exe>/resources/sounds 读取，缺失时静默降级（不影响主流程）；
//  - 全部走 ConfigManager 开关，主开关默认关闭（按需开启），4 个场景子开关默认勾选；
//  - 播放失败一律吞掉异常，绝不影响截图/保存/复制的正确性；
//  - 开关判定与节流判定均为无副作用纯函数，便于原生单元测试覆盖。
#pragma once

#include <array>
#include <cstdint>

namespace tools3000::capture {

/// 截图音效场景（全部共用同一个音效文件）
enum class CaptureFeedbackCue {
    /// 截图完成并贴图（直接贴到目标窗口）
    Paste,
    /// 复制截图到剪贴板
    Copy,
    /// 保存成功
    Save,
    /// 快速保存（Ctrl+Shift+S）
    QuickSave,
};

/// 音效配置键单一事实源（与设置页 CapturePage.tsx 的 /capture/feedbackSound* 契约一致）
namespace capture_feedback_sound_keys {
inline constexpr const char* kEnabled = "/capture/feedbackSoundEnabled";
inline constexpr const char* kPaste = "/capture/feedbackSoundPaste";
inline constexpr const char* kCopy = "/capture/feedbackSoundCopy";
inline constexpr const char* kSave = "/capture/feedbackSoundSave";
inline constexpr const char* kQuickSave = "/capture/feedbackSoundQuickSave";
/// 主开关 + 4 个场景子开关（配置落盘默认值时按此顺序遍历）
inline constexpr std::array<const char*, 5> kAll = {kEnabled, kPaste, kCopy, kSave, kQuickSave};
} // namespace capture_feedback_sound_keys

/// 音效开关快照（纯数据，便于单元测试与调用方判断）
struct CaptureFeedbackSoundSwitches {
    /// 主开关（默认关闭；关闭时四个场景子开关全部失效）
    bool enabled{false};
    bool paste{true};
    bool copy{true};
    bool save{true};
    bool quickSave{true};
};

/// 同一音效的最小重复间隔（毫秒），避免快速连续操作时叠加爆音
inline constexpr uint64_t kCaptureFeedbackMinIntervalMs = 120;

/// 纯函数：判断场景在开关快照下是否启用（主开关关闭时一律不启用）。
bool captureFeedbackCueEnabled(CaptureFeedbackCue cue, const CaptureFeedbackSoundSwitches& switches);

/// 纯函数：结合开关与节流窗口判定本次是否应播放音效。
/// @param lastPlayMs 上次播放时间戳（0 表示从未播放过，首播不受节流限制）
bool captureFeedbackShouldPlay(CaptureFeedbackCue cue,
                               const CaptureFeedbackSoundSwitches& switches,
                               uint64_t nowMs,
                               uint64_t lastPlayMs);

/// 从配置读取音效开关快照（读取异常时回退默认值，绝不向外抛出）。
CaptureFeedbackSoundSwitches loadCaptureFeedbackSoundSwitches();

/// 播放截图流程音效（异步）。音效关闭、节流命中或文件缺失时返回 false 并静默降级。
/// @param cue 音效场景（决定是否启用，不影响音色）
/// @return true 表示本次实际触发了音频播放（供调用方对单次截图「保存+复制」去重防双响）
bool playCaptureFeedbackSound(CaptureFeedbackCue cue);

/// 从配置重新加载音效开关状态（配置热更新时调用）。
void reloadCaptureFeedbackSoundConfig();

} // namespace tools3000::capture
