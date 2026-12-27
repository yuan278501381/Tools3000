// ─────────────────────────────────────────────────────────────────────────────
// test_capture_suite.cpp — 截图、贴图、标注、长截图与录屏演播室领域单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "test_harness_hooks.h"

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>
#include <UIAutomation.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audiopolicy.h>
#include <zlib.h>
#include <opencv2/objdetect.hpp>

extern "C" {
#include <libavformat/avformat.h>
}

#include "capture/core/ClipboardUtils.h"
#include "capture/core/CaptureBackend.h"
#include "capture/core/WgcWindowCaptureBackend.h"
#include "capture/recorder/RecordingEnvironmentGuard.h"
#include "capture/recorder/AudioCapture.h"
#include "capture/core/CursorOverlay.h"
#include "capture/recorder/ScreenRecorder.h"
#include "capture/recorder/RecordingIndicator.h"
#include "capture/recorder/RecordingIndicatorMetrics.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureStorage.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "capture/core/ShortcutHintStyle.h"
#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/BeautyShell.h"
#include "capture/core/MarkupEngine.h"
#include "capture/core/MarkupTransform2D.h"
#include "capture/core/MarkupInpaintPipeline.h"
#include "capture/core/TextReplaceEngine.h"
#include "capture/core/MarkupBaseHelper.h"
#include "capture/core/CornerRadiusHelper.h"
#include "capture/core/HudAvoidanceEngine.h"
#include "capture/editor/CaptureOverlayFocusPolicy.h"
#include "capture/core/CaptureMultiMonitorPolicy.h"
#include "capture/pin/PinFoldThumbnailPolicy.h"
#include "capture/pin/PinFoldSaliency.h"
#include "capture/pin/PinFoldPeekWindow.h"
#include "capture/pin/PinFileNamingPolicy.h"
#include "capture/pin/PinSpawnCalculator.h"
#include "capture/pin/PinPasteCoordinator.h"
#include "capture/pin/PinInputController.h"
#include "capture/pin/PinAlphaUtils.h"
#include "capture/pin/PinZoomStage.h"
#include "capture/pin/PinSnapPolicy.h"
#include "capture/core/CaptureHistory.h"
#include "capture/editor/CaptureHistoryRecallHelper.h"
#include "core/commands/BuiltinCommandBus.h"
#include "capture/recorder/StudioExportWorker.h"
#include "capture/recorder/StudioSessionStore.h"
#include "capture/recorder/RecordEncodeWorker.h"
#include "capture/recorder/StudioPreviewWindow.h"
#include "capture/editor/CaptureToolbarLayout.h"
#include "capture/editor/CaptureDropdownMenu.h"
#include "capture/editor/CaptureToolbarAccessibility.h"
#include "capture/core/CaptureInteractionPolicy.h"
#include "capture/core/CaptureShortcutPolicy.h"
#include "capture/pin/PinZoomPolicy.h"
#include "capture/core/CaptureHudRimStyle.h"
#include "capture/core/CaptureHudPalette.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrEngine.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrTableReconstructor.h"
#include "core/accessibility/OverlayUiaProvider.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteLayoutUtils.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/DragCursorUtils.h"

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
#include <initializer_list>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace {
void shutdownCaptureSingletons() {
    tools3000::capture::StudioPreviewWindow::instance().shutdown();
    tools3000::capture::RecordingIndicator::instance().shutdown();
    tools3000::ocr::OcrEngine::instance().shutdown();
}

const tools3000::test_harness::ScopedShutdownHookRegistrar kRegisterCaptureShutdown(
    &shutdownCaptureSingletons);
} // namespace

static void check_toolbar_inside_surface(const tools3000::capture::CaptureState& state,
                                         D2D1_SIZE_F surface) {
    for (const auto& button : state.toolbarButtons) {
        EXPECT_GE(button.rect.left, 0.0f);
        EXPECT_GE(button.rect.top, 0.0f);
        EXPECT_LE(button.rect.right, surface.width + 0.01f);
        EXPECT_LE(button.rect.bottom, surface.height + 0.01f);
        EXPECT_GT(button.rect.right, button.rect.left);
        EXPECT_GT(button.rect.bottom, button.rect.top);
    }
}

#include "capture/core/CaptureDisplayPalette.h"
#include "test_capture_bindings.inc"
#include "test_capture_collage.inc"
#include "test_scroll_pan.inc"
#include "test_capture.inc"

// ─────────────────────────────────────────────────────────────────────────────
// Issue #417 (无边框纯像素拼贴) / Issue #413 (双击动作可发现性) / OCR 弹窗定位 IPC 单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(PinBorderlessPureModeTest, ParseAndSerializeNoneBorderStyleAndPureToggleStateMachine) {
    using namespace tools3000::capture;

    // 1. PinBorderStyle::None 双向解析与序列化（含 borderless 别名与大小写/空白容错）
    EXPECT_EQ(parsePinBorderStyle("none"), PinBorderStyle::None);
    EXPECT_EQ(parsePinBorderStyle("borderless"), PinBorderStyle::None);
    EXPECT_EQ(parsePinBorderStyle("  NONE  "), PinBorderStyle::None);
    EXPECT_EQ(parsePinBorderStyle("Borderless"), PinBorderStyle::None);
    EXPECT_STREQ(pinBorderStyleToString(PinBorderStyle::None), "none");

    // 2. Per-Pin 纯净无边框状态机：常规有边有影 -> 一键双关 -> 一键恢复全局默认
    const PinBorderVisualFlags initial{true, true};
    EXPECT_FALSE(initial.isBorderlessPure(PinBorderStyle::SoftGlow));

    const PinBorderVisualFlags pure = togglePinBorderlessPureState(
        initial, PinBorderStyle::SoftGlow, /*defaultBorder=*/true, /*defaultShadow=*/true);
    EXPECT_FALSE(pure.showBorder);
    EXPECT_FALSE(pure.showShadow);
    EXPECT_TRUE(pure.isBorderlessPure(PinBorderStyle::SoftGlow));

    const PinBorderVisualFlags restored = togglePinBorderlessPureState(
        pure, PinBorderStyle::SoftGlow, /*defaultBorder=*/true, /*defaultShadow=*/true);
    EXPECT_TRUE(restored.showBorder);
    EXPECT_TRUE(restored.showShadow);
    EXPECT_FALSE(restored.isBorderlessPure(PinBorderStyle::SoftGlow));

    // 3. 仅有阴影（无边框）-> 一键双关进入纯净无边框 -> 恢复为全局默认阴影
    const PinBorderVisualFlags shadowOnly{false, true};
    EXPECT_FALSE(shadowOnly.isBorderlessPure(PinBorderStyle::None));
    const PinBorderVisualFlags pureFromShadow = togglePinBorderlessPureState(
        shadowOnly, PinBorderStyle::None, /*defaultBorder=*/false, /*defaultShadow=*/true);
    EXPECT_FALSE(pureFromShadow.showBorder);
    EXPECT_FALSE(pureFromShadow.showShadow);
    EXPECT_TRUE(pureFromShadow.isBorderlessPure(PinBorderStyle::None));

    const PinBorderVisualFlags restoredShadow = togglePinBorderlessPureState(
        pureFromShadow, PinBorderStyle::None, /*defaultBorder=*/false, /*defaultShadow=*/true);
    EXPECT_FALSE(restoredShadow.showBorder);
    EXPECT_TRUE(restoredShadow.showShadow);
    EXPECT_FALSE(restoredShadow.isBorderlessPure(PinBorderStyle::None));

    // 4. 全局默认本身双关时，退出纯净无边框仍应恢复可感知视觉状态而非无响应死锁
    const PinBorderVisualFlags fallbackOn = togglePinBorderlessPureState(
        PinBorderVisualFlags{false, false}, PinBorderStyle::SoftGlow, false, false);
    EXPECT_TRUE(fallbackOn.showBorder);
    EXPECT_TRUE(fallbackOn.showShadow);

    const PinBorderVisualFlags fallbackNoneStyle = togglePinBorderlessPureState(
        PinBorderVisualFlags{false, false}, PinBorderStyle::None, false, false);
    EXPECT_FALSE(fallbackNoneStyle.showBorder);
    EXPECT_TRUE(fallbackNoneStyle.showShadow);
}

TEST(PinBorderlessPureModeTest, SessionStoreRoundTripPreservesBorderEnabledAndLegacyFallback) {
    using namespace tools3000::capture;

    const auto tmpDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_PinBorderSessionTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tmpDir, ec);
    std::filesystem::create_directories(tmpDir, ec);
    struct DirCleanup {
        std::filesystem::path dir;
        ~DirCleanup() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{tmpDir};

    cv::Mat sampleImg(24, 32, CV_8UC4, cv::Scalar(40, 120, 220, 255));

    PinSessionSnapshot snap{};
    snap.schemaVersion = PinSessionStore::kSchemaVersion;

    PinSessionItem pureItem{};
    pureItem.id = "pin_pure_1";
    pureItem.kind = PinSessionItemKind::Image;
    pureItem.image = sampleImg.clone();
    pureItem.origWidth = 32;
    pureItem.origHeight = 24;
    pureItem.width = 32;
    pureItem.height = 24;
    pureItem.shadowEnabled = false;
    pureItem.borderEnabled = false;
    snap.items.push_back(std::move(pureItem));

    PinSessionItem borderedItem{};
    borderedItem.id = "pin_border_2";
    borderedItem.kind = PinSessionItemKind::Image;
    borderedItem.image = sampleImg.clone();
    borderedItem.origWidth = 32;
    borderedItem.origHeight = 24;
    borderedItem.width = 32;
    borderedItem.height = 24;
    borderedItem.shadowEnabled = false;
    borderedItem.borderEnabled = true;
    snap.items.push_back(std::move(borderedItem));

    PinSessionItem legacyItem{};
    legacyItem.id = "pin_legacy_3";
    legacyItem.kind = PinSessionItemKind::Image;
    legacyItem.image = sampleImg.clone();
    legacyItem.origWidth = 32;
    legacyItem.origHeight = 24;
    legacyItem.width = 32;
    legacyItem.height = 24;
    legacyItem.shadowEnabled = true;
    // borderEnabled 故意保持 std::nullopt，模拟旧版本会话文件缺失该字段
    snap.items.push_back(std::move(legacyItem));

    ASSERT_TRUE(PinSessionStore::saveSessionToDirectory(tmpDir, snap, /*allowMediaReuse=*/false));

    const auto loadedOpt = PinSessionStore::loadSessionFromDirectory(tmpDir, /*decodeMedia=*/true);
    ASSERT_TRUE(loadedOpt.has_value());
    ASSERT_EQ(loadedOpt->items.size(), 3u);

    EXPECT_EQ(loadedOpt->items[0].id, "pin_pure_1");
    EXPECT_FALSE(loadedOpt->items[0].shadowEnabled);
    ASSERT_TRUE(loadedOpt->items[0].borderEnabled.has_value());
    EXPECT_FALSE(*loadedOpt->items[0].borderEnabled);

    EXPECT_EQ(loadedOpt->items[1].id, "pin_border_2");
    EXPECT_FALSE(loadedOpt->items[1].shadowEnabled);
    ASSERT_TRUE(loadedOpt->items[1].borderEnabled.has_value());
    EXPECT_TRUE(*loadedOpt->items[1].borderEnabled);

    EXPECT_EQ(loadedOpt->items[2].id, "pin_legacy_3");
    EXPECT_TRUE(loadedOpt->items[2].shadowEnabled);
    EXPECT_FALSE(loadedOpt->items[2].borderEnabled.has_value());
}

