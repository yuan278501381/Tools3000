// ─────────────────────────────────────────────────────────────────────────────
// test_pin_fold_drag.inc — 折叠贴图 Click/Hover/Never 全模式拖拽、微位移阈值、
//                          可抓拖光标反馈与折叠<->展开空间连续性防回退单元测试
// ─────────────────────────────────────────────────────────────────────────────

namespace pin_fold_drag_test_detail {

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
        raw.push_back(0u); // Filter type None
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
    ihdr.push_back(8u); // bit depth
    ihdr.push_back(2u); // RGB color type
    ihdr.push_back(0u); // compression
    ihdr.push_back(0u); // filter
    ihdr.push_back(0u); // interlace
    appendPngChunk(png, "IHDR", ihdr);
    appendPngChunk(png, "IDAT", comp);
    appendPngChunk(png, "IEND", {});

    std::ofstream ofs(path, std::ios::binary | std::ios::trunc);
    if (!ofs.is_open()) return false;
    ofs.write(reinterpret_cast<const char*>(png.data()), static_cast<std::streamsize>(png.size()));
    return ofs.good();
}

} // namespace pin_fold_drag_test_detail

TEST(PinFoldDragPolicyTest, DragThresholdAndMoveAllowanceAcrossAllToolbarModes) {
    using namespace tools3000::capture;

    // 1. 微位移起始阈值判定（4.0 DIP * safeDpiScale）：100% / 150% / 200% 及非法 DPI 防御
    EXPECT_FLOAT_EQ(PinInteractionConstants::kDragStartThresholdDip, 4.0f);
    EXPECT_FALSE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{20, 20}, 1.0f));
    EXPECT_FALSE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{22, 21}, 1.0f)); // dist=2.23 < 4
    EXPECT_FALSE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{23, 22}, 1.0f)); // dist=3.61 < 4
    EXPECT_TRUE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{24, 20}, 1.0f));  // dist=4.00 >= 4
    EXPECT_TRUE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{17, 17}, 1.0f));  // dist=4.24 >= 4

    // 150% DPI 下 4 DIP = 6px；200% DPI 下 4 DIP = 8px；非正 DPI 回退 1.0x
    EXPECT_FALSE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{25, 20}, 1.5f));
    EXPECT_TRUE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{26, 20}, 1.5f));
    EXPECT_FALSE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{27, 20}, 2.0f));
    EXPECT_TRUE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{28, 20}, 2.0f));
    EXPECT_FALSE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{23, 20}, 0.0f));
    EXPECT_TRUE(hasExceededPinDragStartThreshold(POINT{20, 20}, POINT{24, 20}, -1.5f));

    // 2. 折叠态在 Hover / Click / Never 三种模式下：
    //    - 未达 4 DIP 阈值前统一暂缓移窗（防双击展开时手微抖 1~2px 误位移）；
    //    - 达到 4 DIP 阈值后无条件放行拖拽（彻底根治 Click 模式折叠拖动死锁）！
    for (const auto mode : {PinToolbarTriggerMode::Click, PinToolbarTriggerMode::Hover, PinToolbarTriggerMode::Never}) {
        EXPECT_TRUE(requiresPinDragStartThreshold(mode, /*isFolded=*/true));

        PinWindowDragMoveInput notDragging{mode, /*isFolded=*/true, /*isDragging=*/false, /*movedBeyondThreshold=*/true};
        EXPECT_FALSE(shouldApplyPinWindowDragMove(notDragging));

        PinWindowDragMoveInput belowThreshold{mode, /*isFolded=*/true, /*isDragging=*/true, /*movedBeyondThreshold=*/false};
        EXPECT_FALSE(shouldApplyPinWindowDragMove(belowThreshold));

        PinWindowDragMoveInput beyondThreshold{mode, /*isFolded=*/true, /*isDragging=*/true, /*movedBeyondThreshold=*/true};
        EXPECT_TRUE(shouldApplyPinWindowDragMove(beyondThreshold));
    }

    // 3. 展开态回归兼容：Click 模式保留 4 DIP 阈值缓冲；Hover / Never 保持零门槛即时跟手拖动
    EXPECT_TRUE(requiresPinDragStartThreshold(PinToolbarTriggerMode::Click, /*isFolded=*/false));
    EXPECT_FALSE(requiresPinDragStartThreshold(PinToolbarTriggerMode::Hover, /*isFolded=*/false));
    EXPECT_FALSE(requiresPinDragStartThreshold(PinToolbarTriggerMode::Never, /*isFolded=*/false));

    EXPECT_FALSE(shouldApplyPinWindowDragMove(PinWindowDragMoveInput{
        PinToolbarTriggerMode::Click, false, true, false}));
    EXPECT_TRUE(shouldApplyPinWindowDragMove(PinWindowDragMoveInput{
        PinToolbarTriggerMode::Click, false, true, true}));
    EXPECT_TRUE(shouldApplyPinWindowDragMove(PinWindowDragMoveInput{
        PinToolbarTriggerMode::Hover, false, true, false}));
    EXPECT_TRUE(shouldApplyPinWindowDragMove(PinWindowDragMoveInput{
        PinToolbarTriggerMode::Never, false, true, false}));

    // 4. 折叠态拖拽松手后处理策略（resolvePinDragReleaseDecision）：
    //    无论 Hover / Click / Never 任何模式，绝不刷出外置工具栏或重启 hover 淡入定时器；
    //    仅当确实发生了窗口位移 (didMoveWindow == true) 才调度会话持久化。
    for (const auto mode : {PinToolbarTriggerMode::Click, PinToolbarTriggerMode::Hover, PinToolbarTriggerMode::Never}) {
        const auto movedDec = resolvePinDragReleaseDecision(mode, /*isFolded=*/true, /*didMoveWindow=*/true, /*cursorStillInsideWindow=*/true);
        EXPECT_TRUE(movedDec.shouldScheduleSessionSave);
        EXPECT_FALSE(movedDec.shouldRestoreHoverToolbar);
        EXPECT_FALSE(movedDec.shouldRenderCanvas);

        const auto noMoveDec = resolvePinDragReleaseDecision(mode, /*isFolded=*/true, /*didMoveWindow=*/false, /*cursorStillInsideWindow=*/true);
        EXPECT_FALSE(noMoveDec.shouldScheduleSessionSave);
        EXPECT_FALSE(noMoveDec.shouldRestoreHoverToolbar);
        EXPECT_FALSE(noMoveDec.shouldRenderCanvas);
    }

    // 展开态松手策略对比：Hover 光标在内时恢复外置工具栏；Click / Never 静默重绘并持久化
    const auto hoverUnfoldedInside = resolvePinDragReleaseDecision(PinToolbarTriggerMode::Hover, false, true, true);
    EXPECT_TRUE(hoverUnfoldedInside.shouldScheduleSessionSave);
    EXPECT_TRUE(hoverUnfoldedInside.shouldRestoreHoverToolbar);
    EXPECT_TRUE(hoverUnfoldedInside.shouldRenderCanvas);

    const auto clickUnfoldedInside = resolvePinDragReleaseDecision(PinToolbarTriggerMode::Click, false, true, true);
    EXPECT_TRUE(clickUnfoldedInside.shouldScheduleSessionSave);
    EXPECT_FALSE(clickUnfoldedInside.shouldRestoreHoverToolbar);
    EXPECT_TRUE(clickUnfoldedInside.shouldRenderCanvas);
}

