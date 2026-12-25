// ─────────────────────────────────────────────────────────────────────────────
// test_markup_sidecar_v1722.inc — Issue #464 矢量 Sidecar 持久层与非模态外扩画布单测
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/MarkupSidecarStore.h"
#include "capture/ModelessCanvasExpandHelper.h"
#include <opencv2/imgcodecs.hpp>

namespace {

struct ScopedSidecarTestDir {
    std::filesystem::path dir;

    explicit ScopedSidecarTestDir(const std::wstring& suffix) {
        const auto uniq = std::to_wstring(GetCurrentProcessId()) + L"_" +
                          std::to_wstring(GetTickCount64()) + L"_" + suffix;
        dir = std::filesystem::temp_directory_path() / (L"t3k_sidecar_test_" + uniq);
        std::error_code ec;
        std::filesystem::remove_all(dir, ec);
        std::filesystem::create_directories(dir, ec);
        tools3000::capture::MarkupSidecarStore::setStorageDirectoryForTesting(dir);
    }

    ~ScopedSidecarTestDir() {
        tools3000::capture::MarkupSidecarStore::resetTestingOverrides();
        std::error_code ec;
        std::filesystem::remove_all(dir, ec);
    }
};

cv::Mat makeTestGradientBgr(int w, int h, uint8_t seed = 0) {
    cv::Mat img(h, w, CV_8UC3);
    for (int y = 0; y < h; ++y) {
        auto* row = img.ptr<cv::Vec3b>(y);
        for (int x = 0; x < w; ++x) {
            row[x] = cv::Vec3b(
                static_cast<uint8_t>((x * 3 + seed) & 0xFF),
                static_cast<uint8_t>((y * 5 + seed * 2) & 0xFF),
                static_cast<uint8_t>(((x + y) * 7 + seed * 3) & 0xFF));
        }
    }
    return img;
}

}  // namespace

TEST(MarkupSidecarV1722Test, PixelSha256ConsistentAcrossPngCompressionAndTransparentNormalization) {
    using namespace tools3000::capture;

    EXPECT_TRUE(MarkupSidecarStore::computeImagePixelHashHex(cv::Mat{}).empty());

    const cv::Mat bgr = makeTestGradientBgr(96, 64, 17);
    const std::string hashBgr = MarkupSidecarStore::computeImagePixelHashHex(bgr);
    ASSERT_EQ(hashBgr.size(), 64u);

    // 3 通道 BGR 与全不透明 4 通道 BGRA 必须产出完全一致的标准化像素签名
    cv::Mat bgraOpaque;
    cv::cvtColor(bgr, bgraOpaque, cv::COLOR_BGR2BGRA);
    EXPECT_EQ(MarkupSidecarStore::computeImagePixelHashHex(bgraOpaque), hashBgr);

    // 不同 PNG 压缩级别（模拟 OpenCV level=1 vs WIC / level=9 字节流完全不同）解码后哈希必须 100% 一致
    std::vector<uint8_t> pngFast, pngMax;
    ASSERT_TRUE(cv::imencode(".png", bgr, pngFast, {cv::IMWRITE_PNG_COMPRESSION, 0}));
    ASSERT_TRUE(cv::imencode(".png", bgr, pngMax, {cv::IMWRITE_PNG_COMPRESSION, 9}));
    ASSERT_NE(pngFast, pngMax);

    const cv::Mat decFast = cv::imdecode(pngFast, cv::IMREAD_UNCHANGED);
    const cv::Mat decMax = cv::imdecode(pngMax, cv::IMREAD_UNCHANGED);
    EXPECT_EQ(MarkupSidecarStore::computeImagePixelHashHex(decFast), hashBgr);
    EXPECT_EQ(MarkupSidecarStore::computeImagePixelHashHex(decMax), hashBgr);

    // 全透明像素 (alpha == 0) 下隐藏的不同 RGB 垃圾值必须规范化归零，保证哈希一致
    cv::Mat transparentA = bgraOpaque.clone();
    cv::Mat transparentB = bgraOpaque.clone();
    transparentA.at<cv::Vec4b>(0, 0) = cv::Vec4b(12, 34, 56, 0);
    transparentB.at<cv::Vec4b>(0, 0) = cv::Vec4b(200, 150, 99, 0);
    EXPECT_EQ(
        MarkupSidecarStore::computeImagePixelHashHex(transparentA),
        MarkupSidecarStore::computeImagePixelHashHex(transparentB));

    // 修改任意 1 个不透明像素立刻改变哈希
    cv::Mat mutated = bgr.clone();
    mutated.at<cv::Vec3b>(10, 10)[0] ^= 0x01;
    EXPECT_NE(MarkupSidecarStore::computeImagePixelHashHex(mutated), hashBgr);
}

