// CaptureFeedbackSound.h — 截图流程音效反馈
//
// 目的：在截图完成后的关键节点（贴图/复制/保存/快速保存）播放统一的轻量提示音，
// 让用户获得即时听觉确认。
//
// 设计要点：
//  - 复用 Windows 原生 PlaySoundW（异步、非阻塞、零常驻线程）；
//  - 全局仅使用一个音效文件（resources/sounds/screenshot.wav），所有场景共用；
//  - 音效文件优先从 <exe>/resources/sounds 读取，缺失时静默降级（不影响主流程）；
//  - 全部走 ConfigManager 开关，默认开启，用户可按场景单独关闭；
//  - 播放失败一律吞掉异常，绝不影响截图/保存/复制的正确性。
#pragma once

#include <string>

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

/// 播放截图流程音效（异步）。音效缺失/播放失败时静默返回。
/// @param cue 音效场景（决定是否启用，不影响音色）
void playCaptureFeedbackSound(CaptureFeedbackCue cue);

/// 从配置重新加载音效开关状态（配置热更新时调用）。
void reloadCaptureFeedbackSoundConfig();

} // namespace tools3000::capture