TEST(PinFoldDragPolicyTest, FoldedCursorAffordanceAlwaysResolvesToMoveWindow) {
    using namespace tools3000::capture;

    // 1. 纯折叠悬停态 -> MoveWindow (IDC_SIZEALL)
    PinLiveTextState foldedIdle{};
    foldedIdle.isFolded = true;
    EXPECT_EQ(PinInputController::resolveCursorKind(foldedIdle), PinCursorKind::MoveWindow);

    // 2. 折叠拖动中 -> MoveWindow (IDC_SIZEALL)
    PinLiveTextState foldedDragging{};
    foldedDragging.isFolded = true;
    foldedDragging.isDragging = true;
    EXPECT_EQ(PinInputController::resolveCursorKind(foldedDragging), PinCursorKind::MoveWindow);

    // 3. 即使 OCR / Alt / 按钮悬停 / 文本卡片 / 选字模式等历史状态位均置位，折叠态仍恒定返回 MoveWindow
    PinLiveTextState foldedNoisy{};
    foldedNoisy.isFolded = true;
    foldedNoisy.hoverInteractiveButton = true;
    foldedNoisy.altHeld = true;
    foldedNoisy.textSelectionMode = true;
    foldedNoisy.liveTextEnabled = true;
    foldedNoisy.ocrReady = true;
    foldedNoisy.hitTextBlock = true;
    foldedNoisy.isTextCard = true;
    foldedNoisy.dragFirstMode = true;
    EXPECT_EQ(PinInputController::resolveCursorKind(foldedNoisy), PinCursorKind::MoveWindow);
}

TEST(PinFoldDragPolicyTest, UnfoldSpatialContinuityZeroDriftAndFourEdgeClamping) {
    using Policy = tools3000::capture::PinFoldThumbnailPolicy;

    const RECT primaryWork{0, 0, 1920, 1040};
    const RECT leftSecondaryWork{-1920, 0, 0, 1040};
    const RECT savedOrig{200, 150, 800, 550}; // 600x400
    const SIZE targetSz{600, 400};

    // 1. 未拖动折叠缩略图（如在贴图中心双击收起到 (460, 320) 后直接原地双击展开）：
    //    100% 恢复到 savedOrig.left / top（零漂移！）
    const RECT foldAtCenter{460, 320, 540, 380};
    const RECT unfoldNoDrift = Policy::computeUnfoldWindowRect(
        foldAtCenter, savedOrig, /*foldedMoved=*/false, targetSz, primaryWork);
    EXPECT_EQ(unfoldNoDrift.left, 200);
    EXPECT_EQ(unfoldNoDrift.top, 150);
    EXPECT_EQ(unfoldNoDrift.right, 800);
    EXPECT_EQ(unfoldNoDrift.bottom, 550);

    // 2. 未拖动但原坐标部分越出左上边（例如分辨率变化导致保存的原坐标在工作区外）：全四边安全夹紧
    const RECT savedOffLeftTop{-120, -60, 480, 340};
    const RECT unfoldOrigClamped = Policy::computeUnfoldWindowRect(
        RECT{20, 20, 100, 80}, savedOffLeftTop, /*foldedMoved=*/false, targetSz, primaryWork);
    EXPECT_EQ(unfoldOrigClamped.left, 0);
    EXPECT_EQ(unfoldOrigClamped.top, 0);
    EXPECT_EQ(unfoldOrigClamped.right, 600);
    EXPECT_EQ(unfoldOrigClamped.bottom, 400);

    // 3. 折叠态拖动到同屏新居中位置（foldedMoved == true）：以当前缩略图几何中心就地展开，绝不跳回 savedOrig
    const RECT draggedMid{1160, 470, 1240, 530}; // 中心 (1200, 500)
    const RECT unfoldDraggedMid = Policy::computeUnfoldWindowRect(
        draggedMid, savedOrig, /*foldedMoved=*/true, targetSz, primaryWork);
    EXPECT_EQ(unfoldDraggedMid.left, 1200 - 300);
    EXPECT_EQ(unfoldDraggedMid.top, 500 - 200);
    EXPECT_EQ(unfoldDraggedMid.right, 1200 + 300);
    EXPECT_EQ(unfoldDraggedMid.bottom, 500 + 200);
    EXPECT_NE(unfoldDraggedMid.left, savedOrig.left);

    // 4. 折叠态拖动到右下边缘附近展开：右、底边精准夹紧至 primaryWork，绝不越界
    const RECT draggedBottomRight{1830, 970, 1910, 1030}; // 中心 (1870, 1000)
    const RECT unfoldBR = Policy::computeUnfoldWindowRect(
        draggedBottomRight, savedOrig, /*foldedMoved=*/true, targetSz, primaryWork);
    EXPECT_EQ(unfoldBR.left, 1920 - 600);
    EXPECT_EQ(unfoldBR.top, 1040 - 400);
    EXPECT_EQ(unfoldBR.right, 1920);
    EXPECT_EQ(unfoldBR.bottom, 1040);

    // 5. 折叠态拖动到左上边缘附近展开：左、顶边精准夹紧至 primaryWork（修复旧逻辑缺失 left/top 夹紧暗坑）
    const RECT draggedTopLeft{10, 8, 90, 68}; // 中心 (50, 38) -> 原始 left=-250, top=-162
    const RECT unfoldTL = Policy::computeUnfoldWindowRect(
        draggedTopLeft, savedOrig, /*foldedMoved=*/true, targetSz, primaryWork);
    EXPECT_EQ(unfoldTL.left, 0);
    EXPECT_EQ(unfoldTL.top, 0);
    EXPECT_EQ(unfoldTL.right, 600);
    EXPECT_EQ(unfoldTL.bottom, 400);

    // 6. 折叠态跨屏拖动到左侧负坐标副屏（{-1920, 0, 0, 1040}）：
    //    6a. 副屏中央就地展开，完全保留在负坐标副屏绝不跳回主屏原位
    const RECT draggedLeftMonMid{-1000, 470, -920, 530}; // 中心 (-960, 500)
    const RECT unfoldLeftMid = Policy::computeUnfoldWindowRect(
        draggedLeftMonMid, savedOrig, /*foldedMoved=*/true, targetSz, leftSecondaryWork);
    EXPECT_EQ(unfoldLeftMid.left, -1260);
    EXPECT_EQ(unfoldLeftMid.top, 300);
    EXPECT_EQ(unfoldLeftMid.right, -660);
    EXPECT_EQ(unfoldLeftMid.bottom, 700);

    //    6b. 副屏左上边缘越界夹紧（left 夹紧到 -1920, top 夹紧到 0）
    const RECT draggedLeftMonTopLeft{-1915, 10, -1835, 70};
    const RECT unfoldLeftTL = Policy::computeUnfoldWindowRect(
        draggedLeftMonTopLeft, savedOrig, /*foldedMoved=*/true, targetSz, leftSecondaryWork);
    EXPECT_EQ(unfoldLeftTL.left, -1920);
    EXPECT_EQ(unfoldLeftTL.top, 0);
    EXPECT_EQ(unfoldLeftTL.right, -1320);
    EXPECT_EQ(unfoldLeftTL.bottom, 400);

    //    6c. 副屏右下边缘越界夹紧（right 夹紧到 0, bottom 夹紧到 1040）
    const RECT draggedLeftMonBR{-90, 960, -10, 1020};
    const RECT unfoldLeftBR = Policy::computeUnfoldWindowRect(
        draggedLeftMonBR, savedOrig, /*foldedMoved=*/true, targetSz, leftSecondaryWork);
    EXPECT_EQ(unfoldLeftBR.left, -600);
    EXPECT_EQ(unfoldLeftBR.top, 640);
    EXPECT_EQ(unfoldLeftBR.right, 0);
    EXPECT_EQ(unfoldLeftBR.bottom, 1040);

    // 7. 超屏大图（宽高超过目标工作区）：锚定工作区左上角，绝不发生反向 clamp 越界
    const RECT unfoldOversize = Policy::computeUnfoldWindowRect(
        draggedLeftMonMid, savedOrig, /*foldedMoved=*/true, SIZE{2400, 1600}, leftSecondaryWork);
    EXPECT_EQ(unfoldOversize.left, -1920);
    EXPECT_EQ(unfoldOversize.top, 0);
    EXPECT_EQ(unfoldOversize.right, -1920 + 2400);
    EXPECT_EQ(unfoldOversize.bottom, 1600);
}