TEST(PinBorderlessAndDoubleClickMenuTest, KeyBShortcutGuardAndContextMenuBorderDoubleClickActions) {
    using namespace tools3000::capture;

    // 1. 聚焦贴图按 B 键映射到 ToggleBorderlessPure；带修饰键或文本选字上下文时自动屏蔽
    EXPECT_EQ(PinInputController::resolveKeyDown('B', false, false, false, false).action,
              PinShortcutAction::ToggleBorderlessPure);
    EXPECT_EQ(PinInputController::resolveKeyDown('B', true, false, false, false).action,
              PinShortcutAction::None);
    EXPECT_EQ(PinInputController::resolveKeyDown('B', false, true, false, false).action,
              PinShortcutAction::None);
    EXPECT_EQ(PinInputController::resolveKeyDown('B', false, false, true, false).action,
              PinShortcutAction::None);
    EXPECT_EQ(PinInputController::resolveKeyDown('B', false, false, false, /*hasActiveTextContext=*/true).action,
              PinShortcutAction::None);

    // 2. 贴图右键菜单：显示边框 / 显示阴影 / 纯净无边框（B）与双击贴图动作三选子菜单
    PinContextMenuSnapshot snap{};
    snap.isChinese = true;
    snap.totalPinCount = 1;
    snap.showBorder = false;
    snap.showShadow = false;
    snap.doubleClickAction = "close";

    EXPECT_EQ(PinContextMenuBuilder::resolveDirectKeyShortcut('B', false, false, false, snap).action,
              PinMenuAction::ToggleBorderlessPure);
    EXPECT_EQ(PinContextMenuBuilder::resolveDirectKeyShortcut('B', false, true, false, snap).action,
              PinMenuAction::None);

    const PinContextMenuData zhMenu = PinContextMenuBuilder::buildRootMenu(snap);
    bool foundBorderToggle = false;
    bool foundShadowToggle = false;
    bool foundPureToggle = false;
    bool foundDoubleClickSubmenu = false;

    for (const auto& item : zhMenu.items) {
        if (item.label == L"旋转翻转与滤镜") {
            EXPECT_NE(item.statusBadge.find(L"无边框"), std::wstring::npos);
            for (const auto& sub : item.submenu) {
                if (sub.command.action == PinMenuAction::ToggleBorder) {
                    foundBorderToggle = true;
                    EXPECT_FALSE(sub.isChecked);
                } else if (sub.command.action == PinMenuAction::ToggleShadow) {
                    foundShadowToggle = true;
                    EXPECT_FALSE(sub.isChecked);
                } else if (sub.command.action == PinMenuAction::ToggleBorderlessPure) {
                    foundPureToggle = true;
                    EXPECT_TRUE(sub.isChecked);
                    EXPECT_EQ(sub.shortcutText, L"B");
                }
            }
        }
        if (item.label == L"多贴图批量管理") {
            for (const auto& sub : item.submenu) {
                if (sub.label == L"双击贴图动作") {
                    foundDoubleClickSubmenu = true;
                    EXPECT_EQ(sub.statusBadge, L"关闭");
                    ASSERT_EQ(sub.submenu.size(), 3u);
                    EXPECT_EQ(sub.submenu[0].command, (PinMenuCommand{PinMenuAction::SetDoubleClickAction, PinDoubleClickActionParam::kEdit}));
                    EXPECT_FALSE(sub.submenu[0].isChecked);
                    EXPECT_EQ(sub.submenu[1].command, (PinMenuCommand{PinMenuAction::SetDoubleClickAction, PinDoubleClickActionParam::kFold}));
                    EXPECT_FALSE(sub.submenu[1].isChecked);
                    EXPECT_EQ(sub.submenu[2].command, (PinMenuCommand{PinMenuAction::SetDoubleClickAction, PinDoubleClickActionParam::kClose}));
                    EXPECT_TRUE(sub.submenu[2].isChecked);
                }
            }
        }
    }
    EXPECT_TRUE(foundBorderToggle);
    EXPECT_TRUE(foundShadowToggle);
    EXPECT_TRUE(foundPureToggle);
    EXPECT_TRUE(foundDoubleClickSubmenu);

    // 3. PinDoubleClickActionParam 编解码与 buildDoubleClickActionMenu 同构校验
    EXPECT_STREQ(PinDoubleClickActionParam::toConfigString(PinDoubleClickActionParam::kEdit), "edit");
    EXPECT_STREQ(PinDoubleClickActionParam::toConfigString(PinDoubleClickActionParam::kFold), "fold");
    EXPECT_STREQ(PinDoubleClickActionParam::toConfigString(PinDoubleClickActionParam::kClose), "close");
    EXPECT_EQ(PinDoubleClickActionParam::fromConfigString("edit"), PinDoubleClickActionParam::kEdit);
    EXPECT_EQ(PinDoubleClickActionParam::fromConfigString("fold"), PinDoubleClickActionParam::kFold);
    EXPECT_EQ(PinDoubleClickActionParam::fromConfigString("close"), PinDoubleClickActionParam::kClose);
    EXPECT_EQ(PinDoubleClickActionParam::fromConfigString("unknown"), PinDoubleClickActionParam::kEdit);

    snap.doubleClickAction = "fold";
    EXPECT_EQ(PinContextMenuBuilder::resolveDoubleClickActionShortLabel(snap), L"折叠");
    const auto dblStandalone = PinContextMenuBuilder::buildDoubleClickActionMenu(snap);
    ASSERT_EQ(dblStandalone.items.size(), 3u);
    EXPECT_TRUE(dblStandalone.items[1].isChecked);

    // 4. 英文模式零 CJK 污染校验（覆盖新增所有子菜单项与状态徽章，同步切换 UiI18n 生效语种至 en-US）
    struct LangOverrideGuard {
        LangOverrideGuard() { tools3000::core::UiI18n::setLanguageOverrideForTest("en-US"); }
        ~LangOverrideGuard() { tools3000::core::UiI18n::setLanguageOverrideForTest(""); }
    } langGuard;
    PinContextMenuSnapshot enSnap = snap;
    enSnap.isChinese = false;
    enSnap.doubleClickAction = "close";
    const PinContextMenuData enMenu = PinContextMenuBuilder::buildRootMenu(enSnap);
    auto verifyNoCjkRecursive = [](const std::vector<PinMenuItem>& items, auto& selfRef) -> void {
        for (const auto& it : items) {
            for (wchar_t ch : it.label) {
                EXPECT_FALSE(ch >= 0x4E00 && ch <= 0x9FFF) << "Unexpected CJK in English menu label";
            }
            for (wchar_t ch : it.statusBadge) {
                EXPECT_FALSE(ch >= 0x4E00 && ch <= 0x9FFF) << "Unexpected CJK in English statusBadge";
            }
            if (!it.submenu.empty()) {
                selfRef(it.submenu, selfRef);
            }
        }
    };
    verifyNoCjkRecursive(enMenu.items, verifyNoCjkRecursive);
    EXPECT_EQ(PinContextMenuBuilder::resolveDoubleClickActionShortLabel(enSnap), L"Close");
}