TEST(MarkupSidecarV1722Test, JsonRoundTripPreservesAllCoreMarkupElementFields) {
    using namespace tools3000::capture;

    std::vector<MarkupElement> src;

    {
        MarkupElement rect{};
        rect.id = 101;
        rect.tool = MarkupTool::Rectangle;
        rect.color = MarkupColor{244, 63, 94, 220};
        rect.thickness = 4.5f;
        rect.lineStyle = LineStyle::Dashed;
        rect.fill = true;
        rect.cornerRadius = 12.0f;
        rect.startPt = {10, 20};
        rect.endPt = {210, 140};
        rect.rotationDeg = 15.5f;
        rect.textOutline = true;
        rect.textOutlineColor = MarkupColor{15, 23, 42, 255};
        rect.outlineThickness = 3.0f;
        rect.hasCustomOutline = true;
        rect.dpiScale = 1.5f;
        rect.isActive = true;
        rect.isEditing = true;
        src.push_back(rect);
    }
    {
        MarkupElement arrow{};
        arrow.id = 102;
        arrow.tool = MarkupTool::Arrow;
        arrow.color = MarkupColor::Blue();
        arrow.thickness = 5.0f;
        arrow.arrowStyle = ArrowStyle::HollowTapered;
        arrow.isMultiPoint = true;
        arrow.smoothCurve = true;
        arrow.hasCustomCaps = true;
        arrow.startCap = LineCapStyle::SolidCircle;
        arrow.endCap = LineCapStyle::StealthArrow;
        arrow.startPt = {20, 30};
        arrow.endPt = {180, 90};
        arrow.penPoints = {{20, 30}, {90, 45}, {180, 90}};
        src.push_back(arrow);
    }
    {
        MarkupElement text{};
        text.id = 103;
        text.tool = MarkupTool::Text;
        text.text = "Hello Sidecar UTF-8 标注测试";
        text.fontSize = 26.0f;
        text.fontFamily = "Noto Sans SC";
        text.fontBold = true;
        text.fontItalic = true;
        text.fontUnderline = true;
        text.textAlign = TextAlign::Center;
        text.textMaxWidth = 320.0f;
        text.hasCustomTextWidth = true;
        text.customTextBoxHeight = 96.0f;
        text.textRenderSize = {260, 72};
        text.textOutline = true;
        text.textOutlineColor = MarkupColor::Black();
        text.textBoxBorder = true;
        text.textBoxBorderColor = MarkupColor::Green();
        text.textBoxBorderWidth = 2.5f;
        text.textBoxBorderStyle = LineStyle::Dotted;
        text.textBoxCornerRadius = 8.0f;
        text.textBoxFill = true;
        text.textBoxFillColor = MarkupColor{254, 243, 199, 255};
        text.textShadow = true;
        text.isCurvedText = true;
        text.curvedTextShowPath = true;
        text.curvedTextShowEndDots = false;
        text.curvedTextPathStyle = LineStyle::DashDot;
        text.penPoints = {{10, 80}, {70, 20}, {160, 20}, {220, 80}};
        text.textCaret = 7;
        src.push_back(text);
    }
    {
        MarkupElement num{};
        num.id = 104;
        num.tool = MarkupTool::Number;
        num.numberValue = 5;
        num.dpiScale = 2.0f;
        num.numberSizeScale = 1.25f;
        num.numberShape = NumberBadgeShape::RoundedSquare;
        num.numberFormat = NumberFormat::UpperAlpha;
        num.hideNumberLabel = true;
        num.hasLeaderArrow = true;
        num.startPt = {40, 50};
        num.endPt = {110, 120};
        src.push_back(num);
    }
    {
        MarkupElement mag{};
        mag.id = 105;
        mag.tool = MarkupTool::Magnifier;
        mag.magnifierScale = 3.0f;
        mag.magnifierRadius = 72;
        mag.magnifierRadiusY = 48;
        mag.magnifierCalloutStyle = MagnifierCalloutStyle::ElbowLeader;
        mag.startPt = {60, 60};
        mag.endPt = {180, 140};
        src.push_back(mag);
    }
    {
        MarkupElement mosaic{};
        mosaic.id = 106;
        mosaic.tool = MarkupTool::Mosaic;
        mosaic.mosaicBlockSize = 18;
        mosaic.isFreehandMask = true;
        mosaic.thickness = 24.0f;
        mosaic.penPoints = {{15, 15}, {35, 35}, {65, 40}};
        src.push_back(mosaic);
    }
    {
        MarkupElement spot{};
        spot.id = 107;
        spot.tool = MarkupTool::Spotlight;
        spot.spotlightDimAlpha = 0.65f;
        spot.spotlightEllipse = false;
        spot.spotlightShowBorder = true;
        spot.cornerRadius = 10.0f;
        spot.startPt = {30, 30};
        spot.endPt = {160, 130};
        src.push_back(spot);
    }
    {
        MarkupElement hl{};
        hl.id = 108;
        hl.tool = MarkupTool::Highlight;
        hl.textSpans = {{10, 12, 80, 18}, {10, 34, 64, 18}};
        src.push_back(hl);
    }
    {
        MarkupElement wm{};
        wm.id = 109;
        wm.tool = MarkupTool::Watermark;
        wm.watermarkText = "CONFIDENTIAL";
        wm.watermarkOpacity = 0.28f;
        wm.watermarkAngle = -45.0f;
        wm.watermarkSpacing = 140;
        src.push_back(wm);
    }
    {
        MarkupElement rep{};
        rep.id = 110;
        rep.tool = MarkupTool::TextReplace;
        rep.replaceOriginalText = "Old";
        rep.text = "New";
        rep.replaceSourceRect = {12, 24, 48, 20};
        rep.replaceCharBoxes = {{12, 24, 16, 20}, {28, 24, 16, 20}};
        rep.replaceFontClass = 1;
        rep.replaceFontWeight = 600;
        rep.replaceOffsetX = 1.5f;
        rep.replaceOffsetY = -0.5f;
        rep.replaceBgMode = 2;
        rep.replaceStyleInitialized = true;
        rep.replaceReflowRight = true;
        rep.replaceRightTailRect = {64, 24, 40, 20};
        src.push_back(rep);
    }

    const nlohmann::json j = MarkupSidecarStore::serializeElementsToJson(src, 640, 480);
    EXPECT_EQ(j.value("version", 0), MarkupSidecarStore::kSidecarSchemaVersion);
    EXPECT_EQ(j.value("baseWidth", 0), 640);
    EXPECT_EQ(j.value("baseHeight", 0), 480);

    std::vector<MarkupElement> restored;
    int bw = 0, bh = 0;
    ASSERT_TRUE(MarkupSidecarStore::deserializeElementsFromJson(j, restored, &bw, &bh));
    EXPECT_EQ(bw, 640);
    EXPECT_EQ(bh, 480);
    ASSERT_EQ(restored.size(), src.size());

    // 校验关键字段完全无损且临时选中/编辑态已剥离
    EXPECT_FALSE(restored[0].isActive);
    EXPECT_FALSE(restored[0].isEditing);
    EXPECT_EQ(restored[0].color, src[0].color);
    EXPECT_FLOAT_EQ(restored[0].rotationDeg, 15.5f);
    EXPECT_EQ(restored[0].lineStyle, LineStyle::Dashed);
    EXPECT_EQ(restored[1].arrowStyle, ArrowStyle::HollowTapered);
    EXPECT_EQ(restored[1].startCap, LineCapStyle::SolidCircle);
    EXPECT_EQ(restored[1].penPoints.size(), 3u);
    EXPECT_EQ(restored[2].text, src[2].text);
    EXPECT_EQ(restored[2].fontFamily, "Noto Sans SC");
    EXPECT_TRUE(restored[2].isCurvedText);
    EXPECT_EQ(restored[2].textCaret, 0u);
    EXPECT_EQ(restored[3].numberFormat, NumberFormat::UpperAlpha);
    EXPECT_TRUE(restored[3].hasLeaderArrow);
    EXPECT_EQ(restored[4].magnifierRadiusY, 48);
    EXPECT_EQ(restored[4].magnifierCalloutStyle, MagnifierCalloutStyle::ElbowLeader);
    EXPECT_TRUE(restored[5].isFreehandMask);
    EXPECT_EQ(restored[6].spotlightShowBorder, true);
    EXPECT_EQ(restored[7].textSpans.size(), 2u);
    EXPECT_EQ(restored[8].watermarkText, "CONFIDENTIAL");
    EXPECT_EQ(restored[9].replaceCharBoxes.size(), 2u);
    EXPECT_EQ(restored[9].replaceRightTailRect, cv::Rect(64, 24, 40, 20));

    // 版本不兼容或结构损坏必须安全失败
    nlohmann::json badVer = j;
    badVer["version"] = 999;
    std::vector<MarkupElement> dummy;
    EXPECT_FALSE(MarkupSidecarStore::deserializeElementsFromJson(badVer, dummy));
}