TEST(PinFoldDragIntegrationTest, LiveWindowFoldDragAllModesCursorAndSpatialContinuity) {
    using namespace tools3000::capture;

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool ownsTempCfg = cfg.configFilePath().empty();
    std::filesystem::path tempCfgDir;
    if (ownsTempCfg) {
        tempCfgDir = std::filesystem::temp_directory_path() /
            (L"tools3000_pin_fold_drag_cfg_" + std::to_wstring(GetCurrentProcessId()) +
             L"_" + std::to_wstring(GetTickCount64()));
        std::error_code ec;
        std::filesystem::create_directories(tempCfgDir, ec);
        ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    }

    const bool hadTriggerMode = cfg.has("/capture/pinToolbarTriggerMode");
    const std::string oldTriggerMode = cfg.get<std::string>("/capture/pinToolbarTriggerMode", "hover");
    const bool hadDblAction = cfg.has("/capture/pinDoubleClickAction");
    const std::string oldDblAction = cfg.get<std::string>("/capture/pinDoubleClickAction", "edit");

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

    const auto testPng = std::filesystem::temp_directory_path() /
        (L"tools3000_pin_fold_drag_live_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()) + L".png");
    ASSERT_TRUE(pin_fold_drag_test_detail::writeSolidRgbPngFile(testPng, 240, 160, 46, 114, 210));

    struct LiveTestCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path pngPath;
        bool hadMode = false;
        std::string prevMode;
        bool hadDbl = false;
        std::string prevDbl;
        bool ownsCfg = false;
        std::filesystem::path cfgDir;
        ~LiveTestCleanupGuard() {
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
                if (hadMode) c.set("/capture/pinToolbarTriggerMode", prevMode);
                else c.remove("/capture/pinToolbarTriggerMode");
                if (hadDbl) c.set("/capture/pinDoubleClickAction", prevDbl);
                else c.remove("/capture/pinDoubleClickAction");
            }
        }
    } guard{hMod, capturePlugin, testPng, hadTriggerMode, oldTriggerMode, hadDblAction, oldDblAction, ownsTempCfg, tempCfgDir};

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

    ASSERT_TRUE(cfg.set("/capture/pinDoubleClickAction", std::string("fold")));

    const auto pinned = invokeRpc(6101, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(testPng.wstring())}
    });
    ASSERT_TRUE(pinned.value("success", false));

    HWND pinHwnd = FindWindowW(L"Tools3000_PinWindow", nullptr);
    ASSERT_NE(pinHwnd, nullptr);

    HMONITOR mon = MonitorFromWindow(pinHwnd, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const int workW = static_cast<int>(workArea.right - workArea.left);
    const int workH = static_cast<int>(workArea.bottom - workArea.top);

    int rpcId = 6110;
    for (const char* modeStr : {"click", "hover", "never"}) {
        ASSERT_TRUE(cfg.set("/capture/pinToolbarTriggerMode", std::string(modeStr)));

        RECT curSzRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &curSzRc));
        const int pinW = static_cast<int>(curSzRc.right - curSzRc.left);
        const int pinH = static_cast<int>(curSzRc.bottom - curSzRc.top);
        const int baseX = static_cast<int>(workArea.left) + (std::max)(40, (workW - pinW) / 3);
        const int baseY = static_cast<int>(workArea.top) + (std::max)(40, (workH - pinH) / 3);
        SetWindowPos(pinHwnd, nullptr, baseX, baseY, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

        RECT origRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &origRc));

        // 1. 双击贴图正中央原地折叠为缩略图（缩略图左上角应偏离原图左上角）
        SendMessageW(pinHwnd, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(pinW / 2, pinH / 2));
        RECT foldRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &foldRc));
        EXPECT_LT(foldRc.right - foldRc.left, pinW) << "mode=" << modeStr;
        EXPECT_LT(foldRc.bottom - foldRc.top, pinH) << "mode=" << modeStr;
        EXPECT_TRUE(foldRc.left != origRc.left || foldRc.top != origRc.top) << "mode=" << modeStr;

        // 2. 折叠态 WM_SETCURSOR 返回 TRUE（展示可抓拖光标 IDC_SIZEALL）
        const LRESULT setCurRes = SendMessageW(
            pinHwnd, WM_SETCURSOR, reinterpret_cast<WPARAM>(pinHwnd), MAKELPARAM(HTCLIENT, WM_MOUSEMOVE));
        EXPECT_EQ(setCurRes, TRUE) << "mode=" << modeStr;

        // 3. 微抖 (< 4 DIP) 保护：拖动 (1, 1) 像素绝不移动缩略图，随后双击展开 100% 回原位零漂移
        const int cx = (std::max)(8, static_cast<int>(foldRc.right - foldRc.left) / 2);
        const int cy = (std::max)(8, static_cast<int>(foldRc.bottom - foldRc.top) / 2);
        SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(cx, cy));
        SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(cx + 1, cy + 1));
        SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(cx + 1, cy + 1));
        RECT afterJitterRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &afterJitterRc));
        EXPECT_EQ(afterJitterRc.left, foldRc.left) << "mode=" << modeStr;
        EXPECT_EQ(afterJitterRc.top, foldRc.top) << "mode=" << modeStr;

        SendMessageW(pinHwnd, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(cx, cy));
        RECT unfoldNoDriftRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &unfoldNoDriftRc));
        EXPECT_EQ(unfoldNoDriftRc.left, origRc.left) << "mode=" << modeStr;
        EXPECT_EQ(unfoldNoDriftRc.top, origRc.top) << "mode=" << modeStr;

        // 4. 超过 4 DIP 真正拖动折叠缩略图（Click / Hover / Never 全部放行，松手绝不弹出外置工具栏）
        SendMessageW(pinHwnd, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(pinW / 2, pinH / 2));
        RECT foldBeforeDragRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &foldBeforeDragRc));

        constexpr int kDragDx = 72;
        constexpr int kDragDy = 56;
        SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(cx, cy));
        SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(cx + kDragDx, cy + kDragDy));
        SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(cx + kDragDx, cy + kDragDy));

        RECT foldAfterDragRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &foldAfterDragRc));
        EXPECT_EQ(foldAfterDragRc.left - foldBeforeDragRc.left, kDragDx) << "mode=" << modeStr;
        EXPECT_EQ(foldAfterDragRc.top - foldBeforeDragRc.top, kDragDy) << "mode=" << modeStr;

        const auto afterFoldDragState = invokeRpc(++rpcId, "capture.inspectPinOcrState", nlohmann::json::object());
        ASSERT_TRUE(afterFoldDragState.value("success", false)) << "mode=" << modeStr;
        EXPECT_FALSE(afterFoldDragState.value("externalToolbarVisible", true)) << "mode=" << modeStr;
        EXPECT_FALSE(afterFoldDragState.value("hoverToolbarVisible", true)) << "mode=" << modeStr;

        // 5. 拖动后再双击展开：按拖动后的缩略图位置就地展开，绝不跳回原位
        SendMessageW(pinHwnd, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(cx, cy));
        RECT unfoldAfterDragRc{};
        ASSERT_TRUE(GetWindowRect(pinHwnd, &unfoldAfterDragRc));
        const RECT expectedUnfold = PinFoldThumbnailPolicy::computeUnfoldWindowRect(
            foldAfterDragRc, origRc, /*foldedMoved=*/true, SIZE{pinW, pinH}, workArea);
        EXPECT_EQ(unfoldAfterDragRc.left, expectedUnfold.left) << "mode=" << modeStr;
        EXPECT_EQ(unfoldAfterDragRc.top, expectedUnfold.top) << "mode=" << modeStr;
        EXPECT_TRUE(unfoldAfterDragRc.left != origRc.left || unfoldAfterDragRc.top != origRc.top)
            << "mode=" << modeStr;
    }

    // 6. 折叠态方向键微调 (Nudge) 后展开：同样视作已移位，就地展开不跳回原位
    ASSERT_TRUE(cfg.set("/capture/pinToolbarTriggerMode", std::string("click")));
    RECT curRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &curRc));
    const int pinW = static_cast<int>(curRc.right - curRc.left);
    const int pinH = static_cast<int>(curRc.bottom - curRc.top);
    const int nudgeBaseX = static_cast<int>(workArea.left) + (std::max)(40, (workW - pinW) / 3);
    const int nudgeBaseY = static_cast<int>(workArea.top) + (std::max)(40, (workH - pinH) / 3);
    SetWindowPos(pinHwnd, nullptr, nudgeBaseX, nudgeBaseY, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    RECT nudgeOrigRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &nudgeOrigRc));

    SendMessageW(pinHwnd, WM_KEYDOWN, 'M', 0);
    RECT foldBeforeNudgeRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &foldBeforeNudgeRc));
    for (int i = 0; i < 16; ++i) {
        SendMessageW(pinHwnd, WM_KEYDOWN, VK_RIGHT, 0);
    }
    for (int i = 0; i < 12; ++i) {
        SendMessageW(pinHwnd, WM_KEYDOWN, VK_DOWN, 0);
    }
    RECT foldAfterNudgeRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &foldAfterNudgeRc));
    EXPECT_GT(foldAfterNudgeRc.left, foldBeforeNudgeRc.left);
    EXPECT_GT(foldAfterNudgeRc.top, foldBeforeNudgeRc.top);

    SendMessageW(pinHwnd, WM_KEYDOWN, 'M', 0);
    RECT unfoldAfterNudgeRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &unfoldAfterNudgeRc));
    const RECT expectedNudgeUnfold = PinFoldThumbnailPolicy::computeUnfoldWindowRect(
        foldAfterNudgeRc, nudgeOrigRc, /*foldedMoved=*/true, SIZE{pinW, pinH}, workArea);
    EXPECT_EQ(unfoldAfterNudgeRc.left, expectedNudgeUnfold.left);
    EXPECT_EQ(unfoldAfterNudgeRc.top, expectedNudgeUnfold.top);
    EXPECT_TRUE(unfoldAfterNudgeRc.left != nudgeOrigRc.left || unfoldAfterNudgeRc.top != nudgeOrigRc.top);
}