TEST(CaptureAndOcrPluginBridgeTest, PinBorderStyleNoneAndOcrPlacementModeIpcRoundTrip) {
    using namespace tools3000::capture;

    const auto prevCfgPath = tools3000::core::ConfigManager::instance().configFilePath();
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000_PinBorderAndOcrPlacementTest_" + std::to_wstring(GetCurrentProcessId()));
    const auto tempCfgDir = tempRoot / L"cfg";
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    struct EnvRestoreGuard {
        std::filesystem::path prevCfg;
        std::filesystem::path rootDir;
        ~EnvRestoreGuard() {
            tools3000::core::ConfigManager::instance().shutdown();
            if (!prevCfg.empty()) {
                tools3000::core::ConfigManager::instance().initialize(
                    prevCfg.parent_path(), prevCfg.filename().string());
            }
            std::error_code rmEc;
            std::filesystem::remove_all(rootDir, rmEc);
        }
    } envGuard{prevCfgPath, tempRoot};

    ASSERT_TRUE(tools3000::core::ConfigManager::instance().initialize(tempCfgDir));

    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
    ASSERT_LT(length, executablePath.size());

    const auto executableDir = std::filesystem::path(executablePath.data()).parent_path();
    const auto pluginDllPath =
        executableDir.parent_path() / L"plugins" / executableDir.filename() / L"Plugin_Capture.dll";
    ASSERT_TRUE(std::filesystem::exists(pluginDllPath));

    HMODULE hMod = LoadLibraryExW(
        pluginDllPath.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    ASSERT_NE(hMod, nullptr);

    using CreatePluginFunc = tools3000::core::IPlugin* (*)();
    const auto createPlugin = reinterpret_cast<CreatePluginFunc>(GetProcAddress(hMod, "CreatePlugin"));
    ASSERT_NE(createPlugin, nullptr);
    tools3000::core::IPlugin* capturePlugin = createPlugin();
    ASSERT_NE(capturePlugin, nullptr);
    ASSERT_TRUE(capturePlugin->initialize());

    struct PluginCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        ~PluginCleanupGuard() {
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
        }
    } pluginGuard{hMod, capturePlugin};

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    // 1. 洁净初始化不脏写 pinShowBorder
    EXPECT_FALSE(tools3000::core::ConfigManager::instance().has("/capture/pinShowBorder"));

    // 2. capture.updateSettings 支持 pinBorderStyle="none" 且拒绝未知枚举值
    EXPECT_TRUE(invokeRpc(9901, "capture.updateSettings", {{"pinBorderStyle", "none"}}).value("success", false));
    EXPECT_EQ(invokeRpc(9902, "capture.getSettings", nlohmann::json::object()).value("pinBorderStyle", ""), "none");
    EXPECT_FALSE(invokeRpc(9903, "capture.updateSettings", {{"pinBorderStyle", "neon_invalid"}}).value("success", true));

    // 3. capture.updateSettings 实时切换 pinDoubleClickAction ("close" / "fold" / "edit")
    EXPECT_TRUE(invokeRpc(9904, "capture.updateSettings", {{"pinDoubleClickAction", "close"}}).value("success", false));
    EXPECT_EQ(invokeRpc(9905, "capture.getSettings", nlohmann::json::object()).value("pinDoubleClickAction", ""), "close");
    EXPECT_TRUE(invokeRpc(9906, "capture.updateSettings", {{"pinDoubleClickAction", "fold"}}).value("success", false));
    EXPECT_EQ(invokeRpc(9907, "capture.getSettings", nlohmann::json::object()).value("pinDoubleClickAction", ""), "fold");

    // 3b. Issue #471: capture.getSettings / capture.updateSettings 读写 pinFoldThumbnailMode 与 pinFoldHoverPeek
    const auto foldDef = invokeRpc(9908, "capture.getSettings", nlohmann::json::object());
    EXPECT_EQ(foldDef.value("pinFoldThumbnailMode", ""), "smart");
    EXPECT_TRUE(foldDef.value("pinFoldHoverPeek", false));
    EXPECT_TRUE(invokeRpc(9909, "capture.updateSettings", {{"pinFoldThumbnailMode", "full"}, {"pinFoldHoverPeek", false}}).value("success", false));
    const auto foldAfterFull = invokeRpc(9917, "capture.getSettings", nlohmann::json::object());
    EXPECT_EQ(foldAfterFull.value("pinFoldThumbnailMode", ""), "full");
    EXPECT_FALSE(foldAfterFull.value("pinFoldHoverPeek", true));
    EXPECT_TRUE(invokeRpc(9918, "capture.updateSettings", {{"pinFoldThumbnailMode", "corner"}, {"pinFoldHoverPeek", true}}).value("success", false));
    EXPECT_EQ(invokeRpc(9919, "capture.getSettings", nlohmann::json::object()).value("pinFoldThumbnailMode", ""), "corner");
    EXPECT_FALSE(invokeRpc(9920, "capture.updateSettings", {{"pinFoldThumbnailMode", "mosaic_invalid"}}).value("success", true));
    EXPECT_FALSE(invokeRpc(9921, "capture.updateSettings", {{"pinFoldHoverPeek", "yes"}}).value("success", true));
    EXPECT_TRUE(invokeRpc(9922, "capture.updateSettings", {{"pinFoldThumbnailMode", "smart"}, {"pinFoldHoverPeek", true}}).value("success", false));

    // 4. ocr.getSettings / ocr.updateSettings 读写 resultWindowPlacementMode
    const auto ocrDef = invokeRpc(9910, "ocr.getSettings", nlohmann::json::object());
    EXPECT_EQ(ocrDef.value("resultWindowPlacementMode", ""), "remember");

    EXPECT_TRUE(invokeRpc(9911, "ocr.updateSettings", {{"resultWindowPlacementMode", "center"}}).value("success", false));
    EXPECT_EQ(invokeRpc(9912, "ocr.getSettings", nlohmann::json::object()).value("resultWindowPlacementMode", ""), "center");

    EXPECT_TRUE(invokeRpc(9913, "ocr.updateSettings", {{"resultWindowPlacementMode", "near_anchor"}}).value("success", false));
    EXPECT_EQ(invokeRpc(9914, "ocr.getSettings", nlohmann::json::object()).value("resultWindowPlacementMode", ""), "near_anchor");

    EXPECT_FALSE(invokeRpc(9915, "ocr.updateSettings", {{"resultWindowPlacementMode", "floating_invalid"}}).value("success", true));
    EXPECT_EQ(invokeRpc(9916, "ocr.getSettings", nlohmann::json::object()).value("resultWindowPlacementMode", ""), "near_anchor");
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #437: 截图历史回溯（, / . / /）活画布可编辑架构回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(CaptureHistoryRecallTest, Issue437LiveEditableCanvasMountCropFullResAndRestore) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::capture_history_recall;

    auto& history = CaptureHistory::instance();
    const bool prevPersist = history.isPersistEnabled();
    history.setPersistEnabled(false);

    // 注入两条差异显著的历史截图：旧图=超屏长图 1200x3600 (绿)，新图=常规 320x200 (蓝)
    cv::Mat tallImg(3600, 1200, CV_8UC3, cv::Scalar(40, 210, 60));
    cv::Mat normalImg(200, 320, CV_8UC3, cv::Scalar(220, 80, 30));
    history.push(tallImg, CaptureRegion{0, 0, 1200, 3600}, "", nullptr, "TallApp.exe", "TallDoc");
    const auto tallMeta = history.getMetadata(0);
    ASSERT_TRUE(tallMeta.has_value());
    const uint64_t tallId = tallMeta->id;

    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    history.push(normalImg, CaptureRegion{vx + 120, vy + 140, 320, 200}, "", nullptr, "Code.exe", "NormalDoc");
    const auto normMeta = history.getMetadata(0);
    ASSERT_TRUE(normMeta.has_value());
    const uint64_t normId = normMeta->id;

    struct ScopeGuard {
        CaptureHistory& h;
        uint64_t id1;
        uint64_t id2;
        bool persist;
        ~ScopeGuard() {
            h.removeById(id1);
            h.removeById(id2);
            h.setPersistEnabled(persist);
        }
    } cleanup{history, normId, tallId, prevPersist};

    CaptureState state{};
    state.state = OverlayState::Selecting;
    state.dpiScale = 1.0f;
    state.currentCursor = {200, 200};
    // 原始冻结桌面底色为暗红 (30, 30, 180, 255)
    state.frozenScreen = cv::Mat(1080, 1920, CV_8UC4, cv::Scalar(30, 30, 180, 255));
    const cv::Mat origSnapshot = state.frozenScreen.clone();

    // 1. 载入最新历史（index=0）为活画布：原位 1:1 复现且进入 OverlayState::Selected
    ASSERT_TRUE(mountHistoryEntryAsLiveCanvas(state, nullptr, 0));
    EXPECT_TRUE(state.isHistoryMode());
    const auto* hr0 = state.historyRecallState();
    ASSERT_NE(hr0, nullptr);
    EXPECT_EQ(hr0->historyIndex, 0);
    EXPECT_EQ(state.state.load(), OverlayState::Selected);
    EXPECT_FALSE(hr0->recall.isDownscaled);
    EXPECT_EQ(state.dragStart.x, 120);
    EXPECT_EQ(state.dragStart.y, 140);
    EXPECT_EQ(state.dragEnd.x, 440);
    EXPECT_EQ(state.dragEnd.y, 340);
    EXPECT_EQ(state.sourceApp, "Code.exe");
    EXPECT_TRUE(state.markupBaseReady);
    // 选区内像素应已替换为蓝色历史图，选区外仍保持原始冻结桌面底色
    const cv::Vec4b insidePx = state.frozenScreen.at<cv::Vec4b>(200, 200);
    EXPECT_EQ(insidePx[0], 220);
    EXPECT_EQ(insidePx[1], 80);
    EXPECT_EQ(insidePx[2], 30);
    const cv::Vec4b outsidePx = state.frozenScreen.at<cv::Vec4b>(10, 10);
    EXPECT_EQ(outsidePx[2], 180);

    // 2. 8 向控点二次裁剪严格夹取在历史图物理边界内，绝不越界露底桌面
    const RECT fullBounds = hr0->recall.imageBounds;
    const RECT outwardAttempt = clampSelectionAdjustToHistoryBounds(state, fullBounds, HitArea::LT, -200, -200);
    EXPECT_EQ(outwardAttempt.left, fullBounds.left);
    EXPECT_EQ(outwardAttempt.top, fullBounds.top);
    const RECT inwardCrop = clampSelectionAdjustToHistoryBounds(state, fullBounds, HitArea::LT, 40, 30);
    EXPECT_EQ(inwardCrop.left, fullBounds.left + 40);
    EXPECT_EQ(inwardCrop.top, fullBounds.top + 30);
    EXPECT_EQ(inwardCrop.right, fullBounds.right);
    EXPECT_EQ(inwardCrop.bottom, fullBounds.bottom);

    // 3. 切换到超屏长图（index=1）：等比缩放预览、无上一张残影、未编辑确认自动无损直出 1200x3600 全分辨率原图
    ASSERT_TRUE(mountHistoryEntryAsLiveCanvas(state, nullptr, 1));
    const auto* hr1 = state.historyRecallState();
    ASSERT_NE(hr1, nullptr);
    EXPECT_EQ(hr1->historyIndex, 1);
    EXPECT_TRUE(hr1->recall.isDownscaled);
    EXPECT_EQ(hr1->recall.originalImage.cols, 1200);
    EXPECT_EQ(hr1->recall.originalImage.rows, 3600);
    const int dispW = state.dragEnd.x - state.dragStart.x;
    const int dispH = state.dragEnd.y - state.dragStart.y;
    EXPECT_GT(dispW, 0);
    EXPECT_LT(dispH, 1080);
    EXPECT_NEAR(static_cast<double>(dispW) / static_cast<double>(dispH), 1200.0 / 3600.0, 0.03);

    cv::Mat delivered(dispH, dispW, CV_8UC4, cv::Scalar(0, 0, 0, 255));
    const cv::Rect fullDispRect(state.dragStart.x, state.dragStart.y, dispW, dispH);
    resolveFullResIfUnedited(state, fullDispRect, delivered);
    EXPECT_EQ(delivered.cols, 1200);
    EXPECT_EQ(delivered.rows, 3600);

    // 一旦发生内缩裁剪，交付裁剪后的局部图而不覆盖为整张原图
    cv::Mat croppedDelivered(dispH - 40, dispW - 20, CV_8UC4, cv::Scalar(1, 2, 3, 255));
    resolveFullResIfUnedited(state, cv::Rect(state.dragStart.x + 10, state.dragStart.y + 20, dispW - 20, dispH - 40), croppedDelivered);
    EXPECT_EQ(croppedDelivered.cols, dispW - 20);
    EXPECT_EQ(croppedDelivered.rows, dispH - 40);

    // 4. 退出历史回溯：零重捕瞬间还原原始冻结桌面并清零大图缓存
    ASSERT_TRUE(restoreLiveScreenFromHistoryRecall(state));
    EXPECT_FALSE(state.isHistoryMode());
    EXPECT_EQ(state.state.load(), OverlayState::Selecting);
    EXPECT_EQ(state.historyRecallState(), nullptr);
    EXPECT_EQ(cv::norm(state.frozenScreen, origSnapshot, cv::NORM_INF), 0);
}

TEST(CaptureHistoryRecallTest, Issue437ShortcutsAllowFullEditingAndHierarchicalEscape) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::capture_history_recall;

    CaptureKeyContext ctx{};
    ctx.mode = OverlayMode::Screenshot;
    ctx.overlayState = OverlayState::Selected;
    ctx.historyMode = true;
    const auto defaults = CaptureActionShortcuts::defaults();

    // 历史活画布模式下，确认/复制/另存/贴图/OCR/翻译/标注快捷键 100% 放行，绝不再被 ConsumeInHistoryMode 吞掉
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, VK_RETURN, false, false, false, defaults).action,
              CaptureShortcutAction::ConfirmOrCommitUi);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, 'C', true, false, false, defaults).action,
              CaptureShortcutAction::CopySelectionAndFinish);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, 'S', true, false, false, defaults).action,
              CaptureShortcutAction::SaveSelectionAs);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, 'T', true, false, false, defaults).action,
              CaptureShortcutAction::PinSelection);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, 'O', true, false, false, defaults).action,
              CaptureShortcutAction::ExtractTextFromSelection);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, 'T', true, true, false, defaults).action,
              CaptureShortcutAction::TranslateSelection);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, 'R', false, false, false, defaults).action,
              CaptureShortcutAction::ToggleMarkupTool);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, VK_OEM_COMMA, false, false, false, defaults).action,
              CaptureShortcutAction::StepHistoryPrev);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, VK_OEM_PERIOD, false, false, false, defaults).action,
              CaptureShortcutAction::StepHistoryNext);
    EXPECT_EQ(CaptureShortcutPolicy::resolveKeyDown(ctx, VK_OEM_2, false, false, false, defaults).action,
              CaptureShortcutAction::ToggleHistoryMode);

    // Esc 分级退出顺序：弹窗 > 文本编辑 > 已落笔标注工具 > 退出历史回溯到实时画面 > 取消截图
    CaptureEscapeContext esc{};
    esc.mode = OverlayMode::Screenshot;
    esc.overlayState = OverlayState::Selected;
    esc.historyMode = true;
    EXPECT_EQ(CaptureShortcutPolicy::resolveEscapeStep(esc), CaptureEscapeStep::ExitHistoryMode);

    // 尚未落笔的空工具态不拖泥带水，直接退出历史回溯
    esc.isMarkupToolActive = true;
    EXPECT_EQ(CaptureShortcutPolicy::resolveEscapeStep(esc), CaptureEscapeStep::ExitHistoryMode);

    // 一旦已落笔标注，优先退回选区浏览态保住创作成果
    esc.hasAnyMarkup = true;
    EXPECT_EQ(CaptureShortcutPolicy::resolveEscapeStep(esc), CaptureEscapeStep::ExitMarkupEditing);

    esc.editingText = true;
    EXPECT_EQ(CaptureShortcutPolicy::resolveEscapeStep(esc), CaptureEscapeStep::ExitTextEdit);

    esc.hasOpenPopup = true;
    EXPECT_EQ(CaptureShortcutPolicy::resolveEscapeStep(esc), CaptureEscapeStep::ClosePopups);

    // 顶部交互式历史回溯条命中测试
    CaptureState st{};
    ASSERT_TRUE(st.enterHistoryRecallSession(0));
    auto* hrSt = st.historyRecallState();
    ASSERT_NE(hrSt, nullptr);
    hrSt->recall.panelRect = D2D1::RectF(100, 10, 420, 48);
    hrSt->recall.prevBtnRect = D2D1::RectF(110, 16, 136, 42);
    hrSt->recall.nextBtnRect = D2D1::RectF(260, 16, 286, 42);
    hrSt->recall.exitBtnRect = D2D1::RectF(300, 16, 410, 42);
    EXPECT_TRUE(isPointInHistoryRecallBar(st, POINT{200, 25}));
    EXPECT_EQ(hitTestHistoryRecallBarButton(st, POINT{120, 25}), 0);
    EXPECT_EQ(hitTestHistoryRecallBarButton(st, POINT{270, 25}), 1);
    EXPECT_EQ(hitTestHistoryRecallBarButton(st, POINT{350, 25}), 2);
    EXPECT_EQ(hitTestHistoryRecallBarButton(st, POINT{200, 25}), -1);
}

// ─────────────────────────────────────────────────────────────────────────────
// 全屏半透明企业水印 + 固定边栏 + 大步长横/纵/全向长截图鲁棒性回归测试
// ─────────────────────────────────────────────────────────────────────────────

