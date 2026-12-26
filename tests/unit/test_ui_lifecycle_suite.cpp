// ─────────────────────────────────────────────────────────────────────────────
// test_ui_lifecycle_suite.cpp — UI 窗口生命周期、原生宿主与浮层领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <dwmapi.h>
#include <shellapi.h>

#include "ui/ToastStyle.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "ui/ScreenAnnotatorTypes.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickLookLayout.h"
#include "ui/QuickLookPreviewHost.h"
#include "ui/QuickLookVideoHost.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/QuickRegionMarqueeOverlay.h"
#include "ui/NativeUiHostClient.h"
#include "core/utils/WinUtilsShellWorkers.h"
#include "ui/UiEnginePolicy.h"
#include "ui/TodoReminderService.h"
#include "core/commands/ActionPipelineEngine.h"
#include "ui/KeyboardPipeline.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/ClipboardPopupPolicy.h"
#include "ui/SlintClipboardWindow.h"
#include "clipboard/ClipboardManager.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/MouseRemapper.h"
#include "tray/TrayIcon.h"
#include "keycast/KeycastStyle.h"
#include "keycast/KeycastOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/ipc/WindowKitController.h"
#include "core/ipc/FileInteractionHandlers.h"
#include "core/ipc/SystemInteractionHandlers.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/translate/TranslationService.h"
#include "core/utils/TextFilePreviewDecoder.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/DesignAndCadPreview.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/translate/TranslationService.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/UiThreadJoin.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <future>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

#include "test_uia_helpers.h"
#include "test_ui_lifecycle.inc"
#include "test_ui_clipboard.inc"
#include "test_screen_annotator.inc"
#include "test_zh_convert_ui.inc"
#include "test_capture_transient_overlay.inc"

TEST(UiThreadJoinTest, PumpsCrossThreadSentMessagesDuringShutdown) {
    HWND window = CreateWindowExW(
        0, L"STATIC", L"", WS_POPUP, 0, 0, 1, 1,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(window, nullptr);

    std::atomic<bool> workerEntered{false};
    std::atomic<bool> sendCompleted{false};
    std::jthread worker([&](std::stop_token) {
        workerEntered.store(true, std::memory_order_release);
        SendMessageW(window, WM_NULL, 0, 0);
        sendCompleted.store(true, std::memory_order_release);
    });
    while (!workerEntered.load(std::memory_order_acquire)) {
        std::this_thread::yield();
    }

    tools3000::core::joinWorkerWhilePumpingSentMessages(worker);
    EXPECT_TRUE(sendCompleted.load(std::memory_order_acquire));
    DestroyWindow(window);
}

// ─────────────────────────────────────────────────────────────────────────────
// 动作流 2.0 强类型积木、持久化往返与轻量透明直框状态机防回退单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(WorkflowV2TypedStepsTest, TextAndDevStepsTransformDeterministically) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::WorkflowDefinition;

    auto& engine = ActionPipelineEngine::instance();

    auto runSingle = [&](const std::string& step, const std::string& input,
                         const std::string& pattern = {}, const std::string& replacement = {}) {
        WorkflowDefinition wf;
        wf.id = "workflow.test_v2";
        wf.name = "V2 Test";
        wf.steps = {step};
        wf.stepPattern = pattern;
        wf.stepReplacement = replacement;
        return engine.runTextSteps(wf, input);
    };

    // 1. json_format & json_minify
    {
        const auto fmt = runSingle("json_format", R"({"b":2,"a":[1,true]})");
        ASSERT_TRUE(fmt.success) << fmt.error;
        EXPECT_NE(fmt.output.find("\n  "), std::string::npos);

        const auto minRes = runSingle("json_minify", fmt.output);
        ASSERT_TRUE(minRes.success) << minRes.error;
        EXPECT_EQ(minRes.output, R"({"a":[1,true],"b":2})");

        const auto badFmt = runSingle("json_format", "{not valid json");
        EXPECT_FALSE(badFmt.success);
        EXPECT_EQ(badFmt.error, "invalid_json");

        const auto badMin = runSingle("json_minify", "");
        EXPECT_FALSE(badMin.success);
        EXPECT_EQ(badMin.error, "invalid_json");
    }

    // 2. dedupe_lines & sort_lines
    {
        const auto dedup = runSingle("dedupe_lines", "beta\r\nalpha\r\nbeta\r\ngamma\r\nalpha");
        ASSERT_TRUE(dedup.success) << dedup.error;
        EXPECT_EQ(dedup.output, "beta\nalpha\ngamma");

        const auto sorted = runSingle("sort_lines", "cherry\r\napple\r\nbanana\r\n");
        ASSERT_TRUE(sorted.success) << sorted.error;
        EXPECT_EQ(sorted.output, "apple\nbanana\ncherry");
    }

    // 3. strip_markdown (含 HTML 标签、实体与代码标识符下划线保护)
    {
        const std::string md =
            "# Title Heading\n"
            "> Quoted **bold** and *italic* with `my_var_name` and [Docs](https://example.com)\n"
            "- [x] Task item &amp; <span>HTML &lt;tag&gt;</span>\n"
            "---\n"
            "```cpp\n"
            "int x = 1;\n"
            "```\n";
        const auto stripped = runSingle("strip_markdown", md);
        ASSERT_TRUE(stripped.success) << stripped.error;
        EXPECT_NE(stripped.output.find("Title Heading"), std::string::npos);
        EXPECT_NE(stripped.output.find("Quoted bold and italic with my_var_name and Docs"), std::string::npos);
        EXPECT_NE(stripped.output.find("Task item & HTML <tag>"), std::string::npos);
        EXPECT_NE(stripped.output.find("int x = 1;"), std::string::npos);
        EXPECT_EQ(stripped.output.find("**"), std::string::npos);
        EXPECT_EQ(stripped.output.find("<span>"), std::string::npos);
        EXPECT_EQ(stripped.output.find("```"), std::string::npos);
    }

    // 4. timestamp_convert (10 位秒级 & 13 位毫秒级双向往返)
    {
        const auto toDate10 = runSingle("timestamp_convert", "1700000000");
        ASSERT_TRUE(toDate10.success) << toDate10.error;
        ASSERT_EQ(toDate10.output.size(), 19u);
        const auto back10 = runSingle("timestamp_convert", toDate10.output);
        ASSERT_TRUE(back10.success) << back10.error;
        EXPECT_EQ(back10.output, "1700000000");

        const auto toDate13 = runSingle("timestamp_convert", "1700000000456");
        ASSERT_TRUE(toDate13.success) << toDate13.error;
        EXPECT_NE(toDate13.output.find(".456"), std::string::npos);
        const auto back13 = runSingle("timestamp_convert", toDate13.output);
        ASSERT_TRUE(back13.success) << back13.error;
        EXPECT_EQ(back13.output, "1700000000456");

        const auto badTs = runSingle("timestamp_convert", "not_a_timestamp");
        EXPECT_FALSE(badTs.success);
        EXPECT_EQ(badTs.error, "invalid_timestamp");
    }

    // 5. word_count
    {
        const auto wc = runSingle("word_count", "hello world\n你好世界");
        ASSERT_TRUE(wc.success) << wc.error;
        EXPECT_NE(wc.output.find("Words: 6"), std::string::npos);
        EXPECT_NE(wc.output.find("Lines: 2"), std::string::npos);
    }

    // 6. normalize_punctuation (中英文双语自适应 + 小数/时间保护)
    {
        const auto zhNorm = runSingle("normalize_punctuation", "你好, 世界! 版本 3.14 在 12:30 发布(测试).");
        ASSERT_TRUE(zhNorm.success) << zhNorm.error;
        EXPECT_NE(zhNorm.output.find("你好，世界！"), std::string::npos);
        EXPECT_NE(zhNorm.output.find("3.14"), std::string::npos);
        EXPECT_NE(zhNorm.output.find("12:30"), std::string::npos);
        EXPECT_NE(zhNorm.output.find("（测试）。"), std::string::npos);

        const auto enNorm = runSingle("normalize_punctuation", "Hello，world！This   is（test）。");
        ASSERT_TRUE(enNorm.success) << enNorm.error;
        EXPECT_EQ(enNorm.output, "Hello, world! This is(test).");
    }

    // 7. regex_replace (捕获组替换 + 异常安全捕获)
    {
        const auto okRe = runSingle("regex_replace", "order-123, order-456", R"(order-(\d+))", "ID#$1");
        ASSERT_TRUE(okRe.success) << okRe.error;
        EXPECT_EQ(okRe.output, "ID#123, ID#456");

        const auto emptyRe = runSingle("regex_replace", "abc", "", "x");
        EXPECT_FALSE(emptyRe.success);
        EXPECT_EQ(emptyRe.error, "regex_pattern_empty");

        const auto invalidRe = runSingle("regex_replace", "abc", "[unclosed", "x");
        EXPECT_FALSE(invalidRe.success);
        EXPECT_NE(invalidRe.error.find("regex_error"), std::string::npos);
    }

    // 8. wrap_template (自定义模板与默认代码块)
    {
        const auto defaultWrap = runSingle("wrap_template", "print(42)");
        ASSERT_TRUE(defaultWrap.success) << defaultWrap.error;
        EXPECT_EQ(defaultWrap.output, "```\nprint(42)\n```");

        const auto customWrap = runSingle("wrap_template", "Tools3000", "", "[{{text}}] => {{text}}");
        ASSERT_TRUE(customWrap.success) << customWrap.error;
        EXPECT_EQ(customWrap.output, "[Tools3000] => Tools3000");
    }
}

TEST(WorkflowV2TypedStepsTest, FileStepsExtractNormalizeAndHashWithNistVectors) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::WorkflowDefinition;
    using tools3000::core::WinUtils;

    std::error_code ec;
    const auto tmpDir = std::filesystem::temp_directory_path(ec) /
                        (L"t3k_wf_v2_file_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
                         std::to_wstring(GetTickCount64()));
    ASSERT_TRUE(std::filesystem::create_directories(tmpDir, ec) || std::filesystem::is_directory(tmpDir, ec));
    struct ScopedDirCleanup {
        std::filesystem::path dir;
        ~ScopedDirCleanup() {
            std::error_code e;
            std::filesystem::remove_all(dir, e);
        }
    } cleanup{tmpDir};

    const auto fileAbc = tmpDir / L"sample_abc.txt";
    const auto fileEmpty = tmpDir / L"empty.bin";
    {
        std::ofstream ofs(fileAbc, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.is_open());
        ofs.write("abc", 3);
    }
    {
        std::ofstream ofs(fileEmpty, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.is_open());
    }

    const std::string pathAbcUtf8 = WinUtils::pathToUtf8(fileAbc);
    const std::string pathEmptyUtf8 = WinUtils::pathToUtf8(fileEmpty);
    const std::string multiPaths = "\"" + pathAbcUtf8 + "\"\r\n\r\n" + pathEmptyUtf8;

    auto& engine = ActionPipelineEngine::instance();
    WorkflowDefinition wf;
    wf.id = "workflow.file_v2";
    wf.name = "File V2";
    wf.inputSource = "selected_files";

    // file_extract_paths
    wf.steps = {"file_extract_paths"};
    const auto pathsRes = engine.runTextSteps(wf, multiPaths);
    ASSERT_TRUE(pathsRes.success) << pathsRes.error;
    EXPECT_EQ(pathsRes.output, pathAbcUtf8 + "\n" + pathEmptyUtf8);

    // file_extract_names
    wf.steps = {"file_extract_names"};
    const auto namesRes = engine.runTextSteps(wf, multiPaths);
    ASSERT_TRUE(namesRes.success) << namesRes.error;
    EXPECT_EQ(namesRes.output, "sample_abc.txt\nempty.bin");

    // file_sha256 (NIST FIPS 180-4 向量: "abc" 与 "")
    wf.steps = {"file_sha256"};
    const auto shaSingle = engine.runTextSteps(wf, pathAbcUtf8);
    ASSERT_TRUE(shaSingle.success) << shaSingle.error;
    EXPECT_EQ(shaSingle.output, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

    const auto shaMulti = engine.runTextSteps(wf, multiPaths);
    ASSERT_TRUE(shaMulti.success) << shaMulti.error;
    EXPECT_EQ(
        shaMulti.output,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  sample_abc.txt\n"
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  empty.bin");

    // file_md5 (RFC 1321 向量: "abc" 与 "")
    wf.steps = {"file_md5"};
    const auto md5Single = engine.runTextSteps(wf, pathAbcUtf8);
    ASSERT_TRUE(md5Single.success) << md5Single.error;
    EXPECT_EQ(md5Single.output, "900150983cd24fb0d6963f7d28e17f72");

    const auto md5Multi = engine.runTextSteps(wf, multiPaths);
    ASSERT_TRUE(md5Multi.success) << md5Multi.error;
    EXPECT_EQ(
        md5Multi.output,
        "900150983cd24fb0d6963f7d28e17f72  sample_abc.txt\n"
        "d41d8cd98f00b204e9800998ecf8427e  empty.bin");

    // 不存在路径返回明确错误码
    const auto missingRes = engine.runTextSteps(wf, WinUtils::pathToUtf8(tmpDir / L"does_not_exist.dat"));
    EXPECT_FALSE(missingRes.success);
    EXPECT_EQ(missingRes.error, "file_not_found_or_unreadable");
}

TEST(WorkflowV2TypedStepsTest, JsonRoundTripPersistenceAndCapabilitiesCatalog) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::WorkflowDefinition;

    auto& engine = ActionPipelineEngine::instance();

    // 1. normalizeMouseDragTrigger 规范化与非法值拒绝
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("  Alt + Right "), "alt+right");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("CTRL+RIGHT"), "ctrl+right");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("shift+right"), "shift+right");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("Alt+Ctrl+Left"), "ctrl+alt+left");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("X1"), "x1");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("mouse5"), "x2");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger(""), "");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("left"), "");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("right"), "");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("win+right"), "");

    // 2. WorkflowDefinition 2.0 JSON 序列化往返 + 旧版 JSON 100% 向后兼容
    WorkflowDefinition wf;
    wf.id = "workflow.v2_roundtrip_test";
    wf.name = "V2 Region Flow";
    wf.description = "Region OCR -> regex -> wrap";
    wf.inputSource = "region_capture";
    wf.steps = {"ocr_extract", "clean_newlines", "regex_replace", "wrap_template"};
    wf.outputAction = "open_translator";
    wf.targetLang = "en";
    wf.mouseDragTrigger = "Alt+Right";
    wf.stepPattern = R"(\s+)";
    wf.stepReplacement = "```text\n{{text}}\n```";

    const auto serialized = ActionPipelineEngine::workflowToJson(wf);
    EXPECT_EQ(serialized.value("mouseDragTrigger", ""), "alt+right");
    EXPECT_EQ(serialized.value("stepPattern", ""), R"(\s+)");
    EXPECT_EQ(serialized.value("stepReplacement", ""), "```text\n{{text}}\n```");

    const auto restored = ActionPipelineEngine::workflowFromJson(serialized);
    EXPECT_EQ(restored.id, wf.id);
    EXPECT_EQ(restored.steps, wf.steps);
    EXPECT_EQ(restored.outputAction, "open_translator");
    EXPECT_EQ(restored.mouseDragTrigger, "alt+right");
    EXPECT_EQ(restored.stepPattern, wf.stepPattern);
    EXPECT_EQ(restored.stepReplacement, wf.stepReplacement);

    const nlohmann::json legacyObj = {
        {"id", "workflow.legacy_v1"},
        {"name", "Legacy V1"},
        {"input", "selected_text"},
        {"steps", {"trim_text"}},
        {"output", "copy_clipboard"},
    };
    const auto legacyRestored = ActionPipelineEngine::workflowFromJson(legacyObj);
    EXPECT_EQ(legacyRestored.mouseDragTrigger, "");
    EXPECT_EQ(legacyRestored.stepPattern, "");
    EXPECT_EQ(legacyRestored.stepReplacement, "");

    // 3. saveUserWorkflow 整节持久化落盘与重读往返（使用隔离临时配置目录，验证字段更新与清空不留残留）
    {
        auto& cfg = tools3000::core::ConfigManager::instance();
        const auto prevCfgPath = cfg.configFilePath();
        std::error_code ec;
        const auto cfgTmpDir = std::filesystem::temp_directory_path(ec) /
                               (L"t3k_wf_v2_cfg_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
                                std::to_wstring(GetTickCount64()));
        std::filesystem::remove_all(cfgTmpDir, ec);
        std::filesystem::create_directories(cfgTmpDir, ec);
        ASSERT_TRUE(cfg.initialize(cfgTmpDir));
        struct ScopedConfigRestore {
            std::filesystem::path prevPath;
            std::filesystem::path tmpDir;
            ~ScopedConfigRestore() {
                if (!prevPath.empty()) {
                    (void)tools3000::core::ConfigManager::instance().initialize(prevPath.parent_path());
                } else {
                    tools3000::core::ConfigManager::instance().shutdown();
                }
                std::error_code rmEc;
                std::filesystem::remove_all(tmpDir, rmEc);
            }
        } cfgGuard{prevCfgPath, cfgTmpDir};

        std::string err;
        ASSERT_TRUE(engine.saveUserWorkflow(wf, err)) << err;
        ASSERT_TRUE(cfg.flush());
        ASSERT_TRUE(cfg.initialize(cfgTmpDir));
        WorkflowDefinition loaded;
        ASSERT_TRUE(engine.findWorkflowById(wf.id, loaded));
        EXPECT_EQ(loaded.mouseDragTrigger, "alt+right");
        EXPECT_EQ(loaded.stepPattern, R"(\s+)");
        EXPECT_EQ(loaded.stepReplacement, "```text\n{{text}}\n```");

        wf.mouseDragTrigger.clear();
        wf.stepPattern.clear();
        wf.stepReplacement.clear();
        ASSERT_TRUE(engine.saveUserWorkflow(wf, err)) << err;
        ASSERT_TRUE(cfg.flush());
        ASSERT_TRUE(cfg.initialize(cfgTmpDir));
        ASSERT_TRUE(engine.findWorkflowById(wf.id, loaded));
        EXPECT_TRUE(loaded.mouseDragTrigger.empty());
        EXPECT_TRUE(loaded.stepPattern.empty());
        EXPECT_TRUE(loaded.stepReplacement.empty());
        EXPECT_TRUE(engine.deleteUserWorkflow(wf.id));
        EXPECT_FALSE(engine.findWorkflowById(wf.id, loaded));
    }

    // 4. getCapabilitiesJson 返回完整强类型清单与 mouseDragTriggers
    const auto caps = engine.getCapabilitiesJson();
    ASSERT_TRUE(caps.is_object());
    ASSERT_TRUE(caps.contains("steps") && caps["steps"].is_array());
    ASSERT_TRUE(caps.contains("outputs") && caps["outputs"].is_array());
    ASSERT_TRUE(caps.contains("mouseDragTriggers") && caps["mouseDragTriggers"].is_array());

    auto hasStepWithTypes = [&](const char* id, const char* inType, const char* outType) {
        for (const auto& s : caps["steps"]) {
            if (s.value("id", "") == id &&
                s.value("inputType", "") == inType &&
                s.value("outputType", "") == outType) {
                return true;
            }
        }
        return false;
    };
    EXPECT_TRUE(hasStepWithTypes("json_format", "text", "text"));
    EXPECT_TRUE(hasStepWithTypes("regex_replace", "text", "text"));
    EXPECT_TRUE(hasStepWithTypes("file_sha256", "files", "text"));
    EXPECT_TRUE(hasStepWithTypes("file_md5", "files", "text"));
    EXPECT_TRUE(hasStepWithTypes("ocr_extract", "image", "text"));
    EXPECT_TRUE(hasStepWithTypes("ocr_vlm", "image", "text"));
    EXPECT_TRUE(hasStepWithTypes("image_translate", "image", "image"));
    EXPECT_TRUE(hasStepWithTypes("qr_decode", "image", "text"));
    EXPECT_TRUE(hasStepWithTypes("image_copy", "image", "image"));
    EXPECT_TRUE(hasStepWithTypes("image_save", "image", "image"));

    auto hasOutput = [&](const char* id) {
        for (const auto& o : caps["outputs"]) {
            if (o.value("id", "") == id) return true;
        }
        return false;
    };
    EXPECT_TRUE(hasOutput("save_file"));
    EXPECT_TRUE(hasOutput("open_translator"));
    EXPECT_TRUE(hasOutput("silent"));

    const auto triggers = caps["mouseDragTriggers"].get<std::vector<std::string>>();
    EXPECT_GE(triggers.size(), 10u);
    for (const char* t : {"", "alt+left", "alt+right", "ctrl+right", "shift+right", "ctrl+alt+left", "middle", "alt+middle", "x1", "x2"}) {
        EXPECT_NE(std::find(triggers.begin(), triggers.end(), t), triggers.end());
    }
    ASSERT_TRUE(caps.contains("mouseDragModifiers") && caps["mouseDragModifiers"].is_array());
    ASSERT_TRUE(caps.contains("mouseDragButtons") && caps["mouseDragButtons"].is_array());
    EXPECT_EQ(caps["mouseDragModifiers"].get<std::vector<std::string>>(),
              (std::vector<std::string>{"ctrl", "alt", "shift"}));
    EXPECT_EQ(caps["mouseDragButtons"].get<std::vector<std::string>>(),
              (std::vector<std::string>{"left", "right", "middle", "x1", "x2"}));
}

TEST(WorkflowV2TypedStepsTest, Issue404PreciseFailureToastAndSuperPanelBuiltinsIpcContract) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ConfigManager;
    using tools3000::core::MessageBridge;
    using tools3000::core::TextTransformResult;
    using tools3000::ui::InPlaceTextReplacer;
    using tools3000::ui::NativeSuperPanelHost;

    // 1. 告别误报「静默翻译失败」：外部脚本与 Lua 失败必须优先展示真实错误/stderr/退出码
    {
        TextTransformResult scriptErr;
        scriptErr.success = false;
        scriptErr.error = "external_script_failed: SyntaxError: unexpected token";
        scriptErr.stderrOutput = "SyntaxError: unexpected token at line 3";
        scriptErr.exitCode = 2;
        scriptErr.failedStep = "external_script";

        const std::wstring zhToast = InPlaceTextReplacer::formatTransformFailureToastW(scriptErr, false, true);
        EXPECT_NE(zhToast.find(L"外部脚本执行失败"), std::wstring::npos);
        EXPECT_NE(zhToast.find(L"SyntaxError"), std::wstring::npos);
        EXPECT_NE(zhToast.find(L"exit 2"), std::wstring::npos);
        EXPECT_EQ(zhToast.find(L"静默翻译失败"), std::wstring::npos);

        const std::wstring enToast = InPlaceTextReplacer::formatTransformFailureToastW(scriptErr, false, false);
        EXPECT_NE(enToast.find(L"External script failed"), std::wstring::npos);
        EXPECT_NE(enToast.find(L"SyntaxError"), std::wstring::npos);
    }

    {
        TextTransformResult badPathErr;
        badPathErr.success = false;
        badPathErr.error = "invalid_interpreter_path";
        badPathErr.failedStep = "external_script";
        const std::wstring msg = InPlaceTextReplacer::formatTransformFailureToastW(badPathErr, false, true);
        EXPECT_NE(msg.find(L"自定义解释器路径无效"), std::wstring::npos);
        EXPECT_EQ(msg.find(L"静默翻译失败"), std::wstring::npos);
    }

    {
        TextTransformResult luaErr;
        luaErr.success = false;
        luaErr.error = "lua_runtime_error: attempt to index nil";
        luaErr.failedStep = "lua_inline";
        const std::wstring msg = InPlaceTextReplacer::formatTransformFailureToastW(luaErr, false, true);
        EXPECT_NE(msg.find(L"Lua 脚本执行失败"), std::wstring::npos);
        EXPECT_NE(msg.find(L"attempt to index nil"), std::wstring::npos);
    }

    // 仅在纯翻译场景且错误详情为空时才回退通用翻译失败提示
    {
        TextTransformResult emptyErr;
        emptyErr.success = false;
        const std::wstring trFallback = InPlaceTextReplacer::formatTransformFailureToastW(emptyErr, true, true);
        EXPECT_FALSE(trFallback.empty());
        const std::wstring wfFallback = InPlaceTextReplacer::formatTransformFailureToastW(emptyErr, false, true);
        EXPECT_NE(wfFallback, trFallback);
    }

    // 2. NativeSuperPanelHost 注册的 workflow.dryRun 与 workflow.setSuperPanelBuiltins IPC 端到端契约
    {
        auto& cfg = ConfigManager::instance();
        const auto prevCfgPath = cfg.configFilePath();
        std::error_code ec;
        const auto cfgTmpDir = std::filesystem::temp_directory_path(ec) /
                               (L"t3k_issue404_sp_ipc_" + std::to_wstring(GetCurrentProcessId()));
        std::filesystem::remove_all(cfgTmpDir, ec);
        std::filesystem::create_directories(cfgTmpDir, ec);
        ASSERT_TRUE(cfg.initialize(cfgTmpDir));
        struct ScopedCleanup {
            std::filesystem::path prevPath;
            std::filesystem::path tmpDir;
            ~ScopedCleanup() {
                NativeSuperPanelHost::instance().destroy();
                if (!prevPath.empty()) {
                    (void)ConfigManager::instance().initialize(prevPath.parent_path());
                } else {
                    ConfigManager::instance().shutdown();
                }
                std::error_code rmEc;
                std::filesystem::remove_all(tmpDir, rmEc);
            }
        } cleanup{prevCfgPath, cfgTmpDir};

        NativeSuperPanelHost::instance().initialize();
        auto& bridge = MessageBridge::instance();
        ASSERT_TRUE(bridge.hasHandler("workflow.dryRun"));
        ASSERT_TRUE(bridge.hasHandler("workflow.setSuperPanelBuiltins"));

        const auto setResp = bridge.invokeHandler(
            "workflow.setSuperPanelBuiltins",
            nlohmann::json{{"hiddenBuiltinIds", {"sp.tool.todo", "sp.ctx.quick_translate"}}});
        ASSERT_TRUE(setResp.value("success", false));
        ASSERT_TRUE(setResp.contains("hiddenBuiltinIds") && setResp["hiddenBuiltinIds"].is_array());
        EXPECT_EQ(setResp["hiddenBuiltinIds"].size(), 2u);
        ASSERT_TRUE(setResp.contains("superPanelBuiltins") && setResp["superPanelBuiltins"].is_array());

        const auto dryResp = bridge.invokeHandler(
            "workflow.dryRun",
            nlohmann::json{
                {"steps", {"trim_text", "to_snake_case"}},
                {"sampleInput", "  SuperPanelBuiltinTest  "},
            });
        ASSERT_TRUE(dryResp.value("success", false));
        EXPECT_EQ(dryResp.value("output", ""), "super_panel_builtin_test");
        EXPECT_EQ(dryResp.value("exitCode", -1), 0);
        EXPECT_EQ(dryResp.value("failedStep", "x"), "");
        EXPECT_TRUE(dryResp.contains("stderr"));
        EXPECT_TRUE(dryResp.contains("elapsedMs"));
    }
}

