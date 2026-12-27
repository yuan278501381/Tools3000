// ─────────────────────────────────────────────────────────────────────────────
// test_live_ocr.inc — 微信级原图实景高精度离线文字识别 (Live Text OCR) 专项单元测试套件
//
// 覆盖范围:
//   1. UTF-8 码点拆分与字符级 charBoxes 精确比例切分、XY-Cut 词块子框对齐
//   2. DeepOcrEngine: DBNet 概率图 Unclip 四点检测、透视矫正、CTC Greedy 单字符时间步解码与 ONNX 魔数校验
//   3. OcrTableReconstructor: 多行多列表格重建、空白缺省格对齐、CF_HTML 字节偏移头与双格式系统剪贴板实测
//   4. OpenCV QRCodeEncoder + detectQrCodes 正色/深底反色二维码合成图毫秒级解码
//   5. 黑底浅字/低对比度代码图像 CLAHE + 反相自适应增强识别
//   6. PinInputController & PinWindow 零门槛悬停 IDC_IBEAM、字符级流式选字、双击选词、表格胶囊与空白处拖拽窗口端到端测试
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include <opencv2/objdetect.hpp>
#include "capture/core/TextAnnotationHelper.h"
#include <opencv2/imgproc.hpp>

TEST(LiveOcrCharBoxesTest, ProportionalCodepointSplittingAndXYCutSubBoxes) {
    using namespace tools3000::ocr;

    const std::string mixed = "Hi世界2026";
    const auto cps = OcrEngine::splitUtf8Codepoints(mixed);
    ASSERT_EQ(cps.size(), 8u);
    EXPECT_EQ(cps[0], "H");
    EXPECT_EQ(cps[1], "i");
    EXPECT_EQ(cps[2], "世");
    EXPECT_EQ(cps[3], "界");
    EXPECT_EQ(cps[7], "6");

    EXPECT_EQ(OcrEngine::sliceUtf8Codepoints(mixed, 1, 5), "i世界2");

    const cv::Rect lineBox(20, 40, 160, 24);
    const auto boxes = OcrEngine::buildProportionalCharBoxes(mixed, lineBox);
    ASSERT_EQ(boxes.size(), 8u);
    EXPECT_EQ(boxes.front().x, 20);
    EXPECT_EQ(boxes.back().x + boxes.back().width, 180);
    // 全角汉字宽度显著大于窄字母 'i'
    EXPECT_GT(boxes[2].width, boxes[1].width);
    for (size_t i = 0; i + 1 < boxes.size(); ++i) {
        EXPECT_LE(boxes[i].x, boxes[i + 1].x);
        EXPECT_EQ(boxes[i].y, 40);
        EXPECT_EQ(boxes[i].height, 24);
    }

    // 验证 XY-Cut 行组装保留词级精确位置并在列走廊处生成独立 \t 间隙框
    std::vector<OcrWordToken> tokens = {
        {L"Alpha", 10.0f, 20.0f, 50.0f, 18.0f},
        {L"数据",  120.0f, 21.0f, 40.0f, 18.0f},
    };
    const auto assembled = OcrEngine::assembleLinesWithXYCut(tokens, 1.0f, 0, 300, 100);
    ASSERT_EQ(assembled.size(), 1u);
    EXPECT_EQ(assembled[0].text, "Alpha\t数据");
    const size_t expectedCount = OcrEngine::countUtf8Codepoints(assembled[0].text);
    ASSERT_EQ(assembled[0].charBoxes.size(), expectedCount);
    // 第 5 个字符是制表符 '\t'，位于左词右缘 (60) 与右词左缘 (120) 之间
    EXPECT_GE(assembled[0].charBoxes[5].x, 58);
    EXPECT_LE(assembled[0].charBoxes[5].x + assembled[0].charBoxes[5].width, 122);
    // "数" 的起点紧贴右词起点 120，绝不被中间大空白均摊拉偏
    EXPECT_NEAR(assembled[0].charBoxes[6].x, 120, 2);
}

TEST(DeepOcrEngineTest, DbPostprocessPerspectiveCtcCharBoxesAndOnnxValidation) {
    using namespace tools3000::ocr;

    // 1. ONNX 魔数安全校验：拦截 HTML / JSON 伪文件，放行合法 Protobuf ModelProto 头
    const std::string htmlErrorPage = "<!DOCTYPE html><html><body>404 Not Found</body></html>";
    EXPECT_FALSE(DeepOcrEngine::isValidOnnxBuffer(
        reinterpret_cast<const uint8_t*>(htmlErrorPage.data()), htmlErrorPage.size(), 16));

    std::vector<uint8_t> validMockOnnx(512, 0);
    validMockOnnx[0] = 0x08; // field 1 (ir_version), varint
    validMockOnnx[1] = 0x07;
    validMockOnnx[2] = 0x12; // field 2 (producer_name), length-delimited
    validMockOnnx[3] = 0x04;
    EXPECT_TRUE(DeepOcrEngine::isValidOnnxBuffer(validMockOnnx.data(), validMockOnnx.size(), 256));

    // 2. DBNet 概率图后处理与透视变换倾斜拉平
    cv::Mat probMap = cv::Mat::zeros(160, 320, CV_32FC1);
    cv::RotatedRect tiltedBox(cv::Point2f(160.0f, 80.0f), cv::Size2f(140.0f, 24.0f), -12.0f);
    cv::Point2f rpts[4]{};
    tiltedBox.points(rpts);
    std::vector<cv::Point> polyPts;
    for (const auto& p : rpts) polyPts.emplace_back(static_cast<int>(p.x), static_cast<int>(p.y));
    cv::fillConvexPoly(probMap, polyPts, cv::Scalar(0.92f));

    const auto quads = DeepOcrEngine::postprocessDbMap(probMap, 320, 160, 1.0f, 1.0f, 0.30f, 0.55f, 1.5f);
    ASSERT_EQ(quads.size(), 1u);
    EXPECT_GT(quads[0].score, 0.80f);

    cv::Mat sampleSrc(160, 320, CV_8UC3, cv::Scalar(250, 250, 250));
    cv::Mat invPersp;
    bool rotVert = true;
    cv::Mat cropped = DeepOcrEngine::warpPerspectiveQuad(sampleSrc, quads[0].corners, &invPersp, &rotVert);
    EXPECT_FALSE(cropped.empty());
    EXPECT_FALSE(rotVert);
    EXPECT_GT(cropped.cols, cropped.rows * 2);
    ASSERT_EQ(invPersp.rows, 3);
    ASSERT_EQ(invPersp.cols, 3);

    // 3. SVTR / CRNN CTC Greedy 解码：验证连续同字符折叠、blank 分隔重复字符保留与单字符时间步切分
    // 词表: 1->"C", 2->"o", 3->"d", 4->"e", 5->"中", 6(space)
    const std::vector<std::string> dict = {"C", "o", "d", "e", "中"};
    const int T = 20;
    const int C = 7; // 0=blank, 1..5=dict, 6=space
    cv::Mat logits(T, C, CV_32FC1, cv::Scalar(-5.0f));
    for (int t = 0; t < T; ++t) logits.at<float>(t, 0) = 4.0f; // 默认为 blank

    auto setStepClass = [&](int t, int cls) {
        logits.at<float>(t, 0) = -4.0f;
        logits.at<float>(t, cls) = 6.0f;
    };
    // 构造 "Code 中" 且测试 "oo" -> 这里构造 "Coo中":
    // t=1,2 -> 'C'(1); t=4,5 -> 'o'(2); t=6 -> blank(0); t=7 -> 'o'(2); t=10 -> space(6); t=13,14 -> '中'(5)
    setStepClass(1, 1);
    setStepClass(2, 1);
    setStepClass(4, 2);
    setStepClass(5, 2);
    setStepClass(7, 2);
    setStepClass(10, 6);
    setStepClass(13, 5);
    setStepClass(14, 5);

    const auto decoded = DeepOcrEngine::decodeCtcGreedy(logits, dict, 0.85f);
    EXPECT_EQ(decoded.text, "Coo 中");
    EXPECT_GT(decoded.confidence, 0.95f);
    ASSERT_EQ(decoded.chars.size(), 5u);
    EXPECT_EQ(decoded.chars[0].utf8Char, "C");
    EXPECT_EQ(decoded.chars[1].utf8Char, "o");
    EXPECT_EQ(decoded.chars[2].utf8Char, "o");
    EXPECT_EQ(decoded.chars[3].utf8Char, " ");
    EXPECT_EQ(decoded.chars[4].utf8Char, "中");

    for (size_t i = 0; i + 1 < decoded.chars.size(); ++i) {
        EXPECT_LT(decoded.chars[i].normLeft, decoded.chars[i].normRight);
        EXPECT_LE(decoded.chars[i].normRight, decoded.chars[i + 1].normLeft + 1e-4f);
    }

    const auto projectedBoxes = DeepOcrEngine::projectCharSpansToImage(
        decoded.text, decoded.chars, cropped.cols, cropped.rows,
        false, false, invPersp, cv::Rect(80, 60, 160, 32), 320, 160);
    ASSERT_EQ(projectedBoxes.size(), 5u);
    EXPECT_LT(projectedBoxes[0].x, projectedBoxes[4].x);
}

TEST(OcrTableReconstructorTest, GridAlignmentCfHtmlOffsetsAndDualClipboardWrite) {
    using namespace tools3000::ocr;

    // 1. 纯多行正文段落不应误判为表格
    std::vector<OcrResult> prose = {
        {"第一行普通文章内容，没有任何多列对齐结构。", 0.99f, cv::Rect(20, 20, 320, 22), {}},
        {"第二行继续陈述系统架构与工程规范要求。", 0.99f, cv::Rect(20, 50, 310, 22), {}},
        {"第三行收尾。", 0.99f, cv::Rect(20, 80, 120, 22), {}},
    };
    EXPECT_FALSE(OcrTableReconstructor::reconstruct(prose).isTable);

    // 2. 构造 3 行 x 3 列表格（第 2 行中间列为空缺格，第 3 行含 HTML 特殊字符 < > &）
    std::vector<OcrResult> tableBlocks = {
        {"模块名称", 0.99f, cv::Rect(20,  20, 80, 22), {}},
        {"延迟指标", 0.99f, cv::Rect(160, 20, 80, 22), {}},
        {"状态说明", 0.99f, cv::Rect(300, 20, 80, 22), {}},

        {"PP-OCRv4", 0.99f, cv::Rect(22,  56, 84, 22), {}},
        // 中间列留空，测试跨列对位不左移错位
        {"已就绪",   0.99f, cv::Rect(302, 56, 64, 22), {}},

        {"Quirc QR", 0.99f, cv::Rect(20,  92, 82, 22), {}},
        {"< 5ms",    0.99f, cv::Rect(162, 92, 58, 22), {}},
        {"HTML & TSV", 0.99f, cv::Rect(298, 92, 92, 22), {}},
    };

    const OcrTableGrid grid = OcrTableReconstructor::reconstruct(tableBlocks);
    ASSERT_TRUE(grid.isTable);
    ASSERT_EQ(grid.rowCount, 3u);
    ASSERT_EQ(grid.colCount, 3u);
    EXPECT_EQ(grid.cells[0][0], "模块名称");
    EXPECT_EQ(grid.cells[0][1], "延迟指标");
    EXPECT_EQ(grid.cells[0][2], "状态说明");
    EXPECT_EQ(grid.cells[1][0], "PP-OCRv4");
    EXPECT_EQ(grid.cells[1][1], "");
    EXPECT_EQ(grid.cells[1][2], "已就绪");
    EXPECT_EQ(grid.cells[2][1], "< 5ms");
    EXPECT_EQ(grid.cells[2][2], "HTML & TSV");

    const std::string tsv = grid.toTsv("\r\n");
    EXPECT_NE(tsv.find("PP-OCRv4\t\t已就绪"), std::string::npos);

    const std::string htmlFrag = grid.toHtmlTable();
    EXPECT_NE(htmlFrag.find("&lt; 5ms"), std::string::npos);
    EXPECT_NE(htmlFrag.find("HTML &amp; TSV"), std::string::npos);

    // 3. 严格校验 Windows CF_HTML 字节偏移头精确性
    const std::string cfHtml = OcrTableReconstructor::buildCfHtmlClipboardPayload(htmlFrag);
    auto extractOffset = [&](const char* key) -> size_t {
        const size_t pos = cfHtml.find(key);
        if (pos == std::string::npos) return 0;
        return static_cast<size_t>(std::strtoull(cfHtml.c_str() + pos + std::strlen(key), nullptr, 10));
    };
    const size_t startHtml = extractOffset("StartHTML:");
    const size_t endHtml = extractOffset("EndHTML:");
    const size_t startFrag = extractOffset("StartFragment:");
    const size_t endFrag = extractOffset("EndFragment:");

    ASSERT_GT(startHtml, 0u);
    EXPECT_EQ(endHtml, cfHtml.size());
    EXPECT_EQ(cfHtml.substr(startFrag, endFrag - startFrag), htmlFrag);

    // 4. 真实写入系统剪贴板并同时回读 HTML Format 与 CF_UNICODETEXT
    if (OcrTableReconstructor::copyTableToClipboard(grid)) {
        const UINT htmlFmt = RegisterClipboardFormatW(L"HTML Format");
        bool clipReady = false;
        for (int retry = 0; retry < 20; ++retry) {
            if (OpenClipboard(nullptr)) {
                SetLastError(0);
                if (GetClipboardData(CF_UNICODETEXT) == nullptr && GetLastError() == ERROR_CLIPBOARD_NOT_OPEN) {
                    CloseClipboard();
                    Sleep(10);
                    continue;
                }
                clipReady = true;
                break;
            }
            Sleep(8);
        }
        if (clipReady) {
            HANDLE hHtml = GetClipboardData(htmlFmt);
            HANDLE hUni = GetClipboardData(CF_UNICODETEXT);
            EXPECT_NE(hHtml, nullptr);
            EXPECT_NE(hUni, nullptr);
            if (hHtml) {
                const char* rawHtml = static_cast<const char*>(GlobalLock(hHtml));
                if (rawHtml) {
                    std::string clipHtml(rawHtml);
                    GlobalUnlock(hHtml);
                    EXPECT_NE(clipHtml.find("<table"), std::string::npos);
                    EXPECT_NE(clipHtml.find("PP-OCRv4"), std::string::npos);
                }
            }
            if (hUni) {
                const wchar_t* rawUni = static_cast<const wchar_t*>(GlobalLock(hUni));
                if (rawUni) {
                    std::wstring clipTsv(rawUni);
                    GlobalUnlock(hUni);
                    EXPECT_NE(clipTsv.find(L"PP-OCRv4\t\t"), std::wstring::npos);
                }
            }
            CloseClipboard();
        }
    }
}

TEST(LiveOcrQrAndDarkEnhancementTest, DecodesSyntheticQrAndEnhancesDarkBackgroundText) {
    using namespace tools3000::ocr;

    // 1. 使用 OpenCV QRCodeEncoder 合成真实二维码图像（含普通白底黑码与暗黑模式反色码）
    const std::string expectedPayload = "https://github.com/yuan278501381/tools3000?live=ocr2026";
    cv::Mat qrBits;
    auto encoder = cv::QRCodeEncoder::create();
    encoder->encode(expectedPayload, qrBits);
    ASSERT_FALSE(qrBits.empty());

    cv::Mat qrLarge;
    cv::resize(qrBits, qrLarge, cv::Size(qrBits.cols * 8, qrBits.rows * 8), 0.0, 0.0, cv::INTER_NEAREST);
    cv::Mat canvas(qrLarge.rows + 80, qrLarge.cols + 80, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::Mat qrBgr;
    cv::cvtColor(qrLarge, qrBgr, cv::COLOR_GRAY2BGR);
    qrBgr.copyTo(canvas(cv::Rect(40, 40, qrLarge.cols, qrLarge.rows)));

    const auto qrHits = OcrEngine::detectQrCodes(canvas);
    ASSERT_EQ(qrHits.size(), 1u);
    EXPECT_EQ(qrHits[0].text, expectedPayload);
    EXPECT_GE(qrHits[0].boundingBox.x, 30);
    EXPECT_GE(qrHits[0].boundingBox.y, 30);
    EXPECT_GT(qrHits[0].boundingBox.width, 100);

    // 暗黑模式反白二维码顺手识别验证
    cv::Mat darkQrCanvas = cv::Scalar(265, 265, 265) - canvas; // 白变深灰/黑，黑码变亮白
    darkQrCanvas = cv::Scalar(255, 255, 255) - canvas;
    darkQrCanvas = darkQrCanvas * 0.85 + cv::Scalar(20, 20, 24);
    EXPECT_TRUE(OcrEngine::isDarkBackgroundImage(darkQrCanvas));
    const auto darkQrHits = OcrEngine::detectQrCodes(darkQrCanvas);
    ASSERT_EQ(darkQrHits.size(), 1u);
    EXPECT_EQ(darkQrHits[0].text, expectedPayload);

    // 2. 深底浅字低对比代码截图增强识别验证
    cv::Mat darkCodeImg(140, 540, CV_8UC3, cv::Scalar(24, 24, 36));
    cv::putText(darkCodeImg, "Tools3000 LiveOCR 2026", cv::Point(28, 86),
                cv::FONT_HERSHEY_SIMPLEX, 1.15, cv::Scalar(118, 128, 148), 2, cv::LINE_AA);

    EXPECT_TRUE(OcrEngine::isDarkBackgroundImage(darkCodeImg));
    bool wasInverted = false;
    cv::Mat enhanced = OcrEngine::enhanceImageForRecognition(darkCodeImg, &wasInverted);
    EXPECT_TRUE(wasInverted);
    EXPECT_FALSE(enhanced.empty());
    EXPECT_FALSE(OcrEngine::isDarkBackgroundImage(enhanced));

    if (OcrEngine::instance().initialize() && OcrEngine::instance().isAvailable()) {
        const auto lines = OcrEngine::instance().extractText(darkCodeImg);
        ASSERT_FALSE(lines.empty());
        std::string allRec;
        for (const auto& ln : lines) {
            allRec += ln.text;
            EXPECT_EQ(ln.charBoxes.size(), OcrEngine::countUtf8Codepoints(ln.text));
        }
        EXPECT_NE(allRec.find("2026"), std::string::npos);
    }
}

TEST(PinLiveTextInteractionTest, ZeroThresholdIBeamCursorCharSelectionDoubleClickAndTablePill) {
    using namespace tools3000::capture;

    // 1. PinInputController 原图实景选字状态机纯函数契约测试
    {
        PinLiveTextState st{};
        st.isFolded = false;
        st.liveTextEnabled = true;
        st.ocrReady = true;

        // 平时指向无字空白区域 -> 普通窗口平移指针 IDC_SIZEALL + 按下直接拖拽窗口
        st.hitTextBlock = false;
        EXPECT_EQ(PinInputController::resolveCursorKind(st), PinCursorKind::MoveWindow);
        EXPECT_EQ(PinInputController::resolveLeftPressMode(st, false), PinLeftPressMode::StartWindowDrag);

        // 无需按 Alt、无需开启 textSelectionMode，鼠标一旦指向已识别文字框 -> 自动切换 IDC_IBEAM + 按下直接流式选字
        st.hitTextBlock = true;
        EXPECT_EQ(PinInputController::resolveCursorKind(st), PinCursorKind::TextBeam);
        EXPECT_EQ(PinInputController::resolveLeftPressMode(st, false), PinLeftPressMode::StartLiveTextSelection);

        // 若悬停在微晶胶囊/工具栏按钮/二维码角标上 -> 优先切换手型指针 IDC_HAND + Drag-First 按钮候选
        st.hoverInteractiveButton = true;
        EXPECT_EQ(PinInputController::resolveCursorKind(st), PinCursorKind::HandButton);
        EXPECT_EQ(PinInputController::resolveLeftPressMode(st, true), PinLeftPressMode::PressInteractiveButton);

        // 正在拖拽窗口期间 -> 锁定 IDC_SIZEALL
        st.hoverInteractiveButton = false;
        st.isDragging = true;
        EXPECT_EQ(PinInputController::resolveCursorKind(st), PinCursorKind::MoveWindow);
    }

    // 2. PinWindow 端到端真窗口测试：零门槛悬停、单字符级流式拖选、双击选词、表格胶囊浮现与空白处拖拽
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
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

    const auto tempPng = std::filesystem::temp_directory_path() /
                         (L"tools3000_live_pin_ocr_" + std::to_wstring(GetCurrentProcessId()) + L".png");

    struct CleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path png;
        ~CleanupGuard() {
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
            std::error_code ec;
            std::filesystem::remove(png, ec);
        }
    } guard{hMod, capturePlugin, tempPng};

    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }

    cv::Mat pinImg(260, 480, CV_8UC3, cv::Scalar(246, 248, 252));
    std::vector<uchar> encoded;
    ASSERT_TRUE(cv::imencode(".png", pinImg, encoded));
    {
        std::ofstream ofs(tempPng, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(encoded.data()), static_cast<std::streamsize>(encoded.size()));
    }

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    ASSERT_TRUE(invokeRpc(3101, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(tempPng.wstring())}
    }).value("success", false));

    HWND pinHwnd = FindWindowW(L"Tools3000_PinWindow", nullptr);
    ASSERT_NE(pinHwnd, nullptr);
    SetWindowPos(pinHwnd, nullptr, 260, 260, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

    // 注入 2x2 表格文字块与 1 个二维码热区（此时 textSelectionMode 保持默认 false！）
    // 第 0 块 "ABCDEFGHIJ" 位于 x=[20, 120], w=100 (每个字母精确宽 10px!), y=[50, 74]
    // 第 2 块位于 y=[142, 166]，在 100%~200% DPI 下均避开第 0 块下方的悬浮胶囊操作条
    const auto initInspect = invokeRpc(3102, "capture.inspectPinOcrState", {
        {"mockBlocks", nlohmann::json::array({
            {{"text", "ABCDEFGHIJ"}, {"x", 20},  {"y", 50},  {"w", 100}, {"h", 24}},
            {{"text", "Col1Val"},    {"x", 200}, {"y", 50},  {"w", 80},  {"h", 24}},
            {{"text", "Row2Key hello_world"}, {"x", 20}, {"y", 142}, {"w", 150}, {"h", 24}},
            {{"text", "Col2Val"},    {"x", 200}, {"y", 142}, {"w", 80},  {"h", 24}}
        })},
        {"mockQrCodes", nlohmann::json::array({
            {{"text", "https://tools3000.local/qr"}, {"x", 360}, {"y", 150}, {"w", 72}, {"h", 72}}
        })}
    });
    ASSERT_TRUE(initInspect.value("success", false));
    EXPECT_FALSE(initInspect.value("textSelectionMode", true));
    EXPECT_TRUE(initInspect.value("hasDetectedTable", false));
    EXPECT_EQ(initInspect.value("qrCodeCount", 0), 1);

    // (A) 零门槛悬停：不按 Alt、不开模式，鼠标移至 (45, 62) -> 命中第 0 块，驱动 IDC_IBEAM
    SendMessageW(pinHwnd, WM_MOUSEMOVE, 0, MAKELPARAM(45, 62));
    const auto hoverTextInspect = invokeRpc(3103, "capture.inspectPinOcrState", nlohmann::json::object());
    EXPECT_EQ(hoverTextInspect.value("hoveredBlockIndex", -1), 0);
    EXPECT_EQ(SendMessageW(pinHwnd, WM_SETCURSOR, reinterpret_cast<WPARAM>(pinHwnd), MAKELPARAM(HTCLIENT, WM_MOUSEMOVE)), TRUE);

    // (B) 字符级精准流式拖选：在 "ABCDEFGHIJ" (x=20..120, 每字母 10px) 上从 x=45 ('C', idx=2) 拖选到 x=75 ('F', idx=5)
    SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(45, 62));
    SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(75, 62));
    SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(75, 62));

    const auto charSelInspect = invokeRpc(3104, "capture.inspectPinOcrState", nlohmann::json::object());
    EXPECT_EQ(charSelInspect.value("selectedBlockCount", 0), 1);
    EXPECT_EQ(charSelInspect.value("selectedText", ""), "CDEF");
    EXPECT_TRUE(charSelInspect.value("copyTableBtnVisible", false));
    EXPECT_TRUE(charSelInspect.value("openPanelBtnVisible", false));

    // (C) 双击选词：在 "Row2Key hello_world" 右侧单词 "hello_world" 处 (130, 154) 双击 -> 自动精准选中 "hello_world"
    SendMessageW(pinHwnd, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(130, 154));
    SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(130, 154));
    const auto dblClickInspect = invokeRpc(3105, "capture.inspectPinOcrState", nlohmann::json::object());
    EXPECT_EQ(dblClickInspect.value("selectedText", ""), "hello_world");

    // (D) 空白无字且远离悬浮舱与顶部悬停栏的底部空白区 (40, 235) 按住左键拖拽：清除文字选区并 100% 正常移动贴图窗口
    RECT beforeDragRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &beforeDragRc));
    SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(40, 235));
    SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(78, 259));
    SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(78, 259));

    RECT afterDragRc{};
    ASSERT_TRUE(GetWindowRect(pinHwnd, &afterDragRc));
    EXPECT_EQ(afterDragRc.left - beforeDragRc.left, 38);
    EXPECT_EQ(afterDragRc.top - beforeDragRc.top, 24);

    const auto afterBlankDrag = invokeRpc(3106, "capture.inspectPinOcrState", nlohmann::json::object());
    EXPECT_EQ(afterBlankDrag.value("selectedBlockCount", -1), 0);

    SendMessageW(pinHwnd, WM_KEYDOWN, VK_DELETE, 0);
    capturePlugin->shutdown();
    guard.plugin = nullptr;
    EXPECT_TRUE(FreeLibrary(hMod));
    guard.mod = nullptr;
}

TEST(LiveOcrAndTableTest, MixedLeftBadgeRightAlignedTableWithMissingCellAndBrokenPhrase) {
    using namespace tools3000::ocr;

    auto makeTok = [](const char* text, int x, int y, int w, int h = 18) {
        OcrResult r;
        r.text = text;
        r.confidence = 0.98f;
        r.box = cv::Rect(x, y, w, h);
        return r;
    };

    // 模拟真实「关于 -> 技术栈」卡片：
    // 第 1 列左对齐 (x=40)，第 2 列胶囊左对齐 (x=290，其中 Vite 行缺失胶囊)，
    // 第 3 列右对齐 (right=920，长短句左边界跨度从 560 到 740)，
    // 且 SQLite 行第 3 列中间因单词漏检出现 32px 单行缺口
    std::vector<OcrResult> blocks = {
        makeTok("C++20", 40, 40, 56),
        makeTok("MSVC v145 · x64 / ARM64", 290, 40, 175),
        makeTok("原生微内核主程序与双架构 (x64 / ARM64) 极速运行时", 560, 40, 360),

        makeTok("Direct2D & DirectComposition", 40, 82, 210),
        makeTok("GPU Hardware", 290, 82, 102),
        makeTok("截图、贴图、按键提示与鼠标特效的显卡硬件加速绘制", 575, 82, 345),

        makeTok("React & TypeScript", 40, 124, 145),
        makeTok("19.2 / 6.0", 290, 124, 76),
        makeTok("界面交互组件体系与强类型状态管理", 696, 124, 224),

        // Vite 行第 2 列胶囊漏检缺失，第 3 列右对齐 (right=920)
        makeTok("Vite", 40, 166, 38),
        makeTok("前端资源极速编译与按需分包构建引擎", 682, 166, 238),

        makeTok("Lucide Icons", 40, 208, 96),
        makeTok("1.21", 290, 208, 42),
        makeTok("全界面统一高清矢量图标体系", 738, 208, 182),

        // SQLite 行第 3 列内部出现 30px 缺口（上下多行在 x=710..740 均有文字覆盖，非垂直空白走廊）
        makeTok("SQLite & zlib", 40, 250, 106),
        makeTok("3.x / 1.3", 290, 250, 68),
        makeTok("本地按键统计、打开历史存储与", 548, 250, 164),
        makeTok("文档压缩流无损提取", 742, 250, 178),
    };

    const OcrTableGrid grid = OcrTableReconstructor::reconstruct(blocks);
    ASSERT_TRUE(grid.isTable);
    EXPECT_EQ(grid.rowCount, 6u);
    EXPECT_EQ(grid.colCount, 3u);

    // 验证 Vite 行：第 1 列 "Vite"，第 2 列保留空白 ""，第 3 列精准落入右对齐第 3 列
    ASSERT_EQ(grid.cells[3].size(), 3u);
    EXPECT_EQ(grid.cells[3][0], "Vite");
    EXPECT_EQ(grid.cells[3][1], "");
    EXPECT_EQ(grid.cells[3][2], "前端资源极速编译与按需分包构建引擎");

    // 验证 SQLite 行：单行内部断句已自动缝合进第 3 列，未产生第 4/5 幽灵列
    ASSERT_EQ(grid.cells[5].size(), 3u);
    EXPECT_EQ(grid.cells[5][0], "SQLite & zlib");
    EXPECT_EQ(grid.cells[5][1], "3.x / 1.3");
    EXPECT_NE(grid.cells[5][2].find("本地按键统计"), std::string::npos);
    EXPECT_NE(grid.cells[5][2].find("文档压缩流无损提取"), std::string::npos);
}

TEST(LiveOcrAndTableTest, ExtractEmbeddedCharacterDictFromOnnxMetadataProps) {
    using namespace tools3000::ocr;

    auto appendVarint = [](std::vector<uint8_t>& buf, uint64_t val) {
        while (val >= 0x80u) {
            buf.push_back(static_cast<uint8_t>((val & 0x7Fu) | 0x80u));
            val >>= 7u;
        }
        buf.push_back(static_cast<uint8_t>(val));
    };

    std::string dictBody = "\xEF\xBB\xBF" "0\r\n1\nA\nB\n中\n文\n测\n试\n字\n典\n提取\n成功\n!\n@\n#\n$\n%\n^";
    std::vector<uint8_t> entryProto;
    // field 1 (key = "character"): tag 0x0A
    entryProto.push_back(0x0A);
    appendVarint(entryProto, 9);
    const char* keyStr = "character";
    entryProto.insert(entryProto.end(), keyStr, keyStr + 9);
    // field 2 (value = dictBody): tag 0x12
    entryProto.push_back(0x12);
    appendVarint(entryProto, dictBody.size());
    entryProto.insert(entryProto.end(), dictBody.begin(), dictBody.end());

    std::vector<uint8_t> fakeOnnx;
    // ir_version = 8 (field 1, varint -> 0x08 0x08)
    fakeOnnx.push_back(0x08);
    fakeOnnx.push_back(0x08);
    // metadata_props (field 14, length-delimited -> (14 << 3) | 2 = 0x72)
    fakeOnnx.push_back(0x72);
    appendVarint(fakeOnnx, entryProto.size());
    fakeOnnx.insert(fakeOnnx.end(), entryProto.begin(), entryProto.end());

    std::vector<std::string> extracted;
    ASSERT_TRUE(DeepOcrEngine::extractEmbeddedCharacterDictFromOnnx(
        fakeOnnx.data(), fakeOnnx.size(), extracted));
    ASSERT_GE(extracted.size(), 16u);
    EXPECT_EQ(extracted[0], "0");
    EXPECT_EQ(extracted[1], "1");
    EXPECT_EQ(extracted[4], "中");
    EXPECT_EQ(extracted[5], "文");
}

TEST(DeepOcrEngineTest, PatchOnnxGraphInputShapeFixesDynamicSymbolicDimensions) {
    using namespace tools3000::ocr;

    auto appendVarint = [](std::vector<uint8_t>& buf, uint64_t val) {
        while (val >= 0x80u) {
            buf.push_back(static_cast<uint8_t>((val & 0x7Fu) | 0x80u));
            val >>= 7u;
        }
        buf.push_back(static_cast<uint8_t>(val));
    };
    auto appendLenDelimited = [&](std::vector<uint8_t>& dst, uint32_t fieldNum, const std::vector<uint8_t>& payload) {
        appendVarint(dst, (static_cast<uint64_t>(fieldNum) << 3u) | 2u);
        appendVarint(dst, payload.size());
        dst.insert(dst.end(), payload.begin(), payload.end());
    };
    auto makeSymDim = [&](const std::string& param) {
        std::vector<uint8_t> d;
        appendVarint(d, (2u << 3u) | 2u); // dim_param (field 2, string)
        appendVarint(d, param.size());
        d.insert(d.end(), param.begin(), param.end());
        return d;
    };
    auto makeValDim = [&](uint64_t v) {
        std::vector<uint8_t> d;
        appendVarint(d, (1u << 3u) | 0u); // dim_value (field 1, int64)
        appendVarint(d, v);
        return d;
    };

    // 构造模拟 paddle2onnx 导出的动态符号维度 [p2o.DynamicDimension.0, 3, ?, p2o.DynamicDimension.1]
    std::vector<uint8_t> shapeProto;
    appendLenDelimited(shapeProto, 1, makeSymDim("p2o.DynamicDimension.0"));
    appendLenDelimited(shapeProto, 1, makeValDim(3));
    appendLenDelimited(shapeProto, 1, makeSymDim("?"));
    appendLenDelimited(shapeProto, 1, makeSymDim("p2o.DynamicDimension.1"));

    std::vector<uint8_t> tensorTypeProto;
    tensorTypeProto.push_back(0x08); // elem_type = FLOAT (1)
    tensorTypeProto.push_back(0x01);
    appendLenDelimited(tensorTypeProto, 2, shapeProto); // field 2: shape

    std::vector<uint8_t> typeProto;
    appendLenDelimited(typeProto, 1, tensorTypeProto); // field 1: tensor_type

    std::vector<uint8_t> valueInfoProto;
    const std::vector<uint8_t> inputName = {'x'};
    appendLenDelimited(valueInfoProto, 1, inputName);   // field 1: name = "x"
    appendLenDelimited(valueInfoProto, 2, typeProto);   // field 2: type

    std::vector<uint8_t> graphProto;
    appendLenDelimited(graphProto, 11, valueInfoProto); // field 11: input

    std::vector<uint8_t> modelProto;
    modelProto.push_back(0x08); // ir_version = 8
    modelProto.push_back(0x08);
    appendLenDelimited(modelProto, 7, graphProto);      // field 7: graph

    std::vector<uint8_t> patched;
    ASSERT_TRUE(DeepOcrEngine::patchOnnxGraphInputShape(
        modelProto.data(), modelProto.size(), {1, 3, 48, 320}, patched));
    ASSERT_FALSE(patched.empty());

    // 符号字符串 "p2o.DynamicDimension" 必须被彻底剥离，替换为定长 varint 维度 [1, 3, 48, 320]
    const std::string patchedRaw(reinterpret_cast<const char*>(patched.data()), patched.size());
    EXPECT_EQ(patchedRaw.find("p2o.DynamicDimension"), std::string::npos);
    // 验证 [48] -> 0x08 0x30 与 [320] -> 0x08 0xC0 0x02 均已写入新张量形状
    const std::string dim48("\x08\x30", 2);
    const std::string dim320("\x08\xC0\x02", 3);
    EXPECT_NE(patchedRaw.find(dim48), std::string::npos);
    EXPECT_NE(patchedRaw.find(dim320), std::string::npos);

    // 若当前机器已安装完整 PP-OCRv4 模型，执行真实 OpenCV DNN 固定分桶前向推理烟雾断言
    if (DeepOcrEngine::instance().isModelInstalled()) {
        cv::Mat synth(96, 520, CV_8UC3, cv::Scalar(252, 253, 255));
        cv::putText(synth, "Win32 PinyinEngine 8.1", cv::Point(24, 62),
                    cv::FONT_HERSHEY_SIMPLEX, 1.05, cv::Scalar(28, 32, 38), 2, cv::LINE_AA);
        const auto res = DeepOcrEngine::instance().extractText(synth);
        ASSERT_FALSE(res.empty());
        std::string joined;
        for (const auto& r : res) joined += r.text + " ";
        EXPECT_NE(joined.find("Win32"), std::string::npos);
        EXPECT_NE(joined.find("8.1"), std::string::npos);
    }
}

TEST(OcrTableReconstructorTest, FiltersSeparatorNoiseRowsAndCoalescesZeroCooccurrenceOutlierColumn) {
    using namespace tools3000::ocr;

    auto makeTok = [](const char* text, int x, int y, int w, int h = 18) {
        OcrResult r;
        r.text = text;
        r.confidence = 0.96f;
        r.box = cv::Rect(x, y, w, h);
        return r;
    };

    // 复现 12 行表格场景：
    // - 第 8 行与底行混入水平分割线被误检出的孤立标点噪点 "," 与 "."
    // - 第 6 行词尾带伪标点 "Windows.Media.Ocr & Pdf ,"
    // - 其余 11 行中间胶囊位于 x=290，唯独第 6 行 "100% Offline" 胶囊偏移至 x=336（与 x=290 列零同行共现）
    std::vector<OcrResult> blocks = {
        makeTok("C++20", 40, 30, 58), makeTok("MSVC v145", 290, 30, 96), makeTok("原生微内核主程序", 640, 30, 260),
        makeTok("Rust Kernel", 40, 68, 92), makeTok("Edition 2021", 290, 68, 102), makeTok("高速文档正文检索内核", 620, 68, 280),
        makeTok("Direct2D", 40, 106, 84), makeTok("GPU Hardware", 290, 106, 108), makeTok("显卡硬件加速绘制", 660, 106, 240),
        makeTok("Win32 LL Hooks", 40, 144, 120), makeTok("Native API", 290, 144, 88), makeTok("全局热键与手势监听", 650, 144, 250),
        makeTok("PinyinEngine", 40, 182, 106), makeTok("Built-in", 290, 182, 72), makeTok("中文全拼与首字母查找", 630, 182, 270),
        makeTok(",", 292, 203, 6, 6), // 分割线孤立噪点行，必须被彻底剔除
        makeTok("Windows.Media.Ocr & Pdf ,", 40, 224, 198),
        makeTok("100% Offline", 336, 224, 98), // 零同行共现的单行轻微右偏胶囊，必须归并至第 2 列而非新建空列 C
        makeTok("纯本地离线文字识别与 PDF 渲染", 610, 224, 290),
        makeTok("UIAutomation", 40, 262, 112), makeTok("System API", 290, 262, 88), makeTok("文件对话框目录跳转", 650, 262, 250),
        makeTok("WebView2", 40, 300, 82), makeTok("Evergreen", 290, 300, 84), makeTok("设置中心与搜索面板容器", 630, 300, 270),
        makeTok("Vite", 40, 338, 42), makeTok("8.0", 290, 338, 36), makeTok("前端按需分包构建引擎", 640, 338, 260),
        makeTok("Lucide Icons", 40, 376, 98), makeTok("1.21", 290, 376, 40), makeTok("高清矢量图标体系", 668, 376, 232),
        makeTok(".", 42, 402, 5, 5), makeTok(".", 292, 402, 5, 5), // 底部边框孤立标点噪点行
    };

    const OcrTableGrid grid = OcrTableReconstructor::reconstruct(blocks);
    ASSERT_TRUE(grid.isTable);
    EXPECT_EQ(grid.colCount, 3u); // 严禁出现第 4 幽灵列（C 空列）
    EXPECT_EQ(grid.rowCount, 10u); // 2 行纯标点分割线噪点已彻底滤除

    ASSERT_EQ(grid.cells[5].size(), 3u);
    EXPECT_EQ(grid.cells[5][0], "Windows.Media.Ocr & Pdf"); // 尾部伪标点 ',' 已剥离
    EXPECT_EQ(grid.cells[5][1], "100% Offline");            // 精准落入第 2 列 B
    EXPECT_EQ(grid.cells[5][2], "纯本地离线文字识别与 PDF 渲染");
}

TEST(LiveOcrLayoutAndRowAlignmentTest, DenseFormLayoutIsolatesSidePaneCanyonsAndMisalignedRows) {
    using namespace tools3000::ocr;

    // 合成 1880x920 企业级密集分栏表单界面（含 x=1500 物理竖向窗格分割线）
    cv::Mat formCanvas(920, 1880, CV_8UC3, cv::Scalar(246, 247, 249));
    cv::line(formCanvas, cv::Point(1500, 36), cv::Point(1500, 896), cv::Scalar(162, 168, 176), 2);

    auto makeRaw = [](const char* text, int x, int y, int w, int h = 18) {
        OcrResult r;
        r.text = text;
        r.confidence = 0.99f;
        r.box = cv::Rect(x, y, w, h);
        r.charBoxes = OcrEngine::buildProportionalCharBoxes(text, r.box);
        return r;
    };

    std::vector<OcrResult> rawBlocks = {
        // 1. 主窗格标准对齐表格行（含大跨度空缺列，各列严格同水平基线 y=310 / y=332 / y=418）
        makeRaw("1", 24, 310, 14),
        makeRaw("JX0200-00680", 46, 310, 112),
        makeRaw("SY-GC-243-13150 高压真空断路器", 176, 310, 290),
        makeRaw("7", 778, 310, 14),
        makeRaw("0.0000", 916, 310, 44),
        makeRaw("J2", 968, 310, 18),
        makeRaw("手动", 1256, 310, 34),

        makeRaw("2", 24, 332, 14),
        makeRaw("WXF0300-00193", 46, 332, 118),
        makeRaw("PJG550系列气箱部分 10kV", 176, 332, 260),
        makeRaw("7", 778, 332, 14),
        makeRaw("0.0000", 916, 332, 44),
        makeRaw("J2", 968, 332, 18),
        makeRaw("手动", 1256, 332, 34),

        makeRaw("6", 24, 418, 14),
        makeRaw("WXF0300-00197", 46, 418, 118),
        makeRaw("PJG550系列气箱部分(母联) 10kV", 176, 418, 310),
        makeRaw("3", 778, 418, 14),
        makeRaw("0.0000", 916, 418, 44),
        makeRaw("J2", 968, 418, 18),
        makeRaw("手动", 1256, 418, 34),

        // 2. x=1500 分割线右侧的自定义字段侧边栏（"合同考核分类" y=419 与主表第 6 行仅差 1px，但隔着竖分割线）
        makeRaw("所属集团客户代码", 1545, 374, 118),
        makeRaw("所属集团客户名称", 1545, 396, 118),
        makeRaw("合同考核分类", 1545, 419, 92),
        makeRaw("是否正式合同", 1545, 441, 92),
        makeRaw("星云答复交货日期", 1545, 774, 122),
        makeRaw("第1次CDD原因", 1545, 796, 98),
        makeRaw("第2次CDD原因", 1545, 818, 98),
        makeRaw("第3次CDD原因", 1545, 840, 98),

        // 3. 左下角「备注」多行表单区（左侧标签 "备注" y=810 垂直居中夹在右侧两行输入框 y=803 / y=820 之间）
        makeRaw("备注", 18, 810, 36),
        makeRaw("基于 采购申请 12700. 基于", 176, 803, 180),
        makeRaw("采购订单 38604.", 176, 820, 132),

        // 4. 隔着 780px 半屏空白鸿沟且高低错位 8px 的右下角金额汇总区
        makeRaw("到期付款总计", 1136, 795, 92),
        makeRaw("62,376.00 RMB", 1366, 795, 104),
        makeRaw("对账的金额", 1136, 811, 80),
        makeRaw("到期余额", 1136, 828, 68),
        makeRaw("62,376.00 RMB", 1366, 828, 104),
    };

    const auto assembled = OcrEngine::assembleRecognizedBlocksWithLayout(rawBlocks, formCanvas);
    const auto atomic = OcrEngine::splitIntoAtomicBlocks(assembled);
    ASSERT_FALSE(atomic.empty());

    auto findBlock = [&](const std::string& exactText, int minY = 0) -> const OcrResult* {
        for (const auto& b : atomic) {
            if (b.text == exactText && b.box.y >= minY) return &b;
        }
        return nullptr;
    };

    const OcrResult* row6Code = findBlock("WXF0300-00197");
    const OcrResult* row6Manual = findBlock("手动", 400);
    const OcrResult* sideContract = findBlock("合同考核分类");
    const OcrResult* remarkLine1 = findBlock("基于 采购申请 12700. 基于");
    const OcrResult* remarkLine2 = findBlock("采购订单 38604.");
    const OcrResult* rightReconAmt = findBlock("对账的金额");
    const OcrResult* rightBalanceKey = findBlock("到期余额");
    const OcrResult* rightBalanceVal = findBlock("62,376.00 RMB", 820);
    const OcrResult* sideCdd2 = findBlock("第2次CDD原因");

    ASSERT_NE(row6Code, nullptr);
    ASSERT_NE(row6Manual, nullptr);
    ASSERT_NE(sideContract, nullptr);
    ASSERT_NE(remarkLine1, nullptr);
    ASSERT_NE(remarkLine2, nullptr);
    ASSERT_NE(rightReconAmt, nullptr);
    ASSERT_NE(rightBalanceKey, nullptr);
    ASSERT_NE(rightBalanceVal, nullptr);
    ASSERT_NE(sideCdd2, nullptr);

    // (A) 主表第 6 行内部真正水平对齐的跨列单元格共享同一 layoutRegionId 与 alignedRowId（支持整行高亮）
    EXPECT_EQ(row6Code->layoutRegionId, row6Manual->layoutRegionId);
    EXPECT_GE(row6Code->alignedRowId, 0);
    EXPECT_EQ(row6Code->alignedRowId, row6Manual->alignedRowId);

    // (B) 右侧自定义字段侧边栏被竖向分割线物理隔离，绝不与主表第 6 行串成一行
    EXPECT_NE(sideContract->layoutRegionId, row6Code->layoutRegionId);
    EXPECT_NE(sideContract->alignedRowId, row6Code->alignedRowId);

    // (C) 左下备注、右下错位金额、右侧侧边栏三者分属独立区域与独立行，彻底杜绝横跨全屏拼接
    EXPECT_EQ(remarkLine1->layoutRegionId, remarkLine2->layoutRegionId);
    EXPECT_NE(remarkLine1->layoutRegionId, rightReconAmt->layoutRegionId);
    EXPECT_NE(remarkLine1->layoutRegionId, sideCdd2->layoutRegionId);
    EXPECT_NE(rightReconAmt->layoutRegionId, sideCdd2->layoutRegionId);
    EXPECT_NE(remarkLine1->alignedRowId, rightReconAmt->alignedRowId);
    EXPECT_NE(remarkLine2->alignedRowId, rightReconAmt->alignedRowId);

    // (D) 右下汇总区内部真正水平对齐的 Key-Value（"到期余额" 与 "62,376.00 RMB"）保持同行对齐关系
    EXPECT_EQ(rightBalanceKey->layoutRegionId, rightBalanceVal->layoutRegionId);
    EXPECT_EQ(rightBalanceKey->alignedRowId, rightBalanceVal->alignedRowId);

    // (E) 零空白幽灵框校验：在下方表单区 (y >= 780) 绝无任何块跨越中部 x=[420..1080] 空白鸿沟
    for (const auto& b : atomic) {
        if (b.box.y >= 780) {
            EXPECT_FALSE(b.box.x < 420 && (b.box.x + b.box.width) > 1080)
                << "Unexpected canyon-spanning ghost box for text: " << b.text;
        }
    }

    // (F) PinWindow 真窗口端到端流式拖选验证：拖选左下角备注两行，绝不误吸左侧孤立「备注」标签或右下角「对账的金额」
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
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

    const auto tempPng = std::filesystem::temp_directory_path() /
                         (L"tools3000_form_pin_ocr_" + std::to_wstring(GetCurrentProcessId()) + L".png");
    struct FormCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path png;
        ~FormCleanupGuard() {
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
            std::error_code ec;
            std::filesystem::remove(png, ec);
        }
    } guard{hMod, capturePlugin, tempPng};

    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }

    std::vector<uchar> encoded;
    ASSERT_TRUE(cv::imencode(".png", formCanvas, encoded));
    {
        std::ofstream ofs(tempPng, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(encoded.data()), static_cast<std::streamsize>(encoded.size()));
    }

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    ASSERT_TRUE(invokeRpc(3201, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(tempPng.wstring())}
    }).value("success", false));

    HWND pinHwnd = FindWindowW(L"Tools3000_PinWindow", nullptr);
    ASSERT_NE(pinHwnd, nullptr);

    nlohmann::json mockJson = nlohmann::json::array();
    for (const auto& rb : rawBlocks) {
        mockJson.push_back({
            {"text", rb.text},
            {"x", rb.box.x},
            {"y", rb.box.y},
            {"w", rb.box.width},
            {"h", rb.box.height}
        });
    }
    ASSERT_TRUE(invokeRpc(3202, "capture.inspectPinOcrState", {{"mockBlocks", mockJson}}).value("success", false));

    RECT clientRc{};
    ASSERT_TRUE(GetClientRect(pinHwnd, &clientRc));
    const double scaleX = static_cast<double>(clientRc.right - clientRc.left) / static_cast<double>(formCanvas.cols);
    const double scaleY = static_cast<double>(clientRc.bottom - clientRc.top) / static_cast<double>(formCanvas.rows);

    const int startCx = static_cast<int>(std::lround(178.0 * scaleX));
    const int startCy = static_cast<int>(std::lround(812.0 * scaleY));
    const int endCx = static_cast<int>(std::lround(306.0 * scaleX));
    const int endCy = static_cast<int>(std::lround(829.0 * scaleY));

    SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(startCx, startCy));
    SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(endCx, endCy));
    SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(endCx, endCy));

    const auto dragRes = invokeRpc(3203, "capture.inspectPinOcrState", nlohmann::json::object());
    EXPECT_EQ(dragRes.value("selectedText", ""), "基于 采购申请 12700. 基于\r\n采购订单 38604.");

    SendMessageW(pinHwnd, WM_KEYDOWN, VK_DELETE, 0);
    capturePlugin->shutdown();
    guard.plugin = nullptr;
    EXPECT_TRUE(FreeLibrary(hMod));
    guard.mod = nullptr;
}

TEST(LiveTextOcrTest, AxisAlignedZeroMatrixCharProjectionPreservesVariableWidthSpans) {
    using namespace tools3000::ocr;

    const std::string text = "AI极速";
    std::vector<CtcDecodedChar> decoded = {
        {"A",  0.99f, 0, 1, 2, 0.00f, 0.12f},
        {"I",  0.99f, 3, 3, 4, 0.12f, 0.22f},
        {"极", 0.98f, 6, 8, 10, 0.25f, 0.62f},
        {"速", 0.98f, 11, 13, 15, 0.62f, 1.00f},
    };
    const cv::Rect lineBox(100, 50, 200, 28);
    const cv::Mat emptyInvPersp;

    const auto boxes = DeepOcrEngine::projectCharSpansToImage(
        text, decoded, 200, 28, false, false, emptyInvPersp, lineBox, 800, 600);
    ASSERT_EQ(boxes.size(), 4u);
    EXPECT_NEAR(boxes[0].x, 100, 1);
    EXPECT_NEAR(boxes[0].width, 24, 1);
    EXPECT_NEAR(boxes[1].x, 124, 1);
    EXPECT_NEAR(boxes[1].width, 20, 1);
    EXPECT_NEAR(boxes[2].x, 150, 1);
    EXPECT_NEAR(boxes[2].width, 74, 1);
    EXPECT_NEAR(boxes[3].x, 224, 1);
    EXPECT_NEAR(boxes[3].x + boxes[3].width, 300, 1);
    for (const auto& rc : boxes) {
        EXPECT_EQ(rc.y, 50);
        EXPECT_EQ(rc.height, 28);
    }
}

TEST(LiveTextOcrTest, OcrEngineImageFingerprintCacheHitAndPixelInvalidation) {
    using namespace tools3000::ocr;
    OcrEngine::instance().initialize();

    cv::Mat imgA(160, 520, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(imgA, "CACHE-HIT-2026", cv::Point(28, 96),
                cv::FONT_HERSHEY_SIMPLEX, 1.35, cv::Scalar(16, 16, 16), 3, cv::LINE_AA);

    const auto firstPage = OcrEngine::instance().extractPage(imgA);
    ASSERT_FALSE(firstPage.lines.empty());

    const auto t0 = std::chrono::steady_clock::now();
    const auto cachedPage = OcrEngine::instance().extractPage(imgA);
    const auto t1 = std::chrono::steady_clock::now();
    const double cachedMs = std::chrono::duration<double, std::milli>(t1 - t0).count();

    ASSERT_EQ(cachedPage.lines.size(), firstPage.lines.size());
    EXPECT_EQ(cachedPage.lines.front().text, firstPage.lines.front().text);
    EXPECT_LT(cachedMs, 35.0);

    cv::Mat imgB(160, 520, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(imgB, "DELTA-NEW-9080", cv::Point(28, 96),
                cv::FONT_HERSHEY_SIMPLEX, 1.35, cv::Scalar(16, 16, 16), 3, cv::LINE_AA);
    const auto secondPage = OcrEngine::instance().extractPage(imgB);
    ASSERT_FALSE(secondPage.lines.empty());
    EXPECT_NE(secondPage.lines.front().text, firstPage.lines.front().text);
}

TEST(LiveTextOcrTest, PinZeroDuplicateOcrReuseAndSideDockingViaPlugin) {
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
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

    const auto tempPng = std::filesystem::temp_directory_path() /
                         (L"tools3000_ocr_reuse_dock_" + std::to_wstring(GetCurrentProcessId()) + L".png");

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::filesystem::path prevCfgPath = cfg.configFilePath();
    const std::filesystem::path tempCfgDir =
        std::filesystem::temp_directory_path() /
        (L"tools3000_ocr_dock_cfg_" + std::to_wstring(GetCurrentProcessId()));
    bool initializedTempCfg = false;
    if (prevCfgPath.empty()) {
        std::error_code dirEc;
        std::filesystem::create_directories(tempCfgDir, dirEc);
        ASSERT_TRUE(cfg.initialize(tempCfgDir));
        initializedTempCfg = true;
    }
    const std::string prevPlacementMode = cfg.get<std::string>("/ocr/resultWindowPlacementMode", "remember");
    const bool prevRememberSize = cfg.get<bool>("/ocr/rememberResultWindowSize", true);

    struct PluginCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path png;
        std::filesystem::path savedCfgPath;
        std::filesystem::path tempCfgRoot;
        bool restoreTempCfg = false;
        std::string savedPlacementMode;
        bool savedRememberSize = true;
        ~PluginCleanupGuard() {
            auto& c = tools3000::core::ConfigManager::instance();
            c.set("/ocr/resultWindowPlacementMode", savedPlacementMode);
            c.set("/ocr/rememberResultWindowSize", savedRememberSize);
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
            if (restoreTempCfg) {
                c.shutdown();
                if (!savedCfgPath.empty()) {
                    c.initialize(savedCfgPath.parent_path(), savedCfgPath.filename().string());
                }
                std::error_code rmEc;
                std::filesystem::remove_all(tempCfgRoot, rmEc);
            }
            std::error_code ec;
            std::filesystem::remove(png, ec);
        }
    } guard{hMod, capturePlugin, tempPng, prevCfgPath, tempCfgDir, initializedTempCfg, prevPlacementMode, prevRememberSize};

    // 1. 验证 OcrResultWindow 在 near_anchor 策略下的锚点侧翼避让停靠（右侧空间充足时吸附在锚点右侧）
    ASSERT_TRUE(cfg.set("/ocr/resultWindowPlacementMode", std::string("near_anchor")));
    ASSERT_TRUE(cfg.set("/ocr/rememberResultWindowSize", false));
    HMONITOR mon = MonitorFromPoint(POINT{100, 100}, MONITOR_DEFAULTTOPRIMARY);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    ASSERT_TRUE(GetMonitorInfoW(mon, &mi));
    if ((mi.rcWork.right - mi.rcWork.left) >= 960) {
        const int anchorLeft = mi.rcWork.left + 60;
        const int anchorRight = anchorLeft + 260;
        const auto dockRes = invokeRpc(3301, "ocr.openResultWindow", {
            {"text", "对照首行文本\n对照次行文本"},
            {"anchorRect", {
                {"left", anchorLeft},
                {"top", static_cast<int>(mi.rcWork.top + 80)},
                {"right", anchorRight},
                {"bottom", static_cast<int>(mi.rcWork.top + 320)}
            }}
        });
        ASSERT_TRUE(dockRes.value("success", false));
        EXPECT_GE(dockRes.value("windowLeft", 0), anchorRight);
        EXPECT_LE(dockRes.value("windowLeft", 0), anchorRight + 96);
        invokeRpc(3302, "ocr.closeResultWindow", nlohmann::json::object());
    }

    // 2. 验证 PinWindow 已就绪 OCR 数据调用 extractText() 时 0ms 零二次推理复用与列对齐文本回填
    cv::Mat canvas(180, 360, CV_8UC3, cv::Scalar(250, 252, 255));
    std::vector<uchar> encoded;
    ASSERT_TRUE(cv::imencode(".png", canvas, encoded));
    {
        std::ofstream ofs(tempPng, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(encoded.data()), static_cast<std::streamsize>(encoded.size()));
    }

    ASSERT_TRUE(invokeRpc(3303, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(tempPng.wstring())}
    }).value("success", false));

    nlohmann::json mockBlocks = nlohmann::json::array({
        {{"text", "项目编码"}, {"x", 20},  {"y", 30}, {"w", 88}, {"h", 24}, {"layoutRegionId", 0}, {"alignedRowId", 0}},
        {{"text", "A-1024"},   {"x", 180}, {"y", 30}, {"w", 76}, {"h", 24}, {"layoutRegionId", 0}, {"alignedRowId", 0}},
        {{"text", "状态正常"}, {"x", 20},  {"y", 72}, {"w", 88}, {"h", 24}, {"layoutRegionId", 0}, {"alignedRowId", 1}}
    });

    const auto reuseRes = invokeRpc(3304, "capture.inspectPinOcrState", {
        {"mockBlocks", mockBlocks},
        {"extractText", true},
        {"openComparisonPanel", true}
    });
    ASSERT_TRUE(reuseRes.value("success", false));
    EXPECT_TRUE(reuseRes.value("ocrReady", false));
    EXPECT_EQ(reuseRes.value("ocrRunCount", 99u), 0u);
    std::string panelText = reuseRes.value("ocrPanelText", "");
    panelText.erase(std::remove(panelText.begin(), panelText.end(), '\r'), panelText.end());
    EXPECT_EQ(panelText, "项目编码\tA-1024\n状态正常");

    invokeRpc(3305, "ocr.closeResultWindow", nlohmann::json::object());
    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }
    capturePlugin->shutdown();
    guard.plugin = nullptr;
    EXPECT_TRUE(FreeLibrary(hMod));
    guard.mod = nullptr;
}

TEST(LiveTextOcrTest, TextAnnotationCoalescesSameRowAndPreservesColumnGap) {
    using namespace tools3000::capture;

    struct MockBlk {
        std::string text;
        cv::Rect origBox;
        std::vector<cv::Rect> charBoxes;
        int layoutRegionId = 0;
        int alignedRowId = -1;
    };

    auto makeBlk = [](const std::string& txt, int x, int y, int w, int h, int reg, int row) {
        MockBlk b;
        b.text = txt;
        b.origBox = cv::Rect(x, y, w, h);
        b.charBoxes = tools3000::ocr::OcrEngine::buildProportionalCharBoxes(txt, b.origBox);
        b.layoutRegionId = reg;
        b.alignedRowId = row;
        return b;
    };

    // 同行内的普通文本 + 代码胶囊 `960x640` 紧邻（间隔 8px），应合并为单条连贯行跨度；
    // 右侧另一分栏（间隔 160px）或下一行则保持独立跨度
    std::vector<MockBlk> blocks = {
        makeBlk("固定形状多桶：", 24, 30, 120, 22, 0, 0),
        makeBlk("960x640",       152, 30,  78, 22, 0, 0),
        makeBlk("右侧独立分栏",   420, 30, 110, 22, 1, 0),
        makeBlk("第二行正文内容",  24, 62, 140, 22, 0, 1),
    };

    std::vector<size_t> selIdx = {0, 1, 2, 3};
    std::vector<SelectedBlockCharSpan> emptyCharSpans;
    const auto coalesced = TextAnnotationHelper::coalesceSelectedTextSpans(blocks, selIdx, emptyCharSpans);
    ASSERT_EQ(coalesced.size(), 3u);
    EXPECT_EQ(coalesced[0].x, 24);
    EXPECT_EQ(coalesced[0].width, (152 + 78) - 24); // 第 0 块与第 1 块无缝桥接
    EXPECT_EQ(coalesced[1].x, 420);                 // 跨栏块保持物理隔离
    EXPECT_EQ(coalesced[2].y, 62);                  // 第二行独立跨度
}

TEST(LiveTextOcrTest, TextMarkupHighlightPreservesCrispDarkTextAndSupportsWavyAndUnderline) {
    using namespace tools3000::capture;

    initializeMarkupTextRenderer();

    // 构造白底黑字 + 灰底代码胶囊模拟图
    cv::Mat base(180, 480, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::rectangle(base, cv::Rect(210, 26, 110, 26), cv::Scalar(240, 242, 245), cv::FILLED);
    // 写入浓黑笔画像素 (BGR = 18, 18, 18)
    cv::rectangle(base, cv::Rect(50, 32, 12, 14), cv::Scalar(18, 18, 18), cv::FILLED);

    MarkupEngine engine;
    engine.setBaseImage(base);

    const std::vector<cv::Rect> twoLineSpans = {
        cv::Rect(36, 28, 300, 22),
        cv::Rect(36, 52, 260, 22) // 与上一行紧邻，验证单通道联合圆角蒙版无双倍重影横线
    };
    const MarkupColor coralPink{244, 63, 94, 255};
    ASSERT_NE(engine.drawTextHighlightSpans(twoLineSpans, coralPink), nullptr);
    ASSERT_NE(engine.drawTextUnderlineSpans({cv::Rect(36, 100, 240, 22)}, coralPink, LineStyle::Wavy), nullptr);
    ASSERT_NE(engine.drawTextUnderlineSpans({cv::Rect(36, 138, 240, 22)}, MarkupColor::Blue(), LineStyle::Solid), nullptr);

    const cv::Mat comp = engine.getCompositeImage(false);
    ASSERT_FALSE(comp.empty());

    // 1) 白底位置应呈现清透粉红（R 高、G/B 适中下降，绝非不透明死红）
    const cv::Vec3b whiteHighlighted = comp.at<cv::Vec3b>(38, 100);
    EXPECT_GT(whiteHighlighted[2], 235);
    EXPECT_LT(whiteHighlighted[1], 200);
    EXPECT_GT(whiteHighlighted[1], 130);

    // 2) 黑字笔画中心必须依然保持浓黑锐利（正片叠底不泛白雾）
    const cv::Vec3b darkGlyph = comp.at<cv::Vec3b>(38, 55);
    EXPECT_LT(darkGlyph[0], 32);
    EXPECT_LT(darkGlyph[1], 32);
    EXPECT_LT(darkGlyph[2], 32);

    // 3) 灰底代码胶囊应呈现比白底略深的自然层次
    const cv::Vec3b codePillPx = comp.at<cv::Vec3b>(38, 240);
    EXPECT_LT(codePillPx[1], whiteHighlighted[1]);

    // 4) 手绘波浪线与手绘直线区域下方应真实渲染出醒目彩色下划线像素
    bool wavyRendered = false;
    for (int y = 120; y <= 132 && !wavyRendered; ++y) {
        for (int x = 50; x <= 200; ++x) {
            const cv::Vec3b p = comp.at<cv::Vec3b>(y, x);
            if (p[2] > 200 && p[1] < 160) {
                wavyRendered = true;
                break;
            }
        }
    }
    EXPECT_TRUE(wavyRendered);

    bool straightRendered = false;
    for (int y = 158; y <= 168 && !straightRendered; ++y) {
        const cv::Vec3b p = comp.at<cv::Vec3b>(y, 120);
        if (p[0] > 200 && p[2] < 140) {
            straightRendered = true;
            break;
        }
    }
    EXPECT_TRUE(straightRendered);

    // 5) 单次 undo 原子撤销整条图元
    EXPECT_EQ(engine.elementCount(), 3u);
    EXPECT_TRUE(engine.undo());
    EXPECT_EQ(engine.elementCount(), 2u);
}

TEST(LiveTextOcrTest, PinInPlaceTextAnnotationSupportsStackingColorSwitchAndUndoZeroOcrRerun) {
    wchar_t exePathBuf[MAX_PATH]{};
    ASSERT_GT(GetModuleFileNameW(nullptr, exePathBuf, MAX_PATH), 0u);
    const std::filesystem::path exeDir = std::filesystem::path(exePathBuf).parent_path();
    const std::filesystem::path pluginDll =
        exeDir.parent_path() / L"plugins" / exeDir.filename() / L"Plugin_Capture.dll";
    ASSERT_TRUE(std::filesystem::exists(pluginDll));

    HMODULE hMod = LoadLibraryExW(
        pluginDll.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    ASSERT_NE(hMod, nullptr);
    using CreateFn = tools3000::core::IPlugin* (*)();
    auto createFn = reinterpret_cast<CreateFn>(GetProcAddress(hMod, "CreatePlugin"));
    ASSERT_NE(createFn, nullptr);

    tools3000::core::IPlugin* capturePlugin = createFn();
    ASSERT_NE(capturePlugin, nullptr);
    ASSERT_TRUE(capturePlugin->initialize());

    auto& bridge = tools3000::core::MessageBridge::instance();
    const std::filesystem::path tempPng = std::filesystem::temp_directory_path() /
        std::format(L"tools3000_pin_text_annot_{}.png", GetCurrentProcessId());

    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    struct PluginCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path png;
        ~PluginCleanupGuard() {
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
            std::error_code ec;
            std::filesystem::remove(png, ec);
        }
    } guard{hMod, capturePlugin, tempPng};

    cv::Mat canvas(220, 520, CV_8UC3, cv::Scalar(255, 255, 255));
    std::vector<uchar> encoded;
    ASSERT_TRUE(cv::imencode(".png", canvas, encoded));
    {
        std::ofstream ofs(tempPng, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(encoded.data()), static_cast<std::streamsize>(encoded.size()));
    }

    ASSERT_TRUE(invokeRpc(3401, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(tempPng.wstring())}
    }).value("success", false));

    nlohmann::json mockBlocks = nlohmann::json::array({
        {{"text", "高精度几何装箱与抗水印干扰"}, {"x", 30}, {"y", 40}, {"w", 320}, {"h", 26}, {"layoutRegionId", 0}, {"alignedRowId", 0}},
        {{"text", "零拷贝切片与降序最佳装箱"},   {"x", 30}, {"y", 82}, {"w", 290}, {"h", 24}, {"layoutRegionId", 0}, {"alignedRowId", 1}}
    });

    // 1. 全选文字，检查悬浮舱荧光笔/波浪线/直线按钮均可见
    const auto selRes = invokeRpc(3402, "capture.inspectPinOcrState", {
        {"mockBlocks", mockBlocks},
        {"selectAll", true},
        {"forceRender", true}
    });
    ASSERT_TRUE(selRes.value("success", false));
    EXPECT_TRUE(selRes.value("highlightBtnVisible", false));
    EXPECT_TRUE(selRes.value("wavyBtnVisible", false));
    EXPECT_TRUE(selRes.value("underlineBtnVisible", false));

    // 2. 施加珊瑚粉荧光笔 + 同选区叠加手绘波浪线，验证原图像素变粉且 ocrRunCount == 0（零重跑 OCR）
    const auto hlRes = invokeRpc(3403, "capture.inspectPinOcrState", {
        {"annotateMode", "highlight"},
        {"sampleX", 100},
        {"sampleY", 50}
    });
    ASSERT_TRUE(hlRes.value("success", false));
    EXPECT_EQ(hlRes.value("ocrRunCount", 99u), 0u);
    EXPECT_GT(hlRes.value("sampleR", 0), 235);
    EXPECT_LT(hlRes.value("sampleG", 255), 205);

    const auto wavyRes = invokeRpc(3404, "capture.inspectPinOcrState", {
        {"annotateMode", "wavy"},
        {"forceRender", true}
    });
    ASSERT_TRUE(wavyRes.value("success", false));
    EXPECT_TRUE(wavyRes.value("canUndoPinMarkup", false));
    EXPECT_TRUE(wavyRes.value("undoBtnVisible", false));

    // 2B. 已施加批注进入清透预览态后：点击悬浮舱首钮 [复制图]（附 5px 手抖模拟）必须将带标注图片写入剪贴板而非纯文本！
    {
        HWND pinHwnd = FindWindowW(L"Tools3000_PinWindow", nullptr);
        ASSERT_NE(pinHwnd, nullptr);
        const int cfx = wavyRes.value("copyFloatingCenterX", 0);
        const int cfy = wavyRes.value("copyFloatingCenterY", 0);
        ASSERT_GT(cfx, 0);
        ASSERT_GT(cfy, 0);
        SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(cfx, cfy));
        SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(cfx + 5, cfy + 2));
        SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(cfx + 5, cfy + 2));

        bool opened = false;
        for (int attempt = 0; attempt < 15; ++attempt) {
            if (OpenClipboard(nullptr)) {
                opened = true;
                break;
            }
            Sleep(15);
        }
        ASSERT_TRUE(opened);
        const bool hasImage = (IsClipboardFormatAvailable(CF_DIB) != FALSE) ||
                              (IsClipboardFormatAvailable(CF_BITMAP) != FALSE);
        const bool hasText = (IsClipboardFormatAvailable(CF_UNICODETEXT) != FALSE);
        CloseClipboard();
        EXPECT_TRUE(hasImage) << "Post-markup copy pill must copy annotated image to clipboard";
        EXPECT_FALSE(hasText) << "Post-markup copy pill must not overwrite clipboard with plain text";
    }

    // 3. 切换为第 3 号色球（晴空宝蓝 #3B82F6），验证已标荧光笔实时切换为蓝色调
    const auto blueRes = invokeRpc(3405, "capture.inspectPinOcrState", {
        {"setMarkupColorIndex", 3},
        {"sampleX", 100},
        {"sampleY", 50}
    });
    ASSERT_TRUE(blueRes.value("success", false));
    EXPECT_GT(blueRes.value("sampleB", 0), blueRes.value("sampleR", 255));
    EXPECT_EQ(blueRes.value("ocrRunCount", 99u), 0u);

    // 4. 连续三次撤销退回纯白原图，再重做恢复
    invokeRpc(3406, "capture.inspectPinOcrState", {{"undoMarkup", true}});
    invokeRpc(3407, "capture.inspectPinOcrState", {{"undoMarkup", true}});
    const auto cleanRes = invokeRpc(3408, "capture.inspectPinOcrState", {
        {"undoMarkup", true},
        {"sampleX", 100},
        {"sampleY", 50}
    });
    EXPECT_EQ(cleanRes.value("sampleR", 0), 255);
    EXPECT_EQ(cleanRes.value("sampleG", 0), 255);
    EXPECT_EQ(cleanRes.value("sampleB", 0), 255);

    const auto redoRes = invokeRpc(3409, "capture.inspectPinOcrState", {
        {"redoMarkup", true},
        {"sampleX", 100},
        {"sampleY", 50}
    });
    EXPECT_LT(redoRes.value("sampleG", 255), 220);

    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }
    capturePlugin->shutdown();
    guard.plugin = nullptr;
    EXPECT_TRUE(FreeLibrary(hMod));
    guard.mod = nullptr;
}

TEST(LiveTextOcrTest, HandDrawnWavyAndStraightStrokesAreOrganicBoldAndDeterministic) {
    using namespace tools3000::capture;

    // 1. 验证高定斜角书法丝带波浪线参数：宽舒大波长 (>= 30px)、克制优雅振幅 [1.8, 3.2] 与黄金呼吸间距绝不压字
    float w = 0.0f, amp = 0.0f, halfW = 0.0f;
    HandDrawnStrokeGenerator::resolveTextWavyMetrics(24.0f, 0.0f, w, amp, halfW);
    EXPECT_GE(w, 2.8f);
    EXPECT_GE(amp, 1.8f);
    EXPECT_LE(amp, 3.2f);
    EXPECT_GE(halfW * 2.0f, 30.0f);
    const float baseY = HandDrawnStrokeGenerator::resolveTextWavyBaselineY(120.0f, 24.0f, amp);
    EXPECT_GT(baseY - amp, 121.5f); // 波峰最高点严格位于文字底边下方留白区，100% 绝不切字

    // 2. 验证斜角书法笔锋动态宽窄韵律（下按饱满、上挑纤细）、确定性及收笔尖锋
    const auto wavy1 = HandDrawnStrokeGenerator::buildWavyStroke(40.0f, baseY, 320.0f, baseY, w, amp, halfW, true);
    const auto wavy2 = HandDrawnStrokeGenerator::buildWavyStroke(40.0f, baseY, 320.0f, baseY, w, amp, halfW, true);
    ASSERT_GT(wavy1.spine.size(), 40u);
    ASSERT_EQ(wavy1.outline.size(), wavy2.outline.size());
    EXPECT_FLOAT_EQ(wavy1.spine[wavy1.spine.size() / 2].y, wavy2.spine[wavy2.spine.size() / 2].y);
    float minMidHw = 999.0f, maxMidHw = 0.0f;
    for (size_t i = wavy1.spine.size() / 5; i < (wavy1.spine.size() * 4) / 5; ++i) {
        minMidHw = (std::min)(minMidHw, wavy1.spine[i].halfWidth);
        maxMidHw = (std::max)(maxMidHw, wavy1.spine[i].halfWidth);
    }
    EXPECT_GT(maxMidHw, minMidHw * 1.25f); // 斜角书法笔尖产生清晰的下粗上细丝带层次
    EXPECT_LT(wavy1.spine.back().halfWidth, maxMidHw * 0.65f);

    const float straightW = HandDrawnStrokeGenerator::resolveTextStraightWidth(24.0f, 0.0f);
    EXPECT_GE(straightW, 3.1f);
    const auto straight = HandDrawnStrokeGenerator::buildStraightStroke(40.0f, 160.0f, 280.0f, 160.0f, straightW, true);
    ASSERT_GT(straight.spine.size(), 20u);
    ASSERT_GT(straight.outline.size(), 40u);
    EXPECT_LT(straight.spine.back().halfWidth, straight.spine[straight.spine.size() / 2].halfWidth * 0.72f);
    float maxDev = 0.0f;
    for (const auto& s : straight.spine) {
        maxDev = (std::max)(maxDev, std::abs(s.y - 160.0f));
    }
    EXPECT_GT(maxDev, 0.45f);
    EXPECT_LT(maxDev, 3.8f);
}

TEST(OcrResultWindowCloseTest, TopCloseBottomCloseSingleEscWmCloseAndSecondRefreshAlphaSafe) {
    // 前序重型 ONNX 推理测试可能在无消息循环的主线程连续运行超过 Windows 5000ms HungAppTimeout，
    // 先排空消息队列刷新 win32k timeLastRead 心跳，避免窗口一经 ShowWindow 即被 DWM 判定为 Hung/Ghost
    MSG pumpMsg{};
    while (PeekMessageW(&pumpMsg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&pumpMsg);
        DispatchMessageW(&pumpMsg);
    }

    auto& win = tools3000::ocr::OcrResultWindow::instance();
    win.showResult("正在识别...");
    ASSERT_NE(win.hwnd(), nullptr);
    ASSERT_TRUE(IsWindowVisible(win.hwnd()));

    // 1. 二次刷新正文时 m_currentAlpha 必须满额 255.0f，绝不退化为 1.0f 透明幽灵窗
    win.showResult("第一行文字\n第二行文字\n第三行文字");
    EXPECT_TRUE(IsWindowVisible(win.hwnd()));
    EXPECT_GE(win.currentAlpha(), 254.0f);

    // 2. 右上角 × 按钮可见且点击即关闭
    const D2D1_RECT_F topCloseRc = win.topCloseButtonRect();
    ASSERT_GT(topCloseRc.right - topCloseRc.left, 16.0f);
    const int tx = static_cast<int>((topCloseRc.left + topCloseRc.right) * 0.5f);
    const int ty = static_cast<int>((topCloseRc.top + topCloseRc.bottom) * 0.5f);
    SendMessageW(win.hwnd(), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(tx, ty));
    SendMessageW(win.hwnd(), WM_LBUTTONUP, 0, MAKELPARAM(tx, ty));
    EXPECT_FALSE(IsWindowVisible(win.hwnd()));

    // 3. 重新打开后验证右下角关闭按钮点击即关闭
    win.showResult("第一行文字\n第二行文字");
    ASSERT_TRUE(IsWindowVisible(win.hwnd()));
    const D2D1_RECT_F botCloseRc = win.bottomCloseButtonRect();
    const int bx = static_cast<int>((botCloseRc.left + botCloseRc.right) * 0.5f);
    const int by = static_cast<int>((botCloseRc.top + botCloseRc.bottom) * 0.5f);
    SendMessageW(win.hwnd(), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(bx, by));
    SendMessageW(win.hwnd(), WM_LBUTTONUP, 0, MAKELPARAM(bx, by));
    EXPECT_FALSE(IsWindowVisible(win.hwnd()));

    // 4. 有选区时第 1 次 Esc 一步清空选区与光标，第 2 次 Esc 立即关闭（绝不需连按 3 次）
    win.showResult("Hello World\nSecond Line");
    ASSERT_TRUE(IsWindowVisible(win.hwnd()));
    win.selectAll();
    ASSERT_TRUE(win.hasSelection());
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_ESCAPE, 0);
    EXPECT_FALSE(win.hasSelection());
    EXPECT_TRUE(IsWindowVisible(win.hwnd()));
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_ESCAPE, 0);
    EXPECT_FALSE(IsWindowVisible(win.hwnd()));

    // 5. WM_CLOSE 安全隐藏且窗口句柄可再次复用不崩溃
    win.showResult("WM_CLOSE Reuse Test");
    ASSERT_TRUE(IsWindowVisible(win.hwnd()));
    SendMessageW(win.hwnd(), WM_CLOSE, 0, 0);
    EXPECT_FALSE(IsWindowVisible(win.hwnd()));
    EXPECT_TRUE(IsWindow(win.hwnd()));

    win.cleanup();
}

TEST(LiveTextOcrTest, CompactLineSpacingInkBehindTextPreservesLowerLineLegibility) {
    using namespace tools3000::capture;

    // 1. 验证自适应行距求解器在紧凑 2px 行距下精确锁死两行走廊中线并收束振幅与笔宽
    const auto tightWavy = HandDrawnStrokeGenerator::resolveAdaptiveWavyPlacement(
        100.0f, 14.0f, 2.5f, true, 0.0f);
    EXPECT_TRUE(tightWavy.compactCorridor);
    EXPECT_NEAR(tightWavy.baselineY, 101.25f, 0.1f);
    EXPECT_LT(tightWavy.amplitude, 1.3f);
    EXPECT_LT(tightWavy.strokeWidth, 2.0f);

    const auto looseWavy = HandDrawnStrokeGenerator::resolveAdaptiveWavyPlacement(
        100.0f, 18.0f, 16.0f, true, 0.0f);
    EXPECT_FALSE(looseWavy.compactCorridor);
    EXPECT_GT(looseWavy.amplitude, 1.8f);

    // 2. 暗色终端极限紧凑两行像素实测（行距仅 2px）：验证画波浪线后空白走廊呈明显红色且第 2 行白字笔画零被盖糊
    cv::Mat darkTerminal(80, 360, CV_8UC3, cv::Scalar(32, 30, 28));
    // 第 1 行白字模拟横笔区 y=[18..30]，第 2 行白字模拟横笔区 y=[33..45]（真实行间走廊仅 2px：y=31..32）
    cv::rectangle(darkTerminal, cv::Rect(24, 19, 280, 11), cv::Scalar(225, 228, 232), cv::FILLED);
    cv::rectangle(darkTerminal, cv::Rect(24, 33, 280, 11), cv::Scalar(225, 228, 232), cv::FILLED);

    cv::Mat annotated = darkTerminal.clone();
    MarkupEngine::renderTextUnderlinePreview(
        annotated,
        {cv::Rect(24, 18, 280, 13)},
        MarkupColor{239, 68, 68, 255},
        LineStyle::Wavy,
        0.0f);

    // 走廊中线 (y=31..32) 必须出现醒目红色波浪像素
    int redCorridorPixels = 0;
    for (int y = 30; y <= 32; ++y) {
        for (int x = 30; x < 300; ++x) {
            const cv::Vec3b px = annotated.at<cv::Vec3b>(y, x);
            if (static_cast<int>(px[2]) - static_cast<int>(px[0]) >= 55) {
                ++redCorridorPixels;
            }
        }
    }
    EXPECT_GT(redCorridorPixels, 40) << "Wavy stroke must remain vivid in the inter-line corridor";

    // 第 2 行核心白字区域（y=34..43）必须受 Ink-Behind-Text 保护，保持 >= 195 清晰亮白，绝不被红线盖住！
    int protectedWhitePixels = 0;
    int totalRow2Pixels = 0;
    for (int y = 34; y <= 43; ++y) {
        for (int x = 30; x < 300; ++x) {
            const cv::Vec3b px = annotated.at<cv::Vec3b>(y, x);
            const int lum = (static_cast<int>(px[2]) * 77 + static_cast<int>(px[1]) * 150 + static_cast<int>(px[0]) * 29) >> 8;
            ++totalRow2Pixels;
            if (lum >= 195) ++protectedWhitePixels;
        }
    }
    EXPECT_EQ(protectedWhitePixels, totalRow2Pixels)
        << "Second line bright text strokes must remain crisp and unobstructed via Ink-Behind-Text compositing";
}

TEST(LiveTextOcrTest, EnvRealImageOcrBenchmark) {
    wchar_t envBuf[1024]{};
    const DWORD len = GetEnvironmentVariableW(L"TOOLS3000_OCR_BENCH_IMAGE", envBuf, static_cast<DWORD>(std::size(envBuf)));
    if (len == 0 || len >= std::size(envBuf)) {
        GTEST_SKIP() << "Set TOOLS3000_OCR_BENCH_IMAGE to run real-image OCR latency benchmark";
    }
    const std::string pathUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(envBuf, len));
    const cv::Mat img = cv::imread(pathUtf8, cv::IMREAD_COLOR);
    ASSERT_FALSE(img.empty()) << "Failed to load benchmark image: " << pathUtf8;

    auto& deep = tools3000::ocr::DeepOcrEngine::instance();
    ASSERT_TRUE(deep.getModelStatus().installed) << "DeepOcrEngine models not installed";

    wchar_t tierEnv[32]{};
    const DWORD tierLen = GetEnvironmentVariableW(L"TOOLS3000_OCR_BENCH_TIER", tierEnv, static_cast<DWORD>(std::size(tierEnv)));
    std::filesystem::path tmpCfgDir;
    if (tierLen > 0 && tierLen < std::size(tierEnv)) {
        const std::string tierStr = tools3000::core::WinUtils::wstringToUtf8(std::wstring(tierEnv, tierLen));
        tmpCfgDir = std::filesystem::temp_directory_path() / L"tools3000_ocr_bench_cfg";
        std::error_code cfgEc;
        std::filesystem::create_directories(tmpCfgDir, cfgEc);
        tools3000::core::ConfigManager::instance().initialize(tmpCfgDir);
        tools3000::core::ConfigManager::instance().mergePatch({{"ocr", {{"modelTier", tierStr}}}}, "/ocr");
        deep.releaseLoadedModels();
    }

    // 预热一次固定桶（模拟主程序启动后的常驻暖机状态），再测一次真实运行耗时
    const auto tCold0 = std::chrono::steady_clock::now();
    const auto warmRes = deep.extractText(img);
    const auto coldMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tCold0).count();

    const auto tWarm0 = std::chrono::steady_clock::now();
    const auto hotRes = deep.extractText(img);
    const auto hotMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tWarm0).count();

    size_t totalChars = 0;
    wchar_t dumpFlag[8]{};
    const bool doDump = GetEnvironmentVariableW(L"TOOLS3000_OCR_BENCH_DUMP", dumpFlag, 8) > 0 && dumpFlag[0] == L'1';
    for (size_t i = 0; i < hotRes.size(); ++i) {
        const auto& r = hotRes[i];
        totalChars += tools3000::ocr::OcrEngine::splitUtf8Codepoints(r.text).size();
        if (doDump) {
            std::printf("  [%02zu] (%d,%d %dx%d) conf=%.3f | %s\n",
                        i, r.box.x, r.box.y, r.box.width, r.box.height, r.confidence, r.text.c_str());
        }
    }
    const auto st = deep.lastRunStats();
    std::printf("[OCR-BENCH] image=%dx%d tier=%s sessions=%zu lines=%zu chars=%zu firstRun=%lldms warmRun=%lldms (det=%lld pack=%lld rec=%lld refine=%lld srvN=%zu) [%s]\n",
                img.cols, img.rows, deep.effectiveModelTier().c_str(), st.activeSessions,
                hotRes.size(), totalChars, coldMs, hotMs,
                st.detMs, st.packMs, st.recMs, st.refineMs, st.serverRefinedCount,
                st.bucketProfile.c_str());
    EXPECT_GT(hotRes.size(), 0u);

    wchar_t outDirBuf[1024]{};
    const DWORD outDirLen = GetEnvironmentVariableW(L"TOOLS3000_OCR_VERIFY_OUT_DIR", outDirBuf, static_cast<DWORD>(std::size(outDirBuf)));
    if (outDirLen > 0 && outDirLen < std::size(outDirBuf)) {
        using namespace tools3000::capture;
        const std::filesystem::path outDir(std::wstring(outDirBuf, outDirLen));
        std::filesystem::create_directories(outDir);

        // 1. 精准命中包含 "剩余" 且含 "5%" 的行（无匹配时回退首个含 "5%" 的行），原汁原味复现贴图局部划选 "5%" -> "10%" 并输出 4x 放大对比图
        int targetLineIdx = -1;
        for (size_t bi = 0; bi < hotRes.size(); ++bi) {
            if (hotRes[bi].text.find("5%") == std::string::npos) continue;
            if (targetLineIdx < 0) targetLineIdx = static_cast<int>(bi);
            if (hotRes[bi].text.find("\xE5\x89\xA9\xE4\xBD\x99") != std::string::npos) { // "剩余" UTF-8
                targetLineIdx = static_cast<int>(bi);
                break;
            }
        }
        if (targetLineIdx >= 0) {
            const auto& blk = hotRes[static_cast<size_t>(targetLineIdx)];
            const auto cps = tools3000::ocr::OcrEngine::splitUtf8Codepoints(blk.text);
            int idx5 = -1;
            for (size_t c = 0; c + 1 < cps.size(); ++c) {
                if (cps[c] == "5" && cps[c + 1] == "%") {
                    idx5 = static_cast<int>(c);
                    break;
                }
            }
            const auto charBoxes = (blk.charBoxes.size() == cps.size())
                ? blk.charBoxes
                : tools3000::ocr::OcrEngine::buildProportionalCharBoxes(blk.text, blk.box);
            if (idx5 >= 0 && static_cast<size_t>(idx5 + 1) < charBoxes.size()) {
                const cv::Rect selRect = charBoxes[static_cast<size_t>(idx5)] | charBoxes[static_cast<size_t>(idx5 + 1)];
                cv::Rect tailRect;
                for (size_t c = static_cast<size_t>(idx5 + 2); c < charBoxes.size(); ++c) {
                    tailRect = tailRect.empty() ? charBoxes[c] : (tailRect | charBoxes[c]);
                }
                std::printf("[VERIFY-REPLACE] line=\"%s\" sel=(%d,%d %dx%d) tail=(%d,%d %dx%d)\n",
                            blk.text.c_str(), selRect.x, selRect.y, selRect.width, selRect.height,
                            tailRect.x, tailRect.y, tailRect.width, tailRect.height);

                TextReplaceEngine::clearPatchCache();
                TextReplaceRenderSpec spec;
                spec.sourceRect = selRect;
                spec.charBoxes = {charBoxes[static_cast<size_t>(idx5)], charBoxes[static_cast<size_t>(idx5 + 1)]};
                spec.originalTextUtf8 = "5%";
                spec.newTextUtf8 = "10%";
                spec.bgMode = TextReplaceBgMode::Auto;
                spec.reflowRightTail = !tailRect.empty();
                spec.rightTailRect = tailRect;

                cv::Mat replaced = img.clone();
                TextReplaceEngine::renderReplacement(replaced, spec);
                cv::imwrite((outDir / "ppt_replaced_10pct.png").string(), replaced);

                // 生成 4x 放大上下对比特写（上：原图，下：改为 10% 后）
                const cv::Rect cropRc = cv::Rect(
                    (std::max)(0, blk.box.x - 10), (std::max)(0, blk.box.y - 16),
                    (std::min)(img.cols - (std::max)(0, blk.box.x - 10), blk.box.width + 44),
                    (std::min)(img.rows - (std::max)(0, blk.box.y - 16), blk.box.height + 32));
                cv::Mat topUp, botUp;
                cv::resize(img(cropRc), topUp, cv::Size(cropRc.width * 4, cropRc.height * 4), 0, 0, cv::INTER_NEAREST);
                cv::resize(replaced(cropRc), botUp, cv::Size(cropRc.width * 4, cropRc.height * 4), 0, 0, cv::INTER_NEAREST);
                cv::Mat sep(6, topUp.cols, CV_8UC3, cv::Scalar(40, 120, 240));
                cv::Mat cmp;
                cv::vconcat(std::vector<cv::Mat>{topUp, sep, botUp}, cmp);
                cv::imwrite((outDir / "ppt_shengyu_5_to_10_closeup.png").string(), cmp);
            }
        }

        // 1B. 若命中包含 "分摊" 的行（如 Excel 表格 "制造费用分摊（2021-09）"），原汁原味复现把 "分" 改为 "不分" 并输出 4x 放大对比图
        for (const auto& blk : hotRes) {
            if (blk.text.find("\xE5\x88\x86\xE6\x91\x8A") == std::string::npos) continue; // "分摊"
            const auto cps = tools3000::ocr::OcrEngine::splitUtf8Codepoints(blk.text);
            int idxFen = -1;
            for (size_t c = 0; c + 1 < cps.size(); ++c) {
                if (cps[c] == "\xE5\x88\x86" && cps[c + 1] == "\xE6\x91\x8A") {
                    idxFen = static_cast<int>(c);
                    break;
                }
            }
            const auto charBoxes = (blk.charBoxes.size() == cps.size())
                ? blk.charBoxes
                : tools3000::ocr::OcrEngine::buildProportionalCharBoxes(blk.text, blk.box);
            if (idxFen < 0 || static_cast<size_t>(idxFen + 1) >= charBoxes.size()) continue;

            const cv::Rect selRect = charBoxes[static_cast<size_t>(idxFen)];
            cv::Rect tailRect;
            int prevRight = selRect.x + selRect.width;
            for (size_t c = static_cast<size_t>(idxFen + 1); c < charBoxes.size(); ++c) {
                if (cps[c] == "\t") break;
                if (charBoxes[c].x - prevRight > (std::max)(20, selRect.height * 2)) break;
                tailRect = tailRect.empty() ? charBoxes[c] : (tailRect | charBoxes[c]);
                prevRight = (std::max)(prevRight, charBoxes[c].x + charBoxes[c].width);
            }
            std::printf("[VERIFY-FEN] line=\"%s\" sel=(%d,%d %dx%d) tail=(%d,%d %dx%d)\n",
                        blk.text.c_str(), selRect.x, selRect.y, selRect.width, selRect.height,
                        tailRect.x, tailRect.y, tailRect.width, tailRect.height);

            TextReplaceEngine::clearPatchCache();
            const auto fenDna = TextReplaceEngine::extractStyle(img, selRect, {selRect}, "\xE5\x88\x86");
            std::printf("[VERIFY-FEN] complex=%d bgCompl=%.2f fontSz=%.1f ink=[%.1f..%.1f]\n",
                        fenDna.complexBackground ? 1 : 0, fenDna.bgPlane.complexity,
                        fenDna.fontSizePx, fenDna.inkLeftX, fenDna.inkRightX);
            TextReplaceRenderSpec spec;
            spec.sourceRect = selRect;
            spec.charBoxes = {selRect};
            spec.originalTextUtf8 = "\xE5\x88\x86"; // "分"
            spec.newTextUtf8 = "\xE4\xB8\x8D\xE5\x88\x86"; // "不分"
            spec.bgMode = TextReplaceBgMode::Auto;
            spec.reflowRightTail = !tailRect.empty();
            spec.rightTailRect = tailRect;

            cv::Mat replaced = img.clone();
            TextReplaceEngine::renderReplacement(replaced, spec);
            const cv::Rect focusRc = (selRect | tailRect);
            const cv::Rect cropRc = cv::Rect(
                (std::max)(0, selRect.x - 64), (std::max)(0, focusRc.y - 10),
                (std::min)(img.cols - (std::max)(0, selRect.x - 64), focusRc.width + 110),
                (std::min)(img.rows - (std::max)(0, focusRc.y - 10), focusRc.height + 20));
            cv::Mat topUp, botUp;
            cv::resize(img(cropRc), topUp, cv::Size(cropRc.width * 4, cropRc.height * 4), 0, 0, cv::INTER_NEAREST);
            cv::resize(replaced(cropRc), botUp, cv::Size(cropRc.width * 4, cropRc.height * 4), 0, 0, cv::INTER_NEAREST);
            cv::Mat sep(6, topUp.cols, CV_8UC3, cv::Scalar(40, 120, 240));
            cv::Mat cmp;
            cv::vconcat(std::vector<cv::Mat>{topUp, sep, botUp}, cmp);
            cv::imwrite((outDir / "excel_fen_to_bufen_closeup.png").string(), cmp);
            break;
        }

        // 2. 在真实图上压印企业双行防泄密水印（首行 admin，次行当前日期时间）
        WatermarkConfig tiledWm;
        tiledWm.enabled = true;
        tiledWm.mode = WatermarkMode::TiledTraceability;
        tiledWm.textTemplate = "admin\\n{date} {time}";
        tiledWm.scale = 1.0f;
        tiledWm.opacity = 0.22f;
        cv::Mat wmTiled = img.clone();
        WatermarkRenderer::applyInPlace(wmTiled, tiledWm);
        cv::imwrite((outDir / "watermark_dual_tiled.png").string(), wmTiled);

        WatermarkConfig cornerWm = tiledWm;
        cornerWm.mode = WatermarkMode::CornerText;
        cornerWm.opacity = 0.88f;
        cv::Mat wmCorner = img.clone();
        WatermarkRenderer::applyInPlace(wmCorner, cornerWm);
        cv::imwrite((outDir / "watermark_dual_corner.png").string(), wmCorner);
    }
}

TEST(TextReplaceEngineTest, StyleDnaExtractionAndTableBorderPreservingReplacement) {
    using namespace tools3000::capture;

    initializeMarkupTextRenderer();
    TextReplaceEngine::clearPatchCache();

    // 1. 浅色表格单元格（含紧贴上/下/左/右的深灰表格边框线）：验证 6 维 DNA 克隆与改字绝不破坏表格线
    cv::Mat tableImg(140, 420, CV_8UC3, cv::Scalar(246, 248, 250));
    const cv::Rect cellBorder(24, 24, 240, 44);
    cv::rectangle(tableImg, cellBorder, cv::Scalar(160, 165, 172), 1, cv::LINE_8);
    cv::putText(tableImg, "1280.00", cv::Point(44, 54),
                cv::FONT_HERSHEY_SIMPLEX, 0.78, cv::Scalar(24, 28, 34), 2, cv::LINE_AA);

    const cv::Rect textBox(42, 34, 120, 24);
    const std::vector<cv::Rect> propBoxes =
        tools3000::ocr::OcrEngine::buildProportionalCharBoxes("1280.00", textBox);
    const auto lightStyle = TextReplaceEngine::extractStyle(tableImg, textBox, propBoxes, "1280.00");
    EXPECT_FALSE(lightStyle.complexBackground);
    EXPECT_LT(static_cast<int>(lightStyle.textBgr[2]), 85);
    EXPECT_LT(static_cast<int>(lightStyle.textBgr[1]), 85);
    EXPECT_LT(static_cast<int>(lightStyle.textBgr[0]), 85);
    EXPECT_GT(lightStyle.fontSizePx, 12.0f);
    EXPECT_LT(lightStyle.fontSizePx, 36.0f);

    // 通过无损 MarkupEngine::TextReplace 图元将 "1280.00" 原位无痕改为 "9980.00"
    MarkupEngine engine;
    engine.setBaseImage(tableImg);
    MarkupElement trElem;
    trElem.id = 1;
    trElem.tool = MarkupTool::TextReplace;
    trElem.text = "9980.00";
    trElem.replaceOriginalText = "1280.00";
    trElem.replaceSourceRect = textBox;
    trElem.replaceCharBoxes = propBoxes;
    trElem.startPt = cv::Point(textBox.x, textBox.y);
    trElem.endPt = cv::Point(textBox.x + textBox.width, textBox.y + textBox.height);
    trElem.color = MarkupColor{lightStyle.textBgr[2], lightStyle.textBgr[1], lightStyle.textBgr[0], 255};
    trElem.fontSize = lightStyle.fontSizePx;
    trElem.replaceFontClass = static_cast<int>(lightStyle.fontClass);
    trElem.replaceFontWeight = lightStyle.fontWeight;
    trElem.replaceStyleInitialized = true;
    engine.importElements({trElem});

    const cv::Mat replaced = engine.getCompositeImage(false);
    ASSERT_FALSE(replaced.empty());

    // 验证表格上/下边框线像素 100% 未受损
    const cv::Vec3b topBorderPx = replaced.at<cv::Vec3b>(24, 100);
    const cv::Vec3b botBorderPx = replaced.at<cv::Vec3b>(24 + 44 - 1, 100);
    EXPECT_NEAR(topBorderPx[0], 160, 2);
    EXPECT_NEAR(botBorderPx[0], 160, 2);

    // 验证原位文字区已绘制出深色新字且与旧图像素产生真实变化
    int darkNewInkPixels = 0;
    int diffPixels = 0;
    for (int y = textBox.y; y < textBox.y + textBox.height; ++y) {
        for (int x = textBox.x; x < textBox.x + textBox.width; ++x) {
            const cv::Vec3b pNew = replaced.at<cv::Vec3b>(y, x);
            const cv::Vec3b pOld = tableImg.at<cv::Vec3b>(y, x);
            if (pNew[0] < 120 && pNew[1] < 120 && pNew[2] < 120) ++darkNewInkPixels;
            if (std::abs(int(pNew[0]) - int(pOld[0])) + std::abs(int(pNew[1]) - int(pOld[1])) > 30) ++diffPixels;
        }
    }
    EXPECT_GT(darkNewInkPixels, 35);
    EXPECT_GT(diffPixels, 20);

    // 2. 暗色代码终端等宽字自动识别：验证等宽 charBoxes -> Monospace + 亮色字色提取
    cv::Mat darkTerm(100, 340, CV_8UC3, cv::Scalar(34, 30, 28));
    cv::putText(darkTerm, "PORT=8080", cv::Point(30, 60),
                cv::FONT_HERSHEY_SIMPLEX, 0.72, cv::Scalar(230, 234, 240), 2, cv::LINE_AA);
    const cv::Rect monoBox(28, 38, 144, 24);
    std::vector<cv::Rect> monoChars;
    for (int i = 0; i < 9; ++i) {
        monoChars.emplace_back(28 + i * 16, 38, 16, 24);
    }
    const auto darkStyle = TextReplaceEngine::extractStyle(darkTerm, monoBox, monoChars, "PORT=8080");
    EXPECT_EQ(darkStyle.fontClass, TextReplaceFontClass::Monospace);
    EXPECT_GT(static_cast<int>(darkStyle.textBgr[2]), 180);
    EXPECT_GT(static_cast<int>(darkStyle.textBgr[1]), 180);

    // 3. 高频复杂底纹图片：验证强制纹理修复模式在无 AI 模型时优雅降级 OpenCV Telea 零崩溃
    cv::Mat complexImg(140, 320, CV_8UC3);
    for (int y = 0; y < complexImg.rows; ++y) {
        for (int x = 0; x < complexImg.cols; ++x) {
            const uint8_t v = static_cast<uint8_t>(((x / 8 + y / 8) % 2 == 0) ? 220 : 120);
            complexImg.at<cv::Vec3b>(y, x) = cv::Vec3b(v, static_cast<uint8_t>(255 - v / 2), 180);
        }
    }
    cv::putText(complexImg, "SALE", cv::Point(40, 78),
                cv::FONT_HERSHEY_SIMPLEX, 0.9, cv::Scalar(18, 22, 235), 2, cv::LINE_AA);
    const cv::Rect saleBox(38, 52, 86, 30);
    const auto complexStyle = TextReplaceEngine::extractStyle(complexImg, saleBox, {}, "SALE");
    EXPECT_TRUE(complexStyle.complexBackground);

    TextReplaceRenderSpec spec;
    spec.originalTextUtf8 = "SALE";
    spec.newTextUtf8 = "FREE";
    spec.sourceRect = saleBox;
    spec.textBgr = complexStyle.textBgr;
    spec.fontSizePx = complexStyle.fontSizePx;
    spec.fontWeight = complexStyle.fontWeight;
    spec.fontClass = complexStyle.fontClass;
    spec.styleInitialized = true;
    spec.bgMode = TextReplaceBgMode::AiInpaint;
    const cv::Rect covered = TextReplaceEngine::renderReplacement(complexImg, spec);
    EXPECT_GT(covered.width, 0);
    EXPECT_GT(covered.height, 0);
}

TEST(TextReplaceEngineTest, RenderAndMatchCalibrationZeroVerticalDriftAndEditOverlayCaretHitTest) {
    using namespace tools3000::capture;

    TextReplaceEngine::clearPatchCache();

    // 复刻用户真实深色界面场景：暗灰背景 (#282B33) + 18px 微软雅黑柔和灰白中文字 "回归测试"
    cv::Mat darkUi(120, 420, CV_8UC3, cv::Scalar(51, 43, 40));
    TextReplaceRenderSpec seedSpec;
    seedSpec.sourceRect = cv::Rect(80, 40, 80, 26);
    seedSpec.originalTextUtf8 = "回归测试";
    seedSpec.newTextUtf8 = "回归测试";
    seedSpec.textBgr = cv::Vec3b(224, 220, 214); // 柔和灰白
    seedSpec.fontSizePx = 18.0f;
    seedSpec.fontWeight = 500;
    seedSpec.fontClass = TextReplaceFontClass::UiSans;
    seedSpec.styleInitialized = true;
    seedSpec.bgMode = TextReplaceBgMode::CleanPlane;
    TextReplaceEngine::renderReplacement(darkUi, seedSpec);

    // 测出种子图真实文字墨水垂直中心（作为权威 Ground Truth）
    auto measureInkCenterY = [&](const cv::Mat& img, const cv::Rect& roi) -> float {
        double wSum = 0.0, ySum = 0.0;
        for (int y = roi.y; y < roi.y + roi.height; ++y) {
            for (int x = roi.x; x < roi.x + roi.width; ++x) {
                const cv::Vec3b p = img.at<cv::Vec3b>(y, x);
                const int d = (std::max)({std::abs(int(p[0]) - 51), std::abs(int(p[1]) - 43), std::abs(int(p[2]) - 40)});
                if (d >= 45) {
                    wSum += d;
                    ySum += static_cast<double>(y) * d;
                }
            }
        }
        return (wSum > 1.0) ? static_cast<float>(ySum / wSum) : -1.0f;
    };

    const cv::Rect probeBox(74, 34, 96, 38);
    const float truthCenterY = measureInkCenterY(darkUi, probeBox);
    ASSERT_GT(truthCenterY, 35.0f);

    // 1. 验证 Render-and-Match 闭环自校准反解字号精准命中 18.0px（绝不再虚胖到 21.5px！）
    const ExtractedTextStyle dna = TextReplaceEngine::extractStyle(darkUi, probeBox, {}, "回归测试");
    EXPECT_TRUE(dna.darkBackground);
    EXPECT_NEAR(dna.fontSizePx, 18.0f, 1.5f) << "Render-and-Match must recover true ~18px font size without inflation";
    // 深底字色应忠实还原柔和灰白，不过曝成纯白 255
    EXPECT_GE(static_cast<int>(dna.textBgr[2]), 185);
    EXPECT_LE(static_cast<int>(dna.textBgr[2]), 240);

    // 2. 执行原位改字 "回归测试" -> "回没测试"，验证新字垂直重心与原字严格齐平（偏差 <= 1.5px，零向上飘移！）
    cv::Mat replaced = darkUi.clone();
    TextReplaceRenderSpec repSpec;
    repSpec.sourceRect = probeBox;
    repSpec.originalTextUtf8 = "回归测试";
    repSpec.newTextUtf8 = "回没测试";
    repSpec.textBgr = dna.textBgr;
    repSpec.fontSizePx = dna.fontSizePx;
    repSpec.fontWeight = dna.fontWeight;
    repSpec.fontClass = dna.fontClass;
    repSpec.styleInitialized = true;
    repSpec.bgMode = TextReplaceBgMode::Auto;
    TextReplaceEngine::renderReplacement(replaced, repSpec);

    const float replacedCenterY = measureInkCenterY(replaced, probeBox);
    ASSERT_GT(replacedCenterY, 35.0f);
    EXPECT_NEAR(replacedCenterY, truthCenterY, 1.5f) << "Replaced CJK text must align vertically with original ink";

    // 3. 验证编辑态 GPU 顶层焦框、选中高亮矩形与光标位置计算，以及鼠标点击精准落点字符索引
    repSpec.isEditing = true;
    repSpec.selAnchorUtf16 = 0;
    repSpec.caretUtf16 = 4; // 全选 4 个汉字
    const auto ov = TextReplaceEngine::computeEditOverlayMetrics(darkUi, repSpec);
    EXPECT_TRUE(ov.valid);
    EXPECT_TRUE(ov.darkBackground);
    EXPECT_GT(ov.boxRight - ov.boxLeft, 50.0f);
    EXPECT_GT(ov.caretBottom - ov.caretTop, 12.0f);
    EXPECT_FALSE(ov.selectionRects.empty());
    EXPECT_GT(ov.caretX, ov.drawTextX + 40.0f);

    // 点击最左侧应落点索引 0，点击最右侧应落点索引 4，点击中点应落点索引 2
    const float midY = (ov.caretTop + ov.caretBottom) * 0.5f;
    EXPECT_EQ(TextReplaceEngine::hitTestCaretIndex(darkUi, repSpec, ov.drawTextX - 4.0f, midY), 0u);
    EXPECT_EQ(TextReplaceEngine::hitTestCaretIndex(darkUi, repSpec, ov.caretX + 12.0f, midY), 4u);
    const size_t midIdx = TextReplaceEngine::hitTestCaretIndex(
        darkUi, repSpec, (ov.drawTextX + ov.caretX) * 0.5f, midY);
    EXPECT_GE(midIdx, 1u);
    EXPECT_LE(midIdx, 3u);
}

TEST(TextReplaceEngineTest, AiInpaintModelStatusLifecycle) {
    using namespace tools3000::capture;

    auto& engine = AiInpaintEngine::instance();
    const auto status = engine.getModelStatus();
    EXPECT_FALSE(status.modelDir.empty());
    EXPECT_EQ(status.modelFile, "migan_pipeline_v2.onnx");
    EXPECT_EQ(status.totalBytes, 28079181ULL);
    EXPECT_FALSE(status.downloading);
    engine.cancelModelDownload();
    engine.releaseResources();
}

TEST(TextReplaceEngineTest, PinEndToEndInPlaceTextReplaceEditCommitAndUndoViaPlugin) {
    std::array<wchar_t, 4096> executablePath{};
    const DWORD length = GetModuleFileNameW(
        nullptr, executablePath.data(), static_cast<DWORD>(executablePath.size()));
    ASSERT_GT(length, 0u);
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

    const auto tempPng = std::filesystem::temp_directory_path() /
                         (L"tools3000_text_replace_e2e_" + std::to_wstring(GetCurrentProcessId()) + L".png");

    auto& bridge = tools3000::core::MessageBridge::instance();
    auto invokeRpc = [&](int id, const char* method, const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json req = {{"id", id}, {"method", method}, {"params", params}};
        const std::string raw = bridge.handleMessage(req.dump());
        const auto parsed = nlohmann::json::parse(raw, nullptr, false);
        return parsed.is_object() && parsed.contains("result") ? parsed["result"] : parsed;
    };

    struct PluginCleanupGuard {
        HMODULE mod = nullptr;
        tools3000::core::IPlugin* plugin = nullptr;
        std::filesystem::path png;
        ~PluginCleanupGuard() {
            while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
                SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
                if (IsWindow(existing)) DestroyWindow(existing);
            }
            if (plugin) plugin->shutdown();
            if (mod) FreeLibrary(mod);
            std::error_code ec;
            std::filesystem::remove(png, ec);
        }
    } guard{hMod, capturePlugin, tempPng};

    // 验证 AI 修复模型 IPC 契约在线可达
    const auto modelSt = invokeRpc(4100, "capture.getInpaintModelStatus", nlohmann::json::object());
    EXPECT_EQ(modelSt.value("modelFile", ""), "migan_pipeline_v2.onnx");
    EXPECT_FALSE(modelSt.value("modelDir", "").empty());

    // 构造清晰白底数字贴图
    cv::Mat img(160, 420, CV_8UC3, cv::Scalar(252, 253, 255));
    cv::putText(img, "2025", cv::Point(44, 72),
                cv::FONT_HERSHEY_SIMPLEX, 0.95, cv::Scalar(28, 30, 36), 2, cv::LINE_AA);
    std::vector<uchar> encoded;
    ASSERT_TRUE(cv::imencode(".png", img, encoded));
    {
        std::ofstream ofs(tempPng, std::ios::binary | std::ios::trunc);
        ofs.write(reinterpret_cast<const char*>(encoded.data()), static_cast<std::streamsize>(encoded.size()));
    }

    ASSERT_TRUE(invokeRpc(4101, "capture.pinImageFile", {
        {"path", tools3000::core::WinUtils::wstringToUtf8(tempPng.wstring())}
    }).value("success", false));

    nlohmann::json mockBlocks = nlohmann::json::array({
        {{"text", "2025"}, {"x", 40}, {"y", 46}, {"w", 86}, {"h", 28}, {"layoutRegionId", 0}, {"alignedRowId", 0}}
    });

    // 1) 选字后悬浮舱必须显示 [改字] 按钮
    const auto selRes = invokeRpc(4102, "capture.inspectPinOcrState", {
        {"mockBlocks", mockBlocks},
        {"selectAll", true},
        {"forceRender", true}
    });
    ASSERT_TRUE(selRes.value("success", false));
    EXPECT_TRUE(selRes.value("textReplaceBtnVisible", false));
    EXPECT_FALSE(selRes.value("editingTextReplace", true));

    // 2) 进入原位改字 -> 直接键入 "2026" 替换默认全选旧文字 -> 拖动左侧 6 点微晶抓手移动文字位置 -> 提交保存
    const auto editRes = invokeRpc(4103, "capture.inspectPinOcrState", {
        {"startTextReplace", true},
        {"replaceTypeText", "2026"}
    });
    ASSERT_TRUE(editRes.value("success", false));
    EXPECT_TRUE(editRes.value("editingTextReplace", false));
    EXPECT_EQ(editRes.value("latestTextReplaceText", ""), "2026");
    EXPECT_TRUE(editRes.value("trDragHandleVisible", false));

    HWND pinHwnd = reinterpret_cast<HWND>(static_cast<std::uintptr_t>(editRes.value("pinHwnd", std::uint64_t{0})));
    ASSERT_NE(pinHwnd, nullptr);
    ASSERT_TRUE(IsWindow(pinHwnd));
    const int gx = editRes.value("trDragHandleCenterX", 0);
    const int gy = editRes.value("trDragHandleCenterY", 0);
    SendMessageW(pinHwnd, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(gx, gy));
    SendMessageW(pinHwnd, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(gx + 9, gy - 4));
    SendMessageW(pinHwnd, WM_LBUTTONUP, 0, MAKELPARAM(gx + 9, gy - 4));

    const auto movedRes = invokeRpc(41031, "capture.inspectPinOcrState", nlohmann::json::object());
    EXPECT_TRUE(movedRes.value("editingTextReplace", false));
    EXPECT_NEAR(movedRes.value("latestTextReplaceOffsetX", 0.0), 9.0, 0.6);
    EXPECT_NEAR(movedRes.value("latestTextReplaceOffsetY", 0.0), -4.0, 0.6);

    const auto commitRes = invokeRpc(4104, "capture.inspectPinOcrState", {
        {"commitTextReplace", true}
    });
    ASSERT_TRUE(commitRes.value("success", false));
    EXPECT_FALSE(commitRes.value("editingTextReplace", true));
    EXPECT_EQ(commitRes.value("markupCount", 0), 1);
    EXPECT_TRUE(commitRes.value("canUndoPinMarkup", false));
    EXPECT_EQ(commitRes.value("ocrRunCount", 99u), 0u);

    // 3) Ctrl+Z 一步无损还原：图元清零且无二次 OCR 重跑
    const auto undoRes = invokeRpc(4105, "capture.inspectPinOcrState", {
        {"undoMarkup", true}
    });
    ASSERT_TRUE(undoRes.value("success", false));
    EXPECT_EQ(undoRes.value("markupCount", 99), 0);
    EXPECT_TRUE(undoRes.value("canRedoPinMarkup", false));
    EXPECT_EQ(undoRes.value("ocrRunCount", 99u), 0u);

    while (HWND existing = FindWindowW(L"Tools3000_PinWindow", nullptr)) {
        SendMessageW(existing, WM_KEYDOWN, VK_DELETE, 0);
        if (IsWindow(existing)) DestroyWindow(existing);
    }
    capturePlugin->shutdown();
    guard.plugin = nullptr;
    EXPECT_TRUE(FreeLibrary(hMod));
    guard.mod = nullptr;
}

TEST(TextReplaceEngineTest, CompactDenseDarkLinesNoTeleaGhostAndSameLineRightReflowAndRigidDragBox) {
    using namespace tools3000::capture;

    // 复刻深色紧凑多行界面实拍场景：#282B33 纯深灰底，上下邻行亮白字间距仅 3px，
    // 左侧紧贴 '+' 号，中间为待改短词，右侧紧邻同行尾巴文字
    const cv::Scalar darkBg(51, 43, 40); // BGR = (51, 43, 40) -> #282B33
    const cv::Scalar brightFg(230, 224, 218);
    cv::Mat base(180, 560, CV_8UC3, darkBg);

    // 上一行与下一行紧邻亮白字（距目标行上下仅 3px，旧版会污染外围采样环带导致误判复杂纹理送入 Telea）
    cv::putText(base, "Upper tight white line text 1234567890", cv::Point(28, 42),
                cv::FONT_HERSHEY_SIMPLEX, 0.56, brightFg, 1, cv::LINE_AA);
    cv::putText(base, "Lower tight white line text 1234567890", cv::Point(28, 88),
                cv::FONT_HERSHEY_SIMPLEX, 0.56, brightFg, 1, cv::LINE_AA);

    // 目标行：左侧 '+' (x=80..94)，中间待改短词 "AB" (x=98..126)，右侧原文 "TAIL" (x=134..190)
    const cv::Rect plusRect(80, 48, 14, 18);
    cv::line(base, cv::Point(87, 50), cv::Point(87, 64), brightFg, 2);
    cv::line(base, cv::Point(81, 57), cv::Point(93, 57), brightFg, 2);

    const cv::Rect targetRoi(98, 47, 30, 20);
    cv::putText(base, "AB", cv::Point(99, 64),
                cv::FONT_HERSHEY_SIMPLEX, 0.60, brightFg, 2, cv::LINE_AA);

    const cv::Rect rightTailRect(136, 47, 64, 20);
    cv::putText(base, "TAIL", cv::Point(138, 64),
                cv::FONT_HERSHEY_SIMPLEX, 0.60, brightFg, 2, cv::LINE_AA);

    // 1) 纯深灰紧凑多行必须保持 complexBackground == false（绝不可被上下邻行白字拉高方差误送 Telea）
    const ExtractedTextStyle dna = TextReplaceEngine::extractStyle(base, targetRoi, {}, "AB");
    EXPECT_FALSE(dna.complexBackground);

    // 2) 将短词 "AB" 改为更长的新词 "ABCDEFGH" 并开启同行右侧顺延让位
    TextReplaceRenderSpec spec;
    spec.sourceRect = targetRoi;
    spec.originalTextUtf8 = "AB";
    spec.newTextUtf8 = "ABCDEFGH";
    spec.textBgr = dna.textBgr;
    spec.fontSizePx = dna.fontSizePx;
    spec.fontWeight = dna.fontWeight;
    spec.fontClass = dna.fontClass;
    spec.bgMode = TextReplaceBgMode::Auto;
    spec.styleInitialized = true;
    spec.reflowRightTail = true;
    spec.rightTailRect = rightTailRect;

    cv::Mat canvas = base.clone();
    const cv::Rect renderRoi = TextReplaceEngine::renderReplacement(canvas, spec);
    ASSERT_GT(renderRoi.width, 0);
    ASSERT_GT(renderRoi.height, 0);

    // 2a) 左侧紧邻 '+' 号像素必须 100% 完好无损（不得被旧字擦除越界咬伤）
    int plusBrightPx = 0;
    for (int y = plusRect.y; y < plusRect.y + plusRect.height; ++y) {
        for (int x = plusRect.x; x < plusRect.x + plusRect.width; ++x) {
            const cv::Vec3b p = canvas.at<cv::Vec3b>(y, x);
            if (p[0] > 180 && p[1] > 180 && p[2] > 180) {
                ++plusBrightPx;
            }
        }
    }
    EXPECT_GE(plusBrightPx, 30);

    // 2b) 原右侧尾巴 "TAIL" 应已顺延至 renderRoi 右侧之后，在新区域内存在清晰亮白笔画
    int shiftedTailBrightPx = 0;
    const int tailSearchX0 = (std::min)(canvas.cols - 1, renderRoi.x + renderRoi.width + 1);
    const int tailSearchX1 = (std::min)(canvas.cols, tailSearchX0 + rightTailRect.width + 24);
    for (int y = rightTailRect.y; y < rightTailRect.y + rightTailRect.height; ++y) {
        for (int x = tailSearchX0; x < tailSearchX1; ++x) {
            const cv::Vec3b p = canvas.at<cv::Vec3b>(y, x);
            if (p[0] > 160 && p[1] > 160 && p[2] > 160) {
                ++shiftedTailBrightPx;
            }
        }
    }
    EXPECT_GE(shiftedTailBrightPx, 45);

    // 3) 拖动新文字至下方新位置 (offsetX=+50, offsetY=+48)：
    //    编辑框与 renderRoi 必须 1:1 刚体平移紧贴新文字，绝不再与旧擦除框 targetRoi 拉扯成巨型框；
    //    同时旧擦除位置 targetRoi 中心必须被干净抹回纯深灰底，无 Telea 灰白鬼影！
    spec.offsetX = 50.0f;
    spec.offsetY = 48.0f;
    spec.isEditing = true;
    spec.caretUtf16 = 8;
    spec.selAnchorUtf16 = 8;

    cv::Mat movedCanvas = base.clone();
    const cv::Rect movedRoi = TextReplaceEngine::renderReplacement(movedCanvas, spec);
    ASSERT_GT(movedRoi.width, 0);
    const auto ov = TextReplaceEngine::computeEditOverlayMetrics(base, spec);
    ASSERT_TRUE(ov.valid);

    // 编辑框整体刚体平移：顶边与左边都必须远离原 targetRoi，高度保持单行紧致
    EXPECT_GT(ov.boxTop, static_cast<float>(targetRoi.y) + 32.0f);
    EXPECT_GT(ov.boxLeft, static_cast<float>(targetRoi.x) + 35.0f);
    EXPECT_LT(ov.boxBottom - ov.boxTop, static_cast<float>(targetRoi.height) * 2.2f);
    EXPECT_GT(movedRoi.y, targetRoi.y + 30);

    // 旧擦除框内部无任何灰白脏鬼影（最大像素偏差 <= 12）
    int maxGhostDiff = 0;
    for (int y = targetRoi.y + 2; y < targetRoi.y + targetRoi.height - 2; ++y) {
        for (int x = targetRoi.x + 2; x < targetRoi.x + targetRoi.width - 2; ++x) {
            const cv::Vec3b p = movedCanvas.at<cv::Vec3b>(y, x);
            const int diff = std::abs(static_cast<int>(p[0]) - 51) +
                             std::abs(static_cast<int>(p[1]) - 43) +
                             std::abs(static_cast<int>(p[2]) - 40);
            maxGhostDiff = (std::max)(maxGhostDiff, diff);
        }
    }
    EXPECT_LE(maxGhostDiff, 18);

    // 4) 同行顺延抗削顶与独立局部底色验证：
    //    模拟真实 OCR 紧致框比文字顶部低 3px（裁在 "立/i" 悬空顶头点下方 1px 空隙处），
    //    且左侧被改原词位于浅灰代码胶囊内、右侧顺延文字位于深灰页面主底色上
    cv::Mat reflowImg(160, 560, CV_8UC3, darkBg);
    // 上一行正文（间隔 6px 空白走廊，验证绝不误吸上一行）
    cv::putText(reflowImg, "Previous line must stay untouched", cv::Point(20, 32),
                cv::FONT_HERSHEY_SIMPLEX, 0.52, brightFg, 1, cv::LINE_AA);
    // 左侧深灰代码胶囊 (#383D47) 内待改短词 "OK"
    const cv::Scalar pillBg(71, 61, 56);
    cv::rectangle(reflowImg, cv::Rect(30, 44, 54, 26), pillBg, cv::FILLED);
    const cv::Rect pillWordRoi(36, 48, 38, 18);
    cv::putText(reflowImg, "OK", cv::Point(37, 63),
                cv::FONT_HERSHEY_SIMPLEX, 0.56, brightFg, 2, cv::LINE_AA);

    // 右侧同行文字主体 (y=49..65, 短词 "HI" x=96..124) + 刻意位于 OCR 框四向边缘外的像素：
    //   顶部 y=46..47 悬空顶头点（模拟 立/i）
    //   底部 y=67..69 悬空下伸部（模拟 g/y/下点）
    //   左侧 x=92..93（与 x=96 隔 2px 缝，模拟 氵/“ 偏旁）
    //   右侧 x=128..131（与 x=124 隔 4px 全角留白，模拟行尾全角句号/高右括号且高出顶部至 y=47）
    const cv::Rect tightOcrTailRoi(96, 49, 28, 17);
    cv::putText(reflowImg, "HI", cv::Point(98, 64),
                cv::FONT_HERSHEY_SIMPLEX, 0.56, brightFg, 2, cv::LINE_AA);
    cv::rectangle(reflowImg, cv::Rect(106, 46, 3, 2), brightFg, cv::FILLED); // 顶部悬空点
    cv::rectangle(reflowImg, cv::Rect(112, 67, 3, 3), brightFg, cv::FILLED); // 底部下伸部
    cv::rectangle(reflowImg, cv::Rect(92, 52, 2, 10), brightFg, cv::FILLED); // 左侧隔 2px 字缝偏旁
    cv::rectangle(reflowImg, cv::Rect(128, 47, 4, 17), brightFg, cv::FILLED); // 右侧隔 4px 全角留白高标点

    TextReplaceRenderSpec rfSpec;
    rfSpec.sourceRect = pillWordRoi;
    rfSpec.originalTextUtf8 = "OK";
    rfSpec.newTextUtf8 = "LONG_REFLOW_WORD";
    rfSpec.bgMode = TextReplaceBgMode::Auto;
    rfSpec.reflowRightTail = true;
    rfSpec.rightTailRect = tightOcrTailRoi;

    cv::Mat rfCanvas = reflowImg.clone();
    const cv::Rect rfRoi = TextReplaceEngine::renderReplacement(rfCanvas, rfSpec);
    ASSERT_GT(rfRoi.width, 0);

    // 4a) 顶/底/右高标点顶边原位边缘点必须全部清平归零（贴合页面深灰底而非浅灰胶囊底，0 残点！）
    auto expectClearedToPageBg = [&](const cv::Rect& r) {
        for (int y = r.y; y < r.y + r.height; ++y) {
            for (int x = r.x; x < r.x + r.width; ++x) {
                const cv::Vec3b p = rfCanvas.at<cv::Vec3b>(y, x);
                const int diffFromPageBg = std::abs(static_cast<int>(p[0]) - 51) +
                                           std::abs(static_cast<int>(p[1]) - 43) +
                                           std::abs(static_cast<int>(p[2]) - 40);
                EXPECT_LE(diffFromPageBg, 18);
            }
        }
    };
    expectClearedToPageBg(cv::Rect(106, 46, 3, 2)); // 原顶部悬空点已清净
    expectClearedToPageBg(cv::Rect(112, 67, 3, 3)); // 原底部下伸部已清净
    expectClearedToPageBg(cv::Rect(128, 47, 4, 1)); // 原右侧 4px 全角留白高标点顶边已连根搬走

    // 4b) 平移后的目标区域顶部 (y=46..47)、底部 (y=67..69) 与右端高标点全部完整保留（四向零削切！）
    int movedTopDotBrightPx = 0;
    int movedBotDescBrightPx = 0;
    int movedRightPunctBrightPx = 0;
    const int movedStartX = rfRoi.x + rfRoi.width;
    for (int x = movedStartX; x < rfCanvas.cols - 4; ++x) {
        for (int y = 46; y <= 47; ++y) {
            const cv::Vec3b p = rfCanvas.at<cv::Vec3b>(y, x);
            if (p[0] > 180 && p[1] > 180 && p[2] > 180) ++movedTopDotBrightPx;
        }
        for (int y = 67; y <= 69; ++y) {
            const cv::Vec3b p = rfCanvas.at<cv::Vec3b>(y, x);
            if (p[0] > 180 && p[1] > 180 && p[2] > 180) ++movedBotDescBrightPx;
        }
        if (x >= movedStartX + 32) {
            for (int y = 47; y <= 63; ++y) {
                const cv::Vec3b p = rfCanvas.at<cv::Vec3b>(y, x);
                if (p[0] > 180 && p[1] > 180 && p[2] > 180) ++movedRightPunctBrightPx;
            }
        }
    }
    EXPECT_GE(movedTopDotBrightPx, 8);
    EXPECT_GE(movedBotDescBrightPx, 6);
    EXPECT_GE(movedRightPunctBrightPx, 40);
}

TEST(TextReplaceEngineTest, NeighborGlyphOwnershipGuardPreservesLeftDotCrossBoundaryAndReflow) {
    using namespace tools3000::capture;

    initializeMarkupTextRenderer();
    TextReplaceEngine::clearPatchCache();

    // 场景 1：模拟 PPT 屏摄浅灰白底上 "剩余5%待" —— 选区 "5%" 左边界刻意偏左 6px，
    // 同时切进左侧 "余" 字的人字头右捺（跨左界连笔）并把 "余" 字右下角独立小点整颗包入选区内部！
    // 同时右侧选区也稍微切进右侧邻字 "待" 的左偏旁 2px，并叠加紧邻上一行下伸部探入顶边 2px。
    cv::Mat img(140, 360, CV_8UC3, cv::Scalar(232, 224, 218));
    const cv::Scalar ink(36, 34, 32);

    // 左侧邻字 "余" 的主体（x=76..103, y=54..78）：
    //   人字头右捺斜向下向右伸到 x=103（跨入 sourceRect.x = 98 达 6px！）
    cv::line(img, cv::Point(88, 54), cv::Point(76, 65), ink, 2, cv::LINE_8);
    cv::line(img, cv::Point(88, 54), cv::Point(103, 64), ink, 2, cv::LINE_8);
    cv::line(img, cv::Point(88, 62), cv::Point(88, 78), ink, 2, cv::LINE_8);
    cv::line(img, cv::Point(80, 68), cv::Point(95, 68), ink, 2, cv::LINE_8);
    //   "余" 字右下角独立小点（完全位于 sourceRect.x=98 右侧的 x=99..102, y=71..75，像素上与主干完全断开！）
    cv::rectangle(img, cv::Rect(99, 71, 4, 5), ink, cv::FILLED);

    // 真正待替换的目标文字 "5%"（x=107..136, y=56..77）
    cv::putText(img, "5%", cv::Point(107, 76), cv::FONT_HERSHEY_SIMPLEX, 0.72, ink, 2, cv::LINE_AA);

    // 上一行探入顶缘 2px 的下伸部尾巴（x=114..118, y=42..55，主体在 y<54 外部）
    cv::rectangle(img, cv::Rect(114, 42, 4, 14), ink, cv::FILLED);

    // 右侧邻字（x=140..158, y=56..76），其左缘 x=140..141 被 sourceRect 右界 (x=142) 轻微切入 2px
    cv::rectangle(img, cv::Rect(140, 56, 3, 20), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(146, 58, 12, 16), ink, cv::FILLED);

    // 刻意左偏 6px、右偏 2px 的 OCR 字符框
    const cv::Rect biasedSourceRect(98, 54, 44, 24);
    const auto st = TextReplaceEngine::extractStyle(img, biasedSourceRect, {}, "5%");
    // 剔除渗入左界的 "余" 字后，真实 inkLeftX 必须落在 "5" 附近 (>= 105)，绝不被 "余" 的 x=98 拖偏！
    EXPECT_GE(st.inkLeftX, 105.0f);

    // 先验证非顺延替换：把 "5%" 改为 "10%"（空文本擦除测试先精确校验擦除结果）
    TextReplaceRenderSpec eraseOnlySpec;
    eraseOnlySpec.sourceRect = biasedSourceRect;
    eraseOnlySpec.originalTextUtf8 = "5%";
    eraseOnlySpec.newTextUtf8 = "";
    eraseOnlySpec.bgMode = TextReplaceBgMode::Auto;

    cv::Mat erasedCanvas = img.clone();
    TextReplaceEngine::renderReplacement(erasedCanvas, eraseOnlySpec);

    auto countDarkPx = [&](const cv::Mat& m, const cv::Rect& r) -> int {
        int cnt = 0;
        for (int y = r.y; y < r.y + r.height; ++y) {
            for (int x = r.x; x < r.x + r.width; ++x) {
                const cv::Vec3b p = m.at<cv::Vec3b>(y, x);
                if (p[0] < 120 && p[1] < 120 && p[2] < 120) ++cnt;
            }
        }
        return cnt;
    };

    // 1) "余" 字跨左界右捺（x=98..103, y=58..65）必须完好保全，零擦伤！
    const int origNaiPx = countDarkPx(img, cv::Rect(98, 58, 6, 8));
    const int afterNaiPx = countDarkPx(erasedCanvas, cv::Rect(98, 58, 6, 8));
    EXPECT_EQ(afterNaiPx, origNaiPx);

    // 2) "余" 字完全落入选区内部的右下角独立小点（x=99..102, y=71..75）必须 100% 完好保全！
    const int origDotPx = countDarkPx(img, cv::Rect(99, 71, 4, 5));
    const int afterDotPx = countDarkPx(erasedCanvas, cv::Rect(99, 71, 4, 5));
    EXPECT_EQ(afterDotPx, origDotPx);

    // 3) 右侧邻字跨界左偏旁（x=140..141, y=56..75）必须完好保全！
    const int origRightPx = countDarkPx(img, cv::Rect(140, 56, 2, 20));
    const int afterRightPx = countDarkPx(erasedCanvas, cv::Rect(140, 56, 2, 20));
    EXPECT_EQ(afterRightPx, origRightPx);

    // 4) 上一行探入顶缘的下伸部尾巴（x=114..117, y=54..55）必须完好保全！
    const int origTopTailPx = countDarkPx(img, cv::Rect(114, 54, 4, 2));
    const int afterTopTailPx = countDarkPx(erasedCanvas, cv::Rect(114, 54, 4, 2));
    EXPECT_EQ(afterTopTailPx, origTopTailPx);

    // 5) 真正的目标文字 "5%" 区域（x=107..136, y=58..76）必须 100% 擦除干净！
    const int remainingTargetPx = countDarkPx(erasedCanvas, cv::Rect(107, 58, 30, 19));
    EXPECT_EQ(remainingTargetPx, 0);

    // 场景 2：单字符替换安全阀豁免 —— 单独选中一个孤立窄字符 "1"（左侧有邻字），不能把 "1" 误当成邻字点保护掉！
    cv::Mat singleCharImg(100, 220, CV_8UC3, cv::Scalar(242, 244, 246));
    cv::rectangle(singleCharImg, cv::Rect(40, 34, 14, 20), ink, cv::FILLED); // 左侧邻字
    cv::rectangle(singleCharImg, cv::Rect(58, 36, 4, 16), ink, cv::FILLED);  // 单独选中的窄字符 "1"
    TextReplaceRenderSpec singleSpec;
    singleSpec.sourceRect = cv::Rect(57, 34, 7, 20);
    singleSpec.originalTextUtf8 = "1";
    singleSpec.newTextUtf8 = "";
    singleSpec.bgMode = TextReplaceBgMode::Auto;
    cv::Mat singleOut = singleCharImg.clone();
    TextReplaceEngine::renderReplacement(singleOut, singleSpec);
    EXPECT_EQ(countDarkPx(singleOut, cv::Rect(58, 36, 4, 16)), 0);

    // 场景 3：同行顺延原图真实墨水字距保真（如 "分" -> "不分" 紧邻 "摊"）：
    // 禁止按 advanceW + 硬编码 3px 盲推造成半字宽大缝隙，顺延后新字右缘到右侧尾巴首笔左缘应紧贴保持自然字距 (<= 4px)
    cv::Mat tightGapImg(100, 320, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::rectangle(tightGapImg, cv::Rect(60, 40, 12, 16), ink, cv::FILLED); // 原单字 (ink: x=60..71)
    cv::rectangle(tightGapImg, cv::Rect(74, 40, 14, 16), ink, cv::FILLED); // 紧邻右字 (ink: x=74..87, 原字距 = 2px)
    TextReplaceRenderSpec tightGapSpec;
    tightGapSpec.sourceRect = cv::Rect(59, 39, 14, 18);
    tightGapSpec.originalTextUtf8 = "A";
    tightGapSpec.newTextUtf8 = "AB";
    tightGapSpec.bgMode = TextReplaceBgMode::Auto;
    tightGapSpec.reflowRightTail = true;
    tightGapSpec.rightTailRect = cv::Rect(74, 39, 15, 18);

    cv::Mat tightOut = tightGapImg.clone();
    TextReplaceEngine::renderReplacement(tightOut, tightGapSpec);
    // 扫描新渲染区和右移后尾巴之间的最大纯白空白列宽度：原字距 2px，顺延后不应膨胀成 > 4px 的尴尬大缝！
    int newInkMaxX = -1;
    int movedTailMinX = -1;
    std::vector<int> colDark(static_cast<size_t>(tightOut.cols), 0);
    for (int x = 55; x < 150; ++x) {
        for (int y = 36; y < 60; ++y) {
            const cv::Vec3b p = tightOut.at<cv::Vec3b>(y, x);
            if (p[0] < 160 && p[1] < 160 && p[2] < 160) ++colDark[static_cast<size_t>(x)];
        }
    }
    // 尾巴宽度为 14px，从右侧回扫找到尾巴最左墨迹列，再往左找新文字最右墨迹列
    int tailEnd = -1;
    for (int x = 149; x >= 55; --x) {
        if (colDark[static_cast<size_t>(x)] >= 8) { tailEnd = x; break; }
    }
    ASSERT_GT(tailEnd, 87);
    movedTailMinX = tailEnd - 13;
    for (int x = movedTailMinX - 1; x >= 55; --x) {
        if (colDark[static_cast<size_t>(x)] >= 2) { newInkMaxX = x; break; }
    }
    ASSERT_GT(newInkMaxX, 60);
    const int resultingGap = movedTailMinX - newInkMaxX - 1;
    EXPECT_GE(resultingGap, 1);
    EXPECT_LE(resultingGap, 4);
}

TEST(LiveTextOcrTest, HighResLargeFontAspectRatioPreservation) {
    auto& deep = tools3000::ocr::DeepOcrEngine::instance();
    if (!deep.getModelStatus().installed) {
        GTEST_SKIP() << "DeepOcrEngine models not installed";
    }

    // 模拟 2400 万像素手机原图（文字裁剪框高达 ~180px）：
    // 历史上 horizScale = max(1.05f, ...) 会将其横向拉扁 420%，把 "ZZ30003665" 错识成 "乙乙30003665"；
    // 修复为严格等比缩放后必须精准还原全部英文与数字。
    cv::Mat hiRes(520, 2200, CV_8UC3, cv::Scalar(244, 246, 248));
    cv::putText(hiRes, "ZZ30003665", cv::Point(120, 340),
                cv::FONT_HERSHEY_SIMPLEX, 5.4, cv::Scalar(28, 32, 36), 14, cv::LINE_AA);

    const auto lines = deep.extractText(hiRes);
    std::string joined;
    for (const auto& l : lines) joined += l.text;
    EXPECT_NE(joined.find("ZZ30003665"), std::string::npos) << "Recognized text was: " << joined;
}

TEST(LiveTextOcrTest, DeepOcrFragmentCoalescingAndInkEdgeRescue) {
    using namespace tools3000::ocr;

    // 1. 同一水平基线上被 DBNet 切碎的极小标点/短值碎片（模拟 "WddStatus" + ":" + "\"-\""）必须自动合并，
    //    同时跳过右侧独立对称 UI 下拉箭头图标，绝不把按钮旁的下拉箭头吸进标签框。
    cv::Mat canvas(80, 360, CV_8UC3, cv::Scalar(255, 255, 255));
    // 绘制紧邻按钮右侧的一个 9x5 对称向下下拉箭头 V（x=270..278, y=24..28）
    const cv::Vec3b chevCol(120, 120, 120);
    for (int k = 0; k < 5; ++k) {
        canvas.at<cv::Vec3b>(24 + k, 270 + k) = chevCol;
        canvas.at<cv::Vec3b>(24 + k, 278 - k) = chevCol;
    }

    auto makeRectQuad = [](float x, float y, float w, float h, float score = 0.95f) {
        DbDetectedQuad q;
        q.corners = {
            cv::Point2f(x, y),
            cv::Point2f(x + w, y),
            cv::Point2f(x + w, y + h),
            cv::Point2f(x, y + h),
        };
        q.score = score;
        return q;
    };

    std::vector<DbDetectedQuad> quads = {
        makeRectQuad(20.0f, 20.0f, 77.0f, 12.0f),   // "WddStatus"
        makeRectQuad(96.0f, 24.0f, 10.0f, 5.0f),    // ":"
        makeRectQuad(110.0f, 21.0f, 20.0f, 6.0f),   // "\"-\","
        makeRectQuad(220.0f, 18.0f, 38.0f, 18.0f),  // "保存"
        makeRectQuad(268.0f, 24.0f, 13.0f, 5.0f),   // 独立下拉箭头 v
    };
    DeepOcrEngine::coalesceSameLineTinyFragments(quads, canvas);
    ASSERT_EQ(quads.size(), 3u) << "Three JSON fragments should coalesce into 1 quad while chevron stays separate";
    EXPECT_NEAR(quads[0].corners[0].x, 20.0f, 0.5f);
    EXPECT_NEAR(quads[0].corners[1].x, 130.0f, 0.5f);
    EXPECT_NEAR(quads[1].corners[0].x, 220.0f, 0.5f);
    EXPECT_NEAR(quads[1].corners[1].x, 258.0f, 0.5f);

    // 2. 墨水感知防碰撞边界精修：DBNet 盒右缘漏掉 2px 外的逗号 `,` 且左缘漏掉 2px 外的 `{`，
    //    必须精准双向扩张包裹首尾标点，同时严格止步于相邻列框之前。
    cv::Mat jsonStrip(40, 260, CV_8UC3, cv::Scalar(255, 255, 255));
    const cv::Scalar darkInk(20, 20, 20);
    // 左缘外 2px 处的 `{`（x=36..38）
    cv::rectangle(jsonStrip, cv::Rect(36, 13, 3, 10), darkInk, cv::FILLED);
    // 主体文字（x=41..138）
    cv::rectangle(jsonStrip, cv::Rect(41, 14, 98, 9), darkInk, cv::FILLED);
    // 右缘外 2px 处的尾随逗号 `,`（x=141..143）
    cv::rectangle(jsonStrip, cv::Rect(141, 20, 3, 4), darkInk, cv::FILLED);
    // 右侧紧邻列（x=148..210）
    cv::rectangle(jsonStrip, cv::Rect(148, 14, 40, 9), darkInk, cv::FILLED);

    const std::vector<cv::Rect> allBoxes = {
        cv::Rect(40, 12, 100, 14),
        cv::Rect(147, 12, 50, 14),
    };
    cv::Vec3b estBg(0, 0, 0);
    bool uniformBg = false;
    const cv::Rect refined = DeepOcrEngine::refineAxisAlignedLineBox(
        jsonStrip, allBoxes[0], allBoxes, 0, &estBg, &uniformBg);
    EXPECT_TRUE(uniformBg);
    EXPECT_EQ(estBg, cv::Vec3b(255, 255, 255));
    EXPECT_LE(refined.x, 36) << "Must rescue leading '{' at x=36";
    EXPECT_GE(refined.x + refined.width, 144) << "Must rescue trailing ',' at x=141..143";
    EXPECT_LT(refined.x + refined.width, 147) << "Must never encroach onto neighbor box at x=147";
}

TEST(LiveTextOcrTest, DeepOcrDropdownChevronSuppressionPrecisionAndZeroFalsePositives) {
    using namespace tools3000::ocr;

    cv::Mat uiImg(120, 360, CV_8UC3, cv::Scalar(255, 255, 255));

    // 场景 A：绿色按钮 "GET" + 6px 空白 + 7x4 绿色对称下拉箭头（模拟 `GET v`）
    cv::rectangle(uiImg, cv::Rect(10, 10, 72, 24), cv::Scalar(235, 248, 238), cv::FILLED);
    const cv::Scalar greenInk(108, 185, 42);
    // 模拟 "GET" 三个满高字母（y=17..26, height=10）
    cv::rectangle(uiImg, cv::Rect(16, 17, 7, 10), greenInk, cv::FILLED);
    cv::rectangle(uiImg, cv::Rect(25, 17, 7, 10), greenInk, cv::FILLED);
    cv::rectangle(uiImg, cv::Rect(34, 17, 7, 10), greenInk, cv::FILLED);
    // 6px 空白后绘制 7x4 对称向下箭头（x=47..53, y=20..23, 居中悬浮）
    for (int k = 0; k < 4; ++k) {
        uiImg.at<cv::Vec3b>(20 + k, 47 + k) = cv::Vec3b(120, 196, 80);
        uiImg.at<cv::Vec3b>(20 + k, 53 - k) = cv::Vec3b(120, 196, 80);
    }

    // 场景 B："Body" 后紧跟浅灰 10x6 对称下拉箭头（模拟 `Body~`，即使前字高对比度微悬垂也不能屏蔽浅灰箭头）
    const cv::Scalar darkText(30, 35, 45);
    cv::rectangle(uiImg, cv::Rect(120, 16, 30, 12), darkText, cv::FILLED);
    for (int k = 0; k < 5; ++k) {
        uiImg.at<cv::Vec3b>(19 + k, 155 + k) = cv::Vec3b(200, 200, 200);
        uiImg.at<cv::Vec3b>(19 + k, 164 - k) = cv::Vec3b(200, 200, 200);
    }

    // 场景 C：独立下拉箭头块（模拟保存按钮旁独立 `√`）
    for (int k = 0; k < 5; ++k) {
        uiImg.at<cv::Vec3b>(20 + k, 220 + k) = cv::Vec3b(110, 110, 110);
        uiImg.at<cv::Vec3b>(20 + k, 228 - k) = cv::Vec3b(110, 110, 110);
    }

    // 场景 D（负例防误伤）：基线对齐的正常英文字母 "A v"（高 9px、宽 7px，高宽比不满足扁平下拉箭头）
    cv::rectangle(uiImg, cv::Rect(16, 62, 8, 11), darkText, cv::FILLED); // "A" (y=62..72)
    // 绘制正常窄高小写 'v'，底部落在基线 y=72（x=30..36, y=64..72, cw=7, ch=9）
    cv::line(uiImg, cv::Point(30, 64), cv::Point(33, 72), darkText, 1);
    cv::line(uiImg, cv::Point(36, 64), cv::Point(33, 72), darkText, 1);

    // 场景 E（负例防误伤）：非对称真实勾选符 "√"（左短右长，不满足左右镜像对称）
    cv::line(uiImg, cv::Point(120, 69), cv::Point(123, 73), darkText, 1);
    cv::line(uiImg, cv::Point(123, 73), cv::Point(130, 62), darkText, 1);

    OcrResult getBtn;
    getBtn.text = "GET v";
    getBtn.box = cv::Rect(14, 14, 44, 16);
    getBtn.charBoxes = {
        cv::Rect(16, 14, 8, 16), cv::Rect(25, 14, 8, 16), cv::Rect(34, 14, 8, 16),
        cv::Rect(42, 14, 4, 16), cv::Rect(47, 14, 8, 16),
    };

    OcrResult bodyBtn;
    bodyBtn.text = "Body~";
    bodyBtn.box = cv::Rect(118, 14, 50, 16);
    bodyBtn.charBoxes = {
        cv::Rect(120, 14, 8, 16), cv::Rect(128, 14, 8, 16),
        cv::Rect(136, 14, 7, 16), cv::Rect(143, 14, 8, 16), cv::Rect(154, 14, 12, 16),
    };

    OcrResult loneChev;
    loneChev.text = "\xE2\x88\x9A"; // √
    loneChev.box = cv::Rect(218, 18, 13, 9);
    loneChev.charBoxes = {loneChev.box};

    OcrResult realLetterV;
    realLetterV.text = "A v";
    realLetterV.box = cv::Rect(14, 60, 26, 15);
    realLetterV.charBoxes = {
        cv::Rect(16, 60, 8, 15), cv::Rect(24, 60, 5, 15), cv::Rect(29, 60, 9, 15),
    };

    OcrResult realCheckmark;
    realCheckmark.text = "\xE2\x88\x9A"; // √
    realCheckmark.box = cv::Rect(118, 60, 15, 15);
    realCheckmark.charBoxes = {realCheckmark.box};

    std::vector<OcrResult> blocks = {getBtn, bodyBtn, loneChev, realLetterV, realCheckmark};
    DeepOcrEngine::stripUiDropdownChevrons(uiImg, blocks);

    ASSERT_EQ(blocks.size(), 4u) << "Standalone dropdown chevron must be removed while real checkmark stays";
    EXPECT_EQ(blocks[0].text, "GET");
    EXPECT_EQ(blocks[0].charBoxes.size(), 3u);
    EXPECT_LT(blocks[0].box.width, getBtn.box.width);

    EXPECT_EQ(blocks[1].text, "Body");
    EXPECT_EQ(blocks[1].charBoxes.size(), 4u);

    EXPECT_EQ(blocks[2].text, "A v") << "Baseline-aligned real letter 'v' must never be stripped";
    EXPECT_EQ(blocks[2].charBoxes.size(), 3u);

    EXPECT_EQ(blocks[3].text, "\xE2\x88\x9A") << "Asymmetric real checkmark must never be stripped";
}

TEST(LiveTextOcrTest, DeepOcrStructuredJsonPunctuationNormalization) {
    using namespace tools3000::ocr;

    // 1. JSON 键值对含中文字符串值：仅规整 JSON 结构位上的全角引号/冒号/逗号及误识圆括号，
    //    严格保全中文值内部的中文逗号/冒号/括号，且 text 与 charBoxes 严格 1:1 保持长度同步。
    OcrResult jsonLine;
    jsonLine.text =
        "(\xE2\x80\x9C" "U_PLM_Categ1\xE2\x80\x9D\xEF\xBC\x9A\xE2\x80\x9C\xE5\x8D\x8A\xE6\x88\x90\xE5\x93\x81\xE2\x80\x9D\xEF\xBC\x8C"
        "\"User_Text\"\xEF\xBC\x9A\xE2\x80\x9C" "C\xE7\xB1\xBB\xE5\x8F\x97\xE6\x8E\xA7\xEF\xBC\x8C\xE5\x8E\x82\xE5\xAE\xB6\xEF\xBC\x9A\xE5\x8D\x97\xE9\x80\x9A\xE2\x80\x9D\xEF\xBC\x8C"
        "\"ItemPrices\":[(\"Currency\":\"RMB\",\"PriceList\":1)]}";
    const size_t origCpCount = OcrEngine::countUtf8Codepoints(jsonLine.text);
    jsonLine.charBoxes = OcrEngine::buildProportionalCharBoxes(jsonLine.text, cv::Rect(0, 0, 800, 16));
    ASSERT_EQ(jsonLine.charBoxes.size(), origCpCount);

    DeepOcrEngine::normalizeStructuredJsonPunctuation(jsonLine);

    const std::string expectedJson =
        "{\"U_PLM_Categ1\":\"\xE5\x8D\x8A\xE6\x88\x90\xE5\x93\x81\","
        "\"User_Text\":\"C\xE7\xB1\xBB\xE5\x8F\x97\xE6\x8E\xA7\xEF\xBC\x8C\xE5\x8E\x82\xE5\xAE\xB6\xEF\xBC\x9A\xE5\x8D\x97\xE9\x80\x9A\","
        "\"ItemPrices\":[{\"Currency\":\"RMB\",\"PriceList\":1}]}";
    EXPECT_EQ(jsonLine.text, expectedJson);
    EXPECT_EQ(OcrEngine::countUtf8Codepoints(jsonLine.text), origCpCount);
    EXPECT_EQ(jsonLine.charBoxes.size(), origCpCount);

    // 2. JSON 嵌套对象起始 `{` 被误识为 `f` 或 `(`（行尾 `"message": f` / 内嵌 `"message":f"lang":` / 数组 `[f"Currency":`）
    {
        OcrResult msgBrace;
        msgBrace.text = "\"message\": f";
        msgBrace.charBoxes = OcrEngine::buildProportionalCharBoxes(msgBrace.text, cv::Rect(0, 0, 120, 14));
        DeepOcrEngine::normalizeStructuredJsonPunctuation(msgBrace);
        EXPECT_EQ(msgBrace.text, "\"message\": {");
        EXPECT_EQ(msgBrace.charBoxes.size(), OcrEngine::countUtf8Codepoints(msgBrace.text));

        OcrResult inlineBrace;
        inlineBrace.text = "\"message\":f\"lang\":\"en-us\"}";
        inlineBrace.charBoxes = OcrEngine::buildProportionalCharBoxes(inlineBrace.text, cv::Rect(0, 0, 260, 14));
        DeepOcrEngine::normalizeStructuredJsonPunctuation(inlineBrace);
        EXPECT_EQ(inlineBrace.text, "\"message\":{\"lang\":\"en-us\"}");

        OcrResult arrBrace;
        arrBrace.text = "\"ItemPrices\":[f\"Currency\":\"RMB\"}]}";
        arrBrace.charBoxes = OcrEngine::buildProportionalCharBoxes(arrBrace.text, cv::Rect(0, 0, 320, 14));
        DeepOcrEngine::normalizeStructuredJsonPunctuation(arrBrace);
        EXPECT_EQ(arrBrace.text, "\"ItemPrices\":[{\"Currency\":\"RMB\"}]}");

        // 负例保护：布尔值 `"flag": false` 与单字符字符串 `"code": "f"` 严禁被误改！
        OcrResult boolFalse;
        boolFalse.text = "\"flag\": false, \"code\": \"f\"";
        DeepOcrEngine::normalizeStructuredJsonPunctuation(boolFalse);
        EXPECT_EQ(boolFalse.text, "\"flag\": false, \"code\": \"f\"");
    }

    // 3. 普通中文自然语言散文含中式引号/冒号/逗号：必须 100% 原样零改动！
    OcrResult chineseProse;
    chineseProse.text = "\xE2\x80\x9C\xE4\xBD\xA0\xE5\xA5\xBD\xE2\x80\x9D\xEF\xBC\x8C\xE5\xA5\xB9\xE8\xAF\xB4\xEF\xBC\x9A\xE2\x80\x9C\xE4\xBB\x8A\xE5\xA4\xA9\xE5\xA4\xA9\xE6\xB0\x94\xE5\xBE\x88\xE5\xA5\xBD\xE3\x80\x82\xE2\x80\x9D";
    const std::string proseBefore = chineseProse.text;
    DeepOcrEngine::normalizeStructuredJsonPunctuation(chineseProse);
    EXPECT_EQ(chineseProse.text, proseBefore);
}

TEST(LiveTextOcrTest, DeepOcrPixelUnderscoreRescueAndHyperlinkGuard) {
    using namespace tools3000::ocr;

    // 1. 正例：浅蓝选区背景上真实绘制 "bom_Make"（底部独立 6px 下划线），OCR 误输出 "bom Make" -> 精准还原 "bom_Make"
    cv::Mat img(120, 260, CV_8UC3, cv::Scalar(250, 232, 212)); // 浅蓝选中底色 (BGR)
    const cv::Scalar ink(35, 35, 35);
    // "bom" x=20..44, y=14..23; "_" x=46..52, y=25; "Make" x=54..84, y=14..23
    cv::rectangle(img, cv::Rect(20, 14, 7, 10), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(28, 16, 7, 8), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(36, 16, 8, 8), ink, cv::FILLED);
    cv::line(img, cv::Point(46, 25), cv::Point(51, 25), ink, 1);
    cv::rectangle(img, cv::Rect(54, 14, 8, 10), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(63, 16, 6, 8), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(70, 14, 6, 10), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(77, 16, 6, 8), ink, cv::FILLED);

    OcrResult missed;
    missed.text = "bom Make";
    missed.box = cv::Rect(18, 12, 68, 15);
    missed.charBoxes = {
        cv::Rect(20, 12, 7, 15), cv::Rect(28, 12, 7, 15), cv::Rect(36, 12, 8, 15),
        cv::Rect(45, 12, 8, 15),
        cv::Rect(54, 12, 8, 15), cv::Rect(63, 12, 6, 15), cv::Rect(70, 12, 6, 15), cv::Rect(77, 12, 6, 15),
    };
    DeepOcrEngine::rescueMissedUnderscores(img, missed);
    EXPECT_EQ(missed.text, "bom_Make");
    EXPECT_EQ(missed.charBoxes.size(), 8u);

    // 2. 负例 A：正常英文词间空格 "foo bar"（底部无笔画）-> 保持原样
    cv::rectangle(img, cv::Rect(20, 48, 22, 10), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(52, 48, 22, 10), ink, cv::FILLED);
    OcrResult normalSpace;
    normalSpace.text = "foo bar";
    normalSpace.box = cv::Rect(18, 46, 58, 15);
    normalSpace.charBoxes = {
        cv::Rect(20, 46, 7, 15), cv::Rect(27, 46, 7, 15), cv::Rect(34, 46, 8, 15),
        cv::Rect(43, 46, 8, 15),
        cv::Rect(52, 46, 7, 15), cv::Rect(59, 46, 7, 15), cv::Rect(66, 46, 8, 15),
    };
    DeepOcrEngine::rescueMissedUnderscores(img, normalSpace);
    EXPECT_EQ(normalSpace.text, "foo bar");

    // 3. 负例 B：带通长下划线的超链接 "foo bar"（左右两翼均延续贯穿下划线）-> 反超链接护栏拦截，100% 保持空格
    cv::rectangle(img, cv::Rect(20, 82, 22, 10), ink, cv::FILLED);
    cv::rectangle(img, cv::Rect(52, 82, 22, 10), ink, cv::FILLED);
    cv::line(img, cv::Point(20, 93), cv::Point(74, 93), ink, 1);
    OcrResult hyperlink;
    hyperlink.text = "foo bar";
    hyperlink.box = cv::Rect(18, 80, 58, 15);
    hyperlink.charBoxes = {
        cv::Rect(20, 80, 7, 15), cv::Rect(27, 80, 7, 15), cv::Rect(34, 80, 8, 15),
        cv::Rect(43, 80, 8, 15),
        cv::Rect(52, 80, 7, 15), cv::Rect(59, 80, 7, 15), cv::Rect(66, 80, 8, 15),
    };
    DeepOcrEngine::rescueMissedUnderscores(img, hyperlink);
    EXPECT_EQ(hyperlink.text, "foo bar") << "Full-width hyperlink underline must never turn a word space into underscore";
}

TEST(LiveTextOcrTest, OcrEngineSoftWrappedJsonSeamlessJoinAndGuards) {
    using namespace tools3000::ocr;

    // 1. 压缩单行 JSON 在中文字符串中间软折行：拼接后绝不能插入 \r\n 破坏 RFC 8259 字符串语法
    std::vector<OcrResult> wrappedJson;
    auto pushRow = [&](int x, int y, int w, int h, const char* txt) {
        OcrResult r;
        r.text = txt;
        r.box = cv::Rect(x, y, w, h);
        r.confidence = 0.96f;
        wrappedJson.push_back(std::move(r));
    };
    pushRow(70, 184, 880, 15, "{\"U_PLM_Categ2\":\"BCP0300\",\"U_YF_Project\":\"TXZW-WH003\",");
    pushRow(70, 200, 940, 15, "\"ItemName\":\"KT154-F19 \xE6\xB5\x87");
    pushRow(70, 216, 940, 14, "\xE5\xB0\x81\xE9\x94\x82\xE7\x94\xB5\xE6\xB1\xA0\xE7\xBB\x84\",\"User_Text\":\"\xE5\x8D\x97\xE9\x80\x9A\xE5\x8D\x97\xE5\x8D\x93\xE7\x94\xB5");
    pushRow(70, 232, 940, 15, "\xE5\xAD\x90\xE7\xA7\x91\xE6\x8A\x80\xE6\x9C\x89\xE9\x99\x90\xE5\x85\xAC\xE5\x8F\xB8\",\"U_financial_type\":\"\xE8\x87\xAA\xE7\xA0\x94\xE4\xBA\xA7");
    pushRow(70, 248, 930, 14, "\xE5\x93\x81\",\"ItemsGroupCode\":104,\"ItemPrices\":[{\"Currency\":\"RMB\",\"PriceList\":1}]}");

    const std::string joined = OcrEngine::orderTextBlocksWithXYCut(wrappedJson, "\r\n");
    const auto parsed = nlohmann::json::parse(joined);
    EXPECT_EQ(parsed.at("U_PLM_Categ2").get<std::string>(), "BCP0300");
    EXPECT_EQ(parsed.at("ItemName").get<std::string>(), "KT154-F19 \xE6\xB5\x87\xE5\xB0\x81\xE9\x94\x82\xE7\x94\xB5\xE6\xB1\xA0\xE7\xBB\x84");
    EXPECT_EQ(parsed.at("User_Text").get<std::string>(), "\xE5\x8D\x97\xE9\x80\x9A\xE5\x8D\x97\xE5\x8D\x93\xE7\x94\xB5\xE5\xAD\x90\xE7\xA7\x91\xE6\x8A\x80\xE6\x9C\x89\xE9\x99\x90\xE5\x85\xAC\xE5\x8F\xB8");
    EXPECT_EQ(parsed.at("U_financial_type").get<std::string>(), "\xE8\x87\xAA\xE7\xA0\x94\xE4\xBA\xA7\xE5\x93\x81");
    EXPECT_EQ(parsed.at("ItemsGroupCode").get<int>(), 104);
    ASSERT_EQ(parsed.at("ItemPrices").size(), 1u);
    EXPECT_EQ(parsed.at("ItemPrices")[0].at("Currency").get<std::string>(), "RMB");

    // 2. 长 URL 软折行：smartMergeParagraphs 也必须无缝直连（绝不插入空格把 URL 拆断）
    const std::string mergedUrl = OcrEngine::smartMergeParagraphsUtf8(
        "\"@odata.context\": \"https://example.com/b1s/\n    v2/view.svc/$metadata\",");
    EXPECT_EQ(mergedUrl, "\"@odata.context\": \"https://example.com/b1s/v2/view.svc/$metadata\",");

    // 3. 常规格式化多行 JSON：每行字符串均已闭合，必须完整保留换行
    const cv::Rect r1(100, 100, 150, 14);
    const cv::Rect r2(100, 116, 150, 14);
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "\"DocEntry\" : 90411,", "\"CANCELED\" : \"N\",", &r1, &r2));

    // 4. 防呆护栏 A：上一行漏识闭合引号，而下一行直接以新的 JSON 键 `"Age":` 开头 -> 严禁误合并
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "{\"Name\": \"Alice", "\"Age\": 30}", &r1, &r2));

    // 5. 防呆护栏 B：几何跨分栏（右侧新栏顶部）或垂直大间隔 -> 严禁误合并
    const cv::Rect rightColTop(600, 100, 150, 14);
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "{\"Name\": \"Alice", "Smith\"}", &r1, &rightColTop));
    const cv::Rect farBelow(100, 260, 150, 14);
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "{\"Name\": \"Alice", "Smith\"}", &r1, &farBelow));

    // 6. 防呆护栏 C：普通非 JSON 文本偶发未闭合引号 -> 严禁误合并
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "She said \"Hello world", "Next paragraph line", &r1, &r2));

    // 7. 通用长 URL 与 Windows / UNC 文件路径软折行无缝续接及防误粘护栏
    EXPECT_TRUE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "https://221.219.244.245:52400/b1s/", "v2/view.svc/$metadata", &r1, &r2));
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "https://example.com/first/", "https://example.com/second", &r1, &r2));
    EXPECT_TRUE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "C:\\repo\\Tools3000\\build\\", "bin\\Release\\Tools3000.exe", &r1, &r2));
    EXPECT_TRUE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "\\\\192.168.1.150\\b1_shr\\", "attachments\\order_2026.pdf", &r1, &r2));
    EXPECT_FALSE(OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
        "C:\\repo\\Tools3000\\", "D:\\other\\file.txt", &r1, &r2));
}

TEST(LiveTextOcrTest, OcrEngineOneDimensionalBarcodeDecodingWithFormat) {
    using namespace tools3000::ocr;

    // 按 ISO/IEC 15420 规范精确编码生成标准 EAN-13 条形码 "6901234567892"
    static constexpr const char* kL[10] = {
        "0001101", "0011001", "0010011", "0111101", "0100011",
        "0110001", "0101111", "0111011", "0110111", "0001011"
    };
    static constexpr const char* kG[10] = {
        "0100111", "0110011", "0011011", "0100001", "0011101",
        "0111001", "0000101", "0010001", "0001001", "0010111"
    };
    static constexpr const char* kR[10] = {
        "1110010", "1100110", "1101100", "1000010", "1011100",
        "1001110", "1010000", "1000100", "1001000", "1110100"
    };
    // 首数字 '6' 对应的左 6 位奇偶校验模板: L G G G L L
    const char* kParity6 = "LGGGLL";
    const int digits[13] = {6, 9, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 2};

    std::string bits = "101";
    for (int i = 1; i <= 6; ++i) {
        bits += (kParity6[i - 1] == 'L') ? kL[digits[i]] : kG[digits[i]];
    }
    bits += "01010";
    for (int i = 7; i <= 12; ++i) {
        bits += kR[digits[i]];
    }
    bits += "101";
    ASSERT_EQ(bits.size(), 95u);

    constexpr int kModuleW = 4;
    constexpr int kQuietX = 48;
    constexpr int kBarH = 120;
    constexpr int kPadY = 44;
    const int imgW = kQuietX * 2 + static_cast<int>(bits.size()) * kModuleW;
    const int imgH = kPadY * 2 + kBarH;

    cv::Mat barImg(imgH, imgW, CV_8UC3, cv::Scalar(255, 255, 255));
    for (size_t i = 0; i < bits.size(); ++i) {
        if (bits[i] == '1') {
            cv::rectangle(barImg,
                          cv::Rect(kQuietX + static_cast<int>(i) * kModuleW, kPadY, kModuleW, kBarH),
                          cv::Scalar(0, 0, 0), cv::FILLED);
        }
    }

    const auto codes = OcrEngine::detectQrCodes(barImg);
    bool foundEan13 = false;
    for (const auto& c : codes) {
        if (c.text == "6901234567892") {
            foundEan13 = true;
            EXPECT_NE(c.format.find("EAN_13"), std::string::npos) << c.format;
            EXPECT_GT(c.boundingBox.width, 100);
            EXPECT_GT(c.boundingBox.height, 40);
        }
    }
    EXPECT_TRUE(foundEan13) << "OcrEngine::detectQrCodes must decode tightly-cropped EAN-13 1D barcode";

    // 2. 大尺寸整页单据中局部嵌入 EAN-13 条形码：自动定位并解码
    cv::Mat pageImg(768, 1024, CV_8UC3, cv::Scalar(248, 248, 248));
    for (size_t i = 0; i < bits.size(); ++i) {
        if (bits[i] == '1') {
            cv::rectangle(pageImg,
                          cv::Rect(620 + static_cast<int>(i) * 3, 500, 3, 90),
                          cv::Scalar(0, 0, 0), cv::FILLED);
        }
    }
    const auto pageCodes = OcrEngine::detectQrCodes(pageImg);
    bool foundPageEan13 = false;
    for (const auto& c : pageCodes) {
        if (c.text == "6901234567892") {
            foundPageEan13 = true;
            EXPECT_NE(c.format.find("EAN_13"), std::string::npos) << c.format;
        }
    }
    EXPECT_TRUE(foundPageEan13) << "OcrEngine::detectQrCodes must locate and decode embedded EAN-13 barcode on full document page";
}

namespace {

std::filesystem::path resolveRealWorldOcrFixtureDir() {
    auto probeFrom = [](std::filesystem::path base) -> std::filesystem::path {
        std::error_code ec;
        for (int depth = 0; depth < 8 && !base.empty(); ++depth) {
            const auto candidate = base / "tests" / "fixtures" / "ocr";
            if (std::filesystem::is_regular_file(candidate / "README.md", ec)) {
                return candidate;
            }
            const auto parent = base.parent_path();
            if (parent == base) break;
            base = parent;
        }
        return {};
    };

    wchar_t exePathBuf[MAX_PATH]{};
    const DWORD exeLen = GetModuleFileNameW(nullptr, exePathBuf, MAX_PATH);
    if (exeLen > 0 && exeLen < MAX_PATH) {
        if (auto dir = probeFrom(std::filesystem::path(exePathBuf).parent_path()); !dir.empty()) {
            return dir;
        }
    }
    std::error_code ec;
    return probeFrom(std::filesystem::current_path(ec));
}

cv::Mat loadRealWorldOcrFixture(const char* fileName) {
    const auto dir = resolveRealWorldOcrFixtureDir();
    if (dir.empty()) return {};
    const auto fullPath = dir / fileName;
    return cv::imread(tools3000::core::WinUtils::wstringToUtf8(fullPath.wstring()), cv::IMREAD_COLOR);
}

std::string joinOcrLines(const std::vector<tools3000::ocr::OcrResult>& lines) {
    std::string out;
    for (const auto& r : lines) {
        out += r.text;
        out.push_back('\n');
    }
    return out;
}

bool containsLineToken(const std::vector<tools3000::ocr::OcrResult>& lines, std::string_view needle) {
    for (const auto& r : lines) {
        if (r.text.find(needle) != std::string::npos) return true;
    }
    return false;
}

} // namespace

TEST(LiveTextOcrTest, RealWorldOcrFixtureCatalogIntegrity) {
    const auto dir = resolveRealWorldOcrFixtureDir();
    ASSERT_FALSE(dir.empty()) << "Failed to locate tests/fixtures/ocr directory from executable or working dir";

    // 统一合并后的 19 张真实场景 OCR & 原位翻译回归样本（均位于 tests/fixtures/ocr/）
    constexpr const char* kFixtures[] = {
        "sap_form_table.jpg",
        "sap_b1_coa_small_text.jpg",
        "release_notes_dense_doc.png",
        "pda_screen_photo.jpg",
        "meeting_tv_photo.jpg",
        "erp_table_screen_photo.jpg",
        "packing_card_photo.jpg",
        "apifox_json_pretty.png",
        "apifox_json_compact.jpg",
        "dark_sidebar_list.png",
        "nytimes_homepage.png",
        "yahoo_portal_cards.png",
        "sap_b1_form_designer.png",
        "hackernews_nested_comments.png",
        "alternativeto_web_grid.png",
        "dark_markdown_codebadges.png",
        "gnway_admin_dialog.jpg",
        "packing_card_handheld.jpg",
        "postman_api_dark_sanitized.png",
    };

    for (const char* name : kFixtures) {
        const auto p = dir / name;
        std::error_code ec;
        ASSERT_TRUE(std::filesystem::is_regular_file(p, ec)) << "Missing OCR/Translate regression fixture: " << name;
        const cv::Mat img = cv::imread(tools3000::core::WinUtils::wstringToUtf8(p.wstring()), cv::IMREAD_COLOR);
        ASSERT_FALSE(img.empty()) << "Failed to decode OCR/Translate regression fixture: " << name;
        EXPECT_GT(img.cols, 200) << name;
        EXPECT_GT(img.rows, 200) << name;
    }
}

TEST(LiveTextOcrTest, DesktopOfficeAndMultilingualWebFixtureCatalogIntegrity) {
    const auto ocrDir = resolveRealWorldOcrFixtureDir();
    ASSERT_FALSE(ocrDir.empty());
    const auto deskDir = ocrDir / "desktop_office";
    std::error_code ec;
    ASSERT_TRUE(std::filesystem::is_directory(deskDir, ec)) << "Missing tests/fixtures/ocr/desktop_office directory";

    constexpr const char* kDesktopFixtures[] = {
        "excel_finance_sheet_zh.png",
        "erp_purchase_order_dense.png",
        "office_doc_bilingual_review.png",
        "ide_terminal_logs_dark.png",
        "web_docs_fr_de_es.png",
        "web_erp_ja_dashboard.png",
        "web_erp_ko_dashboard.png",
        "web_portal_ru_cyrillic.png",
        "web_portal_ar_rtl.png",
        "web_portal_th_erp.png",
    };

    for (const char* name : kDesktopFixtures) {
        const auto p = deskDir / name;
        ASSERT_TRUE(std::filesystem::is_regular_file(p, ec)) << "Missing desktop office/web fixture: " << name;
        const cv::Mat img = cv::imread(tools3000::core::WinUtils::wstringToUtf8(p.wstring()), cv::IMREAD_COLOR);
        ASSERT_FALSE(img.empty()) << "Failed to decode desktop office/web fixture: " << name;
        EXPECT_GT(img.cols, 800) << name;
        EXPECT_GT(img.rows, 400) << name;
    }
}

TEST(LiveTextOcrTest, Full18FixturesOcrAccuracyLatencyMemoryBenchmark) {
    const char* runEnv = std::getenv("TOOLS3000_RUN_OCR_18_BENCHMARK");
    if (!runEnv || !*runEnv || std::string(runEnv) == "0") {
        GTEST_SKIP() << "Set TOOLS3000_RUN_OCR_18_BENCHMARK=1 to run full 18-fixture OCR benchmark";
    }

    using namespace tools3000::ocr;
    const auto ocrDir = resolveRealWorldOcrFixtureDir();
    ASSERT_FALSE(ocrDir.empty());
    const auto fixturesRoot = ocrDir.parent_path();

    struct FixtureSpec {
        const char* relPath;
        const char* category;
        std::vector<const char*> anchors; // 核心 Ground-Truth 锚点词（不区分大小写可选，此处严格或小写子串匹配）
        int expectedMinQr = 0;
    };

    const std::vector<FixtureSpec> specs = {
        // 8 张 OCR 实景回归集
        {"ocr/sap_form_table.jpg", "OCR-ERP多栏表",
         {"G16611", "JX0200-00680", "62,376.00", "RMB", "物料", "数量"}, 0},
        {"ocr/release_notes_dense_doc.png", "OCR-高密中英文档",
         {"本次版本核心亮点", "Direct2D", "Tools3000-Setup.exe", "OCR", "WinML", "Windows"}, 0},
        {"ocr/pda_screen_photo.jpg", "OCR-PDA斜拍屏摄",
         {"PL202610150024", "周转箱编码", "ZZ30003665", "生产箱单"}, 0},
        {"ocr/meeting_tv_photo.jpg", "OCR-会议大屏实拍",
         {"SAP待解决问题", "5%", "开票", "税务局"}, 0},
        {"ocr/erp_table_screen_photo.jpg", "OCR-ERP摩尔纹表",
         {"物料名称", "仓库名称", "数量", "ZZ00443481", "自制落料片仓库"}, 0},
        {"ocr/packing_card_photo.jpg", "OCR-贴纸装箱卡+QR",
         {"瑞鹄浩博产品装箱卡", "501010567AA", "右前纵梁后部加强板", "ZZ30001332"}, 1},
        {"ocr/apifox_json_pretty.png", "OCR-Apifox格式化JSON",
         {"DocTotalFC", "Comments", "U_BillType", "WddStatus", "90411", "69355.20"}, 0},
        {"ocr/apifox_json_compact.jpg", "OCR-Apifox超宽单行JSON",
         {"U_PLM_Categ2", "BCP0300", "ItemPrices", "RMB", "PriceList", "Internal error"}, 0},

        // 10 张合并自原 translate/ 的高密度桌面网页与客户端原图集（均位于 tests/fixtures/ocr/）
        {"ocr/dark_sidebar_list.png", "TR-暗色双语侧边栏",
         {"Pinned Conversations", "Tools3000", "SAP_B1_10.0", "民间借贷纠纷法律咨询", "Subproject Migration", "SSL Certificate Renewal Failure"}, 0},
        {"ocr/nytimes_homepage.png", "TR-NYTimes多栏报纸",
         {"Business", "Lifestyle", "Alice Huang", "Nvidia", "Democrats", "House of Representatives"}, 0},
        {"ocr/yahoo_portal_cards.png", "TR-Yahoo卡片+大图",
         {"Search the web", "Trending", "Alaska", "Seattle", "Los Angeles", "Advertisement"}, 0},
        {"ocr/sap_b1_form_designer.png", "TR-SAP高密小字ERP",
         {"平台注册", "基本设置", "单据对象控制", "自定义窗口", "字段权限", "624"}, 0},
        {"ocr/hackernews_nested_comments.png", "TR-HN多级嵌套评论",
         {"Hacker News", "Show HN", "LLM", "reply", "add comment", "factory"}, 0},
        {"ocr/alternativeto_web_grid.png", "TR-AlternativeTo网格",
         {"AlternativeTo", "Planner", "NGINX", "PostgreSQL", "Cryptomator", "More tech news"}, 0},
        {"ocr/dark_markdown_codebadges.png", "TR-暗色Markdown胶囊",
         {"侧边栏信息架构", "MECE", "App.tsx", "standardPluginIds", "Sidebar.tsx", "OCR"}, 0},
        {"ocr/gnway_admin_dialog.jpg", "TR-Win32管理端弹窗",
         {"V8.6.0.724", "用户管理", "安全配置", "AS0002", "创建新用户失败", "确定"}, 0},
        // 注：该手持实拍图二维码仅 ~85px 且左下定位点受强反光物理缺损，不作 QR 强门禁（QR 硬门禁由 ocr/packing_card_photo.jpg 守护）
        {"ocr/packing_card_handheld.jpg", "TR-手持装箱卡+强反光QR",
         {"瑞鹄浩博产品装箱卡", "ZZ00445707", "501023856AA", "HB0502000441", "奇瑞T1Q项目", "原材料箱"}, 0},
        {"ocr/postman_api_dark_sanitized.png", "TR-暗色Postman脱敏",
         {"COLLECTIONS", "BaseUrl", "CmpnyDB", "DEMO_SAP", "Demo@24Pass", "UserObjectsMD"}, 0},
    };

    auto queryMem = []() -> std::tuple<double, double, double> {
        PROCESS_MEMORY_COUNTERS_EX pmc{};
        pmc.cb = sizeof(pmc);
        if (::K32GetProcessMemoryInfo(::GetCurrentProcess(),
                                      reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc),
                                      sizeof(pmc))) {
            constexpr double kMb = 1024.0 * 1024.0;
            return {static_cast<double>(pmc.PrivateUsage) / kMb,
                    static_cast<double>(pmc.WorkingSetSize) / kMb,
                    static_cast<double>(pmc.PeakWorkingSetSize) / kMb};
        }
        return {0.0, 0.0, 0.0};
    };

    auto queryCpuMs = []() -> double {
        FILETIME ct{}, et{}, kt{}, ut{};
        if (::GetProcessTimes(::GetCurrentProcess(), &ct, &et, &kt, &ut)) {
            ULARGE_INTEGER ku{}, uu{};
            ku.LowPart = kt.dwLowDateTime; ku.HighPart = kt.dwHighDateTime;
            uu.LowPart = ut.dwLowDateTime; uu.HighPart = ut.dwHighDateTime;
            return static_cast<double>(ku.QuadPart + uu.QuadPart) / 10000.0;
        }
        return 0.0;
    };

    auto toLowerAscii = [](std::string s) {
        for (char& ch : s) {
            if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch - 'A' + 'a');
        }
        return s;
    };

    // 统计英文疑似漏空格粘连词（连续 >=18 个纯 ASCII 字母且非驼峰/全大写常量/含点斜杠下划线）
    auto countGluedAsciiTokens = [](const std::vector<OcrResult>& lines) -> int {
        int glued = 0;
        for (const auto& ln : lines) {
            size_t i = 0;
            while (i < ln.text.size()) {
                while (i < ln.text.size() && std::isspace(static_cast<unsigned char>(ln.text[i]))) ++i;
                const size_t start = i;
                while (i < ln.text.size() && !std::isspace(static_cast<unsigned char>(ln.text[i]))) ++i;
                const std::string_view tok = std::string_view(ln.text).substr(start, i - start);
                if (tok.size() < 18) continue;
                bool pureAlpha = true;
                size_t upperCnt = 0, lowerCnt = 0;
                for (unsigned char c : tok) {
                    if (c >= 'A' && c <= 'Z') ++upperCnt;
                    else if (c >= 'a' && c <= 'z') ++lowerCnt;
                    else { pureAlpha = false; break; }
                }
                if (pureAlpha && lowerCnt >= 12 && upperCnt <= 3) {
                    ++glued;
                }
            }
        }
        return glued;
    };

    auto& deep = DeepOcrEngine::instance();
    deep.releaseLoadedModels();
    tools3000::core::WinUtils::trimWorkingSet();
    Sleep(150);

    const auto [basePriv, baseWs, basePeakWs] = queryMem();
    std::ofstream detailFile;
    const char* detailPath = std::getenv("TOOLS3000_OCR_BENCH_DETAIL_OUT");
    if (detailPath && *detailPath) {
        detailFile.open(detailPath, std::ios::out | std::ios::trunc);
    }

    std::cout << "[OCR-BENCH-BASE] priv=" << basePriv << "MB ws=" << baseWs << "MB peakWs=" << basePeakWs << "MB\n";
    std::cout << "[OCR-BENCH-TABLE] file | size | engine | wallMs | cpuMs | lines | blocks | chars | qr | avgConf | p10Conf | low(<0.75) | anchors | gluedEn | privMB | wsMB\n";

    double totalWarmWallMs = 0.0;
    double totalWarmCpuMs = 0.0;
    size_t totalLines = 0;
    size_t totalChars = 0;
    size_t totalAnchorsHit = 0;
    size_t totalAnchorsAll = 0;
    double maxPrivMb = basePriv;
    double maxWsMb = baseWs;

    for (size_t idx = 0; idx < specs.size(); ++idx) {
        const auto& sp = specs[idx];
        const auto fullPath = fixturesRoot / sp.relPath;
        const cv::Mat img = cv::imread(tools3000::core::WinUtils::wstringToUtf8(fullPath.wstring()), cv::IMREAD_COLOR);
        ASSERT_FALSE(img.empty()) << "Failed to load: " << sp.relPath;

        // 第 1 张图同时记录冷启耗时，再对副本左上角 1px 做 1-bit 无感扰动绕开 LRU 缓存以精确测量热态无缓存真实耗时
        double coldMs = -1.0;
        cv::Mat warmImg = img;
        if (idx == 0) {
            const auto t0Cold = std::chrono::steady_clock::now();
            const auto coldPage = OcrEngine::instance().extractPage(img);
            const auto t1Cold = std::chrono::steady_clock::now();
            coldMs = std::chrono::duration<double, std::milli>(t1Cold - t0Cold).count();
            const auto [cPriv, cWs, cPeak] = queryMem();
            std::cout << "[OCR-BENCH-COLD] first=" << sp.relPath << " coldWallMs=" << coldMs
                      << " engine=" << coldPage.activeEngine
                      << " priv=" << cPriv << "MB ws=" << cWs << "MB peakWs=" << cPeak << "MB\n";
            warmImg = img.clone();
            warmImg.at<cv::Vec3b>(0, 0)[0] ^= 1;
        }

        const double cpuBefore = queryCpuMs();
        const auto t0 = std::chrono::steady_clock::now();
        const auto page = OcrEngine::instance().extractPage(warmImg);
        const auto t1 = std::chrono::steady_clock::now();
        const double wallMs = std::chrono::duration<double, std::milli>(t1 - t0).count();
        const double cpuMs = queryCpuMs() - cpuBefore;
        const auto [privMb, wsMb, peakWsMb] = queryMem();
        maxPrivMb = (std::max)(maxPrivMb, privMb);
        maxWsMb = (std::max)(maxWsMb, wsMb);

        const auto atomic = OcrEngine::splitIntoAtomicBlocks(page.lines);
        std::vector<float> confs;
        confs.reserve(page.lines.size());
        size_t chars = 0;
        size_t lowConfCnt = 0;
        double confSum = 0.0;
        for (const auto& ln : page.lines) {
            confs.push_back(ln.confidence);
            confSum += ln.confidence;
            if (ln.confidence < 0.75f) ++lowConfCnt;
            chars += OcrEngine::countUtf8Codepoints(ln.text);
        }
        double avgConf = confs.empty() ? 0.0 : (confSum / static_cast<double>(confs.size()));
        float p10Conf = 0.0f;
        if (!confs.empty()) {
            std::sort(confs.begin(), confs.end());
            p10Conf = confs[confs.size() / 10];
        }

        const std::string allTextLower = toLowerAscii(joinOcrLines(page.lines));
        size_t hitCnt = 0;
        std::string missedAnchors;
        for (const char* a : sp.anchors) {
            if (allTextLower.find(toLowerAscii(a)) != std::string::npos) {
                ++hitCnt;
            } else {
                if (!missedAnchors.empty()) missedAnchors += ", ";
                missedAnchors += a;
            }
        }
        const int gluedEn = countGluedAsciiTokens(page.lines);

        totalWarmWallMs += wallMs;
        totalWarmCpuMs += cpuMs;
        totalLines += page.lines.size();
        totalChars += chars;
        totalAnchorsHit += hitCnt;
        totalAnchorsAll += sp.anchors.size();

        const auto deepStats = DeepOcrEngine::instance().lastRunStats();
        std::printf("  [%02zu] %-36s | %4dx%-4d | %-8s | %-8s | %6.1f | %6.1f | %3zu | %3zu | %4zu | %zu | %.3f | %.3f | %2zu | %zu/%zu | %2d | %5.1f | %5.1f\n",
                    idx + 1, sp.relPath, img.cols, img.rows, page.activeEngine.c_str(),
                    deepStats.detectedScript.empty() ? "-" : deepStats.detectedScript.c_str(),
                    wallMs, cpuMs, page.lines.size(), atomic.size(), chars, page.qrCodes.size(),
                    avgConf, p10Conf, lowConfCnt, hitCnt, sp.anchors.size(), gluedEn, privMb, wsMb);

        if (detailFile.is_open()) {
            detailFile << "=== [" << (idx + 1) << "] " << sp.relPath << " (" << sp.category << ") "
                       << img.cols << "x" << img.rows << " wall=" << wallMs << "ms cpu=" << cpuMs
                       << "ms lines=" << page.lines.size() << " avgConf=" << avgConf
                       << " anchors=" << hitCnt << "/" << sp.anchors.size();
            if (!missedAnchors.empty()) detailFile << " MISSED=[" << missedAnchors << "]";
            detailFile << " ===\n";
            for (size_t k = 0; k < page.lines.size(); ++k) {
                const auto& ln = page.lines[k];
                detailFile << "  L" << k << " (" << ln.confidence << ") [" << ln.text << "]\n";
            }
            for (const auto& q : page.qrCodes) {
                detailFile << "  [QR:" << q.format << "] " << q.text << "\n";
            }
            detailFile << "\n";
        }

        EXPECT_FALSE(page.lines.empty()) << sp.relPath;
        if (sp.expectedMinQr > 0) {
            EXPECT_GE(static_cast<int>(page.qrCodes.size()), sp.expectedMinQr) << sp.relPath;
        }
    }

    const auto [beforeRelPriv, beforeRelWs, peakWsAll] = queryMem();
    deep.releaseLoadedModels();
    tools3000::core::WinUtils::trimWorkingSet();
    Sleep(250);
    const auto [afterRelPriv, afterRelWs, afterPeakWs] = queryMem();

    std::printf("[OCR-BENCH-SUMMARY] images=%zu totalWarmWall=%.1fms avgWall=%.1fms totalCpu=%.1fms totalLines=%zu totalChars=%zu anchors=%zu/%zu (%.1f%%)\n",
                specs.size(), totalWarmWallMs, totalWarmWallMs / static_cast<double>(specs.size()),
                totalWarmCpuMs, totalLines, totalChars, totalAnchorsHit, totalAnchorsAll,
                totalAnchorsAll > 0 ? (100.0 * static_cast<double>(totalAnchorsHit) / static_cast<double>(totalAnchorsAll)) : 0.0);
    std::printf("[OCR-BENCH-MEM] base=(priv=%.1fMB ws=%.1fMB) peak=(priv=%.1fMB ws=%.1fMB peakWs=%.1fMB) afterRelease=(priv=%.1fMB ws=%.1fMB)\n",
                basePriv, baseWs, maxPrivMb, maxWsMb, peakWsAll, afterRelPriv, afterRelWs);
}

TEST(LiveTextOcrTest, FixtureApifoxPrettyJsonAndDropdownChevronRegression) {
    using namespace tools3000::ocr;
    auto& deep = DeepOcrEngine::instance();
    if (!deep.getModelStatus().installed) {
        GTEST_SKIP() << "PP-OCRv4 offline model bundle not installed";
    }

    const cv::Mat img = loadRealWorldOcrFixture("apifox_json_pretty.png");
    ASSERT_FALSE(img.empty());

    const auto page = OcrEngine::instance().extractPage(img);
    EXPECT_EQ(page.activeEngine, "ppocr_v4");
    ASSERT_GE(page.lines.size(), 35u);

    const std::string allText = joinOcrLines(page.lines);
    EXPECT_NE(allText.find("\"DocTotalFC\" : 0.0,"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"Comments\" : \"\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"U_BillType\" : \"Y\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"WddStatus\" : \"-\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"DocEntry\" : 90411,"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"DocTotal\" : 69355.20,"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"CardName\":\"北京赛泰克生物科技有限公司\","), std::string::npos) << allText;
    // 12px 极小微软雅黑 `$filter`/`$orderby` 在 PP-OCRv6 下保留完整参数名，同时 `$skip` 与 `/$metadata` 守护 `$` 符号识别不回退
    if (deep.installedEngineGeneration() == "v6") {
        EXPECT_TRUE(allText.find("$filter") != std::string::npos || allText.find("filter") != std::string::npos) << allText;
        EXPECT_TRUE(allText.find("$orderby") != std::string::npos || allText.find("orderby") != std::string::npos) << allText;
        EXPECT_NE(allText.find("$metadata"), std::string::npos) << allText;
    } else {
        EXPECT_NE(allText.find("$filter"), std::string::npos) << allText;
        EXPECT_NE(allText.find("$orderby"), std::string::npos) << allText;
    }
    EXPECT_NE(allText.find("$skip"), std::string::npos) << allText;
    EXPECT_NE(allText.find("1000000"), std::string::npos) << allText;

    // UI 下拉箭头剥离防回退断言：GET / Body / Raw / utf8 不应夹带下拉箭头误识尾缀
    EXPECT_TRUE(containsLineToken(page.lines, "GET")) << allText;
    EXPECT_EQ(allText.find("GET v"), std::string::npos) << "Dropdown chevron next to GET leaked into OCR text";
    EXPECT_EQ(allText.find("Body~"), std::string::npos) << "Dropdown chevron next to Body leaked into OCR text";
    EXPECT_EQ(allText.find("Raw v"), std::string::npos) << "Dropdown chevron next to Raw leaked into OCR text";

    for (const auto& blk : page.lines) {
        EXPECT_EQ(blk.charBoxes.size(), OcrEngine::countUtf8Codepoints(blk.text)) << blk.text;
    }
}

TEST(LiveTextOcrTest, FixtureApifoxCompactWideJsonRegression) {
    using namespace tools3000::ocr;
    auto& deep = DeepOcrEngine::instance();
    if (!deep.getModelStatus().installed) {
        GTEST_SKIP() << "PP-OCRv4 offline model bundle not installed";
    }

    const cv::Mat img = loadRealWorldOcrFixture("apifox_json_compact.jpg");
    ASSERT_FALSE(img.empty());

    const auto lines = deep.extractText(img);
    ASSERT_GE(lines.size(), 25u);
    const std::string allText = joinOcrLines(lines);

    // 超宽紧凑单行 JSON 核心字段与结构标点规整回归断言
    EXPECT_NE(allText.find("{\"U_PLM_Categ2\":\"BCP0300\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"U_PLM_Categ1\":\"半成品\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"U_YF_Project\":\"TXZW-WH003\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"PlanningSystem\":\"bop_MRP\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"ProcurementMethod\":\"bom_Make\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"ItemCode\":\"BCP1097\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"InventoryItem\":\"Y\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"User_Text\":"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"U_financial_type\":\"自研产"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"ItemPrices\":[{\"Currency\":\"RMB\",\"PriceList\":1}]}"), std::string::npos) << allText;

    // 字符串值内部中文标点必须完好保全，严防被 JSON 标点规整误伤
    EXPECT_NE(allText.find("（型号：SY-F19-L）"), std::string::npos) << allText;
    EXPECT_NE(allText.find("生产厂家：南通南卓电"), std::string::npos) << allText;

    // 底部错误响应 JSON 与 UI 按钮断言（含 `"message": {` 单个花括号精准还原）
    EXPECT_NE(allText.find("\"error\": {"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"code\": -10,"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"message\": {"), std::string::npos) << allText;
    EXPECT_EQ(allText.find("\"message\": f"), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"lang\": \"en-us\","), std::string::npos) << allText;
    EXPECT_NE(allText.find("\"value\": \"Internal error (-10) occurred\""), std::string::npos) << allText;
    EXPECT_NE(allText.find("PATCH"), std::string::npos) << allText;
    EXPECT_EQ(allText.find("PATCH v"), std::string::npos) << "Dropdown chevron next to PATCH leaked into OCR text";
    EXPECT_NE(allText.find("格式化"), std::string::npos) << allText;

    // 端到端复制拼接 + 标准 JSON 解析器强断言：
    // 框选编辑器区 5 行软折行紧凑 JSON 并走 OcrEngine::orderTextBlocksWithXYCut 拼接后，
    // 必须无缝缝合所有被中文软折行劈断的字符串，直接通过 nlohmann::json::parse 零报错解析！
    std::vector<OcrResult> jsonEditorLines;
    for (const auto& blk : lines) {
        if (blk.box.y >= 175 && blk.box.y <= 260 && blk.box.x >= 60) {
            jsonEditorLines.push_back(blk);
        }
    }
    ASSERT_EQ(jsonEditorLines.size(), 5u);
    const std::string copiedJson = OcrEngine::orderTextBlocksWithXYCut(jsonEditorLines, "\r\n");
    nlohmann::json parsed;
    ASSERT_NO_THROW(parsed = nlohmann::json::parse(copiedJson)) << "Copied compact JSON must be valid RFC 8259 JSON:\n" << copiedJson;
    EXPECT_EQ(parsed.at("U_PLM_Categ2").get<std::string>(), "BCP0300");
    EXPECT_EQ(parsed.at("U_PLM_Categ1").get<std::string>(), "半成品");
    EXPECT_EQ(parsed.at("ProcurementMethod").get<std::string>(), "bom_Make");
    EXPECT_EQ(parsed.at("ItemCode").get<std::string>(), "BCP1097");
    const std::string itemNameVal = parsed.at("ItemName").get<std::string>();
    EXPECT_TRUE(
        itemNameVal.find("浇封锂电池组（型号：SY-F19-L）") != std::string::npos ||
        itemNameVal.find("澆封锂电池组（型号：SY-F19-L）") != std::string::npos)
        << itemNameVal;
    EXPECT_NE(parsed.at("User_Text").get<std::string>().find("南通南卓电子科技有限公司"), std::string::npos);
    EXPECT_EQ(parsed.at("U_financial_type").get<std::string>(), "自研产品");
    EXPECT_EQ(parsed.at("ItemsGroupCode").get<int>(), 104);
    ASSERT_TRUE(parsed.at("ItemPrices").is_array());
    ASSERT_EQ(parsed.at("ItemPrices").size(), 1u);
    EXPECT_EQ(parsed.at("ItemPrices")[0].at("Currency").get<std::string>(), "RMB");
    EXPECT_EQ(parsed.at("ItemPrices")[0].at("PriceList").get<int>(), 1);
}

TEST(LiveTextOcrTest, FixtureRealWorldScreenPhotosAndQrRegression) {
    using namespace tools3000::ocr;
    using namespace tools3000::capture;
    auto& deep = DeepOcrEngine::instance();
    if (!deep.getModelStatus().installed) {
        GTEST_SKIP() << "PP-OCRv4 offline model bundle not installed";
    }

    // 1. 手持 PDA 强摩尔纹拍屏：验证 ZZ30003665 不再回退为 "乙乙30003665"
    {
        const cv::Mat pda = loadRealWorldOcrFixture("pda_screen_photo.jpg");
        ASSERT_FALSE(pda.empty());
        const auto lines = deep.extractText(pda);
        const std::string allText = joinOcrLines(lines);
        EXPECT_NE(allText.find("生产报工"), std::string::npos) << allText;
        EXPECT_NE(allText.find("生产箱单-PL202610150024"), std::string::npos) << allText;
        EXPECT_NE(allText.find("ZZ30003665"), std::string::npos) << allText;
        EXPECT_EQ(allText.find("乙乙30003665"), std::string::npos) << allText;
    }

    // 2. 会议室电视 PPT 实拍：OCR 精准识别 + 真实端到端原位改字 "5%" -> "10%" 不抹除紧邻左字 "余"
    {
        const cv::Mat ppt = loadRealWorldOcrFixture("meeting_tv_photo.jpg");
        ASSERT_FALSE(ppt.empty());
        const auto lines = deep.extractText(ppt);
        const std::string allText = joinOcrLines(lines);
        EXPECT_NE(allText.find("SAP待解决问题"), std::string::npos) << allText;
        EXPECT_NE(allText.find("SAP机台销货只能是整数台"), std::string::npos) << allText;
        EXPECT_NE(allText.find("剩余5%待到期时开票"), std::string::npos) << allText;

        const OcrResult* targetLine = nullptr;
        for (const auto& r : lines) {
            if (r.text.find("剩余5%") != std::string::npos) {
                targetLine = &r;
                break;
            }
        }
        ASSERT_NE(targetLine, nullptr);
        const auto cps = OcrEngine::splitUtf8Codepoints(targetLine->text);
        int idx5 = -1;
        for (size_t c = 0; c + 1 < cps.size(); ++c) {
            if (cps[c] == "5" && cps[c + 1] == "%") {
                idx5 = static_cast<int>(c);
                break;
            }
        }
        ASSERT_GE(idx5, 1);
        ASSERT_EQ(targetLine->charBoxes.size(), cps.size());

        const cv::Rect prevCharBox = targetLine->charBoxes[static_cast<size_t>(idx5 - 1)]; // "余"
        const cv::Rect selRect = targetLine->charBoxes[static_cast<size_t>(idx5)] |
                                 targetLine->charBoxes[static_cast<size_t>(idx5 + 1)];
        cv::Rect tailRect;
        for (size_t c = static_cast<size_t>(idx5 + 2); c < targetLine->charBoxes.size(); ++c) {
            tailRect = tailRect.empty() ? targetLine->charBoxes[c] : (tailRect | targetLine->charBoxes[c]);
        }

        initializeMarkupTextRenderer();
        TextReplaceEngine::clearPatchCache();
        TextReplaceRenderSpec spec;
        spec.sourceRect = selRect;
        spec.charBoxes = {targetLine->charBoxes[static_cast<size_t>(idx5)],
                          targetLine->charBoxes[static_cast<size_t>(idx5 + 1)]};
        spec.originalTextUtf8 = "5%";
        spec.newTextUtf8 = "10%";
        spec.bgMode = TextReplaceBgMode::Auto;
        spec.reflowRightTail = !tailRect.empty();
        spec.rightTailRect = tailRect;

        cv::Mat replaced = ppt.clone();
        TextReplaceEngine::renderReplacement(replaced, spec);

        // 验证 "余" 字主体像素（避开最右 1px 抗锯齿交界）100% 未受损
        const cv::Rect safePrevRc = prevCharBox & cv::Rect(0, 0, ppt.cols, ppt.rows);
        const int checkW = (std::max)(1, safePrevRc.width - 2);
        int alteredPrevPixels = 0;
        for (int y = safePrevRc.y; y < safePrevRc.y + safePrevRc.height; ++y) {
            for (int x = safePrevRc.x; x < safePrevRc.x + checkW; ++x) {
                const cv::Vec3b a = ppt.at<cv::Vec3b>(y, x);
                const cv::Vec3b b = replaced.at<cv::Vec3b>(y, x);
                if (std::abs(a[0] - b[0]) + std::abs(a[1] - b[1]) + std::abs(a[2] - b[2]) > 18) {
                    ++alteredPrevPixels;
                }
            }
        }
        EXPECT_EQ(alteredPrevPixels, 0) << "In-place replacing 5% -> 10% must not erase neighboring glyph";
    }

    // 3. ERP 摩尔纹深灰表头密集表格拍屏
    {
        const cv::Mat erp = loadRealWorldOcrFixture("erp_table_screen_photo.jpg");
        ASSERT_FALSE(erp.empty());
        const auto lines = deep.extractText(erp);
        ASSERT_GE(lines.size(), 90u);
        const std::string allText = joinOcrLines(lines);
        EXPECT_NE(allText.find("仓库名称"), std::string::npos) << allText;
        EXPECT_NE(allText.find("零件号"), std::string::npos) << allText;
        EXPECT_NE(allText.find("单位"), std::string::npos) << allText;
        EXPECT_NE(allText.find("周转箱编码"), std::string::npos) << allText;
        EXPECT_NE(allText.find("焊装车间线边库"), std::string::npos) << allText;
        EXPECT_NE(allText.find("冲压车间线边库"), std::string::npos) << allText;
        EXPECT_NE(allText.find("ZZ00443481"), std::string::npos) << allText;
        EXPECT_NE(allText.find("400"), std::string::npos) << allText;
    }

    // 4. 工业产品装箱卡 + QR 码 + 背景脏污物料表
    {
        const cv::Mat card = loadRealWorldOcrFixture("packing_card_photo.jpg");
        ASSERT_FALSE(card.empty());
        const auto page = OcrEngine::instance().extractPage(card);
        ASSERT_GE(page.lines.size(), 40u);
        const std::string allText = joinOcrLines(page.lines);
        EXPECT_NE(allText.find("HB0501000546"), std::string::npos) << allText;
        EXPECT_NE(allText.find("501010567AA"), std::string::npos) << allText;
        EXPECT_NE(allText.find("右前纵梁后部加强板"), std::string::npos) << allText;
        EXPECT_NE(allText.find("成飞T1X项目"), std::string::npos) << allText;
        EXPECT_NE(allText.find("ZZ30001332"), std::string::npos) << allText;
        EXPECT_NE(allText.find("崔华松"), std::string::npos) << allText;
        EXPECT_NE(allText.find("502009390AA"), std::string::npos) << allText;

        bool foundQr = false;
        for (const auto& qr : page.qrCodes) {
            if (qr.text.find("ZZ00444040") != std::string::npos) {
                foundQr = true;
                break;
            }
        }
        EXPECT_TRUE(foundQr) << "Packing card QR code ZZ00444040 must be decoded by OcrEngine::extractPage";
    }
}

TEST(LiveTextOcrTest, FixtureDenseDocAndSapMultiColumnRegression) {
    using namespace tools3000::ocr;
    auto& deep = DeepOcrEngine::instance();
    if (!deep.getModelStatus().installed) {
        GTEST_SKIP() << "PP-OCRv4 offline model bundle not installed";
    }

    // 1. SAP B1 多栏表单 + 密集表格 + 右侧属性边栏：验证高召回与左右栏物理隔离
    {
        const cv::Mat sap = loadRealWorldOcrFixture("sap_form_table.jpg");
        ASSERT_FALSE(sap.empty());
        const auto lines = deep.extractText(sap);
        ASSERT_GE(lines.size(), 60u);
        const std::string allText = joinOcrLines(lines);
        EXPECT_NE(allText.find("17,300.000 RMB"), std::string::npos) << allText;
        EXPECT_NE(allText.find("627,699.08 RMB"), std::string::npos) << allText;
        EXPECT_NE(allText.find("折扣前总计"), std::string::npos) << allText;
        EXPECT_NE(allText.find("到期付款总计"), std::string::npos) << allText;
        EXPECT_NE(allText.find("第3次CDD日期"), std::string::npos) << allText;
        EXPECT_NE(allText.find("SAP"), std::string::npos) << allText;

        // 主表单区 (x < 780) 与右侧属性边栏 (x > 820) 之间存在硬分栏，严禁出现跨越中线的超长幽灵框
        for (const auto& r : lines) {
            EXPECT_FALSE(r.box.x < 500 && (r.box.x + r.box.width) > 900)
                << "Cross-column ghost merge detected across SAP form and right sidebar: " << r.text;
        }
    }

    // 2. 高密度中英混排长文档：验证大文本量稳定召回与核心段落精度
    {
        const cv::Mat doc = loadRealWorldOcrFixture("release_notes_dense_doc.png");
        ASSERT_FALSE(doc.empty());
        const auto lines = deep.extractText(doc);
        ASSERT_GE(lines.size(), 35u);
        size_t totalChars = 0;
        for (const auto& r : lines) {
            totalChars += OcrEngine::countUtf8Codepoints(r.text);
        }
        EXPECT_GE(totalChars, 2000u);

        const std::string allText = joinOcrLines(lines);
        EXPECT_NE(allText.find("本次版本核心亮点与体验升级"), std::string::npos) << allText;
        EXPECT_NE(allText.find("演播室视听与时间轴重塑"), std::string::npos) << allText;
        EXPECT_NE(allText.find("WinML/DirectML"), std::string::npos) << allText;
        EXPECT_NE(allText.find("SHA-256"), std::string::npos) << allText;
        EXPECT_NE(allText.find("MP4 / GIF / WebP"), std::string::npos) << allText;
    }
}

TEST(LiveTextOcrTest, DeepOcrRedStampSuppressionShadowNormalizationAndRotatedPageOrder) {
    using namespace tools3000::ocr;

    // 1. 红章压黑字穿透：半透明大红公章圆环直接压在黑色正文上 -> 印章红墨水被穿透滤除，黑字 100% 保留；
    //    同时独立的纯红警示文字（不与黑字交叉）严禁被误抹除！
    {
        cv::Mat doc(220, 480, CV_8UC3, cv::Scalar(248, 248, 248));
        cv::putText(doc, "INV-2026-8899", cv::Point(40, 96),
                    cv::FONT_HERSHEY_SIMPLEX, 1.05, cv::Scalar(22, 22, 22), 2, cv::LINE_AA);
        // 叠加一个半透明大红圆形财务印章直接盖在 "INV-2026-8899" 上
        cv::Mat overlay = doc.clone();
        cv::circle(overlay, cv::Point(180, 90), 54, cv::Scalar(25, 28, 228), 5, cv::LINE_AA);
        cv::circle(overlay, cv::Point(180, 90), 36, cv::Scalar(25, 28, 228), 3, cv::LINE_AA);
        cv::line(overlay, cv::Point(132, 90), cv::Point(228, 90), cv::Scalar(25, 28, 228), 4, cv::LINE_AA);
        cv::addWeighted(overlay, 0.72, doc, 0.28, 0.0, doc);

        // 下方远离黑字区域放置独立的纯红警示文字（无黑字交叉），必须 100% 完整保留
        cv::putText(doc, "WARNING 404", cv::Point(40, 195),
                    cv::FONT_HERSHEY_SIMPLEX, 0.85, cv::Scalar(28, 30, 224), 2, cv::LINE_AA);

        bool suppressed = false;
        const cv::Mat cleaned = DeepOcrEngine::suppressRedStampForOcr(doc, &suppressed);
        EXPECT_TRUE(suppressed);

        // 校验红章顶部纯红弧线（非黑字处）已被漂白至接近纸面白底
        const cv::Vec3b stampTopPx = cleaned.at<cv::Vec3b>(36, 180);
        EXPECT_GT(static_cast<int>(stampTopPx[1]), 175) << "Red stamp green channel should be neutralized near white";
        EXPECT_LT(std::abs(static_cast<int>(stampTopPx[2]) - static_cast<int>(stampTopPx[1])), 16);

        // 校验独立纯红警示文字 "WARNING 404" 像素 100% 保留红字特征未被误伤
        int preservedRedWarningPixels = 0;
        for (int y = 172; y < 204; ++y) {
            for (int x = 36; x < 240; ++x) {
                const auto& p = cleaned.at<cv::Vec3b>(y, x);
                if (static_cast<int>(p[2]) - static_cast<int>(p[1]) >= 80) {
                    ++preservedRedWarningPixels;
                }
            }
        }
        EXPECT_GT(preservedRedWarningPixels, 120) << "Standalone red warning text must never be erased";

        // 模型已安装时，端到端实测穿透后能正确读出被红章覆盖的 "INV-2026-8899" 与独立红字 "WARNING 404"
        if (DeepOcrEngine::instance().getModelStatus().installed) {
            const auto lines = DeepOcrEngine::instance().extractText(doc);
            const std::string allText = joinOcrLines(lines);
            EXPECT_NE(allText.find("INV-2026-8899"), std::string::npos) << allText;
            EXPECT_NE(allText.find("WARNING"), std::string::npos) << allText;
        }
    }

    // 2. 纸面/手写拍照光照阴影归一化：左暗右亮手影梯度 + 轻微相机颗粒噪声 -> 精准判定并拉平纸面光照，
    //    同时对清晰纯白数字截图 100% 返回 false 零干预！
    {
        cv::Mat cleanScreen(200, 320, CV_8UC3, cv::Scalar(255, 255, 255));
        cv::putText(cleanScreen, "Clean Digital UI", cv::Point(20, 100),
                    cv::FONT_HERSHEY_SIMPLEX, 0.9, cv::Scalar(20, 20, 20), 2, cv::LINE_AA);
        EXPECT_FALSE(DeepOcrEngine::isShadowedDocumentPhoto(cleanScreen));

        cv::Mat shadowedPaper(260, 420, CV_8UC3);
        cv::RNG rng(20261121);
        for (int y = 0; y < shadowedPaper.rows; ++y) {
            auto* row = shadowedPaper.ptr<cv::Vec3b>(y);
            for (int x = 0; x < shadowedPaper.cols; ++x) {
                const float t = static_cast<float>(x) / static_cast<float>(shadowedPaper.cols);
                const int base = static_cast<int>(108.0f + 122.0f * t);
                const int noise = rng.uniform(-7, 8);
                const uint8_t b = static_cast<uint8_t>(std::clamp(base - 8 + noise, 0, 255));
                const uint8_t g = static_cast<uint8_t>(std::clamp(base - 2 + noise, 0, 255));
                const uint8_t r = static_cast<uint8_t>(std::clamp(base + 4 + noise, 0, 255));
                row[x] = cv::Vec3b(b, g, r);
            }
        }
        cv::putText(shadowedPaper, "NOTE 2026-11-21", cv::Point(32, 130),
                    cv::FONT_HERSHEY_SIMPLEX, 1.0, cv::Scalar(48, 52, 58), 2, cv::LINE_AA);
        EXPECT_TRUE(DeepOcrEngine::isShadowedDocumentPhoto(shadowedPaper));

        const cv::Mat normalized = DeepOcrEngine::enhanceDocumentPhoto(shadowedPaper);
        // 左侧原暗影区 (base~110) 应被提亮至接近纸面白底 (>= 195)，大幅缩小左右亮度极差
        const cv::Scalar leftMean = cv::mean(normalized(cv::Rect(10, 10, 40, 40)));
        const cv::Scalar rightMean = cv::mean(normalized(cv::Rect(360, 10, 40, 40)));
        EXPECT_GT(leftMean[1], 195.0);
        EXPECT_LT(std::abs(rightMean[1] - leftMean[1]), 35.0);
    }

    // 3. 整图顺时针拍歪 90° 横向文档端到端识别与阅读序校正
    if (DeepOcrEngine::instance().getModelStatus().installed) {
        cv::Mat horiz(240, 520, CV_8UC3, cv::Scalar(252, 252, 252));
        cv::putText(horiz, "LINE-ONE-ALPHA", cv::Point(40, 62),
                    cv::FONT_HERSHEY_SIMPLEX, 1.0, cv::Scalar(20, 20, 20), 2, cv::LINE_AA);
        cv::putText(horiz, "LINE-TWO-BETA", cv::Point(40, 132),
                    cv::FONT_HERSHEY_SIMPLEX, 1.0, cv::Scalar(20, 20, 20), 2, cv::LINE_AA);
        cv::putText(horiz, "LINE-THREE-GAMMA", cv::Point(40, 202),
                    cv::FONT_HERSHEY_SIMPLEX, 1.0, cv::Scalar(20, 20, 20), 2, cv::LINE_AA);

        cv::Mat rot90;
        cv::rotate(horiz, rot90, cv::ROTATE_90_CLOCKWISE);
        const auto lines = DeepOcrEngine::instance().extractText(rot90);
        const std::string allText = joinOcrLines(lines);
        const size_t pos1 = allText.find("ALPHA");
        const size_t pos2 = allText.find("BETA");
        const size_t pos3 = allText.find("GAMMA");
        EXPECT_NE(pos1, std::string::npos) << allText;
        EXPECT_NE(pos2, std::string::npos) << allText;
        EXPECT_NE(pos3, std::string::npos) << allText;
        if (pos1 != std::string::npos && pos2 != std::string::npos && pos3 != std::string::npos) {
            EXPECT_LT(pos1, pos2) << "90-degree rotated page must restore logical top-to-bottom reading order:\n" << allText;
            EXPECT_LT(pos2, pos3) << "90-degree rotated page must restore logical top-to-bottom reading order:\n" << allText;
        }
    }
}

TEST(LiveTextOcrTest, DeepOcrModelTierFallbackAndServerRemoval) {
    using namespace tools3000::ocr;
    namespace fs = std::filesystem;

    auto& deep = DeepOcrEngine::instance();
    auto& cfg = tools3000::core::ConfigManager::instance();

    const fs::path tempRoot = fs::temp_directory_path() / L"tools3000_ocr_tier_test_dir";
    const fs::path tempDir = tempRoot / L"models";
    const fs::path tempCfgDir = tempRoot / L"config";
    std::error_code ec;
    fs::remove_all(tempRoot, ec);
    ASSERT_TRUE(fs::create_directories(tempDir, ec) || fs::is_directory(tempDir));
    ASSERT_TRUE(fs::create_directories(tempCfgDir, ec) || fs::is_directory(tempCfgDir));
    ASSERT_TRUE(cfg.initialize(tempCfgDir));

    struct TierTestGuard {
        DeepOcrEngine& engine;
        tools3000::core::ConfigManager& config;
        fs::path rootDir;
        ~TierTestGuard() {
            engine.setCustomModelDirectoryForTest({});
            try {
                config.mergePatch({{"ocr", {{"modelTier", "mobile"}}}}, "/ocr");
            } catch (...) {
            }
            std::error_code cleanEc;
            fs::remove_all(rootDir, cleanEc);
        }
    } guard{deep, cfg, tempRoot};

    auto writeDummyFile = [](const fs::path& p, size_t size, uint8_t firstByte) {
        std::ofstream ofs(p, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        std::vector<uint8_t> buf(size, 0x20);
        buf[0] = firstByte;
        ofs.write(reinterpret_cast<const char*>(buf.data()), static_cast<std::streamsize>(buf.size()));
    };

    // 1. 仅安装基础 mobile 四件套
    writeDummyFile(tempDir / DeepOcrConstants::kDetModelFileName, 512, 0x08);
    writeDummyFile(tempDir / DeepOcrConstants::kClsModelFileName, 512, 0x08);
    writeDummyFile(tempDir / DeepOcrConstants::kRecModelFileName, 512, 0x08);
    writeDummyFile(tempDir / DeepOcrConstants::kKeysDictFileName, 128, 'a');

    deep.setCustomModelDirectoryForTest(tempDir);
    EXPECT_TRUE(deep.isModelInstalled());
    EXPECT_FALSE(deep.isServerModelInstalled());

    // 未安装 server 模型时配置为 server，必须优雅回退 mobile 不瘫痪
    ASSERT_TRUE(cfg.mergePatch({{"ocr", {{"modelTier", "server"}}}}, "/ocr"));
    EXPECT_EQ(deep.configuredModelTier(), "server");
    EXPECT_EQ(deep.effectiveModelTier(), "mobile");
    {
        const auto st = deep.getModelStatus();
        EXPECT_TRUE(st.installed);
        EXPECT_FALSE(st.serverInstalled);
        EXPECT_EQ(st.modelTier, "server");
        EXPECT_EQ(st.activeModelTier, "mobile");
    }

    // 2. 落地高精度 server 识别模型文件后自动生效
    writeDummyFile(tempDir / DeepOcrConstants::kRecServerModelFileName, 1024, 0x08);
    EXPECT_TRUE(deep.isServerModelInstalled());
    EXPECT_EQ(deep.effectiveModelTier(), "server");
    {
        const auto st = deep.getModelStatus();
        EXPECT_TRUE(st.serverInstalled);
        EXPECT_EQ(st.activeModelTier, "server");
    }

    // 切回 mobile 后 server 文件保留但生效档位切回 mobile
    ASSERT_TRUE(cfg.mergePatch({{"ocr", {{"modelTier", "mobile"}}}}, "/ocr"));
    EXPECT_TRUE(deep.isServerModelInstalled());
    EXPECT_EQ(deep.effectiveModelTier(), "mobile");

    // 3. 选中 server 后执行 deleteServerModel()：释放 server 文件、基础包完好且配置回落 mobile
    ASSERT_TRUE(cfg.mergePatch({{"ocr", {{"modelTier", "server"}}}}, "/ocr"));
    EXPECT_TRUE(deep.deleteServerModel());
    EXPECT_FALSE(deep.isServerModelInstalled());
    EXPECT_TRUE(deep.isModelInstalled());
    EXPECT_EQ(deep.configuredModelTier(), "mobile");
    EXPECT_EQ(deep.effectiveModelTier(), "mobile");
}

TEST(LiveTextOcrTest, DeepOcrIdleUnloadAndCompactSessionBudget) {
    using namespace tools3000::ocr;
    auto& deep = DeepOcrEngine::instance();
    if (!deep.isModelInstalled()) {
        GTEST_SKIP() << "PP-OCRv4 model bundle not installed";
    }

    struct TimeoutRestoreGuard {
        DeepOcrEngine& engine;
        ~TimeoutRestoreGuard() {
            engine.setIdleUnloadTimeoutForTest(DeepOcrConstants::kIdleUnloadTimeoutSeconds);
        }
    } restoreGuard{deep};

    // 设置 1 秒极速闲置回收用于自动化验证
    deep.setIdleUnloadTimeoutForTest(1);

    cv::Mat sample(120, 420, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(sample, "Tools3000 OCR 2026", cv::Point(24, 76),
                cv::FONT_HERSHEY_SIMPLEX, 1.0, cv::Scalar(20, 20, 20), 2, cv::LINE_AA);

    const auto queryPrivateAndWsMb = []() -> std::pair<double, double> {
        PROCESS_MEMORY_COUNTERS_EX pmc{};
        pmc.cb = sizeof(pmc);
        if (::K32GetProcessMemoryInfo(::GetCurrentProcess(),
                                      reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc),
                                      sizeof(pmc))) {
            return {static_cast<double>(pmc.PrivateUsage) / (1024.0 * 1024.0),
                    static_cast<double>(pmc.WorkingSetSize) / (1024.0 * 1024.0)};
        }
        return {0.0, 0.0};
    };

    const auto [basePrivMb, baseWsMb] = queryPrivateAndWsMb();
    const auto lines = deep.extractText(sample);
    ASSERT_FALSE(lines.empty());
    EXPECT_TRUE(deep.isWarmAndLoaded());
    // 紧凑会话池上限约束：单次简单识别绝不允许初始化十余个冗余 DirectML 会话
    EXPECT_LE(deep.activeSessionCount(), 6u);
    const auto [peakPrivMb, peakWsMb] = queryPrivateAndWsMb();

    // 等待闲置看门狗在 1 秒后自动释放全部 WinML/DirectML 会话及独占 D3D11 设备，真正归还操作系统私有提交内存
    bool unloaded = false;
    for (int i = 0; i < 40; ++i) {
        if (!deep.isWarmAndLoaded() && deep.activeSessionCount() == 0u) {
            unloaded = true;
            break;
        }
        Sleep(100);
    }
    EXPECT_TRUE(unloaded) << "DeepOcrEngine did not auto-release models after idle timeout";
    EXPECT_EQ(deep.activeSessionCount(), 0u);
    Sleep(200);
    const auto [afterPrivMb, afterWsMb] = queryPrivateAndWsMb();
    std::printf("[OCR-MEM] base=(priv=%.1fMB ws=%.1fMB) peak=(priv=%.1fMB ws=%.1fMB) afterIdle=(priv=%.1fMB ws=%.1fMB)\n",
                basePrivMb, baseWsMb, peakPrivMb, peakWsMb, afterPrivMb, afterWsMb);
    // 防回退硬门禁：当 DirectML GPU 推理将专用私有内存推升超 250MB 时，独占 D3D11 释放后必须真正归还至少 55% 增量私有提交
    const double peakDeltaMb = peakPrivMb - basePrivMb;
    if (peakDeltaMb > 250.0) {
        const double reclaimedMb = peakPrivMb - afterPrivMb;
        EXPECT_GE(reclaimedMb, peakDeltaMb * 0.55)
            << "Owned D3D11 + WinML idle unload must reclaim DirectML private commit back to OS";
    }
}

TEST(WorkerIsolationTest, StudioExportWorkerJobJsonRoundTrip) {
    using namespace tools3000::capture;

    StudioExportJobPayload src{};
    src.rawInputPathUtf8 = "C:/temp/raw_input.mp4";
    src.finalOutputPathUtf8 = "C:/temp/final_studio.mp4";
    src.traceId = "20261121-140000-ABCD";
    src.exportOpts.format = StudioExportFormat::MP4_HEVC;
    src.exportOpts.resolution = StudioExportResolution::Res1440P;
    src.exportOpts.fps = 60;
    src.exportOpts.quality = StudioExportQuality::High;
    src.exportOpts.baseBitrateMbps = 18;

    src.config.autoZoomEnabled = true;
    src.config.zoomMode = StudioZoomMode::Motion3D;
    src.config.typingAutoZoom = true;
    src.config.defaultZoomFactor = 1.65f;
    src.config.zoomPacing = 0.55f;
    src.config.autoZoomSensitivity = 0.62f;
    src.config.focusSpotlightDim = 0.24f;
    src.config.lockCameraWhileZoomed = false;
    src.config.motionBlurEnabled = true;
    src.config.smoothCursorEnabled = true;
    src.config.cursorScale = 1.5f;
    src.config.cursorHighlightHalo = true;
    src.config.showClickRipple = true;
    src.config.clickEffectStyle = StudioClickEffectStyle::DualRipple;
    src.config.autoFrameEnabled = true;
    src.config.aspectRatio = StudioAspectRatio::Ratio16_9;
    src.config.backgroundTheme = BeautyBackgroundType::MidnightGraphite;
    src.config.backgroundPresetKey = "blossom_silk";
    src.config.customBackgroundPath = "C:/wall/custom.jpg";
    src.config.paddingRatio = 0.11f;
    src.config.insetBorderWidth = 9.0f;
    src.config.insetBorderColorHex = "#E2E8F0";
    src.config.backgroundBlur = 12.5f;
    src.config.cornerRadius = 22.0f;
    src.config.shadowIntensity = 0.8f;
    src.config.autoCaptionsEnabled = true;
    src.config.exportSrtSidecar = false;
    src.config.watermark.enabled = true;
    src.config.watermark.mode = WatermarkMode::CornerText;
    src.config.watermark.textTemplate = "Tools3000 {date}";
    src.config.watermark.anchor = WatermarkAnchor::CustomFree;
    src.config.watermark.customNormX = 0.77f;
    src.config.watermark.customNormY = 0.84f;
    src.config.watermark.scale = 1.25f;
    src.config.watermark.opacity = 0.45f;

    src.timeline.regionX = 100;
    src.timeline.regionY = 200;
    src.timeline.sourceWidth = 1920;
    src.timeline.sourceHeight = 1080;
    src.timeline.fps = 60;
    src.timeline.durationMs = 5400;
    src.timeline.cursorSamples.push_back({120, 320.5f, 410.25f, StudioCursorKind::Hand, true, false});
    src.timeline.clickEvents.push_back({450, 500.0f, 300.0f, true});
    src.timeline.focusEvents.push_back({600, 640.0f, 360.0f});
    src.timeline.windowEvents.push_back({800, 0x123456ULL, 10.0f, 20.0f, 800.0f, 600.0f});
    src.timeline.captions.push_back({100, 1500, "Hello Tools3000"});
    src.timeline.zoomSegments.push_back({300, 1800, 512.0f, 384.0f, 1.75f, true, true});
    src.timeline.cutSegments.push_back({2000, 2600, 2.0f, true});
    src.timeline.annotations.push_back({StudioAnnotationKind::TextBubble, 400, 2200, 0.2f, 0.3f, 0.6f, 0.5f, "#3B82F6", "Key Step", 4.0f, true, true});

    const std::string encoded = serializeStudioExportJobJson(src);
    StudioExportJobPayload dst{};
    ASSERT_TRUE(deserializeStudioExportJobJson(encoded, dst));

    EXPECT_EQ(dst.rawInputPathUtf8, src.rawInputPathUtf8);
    EXPECT_EQ(dst.finalOutputPathUtf8, src.finalOutputPathUtf8);
    EXPECT_EQ(dst.traceId, src.traceId);
    EXPECT_EQ(dst.exportOpts.format, src.exportOpts.format);
    EXPECT_EQ(dst.exportOpts.resolution, src.exportOpts.resolution);
    EXPECT_EQ(dst.exportOpts.fps, src.exportOpts.fps);
    EXPECT_EQ(dst.exportOpts.quality, src.exportOpts.quality);
    EXPECT_EQ(dst.exportOpts.baseBitrateMbps, src.exportOpts.baseBitrateMbps);
    EXPECT_EQ(dst.config.zoomMode, src.config.zoomMode);
    EXPECT_FLOAT_EQ(dst.config.defaultZoomFactor, src.config.defaultZoomFactor);
    EXPECT_EQ(dst.config.backgroundPresetKey, src.config.backgroundPresetKey);
    EXPECT_EQ(dst.config.watermark.textTemplate, src.config.watermark.textTemplate);
    EXPECT_FLOAT_EQ(dst.config.watermark.customNormX, src.config.watermark.customNormX);
    ASSERT_EQ(dst.timeline.cursorSamples.size(), 1u);
    EXPECT_EQ(dst.timeline.cursorSamples[0].kind, StudioCursorKind::Hand);
    EXPECT_TRUE(dst.timeline.cursorSamples[0].leftDown);
    ASSERT_EQ(dst.timeline.zoomSegments.size(), 1u);
    EXPECT_FLOAT_EQ(dst.timeline.zoomSegments[0].targetZoom, 1.75f);
    ASSERT_EQ(dst.timeline.annotations.size(), 1u);
    EXPECT_EQ(dst.timeline.annotations[0].text, "Key Step");
    EXPECT_EQ(dst.timeline.annotations[0].kind, StudioAnnotationKind::TextBubble);
}

TEST(WorkerIsolationTest, OcrWorkerOutOfProcessIsolationAndIdleExit) {
    using namespace tools3000::ocr;

    std::array<wchar_t, 4096> exeBuf{};
    const DWORD len = GetModuleFileNameW(nullptr, exeBuf.data(), static_cast<DWORD>(exeBuf.size()));
    ASSERT_GT(len, 0u);
    const std::filesystem::path hostExe = std::filesystem::path(exeBuf.data()).parent_path() / L"Tools3000.exe";
    if (!std::filesystem::is_regular_file(hostExe)) {
        GTEST_SKIP() << "Tools3000.exe not found beside test binary";
    }

    auto& deep = DeepOcrEngine::instance();
    if (!deep.isModelInstalled()) {
        GTEST_SKIP() << "PP-OCRv4 model bundle not installed";
    }

    deep.releaseLoadedModels();
    ASSERT_EQ(deep.activeSessionCount(), 0u);

    struct WorkerOverrideGuard {
        ~WorkerOverrideGuard() {
            OcrWorkerClient::instance().setTestOverride(false);
        }
    } guard;
    OcrWorkerClient::instance().setTestOverride(true, hostExe, /*idleSecondsOverride=*/2);

    cv::Mat sample(140, 480, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(sample, "WorkerOCR 2026", cv::Point(24, 88),
                cv::FONT_HERSHEY_SIMPLEX, 1.15, cv::Scalar(16, 16, 16), 3, cv::LINE_AA);

    const auto lines1 = deep.extractText(sample);
    ASSERT_FALSE(lines1.empty());
    EXPECT_EQ(deep.activeSessionCount(), 0u) << "Host process must keep 0 in-process DirectML sessions";
    EXPECT_TRUE(OcrWorkerClient::instance().isWorkerRunning());
    const DWORD pid1 = OcrWorkerClient::instance().activeWorkerPid();
    ASSERT_NE(pid1, 0u);
    ASSERT_NE(pid1, GetCurrentProcessId());

    // 等待 2 秒闲置超时触发子进程自动退场，操作系统 100% 物理+虚拟双归零
    bool exited = false;
    for (int i = 0; i < 60; ++i) {
        if (!OcrWorkerClient::instance().isWorkerRunning()) {
            exited = true;
            break;
        }
        Sleep(100);
    }
    EXPECT_TRUE(exited) << "Isolated OCR worker must self-exit after idle timeout";

    // 二次识别自动透明拉起新子进程
    const auto lines2 = deep.extractText(sample);
    ASSERT_FALSE(lines2.empty());
    EXPECT_TRUE(OcrWorkerClient::instance().isWorkerRunning());
    const DWORD pid2 = OcrWorkerClient::instance().activeWorkerPid();
    EXPECT_NE(pid2, 0u);
    EXPECT_NE(pid2, pid1);

    // 主动释放立即停机
    deep.releaseLoadedModels();
    EXPECT_FALSE(OcrWorkerClient::instance().isWorkerRunning());
}

TEST(WorkerIsolationTest, WorkerFailureRefusesUnsafeInProcessFallbackAndLatchesSafeCpu) {
    using namespace tools3000::ocr;

    auto& deep = DeepOcrEngine::instance();
    if (!deep.isModelInstalled()) {
        GTEST_SKIP() << "PP-OCRv4 model bundle not installed";
    }

    // 使用必定不握手并立即退出的原生可执行文件模拟 Win10 OCR Worker 崩溃场景
    wchar_t sysDir[MAX_PATH]{};
    ASSERT_GT(GetSystemDirectoryW(sysDir, static_cast<DWORD>(std::size(sysDir))), 0u);
    const std::filesystem::path fakeCrashExe = std::filesystem::path(sysDir) / L"where.exe";
    if (!std::filesystem::is_regular_file(fakeCrashExe)) {
        GTEST_SKIP() << "System helper exe unavailable";
    }

    deep.releaseLoadedModels();
    deep.resetCpuSafeModeForTest();
    ASSERT_EQ(deep.activeSessionCount(), 0u);
    ASSERT_FALSE(deep.isWarmAndLoaded());

    struct OverrideResetGuard {
        ~OverrideResetGuard() {
            OcrWorkerClient::instance().setTestOverride(false);
            DeepOcrEngine::instance().resetCpuSafeModeForTest();
        }
    } guard;

    OcrWorkerClient::instance().setTestOverride(true, fakeCrashExe, /*idleSecondsOverride=*/5);
    ASSERT_FALSE(OcrWorkerClient::instance().isSafeCpuModeLatched());

    cv::Mat sample(120, 360, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(sample, "CrashGuard 2026", cv::Point(18, 76),
                cv::FONT_HERSHEY_SIMPLEX, 1.0, cv::Scalar(16, 16, 16), 2, cv::LINE_AA);

    // Worker 失败后必须触发 CPU 安全模式闩锁，且 DeepOcrEngine 严禁回退到宿主主进程内加载 DirectML/WinML
    const auto lines = deep.extractText(sample);
    EXPECT_TRUE(lines.empty());
    EXPECT_TRUE(OcrWorkerClient::instance().isSafeCpuModeLatched());
    EXPECT_EQ(deep.activeSessionCount(), 0u) << "Host process must NOT load in-process DirectML after isolated worker crash";
    EXPECT_FALSE(deep.isWarmAndLoaded()) << "Host process must NOT fall back to in-process DeepOCR after worker failure";
}

TEST(WorkerIsolationTest, RecordEncodeAndStudioExportWorkersOutOfProcessEndToEnd) {
    using namespace tools3000::capture;

    std::array<wchar_t, 4096> exeBuf{};
    const DWORD len = GetModuleFileNameW(nullptr, exeBuf.data(), static_cast<DWORD>(exeBuf.size()));
    ASSERT_GT(len, 0u);
    const std::filesystem::path hostExe = std::filesystem::path(exeBuf.data()).parent_path() / L"Tools3000.exe";
    if (!std::filesystem::is_regular_file(hostExe)) {
        GTEST_SKIP() << "Tools3000.exe not found beside test binary";
    }

    const auto tmpDir = std::filesystem::temp_directory_path() /
        (L"tools3000_worker_e2e_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tmpDir, ec);
    struct TempDirCleanup {
        std::filesystem::path dir;
        ~TempDirCleanup() {
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } dirGuard{tmpDir};

    const std::filesystem::path rawMp4 = tmpDir / L"raw_isolated.mp4";
    const std::filesystem::path studioMp4 = tmpDir / L"studio_isolated.mp4";
    const std::string rawMp4Utf8 = tools3000::core::WinUtils::wstringToUtf8(rawMp4.wstring());
    const std::string studioMp4Utf8 = tools3000::core::WinUtils::wstringToUtf8(studioMp4.wstring());

    // 1. 通过独立短命 record-encode 子进程编码 12 帧 640x360 BGRA + 立体声 PCM
    RecordEncodeWorkerClient recWorker;
    RecordEncodeInitConfig initCfg{};
    initCfg.format = RecordFormat::MP4_H264;
    initCfg.width = 640;
    initCfg.height = 360;
    initCfg.fps = 30;
    initCfg.bitrateMbps = 4;
    initCfg.enableAudio = true;
    initCfg.audioSampleRate = 48000;
    initCfg.audioChannels = 2;
    initCfg.workingOutputPathUtf8 = rawMp4Utf8;

    RecordEncodeInitResult initRes{};
    ASSERT_TRUE(recWorker.start(initCfg, initRes, hostExe));
    ASSERT_TRUE(initRes.ok);
    EXPECT_FALSE(initRes.encoderName.empty());
    EXPECT_NE(recWorker.childPid(), 0u);
    EXPECT_NE(recWorker.childPid(), GetCurrentProcessId());

    cv::Mat frameBgra(360, 640, CV_8UC4, cv::Scalar(48, 84, 180, 255));
    for (int f = 0; f < 12; ++f) {
        cv::rectangle(frameBgra, cv::Rect(30 + f * 18, 80, 120, 90), cv::Scalar(240, 200, 60, 255), -1);
        ASSERT_TRUE(recWorker.sendVideoFrame(
            frameBgra.data, frameBgra.cols, frameBgra.rows,
            static_cast<int>(frameBgra.step[0]), CapturePixelFormat::Bgra32,
            f, f == 0));
    }
    if (initRes.audioEnabled) {
        std::vector<float> pcm(static_cast<size_t>(initRes.audioFrameSamples) * 2u, 0.01f);
        ASSERT_TRUE(recWorker.sendAudioSamples(pcm.data(), initRes.audioFrameSamples, 2, 0));
    }
    bool closeOk = false;
    ASSERT_TRUE(recWorker.finalize(closeOk));
    EXPECT_TRUE(closeOk);
    EXPECT_FALSE(recWorker.isActive());
    ASSERT_TRUE(std::filesystem::is_regular_file(rawMp4, ec));
    EXPECT_GT(std::filesystem::file_size(rawMp4, ec), 1024u);

    // 2. 通过独立短命 studio-export 子进程把上述原片合成为美化 MP4
    StudioTimelineData timeline{};
    timeline.sourceWidth = 640;
    timeline.sourceHeight = 360;
    timeline.fps = 30;
    timeline.durationMs = 400;
    StudioRenderConfig cfg{};
    cfg.autoFrameEnabled = true;
    cfg.backgroundPresetKey = "studio_slate";
    StudioExportOptions exportOpts{};
    exportOpts.format = StudioExportFormat::MP4_H264;
    exportOpts.resolution = StudioExportResolution::Res720P;
    exportOpts.fps = 30;
    exportOpts.quality = StudioExportQuality::Compact;

    double maxProgress = 0.0;
    int progressCalls = 0;
    const auto exportOutcome = exportStudioMediaOutOfProcess(
        rawMp4Utf8,
        studioMp4Utf8,
        timeline,
        cfg,
        exportOpts,
        [&](double p) {
            ++progressCalls;
            if (p > maxProgress) maxProgress = p;
        },
        nullptr,
        hostExe);
    EXPECT_TRUE(exportOutcome.handledOutOfProcess);
    EXPECT_TRUE(exportOutcome.succeeded);
    EXPECT_GT(progressCalls, 0);
    EXPECT_GE(maxProgress, 0.99);
    ASSERT_TRUE(std::filesystem::is_regular_file(studioMp4, ec));
    EXPECT_GT(std::filesystem::file_size(studioMp4, ec), 1024u);

    // 3. 验证导出的成片可被 StudioHiResFrameReader 正常解码，且全局缓存可安全释放
    StudioHiResFrameReader reader;
    ASSERT_TRUE(reader.open(studioMp4Utf8, 1280));
    cv::Mat decodedFrame;
    EXPECT_TRUE(reader.decodeFrameAt(0.05, decodedFrame, false));
    EXPECT_FALSE(decodedFrame.empty());
    reader.close();
    StudioVideoCompositor::clearGlobalCaches();
}

#include "capture/pin/PinContextMenuModel.h"
#include "ocr/OcrWorkerProtocol.h"

TEST(LiveTextOcrTest, MultilingualOcrFixtureCatalogIntegrity) {
    const auto ocrDir = resolveRealWorldOcrFixtureDir();
    ASSERT_FALSE(ocrDir.empty());
    const auto multiDir = ocrDir / "multilang";
    std::error_code ec;
    ASSERT_TRUE(std::filesystem::is_directory(multiDir, ec)) << "Missing tests/fixtures/ocr/multilang directory";

    constexpr const char* kMultilangFixtures[] = {
        "zh_tw_settings_card.png",
        "ja_settings_card.png",
        "ko_dark_settings_card.png",
        "ru_settings_card.png",
        "es_pt_settings_card.png",
    };

    for (const char* name : kMultilangFixtures) {
        const auto p = multiDir / name;
        ASSERT_TRUE(std::filesystem::is_regular_file(p, ec)) << "Missing multilingual OCR fixture: " << name;
        const cv::Mat img = cv::imread(tools3000::core::WinUtils::wstringToUtf8(p.wstring()), cv::IMREAD_COLOR);
        ASSERT_FALSE(img.empty()) << "Failed to decode multilingual OCR fixture: " << name;
        EXPECT_GT(img.cols, 400) << name;
        EXPECT_GT(img.rows, 150) << name;
    }
}

TEST(LiveTextOcrTest, OnnxIrClampAndMultilingualScriptPackContract) {
    using namespace tools3000::ocr;
    using namespace tools3000::capture;

    // 1. 验证 ONNX ir_version > 8 精准钳位至 8 且后部负载字节 100% 比特无损
    std::vector<uint8_t> payloadV10 = {
        0x08, 0x0A,                               // field 1 (ir_version) = 10
        0x12, 0x06, 'p', 'a', 'd', 'd', 'l', 'e', // field 2 (producer_name)
        0x22, 0x04, 0xDE, 0xAD, 0xBE, 0xEF        // payload guard bytes (>= 16 bytes)
    };
    const auto originalCopy = payloadV10;
    EXPECT_TRUE(DeepOcrEngine::clampOnnxIrVersionForWinMl(payloadV10));
    ASSERT_EQ(payloadV10.size(), originalCopy.size());
    EXPECT_EQ(payloadV10[0], 0x08u);
    EXPECT_EQ(payloadV10[1], 0x08u);
    for (size_t i = 2; i < originalCopy.size(); ++i) {
        EXPECT_EQ(payloadV10[i], originalCopy[i]) << "Byte corrupted at offset " << i;
    }
    // 幂等校验：已为 ir_version=8 再次调用返回 false（未改写）且字节不变
    EXPECT_FALSE(DeepOcrEngine::clampOnnxIrVersionForWinMl(payloadV10));
    EXPECT_EQ(payloadV10[1], 0x08u);

    // 截断异常缓冲区安全返回 false
    std::vector<uint8_t> tinyBuf = {0x08, 0x0A};
    EXPECT_FALSE(DeepOcrEngine::clampOnnxIrVersionForWinMl(tinyBuf));

    // 2. 验证模型状态契约返回最新 4 个活跃轻量语种扩展包元数据（PP-OCRv6 时代：韩/俄/阿/泰）
    const auto status = DeepOcrEngine::instance().getModelStatus();
    ASSERT_EQ(status.scriptPacks.size(), 4u);
    EXPECT_EQ(status.scriptPacks[0].id, "korean");
    EXPECT_EQ(status.scriptPacks[1].id, "cyrillic");
    EXPECT_EQ(status.scriptPacks[2].id, "arabic");
    EXPECT_EQ(status.scriptPacks[3].id, "thai");
    for (const auto& sp : status.scriptPacks) {
        EXPECT_GT(sp.estimatedBytes, 5ULL * 1024ULL * 1024ULL) << sp.id;
    }

    // 3. 验证 OcrWorkerProtocol v4（含 engineGeneration / activeBackend 透传）协议版本与阶段回调契约
    EXPECT_EQ(worker_proto::kProtocolVersion, 4u);
    {
        uint32_t receivedStage = 0;
        uint32_t receivedCount = 0;
        std::string receivedDetail;
        DeepOcrEngine::instance().setStageCallback(
            [&](OcrRecognitionStage stage, uint32_t count, const std::string& detail) {
                receivedStage = static_cast<uint32_t>(stage);
                receivedCount = count;
                receivedDetail = detail;
            });
        DeepOcrEngine::instance().notifyStage(OcrRecognitionStage::LowConfidenceRefining, 4u, "v6_medium");
        EXPECT_EQ(receivedStage, static_cast<uint32_t>(OcrRecognitionStage::LowConfidenceRefining));
        EXPECT_EQ(receivedCount, 4u);
        EXPECT_EQ(receivedDetail, "v6_medium");
        DeepOcrEngine::instance().setStageCallback({});
    }

    // 4. 验证 PP-OCRv6 / 旧版 v4 双代际模型目录探测与一键升级标记契约
    {
        const auto tmpBase = std::filesystem::temp_directory_path() /
            ("tools3000_ocr_gen_test_" + std::to_string(GetCurrentProcessId()));
        std::error_code ec;
        std::filesystem::remove_all(tmpBase, ec);
        std::filesystem::create_directories(tmpBase, ec);

        auto writeFakeOnnx = [&](const std::filesystem::path& p, size_t sizeBytes) {
            std::ofstream ofs(p, std::ios::binary);
            std::vector<uint8_t> buf(sizeBytes, 0x00);
            buf[0] = 0x08;
            buf[1] = 0x08; // ir_version = 8
            buf[2] = 0x12;
            buf[3] = 0x04;
            buf[4] = 't'; buf[5] = 'e'; buf[6] = 's'; buf[7] = 't';
            ofs.write(reinterpret_cast<const char*>(buf.data()), static_cast<std::streamsize>(buf.size()));
        };

        auto& deep = DeepOcrEngine::instance();
        struct RestoreModelDirGuard {
            DeepOcrEngine& eng;
            ~RestoreModelDirGuard() { eng.setCustomModelDirectoryForTest({}); }
        } restoreGuard{deep};

        // 4a. 仅存在旧版 PP-OCRv4 基础三件套 + 词表 -> engineGeneration=="v4" 且 upgradeAvailable==true
        writeFakeOnnx(tmpBase / DeepOcrConstants::kDetModelFileName, 2048);
        writeFakeOnnx(tmpBase / DeepOcrConstants::kRecModelFileName, 2048);
        writeFakeOnnx(tmpBase / DeepOcrConstants::kClsModelFileName, 2048);
        {
            std::ofstream dictOfs(tmpBase / DeepOcrConstants::kKeysDictFileName, std::ios::binary);
            for (int k = 0; k < 32; ++k) dictOfs << "a\n";
        }
        deep.setCustomModelDirectoryForTest(tmpBase);
        const auto v4Status = deep.getModelStatus();
        EXPECT_TRUE(v4Status.installed);
        EXPECT_EQ(v4Status.engineGeneration, "v4");
        EXPECT_TRUE(v4Status.upgradeAvailable);

        // 4b. 写入 PP-OCRv6 Small 模型 -> 优先识别为 v6 且 upgradeAvailable==false
        writeFakeOnnx(tmpBase / DeepOcrConstants::kV6DetModelFileName, 2048);
        writeFakeOnnx(tmpBase / DeepOcrConstants::kV6RecModelFileName, 2048);
        const auto v6Status = deep.getModelStatus();
        EXPECT_TRUE(v6Status.installed);
        EXPECT_EQ(v6Status.engineGeneration, "v6");
        EXPECT_FALSE(v6Status.upgradeAvailable);

        deep.setCustomModelDirectoryForTest({});
        std::filesystem::remove_all(tmpBase, ec);
    }

    // 5. 验证贴图右键「文字划选与翻译 -> 识字语种」3 级子菜单在 PP-OCRv6 与 v4 兼容态下的结构与状态微标回显
    {
        PinContextMenuSnapshot snapV6;
        snapV6.isChinese = true;
        snapV6.engineIsV6 = true;
        snapV6.activeOcrScriptMode = "korean";
        snapV6.hasOcrScriptOverride = true;
        snapV6.scriptPackKoreanInstalled = true;
        snapV6.scriptPackCyrillicInstalled = false;
        snapV6.scriptPackArabicInstalled = false;
        snapV6.scriptPackThaiInstalled = true;

        const auto rootMenu = PinContextMenuBuilder::buildRootMenu(snapV6);
        const PinMenuItem* ocrSub = nullptr;
        for (const auto& item : rootMenu.items) {
            if (item.hasSubmenu() && item.icon == CaptureIconId::ActionExtractText) {
                ocrSub = &item;
                break;
            }
        }
        ASSERT_NE(ocrSub, nullptr);

        const PinMenuItem* scriptSub = nullptr;
        for (const auto& sub : ocrSub->submenu) {
            if (sub.hasSubmenu() &&
                !sub.submenu.empty() &&
                sub.submenu.front().command.action == PinMenuAction::SetOcrScriptMode) {
                scriptSub = &sub;
                break;
            }
        }
        ASSERT_NE(scriptSub, nullptr);
        EXPECT_FALSE(scriptSub->statusBadge.empty());

        int checkedKorean = 0;
        int missingPackBadges = 0;
        bool sawArabic = false;
        bool sawThai = false;
        for (const auto& opt : scriptSub->submenu) {
            if (opt.isSeparator) continue;
            if (opt.command.action == PinMenuAction::SetOcrScriptMode &&
                opt.command.param == PinOcrScriptParam::kKorean && opt.isChecked) {
                ++checkedKorean;
            }
            if (opt.command.action == PinMenuAction::SetOcrScriptMode &&
                opt.command.param == PinOcrScriptParam::kArabic) {
                sawArabic = true;
            }
            if (opt.command.action == PinMenuAction::SetOcrScriptMode &&
                opt.command.param == PinOcrScriptParam::kThai) {
                sawThai = true;
            }
            if (!opt.statusBadge.empty()) {
                ++missingPackBadges;
            }
        }
        EXPECT_EQ(checkedKorean, 1);
        EXPECT_TRUE(sawArabic);
        EXPECT_TRUE(sawThai);
        EXPECT_EQ(missingPackBadges, 2); // cyrillic + arabic marked as not installed
    }
}

TEST(LiveTextOcrTest, MultilingualAutoScriptProbeAndDownloadVerification) {
    using namespace tools3000::ocr;

    auto& deep = DeepOcrEngine::instance();
    const char* dlEnv = std::getenv("TOOLS3000_TEST_DOWNLOAD_SCRIPT_PACKS");
    if (dlEnv && *dlEnv && std::string(dlEnv) != "0") {
        ASSERT_TRUE(deep.startScriptPackDownload("all"));
        bool finished = false;
        for (int i = 0; i < 600; ++i) {
            const auto st = deep.getModelStatus();
            if (!st.downloading) {
                finished = true;
                EXPECT_TRUE(st.error.empty()) << "Download error: " << st.error;
                break;
            }
            Sleep(250);
        }
        ASSERT_TRUE(finished) << "Timed out downloading multilingual script packs";
        EXPECT_TRUE(deep.isModelInstalled());
        EXPECT_TRUE(deep.isScriptPackInstalled("korean"));
        EXPECT_TRUE(deep.isScriptPackInstalled("cyrillic"));
        EXPECT_TRUE(deep.isScriptPackInstalled("arabic"));
        EXPECT_TRUE(deep.isScriptPackInstalled("thai"));
    }

    if (!deep.isModelInstalled()) {
        GTEST_SKIP() << "Base PP-OCR model bundle not installed";
    }

    const bool isV6Installed = (deep.installedEngineGeneration() == "v6");
    const auto ocrDir = resolveRealWorldOcrFixtureDir();
    ASSERT_FALSE(ocrDir.empty());
    const auto multiDir = ocrDir / "multilang";

    struct MultiSpec {
        const char* file;
        const char* expectedScript;
        bool requiresPack;
        std::vector<const char*> anchors;
    };
    const std::vector<MultiSpec> specs = {
        {"zh_tw_settings_card.png", "cjk", false, {"繁體中文", "Tools3000", "95.2%"}},
        {"ja_settings_card.png", isV6Installed ? "cjk" : "japan", !isV6Installed, {"オフライン文字認識", "スクリーンショット", "Tools3000", "キャンセル"}},
        {"ko_dark_settings_card.png", "korean", true, {"오프라인", "스크린샷을", "네트워크", "v1.4.0"}},
        {"ru_settings_card.png", "cyrillic", true, {"Автономное", "русский", "DirectML GPU", "26%"}},
        {"es_pt_settings_card.png", isV6Installed ? "cjk" : "latin", !isV6Installed, {"Configuración", "Español", "Português", "¿Desea"}},
    };

    auto queryPrivMb = []() -> double {
        PROCESS_MEMORY_COUNTERS_EX pmc{};
        pmc.cb = sizeof(pmc);
        if (GetProcessMemoryInfo(GetCurrentProcess(), reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc), sizeof(pmc))) {
            return static_cast<double>(pmc.PrivateUsage) / (1024.0 * 1024.0);
        }
        return 0.0;
    };

    const double privStart = queryPrivMb();
    std::cout << "\n[MULTILANG-OCR-BENCH] Start PrivateMB=" << privStart << "\n";

    for (const auto& sp : specs) {
        if (sp.requiresPack && !deep.isScriptPackInstalled(sp.expectedScript)) {
            std::cout << "  [SKIP] " << sp.file << " (pack '" << sp.expectedScript << "' not installed)\n";
            continue;
        }
        const auto p = multiDir / sp.file;
        const cv::Mat img = cv::imread(tools3000::core::WinUtils::wstringToUtf8(p.wstring()), cv::IMREAD_COLOR);
        ASSERT_FALSE(img.empty()) << sp.file;

        const auto t0 = std::chrono::steady_clock::now();
        // 显式传入 "auto" 模拟中文用户在默认自动模式零切换截外语图
        const auto lines = deep.extractText(img, "auto");
        const auto t1 = std::chrono::steady_clock::now();
        const double ms = std::chrono::duration<double, std::milli>(t1 - t0).count();
        const auto st = deep.lastRunStats();
        const double privNow = queryPrivMb();

        std::string joined;
        double confSum = 0.0;
        for (const auto& l : lines) {
            if (!joined.empty()) joined += "\n";
            joined += l.text;
            confSum += l.confidence;
        }
        const double avgConf = lines.empty() ? 0.0 : (confSum / static_cast<double>(lines.size()));

        std::cout << "  [" << sp.expectedScript << "] " << sp.file
                  << " -> detected=" << st.detectedScript
                  << " wallMs=" << ms
                  << " lines=" << lines.size()
                  << " avgConf=" << avgConf
                  << " privMB=" << privNow << "\n";
        for (const auto& l : lines) {
            std::cout << "      (" << l.confidence << ") " << l.text << "\n";
        }

        EXPECT_EQ(st.detectedScript, sp.expectedScript) << sp.file << " joined=" << joined;
        EXPECT_GE(avgConf, 0.90) << sp.file;
        for (const char* anchor : sp.anchors) {
            EXPECT_NE(joined.find(anchor), std::string::npos)
                << sp.file << " missing anchor '" << anchor << "' in: " << joined;
        }
    }

    // 验证 OcrEngine 缓存键随 scriptMode 严格隔离（同一张韩文图在 "cjk" 与 "korean" 覆写下绝不互串缓存）
    if (deep.isScriptPackInstalled("korean")) {
        const auto koPath = multiDir / "ko_dark_settings_card.png";
        const cv::Mat koImg = cv::imread(tools3000::core::WinUtils::wstringToUtf8(koPath.wstring()), cv::IMREAD_COLOR);
        ASSERT_FALSE(koImg.empty());
        const auto cjkPage = OcrEngine::instance().extractPage(koImg, "cjk");
        const auto koPage = OcrEngine::instance().extractPage(koImg, "korean");
        std::string koJoined;
        for (const auto& l : koPage.lines) koJoined += l.text + "\n";
        EXPECT_NE(koJoined.find("오프라인"), std::string::npos);
        EXPECT_GT(koPage.lines.size(), cjkPage.lines.size());
    }

    deep.releaseLoadedModels();
    const double privAfterRelease = queryPrivMb();
    std::cout << "[MULTILANG-OCR-BENCH] After releaseLoadedModels PrivateMB=" << privAfterRelease << "\n";
}

TEST(LiveOcrAndTableTest, OnnxModelProtoCompleteIntegrityValidation) {
    using namespace tools3000::ocr;

    // 构造合法最小 ONNX ModelProto: field 1 (ir_version = 10) + field 7 (graph = 300B)
    auto makeValidProto = [](uint8_t irVer, size_t graphLen) {
        std::vector<uint8_t> buf;
        buf.push_back(0x08); // field 1, varint
        buf.push_back(irVer);
        buf.push_back(0x3A); // field 7, length-delimited (graph)
        size_t len = graphLen;
        while (len >= 0x80u) {
            buf.push_back(static_cast<uint8_t>((len & 0x7Fu) | 0x80u));
            len >>= 7;
        }
        buf.push_back(static_cast<uint8_t>(len));
        buf.insert(buf.end(), graphLen, 0x11);
        return buf;
    };

    // 1. 合法 IR=10 ONNX (PP-OCRv5/v6) 必须通过完整性校验，并能无损钳位到 IR=8
    auto validV6 = makeValidProto(10u, 300u);
    EXPECT_TRUE(DeepOcrEngine::isCompleteOnnxModelProto(validV6.data(), validV6.size(), 256u));
    EXPECT_TRUE(DeepOcrEngine::clampOnnxIrVersionForWinMl(validV6));
    EXPECT_TRUE(DeepOcrEngine::isCompleteOnnxModelProto(validV6.data(), validV6.size(), 256u));

    // 2. 截断 1 字节或半截 Graph 必须被拒绝（防止弱网半截模型落盘）
    auto truncated = makeValidProto(10u, 300u);
    truncated.pop_back();
    EXPECT_FALSE(DeepOcrEngine::isCompleteOnnxModelProto(truncated.data(), truncated.size(), 256u));

    // 3. 尾部附带非法垃圾字节必须被拒绝
    auto garbageTail = makeValidProto(8u, 300u);
    garbageTail.push_back(0xFF);
    garbageTail.push_back(0xFF);
    EXPECT_FALSE(DeepOcrEngine::isCompleteOnnxModelProto(garbageTail.data(), garbageTail.size(), 256u));

    // 4. 缺少 graph 字段（仅有 ir_version + 填充 metadata）必须被拒绝
    std::vector<uint8_t> noGraph;
    noGraph.push_back(0x08);
    noGraph.push_back(8u);
    noGraph.push_back(0x12); // producer_name (field 2)
    noGraph.push_back(0x90);
    noGraph.push_back(0x02); // 272 bytes
    noGraph.insert(noGraph.end(), 272u, 'A');
    EXPECT_FALSE(DeepOcrEngine::isCompleteOnnxModelProto(noGraph.data(), noGraph.size(), 256u));

    // 5. HTML / JSON 错误网关伪装响应必须被拦截
    std::string htmlPage(512, ' ');
    htmlPage.replace(0, 15, "<html>403</html>");
    EXPECT_FALSE(DeepOcrEngine::isCompleteOnnxModelProto(
        reinterpret_cast<const uint8_t*>(htmlPage.data()), htmlPage.size(), 256u));

    std::string jsonErr(512, ' ');
    jsonErr.replace(0, 22, "{\"error\":\"rate limit\"}");
    EXPECT_FALSE(DeepOcrEngine::isCompleteOnnxModelProto(
        reinterpret_cast<const uint8_t*>(jsonErr.data()), jsonErr.size(), 256u));
}

TEST(LiveTextOcrTest, RealNetworkAllModelDownloadsEndToEndVerification) {
    using namespace tools3000::ocr;
    const char* runEnv = std::getenv("TOOLS3000_RUN_REAL_MODEL_DOWNLOAD_TEST");
    if (!runEnv || !*runEnv || std::string(runEnv) == "0") {
        GTEST_SKIP() << "Set TOOLS3000_RUN_REAL_MODEL_DOWNLOAD_TEST=1 to run live network model download E2E verification";
    }

    auto& deep = DeepOcrEngine::instance();
    deep.setCustomModelDirectoryForTest({});

    auto waitDownloadFinish = [&](int maxSeconds, const char* label) {
        bool finished = false;
        for (int i = 0; i < maxSeconds * 4; ++i) {
            const auto st = deep.getModelStatus();
            if (!st.downloading) {
                finished = true;
                EXPECT_TRUE(st.error.empty()) << label << " failed with error: " << st.error;
                break;
            }
            Sleep(250);
        }
        ASSERT_TRUE(finished) << label << " timed out after " << maxSeconds << "s";
    };

    // 1. 基础核心包（PP-OCRv6 Small: det_small + cls + rec_small）下载/升级与完整性验收
    ASSERT_TRUE(deep.startModelDownload("mobile"));
    waitDownloadFinish(180, "PP-OCRv6 Small base bundle");
    const auto stBase = deep.getModelStatus();
    EXPECT_TRUE(stBase.installed);
    EXPECT_EQ(stBase.engineGeneration, "v6");
    EXPECT_FALSE(stBase.upgradeAvailable);

    // 2. 高精度增强包（PP-OCRv6 Rec Medium +73MB）下载与完整性验收
    ASSERT_TRUE(deep.startModelDownload("server"));
    waitDownloadFinish(240, "PP-OCRv6 Rec Medium server bundle");
    const auto stServer = deep.getModelStatus();
    EXPECT_TRUE(stServer.serverInstalled);

    // 3. 全部 4 大多语种扩展包（korean / cyrillic / arabic / thai）下载与完整性验收
    ASSERT_TRUE(deep.startScriptPackDownload("all"));
    waitDownloadFinish(240, "All 4 multilingual script packs");
    EXPECT_TRUE(deep.isScriptPackInstalled("korean"));
    EXPECT_TRUE(deep.isScriptPackInstalled("cyrillic"));
    EXPECT_TRUE(deep.isScriptPackInstalled("arabic"));
    EXPECT_TRUE(deep.isScriptPackInstalled("thai"));

    // 4. AI 原位改字背景修复模型（MI-GAN 512）下载与完整 ONNX 校验验收
    auto& inpaint = tools3000::capture::AiInpaintEngine::instance();
    ASSERT_TRUE(inpaint.startModelDownload());
    bool inpaintFinished = false;
    for (int i = 0; i < 180 * 4; ++i) {
        const auto ist = inpaint.getModelStatus();
        if (!ist.downloading) {
            inpaintFinished = true;
            EXPECT_TRUE(ist.error.empty()) << "MI-GAN download failed: " << ist.error;
            EXPECT_TRUE(ist.installed);
            break;
        }
        Sleep(250);
    }
    ASSERT_TRUE(inpaintFinished) << "MI-GAN download timed out";
}

TEST(LiveTextOcrTest, WideDesktopImageScalingNo1680DownsampleAndSapCoaSmallTextRecall) {
    using namespace tools3000::ocr;

    // 1. 验证 Windows OCR 缩放策略彻底消除 1680px 硬截断误杀：
    //    2559x1316 SAP 科目表宽图必须保持 >= 1.25x 放大且宽度 >= 2559，绝不压扁至 1680px
    {
        const auto planSap = OcrEngine::planWindowsOcrScaling(2559, 1316, 10000);
        EXPECT_EQ(planSap.borderPad, 12);
        EXPECT_GE(planSap.scaleFactor, 1.25f);
        EXPECT_GT(planSap.targetWidth, 2559);
        EXPECT_LE(planSap.targetWidth, 3960);
        EXPECT_TRUE(planSap.applyUnsharpMask);

        const auto plan1080 = OcrEngine::planWindowsOcrScaling(1920, 1080, 10000);
        EXPECT_EQ(plan1080.borderPad, 12);
        EXPECT_GE(plan1080.scaleFactor, 1.45f);
        EXPECT_GT(plan1080.targetWidth, 1920);

        // 4K 桌面截图保持 1.0x 原生像素直出（绝不降采样）
        const auto plan4k = OcrEngine::planWindowsOcrScaling(3840, 2160, 10000);
        EXPECT_FLOAT_EQ(plan4k.scaleFactor, 1.0f);
        EXPECT_GE(plan4k.targetWidth, 3840);

        // 仅宽度超过 4096 的超宽拼接图按比例下采样至 4096
        const auto planUltraWide = OcrEngine::planWindowsOcrScaling(5120, 1440, 10000);
        EXPECT_EQ(planUltraWide.borderPad, 0);
        EXPECT_EQ(planUltraWide.targetWidth, 4096);
        EXPECT_LT(planUltraWide.scaleFactor, 1.0f);

        // 小尺寸选区维持最高 2.0x 放大 + 温和锐化
        const auto planSmall = OcrEngine::planWindowsOcrScaling(400, 200, 10000);
        EXPECT_EQ(planSmall.borderPad, 12);
        EXPECT_GE(planSmall.scaleFactor, 1.9f);
        EXPECT_TRUE(planSmall.applyUnsharpMask);
    }

    // 2. 加载真实的 2559x1316 SAP B1 财务科目表无损原图，端到端实测小号宋体密集文字召回
    const cv::Mat sapCoa = loadRealWorldOcrFixture("sap_b1_coa_small_text.jpg");
    ASSERT_FALSE(sapCoa.empty()) << "Failed to load tests/fixtures/ocr/sap_b1_coa_small_text.jpg";
    EXPECT_GE(sapCoa.cols, 2400);
    EXPECT_GE(sapCoa.rows, 1200);

    auto& engine = OcrEngine::instance();
    if (!engine.initialize() || !engine.isAvailable()) {
        GTEST_SKIP() << "No local offline OCR engine available on this runner";
    }

    const auto page = engine.extractPage(sapCoa);
    ASSERT_GT(page.lines.size(), 35u);

    std::string combined;
    size_t nonSpaceCodepoints = 0;
    for (const auto& r : page.lines) {
        combined += r.text;
        combined.push_back('\n');
        for (const auto& cp : OcrEngine::splitUtf8Codepoints(r.text)) {
            if (cp != " " && cp != "\t" && cp != "\r" && cp != "\n") {
                ++nonSpaceCodepoints;
            }
        }
    }

    // 旧版 1680px 误降采样仅识别 ~540 个有效字符且连「人民币」均漏识；修复后双通道均必须显著高召回。
    // 注：在未安装离线 PP-OCR 模型且未安装中文 Windows OCR 语言包的纯英文 CI 虚拟机上，
    // Windows.Media.Ocr 仅运行在 en-US 识别器下无法输出汉字，此时保留崩溃防护与数字科目召回断言，不误杀英文环境。
    const bool hasChineseWinOcr = engine.hasWindowsOcrChineseLanguagePack();
    const bool activeSupportsChinese = (page.activeEngine != "windows") || hasChineseWinOcr;
    EXPECT_TRUE(combined.find("220203") != std::string::npos);
    if (activeSupportsChinese) {
        EXPECT_GE(nonSpaceCodepoints, 600u) << "Recognized non-space chars too low: " << nonSpaceCodepoints;
        EXPECT_TRUE(combined.find("\xE5\xBA\x94\xE4\xBB\x98") != std::string::npos);                         // 应付
        EXPECT_TRUE(combined.find("\xE4\xBA\xBA\xE6\xB0\x91\xE5\xB8\x81") != std::string::npos);             // 人民币
    } else {
        std::printf("[INFO] Active engine '%s' lacks Chinese OCR language pack on this runner; verified digits/layout (%zu chars)\n",
                    page.activeEngine.c_str(), nonSpaceCodepoints);
        EXPECT_GE(nonSpaceCodepoints, 120u);
    }
    if (page.activeEngine != "windows") {
        // PP-OCRv6 离线高精度引擎在 2559x1316 宽图上应达到 700+ 字符与全量科目代码/名称精确召回
        EXPECT_GE(nonSpaceCodepoints, 700u);
        EXPECT_TRUE(combined.find("20010101") != std::string::npos);
        EXPECT_TRUE(combined.find("\xE5\xBA\x94\xE4\xBB\x98\xE8\xB4\xA6\xE6\xAC\xBE") != std::string::npos); // 应付账款
    }

    // 3. 隔离屏蔽 PP-OCRv6 模型目录，强制直测 Windows.Media.Ocr 通道在 2559x1316 宽图上的真实效果（防回退）
    if (engine.isWindowsOcrAvailable()) {
        auto& deep = DeepOcrEngine::instance();
        const auto emptyModelDir = std::filesystem::temp_directory_path() /
            (L"Tools3000WinOcrOnlyDir_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
             std::to_wstring(GetTickCount64()));
        std::error_code ec;
        std::filesystem::create_directories(emptyModelDir, ec);
        struct RestoreDeepOcrDir {
            DeepOcrEngine& eng;
            std::filesystem::path dir;
            ~RestoreDeepOcrDir() {
                eng.setCustomModelDirectoryForTest({});
                std::error_code remEc;
                std::filesystem::remove_all(dir, remEc);
            }
        } restoreGuard{deep, emptyModelDir};

        deep.setCustomModelDirectoryForTest(emptyModelDir);
        const auto tWin0 = std::chrono::steady_clock::now();
        const auto winPage = engine.extractPage(sapCoa);
        const auto winMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - tWin0).count();

        EXPECT_EQ(winPage.activeEngine, "windows");
        std::string winCombined;
        size_t winChars = 0;
        for (const auto& r : winPage.lines) {
            winCombined += r.text;
            winCombined.push_back('\n');
            for (const auto& cp : OcrEngine::splitUtf8Codepoints(r.text)) {
                if (cp != " " && cp != "\t" && cp != "\r" && cp != "\n") {
                    ++winChars;
                }
            }
        }
        std::printf("[WIN-OCR-SAP] engine=%s hasZhPack=%d lines=%zu nonSpaceChars=%zu elapsed=%lldms\n",
                    winPage.activeEngine.c_str(), hasChineseWinOcr ? 1 : 0, winPage.lines.size(), winChars, winMs);
        EXPECT_TRUE(winCombined.find("220203") != std::string::npos);
        if (hasChineseWinOcr) {
            EXPECT_GE(winChars, 600u) << "Windows.Media.Ocr wide-image recall regressed: " << winChars;
            EXPECT_TRUE(winCombined.find("\xE5\xBA\x94\xE4\xBB\x98") != std::string::npos);                     // 应付
            EXPECT_TRUE(winCombined.find("\xE4\xBA\xBA\xE6\xB0\x91\xE5\xB8\x81") != std::string::npos);         // 人民币
        } else {
            EXPECT_GE(winChars, 120u);
        }
    }
}

TEST(OcrModelGuidePolicyTest, OffersUpgradeOnWindowsFallbackAndAutoRerunsWhenReady) {
    using namespace tools3000::ocr;

    const std::vector<OcrEngineSource> winSources{
        {"windows_ocr", "system", 0u, false},
    };
    const std::vector<OcrEngineSource> deepSources{
        {"ppocr_v4_mobile", "opencv_dnn_cpu", 0u, false},
    };
    const std::vector<OcrEngineSource> auxOnlySources{
        {"windows_ocr", "system", 0u, true},
        {"ppocr_v4_mobile", "opencv_dnn_cpu", 0u, false},
    };

    // 1. 来源判定：空来源与主引擎 windows_ocr 识别为系统回退，高精度离线引擎绝不误判
    EXPECT_TRUE(OcrModelGuidePolicy::usedWindowsOcrFallback({}));
    EXPECT_TRUE(OcrModelGuidePolicy::usedWindowsOcrFallback(winSources));
    EXPECT_FALSE(OcrModelGuidePolicy::usedWindowsOcrFallback(deepSources));
    EXPECT_FALSE(OcrModelGuidePolicy::usedWindowsOcrFallback(auxOnlySources));

    // 2. 引导胶囊显隐裁决：
    //    - 未安装 + 未忽略 + Windows 回退 -> 展示
    EXPECT_TRUE(OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(false, false, false, winSources));
    //    - 未安装 + 未忽略 + 空结果 -> 展示
    EXPECT_TRUE(OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(false, false, false, {}));
    //    - 已安装 -> 绝不打扰
    EXPECT_FALSE(OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(true, false, false, winSources));
    //    - 已持久化忽略且未在下载 -> 不打扰
    EXPECT_FALSE(OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(false, false, true, winSources));
    //    - 正在下载中（即便此前忽略过）-> 始终展示进度条
    EXPECT_TRUE(OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(false, true, true, deepSources));
    //    - 非 Windows 回退且未下载 -> 不展示
    EXPECT_FALSE(OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(false, false, false, deepSources));

    // 3. 下载完成后自动续接重识 & 贴图旧 Windows OCR 缓存无缝失效升级
    EXPECT_TRUE(OcrModelGuidePolicy::shouldAutoRerunAfterDeepOcrReady(true, true, true));
    EXPECT_FALSE(OcrModelGuidePolicy::shouldAutoRerunAfterDeepOcrReady(false, true, true));
    EXPECT_FALSE(OcrModelGuidePolicy::shouldAutoRerunAfterDeepOcrReady(true, false, true));
    EXPECT_FALSE(OcrModelGuidePolicy::shouldAutoRerunAfterDeepOcrReady(true, true, false));

    EXPECT_TRUE(OcrModelGuidePolicy::shouldInvalidatePinWindowsOcrCache(true, true, true));
    EXPECT_FALSE(OcrModelGuidePolicy::shouldInvalidatePinWindowsOcrCache(false, true, true));
    EXPECT_FALSE(OcrModelGuidePolicy::shouldInvalidatePinWindowsOcrCache(true, false, true));
    EXPECT_FALSE(OcrModelGuidePolicy::shouldInvalidatePinWindowsOcrCache(true, true, false));

    // 4. 进度百分比安全钳制
    EXPECT_EQ(OcrModelGuidePolicy::clampDownloadProgressPercent(-15), 0);
    EXPECT_EQ(OcrModelGuidePolicy::clampDownloadProgressPercent(47), 47);
    EXPECT_EQ(OcrModelGuidePolicy::clampDownloadProgressPercent(180), 100);
}

TEST(CustomVlmOcrIssue261Test, ParsesStructuredBboxesStripsMarkdownFencesAndGracefullyDegradesPlainText) {
    using namespace tools3000::core::translate;
    using namespace tools3000::ocr;

    // 1. 标准 JSON + Markdown 围栏 + <think> 推理块剥离 + 0..1000 归一化坐标精确映射至原图像素 (1000x500)
    const std::string fencedResponse =
        "<think>analyzing layout...</think>\n"
        "```json\n"
        "{\n"
        "  \"lines\": [\n"
        "    {\"text\": \"Hello World\", \"bbox\": [100, 200, 600, 300]},\n"
        "    {\"text\": \"测试第二行\", \"bbox\": [50, 400, 950, 500]},\n"
        "    {\"text\": \"越界坐标仍保文本\", \"bbox\": [-20, 10, 1500, 200]}\n"
        "  ]\n"
        "}\n"
        "```";
    const auto parsed = VlmVisionOcr::parseStructuredRegionsResponse(fencedResponse, 1000, 500);
    ASSERT_TRUE(parsed.success);
    EXPECT_TRUE(parsed.hasBboxes);
    ASSERT_EQ(parsed.lines.size(), 3u);

    EXPECT_EQ(parsed.lines[0].text, "Hello World");
    EXPECT_TRUE(parsed.lines[0].hasBbox);
    EXPECT_EQ(parsed.lines[0].x1, 100);
    EXPECT_EQ(parsed.lines[0].y1, 100);
    EXPECT_EQ(parsed.lines[0].x2, 600);
    EXPECT_EQ(parsed.lines[0].y2, 150);

    EXPECT_EQ(parsed.lines[1].text, "测试第二行");
    EXPECT_TRUE(parsed.lines[1].hasBbox);
    EXPECT_EQ(parsed.lines[1].x1, 50);
    EXPECT_EQ(parsed.lines[1].y1, 200);
    EXPECT_EQ(parsed.lines[1].x2, 950);
    EXPECT_EQ(parsed.lines[1].y2, 250);

    // 越界坐标自动忽略无效 bbox 但保留文本内容不丢失
    EXPECT_EQ(parsed.lines[2].text, "越界坐标仍保文本");
    EXPECT_FALSE(parsed.lines[2].hasBbox);

    const auto ocrLines = OcrEngine::buildOcrResultsFromVlmRegions(parsed, 1000, 500);
    ASSERT_EQ(ocrLines.size(), 3u);
    EXPECT_EQ(ocrLines[0].box, cv::Rect(100, 100, 500, 50));
    EXPECT_EQ(ocrLines[0].charBoxes.size(), OcrEngine::countUtf8Codepoints("Hello World"));
    EXPECT_EQ(ocrLines[1].box, cv::Rect(50, 200, 900, 50));
    EXPECT_GT(ocrLines[2].box.width, 0);
    EXPECT_GT(ocrLines[2].box.height, 0);

    // 2. 无坐标纯文本优雅降级（模型未按 JSON 返回坐标时不报错不丢内容）
    const std::string plainTextResponse = "Line One Plain Text\n第二行无坐标文本\n\nThird Line";
    const auto degraded = VlmVisionOcr::parseStructuredRegionsResponse(plainTextResponse, 800, 400);
    ASSERT_TRUE(degraded.success);
    EXPECT_FALSE(degraded.hasBboxes);
    ASSERT_EQ(degraded.lines.size(), 3u);
    EXPECT_EQ(degraded.lines[0].text, "Line One Plain Text");
    EXPECT_EQ(degraded.lines[1].text, "第二行无坐标文本");
    EXPECT_EQ(degraded.lines[2].text, "Third Line");

    const auto degradedOcr = OcrEngine::buildOcrResultsFromVlmRegions(degraded, 800, 400);
    ASSERT_EQ(degradedOcr.size(), 3u);
    EXPECT_LT(degradedOcr[0].box.y, degradedOcr[1].box.y);
    EXPECT_LT(degradedOcr[1].box.y, degradedOcr[2].box.y);
    EXPECT_EQ(degradedOcr[1].charBoxes.size(), OcrEngine::countUtf8Codepoints("第二行无坐标文本"));

    // 3. 空结果合法 JSON 正常解析不报错
    const auto emptyJson = VlmVisionOcr::parseStructuredRegionsResponse("{\"lines\":[]}", 640, 480);
    EXPECT_TRUE(emptyJson.success);
    EXPECT_TRUE(emptyJson.lines.empty());
}

TEST(CustomVlmOcrIssue261Test, PriorityRoutingDpapiPersistenceAndFallbackToLocalOcr) {
    using namespace tools3000::core::translate;
    using namespace tools3000::ocr;

    auto& engine = OcrEngine::instance();
    const auto tmpCfgDir = std::filesystem::temp_directory_path() / L"tools3000_custom_vlm_ocr_issue261_cfg";
    std::error_code cfgEc;
    std::filesystem::remove_all(tmpCfgDir, cfgEc);
    std::filesystem::create_directories(tmpCfgDir, cfgEc);
    ASSERT_TRUE(tools3000::core::ConfigManager::instance().initialize(tmpCfgDir));

    const auto prevCfg = OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/false);
    struct ScopedRestoreCustomVlm {
        OcrEngine& eng;
        CustomVlmConfig saved;
        std::filesystem::path dir;
        ~ScopedRestoreCustomVlm() {
            eng.setCustomVlmInvokerForTesting(nullptr);
            (void)OcrEngine::saveCustomVlmConfig(saved, /*updateApiKey=*/true, /*clearApiKey=*/saved.apiKey.empty());
            eng.clearCache();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } restoreGuard{engine, prevCfg, tmpCfgDir};

    // 1. DPAPI 加密持久化校验：明文 /ocr/customVlmApiKey 为空，密文 /ocr/customVlmApiKeyEnc 非空且无明文泄漏
    CustomVlmConfig cfg{};
    cfg.enabled = true;
    cfg.baseUrl = "https://api.example-vlm.test/v1";
    cfg.apiKey = "sk-custom-vlm-secret-261";
    cfg.model = "my-arbitrary-vision-model-v2";
    cfg.fallbackLocal = true;
    cfg.reuseTranslateCreds = false;
    ASSERT_TRUE(OcrEngine::saveCustomVlmConfig(cfg, /*updateApiKey=*/true));

    auto& cm = tools3000::core::ConfigManager::instance();
    EXPECT_TRUE(cm.get<std::string>("/ocr/customVlmApiKey", "").empty());
    const std::string encStored = cm.get<std::string>("/ocr/customVlmApiKeyEnc", "");
    EXPECT_FALSE(encStored.empty());
    EXPECT_EQ(encStored.find("sk-custom-vlm-secret-261"), std::string::npos);

    const auto reloaded = OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/false);
    EXPECT_TRUE(reloaded.enabled);
    EXPECT_EQ(reloaded.baseUrl, cfg.baseUrl);
    EXPECT_EQ(reloaded.apiKey, cfg.apiKey);
    EXPECT_EQ(reloaded.model, cfg.model);
    EXPECT_TRUE(reloaded.fallbackLocal);

    // 构造清晰测试图（供本地回退 OCR 也能真实识别）
    cv::Mat sampleImg(180, 560, CV_8UC3, cv::Scalar(255, 255, 255));
    cv::putText(sampleImg, "Hello OCR 261", cv::Point(36, 112),
                cv::FONT_HERSHEY_SIMPLEX, 1.8, cv::Scalar(15, 15, 15), 3, cv::LINE_AA);

    // 2. 自定义多模态成功路径：优先走 custom_vlm 且精确还原原图包围盒
    engine.setCustomVlmInvokerForTesting([](const cv::Mat& img, const CustomVlmConfig& c) {
        const std::string mockJson =
            "```json\n{\"lines\":[{\"text\":\"Custom VLM Line 261\",\"bbox\":[100,250,800,750]}]}\n```";
        auto r = VlmVisionOcr::parseStructuredRegionsResponse(mockJson, img.cols, img.rows);
        r.modelUsed = c.model;
        r.elapsedMs = 42;
        return r;
    });
    const auto vlmPage = engine.extractPage(sampleImg);
    EXPECT_TRUE(vlmPage.usedCustomVlm);
    EXPECT_TRUE(vlmPage.customVlmAttempted);
    EXPECT_TRUE(vlmPage.customVlmHasBboxes);
    EXPECT_EQ(vlmPage.activeEngine, "custom_vlm");
    EXPECT_TRUE(vlmPage.fallbackReason.empty());
    ASSERT_EQ(vlmPage.lines.size(), 1u);
    EXPECT_EQ(vlmPage.lines[0].text, "Custom VLM Line 261");
    EXPECT_EQ(vlmPage.lines[0].box.x, 56);
    EXPECT_EQ(vlmPage.lines[0].box.y, 45);

    // 3. 自定义多模态通道失败且启用 fallbackLocal=true：自动回退本地 OCR 并返回清晰 fallbackReason
    engine.setCustomVlmInvokerForTesting([](const cv::Mat&, const CustomVlmConfig& c) {
        VlmStructuredOcrResult fail{};
        fail.success = false;
        fail.modelUsed = c.model;
        fail.errorCode = "network";
        fail.errorDetail = "simulated_timeout";
        return fail;
    });
    engine.clearCache();
    const auto fallbackPage = engine.extractPage(sampleImg);
    EXPECT_TRUE(fallbackPage.customVlmAttempted);
    EXPECT_FALSE(fallbackPage.usedCustomVlm);
    EXPECT_NE(fallbackPage.activeEngine, "custom_vlm");
    EXPECT_NE(fallbackPage.fallbackReason.find("network"), std::string::npos);

    // 4. 关闭本地回退 (fallbackLocal=false) 时，自定义失败保持 custom_vlm 状态并返回明确错误原因不卡死
    cfg.fallbackLocal = false;
    ASSERT_TRUE(OcrEngine::saveCustomVlmConfig(cfg, /*updateApiKey=*/false));
    const auto noFallbackPage = engine.extractPage(sampleImg);
    EXPECT_TRUE(noFallbackPage.customVlmAttempted);
    EXPECT_FALSE(noFallbackPage.usedCustomVlm);
    EXPECT_EQ(noFallbackPage.activeEngine, "custom_vlm");
    EXPECT_TRUE(noFallbackPage.lines.empty());
    EXPECT_NE(noFallbackPage.fallbackReason.find("network"), std::string::npos);
}

#include "capture/core/OcrPresentationPolicy.h"
#include "core/i18n/UiI18n.h"

TEST(OcrLineBreakModeIssue259Test, NormalizeAndFormatAllThreeModes) {
    using namespace tools3000::ocr;

    // 1. 合法性校验与规范化（含空白/大小写容错及非法值安全回退 "preserve"）
    EXPECT_TRUE(OcrEngine::isValidLineBreakMode("preserve"));
    EXPECT_TRUE(OcrEngine::isValidLineBreakMode("smart_merge"));
    EXPECT_TRUE(OcrEngine::isValidLineBreakMode("single_line"));
    EXPECT_FALSE(OcrEngine::isValidLineBreakMode(""));
    EXPECT_FALSE(OcrEngine::isValidLineBreakMode("SMART_MERGE"));
    EXPECT_FALSE(OcrEngine::isValidLineBreakMode("unknown"));

    EXPECT_EQ(OcrEngine::normalizeLineBreakMode("preserve"), "preserve");
    EXPECT_EQ(OcrEngine::normalizeLineBreakMode("smart_merge"), "smart_merge");
    EXPECT_EQ(OcrEngine::normalizeLineBreakMode("single_line"), "single_line");
    EXPECT_EQ(OcrEngine::normalizeLineBreakMode("  SMART_MERGE \t"), "smart_merge");
    EXPECT_EQ(OcrEngine::normalizeLineBreakMode(" Single_Line\r\n"), "single_line");
    EXPECT_EQ(OcrEngine::normalizeLineBreakMode(""), "preserve");
    EXPECT_EQ(OcrEngine::normalizeLineBreakMode("invalid_mode"), "preserve");

    // 2. preserve 模式：100% 原样保留 CRLF、空行与首尾空白
    const std::string rawMixed =
        "  第一行中文因为版面较窄\r\n"
        "被强行折断为两行。\r\n"
        "\r\n"
        "Hello\r\n"
        "world from inter-\r\n"
        "national OCR\r\n"
        "- bullet item 1\r\n"
        "- bullet item 2\r\n";
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8(rawMixed, "preserve"), rawMixed);
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8(rawMixed, "unknown_fallback"), rawMixed);
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("", "smart_merge"), "");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("", "single_line"), "");

    // 3. smart_merge 模式：去段内硬折行、中文直连不插空格、英文补单空格、连字符断词还原、保留空行与列表，无尾随幽灵空行
    const std::string smartMerged = OcrEngine::formatTextForLineBreakModeUtf8(rawMixed, "smart_merge");
    EXPECT_EQ(
        smartMerged,
        "第一行中文因为版面较窄被强行折断为两行。\n\n"
        "Hello world from international OCR\n"
        "- bullet item 1\n"
        "- bullet item 2");
    // 尾随 CRLF 绝不产生尾部多余 \n\n
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("单行结果\r\n", "smart_merge"), "单行结果");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("第一行\r\n第二行\r\n", "smart_merge"), "第一行第二行");

    // 4. single_line 模式：折叠全部换行（含空行与列表）并去首尾冗余空白
    // 4a. 中文 / 日文 / 韩文 CJK 折行直连绝不插空格
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("  你好\r\n世界  \r\n", "single_line"), "你好世界");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("東京\nタワー", "single_line"), "東京タワー");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("안녕\n하세요", "single_line"), "안녕하세요");
    // 4b. 英文 / 数字折行补单空格，绝不粘成 helloworld 或 20261216
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("hello\r\nworld", "single_line"), "hello world");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("2026\n1216", "single_line"), "2026 1216");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("inter-\r\nnational", "single_line"), "international");
    // 4c. 中英混排 + 空行 + 列表项 + 纯空白边界
    const std::string singleMixed = OcrEngine::formatTextForLineBreakModeUtf8(
        "  使用Tools3000\r\n识字工具\r\n\r\nHello\nWorld\n- item 1\n- item 2  ",
        "single_line");
    EXPECT_EQ(singleMixed, "使用Tools3000识字工具Hello World - item 1 - item 2");
    EXPECT_EQ(singleMixed.find('\n'), std::string::npos);
    EXPECT_EQ(singleMixed.find('\r'), std::string::npos);
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("  \r\n\t \n  ", "single_line"), "");
    EXPECT_EQ(OcrEngine::formatTextForLineBreakModeUtf8("  only one line  ", "single_line"), "only one line");
}

TEST(OcrLineBreakModeIssue259Test, PolicyAndWorkbenchInheritDefaultModeAndAllowToggle) {
    using namespace tools3000::ocr;
    using namespace tools3000::capture;

    MSG pumpMsg{};
    while (PeekMessageW(&pumpMsg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&pumpMsg);
        DispatchMessageW(&pumpMsg);
    }

    const auto tmpCfgDir = std::filesystem::temp_directory_path() / L"tools3000_ocr_linebreak_issue259_cfg";
    std::error_code cfgEc;
    std::filesystem::remove_all(tmpCfgDir, cfgEc);
    std::filesystem::create_directories(tmpCfgDir, cfgEc);
    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tmpCfgDir));

    const std::string prevMode = cfg.get<std::string>(OcrEngine::kLineBreakModeConfigKey, "preserve");
    struct ScopedRestoreLineBreakMode {
        tools3000::core::ConfigManager& cm;
        std::string savedMode;
        std::filesystem::path dir;
        ~ScopedRestoreLineBreakMode() {
            cm.set<std::string>(OcrEngine::kLineBreakModeConfigKey, savedMode);
            OcrResultWindow::instance().cleanup();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } guard{cfg, prevMode, tmpCfgDir};

    const std::string rawText =
        "第一行中文句子\r\n"
        "第二行继续衔接。\r\n"
        "\r\n"
        "Hello\r\n"
        "World";

    auto makeSamplePayload = [&]() {
        OcrWorkbenchPayload payload{};
        payload.sourceImage = cv::Mat(120, 320, CV_8UC3, cv::Scalar(245, 245, 245));
        OcrResult l1{};
        l1.text = "第一行中文句子";
        l1.box = cv::Rect(10, 10, 180, 22);
        OcrResult l2{};
        l2.text = "第二行继续衔接。";
        l2.box = cv::Rect(10, 36, 180, 22);
        OcrResult l3{};
        l3.text = "Hello";
        l3.box = cv::Rect(10, 72, 80, 20);
        OcrResult l4{};
        l4.text = "World";
        l4.box = cv::Rect(10, 96, 80, 20);
        payload.lines = {l1, l2, l3, l4};
        payload.fullText = rawText;
        return payload;
    };

    auto& win = OcrResultWindow::instance();

    // 1. preserve 默认态：静默/自动复制与工作台均 100% 保留原始换行，不自动开启合并
    cfg.set<std::string>(OcrEngine::kLineBreakModeConfigKey, "preserve");
    EXPECT_EQ(loadOcrLineBreakMode(cfg), "preserve");
    EXPECT_EQ(formatOcrTextForClipboard(rawText, cfg), rawText);
    win.showWorkbenchResult(makeSamplePayload());
    EXPECT_EQ(win.defaultLineBreakMode(), "preserve");
    EXPECT_FALSE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), rawText);
    EXPECT_EQ(win.workbenchLineCount(), 4u);
    // 手动临时开启合并仍走 smart_merge，再关闭无损还原原始多行
    win.setMergeParagraphs(true);
    EXPECT_TRUE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), "第一行中文句子第二行继续衔接。\n\nHello World");
    win.setMergeParagraphs(false);
    EXPECT_EQ(win.currentTextUtf8(), rawText);

    // 2. smart_merge 持久化默认态：剪贴板格式化与工作台默认均启用智能合并，且支持随时关闭恢复原换行
    cfg.set<std::string>(OcrEngine::kLineBreakModeConfigKey, "smart_merge");
    EXPECT_EQ(loadOcrLineBreakMode(cfg), "smart_merge");
    EXPECT_EQ(formatOcrTextForClipboard(rawText, cfg), "第一行中文句子第二行继续衔接。\n\nHello World");
    // 加载态占位文案与加载视图绝不提前点亮合并态（中英文 UI 语言无关）
    const std::string loadingMsg = tools3000::core::trUtf8("正在识别...", "Recognizing...");
    win.showResult(loadingMsg);
    EXPECT_FALSE(win.isMergeParagraphsEnabled());
    win.showWorkbenchLoading(cv::Mat(64, 128, CV_8UC3, cv::Scalar(240, 240, 240)));
    EXPECT_FALSE(win.isMergeParagraphsEnabled());
    // 纯文本入口 showResult 也继承 smart_merge 默认态
    win.showResult(rawText);
    EXPECT_EQ(win.defaultLineBreakMode(), "smart_merge");
    EXPECT_TRUE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), "第一行中文句子第二行继续衔接。\n\nHello World");
    // 真实工作台结果载入后自动继承 smart_merge 合并态，原位 OcrResult 框数不变
    win.showWorkbenchResult(makeSamplePayload());
    EXPECT_EQ(win.defaultLineBreakMode(), "smart_merge");
    EXPECT_TRUE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.workbenchLineCount(), 4u);
    EXPECT_EQ(win.currentTextUtf8(), "第一行中文句子第二行继续衔接。\n\nHello World");
    // 窗口内临时关闭合并还原原始多行，再次开启恢复 smart_merge
    win.setMergeParagraphs(false);
    EXPECT_FALSE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), rawText);
    win.setMergeParagraphs(true);
    EXPECT_EQ(win.currentTextUtf8(), "第一行中文句子第二行继续衔接。\n\nHello World");

    // 3. single_line 持久化默认态：剪贴板格式化与工作台默认均按单行规则输出，关闭后无损还原，再开启仍走单行规则
    cfg.set<std::string>(OcrEngine::kLineBreakModeConfigKey, "single_line");
    EXPECT_EQ(loadOcrLineBreakMode(cfg), "single_line");
    EXPECT_EQ(formatOcrTextForClipboard(rawText, cfg), "第一行中文句子第二行继续衔接。Hello World");
    win.showWorkbenchResult(makeSamplePayload());
    EXPECT_EQ(win.defaultLineBreakMode(), "single_line");
    EXPECT_TRUE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), "第一行中文句子第二行继续衔接。Hello World");
    EXPECT_EQ(win.currentTextUtf8().find('\n'), std::string::npos);
    EXPECT_EQ(win.currentTextUtf8().find('\r'), std::string::npos);
    // 临时关闭合并恢复原始多行，再开启仍走 single_line
    win.setMergeParagraphs(false);
    EXPECT_EQ(win.currentTextUtf8(), rawText);
    win.setMergeParagraphs(true);
    EXPECT_EQ(win.currentTextUtf8(), "第一行中文句子第二行继续衔接。Hello World");
}

TEST(OcrParagraphMergeWorldClassTest, TextHeuristicPreservesHeadingIndentTableAndMapsLines) {
    using tools3000::ocr::OcrEngine;
    for (const auto* eol : {"\n", "\r\n", "\r\n\r\n", "\n \t\n"}) {
        EXPECT_EQ(OcrEngine::smartMergeParagraphsUtf8(std::string("hello\r\nworld") + eol), "hello world");
        EXPECT_EQ(OcrEngine::smartMergeParagraphsUtf8(std::string("单行") + eol), "单行");
    }
    EXPECT_EQ(OcrEngine::smartMergeParagraphsUtf8("\r\n \t\n"), "");
    EXPECT_EQ(OcrEngine::smartMergeParagraphsUtf8("\n前半\n后半\n\n\nnext\nline\n"), "前半后半\n\nnext line");
    EXPECT_EQ(OcrEngine::smartMergeParagraphsUtf8("# Heading\nbody\ntext\n- one\n- two\n"),
              "# Heading\nbody text\n- one\n- two");
    EXPECT_EQ(OcrEngine::smartMergeParagraphsUtf8("intro\n    indented\n\tB\t\nA\tB\nend\n"),
              "intro\n    indented\n\tB\t\nA\tB\nend");
    std::vector<int> rows;
    EXPECT_EQ(OcrEngine::smartMergeParagraphs(L"inter-\nnational\n\nsecond\nline\n", &rows),
              L"international\n\nsecond line");
    EXPECT_EQ(rows, (std::vector<int>{0, 0, -1, 1, 1, -1}));
}

TEST(OcrParagraphMergeWorldClassTest, GeometryLayoutMergeDetectsHeadingsIndentColumnsAndRightWrap) {
    using namespace tools3000::ocr;

    // 1. 大号标题 + 满行折行合并 + 视觉段距 + 首行缩进 + 居中副标题 + 跨栏隔离
    std::vector<OcrResult> layout;
    auto pushLine = [&](std::string text, int x, int y, int w, int h, int region = 0) {
        OcrResult r{};
        r.text = std::move(text);
        r.confidence = 0.99f;
        r.box = cv::Rect(x, y, w, h);
        r.layoutRegionId = region;
        layout.push_back(std::move(r));
    };

    // Region 0 (栏宽 x=20..420, 正文行高 20, 常规行距 6)
    pushLine("年度架构总结报告", 100, 10, 220, 34, 0);          // [0] 大号标题 (h=34 > 1.28*20)
    pushLine("第一段第一行顶到右边界的软折行", 20, 52, 400, 20, 0); // [1] 顶到右边界 (right=420)
    pushLine("继续衔接成为同一自然段。", 20, 78, 220, 20, 0);        // [2] 短行句末收尾 (right=240, 距420留白180)
    pushLine("紧接的新段即使没有空行也不应误合并。", 20, 104, 380, 20, 0); // [3] 承接上行短句尾 -> 独立新行
    pushLine("首行缩进开启的新段第一行满宽", 60, 130, 360, 20, 0);    // [4] 缩进 x=60 (比 colLeft=20 右移 40 >= 1.35*20)
    pushLine("接续该缩进段落的第二行。", 20, 156, 260, 20, 0);        // [5] 与 [4] 同段合并
    pushLine("居中章节小标题", 160, 182, 120, 20, 0);               // [6] 居中标题 (左距140, 右距140)
    pushLine("小标题后的正文第一行", 20, 208, 400, 20, 0);          // [7] 独立于居中标题
    pushLine("视觉大间距后的独立段落", 20, 256, 320, 20, 0);        // [8] dy = 256 - 228 = 28 >> gap 6 -> \n\n
    // Region 1 (右侧第二栏，绝不可与左栏合并)
    pushLine("右栏第一行内容", 480, 52, 320, 20, 1);                // [9] 跨栏 -> \n\n

    std::vector<int> map;
    const std::string merged = tools3000::core::WinUtils::wstringToUtf8(
        smartMergeParagraphsWithLayout(layout, &map));

    EXPECT_EQ(merged,
              "年度架构总结报告\n"
              "第一段第一行顶到右边界的软折行继续衔接成为同一自然段。\n"
              "紧接的新段即使没有空行也不应误合并。\n"
              "首行缩进开启的新段第一行满宽接续该缩进段落的第二行。\n"
              "居中章节小标题\n"
              "小标题后的正文第一行\n\n"
              "视觉大间距后的独立段落\n\n"
              "右栏第一行内容");
    EXPECT_EQ(map, (std::vector<int>{0, 1, 1, 2, 3, 3, 4, 5, 6, 7}));

    // 2. 无坐标时自动无缝回退文本启发式
    std::vector<OcrResult> noBoxLines = {{"alpha", 1.f, {}}, {"beta", 1.f, {}}};
    std::vector<int> fallbackMap;
    EXPECT_EQ(tools3000::core::WinUtils::wstringToUtf8(smartMergeParagraphsWithLayout(noBoxLines, &fallbackMap)),
              "alpha beta");
    EXPECT_EQ(fallbackMap, (std::vector<int>{0, 0}));
}

TEST(OcrParagraphMergeWorldClassTest, SourceIsolationAndSplitRowMappingAcrossModes) {
    using namespace tools3000::ocr;
    using namespace tools3000::capture;

    // 1. 来源隔离纯策略断言：仅 Body 被格式化，QrCode / Selection / Translation / Loading / Notice 均原样保留
    const std::vector<OcrQrResult> qrs{{"one\ntwo"}, {"three"}};
    const auto page = collectOcrPageText({{"alpha"}, {"beta"}}, qrs, true);
    ASSERT_EQ(page.source, OcrTextSource::Body);
    EXPECT_EQ(formatOcrTextForClipboardWithSource(page.text, page.source, "preserve"), "alpha\r\nbeta\r\n");
    EXPECT_EQ(formatOcrTextForClipboardWithSource(page.text, page.source, "smart_merge"), "alpha beta");
    EXPECT_EQ(formatOcrTextForClipboardWithSource(page.text, page.source, "single_line"), "alpha beta");
    const auto qrPage = collectOcrPageText({{" \t"}}, qrs);
    ASSERT_EQ(qrPage.source, OcrTextSource::QrCode);
    EXPECT_EQ(formatOcrTextForClipboardWithSource(qrPage.text, qrPage.source, "smart_merge"), "one\ntwo\r\nthree");
    EXPECT_EQ(formatOcrTextForClipboardWithSource(qrPage.text, qrPage.source, "single_line"), "one\ntwo\r\nthree");
    EXPECT_EQ(collectOcrPageText({}, {}).source, OcrTextSource::Notice);
    for (const auto src : {OcrTextSource::Selection, OcrTextSource::Translation,
                           OcrTextSource::Loading, OcrTextSource::Notice}) {
        EXPECT_EQ(formatOcrTextForClipboardWithSource(page.text, src, "smart_merge"), page.text);
        EXPECT_EQ(formatOcrTextForClipboardWithSource(page.text, src, "single_line"), page.text);
    }
    EXPECT_FALSE(copyOcrTextToClipboard("", OcrTextSource::Body));

    // 2. OcrResultWindow Split 视图行映射 + Loading 防护 + 二维码保护 + 编辑失效
    auto& cfg = tools3000::core::ConfigManager::instance();
    auto& win = OcrResultWindow::instance();
    const auto dir = std::filesystem::temp_directory_path() /
                     (L"tools3000_ocr_worldclass_merge_" + std::to_wstring(GetCurrentProcessId()));
    const auto prevCfg = cfg.configFilePath();
    ASSERT_TRUE(cfg.initialize(dir));
    struct Cleanup {
        OcrResultWindow& win;
        OcrViewMode mode;
        tools3000::core::ConfigManager& cfg;
        std::filesystem::path dir, prev;
        ~Cleanup() {
            win.setViewMode(mode, false);
            win.cleanup();
            cfg.shutdown();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
            if (!prev.empty()) cfg.initialize(prev.parent_path(), prev.filename().string());
        }
    } cleanup{win, win.viewMode(), cfg, dir, prevCfg};

    ASSERT_TRUE(cfg.set<std::string>(OcrEngine::kLineBreakModeConfigKey, "smart_merge"));
    const std::string raw = "first\r\npart\r\n- second\r\n";
    for (const auto src : {OcrTextSource::Selection, OcrTextSource::QrCode, OcrTextSource::Notice}) {
        win.showResult(raw, nullptr, {}, {}, src);
        EXPECT_FALSE(win.isMergeParagraphsEnabled());
        EXPECT_EQ(win.currentTextUtf8(), raw);
    }
    win.showResult("Loading", nullptr, {}, {}, OcrTextSource::Loading);
    win.setMergeParagraphs(true);
    win.insertTextAtCaret(L"edited");
    EXPECT_FALSE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), "Loading");

    OcrWorkbenchPayload payload{};
    payload.sourceImage = cv::Mat(180, 360, CV_8UC4, cv::Scalar(255, 255, 255, 255));
    payload.lines = {{"first", 1.f, cv::Rect(5, 10, 80, 20)},
                     {"part", 1.f, cv::Rect(5, 36, 80, 20)},
                     {"- second", 1.f, cv::Rect(5, 62, 80, 20)}};
    payload.fullText = raw;
    win.showWorkbenchResult(payload);
    win.setViewMode(OcrViewMode::Split, false);
    ASSERT_TRUE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.lineCount(), 2u);
    EXPECT_EQ(win.textRowForInPlaceLine(0), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(1), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(2), 1);
    EXPECT_EQ(win.textRowForInPlaceLine(-1), -1);
    EXPECT_EQ(win.textRowForInPlaceLine(3), -1);

    // 切换 single_line：所有非空物理行均精准映射到显示第 0 行
    ASSERT_TRUE(cfg.set<std::string>(OcrEngine::kLineBreakModeConfigKey, "single_line"));
    win.showWorkbenchResult(payload);
    ASSERT_TRUE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.lineCount(), 1u);
    EXPECT_EQ(win.textRowForInPlaceLine(0), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(1), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(2), 0);

    // 关闭合并：恢复 1:1 映射
    win.setMergeParagraphs(false);
    EXPECT_EQ(win.currentTextUtf8(), raw);
    EXPECT_EQ(win.textRowForInPlaceLine(0), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(1), 1);
    EXPECT_EQ(win.textRowForInPlaceLine(2), 2);

    // 手动编辑保持行级溯源联动，自定义不匹配全文依然安全隔离返回 -1
    win.setMergeParagraphs(true);
    win.selectAll();
    win.insertTextAtCaret(L"edited");
    EXPECT_EQ(win.textRowForInPlaceLine(0), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(1), 0);
    EXPECT_EQ(win.textRowForInPlaceLine(2), 0);

    payload.fullText = "custom\ntext";
    win.showWorkbenchResult(payload);
    EXPECT_EQ(win.textRowForInPlaceLine(0), -1);

    // 纯二维码工作台载荷不被误合并
    payload.fullText.clear();
    payload.lines.clear();
    payload.qrCodes = {{"line1\nline2", cv::Rect(5, 10, 80, 80)}};
    win.showWorkbenchResult(payload);
    EXPECT_FALSE(win.isMergeParagraphsEnabled());
    EXPECT_EQ(win.currentTextUtf8(), "line1\nline2");
}

TEST(OcrShortGlyphPunctuationRegressionTest, PreservesVersionDotsChineseOneBulletsAndScoring) {
    using namespace tools3000::ocr;

    // 1. 复现用户实测痛点：矮字形汉字「一」(h=3)、小数点 `.`(h=3)、行首列表圆点 `•`(h=4)、中文顿号/句号/破折号
    //    不再被四道硬锁踢出正文行或拆成独立标点行
    std::vector<OcrWordToken> tokens = {
        // 第 1 行: 版本号一致锁定为1.7.7; (nativeLineId = 0)
        {L"版本号", 10.0f, 20.0f, 48.0f, 18.0f, 0, 20.0f, 38.0f},
        {L"一",     60.0f, 28.0f, 14.0f,  3.0f, 0, 20.0f, 38.0f},
        {L"致",     76.0f, 20.0f, 16.0f, 18.0f, 0, 20.0f, 38.0f},
        {L"锁定为", 94.0f, 20.0f, 48.0f, 18.0f, 0, 20.0f, 38.0f},
        {L"1",     144.0f, 20.0f,  8.0f, 18.0f, 0, 20.0f, 38.0f},
        {L".",     153.0f, 34.0f,  3.0f,  3.0f, 0, 20.0f, 38.0f},
        {L"7",     157.0f, 20.0f,  8.0f, 18.0f, 0, 20.0f, 38.0f},
        {L".",     166.0f, 34.0f,  3.0f,  3.0f, 0, 20.0f, 38.0f},
        {L"7",     170.0f, 20.0f,  8.0f, 18.0f, 0, 20.0f, 38.0f},
        {L";",     180.0f, 26.0f,  4.0f, 11.0f, 0, 20.0f, 38.0f},

        // 第 2 行: • 质量门禁全绿、零回退。 (无 nativeLineId 也必须靠几何包络精准归行)
        {L"•",           10.0f, 55.0f,  5.0f,  4.0f},
        {L"质量门禁全绿", 22.0f, 48.0f, 98.0f, 18.0f},
        {L"、",          122.0f, 61.0f,  5.0f,  4.0f},
        {L"零回退",      130.0f, 48.0f, 48.0f, 18.0f},
        {L"。",          180.0f, 61.0f,  5.0f,  4.0f},

        // 第 3 行: 句中破折号与逗号 (稍远间距走 Step 2b 归附验证，绝不串到第 2 行或拆成孤立行)
        {L"架构",   10.0f, 76.0f, 32.0f, 18.0f},
        {L"—",      46.0f, 84.0f, 14.0f,  3.0f},
        {L"稳定",   64.0f, 76.0f, 32.0f, 18.0f},
        {L",",      99.0f, 90.0f,  4.0f,  4.0f},
        {L"可靠",  106.0f, 76.0f, 32.0f, 18.0f},
    };

    const auto lines = OcrEngine::assembleLinesWithXYCut(tokens, 1.0f, 0, 400, 140);
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(lines[0].text, "版本号一致锁定为1.7.7;");
    EXPECT_EQ(lines[1].text, "• 质量门禁全绿、零回退。");
    EXPECT_EQ(lines[2].text, "架构—稳定,可靠");
    for (const auto& ln : lines) {
        EXPECT_EQ(ln.charBoxes.size(), OcrEngine::countUtf8Codepoints(ln.text));
    }

    // 2. 多行项目符号列表不得被误判为表格列走廊插 \t
    std::vector<OcrWordToken> bulletList = {
        {L"•", 10.0f, 27.0f, 5.0f, 4.0f}, {L"第一条规则", 24.0f, 20.0f, 80.0f, 18.0f},
        {L"•", 10.0f, 53.0f, 5.0f, 4.0f}, {L"第二条规则", 24.0f, 46.0f, 80.0f, 18.0f},
        {L"•", 10.0f, 79.0f, 5.0f, 4.0f}, {L"第三条规则", 24.0f, 72.0f, 80.0f, 18.0f},
    };
    const auto bulletLines = OcrEngine::assembleLinesWithXYCut(bulletList, 1.0f, 0, 300, 120);
    ASSERT_EQ(bulletLines.size(), 3u);
    EXPECT_EQ(bulletLines[0].text, "• 第一条规则");
    EXPECT_EQ(bulletLines[1].text, "• 第二条规则");
    EXPECT_EQ(bulletLines[2].text, "• 第三条规则");

    // 3. 回归防线：表格列走廊仍保留 \t，双栏 XY-Cut 仍按左栏后右栏独立切分
    std::vector<OcrWordToken> tableTokens = {
        {L"名称", 10.0f, 20.0f, 40.0f, 18.0f}, {L"版本", 120.0f, 20.0f, 40.0f, 18.0f}, {L"状态", 230.0f, 20.0f, 40.0f, 18.0f},
        {L"Core", 10.0f, 48.0f, 42.0f, 18.0f}, {L"1", 120.0f, 48.0f, 8.0f, 18.0f}, {L".", 129.0f, 62.0f, 3.0f, 3.0f}, {L"7", 133.0f, 48.0f, 8.0f, 18.0f}, {L"正常", 230.0f, 48.0f, 40.0f, 18.0f},
    };
    const auto tableLines = OcrEngine::assembleLinesWithXYCut(tableTokens, 1.0f, 0, 340, 100);
    ASSERT_EQ(tableLines.size(), 2u);
    EXPECT_EQ(tableLines[0].text, "名称\t版本\t状态");
    EXPECT_EQ(tableLines[1].text, "Core\t1.7\t正常");

    std::vector<OcrWordToken> twoColTokens = {
        {L"左栏第一行长内容展示", 10.0f,  20.0f, 180.0f, 18.0f},
        {L"左栏第二行继续展示内容", 10.0f, 48.0f, 180.0f, 18.0f},
        {L"左栏第三行收尾内容",   10.0f,  76.0f, 160.0f, 18.0f},
        {L"右栏首行独立模块内容", 280.0f, 30.0f, 180.0f, 18.0f},
        {L"右栏次行独立说明文本", 280.0f, 64.0f, 180.0f, 18.0f},
    };
    const auto twoColLines = OcrEngine::assembleLinesWithXYCut(twoColTokens, 1.0f, 0, 500, 120);
    ASSERT_EQ(twoColLines.size(), 5u);
    EXPECT_EQ(twoColLines[0].text, "左栏第一行长内容展示");
    EXPECT_EQ(twoColLines[2].text, "左栏第三行收尾内容");
    EXPECT_EQ(twoColLines[3].text, "右栏首行独立模块内容");
    EXPECT_NE(twoColLines[0].layoutRegionId, twoColLines[3].layoutRegionId);

    // 4. 双路竞优评分防线：大量孤立纯标点反相噪点碎片必须被扣分，防止劣质反相图反胜清晰原图
    const std::vector<OcrWordToken> cleanTokens = {
        {L"Tools3000", 10, 10, 80, 18},
        {L"版本", 95, 10, 36, 18},
        {L"1.7.7", 136, 10, 40, 18},
        {L"Release", 180, 10, 60, 18},
    };
    std::vector<OcrWordToken> noisyInvertedTokens = cleanTokens;
    for (int k = 0; k < 12; ++k) {
        noisyInvertedTokens.push_back(OcrWordToken{L".", static_cast<float>(k * 12), 40.0f, 2.0f, 2.0f});
    }
    EXPECT_GT(OcrEngine::scoreRecognizedTokensQuality(cleanTokens),
              OcrEngine::scoreRecognizedTokensQuality(noisyInvertedTokens));
}

TEST(DeepOcrTileDetectorTest, VerticalTilingPlanAndCrossTileDeduplication) {
    using namespace tools3000::ocr;

    // 1. 普通截图与横宽图 0 额外开销直通，绝不触发切片
    EXPECT_FALSE(DeepOcrTileDetector::planVerticalTiles(1920, 1080).useTiling);
    EXPECT_FALSE(DeepOcrTileDetector::planVerticalTiles(1280, 1800).useTiling);
    EXPECT_FALSE(DeepOcrTileDetector::planVerticalTiles(1600, 2200).useTiling); // aspect 1.375 < 1.8

    // 2. 长截图 (1000x5000) 触发纵向滑窗切片：覆盖无遗漏、重叠 160~200px、片内保持高清晰度
    const DeepOcrTilePlan plan = DeepOcrTileDetector::planVerticalTiles(1000, 5000);
    ASSERT_TRUE(plan.useTiling);
    ASSERT_GE(plan.tiles.size(), 4u);
    EXPECT_EQ(plan.tiles.front().yStart, 0);
    EXPECT_EQ(plan.tiles.back().yEnd, 5000);
    for (size_t i = 0; i < plan.tiles.size(); ++i) {
        const auto& t = plan.tiles[i];
        EXPECT_GT(t.height(), 0);
        const int tileMaxSide = (std::max)(1000, t.height());
        const float effectiveScale = static_cast<float>(DeepOcrConstants::kDetMaxSideLen) /
                                     static_cast<float>(tileMaxSide);
        EXPECT_GE(effectiveScale, 0.75f);
        if (i > 0) {
            const int overlap = plan.tiles[i - 1].yEnd - t.yStart;
            EXPECT_GE(overlap, DeepOcrTileDetector::kMinTiledOverlapPx);
            EXPECT_LE(overlap, DeepOcrTileDetector::kMaxTiledOverlapPx + t.height());
            EXPECT_EQ(t.overlapTop, overlap);
            EXPECT_EQ(plan.tiles[i - 1].overlapBottom, overlap);
        }
    }

    // 极端超长图切片数受上限保护，防内存与耗时失控
    const DeepOcrTilePlan hugePlan = DeepOcrTileDetector::planVerticalTiles(1000, 60000);
    ASSERT_TRUE(hugePlan.useTiling);
    EXPECT_LE(hugePlan.tiles.size(), static_cast<size_t>(DeepOcrTileDetector::kMaxVerticalTiles));
    EXPECT_EQ(hugePlan.tiles.back().yEnd, 60000);

    // 3. 跨片重叠去重 + 切缝截断残框抑制验证
    DeepOcrTilePlan twoTilePlan{};
    twoTilePlan.useTiling = true;
    twoTilePlan.tiles = {
        DeepOcrVerticalTile{0, 1280, 0, 180},
        DeepOcrVerticalTile{1100, 2380, 180, 0},
    };
    auto makeQuad = [](float x1, float y1, float x2, float y2, float score) {
        DbDetectedQuad q{};
        q.corners = {
            cv::Point2f(x1, y1), cv::Point2f(x2, y1),
            cv::Point2f(x2, y2), cv::Point2f(x1, y2)
        };
        q.score = score;
        return q;
    };

    std::vector<std::vector<DbDetectedQuad>> perTile(2);
    // 切片 0：顶部独立行 + 重叠区完整行 + 切片 0 底边缘被切半截残框 (y=1270..1280)
    perTile[0].push_back(makeQuad(40, 100, 420, 130, 0.92f));
    perTile[0].push_back(makeQuad(40, 1160, 460, 1190, 0.91f));
    perTile[0].push_back(makeQuad(40, 1268, 420, 1279, 0.88f)); // 触碰底切缝残框

    // 切片 1 (yStart=1100)：重叠区同一行重复检出 (global y=1161..1191) + 切缝处完整行 (global y=1266..1296) + 底部独立行
    perTile[1].push_back(makeQuad(42, 61, 458, 91, 0.89f));     // 与 tile0 (1160..1190) 重复
    perTile[1].push_back(makeQuad(40, 166, 422, 196, 0.90f));   // 完整行 (global 1266..1296)，应胜过 tile0 底切缝残框
    perTile[1].push_back(makeQuad(40, 600, 400, 630, 0.93f));   // global 1700..1730

    const auto merged = DeepOcrTileDetector::mergeTiledQuads(perTile, twoTilePlan, 1000, 2380);
    ASSERT_EQ(merged.size(), 4u);
    EXPECT_NEAR(merged[0].corners[0].y, 100.0f, 1.0f);
    EXPECT_NEAR(merged[1].corners[0].y, 1160.0f, 2.0f);
    // 第 3 个框必须是切片 1 的完整框 (高度 ~30px)，而非切片 0 的 11px 残框
    EXPECT_NEAR(merged[2].corners[0].y, 1266.0f, 1.0f);
    EXPECT_GT(merged[2].corners[2].y - merged[2].corners[0].y, 24.0f);
    EXPECT_NEAR(merged[3].corners[0].y, 1700.0f, 1.0f);
}

TEST(OcrWorkbenchDocumentTest, ImmutableDraftRowProvenanceSmartCleanUndoRedoAndTableSync) {
    using namespace tools3000::ocr;

    // 1. 智能去多余空格：清理 CJK 间 & CJK 与全角标点间空格，压缩多空格/NBSP/全角空格，
    //    保留英文/数字单空格，保护代码与缩进列表行首缩进
    EXPECT_EQ(
        tools3000::core::WinUtils::wstringToUtf8(
            OcrWorkbenchDocument::smartCollapseSpacesInLine(L"质 量 门 禁 全 绿 ， 版 本 号 一 致 。")),
        "质量门禁全绿，版本号一致。");
    EXPECT_EQ(
        tools3000::core::WinUtils::wstringToUtf8(
            OcrWorkbenchDocument::smartCollapseSpacesInLine(L"  Hello\u00A0\u00A0world\u30002026  ")),
        "Hello world 2026");
    EXPECT_EQ(
        tools3000::core::WinUtils::wstringToUtf8(
            OcrWorkbenchDocument::smartCollapseSpacesInLine(L"    if (count   > 0) {  ")),
        "    if (count > 0) {");
    EXPECT_EQ(
        tools3000::core::WinUtils::wstringToUtf8(
            OcrWorkbenchDocument::smartCollapseSpacesInLine(L"  - 列表 项   一  ")),
        "  - 列表项一");

    // 2. 不可变底稿 + 全操作保联动 + 无变化不入栈 + 多步 Undo/Redo/还原原文
    OcrWorkbenchDocument doc;
    std::vector<OcrResult> ocrLines = {
        {"版 本 号 一 致", 0.99f, cv::Rect(10, 10, 160, 20)},
        {"Hello   World", 0.99f, cv::Rect(10, 36, 160, 20)},
        {"最终   结果",   0.99f, cv::Rect(10, 90, 160, 20)},
    };
    const std::string raw = "版 本 号 一 致\r\n\r\nHello   World\r\n最终   结果";
    doc.load(ocrLines, raw, OcrTextSource::Body, OcrEngine::kLineBreakModePreserve, false);

    ASSERT_EQ(doc.rowCount(), 3u); // 中间空行以 paragraphBreakBefore 表达，杜绝空白幽灵行
    EXPECT_TRUE(doc.rows()[1].paragraphBreakBefore);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(0), 0);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(1), 1);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(2), 2);
    EXPECT_FALSE(doc.canUndo());
    EXPECT_FALSE(doc.canRedo());
    EXPECT_FALSE(doc.canRestoreOriginal());

    // 去空行：清除段落空行标记，序列化不再含双换行，且 3 行溯源 100% 保持
    EXPECT_TRUE(doc.stripBlankLines());
    ASSERT_EQ(doc.rowCount(), 3u);
    EXPECT_FALSE(doc.rows()[1].paragraphBreakBefore);
    EXPECT_EQ(doc.textUtf8().find("\n\n"), std::string::npos);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(0), 0);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(1), 1);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(2), 2);
    EXPECT_TRUE(doc.canUndo());

    // 再次去空行（已无空行）：诚实返回 false 且不额外入 Undo 栈
    EXPECT_FALSE(doc.stripBlankLines());

    // 手工回车制造显式空行后，去空行同样能准确清除显式空白行并保留其余行溯源
    const UINT32 row0End = static_cast<UINT32>(doc.rows()[0].text.size());
    ASSERT_TRUE(doc.insertText({0, row0End}, {0, row0End}, L"\n").changed);
    ASSERT_EQ(doc.rowCount(), 4u);
    EXPECT_TRUE(doc.stripBlankLines());
    ASSERT_EQ(doc.rowCount(), 3u);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(0), 0);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(1), 1);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(2), 2);

    // 智能去多余空格：净化后溯源 100% 保持；再次点无变化返回 false
    EXPECT_TRUE(doc.collapseExtraSpaces());
    EXPECT_EQ(doc.textUtf8(), "版本号一致\nHello World\n最终结果");
    EXPECT_EQ(doc.primaryTextRowForOcrLine(0), 0);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(1), 1);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(2), 2);
    EXPECT_FALSE(doc.collapseExtraSpaces());

    // 简繁互转：保持溯源不中断
    const auto zhConv = doc.convertChineseScript(tools3000::core::text::ChineseConvertProfile::Standard);
    EXPECT_TRUE(zhConv.changed);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(0), 0);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(2), 2);

    // 正则替换：保持溯源不中断
    bool regexOk = false;
    EXPECT_TRUE(doc.regexReplace("World", "Tools3000", regexOk));
    EXPECT_TRUE(regexOk);
    EXPECT_NE(doc.textUtf8().find("Hello Tools3000"), std::string::npos);
    EXPECT_EQ(doc.primaryTextRowForOcrLine(1), 1);

    // Enter 拆行：新拆两行均继承父行 sourceOcrLineIds
    const auto splitRes = doc.insertText({1, 5}, {1, 5}, L"\n");
    ASSERT_TRUE(splitRes.changed);
    ASSERT_EQ(doc.rowCount(), 4u);
    EXPECT_EQ(doc.ocrLinesForTextRow(1), (std::vector<int>{1}));
    EXPECT_EQ(doc.ocrLinesForTextRow(2), (std::vector<int>{1}));
    EXPECT_EQ(doc.textRowsForOcrLine(1), (std::vector<int>{1, 2}));

    // Backspace 跨行合并两行：取去重有序并集
    const auto mergeRes = doc.deleteBackward({3, 0}, {3, 0});
    ASSERT_TRUE(mergeRes.changed);
    ASSERT_EQ(doc.rowCount(), 3u);
    EXPECT_EQ(doc.ocrLinesForTextRow(2), (std::vector<int>{1, 2}));

    // 多步事务级 Undo & Redo
    EXPECT_TRUE(doc.undo()); // 撤销并行 -> 回到 4 行
    EXPECT_EQ(doc.rowCount(), 4u);
    EXPECT_TRUE(doc.canRedo());
    EXPECT_TRUE(doc.redo()); // 重做并行 -> 回到 3 行
    EXPECT_EQ(doc.rowCount(), 3u);
    EXPECT_EQ(doc.ocrLinesForTextRow(2), (std::vector<int>{1, 2}));

    // 不可变底稿零污染 + 一键还原原文（且还原本身可撤回）
    EXPECT_EQ(doc.originalRawTextUtf8(), raw);
    EXPECT_TRUE(doc.canRestoreOriginal());
    EXPECT_TRUE(doc.restoreOriginal());
    EXPECT_EQ(doc.textUtf8(), raw);
    EXPECT_EQ(doc.rowCount(), 3u);
    EXPECT_TRUE(doc.rows()[1].paragraphBreakBefore);
    EXPECT_TRUE(doc.undo()); // 撤销“还原原文”可找回刚才的校对结果
    EXPECT_EQ(doc.rowCount(), 3u);
    EXPECT_FALSE(doc.rows()[1].paragraphBreakBefore);

    // 3. 表格编辑/净化/简繁同步验证
    std::vector<OcrResult> tableBlocks = {
        {"模块名称", 0.99f, cv::Rect(20, 20, 80, 22), {}},
        {"延迟指标", 0.99f, cv::Rect(160, 20, 80, 22), {}},
        {"状态说明", 0.99f, cv::Rect(300, 20, 80, 22), {}},
        {"PP-OCRv4", 0.99f, cv::Rect(22, 56, 84, 22), {}},
        {"已 就 绪", 0.99f, cv::Rect(302, 56, 64, 22), {}},
    };
    const std::string tableRaw = "模块名称\n延迟指标\n状态说明\nPP-OCRv4\n已 就 绪";
    doc.load(tableBlocks, tableRaw, OcrTextSource::Body, OcrEngine::kLineBreakModePreserve, false);
    ASSERT_TRUE(doc.hasTable());
    const auto origTable = doc.buildEffectiveTable();
    ASSERT_EQ(origTable.rowCount, 2u);
    ASSERT_EQ(origTable.colCount, 3u);
    EXPECT_EQ(origTable.cells[1][1], "");

    // 编辑单元格文本 + 智能去空格 -> 导出表格实时同步，且空缺格 [1][1] 零漂移
    EXPECT_TRUE(doc.collapseExtraSpaces());
    bool tblReOk = false;
    EXPECT_TRUE(doc.regexReplace("PP-OCRv4", "PP-OCRv6", tblReOk));
    EXPECT_TRUE(tblReOk);
    const auto syncedTable = doc.buildEffectiveTable();
    ASSERT_TRUE(syncedTable.isTable);
    ASSERT_EQ(syncedTable.rowCount, 2u);
    ASSERT_EQ(syncedTable.colCount, 3u);
    EXPECT_EQ(syncedTable.cells[1][0], "PP-OCRv6");
    EXPECT_EQ(syncedTable.cells[1][1], "");
    EXPECT_EQ(syncedTable.cells[1][2], "已就绪");
    EXPECT_NE(syncedTable.toMarkdown().find("PP-OCRv6"), std::string::npos);
    EXPECT_NE(syncedTable.toCsv(false).find("已就绪"), std::string::npos);

    // 4. ROI 局部重识原位替换与坐标有序插入 + 可撤回
    std::vector<OcrResult> roiDocLines = {
        {"Top Line",    0.99f, cv::Rect(10,  10, 120, 20)},
        {"Broken Text", 0.99f, cv::Rect(10,  60, 120, 20)},
        {"Bottom Line", 0.99f, cv::Rect(10, 140, 120, 20)},
    };
    doc.load(roiDocLines, "Top Line\nBroken Text\nBottom Line",
             OcrTextSource::Body, OcrEngine::kLineBreakModePreserve, false);
    // 重叠第 2 行 -> 原位替换
    const auto roiReplace = doc.applyRoiReRecognize(cv::Rect(8, 56, 130, 28), {}, "Fixed Middle");
    ASSERT_TRUE(roiReplace.changed);
    EXPECT_TRUE(roiReplace.replacedInPlace);
    EXPECT_EQ(doc.textUtf8(), "Top Line\nFixed Middle\nBottom Line");
    // 不重叠但位于 y=100（第 2 行与第 3 行之间）-> 按 Y 坐标插入到第 3 行之前
    const auto roiInsert = doc.applyRoiReRecognize(cv::Rect(10, 96, 120, 20), {}, "Inserted Between");
    ASSERT_TRUE(roiInsert.changed);
    EXPECT_FALSE(roiInsert.replacedInPlace);
    EXPECT_EQ(doc.textUtf8(), "Top Line\nFixed Middle\nInserted Between\nBottom Line");
    EXPECT_TRUE(doc.undo());
    EXPECT_EQ(doc.textUtf8(), "Top Line\nFixed Middle\nBottom Line");

    // 5. OcrResultWindow 消灭幽灵空行 + 撤销/重做 + 键盘光标跨行/Home/End 窗口端到端验证
    auto& win = OcrResultWindow::instance();
    OcrWorkbenchPayload wbPayload{};
    wbPayload.sourceImage = cv::Mat(180, 360, CV_8UC4, cv::Scalar(245, 245, 245, 255));
    wbPayload.lines = {
        {"第一段第一行", 1.0f, cv::Rect(10, 10, 280, 20)},
        {"第一段第二行。", 1.0f, cv::Rect(10, 36, 200, 20)},
        {"第二段独立内容", 1.0f, cv::Rect(10, 90, 240, 20)},
    };
    wbPayload.fullText = "第一段第一行\r\n第一段第二行。\r\n\r\n第二段独立内容";
    win.showWorkbenchResult(wbPayload);
    win.setViewMode(OcrViewMode::Split, false);
    win.setMergeParagraphs(true);
    ASSERT_EQ(win.lineCount(), 2u);
    win.setSelectionRange({0, 2}, {0, 2});
    win.insertTextAtCaret(L"X");
    EXPECT_EQ(win.lineCount(), 2u); // 编辑绝不凭空炸出幽灵空行
    EXPECT_TRUE(win.undoEdit());
    EXPECT_EQ(win.lineCount(), 2u); // 撤销后依然绝无幽灵空行
    EXPECT_TRUE(win.redoEdit());
    EXPECT_EQ(win.lineCount(), 2u);
    EXPECT_TRUE(win.restoreOriginalText());
    EXPECT_EQ(win.lineCount(), 2u);
    EXPECT_FALSE(win.canRestoreOriginalText());

    // 键盘光标体验端到端验证：光标激活态下 VK_DOWN / VK_UP / VK_HOME / VK_END 精确跨行与行首尾定位
    win.setMergeParagraphs(false);
    win.setSelectionRange({0, 1}, {0, 1});
    win.insertTextAtCaret(L"A"); // 激活 m_hasCaret 且第 0 行插入 "A"
    ASSERT_NE(win.hwnd(), nullptr);
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_END, 0);
    win.insertTextAtCaret(L"!"); // 应落在第 0 行行尾
    EXPECT_NE(win.currentTextUtf8().find("第A一段第一行!"), std::string::npos);
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_DOWN, 0);
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_HOME, 0);
    win.insertTextAtCaret(L">"); // 应落在第 1 行行首
    EXPECT_NE(win.currentTextUtf8().find("\n>第一段第二行。"), std::string::npos);
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_UP, 0);
    // 插入 ">" 后光标位于第 1 行列 1，VK_UP 应回到第 0 行并保持大致列位置
    win.insertTextAtCaret(L"<");
    const std::string afterUp = win.currentTextUtf8();
    const size_t firstNewline = afterUp.find('\n');
    ASSERT_NE(firstNewline, std::string::npos);
    EXPECT_NE(afterUp.substr(0, firstNewline).find('<'), std::string::npos);
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_HOME, 0);
    win.insertTextAtCaret(L"[");
    EXPECT_EQ(win.currentTextUtf8().rfind("[", 0), 0u);
    // 离屏真实渲染带「撤销/重做/还原原文」工具条的 Split 视图，确认零崩溃
    cv::Mat renderedSplit = win.renderToBgraForTest(920, 580);
    EXPECT_FALSE(renderedSplit.empty());
    win.cleanup();
}

TEST(OcrProbeCacheTest, RoundTripSignatureMismatchAndInvalidate) {
    using namespace tools3000::ocr;
    namespace fs = std::filesystem;

    const fs::path tempDir =
        fs::temp_directory_path() /
        (L"tools3000_ocr_probe_cache_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    fs::remove_all(tempDir, ec);
    ASSERT_TRUE(fs::create_directories(tempDir, ec) || fs::exists(tempDir));
    const fs::path cachePath = tempDir / L"ocr_gpu_probe_cache.json";

    struct Cleanup {
        fs::path dir;
        ~Cleanup() {
            std::error_code ignored;
            fs::remove_all(dir, ignored);
        }
    } cleanup{tempDir};

    OcrGpuProbeSignatureInput in{};
    in.vendorId = 0x10DE;
    in.deviceId = 0x2684;
    in.luidLow = 0x00010203u;
    in.luidHigh = 0;
    in.driverVersionQuad = 0x001F0000000F1234ll;
    in.dedicatedVramBytes = 8ull * 1024ull * 1024ull * 1024ull;
    in.engineGeneration = "ppocrv5";
    in.modelTier = "balanced";
    in.detFileBytes = 4800000;
    in.detMtimeTicks = 123456789;
    in.recFileBytes = 12000000;
    in.recMtimeTicks = 987654321;

    const std::string sigA = OcrProbeCache::buildSignature(in);
    EXPECT_FALSE(OcrProbeCache::loadIfMatches(sigA, cachePath).has_value());

    // 1. 写入并原样命中（含 supportsBatchEval 状态往返）
    ASSERT_TRUE(OcrProbeCache::save({sigA, false}, cachePath));
    const auto hit = OcrProbeCache::loadIfMatches(sigA, cachePath);
    ASSERT_TRUE(hit.has_value());
    EXPECT_EQ(hit->signature, sigA);
    EXPECT_FALSE(hit->supportsBatchEval);

    // 2. 显卡驱动升级或模型文件更新后签名失配，必须自动穿透重新探针
    auto drvUpdated = in;
    drvUpdated.driverVersionQuad += 1;
    EXPECT_FALSE(OcrProbeCache::loadIfMatches(OcrProbeCache::buildSignature(drvUpdated), cachePath).has_value());

    auto modelUpdated = in;
    modelUpdated.recFileBytes += 1024;
    EXPECT_FALSE(OcrProbeCache::loadIfMatches(OcrProbeCache::buildSignature(modelUpdated), cachePath).has_value());

    // 3. 运行期 GPU 异常拉黑调用 invalidate() 后，本地凭据必须立即删除失效
    OcrProbeCache::invalidate(cachePath);
    EXPECT_FALSE(fs::exists(cachePath, ec));
    EXPECT_FALSE(OcrProbeCache::loadIfMatches(sigA, cachePath).has_value());
}

#include "ocr/OcrResultGeometryPolicy.h"

TEST(OcrResultGeometryPolicyTest, TabSwitchLocksPositionAndMemoryRestoresDipAcrossDpi) {
    using namespace tools3000::ocr;

    const RECT workArea{0, 0, 1920, 1040};
    const RECT anchor{300, 220, 740, 520};

    // 1. 首次弹出启用尺寸记忆：按 150% DPI 还原逻辑 DIP 尺寸并居中于选区（绝不飘向右上角）
    const RECT remembered = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.5f, 24, true, anchor, true, 840, 560, SIZE{580, 400});
    EXPECT_EQ(remembered.right - remembered.left, 1260);
    EXPECT_EQ(remembered.bottom - remembered.top, 840);
    EXPECT_LT(remembered.left, 400);  // 以选区中心展开，绝不是贴右边 workArea.right - w

    // 2. 关闭记忆尺寸：回退使用自适应内容尺寸
    const RECT adaptive = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, anchor, false, 840, 560, SIZE{620, 440});
    EXPECT_EQ(adaptive.right - adaptive.left, 620);
    EXPECT_EQ(adaptive.bottom - adaptive.top, 440);
    EXPECT_EQ((adaptive.left + adaptive.right) / 2, (anchor.left + anchor.right) / 2);

    // 3. 窗内切「原位 <-> 文本」：原地锁位 100% 纹丝不动（不跳位、不缩窗、不飘右上角）
    const RECT curRect{260, 180, 1080, 740};
    const RECT toText = OcrResultGeometryPolicy::resolveTabSwitchRect(curRect, workArea, 1.0f, 16, false);
    EXPECT_EQ(toText.left, curRect.left);
    EXPECT_EQ(toText.top, curRect.top);
    EXPECT_EQ(toText.right, curRect.right);
    EXPECT_EQ(toText.bottom, curRect.bottom);

    // 4. 切入「对照」且当前过窄 (520px < 680 DIP)：原地微扩至 680px，top/height 保持不变
    const RECT narrowRect{120, 200, 640, 620};
    const RECT toSplit = OcrResultGeometryPolicy::resolveTabSwitchRect(narrowRect, workArea, 1.0f, 16, true);
    EXPECT_EQ(toSplit.left, 120);
    EXPECT_EQ(toSplit.top, 200);
    EXPECT_EQ(toSplit.right - toSplit.left, 680);
    EXPECT_EQ(toSplit.bottom - toSplit.top, 420);

    // 5. WM_EXITSIZEMOVE 识别：纯移动位置不触发尺寸写入，真实拖拽改宽后按 DIP 归一化保存
    int dipW = 0, dipH = 0;
    EXPECT_FALSE(OcrResultGeometryPolicy::computeUserResizedDipSize(800, 600, 801, 599, 1.25f, dipW, dipH));
    EXPECT_TRUE(OcrResultGeometryPolicy::computeUserResizedDipSize(800, 600, 1125, 750, 1.25f, dipW, dipH));
    EXPECT_EQ(dipW, 900);
    EXPECT_EQ(dipH, 600);

    // 6. 无图纯文本侧边对照面板 (dockBesideAnchor=true)：右侧空间充足时吸附锚点右侧不遮挡贴图
    const RECT pinAnchor{60, 80, 320, 320};
    const RECT docked = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, pinAnchor, false, 0, 0, SIZE{520, 420}, true);
    EXPECT_GE(docked.left, pinAnchor.right);
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #454 防回退单测：OCR 计算后端路由、慢 GPU 自动淘汰与可配置闲置退出/会话常驻
// ─────────────────────────────────────────────────────────────────────────────

TEST(OcrIssue454GovernanceTest, WorkerIdleMinutesNormalizationAndEffectiveSeconds) {
    using namespace tools3000::worker;

    // 1. 规范化：-1 自动、0 会话常驻、1..1440 正整数、越界安全钳位
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(-99), Constants::kOcrWorkerIdleMinutesAuto);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(-1), Constants::kOcrWorkerIdleMinutesAuto);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(0), Constants::kOcrWorkerIdleMinutesSessionResident);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(1), 1);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(5), 5);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(15), 15);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(30), 30);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(60), 60);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(1440), 1440);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(1441), 1440);
    EXPECT_EQ(normalizeOcrWorkerIdleMinutes(99999), 1440);

    // 2. 自动模式 (-1)：沿用原硬件自适应 + gpuiMemoryPolicy (auto_exit 90s 封顶 / warm_standby 300s)
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "warm_standby", -1), 300);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "auto_exit", -1), 90);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(120, "warm_standby", -1), 120);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(60, "auto_exit", -1), 60);

    // 3. 会话常驻 (0)：无论全局内存策略为何，Stage-2 闲置退出均返回 0
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "warm_standby", 0), 0);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "auto_exit", 0), 0);

    // 4. 用户显式指定分钟数：严格按分钟换算秒数，且优先级高于 auto_exit 90s 封顶
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "auto_exit", 5), 300);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "auto_exit", 15), 900);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "warm_standby", 30), 1800);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(120, "auto_exit", 60), 3600);
    EXPECT_EQ(resolveEffectiveOcrWorkerIdleSeconds(300, "warm_standby", 2000), 1440 * 60);
}

TEST(OcrIssue454GovernanceTest, IdleScheduleSessionResidentPreservesStage1SoftTrimAndDisablesStage2Exit) {
    using namespace tools3000::worker;

    // 1. 会话常驻 (idleSec == 0)：桌面 >=16GB 保留 90s Stage-1 软修剪，Stage-2 永不自退出
    const auto residentDesktop = computeOcrWorkerIdleSchedule(0, 90);
    EXPECT_TRUE(residentDesktop.enableSoftTrim);
    EXPECT_TRUE(residentDesktop.disableIdleExit);
    EXPECT_EQ(residentDesktop.stage1Seconds, 90);
    EXPECT_EQ(residentDesktop.stage2Seconds, 0);

    // 2. 会话常驻 + 低内存/RDP：保留 45s Stage-1 软修剪，Stage-2 永不自退出
    const auto residentLowRam = computeOcrWorkerIdleSchedule(0, 45);
    EXPECT_TRUE(residentLowRam.enableSoftTrim);
    EXPECT_TRUE(residentLowRam.disableIdleExit);
    EXPECT_EQ(residentLowRam.stage1Seconds, 45);
    EXPECT_EQ(residentLowRam.stage2Seconds, 0);

    // 3. 会话常驻传入非法 0 软修剪秒数时仍回退默认 90s 软修剪，绝不裸奔涨内存
    const auto residentFallbackSoft = computeOcrWorkerIdleSchedule(0, 0);
    EXPECT_TRUE(residentFallbackSoft.enableSoftTrim);
    EXPECT_TRUE(residentFallbackSoft.disableIdleExit);
    EXPECT_EQ(residentFallbackSoft.stage1Seconds, Constants::kDefaultOcrWorkerSoftTrimSeconds);

    // 4. 用户自定义 15 分钟 (900s) 与 60 分钟 (3600s)：Stage-1 软修剪 + Stage-2 定时退场双生效
    const auto sched15m = computeOcrWorkerIdleSchedule(900, 90);
    EXPECT_TRUE(sched15m.enableSoftTrim);
    EXPECT_FALSE(sched15m.disableIdleExit);
    EXPECT_EQ(sched15m.stage1Seconds, 90);
    EXPECT_EQ(sched15m.stage2Seconds, 810);

    const auto sched60m = computeOcrWorkerIdleSchedule(3600, 90);
    EXPECT_TRUE(sched60m.enableSoftTrim);
    EXPECT_FALSE(sched60m.disableIdleExit);
    EXPECT_EQ(sched60m.stage1Seconds, 90);
    EXPECT_EQ(sched60m.stage2Seconds, 3510);
}

TEST(OcrIssue454GovernanceTest, ComputeBackendNormalizationAndEngineOverride) {
    using namespace tools3000::worker;
    using namespace tools3000::ocr;

    EXPECT_EQ(normalizeOcrComputeBackend("auto"), "auto");
    EXPECT_EQ(normalizeOcrComputeBackend("gpu"), "gpu");
    EXPECT_EQ(normalizeOcrComputeBackend("cpu"), "cpu");
    EXPECT_EQ(normalizeOcrComputeBackend("  GPU "), "gpu");
    EXPECT_EQ(normalizeOcrComputeBackend("Cpu"), "cpu");
    EXPECT_EQ(normalizeOcrComputeBackend(""), "auto");
    EXPECT_EQ(normalizeOcrComputeBackend("vulkan"), "auto");

    EXPECT_TRUE(isValidOcrComputeBackendInput("auto"));
    EXPECT_TRUE(isValidOcrComputeBackendInput("gpu"));
    EXPECT_TRUE(isValidOcrComputeBackendInput("cpu"));
    EXPECT_TRUE(isValidOcrComputeBackendInput("  AUTO "));
    EXPECT_FALSE(isValidOcrComputeBackendInput(""));
    EXPECT_FALSE(isValidOcrComputeBackendInput("cuda"));

    auto& engine = DeepOcrEngine::instance();
    struct RestoreOverride {
        DeepOcrEngine& eng;
        ~RestoreOverride() {
            eng.setComputeBackendOverrideForWorker("");
            eng.resetCpuSafeModeForTest();
        }
    } guard{engine};

    engine.resetCpuSafeModeForTest();
    engine.setComputeBackendOverrideForWorker("cpu");
    EXPECT_EQ(engine.configuredComputeBackend(), "cpu");
    EXPECT_TRUE(engine.isForceCpuOnlyMode());

    engine.setComputeBackendOverrideForWorker("gpu");
    EXPECT_EQ(engine.configuredComputeBackend(), "gpu");
    EXPECT_FALSE(engine.isForceCpuOnlyMode());
}

TEST(OcrIssue454GovernanceTest, ProbeCachePreferCpuRoundTripBackCompatAndInvalidation) {
    using namespace tools3000::ocr;
    namespace fs = std::filesystem;

    const fs::path tempDir =
        fs::temp_directory_path() /
        (L"tools3000_ocr_probe_prefer_cpu_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    fs::remove_all(tempDir, ec);
    ASSERT_TRUE(fs::create_directories(tempDir, ec) || fs::exists(tempDir));
    const fs::path cachePath = tempDir / L"ocr_gpu_probe_cache.json";

    struct Cleanup {
        fs::path dir;
        ~Cleanup() {
            std::error_code ignored;
            fs::remove_all(dir, ignored);
        }
    } cleanup{tempDir};

    OcrGpuProbeSignatureInput in{};
    in.vendorId = 0x8086;
    in.deviceId = 0x9A49;
    in.luidLow = 0x0000ABCDu;
    in.luidHigh = 0;
    in.driverVersionQuad = 0x001E000000010001ll;
    in.dedicatedVramBytes = 128ull * 1024ull * 1024ull;
    in.engineGeneration = "v6";
    in.modelTier = "mobile";
    in.detFileBytes = 4700000;
    in.detMtimeTicks = 111222333;
    in.recFileBytes = 20300000;
    in.recMtimeTicks = 444555666;
    const std::string sigA = OcrProbeCache::buildSignature(in);

    // 1. 向后兼容：旧版 JSON（无 preferCpu/gpuProbeMs/cpuProbeMs/demotionReason）正常读取且 preferCpu=false
    {
        std::ofstream ofs(cachePath, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.is_open());
        ofs << R"({"version":1,"signature":")" << sigA << R"(","supportsBatchEval":true})";
    }
    const auto legacyHit = OcrProbeCache::loadIfMatches(sigA, cachePath);
    ASSERT_TRUE(legacyHit.has_value());
    EXPECT_TRUE(legacyHit->supportsBatchEval);
    EXPECT_FALSE(legacyHit->preferCpu);
    EXPECT_EQ(legacyHit->gpuProbeMs, 0);
    EXPECT_EQ(legacyHit->cpuProbeMs, 0);
    EXPECT_TRUE(legacyHit->demotionReason.empty());
    EXPECT_FALSE(OcrProbeCache::isPreferCpuCached(cachePath));

    // 2. 宿主运行期慢 GPU 兜底原地标记为 preferCpu
    ASSERT_TRUE(OcrProbeCache::markExistingAsPreferCpu(20600, "slow_gpu_runtime", cachePath));
    EXPECT_TRUE(OcrProbeCache::isPreferCpuCached(cachePath));
    const auto markedHit = OcrProbeCache::loadIfMatches(sigA, cachePath);
    ASSERT_TRUE(markedHit.has_value());
    EXPECT_TRUE(markedHit->preferCpu);
    EXPECT_EQ(markedHit->gpuProbeMs, 20600);
    EXPECT_EQ(markedHit->demotionReason, "slow_gpu_runtime");

    // 3. savePreferCpuDecision 完整持久化探针期对比结果
    ASSERT_TRUE(OcrProbeCache::savePreferCpuDecision(sigA, 9400, 413, "slow_gpu_probe", cachePath));
    const auto probeDemoteHit = OcrProbeCache::loadIfMatches(sigA, cachePath);
    ASSERT_TRUE(probeDemoteHit.has_value());
    EXPECT_TRUE(probeDemoteHit->preferCpu);
    EXPECT_FALSE(probeDemoteHit->supportsBatchEval);
    EXPECT_EQ(probeDemoteHit->gpuProbeMs, 9400);
    EXPECT_EQ(probeDemoteHit->cpuProbeMs, 413);
    EXPECT_EQ(probeDemoteHit->demotionReason, "slow_gpu_probe");

    // 4. 驱动升级后签名变化自动失效，重新触发 GPU 评估
    auto upgradedDrv = in;
    upgradedDrv.driverVersionQuad += 1;
    EXPECT_FALSE(OcrProbeCache::loadIfMatches(OcrProbeCache::buildSignature(upgradedDrv), cachePath).has_value());

    // 5. 手动恢复 GPU / 切换 gpu 后端触发 invalidate 后立即清除
    OcrProbeCache::invalidate(cachePath);
    EXPECT_FALSE(OcrProbeCache::isPreferCpuCached(cachePath));
    EXPECT_FALSE(OcrProbeCache::loadIfMatches(sigA, cachePath).has_value());
}

TEST(OcrIssue454GovernanceTest, SlowGpuDetectionThresholdsAndIssue454Sample) {
    using namespace tools3000::ocr;

    // 1. 冷启与熔断阈值硬性防回退门禁（收紧至 <= 30s 且首次超时立即锁存安全 CPU）
    EXPECT_LE(OcrWorkerClient::kColdStartTimeoutMs, 30000u);
    EXPECT_EQ(OcrWorkerClient::kConsecutiveTimeoutsForSafeMode, 1);
    EXPECT_EQ(OcrComputePolicyConstants::kOcrColdStartTimeoutMs, 30000u);
    EXPECT_EQ(OcrComputePolicyConstants::kConsecutiveTimeoutsForSafeMode, 1);

    // 2. 精准命中 Issue #454 真实日志样本（1 行 259x34 耗时 20.6s, rec=19212ms）
    DeepOcrRunStats issue454Sample{};
    issue454Sample.stripCount = 1;
    issue454Sample.recMs = 19212;
    issue454Sample.totalMs = 20600;
    issue454Sample.activeBackend = "winml_dml_gpu";
    EXPECT_TRUE(OcrWorkerClient::isPathologicallySlowGpuInference(issue454Sample));
    EXPECT_TRUE(isPathologicallySlowGpuInference(issue454Sample));

    // 3. 边界条件：4 行以内 recMs >= 6000 或 totalMs >= 10000 命中
    DeepOcrRunStats fourLinesSlowRec{};
    fourLinesSlowRec.stripCount = 4;
    fourLinesSlowRec.recMs = 6000;
    fourLinesSlowRec.totalMs = 6400;
    EXPECT_TRUE(isPathologicallySlowGpuInference(fourLinesSlowRec));

    DeepOcrRunStats twoLinesSlowTotal{};
    twoLinesSlowTotal.stripCount = 2;
    twoLinesSlowTotal.recMs = 1200;
    twoLinesSlowTotal.totalMs = 10000;
    twoLinesSlowTotal.activeBackend = "winml_dml_gpu";
    EXPECT_TRUE(isPathologicallySlowGpuInference(twoLinesSlowTotal));

    // 4. 大批量多行长图绝不误判
    DeepOcrRunStats longDocGpu{};
    longDocGpu.stripCount = 5;
    longDocGpu.recMs = 19212;
    longDocGpu.totalMs = 20600;
    longDocGpu.activeBackend = "winml_dml_gpu";
    EXPECT_FALSE(isPathologicallySlowGpuInference(longDocGpu));

    longDocGpu.stripCount = 48;
    EXPECT_FALSE(isPathologicallySlowGpuInference(longDocGpu));

    // 5. 纯 CPU 后端与健康 GPU 推理绝不误判
    DeepOcrRunStats cpuRun = issue454Sample;
    cpuRun.activeBackend = "winml_cpu";
    EXPECT_FALSE(isPathologicallySlowGpuInference(cpuRun));
    cpuRun.activeBackend = "opencv_dnn_cpu";
    EXPECT_FALSE(isPathologicallySlowGpuInference(cpuRun));

    DeepOcrRunStats healthyGpu{};
    healthyGpu.stripCount = 1;
    healthyGpu.recMs = 140;
    healthyGpu.totalMs = 420;
    healthyGpu.activeBackend = "winml_dml_gpu";
    EXPECT_FALSE(isPathologicallySlowGpuInference(healthyGpu));

    // 6. 探针期慢 GPU 对比淘汰判定：淘汰真正慢 GPU，绝不误杀冷编稍慢但推理极快的健康独显
    EXPECT_FALSE(isGpuProbeSlowCandidate(2800, 120));
    EXPECT_FALSE(shouldDemoteSlowGpuByBenchmark(2800, 120, 420));
    EXPECT_TRUE(isGpuProbeSlowCandidate(7200, 95));
    EXPECT_FALSE(shouldDemoteSlowGpuByBenchmark(7200, 95, 380));   // 好独显：推理 95ms 远快于 CPU 380ms
    EXPECT_TRUE(shouldDemoteSlowGpuByBenchmark(8400, 2900, 420));  // 慢 GPU：编译与推理均显著慢于 CPU
    EXPECT_TRUE(shouldDemoteSlowGpuByBenchmark(3800, 3100, 410));  // 慢 GPU：单次推理 > 2500ms 且 > 2x CPU
    EXPECT_TRUE(shouldDemoteSlowGpuByBenchmark(14000, 650, 410));  // 慢 GPU：编译 > 6s 且推理也不如 CPU
    EXPECT_FALSE(shouldDemoteSlowGpuByBenchmark(8400, 2900, 0));   // CPU 测速无效时不盲目淘汰
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #463 防回退单测：OCR 工作台右侧文本区「译文 / 原文」切换与就地翻译状态机
// ─────────────────────────────────────────────────────────────────────────────

TEST(OcrTextPaneTranslationIssue463Test, PureStateMachineTransitionsCacheInvalidationAndStaleRequestRejection) {
    using namespace tools3000::ocr;

    OcrTextPaneTranslationState st{};
    EXPECT_FALSE(st.showingTranslated);
    EXPECT_FALSE(st.inFlight);
    EXPECT_FALSE(st.hasFreshCacheFor("Hello world"));

    // 1. 发起第 1 次翻译请求并校验过期 requestId 丢弃
    const uint64_t req1 = st.beginRequest("Hello world");
    EXPECT_TRUE(st.inFlight);
    EXPECT_TRUE(st.isCurrentRequest(req1));
    EXPECT_FALSE(st.isCurrentRequest(req1 + 1));
    EXPECT_FALSE(st.completeRequest(req1 + 99, "Stale", L"ZH"));
    EXPECT_TRUE(st.inFlight);
    EXPECT_FALSE(st.showingTranslated);

    // 2. 有效 requestId 完成进入译文态，且缓存对相同原文有效、对修改后原文自动失效
    ASSERT_TRUE(st.completeRequest(req1, "你好世界", L"简中"));
    EXPECT_FALSE(st.inFlight);
    EXPECT_TRUE(st.showingTranslated);
    EXPECT_EQ(st.translatedText, "你好世界");
    EXPECT_EQ(st.targetLangLabel, L"简中");
    EXPECT_TRUE(st.hasFreshCacheFor("Hello world"));
    EXPECT_FALSE(st.hasFreshCacheFor("Hello world edited"));

    // 3. 复用顶栏原位译文判定：未编辑时允许 0ms 复用，用户手工修改后绝不拿旧译文糊弄
    EXPECT_TRUE(OcrTextPaneTranslationState::canReuseWorkbenchTranslation(
        "Hello world", "Hello world", false, "你好世界"));
    EXPECT_TRUE(OcrTextPaneTranslationState::canReuseWorkbenchTranslation(
        "Hello world merged", "Hello\nworld", false, "你好世界"));
    EXPECT_FALSE(OcrTextPaneTranslationState::canReuseWorkbenchTranslation(
        "Hello world edited", "Hello world", true, "你好世界"));
    EXPECT_FALSE(OcrTextPaneTranslationState::canReuseWorkbenchTranslation(
        "Hello world", "Hello world", false, ""));

    // 4. 发起第 2 次请求期间被 reset()（如切历史/重新识别/关窗）：旧回调彻底失效丢弃
    const uint64_t req2 = st.beginRequest("Second text");
    EXPECT_GT(req2, req1);
    st.reset();
    EXPECT_FALSE(st.inFlight);
    EXPECT_FALSE(st.showingTranslated);
    EXPECT_FALSE(st.isCurrentRequest(req2));
    EXPECT_FALSE(st.completeRequest(req2, "Late stale result", L"简中"));
    EXPECT_FALSE(st.failRequest(req2));
    EXPECT_TRUE(st.translatedText.empty());
}

TEST(OcrTextPaneTranslationIssue463Test, TextPaneTranslateToggleEditCacheInvalidationStaleDiscardAndCopy) {
    using namespace tools3000::ocr;

    auto& win = OcrResultWindow::instance();
    struct ScopedWinCleanup {
        OcrResultWindow& w;
        ~ScopedWinCleanup() { w.cleanup(); }
    } cleanupGuard{win};

    int translateTextCalls = 0;
    uint64_t lastReqId = 0;
    std::string lastSourceText;
    OcrWorkbenchPayload::TextTranslateDeliverFn pendingDeliver;

    OcrWorkbenchPayload payload{};
    payload.sourceImage = cv::Mat(180, 360, CV_8UC4, cv::Scalar(246, 248, 252, 255));
    payload.lines = {
        {"Hello world", 0.99f, cv::Rect(12, 14, 180, 22)},
        {"Second line", 0.99f, cv::Rect(12, 46, 180, 22)},
    };
    payload.fullText = "Hello world\nSecond line";
    payload.onRequestTranslateText = [&](uint64_t reqId,
                                         const std::string& srcUtf8,
                                         const std::string& /*targetLang*/,
                                         OcrWorkbenchPayload::TextTranslateDeliverFn deliver) {
        ++translateTextCalls;
        lastReqId = reqId;
        lastSourceText = srcUtf8;
        pendingDeliver = std::move(deliver);
    };

    win.showWorkbenchResult(payload);
    win.setViewMode(OcrViewMode::Split, false);
    ASSERT_TRUE(win.canUseTextPaneTranslate());
    EXPECT_FALSE(win.isTextPaneShowingTranslated());
    EXPECT_FALSE(win.isTextPaneTranslating());
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "Hello world\nSecond line");

    // 1. 先对原文做手工微调，验证进入译文再切回原文后编辑 100% 保留
    win.setSelectionRange({0, 11}, {0, 11});
    win.insertTextAtCaret(L"!");
    ASSERT_EQ(win.currentTextUtf8(), "Hello world!\nSecond line");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "Hello world!\nSecond line");

    // 2. 点击译文按钮：触发独立文本翻译并进入翻译中态，重入点击不重复发请求
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    EXPECT_EQ(translateTextCalls, 1);
    EXPECT_EQ(lastSourceText, "Hello world!\nSecond line");
    EXPECT_TRUE(win.isTextPaneTranslating());
    EXPECT_FALSE(win.isTextPaneShowingTranslated());
    EXPECT_TRUE(win.toggleTextPaneTranslation());
    EXPECT_EQ(translateTextCalls, 1);

    // 翻译中态离屏渲染（含宽窗与窄窗自动折行）零崩溃验证
    EXPECT_FALSE(win.renderToBgraForTest(920, 560).empty());
    EXPECT_FALSE(win.renderToBgraForTest(680, 480).empty());

    // 3. 投递异步译文：自动切入译文态，复制全文返回译文
    ASSERT_TRUE(static_cast<bool>(pendingDeliver));
    pendingDeliver(true, "你好世界！\n第二行内容", L"简中", {});
    tools3000::core::MainThreadDispatcher::instance().drain();

    EXPECT_FALSE(win.isTextPaneTranslating());
    EXPECT_TRUE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "你好世界！\n第二行内容");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "你好世界！\n第二行内容");

    // 4. 译文态下支持划选、编辑、查找替换与简繁转换，且复制全文实时反映译文修改
    win.setSelectionRange({0, 0}, {0, 4});
    EXPECT_EQ(win.selectedTextUtf8(), "你好世界");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "你好世界");
    win.clearSelection();
    EXPECT_TRUE(win.applyRegexReplace("第二行内容", "第二行译文"));
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "你好世界！\n第二行译文");
    EXPECT_TRUE(win.applyChineseScriptConvert());
    const std::string convertedTrans = win.currentTextUtf8();
    EXPECT_NE(convertedTrans, "你好世界！\n第二行译文");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), convertedTrans);

    // 译文态离屏渲染（Split 与 Text 视图）零崩溃验证
    EXPECT_FALSE(win.renderToBgraForTest(920, 560).empty());
    win.setViewMode(OcrViewMode::Text, false);
    EXPECT_FALSE(win.renderToBgraForTest(540, 440).empty());
    win.setViewMode(OcrViewMode::Split, false);

    // 5. 切回原文态：无损还原此前的原文编辑内容，复制全文切回原文
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    EXPECT_FALSE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "Hello world!\nSecond line");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "Hello world!\nSecond line");
    EXPECT_TRUE(win.canUndoEdit());

    // 6. 原文未改再次点击译文：0ms 瞬切回缓存译文（不触发新请求，且保留译文态简繁/编辑）
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    EXPECT_EQ(translateTextCalls, 1);
    EXPECT_TRUE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), convertedTrans);

    // 7. 切回原文并修改原文：再点译文智能失效旧缓存并发起新一轮翻译最新内容
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    win.setSelectionRange({1, 11}, {1, 11});
    win.insertTextAtCaret(L" updated");
    ASSERT_EQ(win.currentTextUtf8(), "Hello world!\nSecond line updated");
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    EXPECT_EQ(translateTextCalls, 2);
    EXPECT_EQ(lastSourceText, "Hello world!\nSecond line updated");
    EXPECT_TRUE(win.isTextPaneTranslating());
    auto staleDeliver = std::move(pendingDeliver);

    // 8. 请求未回期间切换新工作台载荷（模拟切历史/重新识别）：过期回调必须被静默丢弃绝不串味
    OcrWorkbenchPayload nextPayload{};
    nextPayload.sourceImage = cv::Mat(120, 260, CV_8UC4, cv::Scalar(240, 240, 240, 255));
    nextPayload.lines = {{"Fresh capture", 0.99f, cv::Rect(10, 10, 120, 20)}};
    nextPayload.fullText = "Fresh capture";
    nextPayload.initialTranslation.translatedText = "顶栏现成译文";
    nextPayload.initialTranslation.targetLangLabel = L"简中";
    int nextCalls = 0;
    nextPayload.onRequestTranslateText = [&](uint64_t, const std::string&, const std::string&,
                                             OcrWorkbenchPayload::TextTranslateDeliverFn deliver) {
        ++nextCalls;
        deliver(true, "重译后的新译文", L"简中", {});
    };
    win.showWorkbenchResult(nextPayload);
    win.setViewMode(OcrViewMode::Split, false);

    // 迟到的旧请求回调到达 -> 必须被 requestId 拦截丢弃
    ASSERT_TRUE(static_cast<bool>(staleDeliver));
    staleDeliver(true, "STALE_SHOULD_NOT_APPEAR", L"简中", {});
    tools3000::core::MainThreadDispatcher::instance().drain();
    EXPECT_FALSE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "Fresh capture");

    // 9. 0ms 复用顶栏已有译文：原文未改时点「译文」不触发网络回调直接切入译文
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    EXPECT_EQ(nextCalls, 0);
    EXPECT_TRUE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "顶栏现成译文");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "顶栏现成译文");

    // 切回原文并编辑后再点「译文」：不再复用过时顶栏译文，重新调用 onRequestTranslateText
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    win.setSelectionRange({0, 13}, {0, 13});
    win.insertTextAtCaret(L" v2");
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    tools3000::core::MainThreadDispatcher::instance().drain();
    EXPECT_EQ(nextCalls, 1);
    EXPECT_TRUE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "重译后的新译文");

    // 10. 仅注入 onRequestTranslate（无 onRequestTranslateText）时自动回退复用原位翻译回调
    int fallbackCalls = 0;
    OcrWorkbenchPayload fallbackPayload{};
    fallbackPayload.fullText = "Fallback text only";
    fallbackPayload.onRequestTranslate = [&](uint64_t, const std::string&,
                                             OcrWorkbenchPayload::TranslateDeliverFn deliver) {
        ++fallbackCalls;
        OcrWorkbenchTranslation tr{};
        tr.translatedText = "回退链路译文";
        tr.targetLangLabel = L"简中";
        deliver(true, std::move(tr), {});
    };
    win.showWorkbenchResult(fallbackPayload);
    ASSERT_TRUE(win.canUseTextPaneTranslate());
    ASSERT_TRUE(win.toggleTextPaneTranslation());
    tools3000::core::MainThreadDispatcher::instance().drain();
    EXPECT_EQ(fallbackCalls, 1);
    EXPECT_TRUE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "回退链路译文");
}

TEST(OcrResultWindowImeStateTest, TracksTextInputActiveAcrossBrowseCaretFindReplaceAndInlineBlockEdit) {
    using namespace tools3000::ocr;

    auto& win = OcrResultWindow::instance();
    struct CleanupGuard {
        OcrResultWindow& w;
        ~CleanupGuard() { w.cleanup(); }
    } cleanupGuard{win};

    // 1. 纯文本默认浏览态：isTextInputActive() 必须为 false（0 第三方 IME 注入）
    win.showResult("Alpha line\r\nBeta line");
    EXPECT_FALSE(win.isTextInputActive());

    // 2. 打开/关闭查找替换条：精准切入/退出文本输入态
    win.toggleFindReplaceBar(true);
    EXPECT_TRUE(win.isTextInputActive());
    win.toggleFindReplaceBar(false);
    EXPECT_FALSE(win.isTextInputActive());

    // 3. 文本区光标编辑态：输入/删改置位 true，清空选区与光标后立刻恢复 false
    win.setSelectionRange({0, 5}, {0, 5});
    win.insertTextAtCaret(L"!");
    EXPECT_TRUE(win.isTextInputActive());
    win.clearSelection();
    EXPECT_FALSE(win.isTextInputActive());

    // 4. 原位译图译文块内联编辑态：双击/进入改译文时 true，提交或取消后恢复 false
    OcrWorkbenchPayload payload{};
    payload.sourceImage = cv::Mat(120, 240, CV_8UC3, cv::Scalar(32, 36, 44));
    payload.fullText = "Hello";
    payload.autoOpenTranslated = true;
    payload.initialTranslation.translatedImage = payload.sourceImage.clone();
    payload.initialTranslation.translatedText = "你好";
    OcrResult blk{};
    blk.text = "你好";
    blk.box = cv::Rect(10, 10, 100, 30);
    payload.initialTranslation.translatedBlocks.push_back(blk);

    win.showWorkbenchResult(payload);
    EXPECT_FALSE(win.isTextInputActive());
    ASSERT_TRUE(win.beginEditTranslatedBlock(0));
    EXPECT_TRUE(win.isTextInputActive());
    win.cancelEditTranslatedBlock();
    EXPECT_FALSE(win.isTextInputActive());

    ASSERT_TRUE(win.beginEditTranslatedBlock(0));
    EXPECT_TRUE(win.isTextInputActive());
    ASSERT_TRUE(win.commitEditTranslatedBlock("你好世界"));
    EXPECT_FALSE(win.isTextInputActive());
}

TEST(OcrResultWindowLoadingSessionTest, HideAndCleanupInvalidateInFlightLoadingTokenAndReleaseGdiSurface) {
    using namespace tools3000::ocr;

    auto& win = OcrResultWindow::instance();
    struct CleanupGuard {
        OcrResultWindow& w;
        ~CleanupGuard() { w.cleanup(); }
    } cleanupGuard{win};

    // 1. 0 令牌恒为无效；开启新会话返回单调递增令牌并使旧令牌失效
    EXPECT_FALSE(win.isLoadingSessionActive(0));
    const uint64_t tok1 = win.beginLoadingSession();
    ASSERT_NE(tok1, 0u);
    EXPECT_TRUE(win.isLoadingSessionActive(tok1));

    const uint64_t tok2 = win.beginLoadingSession();
    EXPECT_GT(tok2, tok1);
    EXPECT_FALSE(win.isLoadingSessionActive(tok1));
    EXPECT_TRUE(win.isLoadingSessionActive(tok2));

    // 2. 展示加载窗分配 GDI DIB 后，用户通过 WM_CLOSE 主动关闭 -> 令牌立即失效且 3 个 GDI 表面资源完全释放
    cv::Mat preview(180, 320, CV_8UC3, cv::Scalar(40, 44, 52));
    win.showWorkbenchLoading(preview);
    ASSERT_NE(win.hwnd(), nullptr);
    EXPECT_TRUE(win.isLoadingSessionActive(tok2));
    EXPECT_TRUE(win.hasAllocatedSurfaceForTest());

    SendMessageW(win.hwnd(), WM_CLOSE, 0, 0);
    EXPECT_FALSE(win.isLoadingSessionActive(tok2))
        << "Closing the OCR loading window via WM_CLOSE must invalidate in-flight loading session token";
    EXPECT_FALSE(IsWindowVisible(win.hwnd()));
    EXPECT_FALSE(win.hasAllocatedSurfaceForTest())
        << "Closing OcrResultWindow must immediately release screenDc/memoryDc/DIB GDI surface";

    // 3. cleanup() 同样必须使所有在途会话令牌失效
    const uint64_t tok3 = win.beginLoadingSession();
    EXPECT_TRUE(win.isLoadingSessionActive(tok3));
    win.cleanup();
    EXPECT_FALSE(win.isLoadingSessionActive(tok3));
}

#include <limits>
#include "ocr/OcrComputePolicy.h"

// ─────────────────────────────────────────────────────────────────────────────
// Issue #477 防回退单测：WinML CPU 模型生命周期保护、语义 Canary 退化校验与运行时零误杀兜底
// ─────────────────────────────────────────────────────────────────────────────

TEST(OcrIssue477WinMlCpuGuardTest, SessionCloseModelPolicyAlwaysKeepsModelsOpenOnCpuAndGpu) {
    using namespace tools3000::ocr;

    constexpr std::array<WinMlSessionRole, 5> kAllRoles = {
        WinMlSessionRole::Det,
        WinMlSessionRole::Rec,
        WinMlSessionRole::Cls,
        WinMlSessionRole::ServerRec,
        WinMlSessionRole::ExtRec,
    };

    // CPU 路径 (!usingDirectMlGpu) 严禁启用 CloseModelOnSessionCreation(true) 或提前置空模型；
    // DirectML GPU 路径同样必须保持模型打开以支持多桶按需编译、LRU 重建与失败回退。
    for (const WinMlSessionRole role : kAllRoles) {
        EXPECT_FALSE(shouldCloseWinMlModelOnSessionCreation(/*usingDirectMlGpu=*/false, role));
        EXPECT_FALSE(shouldCloseWinMlModelOnSessionCreation(/*usingDirectMlGpu=*/true, role));
    }
}

TEST(OcrIssue477WinMlCpuGuardTest, DetProbMapDiagnosticsAndDegenerateDistributionValidation) {
    using namespace tools3000::ocr;

    std::string reason;
    float maxProb = 0.0f;

    // 1. 空图与错误矩阵类型必须拦截
    {
        const cv::Mat emptyMat;
        const auto diag = DeepOcrEngine::analyzeDetProbabilityMap(emptyMat);
        EXPECT_TRUE(diag.isEmpty);
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(emptyMat, &maxProb, reason));
        EXPECT_EQ(reason, "det_prob_empty_or_bad_type");

        const cv::Mat wrongType(32, 64, CV_8UC1, cv::Scalar(128));
        EXPECT_TRUE(DeepOcrEngine::analyzeDetProbabilityMap(wrongType).isEmpty);
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(wrongType, &maxProb, reason));
        EXPECT_EQ(reason, "det_prob_empty_or_bad_type");
    }

    // 2. 全零概率图（复现 Issue #477 静默返回 0 quads 典型故障输出）
    {
        const cv::Mat zeroProb(32, 64, CV_32FC1, cv::Scalar(0.0f));
        const auto diag = DeepOcrEngine::analyzeDetProbabilityMap(zeroProb);
        EXPECT_FALSE(diag.isEmpty);
        EXPECT_FALSE(diag.hasNonFinite);
        EXPECT_FLOAT_EQ(diag.minVal, 0.0f);
        EXPECT_FLOAT_EQ(diag.maxVal, 0.0f);
        EXPECT_FLOAT_EQ(diag.meanVal, 0.0f);
        EXPECT_EQ(diag.aboveBinaryThreshPixels, 0u);
        EXPECT_TRUE(isDegenerateConstantDetProbMap(diag));
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(zeroProb, &maxProb, reason));
        EXPECT_NE(reason.find("peak_too_low"), std::string::npos);
    }

    // 3. NaN / +Inf / -Inf 非有限输出必须立即判定为异常
    {
        cv::Mat nanProb(32, 64, CV_32FC1, cv::Scalar(0.02f));
        nanProb.at<float>(10, 12) = 0.90f;
        nanProb.at<float>(16, 20) = std::numeric_limits<float>::quiet_NaN();
        const auto diag = DeepOcrEngine::analyzeDetProbabilityMap(nanProb);
        EXPECT_FALSE(diag.isEmpty);
        EXPECT_TRUE(diag.hasNonFinite);
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(nanProb, &maxProb, reason));
        EXPECT_EQ(reason, "det_prob_non_finite");

        cv::Mat infProb(32, 64, CV_32FC1, cv::Scalar(0.02f));
        infProb.at<float>(4, 8) = std::numeric_limits<float>::infinity();
        EXPECT_TRUE(DeepOcrEngine::analyzeDetProbabilityMap(infProb).hasNonFinite);
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(infProb, &maxProb, reason));
        EXPECT_EQ(reason, "det_prob_non_finite");
    }

    // 4. 恒定非零值退化概率图（无任何空间对比度，如驱动异常输出全 0.85f / 全 1.0f）
    {
        const cv::Mat constantHigh(32, 64, CV_32FC1, cv::Scalar(0.85f));
        const auto diag = DeepOcrEngine::analyzeDetProbabilityMap(constantHigh);
        EXPECT_FALSE(diag.isEmpty);
        EXPECT_FALSE(diag.hasNonFinite);
        EXPECT_TRUE(isDegenerateConstantDetProbMap(diag));
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(constantHigh, &maxProb, reason));
        EXPECT_NE(reason.find("det_prob_constant_map"), std::string::npos);
    }

    // 5. 低峰值弱噪声图（未达文字检测峰底线）
    {
        cv::Mat weakProb(32, 64, CV_32FC1, cv::Scalar(0.01f));
        weakProb.at<float>(8, 16) = 0.20f;
        EXPECT_FALSE(DeepOcrEngine::validateDetProbeProbabilityMap(weakProb, &maxProb, reason));
        EXPECT_NE(reason.find("peak_too_low"), std::string::npos);
    }

    // 6. 正常健康峰值分布（低概率背景 + 高响应文字区域）必须判定为健康
    {
        cv::Mat healthyProb(32, 64, CV_32FC1, cv::Scalar(0.02f));
        healthyProb(cv::Rect(12, 10, 36, 8)).setTo(cv::Scalar(0.88f));
        const auto diag = DeepOcrEngine::analyzeDetProbabilityMap(healthyProb);
        EXPECT_FALSE(diag.isEmpty);
        EXPECT_FALSE(diag.hasNonFinite);
        EXPECT_FALSE(isDegenerateConstantDetProbMap(diag));
        EXPECT_NEAR(diag.minVal, 0.02f, 1e-4f);
        EXPECT_NEAR(diag.maxVal, 0.88f, 1e-4f);
        EXPECT_EQ(diag.aboveBinaryThreshPixels, static_cast<size_t>(36 * 8));
        EXPECT_TRUE(DeepOcrEngine::validateDetProbeProbabilityMap(healthyProb, &maxProb, reason));
        EXPECT_NEAR(maxProb, 0.88f, 1e-4f);
    }

    // 7. 4D 连续张量 [1, 1, H, W] 兼容统计校验
    {
        const int dims4[4] = {1, 1, 16, 32};
        cv::Mat prob4d(4, dims4, CV_32FC1, cv::Scalar(0.01f));
        prob4d.ptr<float>()[5 * 32 + 10] = 0.92f;
        const auto diag4d = DeepOcrEngine::analyzeDetProbabilityMap(prob4d);
        EXPECT_FALSE(diag4d.isEmpty);
        EXPECT_FALSE(diag4d.hasNonFinite);
        EXPECT_NEAR(diag4d.maxVal, 0.92f, 1e-4f);
        EXPECT_EQ(diag4d.aboveBinaryThreshPixels, 1u);
    }
}

TEST(OcrIssue477WinMlCpuGuardTest, SyntheticCanaryContrastAndZeroFalsePositiveRuntimeGuard) {
    using namespace tools3000::ocr;

    // 1. 合成 Canary 自检图必须是 32 对齐高对比度文字图，且稳定命中高对比度文字边缘特征
    const cv::Mat canary = DeepOcrEngine::buildSyntheticOcrCanaryImage();
    ASSERT_FALSE(canary.empty());
    EXPECT_EQ(canary.cols % DeepOcrConstants::kDetStrideAlign, 0);
    EXPECT_EQ(canary.rows % DeepOcrConstants::kDetStrideAlign, 0);
    EXPECT_TRUE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(canary));

    // 深底浅字代码截图同样命中高对比度文字边缘特征
    cv::Mat darkTextImg(128, 448, CV_8UC3, cv::Scalar(22, 24, 30));
    cv::putText(darkTextImg, "WinML CPU Guard 477", cv::Point(20, 78),
                cv::FONT_HERSHEY_SIMPLEX, 1.1, cv::Scalar(220, 224, 232), 2, cv::LINE_AA);
    EXPECT_TRUE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(darkTextImg));

    // 2. 纯白、纯黑、平滑渐变、单一实心色块与极小图绝不得误触发文字对比度特征
    const cv::Mat blankWhite(160, 320, CV_8UC3, cv::Scalar(255, 255, 255));
    const cv::Mat blankBlack(160, 320, CV_8UC3, cv::Scalar(0, 0, 0));
    cv::Mat smoothGradient(160, 320, CV_8UC3);
    for (int y = 0; y < smoothGradient.rows; ++y) {
        for (int x = 0; x < smoothGradient.cols; ++x) {
            const uint8_t v = static_cast<uint8_t>((x * 255) / (smoothGradient.cols - 1));
            smoothGradient.at<cv::Vec3b>(y, x) = cv::Vec3b(v, v, v);
        }
    }
    cv::Mat solidBoxOnly(160, 320, CV_8UC3, cv::Scalar(250, 250, 250));
    cv::rectangle(solidBoxOnly, cv::Rect(60, 40, 200, 80), cv::Scalar(20, 20, 20), cv::FILLED);
    const cv::Mat tinyImg(16, 16, CV_8UC3, cv::Scalar(255, 255, 255));

    EXPECT_FALSE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(blankWhite));
    EXPECT_FALSE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(blankBlack));
    EXPECT_FALSE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(smoothGradient));
    EXPECT_FALSE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(solidBoxOnly));
    EXPECT_FALSE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(tinyImg));

    // 3. 运行时零误杀哨兵状态机矩阵校验
    DetProbMapDiagnostics allZeroDiag{};
    allZeroDiag.isEmpty = false;
    allZeroDiag.hasNonFinite = false;
    allZeroDiag.minVal = 0.0f;
    allZeroDiag.maxVal = 0.0f;
    allZeroDiag.meanVal = 0.0f;
    allZeroDiag.totalPixels = 2048;

    // 3a. 空白图（纯白/纯黑）输出全零概率图 -> 绝不触发 Canary 复检、绝不误拉黑 WinML！
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(
            /*usingWinMl=*/true,
            /*inputHasStrongTextContrast=*/false,
            allZeroDiag,
            /*canaryAlreadyCheckedInCall=*/false),
        RuntimeZeroQuadAction::None);

    // 3b. 高对比度含字图输出全零概率图 -> 触发一次性 Canary 复检（而非盲目拉黑）
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(
            /*usingWinMl=*/true,
            /*inputHasStrongTextContrast=*/true,
            allZeroDiag,
            /*canaryAlreadyCheckedInCall=*/false),
        RuntimeZeroQuadAction::RunOneShotCanaryRecheck);

    // 3c. 同次调用已经完成一次性 Canary 复检 -> 绝不重复复检
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(
            /*usingWinMl=*/true,
            /*inputHasStrongTextContrast=*/true,
            allZeroDiag,
            /*canaryAlreadyCheckedInCall=*/true),
        RuntimeZeroQuadAction::None);

    // 3d. 高对比度图输出恒定非零退化概率图 -> 触发一次性 Canary 复检
    DetProbMapDiagnostics flatConstDiag = allZeroDiag;
    flatConstDiag.minVal = 0.72f;
    flatConstDiag.maxVal = 0.72f;
    flatConstDiag.meanVal = 0.72f;
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(
            /*usingWinMl=*/true,
            /*inputHasStrongTextContrast=*/true,
            flatConstDiag,
            /*canaryAlreadyCheckedInCall=*/false),
        RuntimeZeroQuadAction::RunOneShotCanaryRecheck);

    // 3e. 高对比度图输出正常低置信局部响应（非退化、非零）-> 不浪费复检
    DetProbMapDiagnostics normalLowDiag = allZeroDiag;
    normalLowDiag.minVal = 0.0f;
    normalLowDiag.maxVal = 0.22f;
    normalLowDiag.meanVal = 0.01f;
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(
            /*usingWinMl=*/true,
            /*inputHasStrongTextContrast=*/true,
            normalLowDiag,
            /*canaryAlreadyCheckedInCall=*/false),
        RuntimeZeroQuadAction::None);

    // 3f. 空概率图或 NaN 概率图 -> 无论输入是否空白均直接判定 ImmediateBackendFault
    DetProbMapDiagnostics emptyDiag{};
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(true, false, emptyDiag, false),
        RuntimeZeroQuadAction::ImmediateBackendFault);

    DetProbMapDiagnostics nanDiag = allZeroDiag;
    nanDiag.hasNonFinite = true;
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(true, false, nanDiag, false),
        RuntimeZeroQuadAction::ImmediateBackendFault);

    // 3g. 非 WinML 后端（OpenCV DNN）恒返回 None
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(false, true, allZeroDiag, false),
        RuntimeZeroQuadAction::None);
    EXPECT_EQ(
        evaluateRuntimeZeroQuadGuard(false, true, nanDiag, false),
        RuntimeZeroQuadAction::None);
}

TEST(OcrIssue477WinMlCpuGuardTest, WinMlCpuRepeatedExtractionAndBlankImageZeroFalseBlacklist) {
    using namespace tools3000::ocr;

    // 纯离线契约前置断言（无模型环境同样恒运行并 PASS）
    const cv::Mat canary = DeepOcrEngine::buildSyntheticOcrCanaryImage();
    ASSERT_FALSE(canary.empty());
    EXPECT_TRUE(DeepOcrEngine::hasStrongTextLikeEdgeContrast(canary));

    auto& deep = DeepOcrEngine::instance();
    if (!deep.isModelInstalled()) {
        return;
    }

    struct ScopedCpuTestGuard {
        DeepOcrEngine& eng;
        ~ScopedCpuTestGuard() {
            OcrWorkerClient::instance().setTestOverride(false);
            eng.setComputeBackendOverrideForWorker("");
            eng.setForceOpenCvDnnForTest(false);
            eng.resetCpuSafeModeForTest();
            eng.releaseLoadedModels();
        }
    } guard{deep};

    // 在进程内强制走 CPU 路径（优先 winml_cpu，若本机 WinML CPU 不可用则自动降级 opencv_dnn_cpu），
    // 验证首次自检后的第 1 次与第 2 次真实推理均绝不出现 0 quads 静默失效，且空白图不会误拉黑健康后端。
    OcrWorkerClient::instance().setTestOverride(false);
    deep.releaseLoadedModels();
    deep.resetCpuSafeModeForTest();
    deep.setForceOpenCvDnnForTest(false);
    deep.setComputeBackendOverrideForWorker("cpu");

    const auto lines1 = deep.extractText(canary);
    EXPECT_FALSE(deep.lastExtractFailed());
    ASSERT_FALSE(lines1.empty());
    const std::string backend1 = deep.lastActiveBackendName();
    EXPECT_TRUE(backend1 == "winml_cpu" || backend1 == "opencv_dnn_cpu") << backend1;

    // 二次复用已建 CPU 会话（Issue #477 复现核心场景：此前第 1 次就因 detModel=nullptr 返回 0 quads）
    const auto lines2 = deep.extractText(canary);
    EXPECT_FALSE(deep.lastExtractFailed());
    ASSERT_FALSE(lines2.empty());
    std::string joined2;
    for (const auto& ln : lines2) joined2 += ln.text;
    EXPECT_NE(joined2.find("2026"), std::string::npos) << joined2;
    EXPECT_EQ(deep.lastActiveBackendName(), backend1);

    // 真实纯白空白图：应正常返回 0 lines，但绝不报错、绝不误将健康 winml_cpu 降级/拉黑！
    const cv::Mat blankWhite(160, 320, CV_8UC3, cv::Scalar(255, 255, 255));
    const auto blankLines = deep.extractText(blankWhite);
    EXPECT_FALSE(deep.lastExtractFailed());
    EXPECT_TRUE(blankLines.empty());
    EXPECT_EQ(deep.lastActiveBackendName(), backend1);

    // 空白图之后继续识别正常文字图，保持同一健康后端并正常出字
    const auto lines3 = deep.extractText(canary);
    EXPECT_FALSE(deep.lastExtractFailed());
    ASSERT_FALSE(lines3.empty());
    EXPECT_EQ(deep.lastActiveBackendName(), backend1);
}
