#pragma once
#ifndef TOOLS3000_CORE_HOTKEY_SHAREDINPUTCOHERENCE_H
#define TOOLS3000_CORE_HOTKEY_SHAREDINPUTCOHERENCE_H

// ─────────────────────────────────────────────────────────────────────────────
// SharedInputCoherence.h — 双进程 (Tools3000.exe <-> Tools3000_WindowKit.exe)
//                          64 字节无锁共享输入协调区 (SSOT)
//
// 职责:
//   1. 1000Hz 底层钩子零系统调用协同 (~3-5ns 原子读写)，彻底消除双 WH_KEYBOARD_LL
//      进程间按 LIFO 顺序竞争引发的 Double+Alt 误触、Alt+Space/Space 抢键与剪贴板冲突；
//   2. 严格固定 64 字节对齐二进制布局，与 Rust 端 core/input_coherence.rs 1:1 对齐，
//      原生支持 x64 与 ARM64 架构。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/Export.h"

#include <windows.h>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <string>

namespace tools3000::core {

inline constexpr uint32_t kSharedInputCoherenceMagic   = 0x54334943u; // "T3IC"
inline constexpr uint32_t kSharedInputCoherenceVersion = 1u;

inline constexpr uint32_t kCoherenceFlagQuickSwitchActive       = 1u << 0; // QuickSwitch 面板可见或延迟显窗期活跃
inline constexpr uint32_t kCoherenceFlagQuickSwitchSearchLocked = 1u << 1; // QuickSwitch 处于搜索/浏览锁定态

// 宿主 Tools3000.exe 单写标志位 (offset 12 hostFlags，与 WindowKit 单写 flags 物理分离，0 RMW 竞争)
inline constexpr uint32_t kHostCoherenceFlagCaptureActive       = 1u << 0; // 截图/录屏覆盖层活跃（含冻屏窗口期，防 WindowKit Alt+Drag 抢鼠）

struct alignas(64) SharedInputCoherenceBlock {
    std::atomic<uint32_t> magic;       // offset 0
    std::atomic<uint32_t> version;     // offset 4
    std::atomic<uint32_t> flags;       // offset 8  (WindowKit 单写: QuickSwitch 状态)
    std::atomic<uint32_t> hostFlags;   // offset 12 (宿主 Tools3000 单写: 截屏活跃等状态)
    std::atomic<uint64_t> altComboSeq; // offset 16: 每次 WindowKit 消费 Alt+* 组合键即递增
    std::atomic<uint64_t> reserved1;   // offset 24
    uint8_t padding[32];               // offset 32..63
};

static_assert(sizeof(SharedInputCoherenceBlock) == 64, "SharedInputCoherenceBlock must be 64 bytes");
static_assert(offsetof(SharedInputCoherenceBlock, magic) == 0, "magic offset mismatch");
static_assert(offsetof(SharedInputCoherenceBlock, version) == 4, "version offset mismatch");
static_assert(offsetof(SharedInputCoherenceBlock, flags) == 8, "flags offset mismatch");
static_assert(offsetof(SharedInputCoherenceBlock, hostFlags) == 12, "hostFlags offset mismatch");
static_assert(offsetof(SharedInputCoherenceBlock, altComboSeq) == 16, "altComboSeq offset mismatch");
static_assert(std::atomic<uint32_t>::is_always_lock_free, "atomic<uint32_t> must be lock-free");
static_assert(std::atomic<uint64_t>::is_always_lock_free, "atomic<uint64_t> must be lock-free");

class TOOLS3000CORE_API SharedInputCoherence {
public:
    static SharedInputCoherence& instance();
    static std::wstring mappingNameForHostPid(DWORD hostPid);

    bool ensureHostCreated();
    void shutdown();

    bool isQuickSwitchActive() const noexcept;
    bool isQuickSwitchSearchLocked() const noexcept;
    bool isCaptureActive() const noexcept;
    uint64_t altComboSeq() const noexcept;
    bool pollAltComboChanged(uint64_t& lastSeenSeq) const noexcept;

    void setQuickSwitchFlags(bool active, bool searchLocked) noexcept;
    void clearQuickSwitchFlags() noexcept;
    void setCaptureActive(bool active) noexcept;
    /// 仅供 InputArbitrator 控制侧写锁内单向同步 hostFlags（仅写入 WindowKit 消费位）
    void syncHostContextFlags(uint32_t hostFlags) noexcept;
    void notifyAltComboConsumed() noexcept;

    void bindExternalBlockForTesting(SharedInputCoherenceBlock* block) noexcept;

private:
    SharedInputCoherence();
    ~SharedInputCoherence();
    SharedInputCoherence(const SharedInputCoherence&) = delete;
    SharedInputCoherence& operator=(const SharedInputCoherence&) = delete;

    const SharedInputCoherenceBlock* activeBlock() const noexcept;
    SharedInputCoherenceBlock* activeBlockMut() noexcept;

    mutable std::mutex m_lifecycleMutex;
    HANDLE m_mappingHandle = nullptr;
    SharedInputCoherenceBlock* m_mappedBlock = nullptr;
    std::atomic<SharedInputCoherenceBlock*> m_activeBlock{nullptr};
    std::atomic<SharedInputCoherenceBlock*> m_testOverride{nullptr};
};

} // namespace tools3000::core

#endif // TOOLS3000_CORE_HOTKEY_SHAREDINPUTCOHERENCE_H
