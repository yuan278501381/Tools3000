// ─────────────────────────────────────────────────────────────────────────────
// ClipboardNoteSync.cpp — 剪贴板自定义备注写库、IPC 注册与跨模块 EventBus 同步
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardRustFfi.h"
#include "core/events/EventBus.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"

namespace tools3000::clipboard {

bool ClipboardManager::setItemNote(uint64_t id, const std::string& noteUtf8, bool broadcastSync) {
    if (!m_initialized.load(std::memory_order_acquire) || id == 0 || !waitForStoreReady()) {
        return false;
    }
    const bool ok = t3k_clip_set_item_note(id, noteUtf8.c_str()) != 0;
    if (!ok) {
        return false;
    }
    notifyChanged({{"editedNoteId", id}});

    if (broadcastSync) {
        const auto item = getItem(id);
        const std::string kind = item.is_object() ? item.value("kind", "") : "";
        if (kind == "image") {
            tools3000::core::ImageNoteSyncEvent ev{};
            ev.origin = "clipboard";
            ev.clipboardItemId = id;
            ev.noteUtf8 = item.value("note", noteUtf8);
            tools3000::core::EventBus::instance().publish(ev);
        }
    }
    return true;
}

uint32_t ClipboardManager::setNoteByContentHash(const std::string& contentHash, const std::string& noteUtf8) {
    if (!m_initialized.load(std::memory_order_acquire) || contentHash.empty() || !waitForStoreReady()) {
        return 0;
    }
    const uint32_t updated = t3k_clip_set_note_by_hash(contentHash.c_str(), noteUtf8.c_str());
    if (updated > 0) {
        notifyChanged({{"noteSyncedByHash", true}});
    }
    return updated;
}

void ClipboardManager::registerNoteSyncListener() {
    static std::atomic<bool> s_registered{false};
    if (s_registered.exchange(true, std::memory_order_acq_rel)) {
        return;
    }

    // 监听贴图侧通过 EventBus 发来的备注变更（零跨插件 include，单向/双向闭环）
    tools3000::core::EventBus::instance().subscribe<tools3000::core::ImageNoteSyncEvent>(
        [this](const tools3000::core::ImageNoteSyncEvent& ev) {
            if (ev.origin != "pin") {
                return;
            }
            if (ev.clipboardItemId != 0) {
                (void)setItemNote(ev.clipboardItemId, ev.noteUtf8, /*broadcastSync=*/false);
            } else if (!ev.imageHash.empty()) {
                (void)setNoteByContentHash(ev.imageHash, ev.noteUtf8);
            }
        });

    tools3000::core::MessageBridge::instance().registerHandler(
        "clipboard.setNote",
        [this](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const std::string note = params.value("note", std::string{});
            const bool ok = setItemNote(id, note, /*broadcastSync=*/true);
            return {{"success", ok}, {"id", id}};
        });
}

}  // namespace tools3000::clipboard