// ─────────────────────────────────────────────────────────────────────────────
// GitHub Issue #557: 文本类贴图双轨智能拖出 + 全类贴图右键拖动导出防回退单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(PinDragOutIssue557Test, DropSourceSupportsLeftAndRightButtonCancelAndDrop) {
    using namespace tools3000::capture;

    // 1. 左键模式（默认）：保持左键按住 -> S_OK；松开左键 -> DRAGDROP_S_DROP；Esc 或反键右键 -> CANCEL
    {
        Microsoft::WRL::ComPtr<PinDropSource> leftSrc;
        leftSrc.Attach(new PinDropSource(MK_LBUTTON));
        EXPECT_EQ(leftSrc->dragButtonMask(), static_cast<DWORD>(MK_LBUTTON));
        EXPECT_EQ(leftSrc->QueryContinueDrag(FALSE, MK_LBUTTON), S_OK);
        EXPECT_FALSE(leftSrc->wasCancelledByUser());
        EXPECT_FALSE(leftSrc->wasReleasedDragButton());

        EXPECT_EQ(leftSrc->QueryContinueDrag(FALSE, 0), DRAGDROP_S_DROP);
        EXPECT_TRUE(leftSrc->wasReleasedDragButton());
        EXPECT_FALSE(leftSrc->wasCancelledByUser());

        Microsoft::WRL::ComPtr<PinDropSource> leftEsc;
        leftEsc.Attach(new PinDropSource(MK_LBUTTON));
        EXPECT_EQ(leftEsc->QueryContinueDrag(TRUE, MK_LBUTTON), DRAGDROP_S_CANCEL);
        EXPECT_TRUE(leftEsc->wasCancelledByUser());

        Microsoft::WRL::ComPtr<PinDropSource> leftOpposite;
        leftOpposite.Attach(new PinDropSource(MK_LBUTTON));
        EXPECT_EQ(leftOpposite->QueryContinueDrag(FALSE, MK_LBUTTON | MK_RBUTTON), DRAGDROP_S_CANCEL);
        EXPECT_TRUE(leftOpposite->wasCancelledByUser());
    }

    // 2. 右键模式 (MK_RBUTTON)：按住右键 -> S_OK；松开右键 -> DRAGDROP_S_DROP；Esc 或反键左键 -> CANCEL
    {
        Microsoft::WRL::ComPtr<PinDropSource> rightSrc;
        rightSrc.Attach(new PinDropSource(MK_RBUTTON));
        EXPECT_EQ(rightSrc->dragButtonMask(), static_cast<DWORD>(MK_RBUTTON));
        EXPECT_EQ(rightSrc->QueryContinueDrag(FALSE, MK_RBUTTON), S_OK);
        EXPECT_FALSE(rightSrc->wasCancelledByUser());
        EXPECT_FALSE(rightSrc->wasReleasedDragButton());

        EXPECT_EQ(rightSrc->QueryContinueDrag(FALSE, 0), DRAGDROP_S_DROP);
        EXPECT_TRUE(rightSrc->wasReleasedDragButton());
        EXPECT_FALSE(rightSrc->wasCancelledByUser());

        Microsoft::WRL::ComPtr<PinDropSource> rightEsc;
        rightEsc.Attach(new PinDropSource(MK_RBUTTON));
        EXPECT_EQ(rightEsc->QueryContinueDrag(TRUE, MK_RBUTTON), DRAGDROP_S_CANCEL);
        EXPECT_TRUE(rightEsc->wasCancelledByUser());

        Microsoft::WRL::ComPtr<PinDropSource> rightOpposite;
        rightOpposite.Attach(new PinDropSource(MK_RBUTTON));
        EXPECT_EQ(rightOpposite->QueryContinueDrag(FALSE, MK_RBUTTON | MK_LBUTTON), DRAGDROP_S_CANCEL);
        EXPECT_TRUE(rightOpposite->wasCancelledByUser());
    }
}

