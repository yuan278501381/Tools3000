// ─────────────────────────────────────────────────────────────────────────────
// test_ocr_homoglyph.inc — Issue #491 原图墨迹基线实证 + ASCII 编码串同形符号纠偏单测
//
// 覆盖范围:
//   1. 白底黑字 380x36 Excel 单元格合成小图（含顶/底 1px 网格边框线）精确复现:
//      "南乐县张果屯乡王落集西F一PYFZ01C24—4" -> "南乐县张果屯乡王落集西F-PYFZ01C24_4"
//      含比例盒水平微偏与邻字笔画侵入抗干扰校验
//   2. 深色主题（黑底浅字 + 底部分隔线）交叉验证 '-' 与 '_' 物理质心精准区分
//   3. 纯数字夹击全角标点纠偏 ("115。362" -> "115.362", "12：30" -> "12:30", "1，024" -> "1,024")
//   4. 零中文误杀矩阵 ("第一1名" / "星期一" / "一一对应" / "A一中文" / "中文一1" /
//      "中文—中文" / "版本一：" / "A--B" / "A——B" 等 100% 原样保留)
//   5. charBoxes 与 UTF-8 码点数 1:1 对齐校验、无原图降级及独立矮框几何实证
//   6. padImageForWindowsOcr 单元格边框防拉伸与 planWindowsOcrScaling 超矮单行放大策略
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/OcrHomoglyphCorrector.h"
#include <opencv2/imgproc.hpp>

namespace {

/// 在合成单元格小图上按指定 charBoxes 绘制高保真模拟字形（用于确定性离线像素实证测试）
void drawSyntheticGlyphLine(
    cv::Mat& canvas,
    const std::vector<std::string>& codepoints,
    const std::vector<cv::Rect>& charBoxes,
    const std::vector<char>& trueGlyphKinds, // 'C'=普通全高字/字母/数字, '-'=中位连字符, '_'=底位下划线
    int glyphTopY,
    int glyphBottomY,
    const cv::Scalar& inkColor) {
    const int midY = (glyphTopY + glyphBottomY) / 2;
    for (size_t i = 0; i < codepoints.size() && i < charBoxes.size() && i < trueGlyphKinds.size(); ++i) {
        const cv::Rect& b = charBoxes[i];
        if (b.width <= 0 || b.height <= 0) continue;
        const int x0 = (std::min)(canvas.cols - 1, (std::max)(0, b.x + 1));
        const int x1 = (std::min)(canvas.cols - 1, (std::max)(x0, b.x + b.width - 2));
        const char kind = trueGlyphKinds[i];
        if (kind == '-') {
            // 细宋体中位连字符：1~2px 高度横杠，位于字高正中
            cv::line(canvas, cv::Point(x0, midY), cv::Point(x1, midY), inkColor, 1, cv::LINE_8);
            if (midY + 1 <= glyphBottomY) {
                cv::line(canvas, cv::Point(x0, midY + 1), cv::Point(x1, midY + 1), inkColor, 1, cv::LINE_8);
            }
        } else if (kind == '_') {
            // 细宋体底位下划线：位于基线处/略低于基线 1px
            const int ulY = (std::min)(canvas.rows - 2, glyphBottomY + 1);
            cv::line(canvas, cv::Point(x0, ulY), cv::Point(x1, ulY), inkColor, 1, cv::LINE_8);
            if (ulY - 1 >= glyphTopY) {
                cv::line(canvas, cv::Point(x0, ulY - 1), cv::Point(x1, ulY - 1), inkColor, 1, cv::LINE_8);
            }
        } else {
            // 标准全高字母/数字/汉字：绘制外框与中横/竖笔画，占据完整 [glyphTopY, glyphBottomY]
            cv::rectangle(
                canvas,
                cv::Point(x0, glyphTopY),
                cv::Point(x1, glyphBottomY),
                inkColor, 1, cv::LINE_8);
            const int cx = (x0 + x1) / 2;
            cv::line(canvas, cv::Point(cx, glyphTopY), cv::Point(cx, glyphBottomY), inkColor, 1, cv::LINE_8);
        }
    }
}

} // namespace

