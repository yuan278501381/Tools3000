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

#include "capture/ClipboardUtils.h"
#include "capture/CaptureBackend.h"
#include "capture/WgcWindowCaptureBackend.h"
#include "capture/RecordingEnvironmentGuard.h"
#include "capture/AudioCapture.h"
#include "capture/CursorOverlay.h"
#include "capture/ScreenRecorder.h"
#include "capture/RecordingIndicator.h"
#include "capture/RecordingIndicatorMetrics.h"
#include "capture/FloatingGlassBar.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureStorage.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ShortcutHintStyle.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/BeautyShell.h"
#include "capture/MarkupEngine.h"
#include "capture/MarkupTransform2D.h"
#include "capture/MarkupInpaintPipeline.h"
#include "capture/TextReplaceEngine.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/CornerRadiusHelper.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/CaptureOverlayFocusPolicy.h"
#include "capture/PinFoldThumbnailPolicy.h"
#include "capture/PinFileNamingPolicy.h"
#include "capture/PinSpawnCalculator.h"
#include "capture/PinPasteCoordinator.h"
#include "capture/PinInputController.h"
#include "capture/PinAlphaUtils.h"
#include "capture/PinZoomStage.h"
#include "capture/CaptureHistory.h"
#include "capture/CaptureHistoryRecallHelper.h"
#include "core/commands/BuiltinCommandBus.h"
#include "capture/StudioExportWorker.h"
#include "capture/RecordEncodeWorker.h"
#include "capture/StudioPreviewWindow.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureShortcutPolicy.h"
#include "capture/PinZoomPolicy.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureHudPalette.h"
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

#include "capture/CaptureDisplayPalette.h"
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
    state.mode = OverlayMode::Screenshot;
    state.state = OverlayState::Selecting;
    state.dpiScale = 1.0f;
    state.currentCursor = {200, 200};
    // 原始冻结桌面底色为暗红 (30, 30, 180, 255)
    state.frozenScreen = cv::Mat(1080, 1920, CV_8UC4, cv::Scalar(30, 30, 180, 255));
    const cv::Mat origSnapshot = state.frozenScreen.clone();

    // 1. 载入最新历史（index=0）为活画布：原位 1:1 复现且进入 OverlayState::Selected
    ASSERT_TRUE(mountHistoryEntryAsLiveCanvas(state, nullptr, 0));
    EXPECT_TRUE(state.historyMode);
    EXPECT_EQ(state.historyIndex, 0);
    EXPECT_EQ(state.state.load(), OverlayState::Selected);
    EXPECT_FALSE(state.historyRecall.isDownscaled);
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
    const RECT fullBounds = state.historyRecall.imageBounds;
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
    EXPECT_EQ(state.historyIndex, 1);
    EXPECT_TRUE(state.historyRecall.isDownscaled);
    EXPECT_EQ(state.historyRecall.originalImage.cols, 1200);
    EXPECT_EQ(state.historyRecall.originalImage.rows, 3600);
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
    EXPECT_FALSE(state.historyMode);
    EXPECT_EQ(state.state.load(), OverlayState::Selecting);
    EXPECT_TRUE(state.historyRecall.originalImage.empty());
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
    st.historyMode = true;
    st.historyRecall.panelRect = D2D1::RectF(100, 10, 420, 48);
    st.historyRecall.prevBtnRect = D2D1::RectF(110, 16, 136, 42);
    st.historyRecall.nextBtnRect = D2D1::RectF(260, 16, 286, 42);
    st.historyRecall.exitBtnRect = D2D1::RectF(300, 16, 410, 42);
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
