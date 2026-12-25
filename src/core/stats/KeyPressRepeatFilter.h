#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// KeyPressRepeatFilter — WH_KEYBOARD_LL 零锁纳秒级按键自动连发过滤器 (SSOT)
//
// 职责：
//   - 追踪 512 个虚拟键槽位（标准 VK 0x00..0xFF + 扩展合成码如 0x10D 小键盘回车）
//     的物理按压位图，过滤 Windows OS HID 长按自动连发 (Key Auto-Repeat)，
//     彻底解决 GitHub #533 长按某键导致按键统计虚高的问题；
//   - 100% 头文件无锁实现，仅依赖 8 个 64-bit 原子字（64 字节单缓存行对齐），
//     零堆分配、零系统调用、原生兼容 x64 与 ARM64 架构。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_STATS_KEYPRESSREPEATFILTER_H
#define TOOLS3000_CORE_STATS_KEYPRESSREPEATFILTER_H

#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>

namespace tools3000::core {

class alignas(64) KeyPressRepeatFilter {
public:
    static constexpr size_t kWordCount = 8;
    static constexpr size_t kBitsPerWord = 64;
    static constexpr size_t kMaxTrackedSlots = kWordCount * kBitsPerWord; // 512

    KeyPressRepeatFilter() noexcept {
        resetAll();
    }

    KeyPressRepeatFilter(const KeyPressRepeatFilter&) = delete;
    KeyPressRepeatFilter& operator=(const KeyPressRepeatFilter&) = delete;

    /// 处理物理按键按下事件（含 OS 自动连发）。
    /// @param statsVk 规范化统计键码（0..511，小键盘回车映射为 0x10D）
    /// @param countKeyRepeat 是否将长按触发的系统自动连发计入按键统计
    /// @return true 表示本次按下应当计入统计；false 表示越界或应过滤的自动连发
    [[nodiscard]] bool onKeyDown(int statsVk, bool countKeyRepeat) noexcept {
        if (statsVk < 0 || static_cast<size_t>(statsVk) >= kMaxTrackedSlots) {
            return false;
        }
        const size_t slot = static_cast<size_t>(statsVk);
        const size_t wordIdx = slot >> 6;
        const uint64_t bit = uint64_t{1} << (slot & 63u);
        const uint64_t prev = m_pressedBits[wordIdx].fetch_or(bit, std::memory_order_acq_rel);
        const bool wasAlreadyDown = (prev & bit) != 0ULL;
        if (!wasAlreadyDown) {
            return true;
        }
        return countKeyRepeat;
    }

    /// 处理物理按键抬起事件：清零该键在位图中的按压位。
    /// 调用方必须对所有物理 WM_KEYUP / WM_SYSKEYUP 无条件调用以防卡键丢计数。
    void onKeyUp(int statsVk) noexcept {
        if (statsVk < 0 || static_cast<size_t>(statsVk) >= kMaxTrackedSlots) {
            return;
        }
        const size_t slot = static_cast<size_t>(statsVk);
        const size_t wordIdx = slot >> 6;
        const uint64_t bit = uint64_t{1} << (slot & 63u);
        m_pressedBits[wordIdx].fetch_and(~bit, std::memory_order_acq_rel);
    }

    /// 原子清零全部 512 个槽位（用于锁屏、休眠、钩子暂停/重装或关闭统计态复位）。
    void resetAll() noexcept {
        for (auto& word : m_pressedBits) {
            word.store(0ULL, std::memory_order_release);
        }
    }

    /// 只读诊断查询：判断指定槽位当前是否处于按压置位态。
    [[nodiscard]] bool isKeyPressed(int statsVk) const noexcept {
        if (statsVk < 0 || static_cast<size_t>(statsVk) >= kMaxTrackedSlots) {
            return false;
        }
        const size_t slot = static_cast<size_t>(statsVk);
        const size_t wordIdx = slot >> 6;
        const uint64_t bit = uint64_t{1} << (slot & 63u);
        return (m_pressedBits[wordIdx].load(std::memory_order_acquire) & bit) != 0ULL;
    }

private:
    std::array<std::atomic<uint64_t>, kWordCount> m_pressedBits{};
};

} // namespace tools3000::core

#endif // TOOLS3000_CORE_STATS_KEYPRESSREPEATFILTER_H