namespace {
/// 在视口帧上叠加固定屏幕坐标的斜向半透明企业防泄密水印（1:1 复现真实办公桌面水印）
void applyFixedScreenEnterpriseWatermark(cv::Mat& viewport) {
    cv::Mat overlay = viewport.clone();
    for (int y = -viewport.rows; y < viewport.rows * 2; y += 130) {
        for (int x = -200; x < viewport.cols + 200; x += 280) {
            cv::putText(overlay, "yuan2 - LAPTOP-YXXX - 2026-12-22",
                        cv::Point(x, y + (x / 5)),
                        cv::FONT_HERSHEY_SIMPLEX, 0.58, cv::Scalar(170, 174, 180), 1, cv::LINE_AA);
        }
    }
    cv::addWeighted(overlay, 0.28, viewport, 0.72, 0.0, viewport);
}
} // namespace

TEST(ScrollWatermarkResilienceTest, HorizontalAndOmniPanCaptureUnderFullScreenEnterpriseWatermark) {
    using namespace tools3000::capture;

    // 构造 2800x1600 稀疏白底多列表格世界文档（高度模拟真实 Excel / Web 宽表）
    const int worldW = 2800;
    const int worldH = 1600;
    const int viewW = 900;
    const int viewH = 540;
    const int frozenLeftW = 88;
    cv::Mat world(worldH, worldW, CV_8UC3, cv::Scalar(252, 253, 255));
    for (int r = 0; r < worldH; r += 34) {
        cv::line(world, {0, r}, {worldW, r}, cv::Scalar(235, 238, 242), 1);
    }
    for (int c = 0; c < worldW; c += 150) {
        cv::line(world, {c, 0}, {c, worldH}, cv::Scalar(235, 238, 242), 1);
    }
    for (int r = 24; r < worldH - 12; r += 34) {
        for (int c = 14; c < worldW - 120; c += 150) {
            const std::string txt = "R" + std::to_string(r / 34) + "C" + std::to_string(c / 150) +
                                    "#" + std::to_string(((r * 13 + c * 7) % 97));
            cv::putText(world, txt, {c, r}, cv::FONT_HERSHEY_SIMPLEX, 0.48,
                        cv::Scalar(36, 42, 52), 1, cv::LINE_AA);
        }
    }

    auto renderView = [&](int wx, int wy, bool withFrozenLeft) {
        cv::Mat vp = world(cv::Rect(wx, wy, viewW, viewH)).clone();
        if (withFrozenLeft) {
            cv::rectangle(vp, cv::Rect(0, 0, frozenLeftW, viewH), cv::Scalar(240, 242, 246), cv::FILLED);
            cv::line(vp, {frozenLeftW - 1, 0}, {frozenLeftW - 1, viewH}, cv::Scalar(195, 200, 210), 2);
            for (int r = 24; r < viewH - 12; r += 34) {
                cv::putText(vp, std::to_string(1 + (wy + r) / 34), {18, r},
                            cv::FONT_HERSHEY_SIMPLEX, 0.48, cv::Scalar(70, 76, 86), 1, cv::LINE_AA);
            }
        }
        applyFixedScreenEnterpriseWatermark(vp);
        return vp;
    };

    // 1. 横向模式：满屏企业水印 + 固定左侧行号列 + 大步长单次横滑 (240px / 520px / 620px > 68% 屏宽)
    {
        ScrollPanCanvas hCanvas;
        constexpr size_t kBudget = 128u * 1024u * 1024u;
        ASSERT_EQ(hCanvas.add(renderView(0, 0, true), true, kBudget), ScrollPanCanvas::Result::Updated);
        ASSERT_EQ(hCanvas.add(renderView(240, 0, true), true, kBudget), ScrollPanCanvas::Result::Updated);
        EXPECT_GT(hCanvas.stickyLeftCols(), 0);
        ASSERT_EQ(hCanvas.add(renderView(760, 0, true), true, kBudget), ScrollPanCanvas::Result::Updated);
        ASSERT_EQ(hCanvas.add(renderView(1380, 0, true), true, kBudget), ScrollPanCanvas::Result::Updated);
        EXPECT_NEAR(hCanvas.image().cols, viewW + 1380, 16);
        EXPECT_EQ(hCanvas.image().rows, viewH);
    }

    // 2. 全向 2D 模式：满屏企业水印下斜向自由平移（同时向右 + 向下滚动）
    {
        ScrollPanCanvas oCanvas;
        constexpr size_t kBudget = 128u * 1024u * 1024u;
        ASSERT_EQ(oCanvas.add(renderView(0, 0, false), false, kBudget), ScrollPanCanvas::Result::Updated);
        ASSERT_EQ(oCanvas.add(renderView(220, 160, false), false, kBudget), ScrollPanCanvas::Result::Updated);
        ASSERT_EQ(oCanvas.add(renderView(520, 380, false), false, kBudget), ScrollPanCanvas::Result::Updated);
        EXPECT_NEAR(oCanvas.image().cols, viewW + 520, 12);
        EXPECT_NEAR(oCanvas.image().rows, viewH + 380, 12);
    }
}

TEST(ScrollWatermarkResilienceTest, VerticalScrollCapturesCleanlyUnderFullScreenEnterpriseWatermark) {
    using namespace tools3000::capture;

    // 构造稀疏白底纵向列表 + 满屏固定斜向企业水印，验证小步长 (68px) 与大步长 (240px) 均绝不被误判为静止
    const int w = 960;
    const int h = 640;
    cv::Mat doc(1800, w, CV_8UC3, cv::Scalar(253, 253, 255));
    for (int r = 32; r < 1760; r += 40) {
        const std::string line = "Item #" + std::to_string(r / 40) +
                                 "  Project_Module_Alpha_" + std::to_string((r * 19) % 1000) +
                                 "  2026-12-22 20:09";
        cv::putText(doc, line, {36, r}, cv::FONT_HERSHEY_SIMPLEX, 0.54,
                    cv::Scalar(32, 36, 44), 1, cv::LINE_AA);
    }

    auto renderVert = [&](int yOff) {
        cv::Mat vp = doc(cv::Rect(0, yOff, w, h)).clone();
        applyFixedScreenEnterpriseWatermark(vp);
        return vp;
    };

    const cv::Mat f0 = renderVert(0);
    const cv::Mat fSmall = renderVert(68);
    const cv::Mat fLarge = renderVert(240);

    const auto trSmall = ScrollCapture::instance().analyzeFrameTransition(f0, fSmall);
    EXPECT_FALSE(trSmall.isUnchanged);
    EXPECT_TRUE(trSmall.matched);
    EXPECT_NEAR(trSmall.scrollDelta, 68, 2);

    const auto trLarge = ScrollCapture::instance().analyzeFrameTransition(f0, fLarge);
    EXPECT_FALSE(trLarge.isUnchanged);
    EXPECT_TRUE(trLarge.matched);
    EXPECT_NEAR(trLarge.scrollDelta, 240, 2);
}

#include "test_hud_avoidance_h1.inc"
#include "test_scroll_capture_v2.inc"
#include "test_beauty_shell_443.inc"

// ─────────────────────────────────────────────────────────────────────────────
// Issue #517: 贴图屏幕边缘磁性吸附距离收紧、DPI 上限、Alt 临时绕过与配置禁用单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(PinSnapPolicyTest, TightenedDefaultDistanceDpiCapAltBypassAndConfigDisable) {
    using namespace tools3000::capture;

    // 1. 默认 6 DIP 跨高分屏上限 10 物理像素（取代旧版 12 DIP -> 18~24px 过宽误吸）
    EXPECT_EQ(PinSnapConstants::kDefaultEdgeSnapDip, 6);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 1.0f, false), 6);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 1.25f, false), 8);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 1.5f, false), 9);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 1.75f, false), 10);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 2.0f, false), 10);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 2.5f, false), 10);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 0.0f, false), 6);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, -1.5f, false), 6);

    // 2. 拖拽中按住 Alt (VK_MENU) 瞬间禁用磁吸，实现 1px 精调放置
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 1.0f, true), 0);
    EXPECT_EQ(computeMagneticSnapDistancePx(6, 2.0f, true), 0);
    EXPECT_EQ(computeMagneticSnapDistancePx(12, 1.5f, true), 0);

    // 3. 配置项 /capture/pinEdgeSnapPx 设为 0 或负值时永久禁用磁吸
    EXPECT_EQ(computeMagneticSnapDistancePx(0, 1.0f, false), 0);
    EXPECT_EQ(computeMagneticSnapDistancePx(0, 2.0f, false), 0);
    EXPECT_EQ(computeMagneticSnapDistancePx(-4, 1.5f, false), 0);

    // 4. 自定义正值支持微吸附与安全物理上限钳制
    EXPECT_EQ(computeMagneticSnapDistancePx(3, 1.0f, false), 3);
    EXPECT_EQ(computeMagneticSnapDistancePx(3, 2.0f, false), 6);
    EXPECT_LE(computeMagneticSnapDistancePx(999, 3.0f, false), PinSnapConstants::kMaxPhysicalSnapPx);
}

TEST(PinSnapPolicyTest, ScreenEdgeAndSiblingPinSnapWithNearestEdgePriority) {
    using namespace tools3000::capture;

    const RECT workArea{0, 0, 1920, 1040};
    const int curW = 300;
    const int curH = 200;

    // 1. 100% DPI (6px 阈值)：6px 内吸附，7px 处（旧 12px 会误吸）保持自由定位不吸附
    const int snap1x = computeMagneticSnapDistancePx(6, 1.0f, false);
    ASSERT_EQ(snap1x, 6);
    const POINT withinLeft = applyMagneticSnap(POINT{6, 5}, curW, curH, workArea, {}, snap1x);
    EXPECT_EQ(withinLeft.x, 0);
    EXPECT_EQ(withinLeft.y, 0);

    const POINT outsideLeft = applyMagneticSnap(POINT{7, 8}, curW, curH, workArea, {}, snap1x);
    EXPECT_EQ(outsideLeft.x, 7);
    EXPECT_EQ(outsideLeft.y, 8);

    const POINT withinRightBottom = applyMagneticSnap(POINT{1920 - curW - 6, 1040 - curH - 6}, curW, curH, workArea, {}, snap1x);
    EXPECT_EQ(withinRightBottom.x, 1920 - curW);
    EXPECT_EQ(withinRightBottom.y, 1040 - curH);

    // 2. 200% DPI (上限 10px)：10px 内吸附，12px（旧版 24px 会疯狂吸边）稳稳停在原位
    const int snap2x = computeMagneticSnapDistancePx(6, 2.0f, false);
    ASSERT_EQ(snap2x, 10);
    EXPECT_EQ(applyMagneticSnap(POINT{10, 10}, curW, curH, workArea, {}, snap2x).x, 0);
    EXPECT_EQ(applyMagneticSnap(POINT{12, 12}, curW, curH, workArea, {}, snap2x).x, 12);
    EXPECT_EQ(applyMagneticSnap(POINT{12, 12}, curW, curH, workArea, {}, snap2x).y, 12);

    // 3. Alt 临时禁用 (snapDistPx = 0)：哪怕贴近边缘 1px 也绝不吸附
    const POINT altBypassed = applyMagneticSnap(POINT{1, 1}, curW, curH, workArea, {RECT{301, 201, 601, 401}}, 0);
    EXPECT_EQ(altBypassed.x, 1);
    EXPECT_EQ(altBypassed.y, 1);

    // 4. 多张相邻贴图竞争吸附时采用最近距离优先 (Nearest-Edge Wins)
    const RECT farPin{500, 300, 800, 500};   // 右边 800，距离 target.x=805 为 5px
    const RECT nearPin{503, 302, 803, 502};  // 右边 803，距离 target.x=805 仅 2px
    const POINT snappedToNear = applyMagneticSnap(POINT{805, 304}, curW, curH, workArea, {farPin, nearPin}, snap1x);
    EXPECT_EQ(snappedToNear.x, 803);
    EXPECT_EQ(snappedToNear.y, 302);
}

// ─────────────────────────────────────────────────────────────────────────────
// Recording Studio 工程自动保存与崩溃恢复 (StudioSessionStore) 完整单元测试
// ─────────────────────────────────────────────────────────────────────────────