TEST(PinDragOutIssue557Test, FileContainerWindowClassificationAndInlineEditGuard) {
    using namespace tools3000::capture;

    // 常见文件容器 -> true
    EXPECT_TRUE(isFileContainerWindow(L"CabinetWClass", L"explorer.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"ExploreWClass", L"explorer.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"Progman", L"explorer.exe", true));
    EXPECT_TRUE(isFileContainerWindow(L"WorkerW", L"explorer.exe", true));
    EXPECT_TRUE(isFileContainerWindow(L"dopus.lister", L"dopus.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"TTOTAL_CMD", L"totalcmd64.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"WinUIDesktopWin32WindowClass", L"files.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"HwndWrapper[OneCommander]", L"onecommander.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"ThunderRT6FormDC", L"xyplorer.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"Q-Dir", L"q-dir_x64.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"TfcForm", L"freecommander.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"Listary_WidgetWin", L"listary.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"FM", L"7zfm.exe", false));
    EXPECT_TRUE(isFileContainerWindow(L"WinRarWindow", L"winrar.exe", false));

    // 桌面无 SHELLDLL_DefView（例如桌面图标重命名 Edit 激活或普通壁纸层）-> false
    EXPECT_FALSE(isFileContainerWindow(L"Progman", L"explorer.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"WorkerW", L"explorer.exe", false));
    // 任务栏虽然是 explorer.exe，绝不可误判为文件容器
    EXPECT_FALSE(isFileContainerWindow(L"Shell_TrayWnd", L"explorer.exe", false));

    // 聊天软件、浏览器、编辑器、终端 -> false
    EXPECT_FALSE(isFileContainerWindow(L"WeChatMainWndForPC", L"wechat.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"Qt51514QWindowIcon", L"weixin.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"TXGuiFoundation", L"qq.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"Chrome_WidgetWin_1", L"chrome.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"Chrome_WidgetWin_1", L"msedge.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"Notepad", L"notepad.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"Chrome_WidgetWin_1", L"code.exe", false));
    EXPECT_FALSE(isFileContainerWindow(L"CASCADIA_HOSTING_WINDOW_CLASS", L"windowsterminal.exe", false));

    // 原生内联编辑控件识别
    EXPECT_TRUE(isInlineTextEditChildClass(L"Edit"));
    EXPECT_TRUE(isInlineTextEditChildClass(L"RICHEDIT50W"));
    EXPECT_TRUE(isInlineTextEditChildClass(L"RichEditD2DPT"));
    EXPECT_FALSE(isInlineTextEditChildClass(L"DirectUIHWND"));
    EXPECT_FALSE(isInlineTextEditChildClass(L"SysListView32"));
}

TEST(PinDragOutIssue557Test, WriteTempPinTextDragFileUtf8NoBomNamingAndUniqueSubdir) {
    using namespace tools3000::capture;

    auto readRawBytes = [](const std::filesystem::path& p) -> std::vector<uint8_t> {
        std::ifstream ifs(p, std::ios::binary);
        if (!ifs) return {};
        return std::vector<uint8_t>(std::istreambuf_iterator<char>(ifs), std::istreambuf_iterator<char>());
    };

    std::vector<std::filesystem::path> cleanupDirs;
    struct CleanupGuard {
        std::vector<std::filesystem::path>& dirs;
        ~CleanupGuard() {
            for (const auto& d : dirs) {
                std::error_code ec;
                std::filesystem::remove_all(d, ec);
            }
        }
    } guard{cleanupDirs};

    // 1. 正文首行清洗命名（跳过前导空行）+ UTF-8 无 BOM 验证
    const std::wstring body1 = L"\r\n  Google Chrome  \r\n第二行中文内容 UTF-8";
    const std::wstring path1 = PinOleDragDrop::writeTempPinTextDragFile(body1);
    ASSERT_FALSE(path1.empty());
    const std::filesystem::path fsPath1(path1);
    cleanupDirs.push_back(fsPath1.parent_path());
    ASSERT_TRUE(std::filesystem::exists(fsPath1));
    EXPECT_EQ(fsPath1.filename().wstring(), L"Google Chrome.txt");
    EXPECT_EQ(fsPath1.parent_path().filename().wstring().rfind(L"t_", 0), 0u);

    const auto bytes1 = readRawBytes(fsPath1);
    const std::string expectedUtf8 = tools3000::core::WinUtils::wstringToUtf8(body1);
    ASSERT_EQ(bytes1.size(), expectedUtf8.size());
    EXPECT_EQ(std::memcmp(bytes1.data(), expectedUtf8.data(), expectedUtf8.size()), 0);
    // 严格无 UTF-8 BOM (EF BB BF)
    EXPECT_FALSE(bytes1.size() >= 3u && bytes1[0] == 0xEFu && bytes1[1] == 0xBBu && bytes1[2] == 0xBFu);

    // 2. 连续两次相同正文落盘于不同序列子目录，零撞名覆盖
    const std::wstring path1b = PinOleDragDrop::writeTempPinTextDragFile(body1);
    ASSERT_FALSE(path1b.empty());
    const std::filesystem::path fsPath1b(path1b);
    cleanupDirs.push_back(fsPath1b.parent_path());
    EXPECT_EQ(fsPath1b.filename().wstring(), L"Google Chrome.txt");
    EXPECT_NE(fsPath1b.parent_path(), fsPath1.parent_path());
    EXPECT_TRUE(std::filesystem::exists(fsPath1));
    EXPECT_TRUE(std::filesystem::exists(fsPath1b));

    // 3. 备注优先命名 + 非法字符过滤
    const std::wstring pathNote = PinOleDragDrop::writeTempPinTextDragFile(
        L"Line A\nLine B", "客户需求: 2026/Q4*? <终版>");
    ASSERT_FALSE(pathNote.empty());
    const std::filesystem::path fsPathNote(pathNote);
    cleanupDirs.push_back(fsPathNote.parent_path());
    EXPECT_EQ(fsPathNote.filename().wstring(), L"客户需求_ 2026_Q4_ _终版.txt");

    // 4. 色卡文本 (#3B82F6) 与 Windows 保留设备名规避
    EXPECT_EQ(deriveTextDragFileStemUtf8(L"#3B82F6"), "#3B82F6");
    EXPECT_EQ(deriveTextDragFileStemUtf8(L"CON"), "CON_");
    EXPECT_EQ(deriveTextDragFileStemUtf8(L"///:::***???"), "");
    // 超长中文首行安全截断且不撕裂 UTF-8 码点
    const std::wstring longZh(80, L'测');
    const std::string truncated = deriveTextDragFileStemUtf8(longZh);
    EXPECT_FALSE(truncated.empty());
    EXPECT_LE(truncated.size(), PinDragOutConstants::kMaxTextDragStemCodepoints * 3u);
    EXPECT_EQ(tools3000::core::WinUtils::utf8ToWstring(truncated).size(),
              PinDragOutConstants::kMaxTextDragStemCodepoints);
}

TEST(PinDragOutIssue557Test, PinTextDataObjectDynamicFormatNegotiationAndFallbackPolicy) {
    using namespace tools3000::capture;

    bool overFileContainer = false;
    const std::wstring sampleText = L"Hello 微信 & Explorer\r\nLine 2";
    Microsoft::WRL::ComPtr<PinTextDataObject> dataObj;
    dataObj.Attach(new PinTextDataObject(
        sampleText,
        "双轨测试备注",
        nullptr,
        [&overFileContainer]() { return overFileContainer; }));

    FORMATETC fmtHdrop{CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    FORMATETC fmtUnicode{CF_UNICODETEXT, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    FORMATETC fmtAnsi{CF_TEXT, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};

    // 1. 非文件容器（模拟微信/QQ/浏览器/编辑器）：
    //    绝不暴露 CF_HDROP，只暴露 CF_UNICODETEXT + CF_TEXT，且零磁盘临时文件写出！
    overFileContainer = false;
    EXPECT_NE(dataObj->QueryGetData(&fmtHdrop), S_OK);
    EXPECT_EQ(dataObj->QueryGetData(&fmtUnicode), S_OK);
    EXPECT_EQ(dataObj->QueryGetData(&fmtAnsi), S_OK);

    {
        STGMEDIUM deniedMed{};
        EXPECT_NE(dataObj->GetData(&fmtHdrop, &deniedMed), S_OK);
        EXPECT_TRUE(dataObj->lazyTempFilePath().empty());
        EXPECT_FALSE(dataObj->wasOleFileRead());
    }
    {
        Microsoft::WRL::ComPtr<IEnumFORMATETC> enumFmt;
        ASSERT_EQ(dataObj->EnumFormatEtc(DATADIR_GET, &enumFmt), S_OK);
        std::vector<CLIPFORMAT> listed;
        FORMATETC item{};
        ULONG fetched = 0;
        while (enumFmt->Next(1, &item, &fetched) == S_OK && fetched == 1) {
            listed.push_back(item.cfFormat);
        }
        EXPECT_EQ(std::find(listed.begin(), listed.end(), CF_HDROP), listed.end());
        EXPECT_NE(std::find(listed.begin(), listed.end(), CF_UNICODETEXT), listed.end());
        EXPECT_NE(std::find(listed.begin(), listed.end(), CF_TEXT), listed.end());
    }
    {
        STGMEDIUM textMed{};
        ASSERT_EQ(dataObj->GetData(&fmtUnicode, &textMed), S_OK);
        ASSERT_EQ(textMed.tymed, TYMED_HGLOBAL);
        const auto* wstr = static_cast<const wchar_t*>(GlobalLock(textMed.hGlobal));
        ASSERT_NE(wstr, nullptr);
        EXPECT_EQ(std::wstring(wstr), sampleText);
        GlobalUnlock(textMed.hGlobal);
        ReleaseStgMedium(&textMed);
        EXPECT_TRUE(dataObj->wasOleTextRead());
        EXPECT_TRUE(dataObj->lazyTempFilePath().empty());
    }

    // 2. 动态切换至文件容器（模拟滑入桌面/资源管理器）：
    //    仅暴露 CF_HDROP，惰性落盘 UTF-8 无 BOM .txt，二次请求复用同一路径！
    overFileContainer = true;
    EXPECT_EQ(dataObj->QueryGetData(&fmtHdrop), S_OK);
    EXPECT_NE(dataObj->QueryGetData(&fmtUnicode), S_OK);
    EXPECT_NE(dataObj->QueryGetData(&fmtAnsi), S_OK);

    {
        Microsoft::WRL::ComPtr<IEnumFORMATETC> enumFmt;
        ASSERT_EQ(dataObj->EnumFormatEtc(DATADIR_GET, &enumFmt), S_OK);
        std::vector<CLIPFORMAT> listed;
        FORMATETC item{};
        ULONG fetched = 0;
        while (enumFmt->Next(1, &item, &fetched) == S_OK && fetched == 1) {
            listed.push_back(item.cfFormat);
        }
        ASSERT_EQ(listed.size(), 1u);
        EXPECT_EQ(listed[0], CF_HDROP);
    }

    std::wstring droppedFile1;
    {
        STGMEDIUM fileMed{};
        ASSERT_EQ(dataObj->GetData(&fmtHdrop, &fileMed), S_OK);
        ASSERT_EQ(fileMed.tymed, TYMED_HGLOBAL);
        const UINT count = DragQueryFileW(static_cast<HDROP>(fileMed.hGlobal), 0xFFFFFFFFu, nullptr, 0);
        ASSERT_EQ(count, 1u);
        wchar_t pathBuf[MAX_PATH]{};
        DragQueryFileW(static_cast<HDROP>(fileMed.hGlobal), 0, pathBuf, MAX_PATH);
        droppedFile1 = pathBuf;
        ReleaseStgMedium(&fileMed);
    }
    ASSERT_FALSE(droppedFile1.empty());
    EXPECT_TRUE(dataObj->wasOleFileRead());
    EXPECT_EQ(dataObj->lazyTempFilePath(), droppedFile1);
    const std::filesystem::path fsDropped(droppedFile1);
    EXPECT_TRUE(std::filesystem::exists(fsDropped));
    EXPECT_EQ(fsDropped.filename().wstring(), L"双轨测试备注.txt");

    // 第二次 GetData(CF_HDROP) 必须惰性复用同一临时文件
    {
        STGMEDIUM fileMed2{};
        ASSERT_EQ(dataObj->GetData(&fmtHdrop, &fileMed2), S_OK);
        wchar_t pathBuf2[MAX_PATH]{};
        DragQueryFileW(static_cast<HDROP>(fileMed2.hGlobal), 0, pathBuf2, MAX_PATH);
        EXPECT_EQ(std::wstring(pathBuf2), droppedFile1);
        ReleaseStgMedium(&fileMed2);
    }
    std::error_code rmEc;
    std::filesystem::remove_all(fsDropped.parent_path(), rmEc);

    // 3. 文本双轨启用策略（有标注覆盖或译图展示时保留图片拖出）
    EXPECT_TRUE(shouldUseTextDualTrackDrag(true, false, false));
    EXPECT_FALSE(shouldUseTextDualTrackDrag(true, true, false));
    EXPECT_FALSE(shouldUseTextDualTrackDrag(true, false, true));
    EXPECT_FALSE(shouldUseTextDualTrackDrag(false, false, false));

    // 4. 安全粘贴兜底防双贴策略
    EXPECT_TRUE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, false, false, false, true));
    // OLE 已被消费或读取文本/文件 -> 严禁再发 Ctrl+V
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_COPY, false, true, false, false, false, true));
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, true, false, false, true));
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, false, true, false, true));
    // Esc/反键取消、文件容器或非安全客户区 -> 严禁兜底
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_CANCEL, DROPEFFECT_NONE, true, false, false, false, false, true));
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_NONE, true, true, false, false, false, true));
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, false, false, true, true));
    EXPECT_FALSE(shouldEngageTextDropPasteFallback(
        DRAGDROP_S_DROP, DROPEFFECT_NONE, false, true, false, false, false, false));
}