TEST(MarkupSidecarV1722Test, SaveLoadHitMissAndUnicodeFileAssociation) {
    using namespace tools3000::capture;

    ScopedSidecarTestDir scope(L"hit_miss_中文目录");
    const cv::Mat cleanBase = makeTestGradientBgr(120, 80, 5);

    MarkupEngine engine;
    engine.setBaseImage(cleanBase);
    engine.drawRectangle({10, 10}, {90, 60}, MarkupColor::Red(), 3.0f);
    engine.drawArrow({20, 20}, {100, 70}, MarkupColor::Blue(), 4.0f);
    const cv::Mat rendered = engine.getCompositeImage(false, false);
    const auto elems = engine.exportElements();

    EXPECT_FALSE(MarkupSidecarStore::hasSidecarForMat(rendered));
    ASSERT_TRUE(MarkupSidecarStore::saveSidecar(rendered, cleanBase, elems));
    EXPECT_TRUE(MarkupSidecarStore::hasSidecarForMat(rendered));

    // 模拟剪贴板以最高压缩级别写出到含中文路径的 PNG 文件
    const auto clipPngPath = scope.dir / L"剪贴板图片_测试.png";
    std::vector<uint8_t> clipPngBytes;
    ASSERT_TRUE(cv::imencode(".png", rendered, clipPngBytes, {cv::IMWRITE_PNG_COMPRESSION, 9}));
    {
        std::ofstream ofs(clipPngPath, std::ios::binary | std::ios::trunc);
        ASSERT_TRUE(ofs.good());
        ofs.write(reinterpret_cast<const char*>(clipPngBytes.data()),
                  static_cast<std::streamsize>(clipPngBytes.size()));
    }

    EXPECT_TRUE(MarkupSidecarStore::hasSidecarForImageFile(clipPngPath));

    cv::Mat loadedBase;
    std::vector<MarkupElement> loadedElems;
    ASSERT_TRUE(MarkupSidecarStore::loadSidecarForImageFile(clipPngPath, loadedBase, loadedElems));
    EXPECT_EQ(loadedBase.cols, cleanBase.cols);
    EXPECT_EQ(loadedBase.rows, cleanBase.rows);
    EXPECT_EQ(MarkupSidecarStore::computeImagePixelHashHex(loadedBase),
              MarkupSidecarStore::computeImagePixelHashHex(cleanBase));
    ASSERT_EQ(loadedElems.size(), elems.size());
    EXPECT_EQ(loadedElems[0].tool, MarkupTool::Rectangle);
    EXPECT_EQ(loadedElems[1].tool, MarkupTool::Arrow);

    // 未关联的新图应稳定返回未命中
    const cv::Mat unrelated = makeTestGradientBgr(120, 80, 99);
    EXPECT_FALSE(MarkupSidecarStore::hasSidecarForMat(unrelated));
    cv::Mat dummyBase;
    std::vector<MarkupElement> dummyElems;
    EXPECT_FALSE(MarkupSidecarStore::loadSidecarForMat(unrelated, dummyBase, dummyElems));
}