namespace {

struct ScopedTempStudioDir {
    std::filesystem::path dir;
    explicit ScopedTempStudioDir(const std::wstring& tag) {
        static std::atomic<uint64_t> s_seq{1};
        dir = std::filesystem::temp_directory_path() /
            (L"Tools3000_StudioSessionTest_" + tag + L"_" +
             std::to_wstring(GetCurrentProcessId()) + L"_" +
             std::to_wstring(s_seq.fetch_add(1, std::memory_order_relaxed)));
        std::error_code ec;
        std::filesystem::remove_all(dir, ec);
        std::filesystem::create_directories(dir, ec);
    }
    ~ScopedTempStudioDir() {
        std::error_code ec;
        std::filesystem::remove_all(dir, ec);
    }
};

std::filesystem::path writeDummyRawMp4(const std::filesystem::path& dir, const std::wstring& name = L"raw_capture.mp4") {
    const auto p = dir / name;
    std::ofstream ofs(p, std::ios::binary | std::ios::trunc);
    static constexpr char kFakeMp4Header[] = "\x00\x00\x00\x18" "ftypmp42\x00\x00\x00\x00" "mp42isom_dummy_video_payload";
    ofs.write(kFakeMp4Header, static_cast<std::streamsize>(sizeof(kFakeMp4Header) - 1));
    ofs.flush();
    return p;
}

tools3000::capture::StudioRecoverySession makeRichStudioSession(
    const std::filesystem::path& rawMp4Path,
    int64_t savedAtEpochSec) {
    using namespace tools3000::capture;

    StudioRecoverySession s{};
    s.schemaVersion = StudioSessionStore::kSchemaVersion;
    s.rawVideoPathUtf8 = tools3000::core::WinUtils::wstringToUtf8(rawMp4Path.wstring());
    s.bitrateMbps = 24;
    s.recordedDurationSec = 42.5;
    s.playheadKeptSec = 13.75;
    s.savedAtEpochSec = savedAtEpochSec;

    s.videoClips = {
        {0, 12000, 1.0f},
        {12000, 26000, 1.5f},
        {30000, 42500, 2.0f},
    };

    s.timeline.regionX = 120;
    s.timeline.regionY = 80;
    s.timeline.sourceWidth = 1920;
    s.timeline.sourceHeight = 1080;
    s.timeline.fps = 60;
    s.timeline.durationMs = 42500;
    s.timeline.cursorSamples = {
        {100, 420.5f, 310.25f, StudioCursorKind::Arrow, false, false},
        {500, 880.0f, 540.0f, StudioCursorKind::IBeam, true, false},
    };
    s.timeline.clickEvents = {
        {500, 880.0f, 540.0f, false},
        {2400, 1200.0f, 620.0f, true},
    };
    s.timeline.focusEvents = {
        {900, 640.0f, 360.0f},
    };
    s.timeline.windowEvents = {
        {1200, 987654321ULL, 100.0f, 100.0f, 1280.0f, 720.0f},
    };
    s.timeline.captions = {
        {500, 3500, "Hello Studio 演播室字幕"},
        {4000, 8200, "Second line caption"},
    };
    s.timeline.zoomSegments = {
        {1000, 5500, 880.0f, 540.0f, 1.85f, true, false},
        {14000, 19500, 1240.0f, 410.0f, 2.10f, true, true},
    };
    s.timeline.cutSegments = {
        {12000, 26000, 1.5f, true},
        {26000, 30000, 0.0f, true},
        {30000, 42500, 2.0f, true},
    };
    {
        StudioAnnotationItem bubble{};
        bubble.kind = StudioAnnotationKind::TextBubble;
        bubble.startMs = 2000;
        bubble.endMs = 7500;
        bubble.x0 = 0.20f;
        bubble.y0 = 0.25f;
        bubble.x1 = 0.55f;
        bubble.y1 = 0.45f;
        bubble.colorHex = "#3B82F6";
        bubble.text = "重点步骤说明";
        bubble.strokeWidth = 4.0f;
        bubble.enabled = true;
        bubble.customStepText = false;
        s.timeline.annotations.push_back(std::move(bubble));

        StudioAnnotationItem badge{};
        badge.kind = StudioAnnotationKind::StepBadge;
        badge.startMs = 8000;
        badge.endMs = 15000;
        badge.x0 = 0.62f;
        badge.y0 = 0.30f;
        badge.x1 = 0.70f;
        badge.y1 = 0.38f;
        badge.colorHex = "#F59E0B";
        badge.text = "A1";
        badge.strokeWidth = 3.5f;
        badge.enabled = true;
        badge.customStepText = true;
        s.timeline.annotations.push_back(std::move(badge));
    }

    s.config.autoZoomEnabled = true;
    s.config.zoomMode = StudioZoomMode::Motion3D;
    s.config.typingAutoZoom = true;
    s.config.defaultZoomFactor = 1.85f;
    s.config.zoomPacing = 0.72f;
    s.config.autoZoomSensitivity = 0.65f;
    s.config.focusSpotlightDim = 0.35f;
    s.config.lockCameraWhileZoomed = false;
    s.config.motionBlurEnabled = false;
    s.config.smoothCursorEnabled = true;
    s.config.cursorScale = 1.70f;
    s.config.cursorHighlightHalo = true;
    s.config.showClickRipple = true;
    s.config.clickEffectStyle = StudioClickEffectStyle::DualRipple;
    s.config.autoFrameEnabled = true;
    s.config.aspectRatio = StudioAspectRatio::Ratio16_9;
    s.config.backgroundTheme = BeautyBackgroundType::StudioSlate;
    s.config.backgroundPresetKey = "aurora_midnight";
    s.config.customBackgroundPath = "C:\\wallpapers\\custom_bg.png";
    s.config.paddingRatio = 0.14f;
    s.config.insetBorderWidth = 11.0f;
    s.config.insetBorderColorHex = "#38BDF8";
    s.config.backgroundBlur = 18.0f;
    s.config.cornerRadius = 24.0f;
    s.config.shadowIntensity = 0.85f;
    s.config.autoCaptionsEnabled = true;
    s.config.exportSrtSidecar = false;
    s.config.watermark.enabled = true;
    s.config.watermark.mode = WatermarkMode::CornerText;
    s.config.watermark.imagePathUtf8 = "C:\\logos\\brand.png";
    s.config.watermark.textTemplate = "{user}\\nINTERNAL";
    s.config.watermark.anchor = WatermarkAnchor::CustomFree;
    s.config.watermark.customNormX = 0.22f;
    s.config.watermark.customNormY = 0.84f;
    s.config.watermark.scale = 1.45f;
    s.config.watermark.opacity = 0.68f;
    s.config.watermark.marginRatio = 0.04f;
    s.config.watermark.policyForced = false;

    s.exportOpts.format = StudioExportFormat::GIF_HD;
    s.exportOpts.resolution = StudioExportResolution::Res1440P;
    s.exportOpts.fps = 15;
    s.exportOpts.quality = StudioExportQuality::High;
    s.exportOpts.baseBitrateMbps = 24;
    s.exportOpts.gifShowProgressBar = true;
    s.exportOpts.gifLoopCount = -1;

    return s;
}

} // namespace

TEST(StudioSessionStoreTest, FullRoundTripPreservesClipsZoomAnnotationsCaptionsWatermarkConfigAndExportOpts) {
    using namespace tools3000::capture;

    ScopedTempStudioDir tmp(L"RoundTrip");
    const auto rawMp4 = writeDummyRawMp4(tmp.dir);
    const int64_t nowEpoch = 1792000000LL;
    const StudioRecoverySession src = makeRichStudioSession(rawMp4, nowEpoch);

    ASSERT_TRUE(StudioSessionStore::saveSessionToDirectory(tmp.dir, src));
    EXPECT_TRUE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir, nowEpoch));

    const auto loadedOpt = StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, nowEpoch, true);
    ASSERT_TRUE(loadedOpt.has_value());
    const auto& dst = *loadedOpt;

    EXPECT_EQ(dst.schemaVersion, StudioSessionStore::kSchemaVersion);
    EXPECT_EQ(dst.rawVideoPathUtf8, src.rawVideoPathUtf8);
    EXPECT_EQ(dst.bitrateMbps, 24);
    EXPECT_DOUBLE_EQ(dst.recordedDurationSec, 42.5);
    EXPECT_DOUBLE_EQ(dst.playheadKeptSec, 13.75);
    EXPECT_EQ(dst.savedAtEpochSec, nowEpoch);

    // Clips (splits + 1.5x/2.0x speeds)
    ASSERT_EQ(dst.videoClips.size(), 3u);
    EXPECT_EQ(dst.videoClips[0].srcStartMs, 0);
    EXPECT_EQ(dst.videoClips[0].srcEndMs, 12000);
    EXPECT_FLOAT_EQ(dst.videoClips[0].speed, 1.0f);
    EXPECT_EQ(dst.videoClips[1].srcStartMs, 12000);
    EXPECT_EQ(dst.videoClips[1].srcEndMs, 26000);
    EXPECT_FLOAT_EQ(dst.videoClips[1].speed, 1.5f);
    EXPECT_EQ(dst.videoClips[2].srcStartMs, 30000);
    EXPECT_EQ(dst.videoClips[2].srcEndMs, 42500);
    EXPECT_FLOAT_EQ(dst.videoClips[2].speed, 2.0f);

    // Timeline (zoom segments, annotations, captions, events)
    EXPECT_EQ(dst.timeline.regionX, 120);
    EXPECT_EQ(dst.timeline.regionY, 80);
    EXPECT_EQ(dst.timeline.sourceWidth, 1920);
    EXPECT_EQ(dst.timeline.sourceHeight, 1080);
    EXPECT_EQ(dst.timeline.fps, 60);
    EXPECT_EQ(dst.timeline.durationMs, 42500);
    ASSERT_EQ(dst.timeline.cursorSamples.size(), 2u);
    EXPECT_EQ(dst.timeline.cursorSamples[1].kind, StudioCursorKind::IBeam);
    EXPECT_TRUE(dst.timeline.cursorSamples[1].leftDown);
    ASSERT_EQ(dst.timeline.clickEvents.size(), 2u);
    EXPECT_TRUE(dst.timeline.clickEvents[1].isRight);
    ASSERT_EQ(dst.timeline.focusEvents.size(), 1u);
    ASSERT_EQ(dst.timeline.windowEvents.size(), 1u);
    EXPECT_EQ(dst.timeline.windowEvents[0].windowId, 987654321ULL);
    ASSERT_EQ(dst.timeline.captions.size(), 2u);
    EXPECT_EQ(dst.timeline.captions[0].text, "Hello Studio 演播室字幕");
    ASSERT_EQ(dst.timeline.zoomSegments.size(), 2u);
    EXPECT_FLOAT_EQ(dst.timeline.zoomSegments[1].targetZoom, 2.10f);
    EXPECT_TRUE(dst.timeline.zoomSegments[1].manualInserted);
    ASSERT_EQ(dst.timeline.cutSegments.size(), 3u);
    ASSERT_EQ(dst.timeline.annotations.size(), 2u);
    EXPECT_EQ(dst.timeline.annotations[0].kind, StudioAnnotationKind::TextBubble);
    EXPECT_EQ(dst.timeline.annotations[0].text, "重点步骤说明");
    EXPECT_EQ(dst.timeline.annotations[1].kind, StudioAnnotationKind::StepBadge);
    EXPECT_TRUE(dst.timeline.annotations[1].customStepText);
    EXPECT_EQ(dst.timeline.annotations[1].text, "A1");

    // Render config & watermark
    EXPECT_EQ(dst.config.zoomMode, StudioZoomMode::Motion3D);
    EXPECT_TRUE(dst.config.typingAutoZoom);
    EXPECT_FLOAT_EQ(dst.config.defaultZoomFactor, 1.85f);
    EXPECT_FLOAT_EQ(dst.config.zoomPacing, 0.72f);
    EXPECT_FLOAT_EQ(dst.config.autoZoomSensitivity, 0.65f);
    EXPECT_FLOAT_EQ(dst.config.focusSpotlightDim, 0.35f);
    EXPECT_FALSE(dst.config.lockCameraWhileZoomed);
    EXPECT_FALSE(dst.config.motionBlurEnabled);
    EXPECT_FLOAT_EQ(dst.config.cursorScale, 1.70f);
    EXPECT_TRUE(dst.config.cursorHighlightHalo);
    EXPECT_EQ(dst.config.clickEffectStyle, StudioClickEffectStyle::DualRipple);
    EXPECT_EQ(dst.config.aspectRatio, StudioAspectRatio::Ratio16_9);
    EXPECT_EQ(dst.config.backgroundPresetKey, "aurora_midnight");
    EXPECT_EQ(dst.config.customBackgroundPath, "C:\\wallpapers\\custom_bg.png");
    EXPECT_FLOAT_EQ(dst.config.paddingRatio, 0.14f);
    EXPECT_FLOAT_EQ(dst.config.insetBorderWidth, 11.0f);
    EXPECT_EQ(dst.config.insetBorderColorHex, "#38BDF8");
    EXPECT_FLOAT_EQ(dst.config.backgroundBlur, 18.0f);
    EXPECT_FLOAT_EQ(dst.config.cornerRadius, 24.0f);
    EXPECT_FLOAT_EQ(dst.config.shadowIntensity, 0.85f);
    EXPECT_TRUE(dst.config.autoCaptionsEnabled);
    EXPECT_FALSE(dst.config.exportSrtSidecar);
    EXPECT_TRUE(dst.config.watermark.enabled);
    EXPECT_EQ(dst.config.watermark.mode, WatermarkMode::CornerText);
    EXPECT_EQ(dst.config.watermark.imagePathUtf8, "C:\\logos\\brand.png");
    EXPECT_EQ(dst.config.watermark.textTemplate, "{user}\\nINTERNAL");
    EXPECT_EQ(dst.config.watermark.anchor, WatermarkAnchor::CustomFree);
    EXPECT_FLOAT_EQ(dst.config.watermark.customNormX, 0.22f);
    EXPECT_FLOAT_EQ(dst.config.watermark.customNormY, 0.84f);
    EXPECT_FLOAT_EQ(dst.config.watermark.scale, 1.45f);
    EXPECT_FLOAT_EQ(dst.config.watermark.opacity, 0.68f);

    // Export options
    EXPECT_EQ(dst.exportOpts.format, StudioExportFormat::GIF_HD);
    EXPECT_EQ(dst.exportOpts.resolution, StudioExportResolution::Res1440P);
    EXPECT_EQ(dst.exportOpts.fps, 15);
    EXPECT_EQ(dst.exportOpts.quality, StudioExportQuality::High);
    EXPECT_EQ(dst.exportOpts.baseBitrateMbps, 24);
    EXPECT_TRUE(dst.exportOpts.gifShowProgressBar);
    EXPECT_EQ(dst.exportOpts.gifLoopCount, -1);

    // Invalid UTF-8 bytes must be replaced safely without throwing (error_handler_t::replace)
    StudioRecoverySession badUtf8 = src;
    badUtf8.timeline.annotations[0].text = std::string("bad\xFF\xFEutf8");
    const std::string dumped = StudioSessionStore::serializeSessionJson(badUtf8);
    EXPECT_FALSE(dumped.empty());
    StudioRecoverySession parsedBad{};
    EXPECT_TRUE(StudioSessionStore::deserializeSessionJson(dumped, parsedBad));
}