TEST(PinDragOutIssue557Test, RightDragOutThresholdDistinguishesShortClickFromDrag) {
    using namespace tools3000::capture;

    // 100% DPI: 阈值 6px
    EXPECT_FLOAT_EQ(computeRightDragOutThresholdPx(1.0f), 6.0f);
    EXPECT_FALSE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{100, 100}, 1.0f));
    EXPECT_FALSE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{105, 100}, 1.0f)); // 5.0 < 6
    EXPECT_FALSE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{104, 104}, 1.0f)); // 5.66 < 6
    EXPECT_TRUE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{106, 100}, 1.0f));  // 6.0 >= 6
    EXPECT_TRUE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{94, 100}, 1.0f));   // 6.0 >= 6
    EXPECT_TRUE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{105, 104}, 1.0f));  // 6.40 >= 6

    // 150% DPI (9px) 与 200% DPI (12px) 与非正 DPI 兜底 (6px)
    EXPECT_FLOAT_EQ(computeRightDragOutThresholdPx(1.5f), 9.0f);
    EXPECT_FALSE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{108, 100}, 1.5f));
    EXPECT_TRUE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{109, 100}, 1.5f));

    EXPECT_FLOAT_EQ(computeRightDragOutThresholdPx(2.0f), 12.0f);
    EXPECT_FALSE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{111, 100}, 2.0f));
    EXPECT_TRUE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{112, 100}, 2.0f));

    EXPECT_FLOAT_EQ(computeRightDragOutThresholdPx(0.0f), 6.0f);
    EXPECT_FLOAT_EQ(computeRightDragOutThresholdPx(0.5f), 6.0f);
    EXPECT_FALSE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{105, 100}, 0.5f));
    EXPECT_TRUE(hasExceededRightDragOutThreshold(POINT{100, 100}, POINT{106, 100}, 0.5f));
}

