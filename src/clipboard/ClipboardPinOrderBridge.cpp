// ─────────────────────────────────────────────────────────────────────────────
// ClipboardPinOrderBridge.cpp — 剪贴板多条置顶自定义排序 C++ 桥接层 (Issue #81)
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardRustFfi.h"
#include "core/logger/Logger.h"

#include <vector>

namespace tools3000::clipboard {

bool ClipboardManager::movePinnedItem(
    uint64_t id,
    int action,
    const std::vector<uint64_t>& visiblePinnedIds) {
    if (!m_initialized.load(std::memory_order_acquire) || id == 0 || !waitForStoreReady()) {
        return false;
    }
    const uint64_t* visiblePtr = visiblePinnedIds.empty() ? nullptr : visiblePinnedIds.data();
    const uint32_t visibleCount = static_cast<uint32_t>(visiblePinnedIds.size());
    const bool moved = t3k_clip_move_pinned_item(id, action, visiblePtr, visibleCount) != 0;
    if (moved) {
        LOG_DEBUG("ClipboardManager: moved pinned item {} (action={}, visibleScope={})",
                  id, action, visibleCount);
        notifyChanged({{"pinOrderChanged", true}, {"id", id}, {"moveAction", action}});
    }
    return moved;
}

bool ClipboardManager::reorderPinnedItem(
    uint64_t dragId,
    uint64_t targetId,
    bool insertAfter) {
    if (!m_initialized.load(std::memory_order_acquire) ||
        dragId == 0 || targetId == 0 || dragId == targetId ||
        !waitForStoreReady()) {
        return false;
    }
    const bool moved = t3k_clip_reorder_pinned_item(dragId, targetId, insertAfter ? 1 : 0) != 0;
    if (moved) {
        LOG_DEBUG("ClipboardManager: reordered pinned item {} -> {} (insertAfter={})",
                  dragId, targetId, insertAfter);
        notifyChanged({
            {"pinOrderChanged", true},
            {"dragId", dragId},
            {"targetId", targetId},
            {"insertAfter", insertAfter}
        });
    }
    return moved;
}

}  // namespace tools3000::clipboard