TEST(StudioSessionStoreTest, MissingOrEmptyRawMp4AutoInvalidatesAndDeletesStaleRecoveryFile) {
    using namespace tools3000::capture;

    ScopedTempStudioDir tmp(L"MissingRaw");
    const auto rawMp4 = writeDummyRawMp4(tmp.dir);
    const int64_t nowEpoch = 1792000100LL;
    ASSERT_TRUE(StudioSessionStore::saveSessionToDirectory(tmp.dir, makeRichStudioSession(rawMp4, nowEpoch)));
    const auto sessionFile = StudioSessionStore::sessionFilePathForDirectory(tmp.dir);
    ASSERT_TRUE(std::filesystem::exists(sessionFile));
    EXPECT_TRUE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir, nowEpoch));

    // 1. Delete raw MP4 -> fast check returns false, load returns nullopt and deletes stale recovery file
    std::error_code ec;
    ASSERT_TRUE(std::filesystem::remove(rawMp4, ec));
    EXPECT_FALSE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir, nowEpoch));
    EXPECT_FALSE(StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, nowEpoch, /*autoCleanInvalid=*/true).has_value());
    EXPECT_FALSE(std::filesystem::exists(sessionFile));

    // 2. Zero-byte raw MP4 -> treated as invalid and auto-cleaned
    {
        std::ofstream zeroFile(rawMp4, std::ios::binary | std::ios::trunc);
    }
    ASSERT_TRUE(StudioSessionStore::saveSessionToDirectory(tmp.dir, makeRichStudioSession(rawMp4, nowEpoch)));
    ASSERT_TRUE(std::filesystem::exists(sessionFile));
    EXPECT_FALSE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir, nowEpoch));
    EXPECT_FALSE(StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, nowEpoch, /*autoCleanInvalid=*/true).has_value());
    EXPECT_FALSE(std::filesystem::exists(sessionFile));
}

TEST(StudioSessionStoreTest, ExpiredSessionAutoCleansAfterSevenDays) {
    using namespace tools3000::capture;

    ScopedTempStudioDir tmp(L"Expired");
    const auto rawMp4 = writeDummyRawMp4(tmp.dir);
    const int64_t savedAt = 1792000000LL;
    ASSERT_TRUE(StudioSessionStore::saveSessionToDirectory(tmp.dir, makeRichStudioSession(rawMp4, savedAt)));
    const auto sessionFile = StudioSessionStore::sessionFilePathForDirectory(tmp.dir);

    // Exactly at 7-day boundary: still recoverable
    const int64_t atBoundary = savedAt + StudioSessionStore::kMaxRecoveryAgeSeconds;
    EXPECT_TRUE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir, atBoundary));
    EXPECT_TRUE(StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, atBoundary, true).has_value());

    // 1 second past 7-day limit: invalid & auto-cleaned
    const int64_t pastBoundary = atBoundary + 1;
    EXPECT_FALSE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir, pastBoundary));
    EXPECT_FALSE(StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, pastBoundary, true).has_value());
    EXPECT_FALSE(std::filesystem::exists(sessionFile));
}

TEST(StudioSessionStoreTest, CorruptedTruncatedOrIncompatibleSchemaJsonAutoCleansWithoutThrowing) {
    using namespace tools3000::capture;

    ScopedTempStudioDir tmp(L"Corrupt");
    const auto sessionFile = StudioSessionStore::sessionFilePathForDirectory(tmp.dir);

    // 1. Truncated JSON
    {
        std::ofstream ofs(sessionFile, std::ios::binary | std::ios::trunc);
        ofs << R"({"schemaVersion":1,"rawVideoPathUtf8":"C:\\broken.mp4","videoClips":[{)";
    }
    EXPECT_FALSE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir));
    EXPECT_NO_THROW({
        const auto res = StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, 0, true);
        EXPECT_FALSE(res.has_value());
    });
    EXPECT_FALSE(std::filesystem::exists(sessionFile));

    // 2. Unsupported future schemaVersion
    const auto rawMp4 = writeDummyRawMp4(tmp.dir);
    {
        std::ofstream ofs(sessionFile, std::ios::binary | std::ios::trunc);
        ofs << nlohmann::json{
            {"schemaVersion", 99},
            {"rawVideoPathUtf8", tools3000::core::WinUtils::wstringToUtf8(rawMp4.wstring())},
            {"savedAtEpochSec", StudioSessionStore::currentEpochSeconds()},
        }.dump();
    }
    EXPECT_FALSE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir));
    EXPECT_FALSE(StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, 0, true).has_value());
    EXPECT_FALSE(std::filesystem::exists(sessionFile));

    // 3. Malformed field types inside valid schemaVersion=1 must never throw
    {
        std::ofstream ofs(sessionFile, std::ios::binary | std::ios::trunc);
        ofs << nlohmann::json{
            {"schemaVersion", 1},
            {"rawVideoPathUtf8", tools3000::core::WinUtils::wstringToUtf8(rawMp4.wstring())},
            {"savedAtEpochSec", StudioSessionStore::currentEpochSeconds()},
            {"bitrateMbps", "invalid_str"},
            {"timeline", {
                {"fps", "bad_fps"},
                {"cursorSamples", nlohmann::json::array({nlohmann::json::array({"bad", nullptr, 1, 2, 3, 4})})},
            }},
            {"videoClips", nlohmann::json::array({
                nlohmann::json{{"srcStartMs", 5000}, {"srcEndMs", 1000}, {"speed", -3.0}},
                nlohmann::json{{"srcStartMs", 0}, {"srcEndMs", 4000}, {"speed", 1.5}},
            })},
        }.dump();
    }
    std::optional<StudioRecoverySession> resilientOpt;
    EXPECT_NO_THROW({
        resilientOpt = StudioSessionStore::loadRecoverableSessionFromDirectory(tmp.dir, 0, true);
    });
    ASSERT_TRUE(resilientOpt.has_value());
    ASSERT_EQ(resilientOpt->videoClips.size(), 1u);
    EXPECT_EQ(resilientOpt->videoClips[0].srcStartMs, 0);
    EXPECT_EQ(resilientOpt->videoClips[0].srcEndMs, 4000);
    EXPECT_FLOAT_EQ(resilientOpt->videoClips[0].speed, 1.5f);
}

TEST(StudioSessionStoreTest, DebouncedSaveCoalescesRapidEditsAndClearActiveRecoveryCleansUp) {
    using namespace tools3000::capture;

    ScopedTempStudioDir tmp(L"Debounce");
    const auto rawMp4 = writeDummyRawMp4(tmp.dir);
    StudioSessionStore store(tmp.dir, /*bypassTestModeGate=*/true);

    std::atomic<int> captureCount{0};
    for (int i = 1; i <= 5; ++i) {
        const double playhead = (i == 5) ? 7.25 : static_cast<double>(i);
        const float speed = (i == 5) ? 2.0f : 1.0f;
        store.scheduleDebouncedSave([&, rawMp4, playhead, speed]() -> std::optional<StudioRecoverySession> {
            captureCount.fetch_add(1, std::memory_order_acq_rel);
            auto sess = makeRichStudioSession(rawMp4, StudioSessionStore::currentEpochSeconds());
            sess.playheadKeptSec = playhead;
            sess.videoClips = {{0, 10000, speed}};
            return sess;
        });
        if (i < 5) {
            std::this_thread::sleep_for(std::chrono::milliseconds(25));
        }
    }

    // Before 500ms debounce expires, rapid edits must remain coalesced and unwritten
    EXPECT_EQ(captureCount.load(std::memory_order_acquire), 0);
    EXPECT_FALSE(store.hasRecoverableSession());

    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(3000);
    while (!store.hasRecoverableSession() && std::chrono::steady_clock::now() < deadline) {
        std::this_thread::sleep_for(std::chrono::milliseconds(25));
    }

    ASSERT_TRUE(store.hasRecoverableSession());
    EXPECT_EQ(captureCount.load(std::memory_order_acquire), 1);

    const auto loaded = store.loadRecoverableSession();
    ASSERT_TRUE(loaded.has_value());
    EXPECT_DOUBLE_EQ(loaded->playheadKeptSec, 7.25);
    ASSERT_EQ(loaded->videoClips.size(), 1u);
    EXPECT_FLOAT_EQ(loaded->videoClips[0].speed, 2.0f);

    // Intentional clear wipes recovery file immediately
    store.clearActiveRecovery();
    EXPECT_FALSE(store.hasRecoverableSession());
    EXPECT_FALSE(std::filesystem::exists(StudioSessionStore::sessionFilePathForDirectory(tmp.dir)));

    // Canceling a pending debounced save before 500ms must prevent any disk write
    std::atomic<int> canceledCaptureCount{0};
    store.scheduleDebouncedSave([&, rawMp4]() -> std::optional<StudioRecoverySession> {
        canceledCaptureCount.fetch_add(1, std::memory_order_acq_rel);
        return makeRichStudioSession(rawMp4, StudioSessionStore::currentEpochSeconds());
    });
    std::this_thread::sleep_for(std::chrono::milliseconds(40));
    store.clearActiveRecovery();
    std::this_thread::sleep_for(std::chrono::milliseconds(700));
    EXPECT_EQ(canceledCaptureCount.load(std::memory_order_acquire), 0);
    EXPECT_FALSE(store.hasRecoverableSession());
}