#include "capture/pin/PinTranslateBarWindow.h"
#include "capture/editor/TransientResultOverlay.h"

TEST(PinTranslateBarExternalIssue571Test, ExternalPlacementZeroOverlapAvoidsNoteCaptionFloatingBarAndScreenEdges) {
    using namespace tools3000::capture;

    auto rectsOverlap = [](const RECT& a, const RECT& b) noexcept -> bool {
        return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
    };

    const RECT workArea{0, 0, 1920, 1040};
    const float barW = 280.0f;
    const float barH = 30.0f;

    // 1. 常规贴图（包括小尺寸贴图）：稳落贴图正下方外侧，与贴图 0 像素重叠
    {
        const RECT smallPin{600, 320, 760, 400};
        const auto placed = PinTranslateBarWindow::computeExternalPlacement(
            smallPin, barW, barH, 1.0f, workArea, nullptr, nullptr);
        EXPECT_EQ(placed.dockSide, PinTranslateBarDockSide::Below);
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, smallPin));
        EXPECT_GE(placed.panelScreenRect.top, smallPin.bottom + 6);
        EXPECT_GE(placed.panelScreenRect.left, workArea.left);
        EXPECT_LE(placed.panelScreenRect.right, workArea.right);
        EXPECT_LE(placed.panelScreenRect.bottom, workArea.bottom);
    }

    // 2. 贴图下方已有备注胶囊：外置翻译条自动下移避让，与贴图及备注胶囊均 0 重叠
    {
        const RECT midPin{500, 300, 900, 560};
        const RECT noteCaption{580, 566, 820, 592};
        const auto placed = PinTranslateBarWindow::computeExternalPlacement(
            midPin, barW, barH, 1.0f, workArea, &noteCaption, nullptr);
        EXPECT_EQ(placed.dockSide, PinTranslateBarDockSide::Below);
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, midPin));
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, noteCaption));
        EXPECT_GE(placed.panelScreenRect.top, noteCaption.bottom + 6);
    }

    // 3. 贴图贴近工作区底边且上方已有顶部悬停工具栏：自动翻转至贴图上方并避让顶部工具栏，三者 0 重叠
    {
        const RECT bottomPin{500, 780, 900, 1030};
        const RECT topFloatingBar{520, 742, 880, 774};
        const auto placed = PinTranslateBarWindow::computeExternalPlacement(
            bottomPin, barW, barH, 1.0f, workArea, nullptr, &topFloatingBar);
        EXPECT_EQ(placed.dockSide, PinTranslateBarDockSide::Above);
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, bottomPin));
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, topFloatingBar));
        EXPECT_LE(placed.panelScreenRect.bottom, topFloatingBar.top - 6);
        EXPECT_GE(placed.panelScreenRect.top, workArea.top);
    }

    // 4. 超长竖图上下顶满工作区：自动外靠贴图右侧外沿，0 像素压图
    {
        const RECT tallCenterPin{500, 8, 900, 1032};
        const auto placed = PinTranslateBarWindow::computeExternalPlacement(
            tallCenterPin, barW, barH, 1.0f, workArea, nullptr, nullptr);
        EXPECT_EQ(placed.dockSide, PinTranslateBarDockSide::RightOutside);
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, tallCenterPin));
        EXPECT_GE(placed.panelScreenRect.left, tallCenterPin.right + 6);
    }

    // 5. 超长竖图上下顶满且紧贴工作区右侧：自动外靠贴图左侧外沿，0 像素压图
    {
        const RECT tallRightPin{1500, 8, 1916, 1032};
        const auto placed = PinTranslateBarWindow::computeExternalPlacement(
            tallRightPin, barW, barH, 1.0f, workArea, nullptr, nullptr);
        EXPECT_EQ(placed.dockSide, PinTranslateBarDockSide::LeftOutside);
        EXPECT_FALSE(rectsOverlap(placed.panelScreenRect, tallRightPin));
        EXPECT_LE(placed.panelScreenRect.right, tallRightPin.left - 6);
    }

    // 6. 四向安全悬停走廊桥接：鼠标从贴图底边穿过备注胶囊间隙移往外置翻译条全程保活不断连
    {
        const RECT pinRc{500, 300, 900, 560};
        const RECT barRc{560, 598, 840, 628}; // 中间留有备注胶囊间隙 (560..598)
        EXPECT_TRUE(PinTranslateBarWindow::isPointInSafeHoverCorridor(
            pinRc, barRc, PinTranslateBarDockSide::Below, 1.0f, POINT{700, 580}));
        EXPECT_TRUE(PinTranslateBarWindow::isPointInSafeHoverCorridor(
            pinRc, barRc, PinTranslateBarDockSide::Below, 1.0f, POINT{700, 612}));
        // 从贴图底角斜向直奔翻译条
        EXPECT_TRUE(PinTranslateBarWindow::isPointInSafeHoverCorridor(
            pinRc, barRc, PinTranslateBarDockSide::Below, 1.0f, POINT{545, 572}));
        // 明显远离翻译条与走廊外侧的点必须返回 false，绝不粘滞
        EXPECT_FALSE(PinTranslateBarWindow::isPointInSafeHoverCorridor(
            pinRc, barRc, PinTranslateBarDockSide::Below, 1.0f, POINT{400, 612}));
        EXPECT_FALSE(PinTranslateBarWindow::isPointInSafeHoverCorridor(
            pinRc, barRc, PinTranslateBarDockSide::Below, 1.0f, POINT{700, 680}));
    }
}