TEST(MarkupSidecarV1722Test, BoundedLruEvictsOldestEntriesAndRespectsTouch) {
    using namespace tools3000::capture;

    ScopedSidecarTestDir scope(L"lru");
    MarkupSidecarStore::setRetentionLimitsForTesting(/*maxEntries=*/3, 120ULL * 1024ULL * 1024ULL);

    auto makeSample = [](uint8_t seed, cv::Mat& outBase, cv::Mat& outRendered, std::vector<MarkupElement>& outElems) {
        outBase = makeTestGradientBgr(64, 48, seed);
        MarkupEngine eng;
        eng.setBaseImage(outBase);
        eng.drawRectangle({4, 4}, {40, 32}, MarkupColor::Red(), 2.0f);
        outRendered = eng.getCompositeImage(false, false);
        outElems = eng.exportElements();
    };

    std::vector<cv::Mat> renderedList(4);
    for (int i = 0; i < 3; ++i) {
        cv::Mat base;
        std::vector<MarkupElement> elems;
        makeSample(static_cast<uint8_t>(10 + i * 20), base, renderedList[i], elems);
        ASSERT_TRUE(MarkupSidecarStore::saveSidecar(renderedList[i], base, elems));
        Sleep(25);
    }

    // 命中读取第 0 份，刷新其 LRU 热度，使第 1 份成为最久未访问条目
    {
        cv::Mat baseOut;
        std::vector<MarkupElement> elemsOut;
        Sleep(25);
        ASSERT_TRUE(MarkupSidecarStore::loadSidecarForMat(renderedList[0], baseOut, elemsOut));
    }

    // 再写入第 3 份，应自动淘汰最旧未访问的第 1 份，并保留 0 / 2 / 3
    {
        Sleep(25);
        cv::Mat base3;
        std::vector<MarkupElement> elems3;
        makeSample(110, base3, renderedList[3], elems3);
        ASSERT_TRUE(MarkupSidecarStore::saveSidecar(renderedList[3], base3, elems3));
    }

    EXPECT_TRUE(MarkupSidecarStore::hasSidecarForMat(renderedList[0]));
    EXPECT_FALSE(MarkupSidecarStore::hasSidecarForMat(renderedList[1]));
    EXPECT_TRUE(MarkupSidecarStore::hasSidecarForMat(renderedList[2]));
    EXPECT_TRUE(MarkupSidecarStore::hasSidecarForMat(renderedList[3]));

    size_t jsonCount = 0;
    size_t pngCount = 0;
    for (const auto& entry : std::filesystem::directory_iterator(scope.dir)) {
        const auto name = entry.path().filename().wstring();
        if (name.ends_with(L".t3kmark.json")) ++jsonCount;
        if (name.ends_with(L".base.png")) ++pngCount;
    }
    EXPECT_EQ(jsonCount, 3u);
    EXPECT_EQ(pngCount, 3u);
}