TEST(OcrHomoglyphCorrectorTest, RestoresExcelCodeHyphenAndUnderscoreWithBottomGridLine) {
    using namespace tools3000::ocr;

    // 1. 构造 380x36 白底黑字 Excel 单元格真实尺寸合成图（含外缘边框与紧贴文字底部的贯通表格深灰细线）
    cv::Mat cellImg(36, 380, CV_8UC3, cv::Scalar(255, 255, 255));
    // 顶部 y=0、底部 y=35 1px 单元格边框线 + 文字下方 y=27 贯通深灰分隔线（模拟紧贴单元格底线）
    cv::line(cellImg, cv::Point(0, 0), cv::Point(379, 0), cv::Scalar(168, 172, 178), 1);
    cv::line(cellImg, cv::Point(0, 35), cv::Point(379, 35), cv::Scalar(168, 172, 178), 1);
    cv::line(cellImg, cv::Point(0, 27), cv::Point(379, 27), cv::Scalar(82, 86, 92), 1);

    const std::string rawMisread =
        "\xE5\x8D\x97\xE4\xB9\x90\xE5\x8E\xBF\xE5\xBC\xA0\xE6\x9E\x9C\xE5\xB1\xAF"
        "\xE4\xB9\xA1\xE7\x8E\x8B\xE8\x90\xBD\xE9\x9B\x86\xE8\xA5\xBF"
        "F\xE4\xB8\x80PYFZ01C24\xE2\x80\x94" "4"; // 南乐县张果屯乡王落集西F一PYFZ01C24—4
    const std::string expectedFixed =
        "\xE5\x8D\x97\xE4\xB9\x90\xE5\x8E\xBF\xE5\xBC\xA0\xE6\x9E\x9C\xE5\xB1\xAF"
        "\xE4\xB9\xA1\xE7\x8E\x8B\xE8\x90\xBD\xE9\x9B\x86\xE8\xA5\xBF"
        "F-PYFZ01C24_4";

    const auto cps = OcrEngine::splitUtf8Codepoints(rawMisread);
    ASSERT_EQ(cps.size(), 24u);

    // 构造整行高比例 charBoxes（模拟 WinRT OCR 合词后各字符共享同一行高 y=8, h=18）
    std::vector<cv::Rect> charBoxes;
    charBoxes.reserve(cps.size());
    std::vector<char> glyphKinds(cps.size(), 'C');
    int curX = 12;
    for (size_t i = 0; i < cps.size(); ++i) {
        const int w = (i < 11u) ? 14 : 10; // 前 11 个汉字宽 14px，后续 ASCII 编码字符宽 10px
        charBoxes.emplace_back(curX, 8, w, 18);
        curX += w + 2;
    }
    // 索引 12 为 '一'（原图实际是中位 '-'），索引 22 为 '—'（原图实际是底位 '_'）
    ASSERT_EQ(cps[11], "F");
    ASSERT_EQ(cps[12], "\xE4\xB8\x80");
    ASSERT_EQ(cps[13], "P");
    ASSERT_EQ(cps[21], "4");
    ASSERT_EQ(cps[22], "\xE2\x80\x94");
    ASSERT_EQ(cps[23], "4");
    glyphKinds[12] = '-';
    glyphKinds[22] = '_';

    drawSyntheticGlyphLine(cellImg, cps, charBoxes, glyphKinds, /*glyphTopY=*/10, /*glyphBottomY=*/23,
                           cv::Scalar(20, 22, 26));

    // 直接验证原图物理垂直质心测量器在含 y=27 表格底线干扰下精准输出 yNorm
    float hyphenYNorm = 0.0f;
    float underscoreYNorm = 0.0f;
    ASSERT_TRUE(measureGlyphVerticalCentroidNorm(cellImg, charBoxes[12], 10, 24, hyphenYNorm));
    ASSERT_TRUE(measureGlyphVerticalCentroidNorm(cellImg, charBoxes[22], 10, 24, underscoreYNorm));
    EXPECT_LT(hyphenYNorm, 0.62f);
    EXPECT_GT(underscoreYNorm, 0.85f);

    // (A) 精确对齐 charBoxes 实测
    OcrResult line{};
    line.text = rawMisread;
    line.confidence = 0.95f;
    line.box = cv::Rect(12, 8, curX - 12, 18);
    line.charBoxes = charBoxes;

    const auto stats = correctLineAsciiHomoglyphs(line, cellImg);
    EXPECT_EQ(line.text, expectedFixed);
    EXPECT_EQ(stats.dashToHyphenCount, 1u);
    EXPECT_EQ(stats.dashToUnderscoreCount, 1u);
    EXPECT_EQ(stats.punctNormalizedCount, 0u);
    ASSERT_EQ(line.charBoxes.size(), OcrEngine::countUtf8Codepoints(line.text));
    EXPECT_EQ(line.charBoxes, charBoxes);

    // (B) 抗水平微偏与邻字笔画侵入校验：将 '一' 与 '—' 的 charBox 故意横向偏置 +3px 吃入右邻字符边框
    OcrResult shiftedLine{};
    shiftedLine.text = rawMisread;
    shiftedLine.box = line.box;
    shiftedLine.charBoxes = charBoxes;
    shiftedLine.charBoxes[12].x += 3;
    shiftedLine.charBoxes[22].x += 3;

    const auto shiftedStats = correctLineAsciiHomoglyphs(shiftedLine, cellImg);
    EXPECT_EQ(shiftedLine.text, expectedFixed);
    EXPECT_EQ(shiftedStats.dashToHyphenCount, 1u);
    EXPECT_EQ(shiftedStats.dashToUnderscoreCount, 1u);
    EXPECT_EQ(shiftedLine.charBoxes.size(), OcrEngine::countUtf8Codepoints(shiftedLine.text));
}