TEST(StudioSessionStoreTest, SaveImmediateAndShutdownPreserveRecoveryFileAcrossRestart) {
    using namespace tools3000::capture;

    ScopedTempStudioDir tmp(L"ImmediateShutdown");
    const auto rawMp4 = writeDummyRawMp4(tmp.dir);
    const auto sessionFile = StudioSessionStore::sessionFilePathForDirectory(tmp.dir);

    {
        StudioSessionStore store(tmp.dir, /*bypassTestModeGate=*/true);
        store.saveImmediate(makeRichStudioSession(rawMp4, StudioSessionStore::currentEpochSeconds()));
        ASSERT_TRUE(store.hasRecoverableSession());
        store.shutdown();
    }

    // Recovery checkpoint MUST remain intact after graceful shutdown so unfinished edits restore next launch
    EXPECT_TRUE(std::filesystem::exists(sessionFile));
    EXPECT_TRUE(StudioSessionStore::hasRecoverableSessionOnDisk(tmp.dir));
}

// ─────────────────────────────────────────────────────────────────────────────
// Domain 1: 单意图直达框选松手即交付 SSOT (applyDirectRegionActionCaptureDefaults) 与直框桥接回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(DirectRegionActionCaptureDefaultsTest, SsotDefaultsClearRawDeliveryAndAutoConfirmOnRelease) {
    using namespace tools3000::capture;

    // 1. 即使预先填充了污染字段，applyDirectRegionActionCaptureDefaults 仍强制收口为纯净松手即交付契约
    CaptureOptions opts{};
    opts.copyToClipboard = true;
    opts.saveToFile = true;
    opts.savePath = "C:\\Temp\\should_be_cleared.png";
    opts.recordHistory = true;
    opts.afterSelectionAction = "toolbar";
    opts.autoConfirmOnRelease = false;
    opts.suppressFirstRunGuide = false;

    applyDirectRegionActionCaptureDefaults(opts);

    EXPECT_FALSE(opts.copyToClipboard);
    EXPECT_FALSE(opts.saveToFile);
    EXPECT_TRUE(opts.savePath.empty());
    EXPECT_FALSE(opts.recordHistory);
    EXPECT_EQ(opts.afterSelectionAction, "copy");
    EXPECT_TRUE(opts.autoConfirmOnRelease);
    EXPECT_TRUE(opts.suppressFirstRunGuide);

    // 2. buildInteractiveRegionWorkflowCaptureOptions() 复用同一 SSOT 并保留窗口吸附与快捷键提示
    const CaptureOptions wfOpts = region_workflow_detail::buildInteractiveRegionWorkflowCaptureOptions();
    EXPECT_FALSE(wfOpts.copyToClipboard);
    EXPECT_FALSE(wfOpts.saveToFile);
    EXPECT_TRUE(wfOpts.savePath.empty());
    EXPECT_FALSE(wfOpts.recordHistory);
    EXPECT_EQ(wfOpts.afterSelectionAction, "copy");
    EXPECT_TRUE(wfOpts.autoConfirmOnRelease);
    EXPECT_TRUE(wfOpts.suppressFirstRunGuide);
    EXPECT_TRUE(wfOpts.autoDetectWindow);
    EXPECT_TRUE(wfOpts.showShortcutHints);

    // 3. 与 resolveSelectionReleaseAction / resolveCopyAndExitCompletionAction / resolveCaptureDeliveryDecision 全链路联动
    opts.onImageCaptured = [](const cv::Mat&, const CaptureRegion&) {};
    const bool hasCallback = static_cast<bool>(opts.onImageCaptured);
    ASSERT_TRUE(hasCallback);

    // 3a. 常规松手 -> CopyAndExit -> CaptureCompletionAction::Default -> 仅回调内存图像，0 剪贴板/0 自动落盘/0 历史污染
    const SelectionReleaseAction normalRelease = resolveSelectionReleaseAction(
        opts.afterSelectionAction,
        OverlayMode::Screenshot,
        hasCallback,
        /*isLongImageMode=*/false,
        /*isEditingPinned=*/false,
        /*altHeld=*/false,
        /*ctrlHeld=*/false,
        opts.autoConfirmOnRelease);
    EXPECT_EQ(normalRelease, SelectionReleaseAction::CopyAndExit);

    const CaptureCompletionAction completionAction =
        resolveCopyAndExitCompletionAction(hasCallback, opts.autoConfirmOnRelease);
    EXPECT_EQ(completionAction, CaptureCompletionAction::Default);

    const CaptureDeliveryDecision delivery =
        resolveCaptureDeliveryDecision(opts, CaptureCompletion{completionAction});
    EXPECT_TRUE(delivery.shouldInvokeMemoryCallback);
    EXPECT_FALSE(delivery.shouldCopyToClipboard);
    EXPECT_FALSE(delivery.shouldSaveAutomatically);
    EXPECT_FALSE(delivery.shouldSaveExplicitly);
    EXPECT_FALSE(delivery.shouldRecordHistory);

    // 3b. 按住 Alt 松手 -> 精修逃生舱生效，停留工具栏允许二次调整或标注
    const SelectionReleaseAction altEscapeRelease = resolveSelectionReleaseAction(
        opts.afterSelectionAction,
        OverlayMode::Screenshot,
        hasCallback,
        /*isLongImageMode=*/false,
        /*isEditingPinned=*/false,
        /*altHeld=*/true,
        /*ctrlHeld=*/false,
        opts.autoConfirmOnRelease);
    EXPECT_EQ(altEscapeRelease, SelectionReleaseAction::StayOnToolbar);

    // 3c. 未开启 autoConfirmOnRelease 的传统自定义回调保持 StayOnToolbar，零行为回退
    CaptureOptions legacyOpts{};
    legacyOpts.afterSelectionAction = "copy";
    legacyOpts.autoConfirmOnRelease = false;
    legacyOpts.onImageCaptured = [](const cv::Mat&, const CaptureRegion&) {};
    const SelectionReleaseAction legacyRelease = resolveSelectionReleaseAction(
        legacyOpts.afterSelectionAction,
        OverlayMode::Screenshot,
        static_cast<bool>(legacyOpts.onImageCaptured),
        /*isLongImageMode=*/false,
        /*isEditingPinned=*/false,
        /*altHeld=*/false,
        /*ctrlHeld=*/false,
        legacyOpts.autoConfirmOnRelease);
    EXPECT_EQ(legacyRelease, SelectionReleaseAction::StayOnToolbar);

    // 4. RegionWorkflowBridge 参数解析：顶层坐标与嵌套 regionRect 均无损保留屏幕锚点，且不吞畸形字段
    const CaptureRegion flatReg = region_workflow_detail::resolveRegionRectFromParams(nlohmann::json{
        {"x", 120}, {"y", 240}, {"width", 640}, {"height", 360}});
    EXPECT_EQ(flatReg.x, 120);
    EXPECT_EQ(flatReg.y, 240);
    EXPECT_EQ(flatReg.width, 640);
    EXPECT_EQ(flatReg.height, 360);

    const CaptureRegion nestedLtrb = region_workflow_detail::resolveRegionRectFromParams(nlohmann::json{
        {"regionRect", {{"left", -300}, {"top", 80}, {"right", 100}, {"bottom", 280}}}});
    EXPECT_EQ(nestedLtrb.x, -300);
    EXPECT_EQ(nestedLtrb.y, 80);
    EXPECT_EQ(nestedLtrb.width, 400);
    EXPECT_EQ(nestedLtrb.height, 200);

    const CaptureRegion nestedXywh = region_workflow_detail::resolveRegionRectFromParams(nlohmann::json{
        {"regionRect", {{"x", 50}, {"y", 60}, {"width", 320}, {"height", 180}}}});
    EXPECT_EQ(nestedXywh.x, 50);
    EXPECT_EQ(nestedXywh.y, 60);
    EXPECT_EQ(nestedXywh.width, 320);
    EXPECT_EQ(nestedXywh.height, 180);

    const CaptureRegion malformed = region_workflow_detail::resolveRegionRectFromParams(nlohmann::json{
        {"x", "bad"}, {"width", nullptr}});
    EXPECT_FALSE(malformed.isValid());

    // 5. 专项直达防误触护栏：热键残留 Alt 不误卡工具栏，仅拖框过程中新按 Alt 才触发精修逃生舱
    EXPECT_FALSE(shouldTreatAltAsReleaseEscapeHatch(/*altDownNow=*/true, /*altHeldAtDragStart=*/true, /*isDirectRegionAction=*/true));
    EXPECT_TRUE(shouldTreatAltAsReleaseEscapeHatch(/*altDownNow=*/true, /*altHeldAtDragStart=*/false, /*isDirectRegionAction=*/true));
    EXPECT_FALSE(shouldTreatAltAsReleaseEscapeHatch(/*altDownNow=*/false, /*altHeldAtDragStart=*/false, /*isDirectRegionAction=*/true));
    EXPECT_TRUE(shouldTreatAltAsReleaseEscapeHatch(/*altDownNow=*/true, /*altHeldAtDragStart=*/true, /*isDirectRegionAction=*/false));

    // 6. 专项直达极小位移误单击防 4K 整屏误扫：整屏/接近整屏 (>=85%) 留在工具栏防误扫，局部窗口与普通截图不受限
    EXPECT_FALSE(shouldAutoConfirmDirectClickSnap(3840, 2160, 3840, 2160, /*isDirectRegionAction=*/true));
    EXPECT_FALSE(shouldAutoConfirmDirectClickSnap(3300, 1900, 3840, 2160, /*isDirectRegionAction=*/true));
    EXPECT_TRUE(shouldAutoConfirmDirectClickSnap(1200, 800, 3840, 2160, /*isDirectRegionAction=*/true));
    EXPECT_TRUE(shouldAutoConfirmDirectClickSnap(3840, 2160, 3840, 2160, /*isDirectRegionAction=*/false));
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #473: 贴图外置工具栏触发模式 3 档开关 (hover / click / never) 回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(PinToolbarTriggerModeTest, PolicyParsingVisibilityClickReleaseAndEscapeHierarchy) {
    using namespace tools3000::capture;

    // 1. 枚举解析与序列化（含空值与未知值安全回退默认 hover）
    EXPECT_EQ(parsePinToolbarTriggerMode("hover"), PinToolbarTriggerMode::Hover);
    EXPECT_EQ(parsePinToolbarTriggerMode("click"), PinToolbarTriggerMode::Click);
    EXPECT_EQ(parsePinToolbarTriggerMode("never"), PinToolbarTriggerMode::Never);
    EXPECT_EQ(parsePinToolbarTriggerMode(""), PinToolbarTriggerMode::Hover);
    EXPECT_EQ(parsePinToolbarTriggerMode("unknown_mode"), PinToolbarTriggerMode::Hover);
    EXPECT_EQ(parsePinToolbarTriggerMode("CLICK"), PinToolbarTriggerMode::Hover);
    EXPECT_STREQ(pinToolbarTriggerModeToString(PinToolbarTriggerMode::Hover), "hover");
    EXPECT_STREQ(pinToolbarTriggerModeToString(PinToolbarTriggerMode::Click), "click");
    EXPECT_STREQ(pinToolbarTriggerModeToString(PinToolbarTriggerMode::Never), "never");

    // 2. 常规外置工具栏显示与粘滞性决策 (resolvePinToolbarVisibility)
    {
        // Hover 模式：移入显示且非粘滞，拖拽/裁剪/选字/改字/折叠自动隐藏
        PinToolbarVisibilityInput in{};
        in.triggerMode = PinToolbarTriggerMode::Hover;
        in.isHovering = true;
        in.hoverAlpha = 0.8f;
        const auto vis = resolvePinToolbarVisibility(in);
        EXPECT_TRUE(vis.shouldShow);
        EXPECT_FALSE(vis.sticky);

        in.isDragging = true;
        EXPECT_FALSE(resolvePinToolbarVisibility(in).shouldShow);
        in.isDragging = false;
        in.isCropMode = true;
        EXPECT_FALSE(resolvePinToolbarVisibility(in).shouldShow);
        in.isCropMode = false;
        in.isFolded = true;
        EXPECT_FALSE(resolvePinToolbarVisibility(in).shouldShow);
    }
    {
        // Click 模式：单纯悬停绝不弹出；单击展开后即使移出贴图也保持粘滞显示 (sticky=true)
        PinToolbarVisibilityInput in{};
        in.triggerMode = PinToolbarTriggerMode::Click;
        in.isHovering = true;
        in.hoverAlpha = 1.0f;
        in.clickToolbarPinned = false;
        const auto hoverOnly = resolvePinToolbarVisibility(in);
        EXPECT_FALSE(hoverOnly.shouldShow);
        EXPECT_FALSE(hoverOnly.sticky);

        in.isHovering = false;
        in.hoverAlpha = 0.0f;
        in.clickToolbarPinned = true;
        const auto pinned = resolvePinToolbarVisibility(in);
        EXPECT_TRUE(pinned.shouldShow);
        EXPECT_TRUE(pinned.sticky);

        in.isResizing = true;
        EXPECT_FALSE(resolvePinToolbarVisibility(in).shouldShow);
        in.isResizing = false;
        in.isEditingTextReplace = true;
        EXPECT_FALSE(resolvePinToolbarVisibility(in).shouldShow);
    }
    {
        // Never 模式：悬停与点击标记均绝不弹出常规外置工具栏
        PinToolbarVisibilityInput in{};
        in.triggerMode = PinToolbarTriggerMode::Never;
        in.isHovering = true;
        in.hoverAlpha = 1.0f;
        in.clickToolbarPinned = true;
        const auto neverVis = resolvePinToolbarVisibility(in);
        EXPECT_FALSE(neverVis.shouldShow);
        EXPECT_FALSE(neverVis.sticky);
    }

    // 3. Click 模式左键纯短单击画布决策 (resolvePinCanvasClickRelease)
    {
        PinCanvasClickReleaseInput base{};
        base.triggerMode = PinToolbarTriggerMode::Click;

        // 纯短单击无选区画布 -> ToggleClickToolbar
        EXPECT_EQ(resolvePinCanvasClickRelease(base), PinCanvasClickReleaseAction::ToggleClickToolbar);

        // 按下前有 OCR 选区 -> 仅清选区不误弹工具栏
        auto hadSel = base;
        hadSel.hadTextSelectionOnPress = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(hadSel), PinCanvasClickReleaseAction::ClearTextSelectionOnly);

        // 拖动超阈值 / 缩放 / 命中内嵌按钮 / 刚划选出文字 / 折叠 / 裁剪 / 改字 -> 均不误触
        auto dragged = base; dragged.wasDragging = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(dragged), PinCanvasClickReleaseAction::None);

        auto resized = base; resized.wasResizing = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(resized), PinCanvasClickReleaseAction::None);

        auto btnHit = base; btnHit.hitInteractiveButton = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(btnHit), PinCanvasClickReleaseAction::None);

        auto liveSel = base; liveSel.hasTextSelectionNow = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(liveSel), PinCanvasClickReleaseAction::None);

        auto folded = base; folded.isFolded = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(folded), PinCanvasClickReleaseAction::None);

        auto cropping = base; cropping.isCropMode = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(cropping), PinCanvasClickReleaseAction::None);

        auto editingTr = base; editingTr.isEditingTextReplace = true;
        EXPECT_EQ(resolvePinCanvasClickRelease(editingTr), PinCanvasClickReleaseAction::None);

        // Hover / Never 模式均不走 Click Toggle
        auto hoverMode = base; hoverMode.triggerMode = PinToolbarTriggerMode::Hover;
        EXPECT_EQ(resolvePinCanvasClickRelease(hoverMode), PinCanvasClickReleaseAction::None);

        auto neverMode = base; neverMode.triggerMode = PinToolbarTriggerMode::Never;
        EXPECT_EQ(resolvePinCanvasClickRelease(neverMode), PinCanvasClickReleaseAction::None);
    }

    // 4. Esc 分层收起优先级：仅真模态子状态（选区高亮 > 选字模式）消耗 Esc；
    //    非模态 Click 工具栏绝不拦截 Esc，保障「选中贴图 -> 1 下 Esc 立即关闭」与 Hover 模式一致
    EXPECT_EQ(resolvePinEscapeAction(true, true, true), PinEscapeAction::ClearTextSelection);
    EXPECT_EQ(resolvePinEscapeAction(false, true, true), PinEscapeAction::ExitTextSelectionMode);
    EXPECT_EQ(resolvePinEscapeAction(false, false, true), PinEscapeAction::ClosePin);
    EXPECT_EQ(resolvePinEscapeAction(false, false, false), PinEscapeAction::ClosePin);

    // 5. 外置工具栏按钮点击后自动收起策略：一次性离开动作收起，可连点动作保持展开
    EXPECT_TRUE(shouldCollapseClickToolbarAfterPinButton(0));   // Fold
    EXPECT_TRUE(shouldCollapseClickToolbarAfterPinButton(3));   // Edit
    EXPECT_TRUE(shouldCollapseClickToolbarAfterPinButton(8));   // Close
    EXPECT_TRUE(shouldCollapseClickToolbarAfterPinButton(40));  // Crop
    EXPECT_TRUE(shouldCollapseClickToolbarAfterPinButton(42));  // Note
    EXPECT_FALSE(shouldCollapseClickToolbarAfterPinButton(1));  // Rotate
    EXPECT_FALSE(shouldCollapseClickToolbarAfterPinButton(2));  // Invert
    EXPECT_FALSE(shouldCollapseClickToolbarAfterPinButton(4));  // OCR Text
    EXPECT_FALSE(shouldCollapseClickToolbarAfterPinButton(5));  // Translate
    EXPECT_FALSE(shouldCollapseClickToolbarAfterPinButton(6));  // Copy
    EXPECT_FALSE(shouldCollapseClickToolbarAfterPinButton(41)); // GifPlayPause
}