TEST(MarkupSidecarV1722Test, ModelessCanvasExpandGeometryAndTransparentAlphaComposition) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::modeless_canvas_expand;

    // 1. 选区外扩几何与工作区夹紧验证
    CaptureState state;
    state.modelessPinEdit = true;
    state.pinEditBaseImage = makeTestGradientBgr(100, 80, 33);
    state.pinEditOrigin = {200, 150};
    state.dragStart = {200, 150};
    state.dragEnd = {300, 230};
    const RECT workClamp{10, 10, 600, 500};

    // 向左上方外扩 40x30（突破原图边界）
    const RECT startRc{200, 150, 300, 230};
    EXPECT_TRUE(adjustModelessSelectionExpandable(state, startRc, HitArea::LT, -40, -30, workClamp));
    EXPECT_EQ(state.dragStart.x, 160);
    EXPECT_EQ(state.dragStart.y, 120);
    EXPECT_EQ(state.dragEnd.x, 300);
    EXPECT_EQ(state.dragEnd.y, 230);

    // 尝试向右下方大幅拖出显示器工作区外，必须被 workClamp 合理夹紧不飞出屏外
    const RECT afterLt{160, 120, 300, 230};
    EXPECT_TRUE(adjustModelessSelectionExpandable(state, afterLt, HitArea::RB, 9999, 9999, workClamp));
    EXPECT_EQ(state.dragEnd.x, workClamp.right);
    EXPECT_EQ(state.dragEnd.y, workClamp.bottom);

    // 2. 外扩时标注坐标自动平移与真透明 BGRA 输出合成验证
    const cv::Rect origRect(200, 150, 100, 80);
    const cv::Rect expandedRect(160, 120, 180, 140);  // 左+40, 上+30, 右+40, 下+30
    state.dragStart = {origRect.x, origRect.y};
    state.dragEnd = {origRect.x + origRect.width, origRect.y + origRect.height};
    ASSERT_TRUE(syncModelessPreviewMarkupBase(state, origRect, /*darkTheme=*/false, true));
    state.markup.drawRectangle({10, 10}, {50, 40}, MarkupColor::Red(), 3.0f);

    // 同步扩画布预览底图：原图内标注应自动平移 (+40, +30) 至 (50,40)-(90,70)
    ASSERT_TRUE(syncModelessPreviewMarkupBase(state, expandedRect, /*darkTheme=*/false));
    const auto shiftedElems = state.markup.exportElements();
    ASSERT_EQ(shiftedElems.size(), 1u);
    EXPECT_EQ(shiftedElems[0].startPt, cv::Point(50, 40));
    EXPECT_EQ(shiftedElems[0].endPt, cv::Point(90, 70));

    // 在纯透明外扩区 (左上留白带 x=4..32, y=4..24) 绘制一枚实心红色矩形标注
    auto* extraRect = state.markup.drawRectangle({4, 4}, {32, 24}, MarkupColor::Red(), 3.0f);
    ASSERT_NE(extraRect, nullptr);
    extraRect->fill = true;

    const auto allElems = state.markup.exportElements();
    cv::Mat outCleanBase, outComposited;
    ASSERT_TRUE(composeExpandedOutput(
        state.pinEditBaseImage, state.pinEditOrigin, expandedRect, allElems, outCleanBase, outComposited));
    ASSERT_EQ(outCleanBase.type(), CV_8UC4);
    ASSERT_EQ(outComposited.type(), CV_8UC4);
    EXPECT_EQ(outComposited.cols, expandedRect.width);
    EXPECT_EQ(outComposited.rows, expandedRect.height);

    // 干净底图外扩区全透明 (alpha == 0)，原图中心全不透明 (alpha == 255)
    EXPECT_EQ(outCleanBase.at<cv::Vec4b>(10, 10)[3], 0);
    EXPECT_EQ(outCleanBase.at<cv::Vec4b>(expandedRect.height - 2, expandedRect.width - 2)[3], 0);
    EXPECT_EQ(outCleanBase.at<cv::Vec4b>(30 + 40, 40 + 50)[3], 255);

    // 合成成品图：空白外扩角保持 alpha == 0；外扩透明区绘制的红框内部清晰不透明且呈珊瑚红！
    EXPECT_EQ(outComposited.at<cv::Vec4b>(expandedRect.height - 2, expandedRect.width - 2)[3], 0);
    const cv::Vec4b drawnPx = outComposited.at<cv::Vec4b>(14, 18);
    EXPECT_GE(drawnPx[3], 240);
    EXPECT_GE(drawnPx[2], 220);  // R channel

    // 3. 外扩透明成品图写回 Sidecar 后再次加载闭环校验
    ScopedSidecarTestDir scope(L"expanded_roundtrip");
    ASSERT_TRUE(MarkupSidecarStore::saveSidecar(outComposited, outCleanBase, allElems));
    cv::Mat reloadBase;
    std::vector<MarkupElement> reloadElems;
    ASSERT_TRUE(MarkupSidecarStore::loadSidecarForMat(outComposited, reloadBase, reloadElems));
    EXPECT_EQ(reloadBase.type(), CV_8UC4);
    EXPECT_EQ(reloadBase.at<cv::Vec4b>(10, 10)[3], 0);
    EXPECT_EQ(reloadElems.size(), 2u);
}
