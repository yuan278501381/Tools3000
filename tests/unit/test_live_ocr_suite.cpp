// ─────────────────────────────────────────────────────────────────────────────
// test_live_ocr_suite.cpp — 重型 ONNX DeepOcr 推理与贴图实时选字领域单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "test_harness_hooks.h"

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <psapi.h>
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>

#include "capture/ClipboardUtils.h"
#include "capture/PinInputController.h"
#include "capture/PinWindow.h"
#include "capture/TextReplaceEngine.h"
#include "capture/WatermarkRenderer.h"
#include "capture/MarkupEngine.h"
#include "capture/StudioExportWorker.h"
#include "capture/RecordEncodeWorker.h"
#include "capture/StudioPreviewWindow.h"
#include "capture/RecordingIndicator.h"
#include "capture/CaptureHistory.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrWorkbenchDocument.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrModelGuidePolicy.h"
#include "ocr/OcrProbeCache.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/DeepOcrTileDetector.h"
#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrTableReconstructor.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <future>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace {
void shutdownOcrSingletons() {
    tools3000::ocr::OcrEngine::instance().shutdown();
}

const tools3000::test_harness::ScopedShutdownHookRegistrar kRegisterOcrShutdown(
    &shutdownOcrSingletons);
} // namespace

#include "test_live_ocr.inc"