TEST(OcrHomoglyphCorrectorTest, DistinguishesHyphenAndUnderscoreOnDarkTheme) {
    using namespace tools3000::ocr;

    // 构造暗色模式（深灰黑底 + 亮白浅字 + 底部贯通分隔线）合成图
    cv::Mat darkImg(40, 320, CV_8UC3, cv::Scalar(24, 26, 32));
    cv::line(darkImg, cv::Point(0, 30), cv::Point(319, 30), cv::Scalar(102, 108, 118), 1);

    // 交叉测试：'一' 对应物理 '-'，'—' 对应物理 '_'；
    // 同时反向测试：'－' (U+FF0D) 对应物理 '_'，'―' (U+2015) 对应物理 '-'，确保完全由物理墨迹纵坐标决定！
    const std::string rawText =
        "ID\xE4\xB8\x80" "A09\xE2\x80\x94" "7 "
        "SN\xEF\xBC\x8D" "01\xE2\x80\x95" "B"; // ID一A09—7 SN－01―B
    const std::string expected = "ID-A09_7 SN_01-B";

    const auto cps = OcrEngine::splitUtf8Codepoints(rawText);
    ASSERT_EQ(cps.size(), 16u);

    std::vector<cv::Rect> charBoxes;
    charBoxes.reserve(cps.size());
    std::vector<char> kinds(cps.size(), 'C');
    int x = 16;
    for (size_t i = 0; i < cps.size(); ++i) {
        const int w = (cps[i] == " ") ? 8 : 12;
        charBoxes.emplace_back(x, 8, w, 20);
        x += w + 3;
    }
    kinds[2] = '-';  // ID[一]A -> '-'
    kinds[6] = '_';  // 09[—]7 -> '_'
    kinds[11] = '_'; // SN[－]01 -> '_' (验证不依赖表面字符形态)
    kinds[14] = '-'; // 01[―]B -> '-'

    // 跳过空格位置不画墨迹
    std::vector<cv::Rect> drawBoxes = charBoxes;
    drawBoxes[8] = cv::Rect(0, 0, 0, 0);
    drawSyntheticGlyphLine(darkImg, cps, drawBoxes, kinds, /*glyphTopY=*/10, /*glyphBottomY=*/24,
                           cv::Scalar(232, 236, 244));

    OcrResult line{};
    line.text = rawText;
    line.box = cv::Rect(16, 8, x - 16, 20);
    line.charBoxes = charBoxes;

    const auto stats = correctLineAsciiHomoglyphs(line, darkImg);
    EXPECT_EQ(line.text, expected);
    EXPECT_EQ(stats.dashToHyphenCount, 2u);
    EXPECT_EQ(stats.dashToUnderscoreCount, 2u);
    EXPECT_EQ(line.charBoxes.size(), OcrEngine::countUtf8Codepoints(line.text));
}