TEST(TransientOverlayDragIssue571Test, CapsuleBlankAndEdgeBandAllowDragWhileButtonsAndInnerTextPreserveActions) {
    using namespace tools3000::capture;

    const SIZE clientSz{420, 260};
    const D2D1_RECT_F imageRect = D2D1::RectF(10.0f, 10.0f, 410.0f, 200.0f);
    const D2D1_RECT_F barRect = D2D1::RectF(40.0f, 208.0f, 380.0f, 242.0f);
    const float edgeBand1x = TransientResultOverlay::kWindowEdgeDragBandDip; // 6.0f

    // 1. 悬浮胶囊内部空白区（左右边距、按钮间缝隙，hitAnyBarButton == false）-> 可直接拖动整浮窗
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{43, 225}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/false,
        clientSz, edgeBand1x, &imageRect));
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{210, 210}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/false,
        clientSz, edgeBand1x, &imageRect));

    // 2. 命中悬浮胶囊按钮区（hitAnyBarButton == true）-> 绝不误拖，保持按钮点击
    EXPECT_FALSE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{90, 225}, barRect, /*hitAnyBarButton=*/true, /*hitAnyTextBox=*/false,
        clientSz, edgeBand1x, &imageRect));

    // 3. 窗口四周外沿窄边框带（即使紧邻/命中文字框 hitAnyTextBox == true）-> 可直接拖动整浮窗
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{3, 100}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{417, 100}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{200, 4}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));

    // 4. 图像卡片四周窄边框带（满屏文字贴边小图场景，hitAnyTextBox == true）-> 抓图像边缘可直接拖窗
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{14, 100}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{406, 100}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{200, 14}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{200, 196}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));

    // 5. 画布正文文字框内部（非胶囊空白、非边缘带）-> 走文字划选，绝不拖窗
    EXPECT_FALSE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{200, 100}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        clientSz, edgeBand1x, &imageRect));

    // 6. 画布非文字空白区 -> 流畅拖窗
    EXPECT_TRUE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{200, 100}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/false,
        clientSz, edgeBand1x, &imageRect));

    // 7. 200% 高分屏缩放带（12px）与超矮单行图防边缘带吞噬中心选字区
    const D2D1_RECT_F tinyLineImg = D2D1::RectF(10.0f, 10.0f, 250.0f, 32.0f); // 仅 22px 高
    EXPECT_FALSE(TransientResultOverlay::shouldStartWindowDragAt(
        POINT{130, 21}, barRect, /*hitAnyBarButton=*/false, /*hitAnyTextBox=*/true,
        SIZE{260, 100}, edgeBand1x * 2.0f, &tinyLineImg));
}
