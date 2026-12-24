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
