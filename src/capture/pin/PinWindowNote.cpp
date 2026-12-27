// ─────────────────────────────────────────────────────────────────────────────
// PinWindowNote.cpp — 贴图自定义备注管理与 EventBus 双向同步子模块
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinWindow.h"
#include "capture/pin/PinFileNamingPolicy.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinNotePopup.h"
#include "capture/pin/PinNoteCaptionWindow.h"
#include "capture/pin/PinSessionStore.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/ThemeUtils.h"

namespace tools3000::capture {

void PinWindow::setNoteUtf8(std::string_view noteUtf8, bool broadcastSync) {
    const std::string normalized = PinFileNamingPolicy::normalizePinNote(noteUtf8);
    if (m_noteUtf8 == normalized) {
        return;
    }
    m_noteUtf8 = normalized;
    PinSessionStore::instance().scheduleSave();
    if (broadcastSync && (m_sourceClipboardItemId > 0 || !m_imageContentHash.empty())) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ImageNoteSyncEvent{
            "pin", m_sourceClipboardItemId, m_imageContentHash, m_noteUtf8});
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        render();
    }
}

void PinWindow::setNoteOrigin(uint64_t clipboardItemId, std::string imageContentHash,
                              std::string_view initialNoteUtf8, bool broadcastSync) {
    const bool originChanged =
        (m_sourceClipboardItemId != clipboardItemId) || (m_imageContentHash != imageContentHash);
    m_sourceClipboardItemId = clipboardItemId;
    m_imageContentHash = std::move(imageContentHash);
    const std::string prevNote = m_noteUtf8;
    setNoteUtf8(initialNoteUtf8, broadcastSync);
    if (originChanged && m_noteUtf8 == prevNote) {
        PinSessionStore::instance().scheduleSave();
    }
}

void PinWindow::openNoteEditor() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    RECT winRc{};
    if (!GetWindowRect(m_hwnd, &winRc)) return;
    PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    std::weak_ptr<PinWindow> weakSelf;
    try {
        weakSelf = weak_from_this();
    } catch (const std::bad_weak_ptr&) {
        return;
    }
    PinNotePopup::instance().show(m_hwnd, winRc, m_noteUtf8, [weakSelf](const std::string& updatedNote) {
        if (auto p = weakSelf.lock(); p && p->isAlive()) {
            const bool changed = (p->m_noteUtf8 != updatedNote);
            p->setNoteUtf8(updatedNote, /*broadcastSync=*/true);
            if (changed) {
                const bool zh = tools3000::core::isUiLanguageChinese();
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    updatedNote.empty()
                        ? tools3000::core::trWCstrFor(zh, L"已清除贴图备注", L"Pin note cleared")
                        : tools3000::core::trWCstrFor(zh, L"贴图备注已更新（另存/拖出将优先按备注命名）",
                                                      L"Pin note updated (used as export filename)")});
            }
        }
    });
}

void PinWindow::applySyncedNoteFromClipboard(uint64_t clipboardItemId,
                                             std::string_view imageHash,
                                             std::string_view noteUtf8) {
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive()) continue;
        const bool matchId = (clipboardItemId > 0 && pin->m_sourceClipboardItemId == clipboardItemId);
        const bool matchHash = (!imageHash.empty() && pin->m_imageContentHash == imageHash);
        if (matchId || matchHash) {
            pin->setNoteUtf8(noteUtf8, /*broadcastSync=*/false);
        }
    }
}

} // namespace tools3000::capture