TEST(OcrHomoglyphCorrectorTest, NormalizesDigitFlankedFullwidthPunctuationOnly) {
    using namespace tools3000::ocr;

    auto runCase = [](const std::string& input, const std::string& expected, size_t expectedPunctFixes) {
        OcrResult line{};
        line.text = input;
        line.box = cv::Rect(10, 10, 200, 20);
        line.charBoxes = OcrEngine::buildProportionalCharBoxes(input, line.box);
        const size_t origBoxCount = line.charBoxes.size();

        const auto stats = correctLineAsciiHomoglyphs(line);
        EXPECT_EQ(line.text, expected) << "Input: " << input;
        EXPECT_EQ(stats.punctNormalizedCount, expectedPunctFixes) << "Input: " << input;
        EXPECT_EQ(line.charBoxes.size(), origBoxCount);
        EXPECT_EQ(line.charBoxes.size(), OcrEngine::countUtf8Codepoints(line.text));
    };

    runCase("115\xE3\x80\x82" "362", "115.362", 1u);                       // 115。362 -> 115.362
    runCase("12\xEF\xBC\x9A" "30", "12:30", 1u);                           // 12：30 -> 12:30
    runCase("12\xEF\xBC\x9A" "30\xEF\xBC\x9A" "45", "12:30:45", 2u);       // 12：30：45 -> 12:30:45
    runCase("1\xEF\xBC\x8C" "024\xEF\xBC\x8C" "512", "1,024,512", 2u);     // 1，024，512 -> 1,024,512

    // 混合中英文句：仅纯数字夹击的 。与 ：被纠偏，紧邻汉字的 ，与句末 。100% 保留
    const std::string mixedIn =
        "\xE5\x9D\x90\xE6\xA0\x87" "115\xE3\x80\x82" "362\xEF\xBC\x8C"
        "\xE6\x97\xB6\xE9\x97\xB4" "12\xEF\xBC\x9A" "30\xE3\x80\x82"; // 坐标115。362，时间12：30。
    const std::string mixedOut =
        "\xE5\x9D\x90\xE6\xA0\x87" "115.362\xEF\xBC\x8C"
        "\xE6\x97\xB6\xE9\x97\xB4" "12:30\xE3\x80\x82";               // 坐标115.362，时间12:30。
    runCase(mixedIn, mixedOut, 2u);
}