TEST(PinToolbarTriggerModeTest, ConfigDefaultAndFloatingBarStickyContract) {
    using namespace tools3000::capture;

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool ownsTempCfg = cfg.configFilePath().empty();
    std::filesystem::path tempCfgDir;
    if (ownsTempCfg) {
        tempCfgDir = std::filesystem::temp_directory_path() /
            (L"tools3000_pin_toolbar_trigger_test_" + std::to_wstring(GetCurrentProcessId()) +
             L"_" + std::to_wstring(GetTickCount64()));
        std::error_code ec;
        std::filesystem::create_directories(tempCfgDir, ec);
        ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    }

    const bool hadPrevMode = cfg.has("/capture/pinToolbarTriggerMode");
    const std::string prevMode = cfg.get<std::string>("/capture/pinToolbarTriggerMode", "hover");

    struct CfgCleanup {
        bool hadMode;
        std::string oldMode;
        bool ownsCfg;
        std::filesystem::path cfgDir;
        ~CfgCleanup() {
            auto& c = tools3000::core::ConfigManager::instance();
            if (ownsCfg) {
                c.shutdown();
                std::error_code rmEc;
                std::filesystem::remove_all(cfgDir, rmEc);
            } else {
                if (hadMode) c.set("/capture/pinToolbarTriggerMode", oldMode);
                else c.remove("/capture/pinToolbarTriggerMode");
            }
        }
    } guard{hadPrevMode, prevMode, ownsTempCfg, tempCfgDir};

    // 1. 缺省配置与未知字符串均安全回退为 Hover，保证 100% 向后兼容
    cfg.remove("/capture/pinToolbarTriggerMode");
    EXPECT_EQ(parsePinToolbarTriggerMode(cfg.get<std::string>("/capture/pinToolbarTriggerMode", "hover")),
              PinToolbarTriggerMode::Hover);
    cfg.set("/capture/pinToolbarTriggerMode", std::string("legacy_unknown"));
    EXPECT_EQ(parsePinToolbarTriggerMode(cfg.get<std::string>("/capture/pinToolbarTriggerMode", "hover")),
              PinToolbarTriggerMode::Hover);

    // 2. 三档枚举读写往返与显隐/粘滞矩阵严格一致
    for (const auto mode : {PinToolbarTriggerMode::Hover, PinToolbarTriggerMode::Click, PinToolbarTriggerMode::Never}) {
        const std::string token = pinToolbarTriggerModeToString(mode);
        ASSERT_TRUE(cfg.set("/capture/pinToolbarTriggerMode", token));
        const auto reloaded = parsePinToolbarTriggerMode(cfg.get<std::string>("/capture/pinToolbarTriggerMode", "hover"));
        EXPECT_EQ(reloaded, mode);

        PinToolbarVisibilityInput hoverOnly{};
        hoverOnly.triggerMode = reloaded;
        hoverOnly.isHovering = true;
        hoverOnly.hoverAlpha = 1.0f;
        hoverOnly.clickToolbarPinned = false;
        const auto hDec = resolvePinToolbarVisibility(hoverOnly);
        EXPECT_EQ(hDec.shouldShow, mode == PinToolbarTriggerMode::Hover);
        EXPECT_FALSE(hDec.sticky);

        PinToolbarVisibilityInput clicked{};
        clicked.triggerMode = reloaded;
        clicked.isHovering = false;
        clicked.hoverAlpha = 0.0f;
        clicked.clickToolbarPinned = true;
        const auto cDec = resolvePinToolbarVisibility(clicked);
        EXPECT_EQ(cDec.shouldShow, mode == PinToolbarTriggerMode::Click);
        EXPECT_EQ(cDec.sticky, mode == PinToolbarTriggerMode::Click);
    }
}

#include "capture/core/CaptureFirstRunGuide.h"

TEST(CaptureFirstRunGuideContrastTest, ActiveButtonNeverInvisibleOnLightOrDarkPanels) {
    using namespace tools3000::capture;

    const D2D1_COLOR_F lightPanelBg = D2D1::ColorF(0.99f, 0.99f, 1.0f, 0.95f);
    const D2D1_COLOR_F darkPanelBg  = D2D1::ColorF(0.09f, 0.11f, 0.16f, 0.92f);

    // 1. 复现 #489：误传纯白选区框色 (1,1,1) 时，浅色胶囊必须自动回退至可读强调色且与底板/文字均具备清晰对比度
    const auto pureWhiteOnLight = resolveFirstRunGuideActiveButtonColors(false, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f));
    EXPECT_GE(computeWcagContrastRatio(pureWhiteOnLight.fill, pureWhiteOnLight.text), 3.5f);
    EXPECT_GE(computeWcagContrastRatio(pureWhiteOnLight.fill, lightPanelBg), 3.0f);

    // 2. 深色胶囊误传纯黑或零透明强调色同样自动回退可读色
    const auto zeroAlphaOnDark = resolveFirstRunGuideActiveButtonColors(true, D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    EXPECT_GE(computeWcagContrastRatio(zeroAlphaOnDark.fill, zeroAlphaOnDark.text), 3.5f);
    EXPECT_GE(computeWcagContrastRatio(zeroAlphaOnDark.fill, darkPanelBg), 3.0f);

    // 3. 亮色自定义强调色（如曜石金 #F59E0B / 亮柠檬黄 #FDE047）自动择优切换深墨文字，杜绝浅底白字
    const auto brightYellow = resolveFirstRunGuideActiveButtonColors(false, D2D1::ColorF(0.992f, 0.878f, 0.278f, 1.0f));
    EXPECT_LT(computeWcagRelativeLuminance(brightYellow.text), 0.1f);
    EXPECT_GE(computeWcagContrastRatio(brightYellow.fill, brightYellow.text), 10.0f);

    // 4. 标准深海蓝主题色在深浅模式下均使用纯白文字且清晰可读
    const auto standardBlue = resolveFirstRunGuideActiveButtonColors(false, D2D1::ColorF(0.231f, 0.510f, 0.965f, 1.0f));
    EXPECT_GT(computeWcagRelativeLuminance(standardBlue.text), 0.9f);
    EXPECT_GE(computeWcagContrastRatio(standardBlue.fill, standardBlue.text), 3.5f);
}

#include "test_pin_fold_drag.inc"
#include "test_capture_multi_monitor.inc"
#include "test_capture_window_frame_snap.inc"
#include "test_capture_detection_stability.inc"
#include "test_pin_auto_fit.inc"
#include "test_recorder_hw_v1722.inc"
#include "test_markup_sidecar_v1722.inc"
#include "test_color_a11y_compat.inc"
