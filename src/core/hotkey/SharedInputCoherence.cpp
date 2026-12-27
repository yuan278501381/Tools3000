// ─────────────────────────────────────────────────────────────────────────────
// SharedInputCoherence.cpp — 双进程 64 字节无锁共享输入协调区实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/SharedInputCoherence.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/logger/Logger.h"

#include <cstring>

namespace tools3000::core {

SharedInputCoherence::SharedInputCoherence() = default;

SharedInputCoherence::~SharedInputCoherence() {
    shutdown();
}

SharedInputCoherence& SharedInputCoherence::instance() {
    static SharedInputCoherence inst;
    return inst;
}

std::wstring SharedInputCoherence::mappingNameForHostPid(DWORD hostPid) {
    return L"Local\\Tools3000_InputCoherence_" + std::to_wstring(hostPid);
}

bool SharedInputCoherence::ensureHostCreated() {
    if (m_activeBlock.load(std::memory_order_acquire) != nullptr) {
        return true;
    }

    bool createdOrReady = false;
    {
        std::lock_guard lock(m_lifecycleMutex);
        if (m_mappedBlock != nullptr) {
            m_activeBlock.store(m_mappedBlock, std::memory_order_release);
            createdOrReady = true;
        } else {
            const std::wstring name = mappingNameForHostPid(GetCurrentProcessId());
            HANDLE hMap = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                nullptr,
                PAGE_READWRITE,
                0,
                static_cast<DWORD>(sizeof(SharedInputCoherenceBlock)),
                name.c_str());
            if (!hMap) {
                LOG_WARN("[InputCoherence] CreateFileMappingW failed, error={}", GetLastError());
                return false;
            }

            void* view = MapViewOfFile(hMap, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(SharedInputCoherenceBlock));
            if (!view) {
                const DWORD err = GetLastError();
                CloseHandle(hMap);
                LOG_WARN("[InputCoherence] MapViewOfFile failed, error={}", err);
                return false;
            }

            std::memset(view, 0, sizeof(SharedInputCoherenceBlock));
            auto* block = reinterpret_cast<SharedInputCoherenceBlock*>(view);
            block->version.store(kSharedInputCoherenceVersion, std::memory_order_relaxed);
            block->flags.store(0u, std::memory_order_relaxed);
            block->hostFlags.store(0u, std::memory_order_relaxed);
            block->altComboSeq.store(0u, std::memory_order_relaxed);
            block->reserved1.store(0u, std::memory_order_relaxed);
            block->magic.store(kSharedInputCoherenceMagic, std::memory_order_release);

            m_mappingHandle = hMap;
            m_mappedBlock = block;
            m_activeBlock.store(block, std::memory_order_release);
            LOG_DEBUG("[InputCoherence] Created 64B lock-free shared input coherence mapping for pid={}",
                      GetCurrentProcessId());
            createdOrReady = true;
        }
    }

    if (createdOrReady) {
        InputArbitrator::instance().resyncSharedCoherence();
    }
    return createdOrReady;
}

void SharedInputCoherence::shutdown() {
    std::lock_guard lock(m_lifecycleMutex);
    m_activeBlock.store(nullptr, std::memory_order_release);
    if (m_mappedBlock) {
        m_mappedBlock->flags.store(0u, std::memory_order_release);
        m_mappedBlock->hostFlags.store(0u, std::memory_order_release);
        UnmapViewOfFile(m_mappedBlock);
        m_mappedBlock = nullptr;
    }
    if (m_mappingHandle) {
        CloseHandle(m_mappingHandle);
        m_mappingHandle = nullptr;
    }
}

const SharedInputCoherenceBlock* SharedInputCoherence::activeBlock() const noexcept {
    if (auto* testBlk = m_testOverride.load(std::memory_order_acquire)) {
        return testBlk;
    }
    return m_activeBlock.load(std::memory_order_acquire);
}

SharedInputCoherenceBlock* SharedInputCoherence::activeBlockMut() noexcept {
    if (auto* testBlk = m_testOverride.load(std::memory_order_acquire)) {
        return testBlk;
    }
    return m_activeBlock.load(std::memory_order_acquire);
}

bool SharedInputCoherence::isQuickSwitchActive() const noexcept {
    const auto* blk = activeBlock();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return false;
    }
    return (blk->flags.load(std::memory_order_acquire) & kCoherenceFlagQuickSwitchActive) != 0;
}

bool SharedInputCoherence::isQuickSwitchSearchLocked() const noexcept {
    const auto* blk = activeBlock();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return false;
    }
    return (blk->flags.load(std::memory_order_acquire) & kCoherenceFlagQuickSwitchSearchLocked) != 0;
}

bool SharedInputCoherence::isCaptureActive() const noexcept {
    const auto* blk = activeBlock();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return false;
    }
    return (blk->hostFlags.load(std::memory_order_acquire) & kHostCoherenceFlagCaptureActive) != 0;
}

uint64_t SharedInputCoherence::altComboSeq() const noexcept {
    const auto* blk = activeBlock();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return 0;
    }
    return blk->altComboSeq.load(std::memory_order_acquire);
}

bool SharedInputCoherence::pollAltComboChanged(uint64_t& lastSeenSeq) const noexcept {
    const uint64_t cur = altComboSeq();
    if (cur != lastSeenSeq) {
        lastSeenSeq = cur;
        return true;
    }
    return false;
}

void SharedInputCoherence::setQuickSwitchFlags(bool active, bool searchLocked) noexcept {
    auto* blk = activeBlockMut();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return;
    }
    uint32_t nextFlags = 0;
    if (active) {
        nextFlags |= kCoherenceFlagQuickSwitchActive;
    }
    if (active && searchLocked) {
        nextFlags |= kCoherenceFlagQuickSwitchSearchLocked;
    }
    blk->flags.store(nextFlags, std::memory_order_release);
}

void SharedInputCoherence::clearQuickSwitchFlags() noexcept {
    setQuickSwitchFlags(false, false);
}

void SharedInputCoherence::setCaptureActive(bool active) noexcept {
    InputArbitrator::instance().setContextBit(InputContextBits::kCaptureFreezeWindow, active);
}

void SharedInputCoherence::syncHostContextFlags(uint32_t hostFlags) noexcept {
    auto* blk = activeBlockMut();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return;
    }
    blk->hostFlags.store(hostFlags & kHostCoherenceFlagCaptureActive, std::memory_order_release);
}

void SharedInputCoherence::notifyAltComboConsumed() noexcept {
    auto* blk = activeBlockMut();
    if (!blk || blk->magic.load(std::memory_order_acquire) != kSharedInputCoherenceMagic) {
        return;
    }
    blk->altComboSeq.fetch_add(1u, std::memory_order_release);
}

void SharedInputCoherence::bindExternalBlockForTesting(SharedInputCoherenceBlock* block) noexcept {
    m_testOverride.store(block, std::memory_order_release);
    if (block && block->magic.load(std::memory_order_acquire) == kSharedInputCoherenceMagic) {
        InputArbitrator::instance().resyncSharedCoherence();
    }
}

} // namespace tools3000::core
