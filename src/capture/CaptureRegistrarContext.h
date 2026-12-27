#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureRegistrarContext.h — Plugin_Capture 组合根共享上下文与辅助原语
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREREGISTRARCONTEXT_H
#define TOOLS3000_CAPTURE_CAPTUREREGISTRARCONTEXT_H

#include "capture/core/ScreenCapture.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/utils/ReapableThreadSlot.h"

#include <nlohmann/json.hpp>
#include <windows.h>

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <string>
#include <vector>

namespace tools3000::capture {

struct RecordSetupOptions;

struct CaptureRegistrarContext {
    DWORD initThreadId = 0;
    std::function<void(tools3000::core::MainThreadDispatcher::Task)> runOnUiThread;
    std::function<nlohmann::json(std::function<nlohmann::json()>)> callOnUiThread;
    std::shared_ptr<std::atomic<bool>> ocrPending;
    std::shared_ptr<std::atomic<bool>> ocrRunning;
    std::shared_ptr<std::atomic<uint64_t>> ocrTaskGeneration;
    std::shared_ptr<tools3000::core::ReapableThreadSlot> ocrWorker;
    std::vector<tools3000::core::SubscriptionId> eventSubscriptions;
    tools3000::core::SubscriptionId regionOcrSilentCopySubscription = 0;
    size_t configChangeId = 0;
    void (*startRecordingForRegionFn)(const CaptureRegion&, const RecordSetupOptions&) = nullptr;
};

tools3000::core::HotkeyDef configuredHotkey(
    const std::string& name,
    const tools3000::core::HotkeyDef& fallback);
ImageFormat imageFormatFromConfig(const std::string& value);
const char* imageExtension(ImageFormat format);
void setCaptureRegisteredRecordCallback(
    void (*fn)(const CaptureRegion&, const RecordSetupOptions&)) noexcept;
void syncCaptureFullscreenHotkeysExempt();
bool isModifierChordFullscreenAllowedForHotkey(const char* hotkeyName);
CaptureOptions configuredCaptureOptions();
CaptureOptions configuredCaptureOptionsForHotkey(const char* hotkeyName);
std::vector<std::wstring> pickOfflineModelPathsViaDialog(
    bool pickFolder,
    const std::wstring& title,
    bool allowMultiSelect);
std::vector<std::wstring> extractPathsFromImportParams(const nlohmann::json& params);
void refreshCaptureAndOcrThemesOnUi();

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREREGISTRARCONTEXT_H
