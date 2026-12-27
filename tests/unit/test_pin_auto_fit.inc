// ─────────────────────────────────────────────────────────────────────────────
// test_pin_auto_fit.inc — 超大贴图自动适配屏幕 (#493) 与全局 None 风格下
//                         单张贴图右键强开边框 (#492-1) 防回退单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinAutoFitPolicy.h"
#include "capture/pin/PinContextMenuModel.h"

namespace pin_auto_fit_test_detail {

inline void appendBe32(std::vector<uint8_t>& out, uint32_t v) {
    out.push_back(static_cast<uint8_t>((v >> 24) & 0xFFu));
    out.push_back(static_cast<uint8_t>((v >> 16) & 0xFFu));
    out.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
    out.push_back(static_cast<uint8_t>(v & 0xFFu));
}

inline void appendPngChunk(std::vector<uint8_t>& out, const char type[4], const std::vector<uint8_t>& payload) {
    appendBe32(out, static_cast<uint32_t>(payload.size()));
    const size_t typePos = out.size();
    out.insert(out.end(), type, type + 4);
    out.insert(out.end(), payload.begin(), payload.end());
    const uLong crc = ::crc32(
        ::crc32(0L, Z_NULL, 0),
        out.data() + typePos,
        static_cast<uInt>(4u + payload.size()));
    appendBe32(out, static_cast<uint32_t>(crc));
}

inline bool writeSolidRgbPngFile(const std::filesystem::path& path,
                                 int width,
                                 int height,
                                 uint8_t r,
                                 uint8_t g,
                                 uint8_t b) {
    if (width <= 0 || height <= 0) return false;
    std::vector<uint8_t> raw;
    raw.reserve(static_cast<size_t>(height) * (1u + static_cast<size_t>(width) * 3u));
    for (int y = 0; y < height; ++y) {
        raw.push_back(0u);
        for (int x = 0; x < width; ++x) {
            raw.push_back(r);
            raw.push_back(g);
            raw.push_back(b);
        }
    }
    uLongf compSize = ::compressBound(static_cast<uLong>(raw.size()));
    std::vector<uint8_t> comp(compSize);
    if (::compress2(comp.data(), &compSize, raw.data(), static_cast<uLong>(raw.size()), Z_BEST_SPEED) != Z_OK) {
        return false;
    }
    comp.resize(compSize);

    std::vector<uint8_t> png = {0x89u, 0x50u, 0x4Eu, 0x47u, 0x0Du, 0x0Au, 0x1Au, 0x0Au};
    std::vector<uint8_t> ihdr;
    appendBe32(ihdr, static_cast<uint32_t>(width));
    appendBe32(ihdr, static_cast<uint32_t>(height));
    ihdr.push_back(8u);
    ihdr.push_back(2u);
    ihdr.push_back(0u);
    ihdr.push_back(0u);
    ihdr.push_back(0u);
    appendPngChunk(png, "IHDR", ihdr);
    appendPngChunk(png, "IDAT", comp);
    appendPngChunk(png, "IEND", {});

    std::ofstream ofs(path, std::ios::binary | std::ios::trunc);
    if (!ofs.is_open()) return false;
    ofs.write(reinterpret_cast<const char*>(png.data()), static_cast<std::streamsize>(png.size()));
    return ofs.good();
}

} // namespace pin_auto_fit_test_detail

TEST(PinAutoFitPolicyTest, RegionCaptureInPlaceNeverShrinksOversizedImage) {
    using namespace tools3000::capture;

    const auto r4k = computePinInitialScale(
        3840, 2160, 1920, 1040, 1.0f, PinSpawnOrigin::RegionCaptureInPlace, true);
    EXPECT_FLOAT_EQ(r4k.scale, 1.0f);
    EXPECT_FALSE(r4k.fitted);
    EXPECT_EQ(r4k.targetWidth, 3840);
    EXPECT_EQ(r4k.targetHeight, 2160);

    const auto r8k = computePinInitialScale(
        7680, 4320, 1920, 1040, 2.0f, PinSpawnOrigin::RegionCaptureInPlace, true);
    EXPECT_FLOAT_EQ(r8k.scale, 1.0f);
    EXPECT_FALSE(r8k.fitted);
    EXPECT_EQ(r8k.targetWidth, 7680);
    EXPECT_EQ(r8k.targetHeight, 4320);
}

TEST(PinAutoFitPolicyTest, DisabledConfigAndInvalidDimensionsReturnIdentity) {
    using namespace tools3000::capture;

    const auto disabled = computePinInitialScale(
        3840, 2160, 1920, 1040, 1.0f, PinSpawnOrigin::ImageFile, false);
    EXPECT_FLOAT_EQ(disabled.scale, 1.0f);
    EXPECT_FALSE(disabled.fitted);
    EXPECT_EQ(disabled.targetWidth, 3840);
    EXPECT_EQ(disabled.targetHeight, 2160);

    const auto badImg = computePinInitialScale(
        0, 1080, 1920, 1040, 1.0f, PinSpawnOrigin::ClipboardImage, true);
    EXPECT_FLOAT_EQ(badImg.scale, 1.0f);
    EXPECT_FALSE(badImg.fitted);
    EXPECT_EQ(badImg.targetWidth, 0);
    EXPECT_EQ(badImg.targetHeight, 1080);

    const auto badWork = computePinInitialScale(
        2560, 1440, -100, 1040, 1.0f, PinSpawnOrigin::Collage, true);
    EXPECT_FLOAT_EQ(badWork.scale, 1.0f);
    EXPECT_FALSE(badWork.fitted);
    EXPECT_EQ(badWork.targetWidth, 2560);
    EXPECT_EQ(badWork.targetHeight, 1440);
}

TEST(PinAutoFitPolicyTest, NormalAndExactBoundaryImagesRemainUnscaled) {
    using namespace tools3000::capture;

    // 1920x1040 工作区 85% 上限为 1632x884
    const auto normalImg = computePinInitialScale(
        800, 600, 1920, 1040, 1.0f, PinSpawnOrigin::ClipboardImage, true);
    EXPECT_FLOAT_EQ(normalImg.scale, 1.0f);
    EXPECT_FALSE(normalImg.fitted);
    EXPECT_EQ(normalImg.targetWidth, 800);
    EXPECT_EQ(normalImg.targetHeight, 600);

    const auto exactEdge = computePinInitialScale(
        1632, 884, 1920, 1040, 1.0f, PinSpawnOrigin::ImageFile, true);
    EXPECT_FLOAT_EQ(exactEdge.scale, 1.0f);
    EXPECT_FALSE(exactEdge.fitted);
    EXPECT_EQ(exactEdge.targetWidth, 1632);
    EXPECT_EQ(exactEdge.targetHeight, 884);
}

TEST(PinAutoFitPolicyTest, Oversized4KAndGiantImagesFitWithin85PercentAndClampMinScale) {
    using namespace tools3000::capture;

    for (const auto origin : {
             PinSpawnOrigin::ClipboardImage,
             PinSpawnOrigin::ImageFile,
             PinSpawnOrigin::CaptureHistory,
             PinSpawnOrigin::LongCapture,
             PinSpawnOrigin::Collage,
             PinSpawnOrigin::TextCard,
             PinSpawnOrigin::GifAnimation,
         }) {
        const auto res = computePinInitialScale(3840, 2160, 1920, 1040, 1.0f, origin, true);
        EXPECT_TRUE(res.fitted);
        EXPECT_NEAR(res.scale, 884.0f / 2160.0f, 0.002f);
        EXPECT_LE(res.targetWidth, 1632);
        EXPECT_LE(res.targetHeight, 884);
        EXPECT_GT(res.targetWidth, 1500);
    }

    // 超巨型画布安全钳制至 kMinScale (0.1f)，绝不缩为 0px
    const auto giant = computePinInitialScale(
        24000, 16000, 1920, 1040, 1.0f, PinSpawnOrigin::ImageFile, true);
    EXPECT_TRUE(giant.fitted);
    EXPECT_FLOAT_EQ(giant.scale, PinAutoFitConstants::kMinScale);
    EXPECT_EQ(giant.targetWidth, 2400);
    EXPECT_EQ(giant.targetHeight, 1600);
}

TEST(PinAutoFitPolicyTest, UltraTallLongCapturePreservesReadableWidthAcrossDpi) {
    using namespace tools3000::capture;

    // 100% DPI: minReadablePx = 360px；800x8000 长图未保护时会压到 88px 宽，保护后保底 360px 宽
    const auto tall100 = computePinInitialScale(
        800, 8000, 1920, 1040, 1.0f, PinSpawnOrigin::LongCapture, true);
    EXPECT_TRUE(tall100.fitted);
    EXPECT_NEAR(tall100.scale, 360.0f / 800.0f, 0.002f);
    EXPECT_EQ(tall100.targetWidth, 360);
    EXPECT_EQ(tall100.targetHeight, 3600);

    // 150% DPI: minReadablePx = 540px；1200x12000 长图保护后保底 540px 宽
    const auto tall150 = computePinInitialScale(
        1200, 12000, 2560, 1400, 1.5f, PinSpawnOrigin::Collage, true);
    EXPECT_TRUE(tall150.fitted);
    EXPECT_NEAR(tall150.scale, 540.0f / 1200.0f, 0.002f);
    EXPECT_EQ(tall150.targetWidth, 540);
    EXPECT_EQ(tall150.targetHeight, 5400);

    // 原生本身窄于 minReadablePx (200 < 360) 的细长图不反向撑大宽度
    const auto nativeNarrow = computePinInitialScale(
        200, 5000, 1920, 1040, 1.0f, PinSpawnOrigin::ImageFile, true);
    EXPECT_TRUE(nativeNarrow.fitted);
    EXPECT_NEAR(nativeNarrow.scale, 884.0f / 5000.0f, 0.002f);
    EXPECT_LE(nativeNarrow.targetHeight, 884);
}

TEST(PinAutoFitPolicyTest, UltraWidePanoramaPreservesReadableHeightWithoutSquashing) {
    using namespace tools3000::capture;

    // 8000x700 超宽全景图：未保护时 scaleX=0.204 高度被压至 143px；保护后高度保底 360px
    const auto wide100 = computePinInitialScale(
        8000, 700, 1920, 1040, 1.0f, PinSpawnOrigin::ImageFile, true);
    EXPECT_TRUE(wide100.fitted);
    EXPECT_NEAR(wide100.scale, 360.0f / 700.0f, 0.002f);
    EXPECT_EQ(wide100.targetHeight, 360);
    EXPECT_LE(wide100.scale, 1.0f);

    // 200% DPI: minReadablePx = 720px；10000x1200 超宽图高度保底 720px
    const auto wide200 = computePinInitialScale(
        10000, 1200, 3840, 2080, 2.0f, PinSpawnOrigin::ClipboardImage, true);
    EXPECT_TRUE(wide200.fitted);
    EXPECT_NEAR(wide200.scale, 720.0f / 1200.0f, 0.002f);
    EXPECT_EQ(wide200.targetHeight, 720);
}

TEST(PinAutoFitPolicyTest, ComputeFitToWorkAreaScaleClampsAndNeverUpscales) {
    using namespace tools3000::capture;

    // 4K 图按 1920x1040 工作区 85% 等比缩放
    EXPECT_NEAR(computeFitToWorkAreaScale(3840, 2160, 1920, 1040), 884.0f / 2160.0f, 0.002f);
    // 小图永不放大超过 1:1
    EXPECT_FLOAT_EQ(computeFitToWorkAreaScale(600, 400, 1920, 1040), 1.0f);
    // 极巨图安全钳制至 kMinScale (0.1f)
    EXPECT_FLOAT_EQ(computeFitToWorkAreaScale(30000, 20000, 1920, 1040), PinAutoFitConstants::kMinScale);
    // 极小视口保底 kMinViewportPx (240px)
    EXPECT_NEAR(computeFitToWorkAreaScale(480, 480, 120, 120), 0.5f, 0.002f);
    // 非法输入防御回退 1.0f
    EXPECT_FLOAT_EQ(computeFitToWorkAreaScale(0, 100, 1920, 1040), 1.0f);
    EXPECT_FLOAT_EQ(computeFitToWorkAreaScale(100, 100, 0, 1040), 1.0f);
}

TEST(PinAutoFitPolicyTest, EffectivePinBorderStyleOverrideMatrix) {
    using namespace tools3000::capture;

    // Issue #492-1 核心闭环：全局 None + 单张强开 + showBorder -> 升级为 SoftGlow
    EXPECT_EQ(
        resolveEffectivePinBorderStyle(PinBorderStyle::None, /*showBorder=*/true, /*forceBorderOverride=*/true),
        PinBorderStyle::SoftGlow);

    // 任一条件不满足时回落至全局 None
    EXPECT_EQ(
        resolveEffectivePinBorderStyle(PinBorderStyle::None, /*showBorder=*/false, /*forceBorderOverride=*/true),
        PinBorderStyle::None);
    EXPECT_EQ(
        resolveEffectivePinBorderStyle(PinBorderStyle::None, /*showBorder=*/true, /*forceBorderOverride=*/false),
        PinBorderStyle::None);
    EXPECT_EQ(
        resolveEffectivePinBorderStyle(PinBorderStyle::None, /*showBorder=*/false, /*forceBorderOverride=*/false),
        PinBorderStyle::None);

    // 非 None 全局风格下无论覆盖位为何，均严格保持全局风格
    for (const auto style : {PinBorderStyle::SoftGlow, PinBorderStyle::VividGlow, PinBorderStyle::ShadowOnly}) {
        EXPECT_EQ(resolveEffectivePinBorderStyle(style, true, true), style);
        EXPECT_EQ(resolveEffectivePinBorderStyle(style, true, false), style);
        EXPECT_EQ(resolveEffectivePinBorderStyle(style, false, true), style);
        EXPECT_EQ(resolveEffectivePinBorderStyle(style, false, false), style);
    }
}

TEST(PinAutoFitPolicyTest, ContextMenuIncludesFitToScreenNextToResetScaleBilingual) {
    using namespace tools3000::capture;

    PinContextMenuSnapshot zhSnap{};
    zhSnap.isChinese = true;
    zhSnap.scale = 0.62f;
    const PinContextMenuData zhMenu = PinContextMenuBuilder::buildRootMenu(zhSnap);

    bool foundAdjacentPairZh = false;
    for (const auto& item : zhMenu.items) {
        if (item.label == L"旋转翻转与滤镜") {
            for (size_t i = 0; i + 1 < item.submenu.size(); ++i) {
                if (item.submenu[i].command.action == PinMenuAction::ResetScale &&
                    item.submenu[i + 1].command.action == PinMenuAction::FitToScreen) {
                    foundAdjacentPairZh = true;
                    EXPECT_EQ(item.submenu[i + 1].label, L"适配屏幕");
                    break;
                }
            }
        }
    }
    EXPECT_TRUE(foundAdjacentPairZh);

    struct EnLangGuard {
        EnLangGuard() { tools3000::core::UiI18n::setLanguageOverrideForTest("en-US"); }
        ~EnLangGuard() { tools3000::core::UiI18n::setLanguageOverrideForTest(""); }
    } enGuard;

    PinContextMenuSnapshot enSnap = zhSnap;
    enSnap.isChinese = false;
    const PinContextMenuData enMenu = PinContextMenuBuilder::buildRootMenu(enSnap);

    bool foundAdjacentPairEn = false;
    for (const auto& item : enMenu.items) {
        if (item.label == L"Transform & Filters") {
            for (size_t i = 0; i + 1 < item.submenu.size(); ++i) {
                if (item.submenu[i].command.action == PinMenuAction::ResetScale &&
                    item.submenu[i + 1].command.action == PinMenuAction::FitToScreen) {
                    foundAdjacentPairEn = true;
                    EXPECT_EQ(item.submenu[i + 1].label, L"Fit to Screen");
                    for (wchar_t ch : item.submenu[i + 1].label) {
                        EXPECT_FALSE(ch >= 0x4E00 && ch <= 0x9FFF);
                    }
                    break;
                }
            }
        }
    }
    EXPECT_TRUE(foundAdjacentPairEn);
}

TEST(PinAutoFitIntegrationTest, LiveOversizedImageFilePinAutoFitsAndIpcToggleRoundTrip) {
    using namespace tools3000::capture;

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool ownsTempCfg = cfg.configFilePath().empty();
    std::filesystem::path tempCfgDir;
    if (ownsTempCfg) {
        tempCfgDir = std::filesystem::temp_directory_path() /
            (L"tools3000_pin_autofit_cfg_" + std::to_wstring(GetCurrentProcessId()) +
             L"_" + std::to_wstring(GetTickCount64()));
        std::error_code ec;
        std::filesystem::create_directories(tempCfgDir, ec);
        ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    }

    const bool hadAutoFit = cfg.has("/capture/pinAutoFitOversized");
    const bool oldAutoFit = cfg.get<bool>("/capture/pinAutoFitOversized", true);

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

    POINT cursorPt{};
    GetCursorPos(&cursorPt);
    HMONITOR curMon = MonitorFromPoint(cursorPt, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(curMon);
    const int workW = (std::max)(640, static_cast<int>(workArea.right - workArea.left));
    const int workH = (std::max)(480, static_cast<int>(workArea.bottom - workArea.top));
    const float dpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(curMon);
    const int oversizeW = workW + 480;
    const int oversizeH = workH + 320;

    const auto testPng = std::filesystem::temp_directory_path() /
        (L"tools3000_pin_autofit_live_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()) + L".png");
    ASSERT_TRUE(pin_auto_fit_test_detail::writeSolidRgbPngFile(testPng, oversizeW, oversizeH, 34, 128, 196));

    struct CleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path pngPath;
        bool hadFlag = false;
        bool prevFlag = true;
        bool ownsCfg = false;
        std::filesystem::path cfgDir;
        ~CleanupGuard() {
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
            std::error_code ec;
            std::filesystem::remove(pngPath, ec);
            auto& c = tools3000::core::ConfigManager::instance();
            if (ownsCfg) {
                c.shutdown();
                std::filesystem::remove_all(cfgDir, ec);
            } else {
                if (hadFlag) c.set("/capture/pinAutoFitOversized", prevFlag);
                else c.remove("/capture/pinAutoFitOversized");
            }
        }
    } guard{hMod, capturePlugin, testPng, hadAutoFit, oldAutoFit, ownsTempCfg, tempCfgDir};

    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    // 1. IPC 契约：默认启用、拒绝非法类型、支持布尔切换
    EXPECT_TRUE(invokeRpc(6301, "capture.getSettings", nlohmann::json::object())
                    .value("pinAutoFitOversized", false));
    EXPECT_FALSE(invokeRpc(6302, "capture.updateSettings", {{"pinAutoFitOversized", "yes"}})
                     .value("success", true));
    EXPECT_TRUE(invokeRpc(6303, "capture.updateSettings", {{"pinAutoFitOversized", true}})
                    .value("success", false));

    // 2. 开启自动适配时贴出超大图片文件：初始窗口严格缩小适配至工作区 85% 以内，按 '0' 可 1:1 无损复原原图尺寸
    const auto fittedPinRes = invokeRpc(6304, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(testPng.wstring())}
    });
    ASSERT_TRUE(fittedPinRes.value("success", false));

    HWND pinHwnd = FindWindowW(L"Tools3000_PinWindow", nullptr);
    ASSERT_NE(pinHwnd, nullptr);

    const auto expectedFit = computePinInitialScale(
        oversizeW, oversizeH, workW, workH, dpiScale, PinSpawnOrigin::ImageFile, true);
    ASSERT_TRUE(expectedFit.fitted);

    RECT fittedRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &fittedRc));
    EXPECT_NEAR(static_cast<double>(fittedRc.right - fittedRc.left),
                static_cast<double>(expectedFit.targetWidth), 4.0);
    EXPECT_NEAR(static_cast<double>(fittedRc.bottom - fittedRc.top),
                static_cast<double>(expectedFit.targetHeight), 4.0);
    EXPECT_LT(fittedRc.right - fittedRc.left, oversizeW);
    EXPECT_LT(fittedRc.bottom - fittedRc.top, oversizeH);

    // 按 '0' 键恢复 1:1 原始像素尺寸，验证 m_sourceImage 保持 100% 无损原图
    SendMessageW(pinHwnd, WM_KEYDOWN, '0', 0);
    RECT resetRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &resetRc));
    EXPECT_EQ(resetRc.right - resetRc.left, oversizeW);
    EXPECT_EQ(resetRc.bottom - resetRc.top, oversizeH);

    SendMessageW(pinHwnd, WM_KEYDOWN, VK_DELETE, 0);
    ASSERT_EQ(FindWindowW(L"Tools3000_PinWindow", nullptr), nullptr);

    // 3. 关闭自动适配后贴出同一张超大图片文件：直接按 1:1 原图尺寸贴出
    ASSERT_TRUE(invokeRpc(6305, "capture.updateSettings", {{"pinAutoFitOversized", false}})
                    .value("success", false));
    EXPECT_FALSE(invokeRpc(6306, "capture.getSettings", nlohmann::json::object())
                     .value("pinAutoFitOversized", true));

    const auto rawPinRes = invokeRpc(6307, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(testPng.wstring())}
    });
    ASSERT_TRUE(rawPinRes.value("success", false));

    HWND rawHwnd = FindWindowW(L"Tools3000_PinWindow", nullptr);
    ASSERT_NE(rawHwnd, nullptr);
    RECT rawRc{};
    ASSERT_TRUE(GetWindowRect(rawHwnd, &rawRc));
    EXPECT_EQ(rawRc.right - rawRc.left, oversizeW);
    EXPECT_EQ(rawRc.bottom - rawRc.top, oversizeH);
}

TEST(PinAutoFitPolicyTest, CascadedPinOriginAvoidsOpenClipboardRectOnLargerSideAndFansOut) {
    using namespace tools3000::capture;

    const RECT work{0, 0, 1920, 1040};

    // 1. 剪贴板面板靠左：右侧空间更大 -> 贴图落在 avoidRect.right + 16px，并沿 (+28, +28) 连续 6 步扇形展开且零重叠
    const RECT clipLeft{100, 180, 520, 740};
    for (int i = 0; i < 6; ++i) {
        const POINT pt = computeCascadedPinOrigin(400, 300, work, clipLeft, i, 1.0f);
        EXPECT_EQ(pt.x, 520 + 16 + i * 28);
        EXPECT_EQ(pt.y, 180 + i * 28);
        EXPECT_GE(pt.x, clipLeft.right + 16);
        EXPECT_LE(pt.x + 400, work.right);
        EXPECT_LE(pt.y + 300, work.bottom);
    }
    // 第 6 步循环绕回槽位 0
    const POINT wrapPt = computeCascadedPinOrigin(400, 300, work, clipLeft, 6, 1.0f);
    EXPECT_EQ(wrapPt.x, 536);
    EXPECT_EQ(wrapPt.y, 180);

    // 2. 剪贴板面板靠右：左侧空间更大 -> 贴图落在 avoidRect.left - 16px - pinW，并向 (-28, +28) 扇形展开且绝不入侵剪贴板
    const RECT clipRight{1300, 180, 1820, 740};
    for (int i = 0; i < 6; ++i) {
        const POINT pt = computeCascadedPinOrigin(400, 300, work, clipRight, i, 1.0f);
        EXPECT_EQ(pt.x, 1300 - 16 - 400 - i * 28);
        EXPECT_EQ(pt.y, 180 + i * 28);
        EXPECT_LE(pt.x + 400, clipRight.left - 16);
        EXPECT_GE(pt.x, work.left);
        EXPECT_LE(pt.y + 300, work.bottom);
    }

    // 3. 150% DPI：gap=24px, step=42px 等比缩放
    const POINT dpi0 = computeCascadedPinOrigin(400, 300, work, clipLeft, 0, 1.5f);
    const POINT dpi2 = computeCascadedPinOrigin(400, 300, work, clipLeft, 2, 1.5f);
    EXPECT_EQ(dpi0.x, 520 + 24);
    EXPECT_EQ(dpi0.y, 180);
    EXPECT_EQ(dpi2.x, 520 + 24 + 84);
    EXPECT_EQ(dpi2.y, 180 + 84);

    // 4. 宽贴图在剪贴板左右两侧均无法容纳 -> 优雅居中回退并保留对角级联
    const RECT clipCenter{580, 180, 1340, 740};
    const POINT wide0 = computeCascadedPinOrigin(900, 500, work, clipCenter, 0, 1.0f);
    const POINT wide1 = computeCascadedPinOrigin(900, 500, work, clipCenter, 1, 1.0f);
    EXPECT_EQ(wide0.x, (1920 - 900) / 2);
    EXPECT_EQ(wide0.y, (1040 - 500) / 2);
    EXPECT_EQ(wide1.x, wide0.x + 28);
    EXPECT_EQ(wide1.y, wide0.y + 28);

    // 5. 空 avoidRect 与负 cascadeIndex 防御
    const RECT emptyAvoid{0, 0, 0, 0};
    const POINT negIdx = computeCascadedPinOrigin(400, 300, work, emptyAvoid, -3, 1.0f);
    EXPECT_EQ(negIdx.x, (1920 - 400) / 2);
    EXPECT_EQ(negIdx.y, (1040 - 300) / 2);

    // 6. 紧贴工作区下缘与右缘时严格钳制在 workArea 内，不掉出屏幕
    const RECT clipNearBottom{50, 880, 470, 1020};
    const POINT clamped = computeCascadedPinOrigin(1300, 300, work, clipNearBottom, 5, 1.0f);
    EXPECT_GE(clamped.x, clipNearBottom.right + 16);
    EXPECT_LE(clamped.x + 1300, work.right);
    EXPECT_GE(clamped.y, work.top);
    EXPECT_LE(clamped.y + 300, work.bottom);

    // 7. 副屏负坐标原生支持
    const RECT negWork{-1920, 0, 0, 1040};
    const RECT negClip{-1820, 160, -1400, 720};
    const POINT negPt0 = computeCascadedPinOrigin(400, 300, negWork, negClip, 0, 1.0f);
    const POINT negPt1 = computeCascadedPinOrigin(400, 300, negWork, negClip, 1, 1.0f);
    EXPECT_EQ(negPt0.x, -1400 + 16);
    EXPECT_EQ(negPt0.y, 160);
    EXPECT_EQ(negPt1.x, -1400 + 16 + 28);
    EXPECT_EQ(negPt1.y, 160 + 28);
    EXPECT_LE(negPt1.x + 400, negWork.right);
}