TEST(OcrHomoglyphCorrectorTest, ZeroChineseFalsePositivesAndFallbackBehavior) {
    using namespace tools3000::ocr;

    // 1. 零中文误杀全矩阵（含空白隔离、连续双横线、中英混排边界）：100% 原样保留
    const std::vector<std::string> mustNotModify = {
        "\xE7\xAC\xAC\xE4\xB8\x80" "1\xE5\x90\x8D",                   // 第一1名
        "\xE6\x98\x9F\xE6\x9C\x9F\xE4\xB8\x80",                       // 星期一
        "\xE4\xB8\x80\xE4\xB8\x80\xE5\xAF\xB9\xE5\xBA\x94",           // 一一对应
        "A\xE4\xB8\x80\xE4\xB8\xAD\xE6\x96\x87",                      // A一中文
        "\xE4\xB8\xAD\xE6\x96\x87\xE4\xB8\x80" "1",                   // 中文一1
        "\xE4\xB8\xAD\xE6\x96\x87\xE2\x80\x94\xE4\xB8\xAD\xE6\x96\x87", // 中文—中文
        "\xE7\x89\x88\xE6\x9C\xAC\xE4\xB8\x80\xEF\xBC\x9A",           // 版本一：
        "2026\xE5\xB9\xB4\xE4\xB8\x80\xE6\x9C\x88",                   // 2026年一月
        "A \xE4\xB8\x80 B",                                           // A 一 B
        "A--B",                                                       // 合法 ASCII 双连字符
        "A\xE2\x80\x94\xE2\x80\x94" "B",                              // A——B 中文双破折号
        "\xE5\x8D\x95\xE4\xBB\xB7\xEF\xBC\x9A" "128\xE5\x85\x83\xE3\x80\x82", // 单价：128元。
        "\xE6\xAD\xA5\xE9\xAA\xA4" "1\xEF\xBC\x9A\xE6\x89\x93\xE5\xBC\x80",   // 步骤1：打开
        "\xE7\xAC\xAC" "1\xE5\x90\x8D\xEF\xBC\x8C\xE5\x85\xB1" "3\xE4\xBA\xBA\xE3\x80\x82", // 第1名，共3人。
        "",
        "\xE4\xB8\x80",
        "A\xE4\xB8\x80",
        "\xE4\xB8\x80" "1",
    };

    for (const auto& sample : mustNotModify) {
        OcrResult line{};
        line.text = sample;
        line.box = cv::Rect(0, 0, 180, 20);
        line.charBoxes = OcrEngine::buildProportionalCharBoxes(sample, line.box);
        const auto stats = correctLineAsciiHomoglyphs(line);
        EXPECT_EQ(line.text, sample) << "Unexpected modification on: " << sample;
        EXPECT_EQ(stats.totalCorrected(), 0u) << "Unexpected stats on: " << sample;
        EXPECT_EQ(line.charBoxes.size(), OcrEngine::countUtf8Codepoints(line.text));
    }

    // 2. 无原图且无独立矮框时：全部水平同形符在 [A-Za-z0-9] 夹击下安全回退为 '-'，charBoxes 为空时不越界
    {
        OcrResult noImgLine{};
        noImgLine.text =
            "SN\xEF\xBC\x8D" "01\xE2\x80\x93" "A\xE3\x83\xBC" "2\xE4\xB8\x80" "B\xE2\x80\x94" "9";
        const auto st = correctLineAsciiHomoglyphs(noImgLine);
        EXPECT_EQ(noImgLine.text, "SN-01-A-2-B-9");
        EXPECT_EQ(st.dashToHyphenCount, 5u);
        EXPECT_TRUE(noImgLine.charBoxes.empty());
    }

    // 3. 无原图但引擎提供了精确独立矮框：依然能按框垂直中心精确区分 '-' 与 '_'
    {
        OcrResult tightBoxLine{};
        tightBoxLine.text = "F\xE4\xB8\x80P\xE2\x80\x94" "4"; // F一P—4
        tightBoxLine.box = cv::Rect(10, 10, 60, 20);
        tightBoxLine.charBoxes = {
            cv::Rect(10, 10, 10, 20), // F: [10, 30)
            cv::Rect(22, 19, 8,  2),  // 一: 独立中位矮框 cy=19.5 -> yNorm ≈ 0.50 -> '-'
            cv::Rect(32, 10, 10, 20), // P: [10, 30)
            cv::Rect(44, 27, 8,  2),  // —: 独立底位矮框 cy=27.5 -> yNorm ≈ 0.92 -> '_'
            cv::Rect(54, 10, 10, 20), // 4: [10, 30)
        };
        const auto st = correctLineAsciiHomoglyphs(tightBoxLine);
        EXPECT_EQ(tightBoxLine.text, "F-P_4");
        EXPECT_EQ(st.dashToHyphenCount, 1u);
        EXPECT_EQ(st.dashToUnderscoreCount, 1u);
        EXPECT_EQ(tightBoxLine.charBoxes.size(), OcrEngine::countUtf8Codepoints(tightBoxLine.text));
    }
}