TEST(RegionDragTriggerMachineTest, ParseMouseDragTriggerCoversAllValidAndRejectsInvalid) {
    using tools3000::ui::MouseDragButton;
    using tools3000::ui::ParsedMouseDragTrigger;
    using tools3000::ui::parseMouseDragTrigger;

    EXPECT_EQ(parseMouseDragTrigger("alt+left"), (ParsedMouseDragTrigger{false, true, false, MouseDragButton::Left}));
    EXPECT_EQ(parseMouseDragTrigger("ctrl+left"), (ParsedMouseDragTrigger{true, false, false, MouseDragButton::Left}));
    EXPECT_EQ(parseMouseDragTrigger("shift+left"), (ParsedMouseDragTrigger{false, false, true, MouseDragButton::Left}));
    EXPECT_EQ(parseMouseDragTrigger("alt+right"), (ParsedMouseDragTrigger{false, true, false, MouseDragButton::Right}));
    EXPECT_EQ(parseMouseDragTrigger("  ALT + RIGHT "), (ParsedMouseDragTrigger{false, true, false, MouseDragButton::Right}));
    EXPECT_EQ(parseMouseDragTrigger("ctrl+right"), (ParsedMouseDragTrigger{true, false, false, MouseDragButton::Right}));
    EXPECT_EQ(parseMouseDragTrigger("shift+right"), (ParsedMouseDragTrigger{false, false, true, MouseDragButton::Right}));
    EXPECT_EQ(parseMouseDragTrigger("ctrl+alt+left"), (ParsedMouseDragTrigger{true, true, false, MouseDragButton::Left}));
    EXPECT_EQ(parseMouseDragTrigger("alt+ctrl+left"), (ParsedMouseDragTrigger{true, true, false, MouseDragButton::Left}));
    EXPECT_EQ(parseMouseDragTrigger("shift+alt+ctrl+lbutton"), (ParsedMouseDragTrigger{true, true, true, MouseDragButton::Left}));
    EXPECT_EQ(parseMouseDragTrigger("middle"), (ParsedMouseDragTrigger{false, false, false, MouseDragButton::Middle}));
    EXPECT_EQ(parseMouseDragTrigger("alt+middle"), (ParsedMouseDragTrigger{false, true, false, MouseDragButton::Middle}));
    EXPECT_EQ(parseMouseDragTrigger("x1"), (ParsedMouseDragTrigger{false, false, false, MouseDragButton::X1}));
    EXPECT_EQ(parseMouseDragTrigger("x2"), (ParsedMouseDragTrigger{false, false, false, MouseDragButton::X2}));
    EXPECT_EQ(parseMouseDragTrigger("alt+x1"), (ParsedMouseDragTrigger{false, true, false, MouseDragButton::X1}));

    for (const char* invalid : {"", "none", "off", "left", "right", "lbutton", "mouse2", "win+right", "alt+left+right", "ctrl+alt", "alt+", "foo+bar"}) {
        EXPECT_FALSE(parseMouseDragTrigger(invalid).isValid()) << "should reject: " << invalid;
    }
}

TEST(RegionDragTriggerMachineTest, DeadzonePassthroughDragActivationEscCancelAndExactCommitRect) {
    using tools3000::ui::MouseDragButton;
    using tools3000::ui::RegionDragAction;
    using tools3000::ui::RegionDragModifierSnapshot;
    using tools3000::ui::RegionDragRule;
    using tools3000::ui::RegionDragState;
    using tools3000::ui::RegionDragTriggerMachine;
    using tools3000::ui::parseMouseDragTrigger;

    RegionDragTriggerMachine machine;
    RegionDragRule ruleAltRight{};
    ruleAltRight.workflowId = "preset.capture_translate";
    ruleAltRight.displayName = "Region Translate";
    ruleAltRight.triggerSpec = "alt+right";
    ruleAltRight.parsed = parseMouseDragTrigger("alt+right");

    RegionDragRule ruleX1{};
    ruleX1.workflowId = "preset.capture_ocr_copy";
    ruleX1.displayName = "Region OCR";
    ruleX1.triggerSpec = "x1";
    ruleX1.parsed = parseMouseDragTrigger("x1");

    machine.setRules({ruleAltRight, ruleX1});
    ASSERT_TRUE(machine.hasRules());
    EXPECT_EQ(machine.state(), RegionDragState::Idle);

    // 1. 普通右键无修饰键不拦截（保持 Idle）
    {
        const auto res = machine.onMouseEvent(WM_RBUTTONDOWN, POINT{100, 100}, 0, {false, false, false}, 1.0f);
        EXPECT_EQ(res.action, RegionDragAction::None);
        EXPECT_FALSE(res.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 2. Alt+右键按下进入 Armed，位移 < 12px 松手返回 PassthroughClick 不误触
    {
        const RegionDragModifierSnapshot altOnly{false, true, false};
        const auto down = machine.onMouseEvent(WM_RBUTTONDOWN, POINT{200, 200}, 0, altOnly, 1.0f);
        EXPECT_EQ(down.action, RegionDragAction::ConsumedSilent);
        EXPECT_TRUE(down.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Armed);

        // 位移 (8, 7) => dist = 10.63px < 12px
        const auto moveSmall = machine.onMouseEvent(WM_MOUSEMOVE, POINT{208, 207}, 0, altOnly, 1.0f);
        EXPECT_EQ(moveSmall.action, RegionDragAction::None);
        EXPECT_EQ(machine.state(), RegionDragState::Armed);

        const auto upSmall = machine.onMouseEvent(WM_RBUTTONUP, POINT{208, 207}, 0, altOnly, 1.0f);
        EXPECT_EQ(upSmall.action, RegionDragAction::PassthroughClick);
        EXPECT_EQ(upSmall.passthroughButton, MouseDragButton::Right);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 3. 200% 高 DPI 下死区缩放为 24px：20px 仍透传，24px 激活拖拽
    {
        const RegionDragModifierSnapshot altOnly{false, true, false};
        (void)machine.onMouseEvent(WM_RBUTTONDOWN, POINT{100, 100}, 0, altOnly, 2.0f);
        const auto move20 = machine.onMouseEvent(WM_MOUSEMOVE, POINT{120, 100}, 0, altOnly, 2.0f);
        EXPECT_EQ(move20.action, RegionDragAction::None);
        EXPECT_EQ(machine.state(), RegionDragState::Armed);

        const auto move24 = machine.onMouseEvent(WM_MOUSEMOVE, POINT{124, 100}, 0, altOnly, 2.0f);
        EXPECT_EQ(move24.action, RegionDragAction::StartVisual);
        EXPECT_EQ(machine.state(), RegionDragState::Dragging);

        // 按 Esc 立即取消并复位 Idle
        const auto cancelled = machine.onCancelKey();
        EXPECT_EQ(cancelled.action, RegionDragAction::CancelVisual);
        EXPECT_TRUE(cancelled.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 4. 拖拽 >= 12px 反向向左上拉框松手，产出精确规范化 RECT 与绑定 workflowId
    {
        const RegionDragModifierSnapshot altOnly{false, true, false};
        (void)machine.onMouseEvent(WM_RBUTTONDOWN, POINT{500, 420}, 0, altOnly, 1.0f);
        const auto start = machine.onMouseEvent(WM_MOUSEMOVE, POINT{480, 400}, 0, altOnly, 1.0f);
        EXPECT_EQ(start.action, RegionDragAction::StartVisual);
        EXPECT_EQ(start.workflowId, "preset.capture_translate");
        EXPECT_EQ(machine.state(), RegionDragState::Dragging);

        const auto upd = machine.onMouseEvent(WM_MOUSEMOVE, POINT{180, 160}, 0, altOnly, 1.0f);
        EXPECT_EQ(upd.action, RegionDragAction::UpdateVisual);
        EXPECT_EQ(upd.regionRect.left, 180);
        EXPECT_EQ(upd.regionRect.top, 160);
        EXPECT_EQ(upd.regionRect.right, 500);
        EXPECT_EQ(upd.regionRect.bottom, 420);

        const auto commit = machine.onMouseEvent(WM_RBUTTONUP, POINT{180, 160}, 0, altOnly, 1.0f);
        EXPECT_EQ(commit.action, RegionDragAction::CommitRegion);
        EXPECT_TRUE(commit.consumeEvent);
        EXPECT_EQ(commit.workflowId, "preset.capture_translate");
        EXPECT_EQ(commit.regionRect.left, 180);
        EXPECT_EQ(commit.regionRect.top, 160);
        EXPECT_EQ(commit.regionRect.right, 500);
        EXPECT_EQ(commit.regionRect.bottom, 420);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 5. X1 侧键拖拽命中对应 workflowId；拖框中按左键立即取消
    {
        const DWORD x1Data = static_cast<DWORD>(XBUTTON1) << 16;
        const RegionDragModifierSnapshot noMods{false, false, false};
        const auto down = machine.onMouseEvent(WM_XBUTTONDOWN, POINT{50, 60}, x1Data, noMods, 1.0f);
        EXPECT_EQ(down.action, RegionDragAction::ConsumedSilent);
        const auto start = machine.onMouseEvent(WM_MOUSEMOVE, POINT{150, 180}, 0, noMods, 1.0f);
        EXPECT_EQ(start.action, RegionDragAction::StartVisual);
        EXPECT_EQ(start.workflowId, "preset.capture_ocr_copy");

        const auto cancelByOtherBtn = machine.onMouseEvent(WM_LBUTTONDOWN, POINT{150, 180}, 0, noMods, 1.0f);
        EXPECT_EQ(cancelByOtherBtn.action, RegionDragAction::CancelVisual);
        EXPECT_TRUE(cancelByOtherBtn.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 6. 验证 MouseHook::setRegionDragInterceptor 槽位零开销挂接与测试注入直通
    {
        int hits = 0;
        auto& hook = tools3000::core::MouseHook::instance();
        hook.setPaused(false);
        hook.setFullscreenSuspended(false);
        hook.setRegionDragInterceptor([&hits](int, WPARAM wParam, const MSLLHOOKSTRUCT&) -> bool {
            if (wParam == WM_RBUTTONDOWN) {
                ++hits;
                return true;
            }
            return false;
        });
        MSLLHOOKSTRUCT ev{};
        ev.pt = POINT{10, 20};
        EXPECT_TRUE(hook.injectRawEventForTesting(HC_ACTION, WM_RBUTTONDOWN, ev));
        EXPECT_EQ(hits, 1);
        hook.setRegionDragInterceptor(nullptr);
        EXPECT_FALSE(hook.injectRawEventForTesting(HC_ACTION, WM_RBUTTONDOWN, ev));
        EXPECT_EQ(hits, 1);
    }
}

TEST(ResilienceHungWindowAntiBlockingTest, UiReplacerAndSuperPanelNeverBlockOnHungTargetWindow) {
    HANDLE readyEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    HANDLE releaseEv = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    ASSERT_NE(readyEv, nullptr);
    ASSERT_NE(releaseEv, nullptr);

    std::atomic<HWND> hungHwnd{nullptr};
    std::thread hungThread([&]() {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"Tools3000ResilienceHungUiStubClass";
        RegisterClassExW(&wc);

        HWND h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wc.lpszClassName,
            L"Hung UI Target Stub",
            WS_OVERLAPPEDWINDOW,
            -30000, -30000, 320, 200,
            nullptr, nullptr, wc.hInstance, nullptr);
        hungHwnd.store(h, std::memory_order_release);
        SetEvent(readyEv);
        WaitForSingleObject(releaseEv, 10000);
        if (h && IsWindow(h)) {
            DestroyWindow(h);
        }
        UnregisterClassW(wc.lpszClassName, wc.hInstance);
    });

    ASSERT_EQ(WaitForSingleObject(readyEv, 3000), WAIT_OBJECT_0);
    HWND target = hungHwnd.load(std::memory_order_acquire);
    ASSERT_NE(target, nullptr);

    const auto start = std::chrono::steady_clock::now();
    bool confirmedRo = false;
    (void)tools3000::ui::InPlaceTextReplacer::probeFocusedControlEditable(nullptr, &confirmedRo);
    const auto snap = tools3000::ui::NativeSuperPanelHost::captureContextSnapshot(
        POINT{100, 100}, target, false);
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - start).count();

    SetEvent(releaseEv);
    hungThread.join();
    CloseHandle(readyEv);
    CloseHandle(releaseEv);

    EXPECT_FALSE(snap.foregroundProcess.empty());
    EXPECT_LT(elapsedMs, 800)
        << "UI/SuperPanel context probes must never stall on a real hung Win32 window (elapsed="
        << elapsedMs << "ms)";
}

extern "C" {
uint64_t t3k_clip_add_item(
    uint8_t kind,
    const char* text_utf8,
    const char* image_file_utf8,
    uint32_t image_width,
    uint32_t image_height,
    const char* content_hash_utf8,
    const char* source_app_utf8,
    uint64_t byte_size,
    uint32_t max_items,
    uint32_t max_days,
    const char* html_file_utf8,
    const char* rtf_file_utf8);
int32_t t3k_clip_touch_item(void* handle, uint64_t id, uint64_t now_ms);
}

TEST(ClipboardPopupPolicyTest, OverlayNavResolvesAltArrowAndAltHomeForPinReorderWithAltMenuSuppressed) {
    using tools3000::ui::ClipboardPopupPolicy;

    const auto up = ClipboardPopupPolicy::resolveOverlayNavCommand(VK_UP, false, true, false, false, false);
    ASSERT_TRUE(up.valid());
    EXPECT_STREQ(up.navKey, "PinMoveUp");
    EXPECT_FALSE(up.needInteractiveFocus);
    EXPECT_TRUE(up.suppressAltMenu);

    const auto down = ClipboardPopupPolicy::resolveOverlayNavCommand(VK_DOWN, false, true, false, false, true);
    ASSERT_TRUE(down.valid());
    EXPECT_STREQ(down.navKey, "PinMoveDown");
    EXPECT_FALSE(down.needInteractiveFocus);
    EXPECT_TRUE(down.suppressAltMenu);

    const auto top = ClipboardPopupPolicy::resolveOverlayNavCommand(VK_HOME, false, true, false, false, true);
    ASSERT_TRUE(top.valid());
    EXPECT_STREQ(top.navKey, "PinMoveTop");
    EXPECT_FALSE(top.needInteractiveFocus);
    EXPECT_TRUE(top.suppressAltMenu);

    // 带 Ctrl / Shift / Win 修饰键严禁误触置顶调序
    EXPECT_FALSE(ClipboardPopupPolicy::resolveOverlayNavCommand(VK_UP, true, true, false, false, false).valid());
    EXPECT_FALSE(ClipboardPopupPolicy::resolveOverlayNavCommand(VK_DOWN, false, true, true, false, false).valid());
    EXPECT_FALSE(ClipboardPopupPolicy::resolveOverlayNavCommand(VK_HOME, false, true, false, true, false).valid());
}

TEST(ClipboardPinOrderBridgeTest, MoveAndReorderPinnedItemsPersistAcrossRestartAndStayStableOnReuse) {
    using tools3000::clipboard::ClipboardManager;

    const auto tempDir = std::filesystem::temp_directory_path() /
                         (L"tools3000_clip_pin_order_ffi_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);

    auto& mgr = ClipboardManager::instance();
    mgr.shutdown();

    struct CleanupGuard {
        std::filesystem::path dir;
        ~CleanupGuard() {
            ClipboardManager::instance().shutdown();
            std::error_code ignoreEc;
            std::filesystem::remove_all(dir, ignoreEc);
        }
    } guard{tempDir};

    auto extractPinnedIds = [&mgr]() -> std::vector<uint64_t> {
        const auto res = mgr.queryItems("", "pinned", 50, 0, "", false);
        std::vector<uint64_t> ids;
        if (res.is_object() && res.contains("items") && res["items"].is_array()) {
            for (const auto& it : res["items"]) {
                ids.push_back(it.value("id", static_cast<uint64_t>(0)));
            }
        }
        return ids;
    };

    ASSERT_TRUE(mgr.initialize(GetModuleHandleW(nullptr), tempDir, /*deferDiskLoad=*/false));
    const uint64_t id1 = t3k_clip_add_item(0, "Pin FFI Alpha", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
    const uint64_t id2 = t3k_clip_add_item(0, "Pin FFI Beta", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
    const uint64_t id3 = t3k_clip_add_item(0, "Pin FFI Gamma", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
    ASSERT_GT(id1, 0u);
    ASSERT_GT(id2, 0u);
    ASSERT_GT(id3, 0u);

    EXPECT_EQ(mgr.togglePin(id1), 1);
    EXPECT_EQ(mgr.togglePin(id2), 1);
    EXPECT_EQ(mgr.togglePin(id3), 1);
    EXPECT_EQ(extractPinnedIds(), (std::vector<uint64_t>{id3, id2, id1}));

    // 1. 一键移至最顶：把末位 id1 移至第 1 位 -> [id1, id3, id2]
    EXPECT_TRUE(mgr.movePinnedItem(id1, -2, {id3, id2, id1}));
    EXPECT_EQ(extractPinnedIds(), (std::vector<uint64_t>{id1, id3, id2}));

    // 2. 下移一位：id1 下移 -> [id3, id1, id2]
    EXPECT_TRUE(mgr.movePinnedItem(id1, 1, {id1, id3, id2}));
    EXPECT_EQ(extractPinnedIds(), (std::vector<uint64_t>{id3, id1, id2}));

    // 3. 拖拽跨多位重排：id2 拖到 id3 之前 -> [id2, id3, id1]
    EXPECT_TRUE(mgr.reorderPinnedItem(id2, id3, /*insertAfter=*/false));
    EXPECT_EQ(extractPinnedIds(), (std::vector<uint64_t>{id2, id3, id1}));

    // 4. 复用/触达已置顶的 id1（模拟粘贴或再次复制命中），顺序必须纹丝不动
    EXPECT_EQ(t3k_clip_touch_item(nullptr, id1, 0), 1);
    EXPECT_EQ(t3k_clip_add_item(0, "Pin FFI Alpha", "", 0, 0, "", "Code.exe", 0, 100, 30, "", ""), id1);
    EXPECT_EQ(extractPinnedIds(), (std::vector<uint64_t>{id2, id3, id1}));

    // 5. 模拟进程重启：关闭并重新初始化同一数据目录，验证顺序 100% 持久化保持
    mgr.shutdown();
    ASSERT_TRUE(mgr.initialize(GetModuleHandleW(nullptr), tempDir, /*deferDiskLoad=*/false));
    EXPECT_EQ(extractPinnedIds(), (std::vector<uint64_t>{id2, id3, id1}));
}

// ─────────────────────────────────────────────────────────────────────────────
// Domain 2: 正交修饰键 + 鼠标键直框协议、Alt+左键/中键状态机与预设黑名单/独占去重单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(RegionDragTriggerOrthogonalTest, NormalizeMouseDragTriggerFullOrthogonalMatrixAndGuardrails) {
    using tools3000::core::ActionPipelineEngine;

    // 1. 大小写、空白、别名、修饰键乱序规范化与自动去重
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("Alt + Ctrl + LButton"), "ctrl+alt+left");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("ALT+LEFT"), "alt+left");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("shift + menu + control + mouse1"), "ctrl+alt+shift+left");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("alt+alt+left"), "alt+left");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("Shift + Ctrl + RButton"), "ctrl+shift+right");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("Control + Mouse2"), "ctrl+right");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("Mouse3"), "middle");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("  mbutton "), "middle");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("Alt + Middle"), "alt+middle");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("ctrl+shift+mbutton"), "ctrl+shift+middle");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("XButton1"), "x1");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("alt + mouse4"), "alt+x1");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("XButton2"), "x2");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("shift+mouse5"), "shift+x2");

    // 2. 特殊关闭值返回空串
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger(""), "");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("   "), "");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger("none"), "");
    EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger(" OFF "), "");

    // 3. 硬性安全护栏：裸左键 / 裸右键绝对拒绝，防劫持系统拖选与右键菜单
    for (const char* bare : {"left", "LEFT", "lbutton", "mouse1", "right", "RIGHT", "rbutton", "mouse2"}) {
        EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger(bare), "") << "must reject bare button: " << bare;
    }

    // 4. 非法 token、缺失或重复鼠标键、空片段一律拒绝
    for (const char* invalid : {
             "win+left",
             "ctrl+alt",
             "alt+left+right",
             "alt+left+left",
             "x1+x2",
             "alt+",
             "+left",
             "alt++left",
             "alt left",
             "alt+none",
             "unknown+middle"}) {
        EXPECT_EQ(ActionPipelineEngine::normalizeMouseDragTrigger(invalid), "") << "must reject invalid: " << invalid;
    }
}