TEST(PinAutoFitPolicyTest, CascadeTrackerAdvancesWithin4SecondsAndResetsAfterIdle) {
    using namespace tools3000::capture;

    PinCascadeTracker tracker;
    EXPECT_EQ(tracker.nextSlot(1000), 0);
    EXPECT_EQ(tracker.nextSlot(1500), 1);
    EXPECT_EQ(tracker.nextSlot(2200), 2);
    EXPECT_EQ(tracker.nextSlot(3000), 3);
    EXPECT_EQ(tracker.nextSlot(3800), 4);
    EXPECT_EQ(tracker.nextSlot(4500), 5);
    EXPECT_EQ(tracker.nextSlot(5000), 0); // 6 步循环
    EXPECT_EQ(tracker.nextSlot(9000), 1); // 恰好 4000ms 仍在连续会话内
    EXPECT_EQ(tracker.nextSlot(13001), 0); // 4001ms 超过空闲阈值自动归零
    EXPECT_EQ(tracker.nextSlot(13200), 1);
    tracker.reset();
    EXPECT_EQ(tracker.nextSlot(13300), 0);
}

TEST(PinAutoFitIntegrationTest, PreserveCallerFocusAvoidsClipboardRectCascadesAndDoesNotStealFocus) {
    using namespace tools3000::capture;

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

    // 在当前工作区左侧创建模拟「保持打开的剪贴板」宿主窗口
    POINT cursorPt{};
    GetCursorPos(&cursorPt);
    HMONITOR curMon = MonitorFromPoint(cursorPt, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(curMon);
    const RECT mockClipRect{
        work.left + 40,
        work.top + 120,
        work.left + 320,
        work.top + 520
    };

    HWND hostHwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW, L"STATIC", L"MockClipboardHost",
        WS_POPUP | WS_VISIBLE,
        mockClipRect.left, mockClipRect.top,
        mockClipRect.right - mockClipRect.left,
        mockClipRect.bottom - mockClipRect.top,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(hostHwnd, nullptr);

    struct CleanupGuard {
        HWND host = nullptr;
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        ~CleanupGuard() {
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (host && IsWindow(host)) DestroyWindow(host);
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
        }
    } guard{hostHwnd, hMod, capturePlugin};

    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }

    SetForegroundWindow(hostHwnd);

    auto collectPins = []() {
        std::vector<HWND> pins;
        HWND cur = nullptr;
        while ((cur = FindWindowExW(nullptr, cur, L"Tools3000_PinWindow", nullptr)) != nullptr) {
            pins.push_back(cur);
        }
        return pins;
    };

    tools3000::core::EventBus::instance().publish(tools3000::core::ActionPinTextEvent{
        "#3B82F6", 0, "", "", /*preserveCallerFocus=*/true, mockClipRect});
    const auto afterFirst = collectPins();
    ASSERT_EQ(afterFirst.size(), 1u);
    HWND pin1 = afterFirst[0];
    EXPECT_NE(GetForegroundWindow(), pin1);

    RECT rc1{};
    ASSERT_TRUE(GetWindowRect(pin1, &rc1));
    EXPECT_GE(rc1.left, mockClipRect.right);

    tools3000::core::EventBus::instance().publish(tools3000::core::ActionPinTextEvent{
        "#10B981", 0, "", "", /*preserveCallerFocus=*/true, mockClipRect});
    const auto afterSecond = collectPins();
    ASSERT_EQ(afterSecond.size(), 2u);
    HWND pin2 = (afterSecond[0] == pin1) ? afterSecond[1] : afterSecond[0];
    EXPECT_NE(GetForegroundWindow(), pin2);

    RECT rc2{};
    ASSERT_TRUE(GetWindowRect(pin2, &rc2));
    EXPECT_GE(rc2.left, mockClipRect.right);
    // 连续第 2 张贴图必须相对第 1 张沿对角级联错开，不死叠在同一像素
    EXPECT_GT(rc2.left, rc1.left);
    EXPECT_GT(rc2.top, rc1.top);
}