TEST(OcrHomoglyphCorrectorTest, AdaptiveBorderPaddingAndNarrowSingleLineScaling) {
    using namespace tools3000::ocr;

    // 1. 白底 380x36 单元格含 1px 顶/底黑色表格线：padImageForWindowsOcr 必须用内部白底留白而非把黑线拉成 12px 粗杠
    {
        cv::Mat excelStrip(36, 380, CV_8UC3, cv::Scalar(255, 255, 255));
        cv::line(excelStrip, cv::Point(0, 0), cv::Point(379, 0), cv::Scalar(40, 40, 40), 1);
        cv::line(excelStrip, cv::Point(0, 35), cv::Point(379, 35), cv::Scalar(40, 40, 40), 1);
        cv::line(excelStrip, cv::Point(20, 18), cv::Point(340, 18), cv::Scalar(20, 20, 20), 2);

        bool usedConst = false;
        const cv::Mat padded = padImageForWindowsOcr(excelStrip, 12, &usedConst);
        EXPECT_TRUE(usedConst);
        EXPECT_EQ(padded.cols, 404);
        EXPECT_EQ(padded.rows, 60);

        // 校验外围 12px 留白为纯白底 (255,255,255)，绝非被复制拉粗的 (40,40,40) 边框线
        const cv::Vec3b topPadPx = padded.at<cv::Vec3b>(2, 190);
        const cv::Vec3b botPadPx = padded.at<cv::Vec3b>(57, 190);
        EXPECT_GE(topPadPx[0], 245);
        EXPECT_GE(topPadPx[1], 245);
        EXPECT_GE(topPadPx[2], 245);
        EXPECT_GE(botPadPx[0], 245);
        EXPECT_GE(botPadPx[1], 245);
        EXPECT_GE(botPadPx[2], 245);
    }

    // 2. 深色主题单元格含 1px 亮灰边框线：留白应精确匹配暗色内部背景，不拉粗亮边框
    {
        cv::Mat darkStrip(36, 360, CV_8UC3, cv::Scalar(28, 30, 36));
        cv::line(darkStrip, cv::Point(0, 0), cv::Point(359, 0), cv::Scalar(160, 164, 170), 1);
        cv::line(darkStrip, cv::Point(0, 35), cv::Point(359, 35), cv::Scalar(160, 164, 170), 1);

        bool usedConst = false;
        const cv::Mat padded = padImageForWindowsOcr(darkStrip, 12, &usedConst);
        EXPECT_TRUE(usedConst);
        const cv::Vec3b topPadPx = padded.at<cv::Vec3b>(3, 180);
        EXPECT_LE(std::abs(static_cast<int>(topPadPx[0]) - 28), 6);
        EXPECT_LE(std::abs(static_cast<int>(topPadPx[1]) - 30), 6);
        EXPECT_LE(std::abs(static_cast<int>(topPadPx[2]) - 36), 6);
    }

    // 3. 超矮单行小字图缩放策略：380x36 放大至 ~3.0x，380x50 放大至 ~2.5x，常规 400x200 保持 2.0x 上限不变
    {
        const auto planCell36 = OcrEngine::planWindowsOcrScaling(380, 36, 10000);
        EXPECT_EQ(planCell36.borderPad, 12);
        EXPECT_GE(planCell36.scaleFactor, 2.9f);
        EXPECT_LE(planCell36.targetWidth, 2560);
        EXPECT_TRUE(planCell36.applyUnsharpMask);

        const auto planCell50 = OcrEngine::planWindowsOcrScaling(380, 50, 10000);
        EXPECT_EQ(planCell50.borderPad, 12);
        EXPECT_GE(planCell50.scaleFactor, 2.4f);
        EXPECT_LE(planCell50.scaleFactor, 2.6f);
        EXPECT_TRUE(planCell50.applyUnsharpMask);

        const auto planNormalSmall = OcrEngine::planWindowsOcrScaling(400, 200, 10000);
        EXPECT_EQ(planNormalSmall.borderPad, 12);
        EXPECT_GE(planNormalSmall.scaleFactor, 1.9f);
        EXPECT_LE(planNormalSmall.scaleFactor, 2.05f);

        const auto planLongStrip = OcrEngine::planWindowsOcrScaling(1100, 36, 10000);
        EXPECT_LE(planLongStrip.targetWidth, 2560);
        EXPECT_GE(planLongStrip.scaleFactor, 1.9f);
    }
}