TEST(RegionDragTriggerOrthogonalTest, AltLeftDragTapCancelBlacklistAndMiddleDragLifecycle) {
    using tools3000::ui::MouseDragButton;
    using tools3000::ui::RegionDragAction;
    using tools3000::ui::RegionDragModifierSnapshot;
    using tools3000::ui::RegionDragRule;
    using tools3000::ui::RegionDragState;
    using tools3000::ui::RegionDragTriggerMachine;
    using tools3000::ui::parseMouseDragTrigger;

    RegionDragTriggerMachine machine;

    RegionDragRule altLeftRule{};
    altLeftRule.workflowId = "preset.capture_ocr_copy";
    altLeftRule.displayName = "Region OCR";
    altLeftRule.triggerSpec = "Alt+Left";
    altLeftRule.parsed = parseMouseDragTrigger("Alt+Left");
    altLeftRule.appBlacklist = {"blender.exe", "photoshop.exe"};

    RegionDragRule middleRule{};
    middleRule.workflowId = "preset.capture_translate";
    middleRule.displayName = "Region Translate";
    middleRule.triggerSpec = "Mouse3";
    middleRule.parsed = parseMouseDragTrigger("Mouse3");

    ASSERT_TRUE(altLeftRule.parsed.isValid());
    ASSERT_TRUE(middleRule.parsed.isValid());
    machine.setRules({altLeftRule, middleRule});

    const RegionDragModifierSnapshot altOnly{false, true, false};
    const RegionDragModifierSnapshot noMods{false, false, false};

    // 1. Alt+Left 命中黑名单应用 (blender.exe / 完整路径 Photoshop.EXE) -> Idle 直接放行不消费事件
    {
        const auto blocked1 = machine.onMouseEvent(
            WM_LBUTTONDOWN, POINT{120, 120}, 0, altOnly, 1.0f, "blender.exe");
        EXPECT_EQ(blocked1.action, RegionDragAction::None);
        EXPECT_FALSE(blocked1.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);

        const auto blocked2 = machine.onMouseEvent(
            WM_LBUTTONDOWN, POINT{120, 120}, 0, altOnly, 1.0f, "C:\\Program Files\\Adobe\\Photoshop.EXE");
        EXPECT_EQ(blocked2.action, RegionDragAction::None);
        EXPECT_FALSE(blocked2.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 2. Alt+Left 轻点 (< 12 DIP) -> PassthroughClick 补发 Left 单击（不吞 VS Code Alt+点击多光标）
    {
        const auto down = machine.onMouseEvent(
            WM_LBUTTONDOWN, POINT{300, 300}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(down.action, RegionDragAction::ConsumedSilent);
        EXPECT_TRUE(down.consumeEvent);
        EXPECT_TRUE(down.usedAltModifier);
        EXPECT_EQ(machine.state(), RegionDragState::Armed);

        const auto microMove = machine.onMouseEvent(
            WM_MOUSEMOVE, POINT{305, 304}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(microMove.action, RegionDragAction::None);
        EXPECT_EQ(machine.state(), RegionDragState::Armed);

        const auto up = machine.onMouseEvent(
            WM_LBUTTONUP, POINT{305, 304}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(up.action, RegionDragAction::PassthroughClick);
        EXPECT_TRUE(up.consumeEvent);
        EXPECT_EQ(up.passthroughButton, MouseDragButton::Left);
        EXPECT_TRUE(up.usedAltModifier);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 3. Alt+Left 拖动 >= 12 DIP -> StartVisual -> UpdateVisual -> CommitRegion (usedAltModifier == true)
    {
        (void)machine.onMouseEvent(WM_LBUTTONDOWN, POINT{100, 150}, 0, altOnly, 1.0f, "Code.exe");
        const auto start = machine.onMouseEvent(WM_MOUSEMOVE, POINT{120, 170}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(start.action, RegionDragAction::StartVisual);
        EXPECT_EQ(start.workflowId, "preset.capture_ocr_copy");
        EXPECT_TRUE(start.usedAltModifier);
        EXPECT_EQ(machine.state(), RegionDragState::Dragging);

        const auto upd = machine.onMouseEvent(WM_MOUSEMOVE, POINT{420, 360}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(upd.action, RegionDragAction::UpdateVisual);
        EXPECT_TRUE(upd.usedAltModifier);
        EXPECT_EQ(upd.regionRect.left, 100);
        EXPECT_EQ(upd.regionRect.top, 150);
        EXPECT_EQ(upd.regionRect.right, 420);
        EXPECT_EQ(upd.regionRect.bottom, 360);

        const auto commit = machine.onMouseEvent(WM_LBUTTONUP, POINT{420, 360}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(commit.action, RegionDragAction::CommitRegion);
        EXPECT_TRUE(commit.consumeEvent);
        EXPECT_TRUE(commit.usedAltModifier);
        EXPECT_EQ(commit.workflowId, "preset.capture_ocr_copy");
        EXPECT_EQ(commit.regionRect.left, 100);
        EXPECT_EQ(commit.regionRect.top, 150);
        EXPECT_EQ(commit.regionRect.right, 420);
        EXPECT_EQ(commit.regionRect.bottom, 360);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 4. Alt+Left 拖拽期间按 Esc 或右键均立即 CancelVisual 且保留 usedAltModifier == true 以抑制 Alt 菜单
    {
        (void)machine.onMouseEvent(WM_LBUTTONDOWN, POINT{100, 100}, 0, altOnly, 1.0f, "Code.exe");
        (void)machine.onMouseEvent(WM_MOUSEMOVE, POINT{200, 200}, 0, altOnly, 1.0f, "Code.exe");
        const auto escCancel = machine.onCancelKey();
        EXPECT_EQ(escCancel.action, RegionDragAction::CancelVisual);
        EXPECT_TRUE(escCancel.consumeEvent);
        EXPECT_TRUE(escCancel.usedAltModifier);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);

        (void)machine.onMouseEvent(WM_LBUTTONDOWN, POINT{100, 100}, 0, altOnly, 1.0f, "Code.exe");
        (void)machine.onMouseEvent(WM_MOUSEMOVE, POINT{200, 200}, 0, altOnly, 1.0f, "Code.exe");
        const auto rightCancel = machine.onMouseEvent(WM_RBUTTONDOWN, POINT{200, 200}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(rightCancel.action, RegionDragAction::CancelVisual);
        EXPECT_TRUE(rightCancel.consumeEvent);
        EXPECT_TRUE(rightCancel.usedAltModifier);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);

        // Armed 态按中键也能干净取消并保留 usedAltModifier == true
        (void)machine.onMouseEvent(WM_LBUTTONDOWN, POINT{100, 100}, 0, altOnly, 1.0f, "Code.exe");
        const auto midCancelArmed = machine.onMouseEvent(WM_MBUTTONDOWN, POINT{102, 102}, 0, altOnly, 1.0f, "Code.exe");
        EXPECT_EQ(midCancelArmed.action, RegionDragAction::CancelVisual);
        EXPECT_TRUE(midCancelArmed.usedAltModifier);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }

    // 5. Middle 中键无修饰键拖拽不自取消 -> CommitRegion；轻点透传 Middle；拖框期间按右键正确取消
    {
        const auto down = machine.onMouseEvent(WM_MBUTTONDOWN, POINT{50, 60}, 0, noMods, 1.0f, "chrome.exe");
        EXPECT_EQ(down.action, RegionDragAction::ConsumedSilent);
        EXPECT_TRUE(down.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Armed);

        // 中键重复下发或小幅移动不得自取消
        const auto start = machine.onMouseEvent(WM_MOUSEMOVE, POINT{90, 100}, 0, noMods, 1.0f, "chrome.exe");
        EXPECT_EQ(start.action, RegionDragAction::StartVisual);
        EXPECT_EQ(start.workflowId, "preset.capture_translate");
        EXPECT_EQ(machine.state(), RegionDragState::Dragging);

        const auto commit = machine.onMouseEvent(WM_MBUTTONUP, POINT{260, 240}, 0, noMods, 1.0f, "chrome.exe");
        EXPECT_EQ(commit.action, RegionDragAction::CommitRegion);
        EXPECT_TRUE(commit.consumeEvent);
        EXPECT_FALSE(commit.usedAltModifier);
        EXPECT_EQ(commit.workflowId, "preset.capture_translate");
        EXPECT_EQ(commit.regionRect.left, 50);
        EXPECT_EQ(commit.regionRect.top, 60);
        EXPECT_EQ(commit.regionRect.right, 260);
        EXPECT_EQ(commit.regionRect.bottom, 240);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);

        // 中键短按 (< 12 DIP) 透传中键点击（保护浏览器中键关标签/新标签打开）
        (void)machine.onMouseEvent(WM_MBUTTONDOWN, POINT{100, 100}, 0, noMods, 1.0f, "chrome.exe");
        const auto tapUp = machine.onMouseEvent(WM_MBUTTONUP, POINT{103, 102}, 0, noMods, 1.0f, "chrome.exe");
        EXPECT_EQ(tapUp.action, RegionDragAction::PassthroughClick);
        EXPECT_EQ(tapUp.passthroughButton, MouseDragButton::Middle);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);

        // 中键拖拽期间按右键 -> CancelVisual
        (void)machine.onMouseEvent(WM_MBUTTONDOWN, POINT{100, 100}, 0, noMods, 1.0f, "chrome.exe");
        (void)machine.onMouseEvent(WM_MOUSEMOVE, POINT{180, 180}, 0, noMods, 1.0f, "chrome.exe");
        const auto cancelByRight = machine.onMouseEvent(WM_RBUTTONDOWN, POINT{180, 180}, 0, noMods, 1.0f, "chrome.exe");
        EXPECT_EQ(cancelByRight.action, RegionDragAction::CancelVisual);
        EXPECT_TRUE(cancelByRight.consumeEvent);
        EXPECT_EQ(machine.state(), RegionDragState::Idle);
    }
}

TEST(RegionDragTriggerOrthogonalTest, PresetBlacklistPersistenceAndCrossWorkflowTriggerExclusiveDeduplication) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::ConfigManager;
    using tools3000::core::WorkflowDefinition;

    auto& cfg = ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    std::error_code ec;
    const auto cfgTmpDir = std::filesystem::temp_directory_path(ec) /
                           (L"t3k_region_drag_persist_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
                            std::to_wstring(GetTickCount64()));
    std::filesystem::remove_all(cfgTmpDir, ec);
    std::filesystem::create_directories(cfgTmpDir, ec);
    ASSERT_TRUE(cfg.initialize(cfgTmpDir));

    struct ScopedConfigRestore {
        std::filesystem::path prevPath;
        std::filesystem::path tmpDir;
        ~ScopedConfigRestore() {
            if (!prevPath.empty()) {
                (void)ConfigManager::instance().initialize(prevPath.parent_path(), prevPath.filename().string());
            } else {
                ConfigManager::instance().shutdown();
            }
            std::error_code rmEc;
            std::filesystem::remove_all(tmpDir, rmEc);
        }
    } cfgGuard{prevCfgPath, cfgTmpDir};

    auto& engine = ActionPipelineEngine::instance();
    std::string err;

    // 1. 预设持久化 mouseDragTrigger ("Alt+Left" -> "alt+left") + appBlacklist（归一化小写、去空、去重、剥离路径）
    WorkflowDefinition ocrPreset;
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_ocr_copy", ocrPreset));
    ocrPreset.mouseDragTrigger = "  Alt + LButton ";
    ocrPreset.appBlacklist = {"  Photoshop.EXE ", "", "   ", "C:\\Program Files\\Blender\\Blender.exe", "photoshop.exe"};
    ASSERT_TRUE(engine.saveUserWorkflow(ocrPreset, err)) << err;
    ASSERT_TRUE(cfg.flush());
    ASSERT_TRUE(cfg.initialize(cfgTmpDir));

    WorkflowDefinition reloadedOcr;
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_ocr_copy", reloadedOcr));
    EXPECT_EQ(reloadedOcr.mouseDragTrigger, "alt+left");
    EXPECT_EQ(reloadedOcr.appBlacklist, (std::vector<std::string>{"photoshop.exe", "blender.exe"}));

    // 修改预设热键不得误擦除已持久化的 appBlacklist 与 mouseDragTrigger
    ASSERT_TRUE(engine.setWorkflowHotkey("preset.capture_ocr_copy", "Ctrl+Alt+O", err)) << err;
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_ocr_copy", reloadedOcr));
    EXPECT_EQ(reloadedOcr.hotkey, "Ctrl+Alt+O");
    EXPECT_EQ(reloadedOcr.mouseDragTrigger, "alt+left");
    EXPECT_EQ(reloadedOcr.appBlacklist, (std::vector<std::string>{"photoshop.exe", "blender.exe"}));

    // 2. 跨预设重复触发器自动独占去重：把 "alt+left" 绑定到 preset.capture_translate 后，preset.capture_ocr_copy 自动清空
    WorkflowDefinition trPreset;
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_translate", trPreset));
    trPreset.mouseDragTrigger = "ALT+LEFT";
    trPreset.appBlacklist = {"figma.exe"};
    ASSERT_TRUE(engine.saveUserWorkflow(trPreset, err)) << err;

    WorkflowDefinition reloadedTr;
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_ocr_copy", reloadedOcr));
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_translate", reloadedTr));
    EXPECT_TRUE(reloadedOcr.mouseDragTrigger.empty());
    EXPECT_EQ(reloadedOcr.appBlacklist, (std::vector<std::string>{"photoshop.exe", "blender.exe"}));
    EXPECT_EQ(reloadedTr.mouseDragTrigger, "alt+left");
    EXPECT_EQ(reloadedTr.appBlacklist, (std::vector<std::string>{"figma.exe"}));

    // 3. 预设 -> 自定义动作流独占去重：自定义动作流占用 "alt+left" 后，preset.capture_translate 自动清空
    WorkflowDefinition customFlow;
    customFlow.id = "workflow.custom_alt_left_flow";
    customFlow.name = "Custom Alt+Left Flow";
    customFlow.inputSource = "region_capture";
    customFlow.steps = {"ocr_extract", "trim_text"};
    customFlow.outputAction = "copy_clipboard";
    customFlow.mouseDragTrigger = "alt+left";
    ASSERT_TRUE(engine.saveUserWorkflow(customFlow, err)) << err;

    WorkflowDefinition reloadedCustom;
    ASSERT_TRUE(engine.findWorkflowById("preset.capture_translate", reloadedTr));
    ASSERT_TRUE(engine.findWorkflowById("workflow.custom_alt_left_flow", reloadedCustom));
    EXPECT_TRUE(reloadedTr.mouseDragTrigger.empty());
    EXPECT_EQ(reloadedTr.appBlacklist, (std::vector<std::string>{"figma.exe"}));
    EXPECT_EQ(reloadedCustom.mouseDragTrigger, "alt+left");

    // 4. 自定义 -> 预设独占去重：再把 "alt+left" 切回 preset.capture_ocr_copy，并显式清空其 appBlacklist
    reloadedOcr.mouseDragTrigger = "alt+left";
    reloadedOcr.appBlacklist.clear();
    ASSERT_TRUE(engine.saveUserWorkflow(reloadedOcr, err)) << err;
    ASSERT_TRUE(cfg.flush());
    ASSERT_TRUE(cfg.initialize(cfgTmpDir));

    ASSERT_TRUE(engine.findWorkflowById("preset.capture_ocr_copy", reloadedOcr));
    ASSERT_TRUE(engine.findWorkflowById("workflow.custom_alt_left_flow", reloadedCustom));
    EXPECT_EQ(reloadedOcr.mouseDragTrigger, "alt+left");
    EXPECT_TRUE(reloadedOcr.appBlacklist.empty());
    EXPECT_TRUE(reloadedCustom.mouseDragTrigger.empty());
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #202 + #442 + #299: F13-F24 扩展功能键 + MouseRemapper + SuperPanel 应用专属置顶单测
// ─────────────────────────────────────────────────────────────────────────────

namespace tools3000::ui {
std::string formatFriendlyAppLabel(std::string_view processName);
nlohmann::json enrichSuperPanelPayloadForForegroundApp(
    nlohmann::json payload,
    std::string_view foregroundProcess,
    const std::vector<tools3000::core::WorkflowDefinition>& workflows);
}  // namespace tools3000::ui

TEST(KeyboardRemapperF13ToF24Test, ParsingFormattingAndDriverInjectedGuardrails) {
    using tools3000::core::KeyboardHook;
    using tools3000::keyboard_remapper::KeyboardRemapper;
    using tools3000::keyboard_remapper::kRemapperInjectedTag;
    using tools3000::keyboard_remapper::kRemapperOutputTag;
    using tools3000::keyboard_remapper::REMAP_MOD_ALT;
    using tools3000::keyboard_remapper::REMAP_MOD_CTRL;
    using tools3000::keyboard_remapper::REMAP_MOD_SHIFT;
    using tools3000::keyboard_remapper::REMAP_MOD_WIN;

    // 1. 全量 F13-F24 (0x7C..0x87) 名称解析、格式化往返与范围判定
    EXPECT_FALSE(KeyboardRemapper::isExtendedFunctionKeyVk(VK_F12));
    EXPECT_FALSE(KeyboardRemapper::isExtendedFunctionKeyVk(0x88));
    for (int n = 13; n <= 24; ++n) {
        const uint32_t expectedVk = static_cast<uint32_t>(VK_F13 + (n - 13));
        const std::string name = "F" + std::to_string(n);
        const std::string lowerName = "f" + std::to_string(n);
        const std::string vkAlias = "VK_F" + std::to_string(n);
        EXPECT_TRUE(KeyboardRemapper::isExtendedFunctionKeyVk(expectedVk));
        EXPECT_EQ(KeyboardRemapper::parseKeyNameToVk(name), expectedVk);
        EXPECT_EQ(KeyboardRemapper::parseKeyNameToVk(lowerName), expectedVk);
        EXPECT_EQ(KeyboardRemapper::parseKeyNameToVk(vkAlias), expectedVk);
        EXPECT_EQ(KeyboardRemapper::formatVkToKeyName(expectedVk), name);
    }

    // 非法键名必须严格拒绝
    for (const char* invalid : {"F0", "F25", "F13abc", "F-1", "F+13", "VK_F0", "VK_F25"}) {
        EXPECT_EQ(KeyboardRemapper::parseKeyNameToVk(invalid), 0u) << "must reject: " << invalid;
    }

    // 2. F13-F24 组合键解析
    uint8_t mods = 0;
    uint32_t vk = 0;
    ASSERT_TRUE(KeyboardRemapper::parseComboString("Ctrl+F13", mods, vk));
    EXPECT_EQ(mods, REMAP_MOD_CTRL);
    EXPECT_EQ(vk, static_cast<uint32_t>(VK_F13));

    ASSERT_TRUE(KeyboardRemapper::parseComboString("Alt+Shift+F14", mods, vk));
    EXPECT_EQ(mods, static_cast<uint8_t>(REMAP_MOD_ALT | REMAP_MOD_SHIFT));
    EXPECT_EQ(vk, static_cast<uint32_t>(VK_F14));

    ASSERT_TRUE(KeyboardRemapper::parseComboString("Win+F24", mods, vk));
    EXPECT_EQ(mods, REMAP_MOD_WIN);
    EXPECT_EQ(vk, static_cast<uint32_t>(VK_F24));

    // 3. 罗技 Logi Options+ / G HUB / 雷蛇驱动软件注入 F13-F24 放行，同时严格阻断 Tools3000 内部标签防自循环递归
    KBDLLHOOKSTRUCT logiF13{};
    logiF13.vkCode = VK_F13;
    logiF13.flags = LLKHF_INJECTED;
    logiF13.dwExtraInfo = 0;  // 常见于 Logi Options+ / G HUB 驱动注入
    EXPECT_TRUE(KeyboardRemapper::shouldAcceptLowLevelKeyEvent(logiF13));

    KBDLLHOOKSTRUCT razerF24{};
    razerF24.vkCode = VK_F24;
    razerF24.flags = LLKHF_INJECTED;
    razerF24.dwExtraInfo = 0x15320001u;  // 第三方外设驱动自定义签名
    EXPECT_TRUE(KeyboardRemapper::shouldAcceptLowLevelKeyEvent(razerF24));

    // Tools3000 自身内部注入标签 (T3KR / T3RO / T3KB / T3PQ / T3KT) 即使是 F24 也必须 100% 拒绝
    for (ULONG_PTR ownTag : {
             kRemapperInjectedTag,
             kRemapperOutputTag,
             KeyboardHook::kInternalKeyboardExtraInfoTag,
             static_cast<ULONG_PTR>(0x54335051u),
             static_cast<ULONG_PTR>(0x54334B54u)}) {
        KBDLLHOOKSTRUCT ownF24{};
        ownF24.vkCode = VK_F24;
        ownF24.flags = LLKHF_INJECTED;
        ownF24.dwExtraInfo = ownTag;
        EXPECT_TRUE(KeyboardRemapper::isInternalInjectedExtraInfo(ownTag));
        EXPECT_FALSE(KeyboardRemapper::shouldAcceptLowLevelKeyEvent(ownF24));
    }

    // 端到端验证 KeyboardRemapper 对驱动注入 F13 正常消费，对内部自注入 F13/F24 绝不重入
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    std::error_code ec;
    const auto tmpDir = std::filesystem::temp_directory_path(ec) /
                        (L"t3k_f13_f24_remap_test_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tmpDir, ec);
    std::filesystem::create_directories(tmpDir, ec);
    ASSERT_TRUE(cfg.initialize(tmpDir));

    struct ScopedRemapperRestore {
        std::filesystem::path prevPath;
        std::filesystem::path dir;
        ~ScopedRemapperRestore() {
            KeyboardRemapper::instance().setEnabled(false);
            KeyboardRemapper::instance().shutdown();
            if (!prevPath.empty()) {
                (void)tools3000::core::ConfigManager::instance().initialize(
                    prevPath.parent_path(), prevPath.filename().string());
            } else {
                tools3000::core::ConfigManager::instance().shutdown();
            }
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{prevCfgPath, tmpDir};

    auto& remapper = KeyboardRemapper::instance();
    remapper.shutdown();
    remapper.initialize();
    const auto updated = remapper.updateSettings({
        {"enabled", true},
        {"keyRules", nlohmann::json::array({
            {{"id", "k-f13"}, {"trigger", "F13"}, {"targetType", "disabled"}, {"targetValue", ""}, {"enabled", true}},
            {{"id", "k-f24"}, {"trigger", "F24"}, {"targetType", "disabled"}, {"targetValue", ""}, {"enabled", true}},
        })},
    });
    ASSERT_TRUE(updated.value("success", false));
    remapper.updateForegroundProcess("notepad.exe");

    EXPECT_TRUE(remapper.handleLowLevelKey(logiF13, WM_KEYDOWN));
    EXPECT_TRUE(remapper.handleLowLevelKey(logiF13, WM_KEYUP));

    KBDLLHOOKSTRUCT ownPulseF24{};
    ownPulseF24.vkCode = VK_F24;
    ownPulseF24.flags = LLKHF_INJECTED;
    ownPulseF24.dwExtraInfo = KeyboardHook::kInternalKeyboardExtraInfoTag;
    EXPECT_FALSE(remapper.handleLowLevelKey(ownPulseF24, WM_KEYDOWN));
    EXPECT_FALSE(remapper.handleLowLevelKey(ownPulseF24, WM_KEYUP));
}

TEST(MouseRemapperStateMachineTest, ClickDoubleClickLongPressTiltAndMiddleScrollSuppression) {
    using namespace tools3000::keyboard_remapper;

    // 1. 纯单击规则：按下瞬间 0 延迟消费并派发，抬起静默吞掉，彻底屏蔽中键自动滚动指示器
    {
        MouseRemapperSettings settings{};
        settings.enabled = true;
        MouseRemapRule r{};
        r.id = "mid-sp";
        r.button = MouseRemapButton::Middle;
        r.triggerMode = MouseTriggerMode::Click;
        r.targetType = MouseTargetType::Builtin;
        r.targetValue = "OpenSuperPanel";
        settings.rules.push_back(r);

        MouseRemapStateMachine sm;
        sm.setSettings(settings);
        MouseRemapContext ctx{0, "chrome.exe", "", "", 1000};

        const auto down = sm.onMouseMessage(WM_MBUTTONDOWN, 0, ctx);
        EXPECT_TRUE(down.consumeEvent);
        EXPECT_EQ(down.action, MouseRemapActionKind::DispatchRule);
        EXPECT_EQ(down.matchedRule.id, "mid-sp");

        ctx.nowMs = 1040;
        const auto up = sm.onMouseMessage(WM_MBUTTONUP, 0, ctx);
        EXPECT_TRUE(up.consumeEvent);
        EXPECT_EQ(up.action, MouseRemapActionKind::SuppressOnly);
        EXPECT_FALSE(sm.hasPendingState());
    }

    // 2. 长按规则：未达阈值提前松手补发原生单击；达到阈值由 onTick 触发动作，后续松手静默消费
    {
        MouseRemapperSettings settings{};
        settings.enabled = true;
        MouseRemapRule lp{};
        lp.id = "x1-hold";
        lp.button = MouseRemapButton::X1;
        lp.triggerMode = MouseTriggerMode::LongPress;
        lp.longPressMs = 380;
        lp.targetType = MouseTargetType::Workflow;
        lp.targetValue = "preset.capture_ocr_copy";
        settings.rules.push_back(lp);

        MouseRemapStateMachine sm;
        sm.setSettings(settings);
        const DWORD x1Data = static_cast<DWORD>(XBUTTON1) << 16;

        // 短按 150ms 松手 -> 补发 X1 原生单击
        MouseRemapContext ctx{0, "chrome.exe", "", "", 2000};
        const auto down1 = sm.onMouseMessage(WM_XBUTTONDOWN, x1Data, ctx);
        EXPECT_TRUE(down1.consumeEvent);
        EXPECT_TRUE(down1.scheduleTimer);
        EXPECT_EQ(down1.nextTimerDeadlineMs, 2380u);

        ctx.nowMs = 2150;
        const auto up1 = sm.onMouseMessage(WM_XBUTTONUP, x1Data, ctx);
        EXPECT_TRUE(up1.consumeEvent);
        EXPECT_EQ(up1.action, MouseRemapActionKind::ReplayNativeClick);
        EXPECT_EQ(up1.replayButton, MouseRemapButton::X1);
        EXPECT_FALSE(sm.hasPendingState());

        // 长按至 380ms 到期 -> onTick 触发工作流；后续松手静默吞掉
        ctx.nowMs = 3000;
        (void)sm.onMouseMessage(WM_XBUTTONDOWN, x1Data, ctx);
        EXPECT_TRUE(sm.onTick(3379).empty());
        const auto fired = sm.onTick(3380);
        ASSERT_EQ(fired.size(), 1u);
        EXPECT_EQ(fired[0].action, MouseRemapActionKind::DispatchRule);
        EXPECT_EQ(fired[0].matchedRule.id, "x1-hold");

        ctx.nowMs = 3500;
        const auto up2 = sm.onMouseMessage(WM_XBUTTONUP, x1Data, ctx);
        EXPECT_TRUE(up2.consumeEvent);
        EXPECT_EQ(up2.action, MouseRemapActionKind::SuppressOnly);
        EXPECT_FALSE(sm.hasPendingState());
    }

    // 3. 单击 + 双击 + 长按三重共存全路径裁决
    {
        MouseRemapperSettings settings{};
        settings.enabled = true;

        MouseRemapRule rClick{};
        rClick.id = "m-click";
        rClick.button = MouseRemapButton::Middle;
        rClick.triggerMode = MouseTriggerMode::Click;
        rClick.targetType = MouseTargetType::Builtin;
        rClick.targetValue = "OpenSuperPanel";

        MouseRemapRule rDouble{};
        rDouble.id = "m-double";
        rDouble.button = MouseRemapButton::Middle;
        rDouble.triggerMode = MouseTriggerMode::DoubleClick;
        rDouble.doubleClickMs = 260;
        rDouble.targetType = MouseTargetType::Builtin;
        rDouble.targetValue = "ToggleSearch";

        MouseRemapRule rHold{};
        rHold.id = "m-hold";
        rHold.button = MouseRemapButton::Middle;
        rHold.triggerMode = MouseTriggerMode::LongPress;
        rHold.longPressMs = 400;
        rHold.targetType = MouseTargetType::Builtin;
        rHold.targetValue = "TakeScreenshot";

        settings.rules = {rClick, rDouble, rHold};
        MouseRemapStateMachine sm;
        sm.setSettings(settings);

        // 3a. 快速双击 (间隔 120ms <= 260ms) -> 命中 m-double
        MouseRemapContext ctx{0, "code.exe", "", "", 5000};
        (void)sm.onMouseMessage(WM_MBUTTONDOWN, 0, ctx);
        ctx.nowMs = 5080;
        const auto up1 = sm.onMouseMessage(WM_MBUTTONUP, 0, ctx);
        EXPECT_TRUE(up1.consumeEvent);
        EXPECT_TRUE(up1.scheduleTimer);
        EXPECT_EQ(up1.nextTimerDeadlineMs, 5340u);

        ctx.nowMs = 5200;
        const auto down2 = sm.onMouseMessage(WM_MBUTTONDOWN, 0, ctx);
        EXPECT_TRUE(down2.consumeEvent);
        EXPECT_EQ(down2.action, MouseRemapActionKind::DispatchRule);
        EXPECT_EQ(down2.matchedRule.id, "m-double");

        ctx.nowMs = 5260;
        const auto up2 = sm.onMouseMessage(WM_MBUTTONUP, 0, ctx);
        EXPECT_TRUE(up2.consumeEvent);
        EXPECT_EQ(up2.action, MouseRemapActionKind::SuppressOnly);

        // 3b. 单击后超过双击窗 (260ms) -> onTick 命中 m-click
        ctx.nowMs = 6000;
        (void)sm.onMouseMessage(WM_MBUTTONDOWN, 0, ctx);
        ctx.nowMs = 6060;
        (void)sm.onMouseMessage(WM_MBUTTONUP, 0, ctx);
        EXPECT_TRUE(sm.onTick(6319).empty());
        const auto clickFired = sm.onTick(6320);
        ASSERT_EQ(clickFired.size(), 1u);
        EXPECT_EQ(clickFired[0].action, MouseRemapActionKind::DispatchRule);
        EXPECT_EQ(clickFired[0].matchedRule.id, "m-click");
    }

    // 4. 横向倾轮左倾/右倾 (WM_MOUSEHWHEEL) + 仅指定应用屏蔽中键自动滚动指示器
    {
        MouseRemapperSettings settings{};
        settings.enabled = true;
        settings.suppressMiddleAutoScroll = true;
        settings.suppressMiddleAutoScrollApps = {"chrome.exe", "msedge.exe"};

        MouseRemapRule tiltL{};
        tiltL.id = "tilt-l";
        tiltL.button = MouseRemapButton::TiltLeft;
        tiltL.targetType = MouseTargetType::Combo;
        tiltL.targetValue = "Ctrl+Shift+Tab";

        MouseRemapRule tiltR{};
        tiltR.id = "tilt-r";
        tiltR.button = MouseRemapButton::TiltRight;
        tiltR.targetType = MouseTargetType::Combo;
        tiltR.targetValue = "Ctrl+Tab";

        settings.rules = {tiltL, tiltR};
        MouseRemapStateMachine sm;
        sm.setSettings(settings);

        const DWORD leftWheel = static_cast<DWORD>(static_cast<WORD>(static_cast<short>(-120))) << 16;
        const DWORD rightWheel = static_cast<DWORD>(static_cast<WORD>(static_cast<short>(120))) << 16;

        MouseRemapContext chromeCtx{0, "chrome.exe", "", "", 7000};
        const auto tl = sm.onMouseMessage(WM_MOUSEHWHEEL, leftWheel, chromeCtx);
        EXPECT_TRUE(tl.consumeEvent);
        EXPECT_EQ(tl.action, MouseRemapActionKind::DispatchRule);
        EXPECT_EQ(tl.matchedRule.id, "tilt-l");

        const auto tr = sm.onMouseMessage(WM_MOUSEHWHEEL, rightWheel, chromeCtx);
        EXPECT_TRUE(tr.consumeEvent);
        EXPECT_EQ(tr.action, MouseRemapActionKind::DispatchRule);
        EXPECT_EQ(tr.matchedRule.id, "tilt-r");

        // chrome.exe 命中 suppressMiddleAutoScroll -> 吞掉中键按下与抬起
        const auto midDownChrome = sm.onMouseMessage(WM_MBUTTONDOWN, 0, chromeCtx);
        EXPECT_TRUE(midDownChrome.consumeEvent);
        EXPECT_EQ(midDownChrome.action, MouseRemapActionKind::SuppressOnly);
        const auto midUpChrome = sm.onMouseMessage(WM_MBUTTONUP, 0, chromeCtx);
        EXPECT_TRUE(midUpChrome.consumeEvent);

        // notepad.exe 不在屏蔽列表中 -> 放行中键
        MouseRemapContext notepadCtx{0, "notepad.exe", "", "", 7100};
        const auto midDownNotepad = sm.onMouseMessage(WM_MBUTTONDOWN, 0, notepadCtx);
        EXPECT_FALSE(midDownNotepad.consumeEvent);
        EXPECT_EQ(midDownNotepad.action, MouseRemapActionKind::None);
    }
}

TEST(MouseRemapperMatcherAndHookTest, AppScopeDeviceFilterModifiersRoundTripAndHookPriority) {
    using namespace tools3000::keyboard_remapper;
    using tools3000::core::BuiltinCommand;
    using tools3000::core::ConfigManager;
    using tools3000::core::MouseHook;

    // 1. Raw Input 设备路径解析 (Logitech / Razer / Microsoft / RDP / Fallback)
    {
        const auto logi = MouseRemapMatcher::parseDeviceInfoFromPath(
            R"(\\?\HID#VID_046D&PID_B023&MI_01&Col01#7&123456&0&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd})");
        EXPECT_EQ(logi.deviceId, "VID_046D&PID_B023");
        EXPECT_EQ(logi.vendorName, "Logitech");
        EXPECT_NE(logi.displayName.find("Logitech"), std::string::npos);

        const auto razer = MouseRemapMatcher::parseDeviceInfoFromPath(
            R"(\\?\HID#VID_1532&PID_0098&MI_00#8&abcdef&0&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd})");
        EXPECT_EQ(razer.deviceId, "VID_1532&PID_0098");
        EXPECT_EQ(razer.vendorName, "Razer");

        const auto ms = MouseRemapMatcher::parseDeviceInfoFromPath(
            R"(\\?\HID#VID_045E&PID_0823#7&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd})");
        EXPECT_EQ(ms.deviceId, "VID_045E&PID_0823");
        EXPECT_EQ(ms.vendorName, "Microsoft");
    }

    // 2. 分应用白/黑名单 + 多鼠标设备 VID/PID 过滤 + 修饰键精确匹配 + 特异性优先级
    {
        MouseRemapperSettings settings{};
        settings.enabled = true;

        MouseRemapRule globalRule{};
        globalRule.id = "global-x1";
        globalRule.button = MouseRemapButton::X1;
        globalRule.modifiers = MOUSE_MOD_CTRL;
        globalRule.appScopeMode = MouseAppScopeMode::All;
        globalRule.targetType = MouseTargetType::Combo;
        globalRule.targetValue = "Ctrl+W";

        MouseRemapRule chromeLogiRule{};
        chromeLogiRule.id = "chrome-logi-x1";
        chromeLogiRule.button = MouseRemapButton::X1;
        chromeLogiRule.modifiers = MOUSE_MOD_CTRL;
        chromeLogiRule.appScopeMode = MouseAppScopeMode::Whitelist;
        chromeLogiRule.apps = {"chrome.exe"};
        chromeLogiRule.deviceFilter = "VID_046D&PID_B023";
        chromeLogiRule.targetType = MouseTargetType::Builtin;
        chromeLogiRule.targetValue = "OpenSuperPanel";

        MouseRemapRule blacklistRule{};
        blacklistRule.id = "x2-no-game";
        blacklistRule.button = MouseRemapButton::X2;
        blacklistRule.appScopeMode = MouseAppScopeMode::Blacklist;
        blacklistRule.apps = {"cs2.exe"};
        blacklistRule.targetType = MouseTargetType::Key;
        blacklistRule.targetValue = "F13";

        settings.rules = {globalRule, chromeLogiRule, blacklistRule};

        // Chrome + Logitech 鼠标 -> 命中高特异性 chrome-logi-x1
        const auto m1 = MouseRemapMatcher::matchRulesForButton(
            settings, MouseRemapButton::X1, MOUSE_MOD_CTRL,
            R"(C:\Program Files\Google\Chrome\Application\CHROME.EXE)",
            "VID_046D&PID_B023", "Logitech Mouse (VID_046D&PID_B023)");
        ASSERT_NE(m1.clickRule, nullptr);
        EXPECT_EQ(m1.clickRule->id, "chrome-logi-x1");

        // Chrome + Razer 鼠标 -> 跳过 Logitech 专属规则，回退 global-x1
        const auto m2 = MouseRemapMatcher::matchRulesForButton(
            settings, MouseRemapButton::X1, MOUSE_MOD_CTRL,
            "chrome.exe", "VID_1532&PID_0098", "Razer Mouse (VID_1532&PID_0098)");
        ASSERT_NE(m2.clickRule, nullptr);
        EXPECT_EQ(m2.clickRule->id, "global-x1");

        // 缺少修饰键 Ctrl -> 不命中
        const auto m3 = MouseRemapMatcher::matchRulesForButton(
            settings, MouseRemapButton::X1, 0,
            "chrome.exe", "VID_046D&PID_B023", "Logitech Mouse");
        EXPECT_EQ(m3.clickRule, nullptr);

        // 黑名单应用 cs2.exe 跳过 x2-no-game；code.exe 命中
        EXPECT_EQ(MouseRemapMatcher::matchRulesForButton(
                      settings, MouseRemapButton::X2, 0, "cs2.exe", "", "").clickRule,
                  nullptr);
        const auto m4 = MouseRemapMatcher::matchRulesForButton(
            settings, MouseRemapButton::X2, 0, "code.exe", "", "");
        ASSERT_NE(m4.clickRule, nullptr);
        EXPECT_EQ(m4.clickRule->id, "x2-no-game");
    }

    // 3. BuiltinCommand 名称与枚举值解析
    EXPECT_EQ(MouseRemapMatcher::parseBuiltinCommandName("OpenSuperPanel"), BuiltinCommand::OpenSuperPanel);
    EXPECT_EQ(MouseRemapMatcher::parseBuiltinCommandName("open_super_panel"), BuiltinCommand::OpenSuperPanel);
    EXPECT_EQ(MouseRemapMatcher::parseBuiltinCommandName("52"), BuiltinCommand::OpenSuperPanel);
    EXPECT_EQ(MouseRemapMatcher::parseBuiltinCommandName("ToggleSearch"), BuiltinCommand::ToggleSearch);
    EXPECT_EQ(MouseRemapMatcher::parseBuiltinCommandName("CloseTab"), BuiltinCommand::CloseTab);
    EXPECT_FALSE(MouseRemapMatcher::parseBuiltinCommandName("not_a_real_command").has_value());

    // 4. 配置归一化与持久化往返（时间夹紧、tilt_left 强制 click、apps 小写去重）
    {
        auto& cfg = ConfigManager::instance();
        const auto prevCfgPath = cfg.configFilePath();
        std::error_code ec;
        const auto tmpDir = std::filesystem::temp_directory_path(ec) /
                            (L"t3k_mouse_remapper_cfg_test_" + std::to_wstring(GetCurrentProcessId()));
        std::filesystem::remove_all(tmpDir, ec);
        std::filesystem::create_directories(tmpDir, ec);
        ASSERT_TRUE(cfg.initialize(tmpDir));

        struct ScopedMouseRestore {
            std::filesystem::path prevPath;
            std::filesystem::path dir;
            ~ScopedMouseRestore() {
                MouseRemapper::instance().shutdown();
                if (!prevPath.empty()) {
                    (void)ConfigManager::instance().initialize(
                        prevPath.parent_path(), prevPath.filename().string());
                } else {
                    ConfigManager::instance().shutdown();
                }
                std::error_code rmEc;
                std::filesystem::remove_all(dir, rmEc);
            }
        } guard{prevCfgPath, tmpDir};

        auto& mr = MouseRemapper::instance();
        mr.shutdown();
        mr.initialize();
        EXPECT_FALSE(mr.isEnabled());

        const auto resp = mr.updateSettings({
            {"enabled", false},
            {"suppressMiddleAutoScroll", true},
            {"suppressMiddleAutoScrollApps", {"  Chrome.EXE ", "C:\\Edge\\msedge.exe", "chrome.exe"}},
            {"rules", nlohmann::json::array({
                {
                    {"id", "r1"},
                    {"name", "Tilt Left Prev Tab"},
                    {"enabled", true},
                    {"button", "tilt_left"},
                    {"modifiers", {"Shift", "Ctrl"}},
                    {"triggerMode", "long_press"},  // tilt_left 必须自动归一化为 click
                    {"longPressMs", 50},            // 必须夹紧至 180
                    {"doubleClickMs", 9999},        // 必须夹紧至 600
                    {"appScopeMode", "whitelist"},
                    {"apps", {"CODE.EXE", "code.exe"}},
                    {"deviceFilter", "VID_046D&PID_B023"},
                    {"targetType", "combo"},
                    {"targetValue", "Ctrl+Shift+Tab"},
                },
            })},
        });
        ASSERT_TRUE(resp.value("success", false));
        ASSERT_TRUE(cfg.flush());

        mr.shutdown();
        ASSERT_TRUE(cfg.initialize(tmpDir));
        mr.initialize();
        const auto reloaded = mr.getSettingsJson();
        EXPECT_FALSE(reloaded.value("enabled", true));
        EXPECT_TRUE(reloaded.value("suppressMiddleAutoScroll", false));
        EXPECT_EQ(reloaded["suppressMiddleAutoScrollApps"].get<std::vector<std::string>>(),
                  (std::vector<std::string>{"chrome.exe", "msedge.exe"}));
        ASSERT_EQ(reloaded["rules"].size(), 1u);
        const auto& r1 = reloaded["rules"][0];
        EXPECT_EQ(r1.value("triggerMode", ""), "click");
        EXPECT_EQ(r1.value("longPressMs", 0), kMinMouseLongPressMs);
        EXPECT_EQ(r1.value("doubleClickMs", 0), kMaxMouseDoubleClickMs);
        EXPECT_EQ(r1["modifiers"].get<std::vector<std::string>>(),
                  (std::vector<std::string>{"ctrl", "shift"}));
        EXPECT_EQ(r1["apps"].get<std::vector<std::string>>(),
                  (std::vector<std::string>{"code.exe"}));
        EXPECT_EQ(r1.value("deviceFilter", ""), "VID_046D&PID_B023");
    }

    // 5. MouseHook 确定性优先级链 (hotZone -> regionDrag -> mouseRemap -> preInterceptor -> gesture)
    //    + WM_MOUSEMOVE 零开销跳过 mouseRemap + Raw Input 原子设备句柄槽
    {
        auto& hook = MouseHook::instance();
        hook.setPaused(false);
        hook.setFullscreenSuspended(false);

        std::vector<std::string> order;
        hook.setHotZoneInterceptor([&order](int, WPARAM, const MSLLHOOKSTRUCT&) {
            order.push_back("hotZone");
            return false;
        });
        hook.setRegionDragInterceptor([&order](int, WPARAM, const MSLLHOOKSTRUCT&) {
            order.push_back("regionDrag");
            return false;
        });
        hook.setMouseRemapInterceptor([&order](int, WPARAM wParam, const MSLLHOOKSTRUCT&) {
            order.push_back("mouseRemap");
            return wParam == WM_MBUTTONDOWN;
        });
        hook.setPreInterceptor([&order](int, WPARAM, const MSLLHOOKSTRUCT&) {
            order.push_back("preInterceptor");
            return false;
        });
        hook.setInterceptor([&order](int, WPARAM, const MSLLHOOKSTRUCT&) {
            order.push_back("gesture");
            return false;
        });

        MSLLHOOKSTRUCT ev{};
        ev.pt = POINT{100, 100};
        // WM_MBUTTONDOWN 被 mouseRemap 吞掉，绝不继续流入 preInterceptor / gesture
        EXPECT_TRUE(hook.injectRawEventForTesting(HC_ACTION, WM_MBUTTONDOWN, ev));
        EXPECT_EQ(order, (std::vector<std::string>{"hotZone", "regionDrag", "mouseRemap"}));

        // WM_MOUSEMOVE 零开销跳过 mouseRemap 槽
        order.clear();
        EXPECT_FALSE(hook.injectRawEventForTesting(HC_ACTION, WM_MOUSEMOVE, ev));
        EXPECT_EQ(std::find(order.begin(), order.end(), "mouseRemap"), order.end());

        // Raw Input 设备句柄无锁原子槽读写
        const HANDLE fakeDev = reinterpret_cast<HANDLE>(static_cast<uintptr_t>(0x12345678u));
        hook.setLastRawMouseDevice(fakeDev);
        EXPECT_EQ(hook.lastRawMouseDevice(), fakeDev);
        hook.setLastRawMouseDevice(nullptr);
        EXPECT_EQ(hook.lastRawMouseDevice(), nullptr);

        // 清理测试拦截器，避免污染后续用例
        hook.setHotZoneInterceptor(nullptr);
        hook.setRegionDragInterceptor(nullptr);
        hook.setMouseRemapInterceptor(nullptr);
        hook.setPreInterceptor(nullptr);
        hook.setInterceptor(nullptr);
    }
}

TEST(MouseRemapperOwnOverlayExemptionTest, CursorUnderPointerResolutionAndOwnProcessBypass) {
    using namespace tools3000::keyboard_remapper;

    const HWND chromeHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x1001u));
    const HWND codeHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x2002u));
    const HWND pinHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x3003u));
    const HWND gpuiHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x4004u));
    constexpr DWORD kChromePid = 1001u;
    constexpr DWORD kCodePid = 2002u;
    constexpr DWORD kSelfPid = 3003u;
    constexpr DWORD kGpuiPid = 4004u;

    // 1. 复现 #504 核心场景：Chrome 为前台窗口，鼠标停在无焦点置顶 PinWindow (自身进程) 上按中键
    //    -> 必须优先命中光标下窗口并零 OpenProcess 立即短路豁免！
    int lookupCalls = 0;
    auto resolver = [&](DWORD pid) -> std::string {
        ++lookupCalls;
        if (pid == kChromePid) return "chrome.exe";
        if (pid == kCodePid) return "code.exe";
        if (pid == kGpuiPid) return "Tools3000_GpuiHost.exe";
        return {};
    };

    const auto overPin = MouseRemapMatcher::resolveTargetWindowPolicy(
        pinHwnd, kSelfPid, chromeHwnd, kChromePid, kSelfPid, "chrome.exe", resolver);
    EXPECT_EQ(overPin.rootHwnd, pinHwnd);
    EXPECT_EQ(overPin.pid, kSelfPid);
    EXPECT_TRUE(overPin.isOwnProcess);
    EXPECT_EQ(lookupCalls, 0);

    // 2. 跨窗悬停场景：前台为 VS Code，鼠标停在旁边可见的 Chrome 窗口上 -> 精准解析为 chrome.exe
    const auto hoverChrome = MouseRemapMatcher::resolveTargetWindowPolicy(
        chromeHwnd, kChromePid, codeHwnd, kCodePid, kSelfPid, "code.exe", resolver);
    EXPECT_EQ(hoverChrome.rootHwnd, chromeHwnd);
    EXPECT_EQ(hoverChrome.pid, kChromePid);
    EXPECT_EQ(hoverChrome.processName, "chrome.exe");
    EXPECT_FALSE(hoverChrome.isOwnProcess);
    EXPECT_EQ(lookupCalls, 1);

    // 3. 光标与前台为同一窗口时直接复用缓存，零进程查询
    lookupCalls = 0;
    const auto sameFg = MouseRemapMatcher::resolveTargetWindowPolicy(
        chromeHwnd, kChromePid, chromeHwnd, kChromePid, kSelfPid, "CHROME.EXE", resolver);
    EXPECT_EQ(sameFg.processName, "chrome.exe");
    EXPECT_FALSE(sameFg.isOwnProcess);
    EXPECT_EQ(lookupCalls, 0);

    // 4. WindowFromPoint 返回空时，优雅回退到前台窗口
    const auto fallbackFg = MouseRemapMatcher::resolveTargetWindowPolicy(
        nullptr, 0, chromeHwnd, kChromePid, kSelfPid, "chrome.exe", resolver);
    EXPECT_EQ(fallbackFg.rootHwnd, chromeHwnd);
    EXPECT_EQ(fallbackFg.processName, "chrome.exe");
    EXPECT_FALSE(fallbackFg.isOwnProcess);

    // 5. 光标下为 Tools3000_GpuiHost.exe（托盘/设置/剪贴板/搜索窗）时同样豁免拦截
    const auto overGpui = MouseRemapMatcher::resolveTargetWindowPolicy(
        gpuiHwnd, kGpuiPid, chromeHwnd, kChromePid, kSelfPid, "chrome.exe", resolver);
    EXPECT_EQ(overGpui.processName, "tools3000_gpuihost.exe");
    EXPECT_TRUE(overGpui.isOwnProcess);

    // 6. 纯匹配器与状态机双重豁免验证：
    //    配置 Chrome 中键关闭标签页 + 全局中键规则 + 全局屏蔽中键自动滚动 + 全局侧键/倾轮规则
    MouseRemapperSettings settings{};
    settings.enabled = true;
    settings.suppressMiddleAutoScroll = true;  // 全局生效（apps 为空）

    MouseRemapRule chromeMid{};
    chromeMid.id = "chrome-close-tab";
    chromeMid.button = MouseRemapButton::Middle;
    chromeMid.triggerMode = MouseTriggerMode::Click;
    chromeMid.appScopeMode = MouseAppScopeMode::Whitelist;
    chromeMid.apps = {"chrome.exe"};
    chromeMid.targetType = MouseTargetType::Builtin;
    chromeMid.targetValue = "CloseTab";

    MouseRemapRule globalMid{};
    globalMid.id = "global-mid";
    globalMid.button = MouseRemapButton::Middle;
    globalMid.triggerMode = MouseTriggerMode::Click;
    globalMid.appScopeMode = MouseAppScopeMode::All;
    globalMid.targetType = MouseTargetType::Builtin;
    globalMid.targetValue = "OpenSuperPanel";

    MouseRemapRule globalTilt{};
    globalTilt.id = "global-tilt";
    globalTilt.button = MouseRemapButton::TiltLeft;
    globalTilt.appScopeMode = MouseAppScopeMode::All;
    globalTilt.targetType = MouseTargetType::Combo;
    globalTilt.targetValue = "Ctrl+Shift+Tab";

    settings.rules = {chromeMid, globalMid, globalTilt};

    // 6a. Tools3000 自身进程名在 Matcher 层直接豁免全局规则与全局中键滚轮屏蔽
    EXPECT_TRUE(MouseRemapMatcher::isOwnProcessName(R"(C:\Program Files\Tools3000\Tools3000.exe)"));
    EXPECT_TRUE(MouseRemapMatcher::isOwnProcessName("Tools3000_GpuiHost.exe"));
    EXPECT_FALSE(MouseRemapMatcher::isOwnProcessName("chrome.exe"));
    EXPECT_FALSE(MouseRemapMatcher::shouldSuppressMiddleAutoScroll(settings, "tools3000.exe"));
    EXPECT_FALSE(MouseRemapMatcher::shouldSuppressMiddleAutoScroll(settings, "tools3000_gpuihost.exe"));
    EXPECT_TRUE(MouseRemapMatcher::shouldSuppressMiddleAutoScroll(settings, "chrome.exe"));
    EXPECT_EQ(MouseRemapMatcher::matchRulesForButton(
                  settings, MouseRemapButton::Middle, 0, "tools3000.exe", "", "").clickRule,
              nullptr);

    // 6b. 状态机：Chrome 为前台但 targetIsOwnProcess=true（光标位于 PinWindow）-> 中键/倾轮 100% 放行！
    MouseRemapStateMachine sm;
    sm.setSettings(settings);

    MouseRemapContext pinCtx{0, "chrome.exe", "", "", 1000, /*targetIsOwnProcess=*/true};
    const auto pinDown = sm.onMouseMessage(WM_MBUTTONDOWN, 0, pinCtx);
    EXPECT_FALSE(pinDown.consumeEvent);
    EXPECT_EQ(pinDown.action, MouseRemapActionKind::None);
    pinCtx.nowMs = 1050;
    const auto pinUp = sm.onMouseMessage(WM_MBUTTONUP, 0, pinCtx);
    EXPECT_FALSE(pinUp.consumeEvent);
    EXPECT_EQ(pinUp.action, MouseRemapActionKind::None);

    const DWORD leftWheel = static_cast<DWORD>(static_cast<WORD>(static_cast<short>(-120))) << 16;
    const auto pinTilt = sm.onMouseMessage(WM_MOUSEHWHEEL, leftWheel, pinCtx);
    EXPECT_FALSE(pinTilt.consumeEvent);
    EXPECT_EQ(pinTilt.action, MouseRemapActionKind::None);

    // Chrome 自身仍然正常命中 chrome-close-tab
    MouseRemapContext chromeCtx{0, "chrome.exe", "", "", 1200, /*targetIsOwnProcess=*/false};
    const auto chrDown = sm.onMouseMessage(WM_MBUTTONDOWN, 0, chromeCtx);
    EXPECT_TRUE(chrDown.consumeEvent);
    EXPECT_EQ(chrDown.action, MouseRemapActionKind::DispatchRule);
    EXPECT_EQ(chrDown.matchedRule.id, "chrome-close-tab");
    chromeCtx.nowMs = 1240;
    EXPECT_TRUE(sm.onMouseMessage(WM_MBUTTONUP, 0, chromeCtx).consumeEvent);

    // 6c. 仅开启全局 suppressMiddleAutoScroll（无任何中键规则）时，PinWindow 上按中键同样绝不被吞
    MouseRemapperSettings suppressOnlySettings{};
    suppressOnlySettings.enabled = true;
    suppressOnlySettings.suppressMiddleAutoScroll = true;
    sm.setSettings(suppressOnlySettings);

    MouseRemapContext pinSuppressCtx{0, "", "", "", 2000, /*targetIsOwnProcess=*/true};
    EXPECT_FALSE(sm.onMouseMessage(WM_MBUTTONDOWN, 0, pinSuppressCtx).consumeEvent);
    pinSuppressCtx.nowMs = 2040;
    EXPECT_FALSE(sm.onMouseMessage(WM_MBUTTONUP, 0, pinSuppressCtx).consumeEvent);

    // 6d. 跨窗按压-抬起配对安全：在 Chrome 上按下中键（命中长按规则）后滑到 PinWindow 松手
    //     -> 必须吞掉配对 Up 并干净复位槽位，绝不向 PinWindow 泄露孤立 Up 或重放原生中键点击！
    MouseRemapperSettings holdSettings{};
    holdSettings.enabled = true;
    MouseRemapRule holdRule{};
    holdRule.id = "chrome-hold";
    holdRule.button = MouseRemapButton::Middle;
    holdRule.triggerMode = MouseTriggerMode::LongPress;
    holdRule.longPressMs = 400;
    holdRule.appScopeMode = MouseAppScopeMode::Whitelist;
    holdRule.apps = {"chrome.exe"};
    holdRule.targetType = MouseTargetType::Builtin;
    holdRule.targetValue = "OpenSuperPanel";
    holdSettings.rules = {holdRule};
    sm.setSettings(holdSettings);

    MouseRemapContext downInChrome{0, "chrome.exe", "", "", 3000, /*targetIsOwnProcess=*/false};
    EXPECT_TRUE(sm.onMouseMessage(WM_MBUTTONDOWN, 0, downInChrome).consumeEvent);
    EXPECT_TRUE(sm.hasPendingState());

    MouseRemapContext upOnPin{0, "", "", "", 3120, /*targetIsOwnProcess=*/true};
    const auto pairedUp = sm.onMouseMessage(WM_MBUTTONUP, 0, upOnPin);
    EXPECT_TRUE(pairedUp.consumeEvent);
    EXPECT_EQ(pairedUp.action, MouseRemapActionKind::SuppressOnly);
    EXPECT_FALSE(sm.hasPendingState());

    // 紧接着在 PinWindow 上发起全新的中键单击 -> 完全放行
    upOnPin.nowMs = 3200;
    EXPECT_FALSE(sm.onMouseMessage(WM_MBUTTONDOWN, 0, upOnPin).consumeEvent);
    upOnPin.nowMs = 3240;
    EXPECT_FALSE(sm.onMouseMessage(WM_MBUTTONUP, 0, upOnPin).consumeEvent);
}

TEST(SuperPanelPerAppPriorityTest, LabelsForegroundAppMarksAppSpecificAndPinsToTopPreservingOrder) {
    using tools3000::core::WorkflowDefinition;
    using tools3000::ui::enrichSuperPanelPayloadForForegroundApp;
    using tools3000::ui::formatFriendlyAppLabel;

    // 1. 友好应用名格式化
    EXPECT_EQ(formatFriendlyAppLabel("code.exe"), "VS Code");
    EXPECT_EQ(formatFriendlyAppLabel(R"(C:\Program Files\Google\Chrome\Application\CHROME.EXE)"), "Chrome");
    EXPECT_EQ(formatFriendlyAppLabel("msedge.exe"), "Edge");
    EXPECT_EQ(formatFriendlyAppLabel("my_custom-tool.exe"), "My Custom Tool");
    EXPECT_EQ(formatFriendlyAppLabel(""), "");

    // 2. 动作流专属标注与稳定置顶排序
    WorkflowDefinition wfCode1{};
    wfCode1.id = "workflow.code_format_imports";
    wfCode1.name = "Format Imports";
    wfCode1.enabled = true;
    wfCode1.appWhitelist = {"code.exe"};

    WorkflowDefinition wfCode2{};
    wfCode2.id = "workflow.code_run_tests";
    wfCode2.name = "Run Tests";
    wfCode2.enabled = true;
    wfCode2.appWhitelist = {"Code.EXE", "cursor.exe"};

    WorkflowDefinition wfCodeDisabled{};
    wfCodeDisabled.id = "workflow.code_disabled";
    wfCodeDisabled.name = "Disabled";
    wfCodeDisabled.enabled = false;
    wfCodeDisabled.appWhitelist = {"code.exe"};

    WorkflowDefinition wfChromeOnly{};
    wfChromeOnly.id = "workflow.chrome_copy_md_link";
    wfChromeOnly.name = "Copy MD Link";
    wfChromeOnly.enabled = true;
    wfChromeOnly.appWhitelist = {"chrome.exe"};

    WorkflowDefinition wfGlobal{};
    wfGlobal.id = "workflow.global_clean";
    wfGlobal.name = "Global Clean";
    wfGlobal.enabled = true;

    nlohmann::json rawPayload = {
        {"contextKind", "selected_text"},
        {"actions", nlohmann::json::array({
            {{"id", "builtin.quick_translate"}, {"label", "Quick Translate"}, {"priority", 105}},
            {{"id", "workflow.global_clean"}, {"label", "Global Clean"}, {"priority", 75}},
            {{"id", "workflow.code_format_imports"}, {"label", "Format Imports"}, {"priority", 75}},
            {{"id", "workflow.chrome_copy_md_link"}, {"label", "Copy MD Link"}, {"priority", 75}},
            {{"id", "workflow.code_run_tests"}, {"label", "Run Tests"}, {"priority", 75}},
            {{"id", "workflow.code_disabled"}, {"label", "Disabled"}, {"priority", 75}},
        })},
    };

    const auto enriched = enrichSuperPanelPayloadForForegroundApp(
        rawPayload,
        "Code.exe",
        {wfCode1, wfCode2, wfCodeDisabled, wfChromeOnly, wfGlobal});

    EXPECT_EQ(enriched.value("foregroundProcess", ""), "code.exe");
    EXPECT_EQ(enriched.value("foregroundAppLabel", ""), "VS Code");
    EXPECT_EQ(enriched.value("appSpecificActionCount", 0u), 2u);
    ASSERT_TRUE(enriched.contains("actions") && enriched["actions"].is_array());
    ASSERT_EQ(enriched["actions"].size(), 6u);

    // 应用专属动作置顶且严格保留原有相对顺序
    EXPECT_EQ(enriched["actions"][0].value("id", ""), "workflow.code_format_imports");
    EXPECT_TRUE(enriched["actions"][0].value("appSpecific", false));
    EXPECT_EQ(enriched["actions"][1].value("id", ""), "workflow.code_run_tests");
    EXPECT_TRUE(enriched["actions"][1].value("appSpecific", false));

    // 其余通用/非当前应用/已禁用动作紧随其后且严格保留原有相对顺序
    EXPECT_EQ(enriched["actions"][2].value("id", ""), "builtin.quick_translate");
    EXPECT_FALSE(enriched["actions"][2].value("appSpecific", true));
    EXPECT_EQ(enriched["actions"][3].value("id", ""), "workflow.global_clean");
    EXPECT_FALSE(enriched["actions"][3].value("appSpecific", true));
    EXPECT_EQ(enriched["actions"][4].value("id", ""), "workflow.chrome_copy_md_link");
    EXPECT_FALSE(enriched["actions"][4].value("appSpecific", true));
    EXPECT_EQ(enriched["actions"][5].value("id", ""), "workflow.code_disabled");
    EXPECT_FALSE(enriched["actions"][5].value("appSpecific", true));
}

TEST(NativeUiHostClientLifecycleTest, Issue466MediumIlFallbackAndSameUserTokenGuard) {
    // 1. Medium-IL 握手失败必须自动触发 1 次标准继承权限重试，非 Medium-IL 或握手成功不再重试
    EXPECT_TRUE(tools3000::ui::shouldRetryInheritedAfterMediumIlHandshakeFailure(true, false));
    EXPECT_FALSE(tools3000::ui::shouldRetryInheritedAfterMediumIlHandshakeFailure(true, true));
    EXPECT_FALSE(tools3000::ui::shouldRetryInheritedAfterMediumIlHandshakeFailure(false, false));
    EXPECT_FALSE(tools3000::ui::shouldRetryInheritedAfterMediumIlHandshakeFailure(false, true));

    // 2. 令牌同用户校验：自身令牌与自身相等为 true，空句柄必须 Fail-Closed 返回 false
    EXPECT_FALSE(tools3000::core::shell_launch_detail::areTokensSameUser(nullptr, nullptr));
    HANDLE rawSelfToken = nullptr;
    ASSERT_TRUE(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &rawSelfToken));
    ASSERT_NE(rawSelfToken, nullptr);
    EXPECT_TRUE(tools3000::core::shell_launch_detail::areTokensSameUser(rawSelfToken, rawSelfToken));
    EXPECT_FALSE(tools3000::core::shell_launch_detail::areTokensSameUser(rawSelfToken, nullptr));
    CloseHandle(rawSelfToken);

    // 3. 命名管道 SDDL 校验：合法 SID 精确收口至当前用户 + BA + SY + Medium IL；注入串立即回退
    const std::wstring validSddl =
        tools3000::ui::buildCurrentUserMediumIlPipeSddl(L"S-1-5-21-100-200-300-1001");
    EXPECT_NE(validSddl.find(L"S-1-5-21-100-200-300-1001"), std::wstring::npos);
    EXPECT_NE(validSddl.find(L"S:(ML;;NW;;;ME)"), std::wstring::npos);
    EXPECT_EQ(validSddl.find(L";;;WD"), std::wstring::npos);
    EXPECT_EQ(
        tools3000::ui::buildCurrentUserMediumIlPipeSddl(L"S-1-5-21)(A;;GA;;;WD"),
        tools3000::ui::kFallbackPipeSddl);
}

TEST(QuickLookVideoHostProtocolTest, BitPackingAndExtensionWhitelist) {
    using tools3000::ui::isNativeVideoPlayableExtension;
    using tools3000::ui::packVideoProgressWParam;
    using tools3000::ui::unpackVideoProgressWParam;

    EXPECT_TRUE(isNativeVideoPlayableExtension("mp4"));
    EXPECT_TRUE(isNativeVideoPlayableExtension("mov"));
    EXPECT_TRUE(isNativeVideoPlayableExtension("mkv"));
    EXPECT_TRUE(isNativeVideoPlayableExtension("webm"));
    EXPECT_FALSE(isNativeVideoPlayableExtension("flv"));
    EXPECT_FALSE(isNativeVideoPlayableExtension("rmvb"));
    EXPECT_FALSE(isNativeVideoPlayableExtension("pptx"));

    const WPARAM packed = packVideoProgressWParam(0x1234u, true, true, 75u);
    uint16_t sid = 0;
    bool playing = false;
    bool muted = false;
    uint32_t vol = 0;
    unpackVideoProgressWParam(packed, sid, playing, muted, vol);
    EXPECT_EQ(sid, 0x1234u);
    EXPECT_TRUE(playing);
    EXPECT_TRUE(muted);
    EXPECT_EQ(vol, 75u);

    const WPARAM clampedPacked = packVideoProgressWParam(42u, false, false, 250u);
    unpackVideoProgressWParam(clampedPacked, sid, playing, muted, vol);
    EXPECT_EQ(sid, 42u);
    EXPECT_FALSE(playing);
    EXPECT_FALSE(muted);
    EXPECT_EQ(vol, 100u);
}
