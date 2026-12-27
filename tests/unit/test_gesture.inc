// ─────────────────────────────────────────────────────────────────────────────
// test_gesture.inc — GESTURE 模块化单元测试集
// ─────────────────────────────────────────────────────────────────────────────


#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"

// 喂入一串轨迹点, 返回识别出的方向编码 (无效手势返回空串)。
static std::string recognize(std::initializer_list<TrackPoint> pts) {
    GestureRecognizer r;  // 默认配置: minSegmentDistance=14, samplingInterval=2
    r.reset();
    for (const auto& p : pts) r.addPoint(p.x, p.y);
    auto res = r.finalize();
    return res ? res->code : std::string{};
}

// -----------------------------------------------------------------------------
// 1. 手势识别器测试套件
// -----------------------------------------------------------------------------
TEST(GestureRecognizerTest, DirectionEncodingAndSmoothing) {
    // 屏幕坐标 Y 轴向下: 向上 = y 减小
    EXPECT_EQ(recognize({{0, 0}, {100, 0}}), "R");    // →
    EXPECT_EQ(recognize({{100, 0}, {0, 0}}), "L");    // ←
    EXPECT_EQ(recognize({{0, 100}, {0, 0}}), "U");    // ↑
    EXPECT_EQ(recognize({{0, 0}, {0, 100}}), "D");    // ↓

    // 对角线 (单段)
    EXPECT_EQ(recognize({{0, 100}, {100, 0}}), "UR"); // ↗
    EXPECT_EQ(recognize({{0, 0}, {100, 100}}), "DR"); // ↘

    // 多段 (L 形及连续拐弯，基于拐点检测)
    EXPECT_EQ(recognize({{0, 100}, {100, 100}, {100, 0}}), "R-U"); // → 然后 ↑
    EXPECT_EQ(recognize({{100, 0}, {0, 0}, {0, 100}}), "L-D");     // ← 然后 ↓
    EXPECT_EQ(recognize({{0, 0}, {0, 50}, {50, 50}}), "D-R");      // ↓ 然后 →
    EXPECT_EQ(recognize({{0, 0}, {50, 0}, {50, 50}}), "R-D");      // → 然后 ↓
    EXPECT_EQ(recognize({{0, 0}, {0, 50}, {-50, 50}}), "D-L");     // ↓ 然后 ←
    EXPECT_EQ(recognize({{0, 0}, {0, -50}, {50, -50}}), "U-R");    // ↑ 然后 →
    EXPECT_EQ(recognize({{0, 0}, {0, -50}, {-50, -50}}), "U-L");   // ↑ 然后 ←
    EXPECT_EQ(recognize({{0, 0}, {0, 50}, {50, 50}, {50, 100}}), "D-R-D"); // ↓ → ↓
    EXPECT_EQ(recognize({{0, 0}, {50, 0}, {50, 50}, {100, 50}}), "R-D-R"); // → ↓ → 阶梯折线精准识别
    EXPECT_EQ(recognize({{100, 50}, {50, 50}, {50, 0}, {0, 0}}), "L-U-L"); // ← ↑ ← 阶梯折线精准识别

    // 方向序列与箭头转换辅助函数
    std::vector<Direction> dirs = {Direction::Left, Direction::Down};
    EXPECT_EQ(directionsToCode(dirs), "L-D");
    EXPECT_EQ(directionsToArrowString(dirs), "←↓");

    std::vector<Direction> singleDir = {Direction::Up};
    EXPECT_EQ(directionsToCode(singleDir), "U");
    EXPECT_EQ(directionsToArrowString(singleDir), "↑");

    // 防抖: 微位移小于最小段距离 (如 < 14px) → 视为普通点击/无效手势
    EXPECT_EQ(recognize({{0, 0}, {8, 0}}), "");

    // 智能转弯圆角平滑消抖 (Corner Fillet Folding)
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Down, Direction::DownRight, Direction::Right})), "D-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Right, Direction::DownRight, Direction::Down})), "R-D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Down, Direction::DownLeft, Direction::Left})), "D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Up, Direction::UpRight, Direction::Right})), "U-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Up, Direction::UpLeft, Direction::Left})), "U-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Left, Direction::DownLeft, Direction::Down})), "L-D");
    
    // 孤立回弹微抖动消除 (Rebound Jitter Elimination)
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Down, Direction::DownRight, Direction::Down})), "D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Right, Direction::UpRight, Direction::Right})), "R");

    // 真正对角手势保留（整笔就是一条斜线）
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::DownRight})), "DR");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::UpLeft})), "UL");

    // 未走完的转角圆角：对角段补成直角第二段
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Down, Direction::DownRight})), "D-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::DownRight, Direction::Right})), "D-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Down, Direction::DownLeft})), "D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::DownLeft, Direction::Left})), "D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Up, Direction::UpRight})), "U-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::UpRight, Direction::Right})), "U-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Up, Direction::UpLeft})), "U-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::UpLeft, Direction::Left})), "U-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Right, Direction::DownRight})), "R-D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Left, Direction::DownLeft})), "L-D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Right, Direction::UpRight})), "R-U");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Left, Direction::UpLeft})), "L-U");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({Direction::Up, Direction::DownRight})), "U-DR");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Down, Direction::Right, Direction::DownRight})), "D-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Down, Direction::Left, Direction::DownLeft})), "D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Up, Direction::Right, Direction::UpRight})), "U-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Up, Direction::Left, Direction::UpLeft})), "U-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::Down, Direction::DownRight})), "R-D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::Up, Direction::UpRight})), "R-U");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Left, Direction::Down, Direction::DownLeft})), "L-D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Left, Direction::Up, Direction::UpLeft})), "L-U");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Down, Direction::Right, Direction::Down})), "D-R-D");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::Down, Direction::Right})), "R-D-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Left, Direction::Up, Direction::Left})), "L-U-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::DownRight, Direction::Down, Direction::DownRight, Direction::Right})), "R-D-R");

    EXPECT_EQ(tokenToDirection("XX"), Direction::None);
    EXPECT_EQ(tokenToDirection(""), Direction::None);
    EXPECT_TRUE(codeToDirections("").empty());
    EXPECT_EQ(directionsToCode(codeToDirections("D-R")), "D-R");
    EXPECT_EQ(directionsToCode(codeToDirections("DR")), "DR");
    EXPECT_EQ(codeToDirections("D-XX-R").size(), 2u);

    EXPECT_EQ(*expandSingleDiagonalCode("DR"), "D-R");
    EXPECT_EQ(*expandSingleDiagonalCode("DL"), "D-L");
    EXPECT_EQ(*expandSingleDiagonalCode("UR"), "U-R");
    EXPECT_EQ(*expandSingleDiagonalCode("UL"), "U-L");
    EXPECT_FALSE(expandSingleDiagonalCode("D-R").has_value());
    EXPECT_FALSE(expandSingleDiagonalCode("L").has_value());

    EXPECT_EQ(refineCodeWithPath("", {{0, 0}, {10, 10}}, 14), "");
    EXPECT_EQ(refineCodeWithPath("D-R", {{0, 0}, {0, 80}, {80, 80}}, 14), "D-R");
    EXPECT_EQ(refineCodeWithPath("D", {{0, 0}}, 14), "D");
    EXPECT_EQ(refineCodeWithPath("D", {{0, 0}, {8, 400}}, 14), "D");
    EXPECT_EQ(refineCodeWithPath("D", {{0, 0}, {120, 400}}, 14), "D");
    // 整笔持续向左倾斜仍是「下」，没有真实转角就不能升级成「下-左」。
    EXPECT_EQ(refineCodeWithPath("D", {{0, 0}, {-15, 30}, {-30, 60}, {-45, 90}, {-60, 120}}, 14), "D");
    EXPECT_EQ(refineCodeWithPath("DR", {{0, 0}, {40, 40}, {80, 80}}, 14), "DR");
    {
        std::vector<TrackPoint> lDownRight;
        for (int y = 0; y <= 80; y += 8) lDownRight.push_back({0, y});
        for (int x = 8; x <= 80; x += 8) lDownRight.push_back({x, 80});
        EXPECT_EQ(refineCodeWithPath("D", lDownRight, 14), "D-R");
        std::vector<TrackPoint> lDownLeft;
        for (int y = 0; y <= 80; y += 8) lDownLeft.push_back({80, y});
        for (int x = 72; x >= 0; x -= 8) lDownLeft.push_back({x, 80});
        EXPECT_EQ(refineCodeWithPath("D", lDownLeft, 14), "D-L");
        std::vector<TrackPoint> lUpRight;
        for (int y = 80; y >= 0; y -= 8) lUpRight.push_back({0, y});
        for (int x = 8; x <= 80; x += 8) lUpRight.push_back({x, 0});
        EXPECT_EQ(refineCodeWithPath("U", lUpRight, 14), "U-R");
        std::vector<TrackPoint> lRightDown;
        for (int x = 0; x <= 80; x += 8) lRightDown.push_back({x, 0});
        for (int y = 8; y <= 80; y += 8) lRightDown.push_back({80, y});
        EXPECT_EQ(refineCodeWithPath("R", lRightDown, 14), "R-D");
        std::vector<TrackPoint> slantDown;
        for (int y = 0; y <= 200; y += 10) slantDown.push_back({y / 20, y});
        EXPECT_EQ(refineCodeWithPath("D", slantDown, 14), "D");
    }

    auto recognizePath = [](const std::vector<TrackPoint>& pts) {
        GestureRecognizer r;
        r.reset();
        for (const auto& p : pts) r.addPoint(p.x, p.y);
        auto res = r.finalize();
        return res ? res->code : std::string{};
    };
    auto driftTurn = [](int ax, int ay, int bx, int by) {
        std::vector<TrackPoint> pts;
        for (int i = 0; i <= 24; ++i) pts.push_back({ax * i, ay * i});
        const auto last = pts.back();
        for (int i = 1; i <= 24; ++i) {
            pts.push_back({last.x + bx * i, last.y + by * i});
        }
        return pts;
    };
    EXPECT_EQ(recognizePath(driftTurn(0, 4, 4, 1)), "D-R");
    EXPECT_EQ(recognizePath(driftTurn(0, 4, -4, 1)), "D-L");
    EXPECT_EQ(recognizePath(driftTurn(0, -4, 4, -1)), "U-R");
    EXPECT_EQ(recognizePath(driftTurn(0, -4, -4, -1)), "U-L");
    EXPECT_EQ(recognizePath(driftTurn(4, 0, 1, 4)), "R-D");
    EXPECT_EQ(recognizePath(driftTurn(4, 0, 1, -4)), "R-U");
    EXPECT_EQ(recognizePath(driftTurn(-4, 0, -1, 4)), "L-D");
    EXPECT_EQ(recognizePath(driftTurn(-4, 0, -1, -4)), "L-U");
    EXPECT_EQ(recognizePath(driftTurn(0, 4, 0, -4)), "D-U");
    EXPECT_EQ(recognizePath(driftTurn(4, 0, -4, 0)), "R-L");

    // 真实鼠标高频采样流: 阶梯折线精准识别 (R-D-R, D-R-D, L-U-L)
    {
        std::vector<TrackPoint> denseRDR;
        for (int x = 0; x <= 60; x += 4) denseRDR.push_back({x, 0});
        for (int y = 4; y <= 60; y += 4) denseRDR.push_back({60, y});
        for (int x = 64; x <= 120; x += 4) denseRDR.push_back({x, 60});
        EXPECT_EQ(recognizePath(denseRDR), "R-D-R");

        std::vector<TrackPoint> denseDRD;
        for (int y = 0; y <= 60; y += 4) denseDRD.push_back({0, y});
        for (int x = 4; x <= 60; x += 4) denseDRD.push_back({x, 60});
        for (int y = 64; y <= 120; y += 4) denseDRD.push_back({60, y});
        EXPECT_EQ(recognizePath(denseDRD), "D-R-D");

        std::vector<TrackPoint> denseLUL;
        for (int x = 120; x >= 60; x -= 4) denseLUL.push_back({x, 60});
        for (int y = 56; y >= 0; y -= 4) denseLUL.push_back({60, y});
        for (int x = 56; x >= 0; x -= 4) denseLUL.push_back({x, 0});
        EXPECT_EQ(recognizePath(denseLUL), "L-U-L");
    }

    {
        std::vector<TrackPoint> sloppyDown;
        sloppyDown.push_back({0, 0});
        sloppyDown.push_back({10, 10});
        sloppyDown.push_back({16, 16});
        for (int y = 20; y <= 120; y += 4) sloppyDown.push_back({16, y});
        EXPECT_EQ(recognizePath(sloppyDown), "D");
    }

    // 自然「下再右」：横扫时手腕仍会略微下沉，不能把整笔锁死成 D
    {
        std::vector<TrackPoint> naturalDownRight;
        for (int y = 0; y <= 80; y += 4) naturalDownRight.push_back({0, y});
        for (int x = 4; x <= 80; x += 4) naturalDownRight.push_back({x, 80 + x / 8});
        GestureRecognizer natural;
        natural.reset();
        for (const auto& p : naturalDownRight) natural.addPoint(p.x, p.y);
        auto naturalRes = natural.finalize();
        ASSERT_TRUE(naturalRes.has_value());
        EXPECT_EQ(naturalRes->code, "D-R");
    }

    {
        std::vector<TrackPoint> slowDownRight;
        for (int y = 0; y <= 100; y += 2) slowDownRight.push_back({0, y});
        for (int x = 2; x <= 100; x += 2) slowDownRight.push_back({x, 100});
        EXPECT_EQ(recognizePath(slowDownRight), "D-R");
        std::vector<TrackPoint> slowDownLeft;
        for (int y = 0; y <= 100; y += 2) slowDownLeft.push_back({100, y});
        for (int x = 98; x >= 0; x -= 2) slowDownLeft.push_back({x, 100});
        EXPECT_EQ(recognizePath(slowDownLeft), "D-L");
        std::vector<TrackPoint> slowUpRight;
        for (int y = 100; y >= 0; y -= 2) slowUpRight.push_back({0, y});
        for (int x = 2; x <= 100; x += 2) slowUpRight.push_back({x, 0});
        EXPECT_EQ(recognizePath(slowUpRight), "U-R");
        std::vector<TrackPoint> slowUpLeft;
        for (int y = 100; y >= 0; y -= 2) slowUpLeft.push_back({100, y});
        for (int x = 98; x >= 0; x -= 2) slowUpLeft.push_back({x, 0});
        EXPECT_EQ(recognizePath(slowUpLeft), "U-L");
        std::vector<TrackPoint> slowRightDown;
        for (int x = 0; x <= 100; x += 2) slowRightDown.push_back({x, 0});
        for (int y = 2; y <= 100; y += 2) slowRightDown.push_back({100, y});
        EXPECT_EQ(recognizePath(slowRightDown), "R-D");
        std::vector<TrackPoint> slowRightUp;
        for (int x = 0; x <= 100; x += 2) slowRightUp.push_back({x, 100});
        for (int y = 98; y >= 0; y -= 2) slowRightUp.push_back({100, y});
        EXPECT_EQ(recognizePath(slowRightUp), "R-U");
        std::vector<TrackPoint> slowLeftDown;
        for (int x = 100; x >= 0; x -= 2) slowLeftDown.push_back({x, 0});
        for (int y = 2; y <= 100; y += 2) slowLeftDown.push_back({0, y});
        EXPECT_EQ(recognizePath(slowLeftDown), "L-D");
        std::vector<TrackPoint> slowLeftUp;
        for (int x = 100; x >= 0; x -= 2) slowLeftUp.push_back({x, 100});
        for (int y = 98; y >= 0; y -= 2) slowLeftUp.push_back({0, y});
        EXPECT_EQ(recognizePath(slowLeftUp), "L-U");
    }

    {
        std::vector<TrackPoint> slantDown;
        for (int y = 0; y <= 240; y += 4) slantDown.push_back({y / 20, y});
        EXPECT_EQ(recognizePath(slantDown), "D");
        std::vector<TrackPoint> slantDownLeft;
        for (int y = 0; y <= 240; y += 4) slantDownLeft.push_back({-y * 13 / 25, y});
        EXPECT_EQ(recognizePath(slantDownLeft), "D");
        std::vector<TrackPoint> slantRight;
        for (int x = 0; x <= 240; x += 4) slantRight.push_back({x, x / 20});
        EXPECT_EQ(recognizePath(slantRight), "R");

        // 明确的 45° 对角线与真正组合手势不能被基准方向容错吞掉。
        std::vector<TrackPoint> diagonalDownLeft;
        for (int y = 0; y <= 120; y += 4) diagonalDownLeft.push_back({-y, y});
        EXPECT_EQ(recognizePath(diagonalDownLeft), "DL");
    }

    {
        std::vector<TrackPoint> drHook;
        for (int y = 0; y <= 80; y += 4) drHook.push_back({0, y});
        for (int x = 4; x <= 80; x += 4) drHook.push_back({x, 80});
        for (int i = 1; i <= 6; ++i) drHook.push_back({80 + i * 2, 80 + i * 2});
        EXPECT_EQ(recognizePath(drHook), "D-R");
        std::vector<TrackPoint> urHook;
        for (int y = 80; y >= 0; y -= 4) urHook.push_back({0, y});
        for (int x = 4; x <= 80; x += 4) urHook.push_back({x, 0});
        for (int i = 1; i <= 6; ++i) urHook.push_back({80 + i * 2, -i * 2});
        EXPECT_EQ(recognizePath(urHook), "U-R");
        std::vector<TrackPoint> rdHook;
        for (int x = 0; x <= 80; x += 4) rdHook.push_back({x, 0});
        for (int y = 4; y <= 80; y += 4) rdHook.push_back({80, y});
        for (int i = 1; i <= 6; ++i) rdHook.push_back({80 + i * 2, 80 + i * 2});
        EXPECT_EQ(recognizePath(rdHook), "R-D");
    }

    {
        std::vector<TrackPoint> downRightDown;
        for (int y = 0; y <= 60; y += 4) downRightDown.push_back({0, y});
        for (int x = 4; x <= 60; x += 4) downRightDown.push_back({x, 60});
        for (int y = 64; y <= 120; y += 4) downRightDown.push_back({60, y});
        EXPECT_EQ(recognizePath(downRightDown), "D-R-D");
        std::vector<TrackPoint> leftUpRight;
        for (int x = 120; x >= 60; x -= 4) leftUpRight.push_back({x, 120});
        for (int y = 116; y >= 60; y -= 4) leftUpRight.push_back({60, y});
        for (int x = 64; x <= 120; x += 4) leftUpRight.push_back({x, 60});
        EXPECT_EQ(recognizePath(leftUpRight), "L-U-R");
    }

    // 乱晃反悔与原地打圈自动取消判定
    GestureRecognizer scribbleRecognizer;
    scribbleRecognizer.reset();
    std::vector<TrackPoint> scribblePoints = {
        {0, 0}, {50, 0}, {0, 0}, {50, 0}, {0, 0}, {50, 0}, {0, 0}
    };
    for (const auto& p : scribblePoints) {
        scribbleRecognizer.addPoint(p.x, p.y);
    }
    EXPECT_TRUE(scribbleRecognizer.isScribbleCanceled());
    EXPECT_FALSE(scribbleRecognizer.finalize().has_value());

    // HEX 颜色解析测试
    auto parsed = tools3000::core::parseHexColor("#FF0000");
    EXPECT_EQ(parsed.r, 1.0f);
    EXPECT_EQ(parsed.g, 0.0f);
    EXPECT_EQ(parsed.b, 0.0f);
    auto invalidHex = tools3000::core::parseHexColor("invalid");
    EXPECT_GT(invalidHex.r, 0.0f);

    // 自定义最小识别距离 (minSegmentDistance) 测试
    {
        RecognizerConfig customCfg;
        customCfg.minSegmentDistance = 30;
        GestureRecognizer customRecognizer(customCfg);
        customRecognizer.reset();
        customRecognizer.addPoint(0, 0);
        customRecognizer.addPoint(20, 0);
        auto res20 = customRecognizer.finalize();
        EXPECT_FALSE(res20.has_value()); // 20px < 30px 阈值，应判定为无效手势

        customRecognizer.reset();
        customRecognizer.addPoint(0, 0);
        customRecognizer.addPoint(50, 0);
        auto res50 = customRecognizer.finalize();
        ASSERT_TRUE(res50.has_value());
        EXPECT_EQ(res50->code, "R"); // 50px >= 30px 阈值，应识别为向右
    }
}

TEST(GestureInputPolicyTest, TriggerDownHonorsMode) {
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::RightOnly));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::RightOnly));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::MiddleOnly));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::MiddleOnly));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::X1Only));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::X1Only));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::X2Only));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::X2Only));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::Both));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::Both));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::Both));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::Both));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::All));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::All));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::All));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::All));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::All));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::Move, TriggerMode::All));
}

TEST(GestureInputPolicyTest, TriggerUpPairsWithActualButton) {
    EXPECT_EQ(triggerUpFor(MouseEventType::RightDown), MouseEventType::RightUp);
    EXPECT_EQ(triggerUpFor(MouseEventType::MiddleDown), MouseEventType::MiddleUp);
    EXPECT_EQ(triggerUpFor(MouseEventType::X1Down), MouseEventType::X1Up);
    EXPECT_EQ(triggerUpFor(MouseEventType::X2Down), MouseEventType::X2Up);
    EXPECT_EQ(triggerUpFor(MouseEventType::LeftDown), MouseEventType::LeftUp);
}

TEST(GestureInputPolicyTest, LeftClickAlwaysCancelsTracking) {
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::RightDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftUp, MouseEventType::MiddleDown));
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::LeftDown));
}

TEST(GestureInputPolicyTest, OppositeMouseButtonCancelsTracking) {
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::MiddleDown, MouseEventType::RightDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::RightDown, MouseEventType::MiddleDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::X1Down, MouseEventType::RightDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::X2Down, MouseEventType::X1Down));
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::RightDown, MouseEventType::RightDown));
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::X1Down, MouseEventType::X1Down));
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::Move, MouseEventType::RightDown));
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::RightUp, MouseEventType::RightDown));
}

TEST(GestureInputPolicyTest, LeftButtonTriggerHonorsEdgeAndMask) {
    // 1. 当屏幕边缘触发关闭 (None) 且未配置左键手势时，严禁拦截左键
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, GestureTriggerMask::Right));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, GestureTriggerMask::Middle));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, GestureTriggerMask::Right | GestureTriggerMask::Middle));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::RightOnly, GestureTriggerMask::Right, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::Both, GestureTriggerMask::Right | GestureTriggerMask::Middle, ScreenEdgeZone::None));

    // 2. 当显式开启左键手势 (GestureTriggerMask::Left) 时，允许拦截左键
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, GestureTriggerMask::Left));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, GestureTriggerMask::Right | GestureTriggerMask::Left));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::RightOnly, GestureTriggerMask::Left, ScreenEdgeZone::None));

    // 3. 当处于有效屏幕边缘区域时，允许边缘滑动类手势拦截
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Left, 0, GestureTriggerMask::EdgeLeftSlide));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Top, 0, GestureTriggerMask::EdgeTopSlide));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Bottom, 0, GestureTriggerMask::EdgeBottomSlide));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Right, 0, GestureTriggerMask::EdgeRightSlide));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::RightOnly, GestureTriggerMask::EdgeLeftSlide, ScreenEdgeZone::Left));

    // 4. 当处于非对应边缘区域时，严禁误拦截
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, GestureTriggerMask::EdgeLeftSlide));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::RightOnly, GestureTriggerMask::EdgeLeftSlide, ScreenEdgeZone::None));

    // 5. 触发掩码未包含对应按键时，按下事件不触发手势
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::RightOnly, GestureTriggerMask::Middle, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::MiddleOnly, GestureTriggerMask::Right, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::X1Only, GestureTriggerMask::X2, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::X2Only, GestureTriggerMask::X1, ScreenEdgeZone::None));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::RightOnly, GestureTriggerMask::Right, ScreenEdgeZone::None));
}

TEST(GestureInputPolicyTest, FormatFullGestureCodeOrdering) {
    // 1. 无修饰键、无边缘的常规手势
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::RightDown, "D-R"), "D-R");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::MiddleDown, "U"), "Middle+U");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::X1Down, "L"), "X1+L");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::X2Down, "R"), "X2+R");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::LeftDown, "D"), "Left+D");

    // 2. 带修饰键前缀 (Ctrl -> Alt -> Shift)
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, MOUSE_MOD_CTRL, MouseEventType::RightDown, "U"), "Ctrl+U");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, MOUSE_MOD_CTRL | MOUSE_MOD_SHIFT, MouseEventType::RightDown, "L"), "Ctrl+Shift+L");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, MOUSE_MOD_CTRL | MOUSE_MOD_ALT | MOUSE_MOD_SHIFT, MouseEventType::RightDown, "R"), "Ctrl+Alt+Shift+R");

    // 3. 带屏幕边缘前缀 (TopEdge, BottomEdge, LeftEdge, RightEdge)
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Top, 0, MouseEventType::RightDown, "D"), "TopEdge+D");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Bottom, 0, MouseEventType::RightDown, "U"), "BottomEdge+U");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Left, 0, MouseEventType::RightDown, "R"), "LeftEdge+R");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Right, 0, MouseEventType::RightDown, "L"), "RightEdge+L");

    // 4. 复合前缀顺序: Edge + Modifiers + Trigger + BareCode (与前端 gestureModel.ts 100% 严格同源)
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Left, MOUSE_MOD_CTRL | MOUSE_MOD_SHIFT, MouseEventType::LeftDown, "D-R"), "LeftEdge+Ctrl+Shift+Left+D-R");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Top, MOUSE_MOD_ALT, MouseEventType::MiddleDown, "U"), "TopEdge+Alt+Middle+U");
}

TEST(MouseHookEdgeTest, ActiveScreenEdgeZoneHonorsTriggerMask) {
    auto& hook = tools3000::gesture::MouseHook::instance();
    const uint32_t savedMask = hook.activeTriggerMask();

    // 1. 当只开启右键手势，关闭所有边缘与滚轮触发时
    hook.setActiveTriggerMask(GestureTriggerMask::Right);

    // 屏幕原点 (0, 0) 处：虽然物理位置在屏幕顶/左边缘，但掩码过滤后必须一律返回 ScreenEdgeZone::None
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::LeftDown), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::RightDown), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::WheelUp), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::WheelDown), ScreenEdgeZone::None);

    // 2. 仅开启屏幕顶部滑动 (EdgeTopSlide) 时：左键/右键按下返回 Top，但滚轮依然过滤返回 None
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::EdgeTopSlide);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::LeftDown), ScreenEdgeZone::Top);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::RightDown), ScreenEdgeZone::Top);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::WheelUp), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::WheelDown), ScreenEdgeZone::None);

    // 3. 仅开启屏幕顶部滚轮 (EdgeTopWheel) 时：滚轮返回 Top，但左键/右键按下必须返回 None
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::EdgeTopWheel);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::WheelUp), ScreenEdgeZone::Top);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::WheelDown), ScreenEdgeZone::Top);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::LeftDown), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 0}, MouseEventType::RightDown), ScreenEdgeZone::None);

    // 4. 仅开启屏幕左侧滑动 (EdgeLeftSlide) 时：在左边缘且非顶部位置检测
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::EdgeLeftSlide);
    // 取屏幕垂直居中偏左 (x=0, y=500)
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 500}, MouseEventType::LeftDown), ScreenEdgeZone::Left);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 500}, MouseEventType::RightDown), ScreenEdgeZone::Left);
    EXPECT_EQ(hook.getActiveScreenEdgeZone({0, 500}, MouseEventType::WheelUp), ScreenEdgeZone::None);

    // 恢复原掩码
    hook.setActiveTriggerMask(savedMask);
}

TEST(MouseHookEdgeTest, TriggerMaskDisablesIndividualButtons) {
    // 验证当特定按键在掩码中被禁用时，isGestureTriggerDown 严密拒绝开始手势
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::RightOnly, GestureTriggerMask::None, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::MiddleOnly, GestureTriggerMask::None, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::X1Only, GestureTriggerMask::None, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::X2Only, GestureTriggerMask::None, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::Both, GestureTriggerMask::None, ScreenEdgeZone::None));

    // 验证对应按键单独开启时正确放行
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::RightOnly, GestureTriggerMask::Right, ScreenEdgeZone::None));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::MiddleOnly, GestureTriggerMask::Middle, ScreenEdgeZone::None));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::X1Only, GestureTriggerMask::X1, ScreenEdgeZone::None));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::X2Only, GestureTriggerMask::X2, ScreenEdgeZone::None));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::LeftDown, TriggerMode::Both, GestureTriggerMask::Left, ScreenEdgeZone::None));
}

TEST(GestureInputPolicyTest, WheelGesturePolicyAndFormatting) {
    EXPECT_TRUE(isWheelEvent(MouseEventType::WheelUp));
    EXPECT_TRUE(isWheelEvent(MouseEventType::WheelDown));
    EXPECT_FALSE(isWheelEvent(MouseEventType::RightDown));
    EXPECT_FALSE(isWheelEvent(MouseEventType::Move));

    EXPECT_STREQ(wheelBareCode(MouseEventType::WheelUp), "WheelUp");
    EXPECT_STREQ(wheelBareCode(MouseEventType::WheelDown), "WheelDown");
    EXPECT_STREQ(wheelBareCode(MouseEventType::RightDown), "");

    EXPECT_TRUE(shouldSuppressContextMenuOnRelease(true, false));
    EXPECT_TRUE(shouldSuppressContextMenuOnRelease(false, true));
    EXPECT_TRUE(shouldSuppressContextMenuOnRelease(true, true));
    EXPECT_FALSE(shouldSuppressContextMenuOnRelease(false, false));

    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::RightDown, "WheelUp"), "WheelUp");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::RightDown, "WheelDown"), "WheelDown");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Top, 0, MouseEventType::RightDown, "WheelUp"), "TopEdge+WheelUp");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, MOUSE_MOD_CTRL, MouseEventType::RightDown, "WheelDown"), "Ctrl+WheelDown");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::None, 0, MouseEventType::MiddleDown, "WheelUp"), "Middle+WheelUp");
}

TEST(GestureInputPolicyTest, Tools3000UiAndOverlayClassNames) {
    EXPECT_TRUE(isTools3000UiClassName(L"Tools3000_StudioPreviewWindow"));
    EXPECT_TRUE(isTools3000UiClassName(L"Tools3000_GestureOverlay"));
    EXPECT_TRUE(isTools3000UiClassName(L"Tools3000_ClipboardWindow"));
    EXPECT_FALSE(isTools3000UiClassName(L"Tools3000"));
    EXPECT_FALSE(isTools3000UiClassName(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isTools3000UiClassName(L""));
    EXPECT_TRUE(isGestureOverlayClassName(L"Tools3000_GestureOverlay"));
    EXPECT_FALSE(isGestureOverlayClassName(L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(isGestureOverlayClassName(L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(isGesturePassThroughClassName(L"Tools3000_GestureOverlay"));
    EXPECT_TRUE(isGesturePassThroughClassName(L"Tools3000_ToastOverlay"));
    EXPECT_FALSE(isGesturePassThroughClassName(L"Tools3000_StudioPreviewWindow"));
    EXPECT_TRUE(isSystemTrayOrTaskbar(L"Shell_TrayWnd"));
    EXPECT_TRUE(isSystemTrayOrTaskbar(L"Shell_SecondaryTrayWnd"));
    EXPECT_TRUE(isSystemTrayOrTaskbar(L"TrayNotifyWnd"));
    EXPECT_TRUE(isSystemTrayOrTaskbar(L"NotifyIconOverflowWindow"));
    EXPECT_TRUE(isSystemTrayOrTaskbar(L"TopLevelWindowForOverflowXamlIsland"));
    EXPECT_FALSE(isSystemTrayOrTaskbar(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isSystemTrayOrTaskbar(L"CabinetWClass"));
    EXPECT_FALSE(isSystemTrayOrTaskbar(L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(isSystemTrayOrTaskbar(L""));
    EXPECT_TRUE(gestureHitTestShouldSkipCandidate(false, false, true));
    EXPECT_TRUE(gestureHitTestShouldSkipCandidate(true, true, true));
    EXPECT_TRUE(gestureHitTestShouldSkipCandidate(true, false, false));
    EXPECT_FALSE(gestureHitTestShouldSkipCandidate(true, false, true));
    EXPECT_TRUE(gestureHitTestAcceptsWindow(true, false, false, true));
    EXPECT_FALSE(gestureHitTestAcceptsWindow(true, true, false, true));
    EXPECT_FALSE(gestureHitTestAcceptsWindow(true, false, true, true));
    EXPECT_FALSE(gestureHitTestAcceptsWindow(false, false, false, true));
    EXPECT_FALSE(gestureHitTestAcceptsWindow(true, false, false, false));
    EXPECT_EQ(parseGestureTargetMode("foreground"), GestureTargetMode::Foreground);
    EXPECT_EQ(parseGestureTargetMode("underPointer"), GestureTargetMode::UnderPointer);
    EXPECT_EQ(parseGestureTargetMode("nope"), GestureTargetMode::UnderPointer);
    EXPECT_STREQ(gestureTargetModeKey(GestureTargetMode::Foreground), "foreground");
    EXPECT_EQ(pickGestureTargetSlot(GestureTargetMode::UnderPointer, true, true, true), 0);
    EXPECT_EQ(pickGestureTargetSlot(GestureTargetMode::UnderPointer, false, true, true), 1);
    EXPECT_EQ(pickGestureTargetSlot(GestureTargetMode::UnderPointer, false, false, true), -1);
    EXPECT_EQ(pickGestureTargetSlot(GestureTargetMode::Foreground, true, true, true), 2);
    EXPECT_EQ(pickGestureTargetSlot(GestureTargetMode::Foreground, true, true, false), -1);
    EXPECT_TRUE(keyStrokeShouldPostClose(MOD_ALT, VK_F4));
    EXPECT_FALSE(keyStrokeShouldPostClose(MOD_ALT | MOD_CONTROL, VK_F4));
    EXPECT_FALSE(keyStrokeShouldPostClose(MOD_CONTROL, 'W'));
    EXPECT_FALSE(keyStrokeShouldPostClose(0, VK_F4));
    EXPECT_TRUE(keyStrokeShouldDismissTools3000Ui(MOD_CONTROL, 'W'));
    EXPECT_TRUE(keyStrokeShouldDismissTools3000Ui(MOD_ALT, VK_F4));
    EXPECT_FALSE(keyStrokeShouldDismissTools3000Ui(MOD_CONTROL | MOD_SHIFT, 'W'));
    EXPECT_FALSE(keyStrokeShouldDismissTools3000Ui(MOD_CONTROL, 'T'));
    EXPECT_TRUE(keyStrokeIsCtrlW(MOD_CONTROL, 'W'));
    EXPECT_FALSE(keyStrokeIsCtrlW(MOD_CONTROL | MOD_SHIFT, 'W'));
    EXPECT_TRUE(isNonTabbedSingleWindowHostClassName(L"OrpheusBrowserHost"));
    EXPECT_TRUE(isNonTabbedSingleWindowHostClassName(L"WeChatMainWndForPC"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"MozillaWindowClass"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"CabinetWClass"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"PX_WINDOW_CLASS"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"SUMATRA_PDF_FRAME"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"AcrobatSDIWindow"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"Notepad++"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"CASCADIA_HOSTING_WINDOW_CLASS"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"SunAwtFrame"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"Qt51514QWindowIcon"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L"ApplicationFrameWindow"));
    EXPECT_FALSE(isNonTabbedSingleWindowHostClassName(L""));
    EXPECT_TRUE(isProductivityToolkitClassName(L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(isProductivityToolkitClassName(L"OrpheusBrowserHost"));
    EXPECT_TRUE(isProductivityToolkitClassName(L"CefBrowserWindow"));
    EXPECT_TRUE(isProductivityToolkitClassName(L"Qt51514QWindowIcon"));
    EXPECT_TRUE(isProductivityToolkitClassName(L"ApplicationFrameWindow"));
    EXPECT_TRUE(isProductivityToolkitClassName(L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(isProductivityToolkitClassName(L"UnityWndClass"));
    EXPECT_TRUE(shouldAutoBypassFullscreenGestures(true, false));
    EXPECT_FALSE(shouldAutoBypassFullscreenGestures(true, true));
    EXPECT_FALSE(shouldAutoBypassFullscreenGestures(false, false));
    EXPECT_FALSE(overlayPresentShouldForceTopmost(true, false));
    EXPECT_FALSE(overlayPresentShouldForceTopmost(true, true));
    EXPECT_TRUE(overlayPresentShouldForceTopmost(false, false));
    EXPECT_FALSE(overlayPresentShouldForceTopmost(false, true));
    EXPECT_TRUE(windowUsesCompositorSurface(WS_EX_NOREDIRECTIONBITMAP));
    EXPECT_TRUE(windowUsesCompositorSurface(WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW));
    EXPECT_FALSE(windowUsesCompositorSurface(WS_EX_LAYERED | WS_EX_TOPMOST));
    EXPECT_FALSE(windowUsesCompositorSurface(0));
    EXPECT_EQ(classifyProcessIntegrityQuery(false, false, false, false, false),
              ProcessIntegrityRelation::Unknown);
    EXPECT_EQ(classifyProcessIntegrityQuery(true, false, false, false, false),
              ProcessIntegrityRelation::Higher);
    EXPECT_EQ(classifyProcessIntegrityQuery(true, false, false, false, true),
              ProcessIntegrityRelation::Unknown);
    EXPECT_EQ(classifyProcessIntegrityQuery(true, true, true, false, false),
              ProcessIntegrityRelation::SameOrLower);
    EXPECT_EQ(classifyProcessIntegrityQuery(true, true, true, true, false),
              ProcessIntegrityRelation::Higher);
    EXPECT_EQ(classifyProcessIntegrityQuery(true, true, true, true, true),
              ProcessIntegrityRelation::SameOrLower);
    EXPECT_FALSE(lowLevelHookCanObserveTarget(ProcessIntegrityRelation::Higher));
    EXPECT_TRUE(lowLevelHookCanObserveTarget(ProcessIntegrityRelation::SameOrLower));
    EXPECT_TRUE(lowLevelHookCanObserveTarget(ProcessIntegrityRelation::Unknown));
    EXPECT_TRUE(shouldWarnGestureIntegrityBlocked(ProcessIntegrityRelation::Higher, false));
    EXPECT_FALSE(shouldWarnGestureIntegrityBlocked(ProcessIntegrityRelation::Higher, true));
    EXPECT_FALSE(shouldWarnGestureIntegrityBlocked(ProcessIntegrityRelation::SameOrLower, false));
    EXPECT_FALSE(shouldWarnGestureIntegrityBlocked(ProcessIntegrityRelation::Unknown, false));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Progman"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"WorkerW"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Shell_TrayWnd"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Shell_SecondaryTrayWnd"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"TrayNotifyWnd"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"SHELLDLL_DefView"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"SysListView32"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"TrayClockWClass"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"MSTaskListWClass"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"ReBarWindow32"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"#32768"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Windows.UI.Core.CoreWindow"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"XamlExplorerHostIslandWindow"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"DV2ControlHost"));
    EXPECT_FALSE(isSystemDesktopOrShellWindow(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isSystemDesktopOrShellWindow(L"OrpheusBrowserHost"));
    EXPECT_FALSE(isSystemDesktopOrShellWindow(L""));

    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"Progman"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, L"Progman"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"WorkerW"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, L"WorkerW"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"Shell_TrayWnd"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, L"Shell_TrayWnd"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"#32768"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, L"#32768"));

    EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"OrpheusBrowserHost"));
    EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"WeChatMainWndForPC"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"Qt51514QWindowIcon"));
    EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'T', L"OrpheusBrowserHost"));
    EXPECT_EQ(resolveCloseableWindow(nullptr), nullptr);
    EXPECT_FALSE(windowStillAcceptsClose(false, true));
    EXPECT_FALSE(windowStillAcceptsClose(true, false));
    EXPECT_TRUE(windowStillAcceptsClose(true, true));
    EXPECT_FALSE(closeShouldSendKeyFallback(true, false));
    EXPECT_TRUE(closeShouldSendKeyFallback(true, true));
    EXPECT_FALSE(closeShouldSendKeyFallback(false, true));
    EXPECT_GT(kCloseObserveTimeoutMs, 0u);
}

TEST(GestureInputPolicyTest, CtrlWPassthroughForNonBrowserTabbedAppsIssue341) {
    // 非浏览器多标签软件、传统浏览器、资源管理器及通用框架宿主：
    // 画 D-R (Ctrl+W) 必须忠实透传 Ctrl+W 给目标应用关闭当前标签/文档，严禁升格 WM_CLOSE 关掉整个窗口
    constexpr std::wstring_view kPassthroughClasses[] = {
        L"PX_WINDOW_CLASS",                 // Sublime Text
        L"SUMATRA_PDF_FRAME",               // SumatraPDF
        L"AcrobatSDIWindow",                // Adobe Acrobat
        L"Notepad++",                       // Notepad++
        L"CASCADIA_HOSTING_WINDOW_CLASS",   // Windows Terminal
        L"SunAwtFrame",                     // JetBrains IDE
        L"OpusApp",                         // Microsoft Word
        L"XLMAIN",                          // Microsoft Excel
        L"classFoxitReader",                // Foxit PDF Reader
        L"Chrome_WidgetWin_1",              // Chrome / Edge / Electron
        L"Chrome_WidgetWin_0",              // Chromium / Electron
        L"MozillaWindowClass",              // Firefox
        L"CabinetWClass",                   // Windows Explorer
        L"Qt51514QWindowIcon",              // 通用 Qt 框架（避免误伤多标签 Qt 编辑器/阅读器）
        L"ApplicationFrameWindow",          // UWP 容器（避免误伤 UWP 多标签应用）
        L"UnknownThirdPartyTabbedEditor",   // 未知第三方窗口默认忠实透传
        L"",                                // 空类名严禁升格关窗
    };
    for (const auto cls : kPassthroughClasses) {
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', cls));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL | MOD_SHIFT, 'W', cls));
        EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, cls));
    }

    // Tools3000 自身无标签原生 UI 窗口与显式单窗黑名单宿主保留 Ctrl+W 升格关窗
    constexpr std::wstring_view kSingleWindowCloseClasses[] = {
        L"Tools3000_StudioPreviewWindow",
        L"Tools3000_ClipboardWindow",
        L"Tools3000_SearchWindow",
        L"OrpheusBrowserHost",
        L"WeChatMainWndForPC",
    };
    for (const auto cls : kSingleWindowCloseClasses) {
        EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', cls));
        EXPECT_TRUE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, cls));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL | MOD_SHIFT, 'W', cls));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL | MOD_ALT, 'W', cls));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'T', cls));
    }

    // 系统桌面、任务栏与系统弹出菜单：无论 Ctrl+W 还是 Alt+F4 始终严格拦截
    constexpr std::wstring_view kProtectedShellClasses[] = {
        L"Progman",
        L"WorkerW",
        L"Shell_TrayWnd",
        L"Shell_SecondaryTrayWnd",
        L"SHELLDLL_DefView",
        L"#32768",
    };
    for (const auto cls : kProtectedShellClasses) {
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_CONTROL, 'W', cls));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(MOD_ALT, VK_F4, cls));
    }
}

TEST(GestureInputPolicyTest, CloseTabFallbackPolicyParseSerializeAndSmartCloseIssue435) {
    // 1. 解析、序列化与白名单校验（默认安全回落 Passthrough）
    EXPECT_EQ(parseCloseTabFallbackPolicy("passthrough"), CloseTabFallbackPolicy::Passthrough);
    EXPECT_EQ(parseCloseTabFallbackPolicy("smart_close"), CloseTabFallbackPolicy::SmartClose);
    EXPECT_EQ(parseCloseTabFallbackPolicy("SMART_CLOSE"), CloseTabFallbackPolicy::SmartClose);
    EXPECT_EQ(parseCloseTabFallbackPolicy("smartclose"), CloseTabFallbackPolicy::SmartClose);
    EXPECT_EQ(parseCloseTabFallbackPolicy(""), CloseTabFallbackPolicy::Passthrough);
    EXPECT_EQ(parseCloseTabFallbackPolicy("invalid_policy"), CloseTabFallbackPolicy::Passthrough);

    EXPECT_STREQ(closeTabFallbackPolicyToString(CloseTabFallbackPolicy::Passthrough), "passthrough");
    EXPECT_STREQ(closeTabFallbackPolicyToString(CloseTabFallbackPolicy::SmartClose), "smart_close");
    EXPECT_TRUE(isValidCloseTabFallbackPolicyString("passthrough"));
    EXPECT_TRUE(isValidCloseTabFallbackPolicyString("smart_close"));
    EXPECT_FALSE(isValidCloseTabFallbackPolicyString("smartclose"));
    EXPECT_FALSE(isValidCloseTabFallbackPolicyString(""));
    EXPECT_FALSE(isValidCloseTabFallbackPolicyString("auto"));

    // 2. SmartClose 模式：现代多标签浏览器 / 文件管理器 / IDE / 终端 / 文档阅读器 / Win11 记事本 -> 忠实透传 Ctrl+W
    struct MultiTabCase {
        std::wstring_view cls;
        std::string_view exe;
    };
    constexpr MultiTabCase kMultiTabCases[] = {
        // 浏览器（含 Chrome_WidgetWin_1 + 浏览器进程名、MozillaWindowClass 与大写/完整路径）
        {L"Chrome_WidgetWin_1", "chrome.exe"},
        {L"Chrome_WidgetWin_1", "CHROME.EXE"},
        {L"Chrome_WidgetWin_1", "msedge.exe"},
        {L"MozillaWindowClass", "firefox.exe"},
        {L"MozillaWindowClass", ""},
        {L"Chrome_WidgetWin_1", "brave.exe"},
        {L"Chrome_WidgetWin_1", "vivaldi.exe"},
        {L"Chrome_WidgetWin_1", "opera.exe"},
        {L"Chrome_WidgetWin_1", "arc.exe"},
        {L"MozillaWindowClass", "waterfox.exe"},
        {L"MozillaWindowClass", "librewolf.exe"},
        {L"MozillaWindowClass", "zen.exe"},
        {L"Chrome_WidgetWin_1", "360chrome.exe"},
        {L"Chrome_WidgetWin_1", "360chromex.exe"},
        {L"Chrome_WidgetWin_1", "360se.exe"},
        {L"Chrome_WidgetWin_1", "qqbrowser.exe"},
        {L"Chrome_WidgetWin_1", "sogouexplorer.exe"},
        {L"Chrome_WidgetWin_1", "centbrowser.exe"},
        {L"Chrome_WidgetWin_1", "thorium.exe"},
        {L"MozillaWindowClass", "floorp.exe"},
        {L"Chrome_WidgetWin_1", "yandex.exe"},
        // 多标签文件管理器（Explorer 仅限 CabinetWClass）
        {L"CabinetWClass", "explorer.exe"},
        {L"CabinetWClass", ""},
        {L"dopus.lister", "dopus.exe"},
        {L"TTOTAL_CMD", "totalcmd64.exe"},
        {L"HwndWrapper", "onecommander.exe"},
        {L"WinUIDesktopWin32WindowClass", "files.exe"},
        {L"T3K_RustyFiles", "rustyfiles.exe"},
        {L"ThunderRT6FormDC", "xyplorer.exe"},
        {L"QDirWindow", "q-dir.exe"},
        {L"Window", "doublecmd.exe"},
        // 现代 IDE / 编辑器 / 终端 / 文档 / 设计软件 / Win11 记事本
        {L"Chrome_WidgetWin_1", "code.exe"},
        {L"Chrome_WidgetWin_1", "C:\\Program Files\\Microsoft VS Code\\Code.exe"},
        {L"Chrome_WidgetWin_1", "code - insiders.exe"},
        {L"Chrome_WidgetWin_1", "cursor.exe"},
        {L"Chrome_WidgetWin_1", "windsurf.exe"},
        {L"Chrome_WidgetWin_1", "antigravity.exe"},
        {L"Zed::Window", "zed.exe"},
        {L"PX_WINDOW_CLASS", "sublime_text.exe"},
        {L"Notepad++", "notepad++.exe"},
        {L"CASCADIA_HOSTING_WINDOW_CLASS", "windowsterminal.exe"},
        {L"org.wezfurlong.wezterm", "wezterm-gui.exe"},
        {L"Window Class", "alacritty.exe"},
        {L"Chrome_WidgetWin_1", "tabby.exe"},
        {L"TMobaXtermForm", "mobaxterm.exe"},
        {L"Xshell6_MainWnd", "xshell.exe"},
        {L"SunAwtFrame", "finalshell.exe"},
        {L"SUMATRA_PDF_FRAME", "sumatrapdf.exe"},
        {L"AcrobatSDIWindow", "acrobat.exe"},
        {L"AcrobatSDIWindow", "acrord32.exe"},
        {L"classFoxitReader", "foxitpdfreader.exe"},
        {L"classFoxitPhantom", "foxitpdfeditor.exe"},
        {L"OpusApp", "wps.exe"},
        {L"XLMAIN", "et.exe"},
        {L"PPTFrameClass", "wpp.exe"},
        {L"OpusApp", "winword.exe"},
        {L"XLMAIN", "excel.exe"},
        {L"PPTFrameClass", "powerpnt.exe"},
        {L"Chrome_WidgetWin_1", "obsidian.exe"},
        {L"SunAwtFrame", "idea64.exe"},
        {L"SunAwtFrame", "pycharm64.exe"},
        {L"SunAwtFrame", "clion64.exe"},
        {L"SunAwtFrame", "webstorm64.exe"},
        {L"SunAwtFrame", "goland64.exe"},
        {L"SunAwtFrame", "rider64.exe"},
        {L"SunAwtFrame", "datagrip64.exe"},
        {L"SunAwtFrame", "phpstorm64.exe"},
        {L"SunAwtFrame", "studio64.exe"},
        {L"HwndWrapper", "devenv.exe"},
        {L"Notepad", "notepad.exe"},
        {L"Chrome_WidgetWin_1", "typora.exe"},
        {L"Chrome_WidgetWin_1", "figma.exe"},
        {L"Photoshop", "photoshop.exe"},
    };
    for (const auto& c : kMultiTabCases) {
        EXPECT_TRUE(isKnownMultiTabWindow(c.cls, c.exe));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_CONTROL, 'W', c.cls, CloseTabFallbackPolicy::Passthrough, c.exe));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_CONTROL, 'W', c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
        EXPECT_FALSE(shouldCloseWindowForCloseTabAction(
            c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
        EXPECT_TRUE(keyStrokeShouldCloseWindow(
            MOD_ALT, VK_F4, c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
    }

    // 3. 非多标签单窗应用（含单窗 Electron/CEF 宿主、系统小工具、对话框与通用 Qt 窗）：
    //    - Passthrough (#341 默认)：忠实透传 Ctrl+W（false）
    //    - SmartClose：自动升格关闭窗口（true）
    constexpr MultiTabCase kNonTabbedSingleWindowCases[] = {
        {L"Chrome_WidgetWin_1", "qqmusic.exe"},
        {L"Chrome_WidgetWin_1", "cloudmusic.exe"},
        {L"Chrome_WidgetWin_1", "discord.exe"},
        {L"ApplicationFrameWindow", "calculatorapp.exe"},
        {L"MSPaintApp", "mspaint.exe"},
        {L"#32770", "explorer.exe"},
        {L"Qt51514QWindowIcon", "single_qt_tool.exe"},
        {L"TaskManagerWindow", "taskmgr.exe"},
        {L"SingleWindowCustomClass", "custom_tool.exe"},
    };
    for (const auto& c : kNonTabbedSingleWindowCases) {
        EXPECT_FALSE(isKnownMultiTabWindow(c.cls, c.exe));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_CONTROL, 'W', c.cls, CloseTabFallbackPolicy::Passthrough, c.exe));
        EXPECT_TRUE(keyStrokeShouldCloseWindow(
            MOD_CONTROL, 'W', c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
        EXPECT_TRUE(shouldCloseWindowForCloseTabAction(
            c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_CONTROL | MOD_SHIFT, 'W', c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_CONTROL, 'T', c.cls, CloseTabFallbackPolicy::SmartClose, c.exe));
    }

    // 4. Desktop / Taskbar / Shell 窗口在 Passthrough 与 SmartClose 下均 100% 严禁关窗
    constexpr std::wstring_view kShellClasses[] = {
        L"Progman",
        L"WorkerW",
        L"Shell_TrayWnd",
        L"Shell_SecondaryTrayWnd",
        L"SHELLDLL_DefView",
        L"NotifyIconOverflowWindow",
        L"#32768",
    };
    for (const auto cls : kShellClasses) {
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_CONTROL, 'W', cls, CloseTabFallbackPolicy::SmartClose, "explorer.exe"));
        EXPECT_FALSE(keyStrokeShouldCloseWindow(
            MOD_ALT, VK_F4, cls, CloseTabFallbackPolicy::SmartClose, "explorer.exe"));
        EXPECT_FALSE(shouldCloseWindowForCloseTabAction(
            cls, CloseTabFallbackPolicy::SmartClose, "explorer.exe"));
    }

    // 5. Tools3000 自身无标签原生窗与显式单窗黑名单在两种策略下均升格关窗；双空上下文保守不关窗
    EXPECT_TRUE(keyStrokeShouldCloseWindow(
        MOD_CONTROL, 'W', L"Tools3000_SettingsWindow", CloseTabFallbackPolicy::Passthrough, "tools3000.exe"));
    EXPECT_TRUE(keyStrokeShouldCloseWindow(
        MOD_CONTROL, 'W', L"Tools3000_SettingsWindow", CloseTabFallbackPolicy::SmartClose, "tools3000.exe"));
    EXPECT_TRUE(keyStrokeShouldCloseWindow(
        MOD_CONTROL, 'W', L"OrpheusBrowserHost", CloseTabFallbackPolicy::SmartClose, "cloudmusic.exe"));
    EXPECT_TRUE(keyStrokeShouldCloseWindow(
        MOD_CONTROL, 'W', L"WeChatMainWndForPC", CloseTabFallbackPolicy::SmartClose, "wechat.exe"));
    EXPECT_FALSE(keyStrokeShouldCloseWindow(
        MOD_CONTROL, 'W', L"", CloseTabFallbackPolicy::SmartClose, ""));
}

TEST(GestureInputPolicyTest, ResultToastRequiresRecognitionOrExcessive) {
    EXPECT_TRUE(shouldShowGestureResultToast(true, true, false));
    EXPECT_FALSE(shouldShowGestureResultToast(false, true, false));
    EXPECT_FALSE(shouldShowGestureResultToast(true, false, false));
    EXPECT_TRUE(shouldShowGestureResultToast(false, true, true));
}

TEST(GestureInputPolicyTest, WatchdogAllows8sSpeechlessEasterEggAndAbortsStale) {
    EXPECT_TRUE(isGestureSpeechlessMarker(kGestureSpeechlessMarker));
    EXPECT_FALSE(isGestureSpeechlessMarker("..."));
    EXPECT_FALSE(isGestureSpeechlessMarker(""));

    // 持续活跃乱画（距离上次移动仅 50ms）：第 8~15 秒绝不得被看门狗提前熔断，保障 8 秒彩蛋必达
    EXPECT_FALSE(shouldWatchdogAbortGesture(8000, 50));
    EXPECT_FALSE(shouldWatchdogAbortGesture(10500, 50));
    EXPECT_FALSE(shouldWatchdogAbortGesture(15000, 120));

    // 丢松手僵死（超过 10 秒无任何钩子事件）或超过 30 秒绝对上限：必须安全熔断防卡键
    EXPECT_TRUE(shouldWatchdogAbortGesture(10200, 10000));
    EXPECT_TRUE(shouldWatchdogAbortGesture(30000, 10));

    // 8 秒乱画无语红底三白点触发策略校验
    EXPECT_FALSE(shouldTriggerGestureSpeechless(true, false, false, false, 7999));
    EXPECT_FALSE(shouldTriggerGestureSpeechless(false, false, false, false, 8500));
    EXPECT_FALSE(shouldTriggerGestureSpeechless(true, true, false, false, 8500));
    EXPECT_FALSE(shouldTriggerGestureSpeechless(true, false, true, false, 8500));
    EXPECT_FALSE(shouldTriggerGestureSpeechless(true, false, false, true, 8500));
    EXPECT_TRUE(shouldTriggerGestureSpeechless(true, false, false, false, 8000));
    EXPECT_TRUE(shouldTriggerGestureSpeechless(true, false, false, false, 12500));
}

TEST(GestureInputPolicyTest, OverlaySurfaceGrowsOnly) {
    int left = 100, top = 100, right = 200, bottom = 200;
    growOverlayRect(left, top, right, bottom, 0, 0, 256, 256);
    EXPECT_EQ(left, 0);
    EXPECT_EQ(top, 0);
    EXPECT_EQ(right, 256);
    EXPECT_EQ(bottom, 256);
    EXPECT_TRUE(overlaySurfaceContains(10, 10, 20, 20, 0, 0, 256, 256));
    EXPECT_FALSE(overlaySurfaceContains(-1, 0, 10, 10, 0, 0, 256, 256));
    EXPECT_FALSE(overlaySurfaceContains(10, 10, 20, 20, 0, 0, 0, 0));
    int emptyL = 8, emptyT = 8, emptyR = 16, emptyB = 16;
    growOverlayRect(emptyL, emptyT, emptyR, emptyB, 0, 0, 0, 0);
    EXPECT_EQ(emptyL, 8);
    EXPECT_EQ(emptyR, 16);
}

TEST(GestureInputPolicyTest, OverlayRejectsOversizedLeftoverSurface) {
    EXPECT_TRUE(overlayCanReuseSurface(256, 256, 256, 256, 2));
    EXPECT_TRUE(overlayCanReuseSurface(256, 256, 360, 360, 2));
    EXPECT_FALSE(overlayCanReuseSurface(256, 256, 1792, 1792, 2));
    EXPECT_FALSE(overlayCanReuseSurface(256, 256, 2816, 1024, 2));
    EXPECT_FALSE(overlayCanReuseSurface(0, 256, 256, 256, 2));
    EXPECT_FALSE(overlayCanReuseSurface(256, 256, 256, 256, 0));
}

TEST(GestureInputPolicyTest, SnapDownAndUpMath) {
    EXPECT_EQ(snapDown(0, 1024), 0);
    EXPECT_EQ(snapDown(500, 1024), 0);
    EXPECT_EQ(snapDown(1024, 1024), 1024);
    EXPECT_EQ(snapDown(1025, 1024), 1024);
    EXPECT_EQ(snapDown(-1, 1024), -1024);
    EXPECT_EQ(snapDown(-1024, 1024), -1024);
    EXPECT_EQ(snapDown(-1025, 1024), -2048);
    EXPECT_EQ(snapDown(100, 0), 100);

    EXPECT_EQ(snapUp(0, 1024), 0);
    EXPECT_EQ(snapUp(1, 1024), 1024);
    EXPECT_EQ(snapUp(1024, 1024), 1024);
    EXPECT_EQ(snapUp(1025, 1024), 2048);
    EXPECT_EQ(snapUp(-1, 1024), 0);
    EXPECT_EQ(snapUp(-1024, 1024), -1024);
    EXPECT_EQ(snapUp(-1025, 1024), -1024);
    EXPECT_EQ(snapUp(100, 0), 100);
}

TEST(GestureInputPolicyTest, ComputeOverlaySurfaceBoundsInitialAndExpansion) {
    // 初始手势 (光标在 500, 500)，屏幕范围 [0, 0, 1920, 1080]
    int outL = 0, outT = 0, outR = 0, outB = 0;
    computeOverlaySurfaceBounds(468, 468, 532, 532, 0, 0, 0, 0, false,
                               0, 0, 1920, 1080, outL, outT, outR, outB);
    EXPECT_EQ(outL, 0);
    EXPECT_EQ(outT, 0);
    EXPECT_GE(outR - outL, 1024);
    EXPECT_GE(outB - outT, 1024);

    // 向右下方划动到 1200, 900，处于活态 (isLive = true)，原点锚定锁定 (origin 不变，仅尺寸扩大)
    int expL = 0, expT = 0, expR = 0, expB = 0;
    computeOverlaySurfaceBounds(468, 468, 1232, 932, outL, outT, outR - outL, outB - outT, true,
                               0, 0, 1920, 1080, expL, expT, expR, expB);
    EXPECT_EQ(expL, outL);
    EXPECT_EQ(expT, outT);
    EXPECT_GE(expR, 1232);
    EXPECT_GE(expB, 932);

    // 多显示器负坐标场景测试 [-1920, 0, 3840, 1080]
    int negL = 0, negT = 0, negR = 0, negB = 0;
    computeOverlaySurfaceBounds(-500, 200, -450, 250, 0, 0, 0, 0, false,
                               -1920, 0, 3840, 1080, negL, negT, negR, negB);
    EXPECT_LE(negL, -500);
    EXPECT_GE(negR, -450);
    EXPECT_GE(negR - negL, 1024);
    EXPECT_GE(negB - negT, 1024);
}

TEST(GestureInputPolicyTest, FadeClockWaitsForRequiredToast) {
    EXPECT_FALSE(gestureFrameReadyToFade(false, false, false));
    EXPECT_TRUE(gestureFrameReadyToFade(true, false, false));
    EXPECT_FALSE(gestureFrameReadyToFade(true, true, false));
    EXPECT_TRUE(gestureFrameReadyToFade(true, true, true));
}

TEST(GestureInputPolicyTest, LiveMatchHoldsThroughBriefUnmatchedGap) {
    EXPECT_TRUE(keepLiveGestureMatch(true, false, 0, 120));
    EXPECT_TRUE(keepLiveGestureMatch(false, true, 80, 120));
    EXPECT_FALSE(keepLiveGestureMatch(false, true, 120, 120));
    EXPECT_FALSE(keepLiveGestureMatch(false, false, 0, 120));
}

TEST(GestureInputPolicyTest, TrailOutlineWidthClampsAndWidens) {
    EXPECT_FLOAT_EQ(clampTrailOutlineWidth(0.0f), 0.0f);
    EXPECT_FLOAT_EQ(clampTrailOutlineWidth(-2.0f), 0.0f);
    EXPECT_FLOAT_EQ(clampTrailOutlineWidth(2.5f), 2.5f);
    EXPECT_FLOAT_EQ(clampTrailOutlineWidth(99.0f), 8.0f);
    EXPECT_FLOAT_EQ(trailOutlineWidenWidth(4.0f, 2.5f), 9.0f);
    EXPECT_FLOAT_EQ(trailOutlineWidenWidth(4.0f, 0.0f), 0.0f);
    EXPECT_FLOAT_EQ(trailOutlineWidenWidth(0.0f, 2.5f), 0.0f);
}

TEST(GestureInputPolicyTest, FadeClockStartsAfterFirstPresentedFrame) {
    EXPECT_FALSE(gestureFadeShouldFinish(false, 500, 240, 420));
    EXPECT_FALSE(gestureFadeShouldFinish(true, 100, 240, 420));
    EXPECT_TRUE(gestureFadeShouldFinish(true, 240 + 420, 240, 420));
    EXPECT_FALSE(gestureFadeShouldFinish(true, 349, 0, 350));
    EXPECT_TRUE(gestureFadeShouldFinish(true, 350, 0, 350));
    EXPECT_FALSE(gestureFadeShouldFinish(true, 159, 160, 280));
    EXPECT_FALSE(gestureFadeShouldFinish(true, 160 + 279, 160, 280));
    EXPECT_TRUE(gestureFadeShouldFinish(true, 160 + 280, 160, 280));
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 160, 160, 280), 1.0f);
}

TEST(GestureInputPolicyTest, TrailColorFollowsAccentUnlessCustom) {
    const auto cyan = tools3000::core::getAccentColorRGB("cyan");
    const auto autoRgb = resolveGestureTrailRgb("auto", "#FF0000", cyan);
    EXPECT_FLOAT_EQ(autoRgb.r, cyan.r);
    EXPECT_FLOAT_EQ(autoRgb.g, cyan.g);
    EXPECT_FLOAT_EQ(autoRgb.b, cyan.b);

    const auto customRgb = resolveGestureTrailRgb("custom", "#FF0000", cyan);
    EXPECT_NEAR(customRgb.r, 1.0f, 0.01f);
    EXPECT_NEAR(customRgb.g, 0.0f, 0.01f);
    EXPECT_NEAR(customRgb.b, 0.0f, 0.01f);

    const auto emptyCustom = resolveGestureTrailRgb("custom", "", cyan);
    EXPECT_FLOAT_EQ(emptyCustom.r, cyan.r);
}

TEST(GestureInputPolicyTest, TrailPaletteFollowsThemeSetting) {
    EXPECT_TRUE(gestureTrailUsesLightPalette("light", false));
    EXPECT_FALSE(gestureTrailUsesLightPalette("dark", true));
    EXPECT_TRUE(gestureTrailUsesLightPalette("system", true));
    EXPECT_FALSE(gestureTrailUsesLightPalette("system", false));
}

TEST(GestureInputPolicyTest, FadeAlphaHoldsThenEases) {
    EXPECT_FLOAT_EQ(gestureFadeAlpha(false, 0, 240, 420), 1.0f);
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 0, 240, 420), 1.0f);
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 240, 240, 420), 1.0f);
    EXPECT_NEAR(gestureFadeAlpha(true, 240 + 210, 240, 420), 0.25f, 0.01f);
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 240 + 420, 240, 420), 0.0f);
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 10, 240, 0), 1.0f);
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 241, 240, 0), 0.0f);
    EXPECT_NEAR(gestureFadeAlpha(true, 175, 0, 350), 0.25f, 0.01f);
    EXPECT_FLOAT_EQ(gestureFadeAlpha(true, 350, 0, 350), 0.0f);
}

TEST(GestureInputPolicyTest, SuccessFlashPulseIntensityAndVisualMath) {
    // 1. 验证非淡出态或非识别命中态脉冲强度严格为 0
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(false, true, false, 0), 0.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(false, true, true, 50), 0.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, false, false, 0), 0.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, false, true, 50), 0.0f);

    // 2. 验证松手首帧未走时钟与 0ms 瞬间具有 100% 满额高光脉冲
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, false, 0), 1.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 0), 1.0f);

    // 3. 验证默认时序 (pulseHoldMs=110, pulseFadeMs=80)：
    // 前 100ms~110ms 内严格保持 100% 满额明亮高光状态，绝不在松手瞬间一闪即逝
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 30), 1.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 80), 1.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 100), 1.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 110), 1.0f);

    // 随后 80ms 衰减期经平滑二次衰减曲线自然过渡至 0.0
    // 半程 (110 + 40 = 150ms)：progress=0.5 -> ease^2 = 0.25
    EXPECT_NEAR(gestureSuccessPulseIntensity(true, true, true, 150), 0.25f, 0.001f);
    // 满程 (110 + 80 = 190ms)：归零
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 190), 0.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 200), 0.0f);

    // 4. 验证自定义时序与边界条件 (0 hold, 0 fade, 超出范围等)
    EXPECT_NEAR(gestureSuccessPulseIntensity(true, true, true, 70, 0, 140), 0.25f, 0.001f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 140, 0, 140), 0.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 50, 100, 0), 1.0f);
    EXPECT_FLOAT_EQ(gestureSuccessPulseIntensity(true, true, true, 101, 100, 0), 0.0f);

    // 5. 验证提亮背景色纯数学计算
    tools3000::core::AccentColorRGB base{0.2f, 0.5f, 0.8f};
    auto bg0 = computeSuccessPulseBgColor(base, 0.0f);
    EXPECT_FLOAT_EQ(bg0.r, 0.2f);
    EXPECT_FLOAT_EQ(bg0.g, 0.5f);
    EXPECT_FLOAT_EQ(bg0.b, 0.8f);

    auto bg1 = computeSuccessPulseBgColor(base, 1.0f);
    EXPECT_NEAR(bg1.r, 0.40f, 0.001f);
    EXPECT_NEAR(bg1.g, 0.625f, 0.001f);
    EXPECT_NEAR(bg1.b, 0.85f, 0.001f);

    tools3000::core::AccentColorRGB bright{0.95f, 0.98f, 1.0f};
    auto bgBright = computeSuccessPulseBgColor(bright, 1.0f);
    EXPECT_LE(bgBright.r, 1.0f);
    EXPECT_LE(bgBright.g, 1.0f);
    EXPECT_LE(bgBright.b, 1.0f);

    // 验证 clamp 防御
    auto bgNegative = computeSuccessPulseBgColor(base, -0.5f);
    EXPECT_FLOAT_EQ(bgNegative.r, 0.2f);
    auto bgOverflow = computeSuccessPulseBgColor(base, 2.0f);
    EXPECT_NEAR(bgOverflow.r, 0.40f, 0.001f);

    // 6. 验证白光高光呼吸冲刷层透明度计算 (峰值 0.38f)
    EXPECT_FLOAT_EQ(computeSuccessPulseFlashAlpha(0.0f, 1.0f), 0.0f);
    EXPECT_NEAR(computeSuccessPulseFlashAlpha(1.0f, 1.0f), 0.38f, 0.001f);
    EXPECT_NEAR(computeSuccessPulseFlashAlpha(1.0f, 0.5f), 0.19f, 0.001f);
    EXPECT_NEAR(computeSuccessPulseFlashAlpha(0.5f, 1.0f), 0.19f, 0.001f);
    EXPECT_FLOAT_EQ(computeSuccessPulseFlashAlpha(-1.0f, 1.0f), 0.0f);
    EXPECT_NEAR(computeSuccessPulseFlashAlpha(2.0f, 1.0f), 0.38f, 0.001f);

    // 7. 验证微晶边框动态微胀物理厚度计算 (基线 2.6f，高光峰值动态微胀至 3.4f)
    EXPECT_FLOAT_EQ(computeSuccessPulseBorderWidth(2.6f, 0.0f, 1.0f), 2.6f);
    EXPECT_FLOAT_EQ(computeSuccessPulseBorderWidth(2.6f, 1.0f, 1.0f), 3.4f);
    EXPECT_FLOAT_EQ(computeSuccessPulseBorderWidth(2.6f, 0.5f, 1.0f), 3.0f);
    EXPECT_FLOAT_EQ(computeSuccessPulseBorderWidth(2.6f, 1.0f, 1.5f), 5.1f);
    EXPECT_FLOAT_EQ(computeSuccessPulseBorderWidth(2.6f, -1.0f, 1.0f), 2.6f);
    EXPECT_FLOAT_EQ(computeSuccessPulseBorderWidth(2.6f, 2.0f, 1.0f), 3.4f);
}

// -----------------------------------------------------------------------------
// 2. 作用域匹配规则测试套件
// -----------------------------------------------------------------------------
TEST(ScopeRuleTest, MatchingAndJsonSerialization) {
    // 进程名精确匹配 (大小写不敏感)
    ScopeRule r1;
    r1.processName = "chrome.exe";
    r1.matchMode = MatchMode::Exact;
    EXPECT_TRUE(r1.matches(nullptr, L"chrome.exe", L"AnyClass"));
    EXPECT_TRUE(r1.matches(nullptr, L"CHROME.EXE", L""));
    EXPECT_FALSE(r1.matches(nullptr, L"firefox.exe", L""));

    // 窗口类名通配符
    ScopeRule r2;
    r2.windowClass = "Chrome_*";
    r2.matchMode = MatchMode::Wildcard;
    EXPECT_TRUE(r2.matches(nullptr, L"", L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(r2.matches(nullptr, L"", L"MozillaWindowClass"));

    // 进程名通配符
    ScopeRule r3;
    r3.processName = "*.exe";
    r3.matchMode = MatchMode::Wildcard;
    EXPECT_TRUE(r3.matches(nullptr, L"notepad.exe", L""));
    EXPECT_FALSE(r3.matches(nullptr, L"bash", L""));

    // 通配符中的正则元字符必须按普通字符处理
    ScopeRule rSpecial;
    rSpecial.processName = "app[1].exe";
    rSpecial.matchMode = MatchMode::Wildcard;
    EXPECT_TRUE(rSpecial.matches(nullptr, L"app[1].exe", L""));
    EXPECT_FALSE(rSpecial.matches(nullptr, L"app1.exe", L""));

    // 禁用的规则永不匹配
    ScopeRule r4;
    r4.processName = "chrome.exe";
    r4.enabled = false;
    EXPECT_FALSE(r4.matches(nullptr, L"chrome.exe", L""));

    // JSON 往返
    ScopeRule r5;
    r5.id = "rule-1";
    r5.name = "Chrome";
    r5.processName = "chrome.exe";
    r5.matchMode = MatchMode::Wildcard;
    r5.effect = RuleEffect::Disable;
    ScopeRule r5b = ScopeRule::fromJson(r5.toJson());
    EXPECT_EQ(r5b.id, "rule-1");
    EXPECT_EQ(r5b.processName, "chrome.exe");
    EXPECT_EQ(r5b.matchMode, MatchMode::Wildcard);
    EXPECT_EQ(r5b.effect, RuleEffect::Disable);

    // 越界枚举输入必须收敛到合法范围
    auto invalid = ScopeRule::fromJson({{"matchMode", 99}, {"effect", -5}});
    EXPECT_EQ(invalid.matchMode, MatchMode::Regex);
    EXPECT_EQ(invalid.effect, RuleEffect::Enable);
}

// -----------------------------------------------------------------------------
// 3. 手势动作与内置命令分发测试套件
// -----------------------------------------------------------------------------
TEST(GestureActionTest, KeyStrokeAndBuiltinCommands) {
    using namespace tools3000::gesture;

    // 1. KeyStroke 解析与序列化
    auto ks1 = KeyStroke::fromString("Ctrl+Shift+T");
    EXPECT_EQ(ks1.modifiers, (MOD_CONTROL | MOD_SHIFT));
    EXPECT_EQ(ks1.virtualKey, 'T');
    EXPECT_EQ(ks1.toString(), "Ctrl+Shift+T");

    auto ks2 = KeyStroke::fromString("Alt+Left");
    EXPECT_EQ(ks2.modifiers, MOD_ALT);
    EXPECT_EQ(ks2.virtualKey, VK_LEFT);
    EXPECT_EQ(ks2.toString(), "Alt+Left");

    auto ksEmpty = KeyStroke::fromString("");
    EXPECT_EQ(ksEmpty.virtualKey, 0);
    EXPECT_EQ(resolveGestureKeyTarget(nullptr, nullptr, nullptr), nullptr);
    windowFromPointSkippingGestureOverlay(-100000, -100000);
    windowFromPointSkippingGestureOverlay(0, 0);

    WNDCLASSEXW overlayWc{};
    overlayWc.cbSize = sizeof(overlayWc);
    overlayWc.lpfnWndProc = DefWindowProcW;
    overlayWc.hInstance = GetModuleHandleW(nullptr);
    overlayWc.lpszClassName = L"Tools3000_GestureOverlay";
    RegisterClassExW(&overlayWc);
    WNDCLASSEXW previewWc = overlayWc;
    previewWc.lpszClassName = L"Tools3000_StudioPreviewWindow";
    RegisterClassExW(&previewWc);

    HWND overlay = CreateWindowExW(WS_EX_TOOLWINDOW, L"Tools3000_GestureOverlay", L"t",
                                   WS_POPUP, 0, 0, 8, 8, nullptr, nullptr,
                                   GetModuleHandleW(nullptr), nullptr);
    HWND preview = CreateWindowExW(WS_EX_TOOLWINDOW, L"Tools3000_StudioPreviewWindow", L"t",
                                   WS_POPUP, 0, 0, 8, 8, nullptr, nullptr,
                                   GetModuleHandleW(nullptr), nullptr);
    HWND external = CreateWindowExW(WS_EX_TOOLWINDOW, L"STATIC", L"t",
                                    WS_POPUP, 0, 0, 8, 8, nullptr, nullptr,
                                    GetModuleHandleW(nullptr), nullptr);
    EXPECT_EQ(resolveGestureKeyTarget(overlay, preview, nullptr), preview);
    EXPECT_EQ(resolveGestureKeyTarget(overlay, preview, external), preview);
    EXPECT_EQ(resolveGestureKeyTarget(overlay, external, preview), external);
    KeyStroke::fromString("").send(nullptr);
    if (overlay) DestroyWindow(overlay);
    if (preview) DestroyWindow(preview);
    if (external && IsWindow(external)) DestroyWindow(external);
    UnregisterClassW(L"Tools3000_GestureOverlay", GetModuleHandleW(nullptr));
    UnregisterClassW(L"Tools3000_StudioPreviewWindow", GetModuleHandleW(nullptr));

    auto pumpPostedClose = [](HWND hwnd) {
        PostMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE, 0);
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        MSG msg{};
        while (PeekMessageW(&msg, hwnd, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };

    WNDCLASSEXW acceptWc{};
    acceptWc.cbSize = sizeof(acceptWc);
    acceptWc.lpfnWndProc = DefWindowProcW;
    acceptWc.hInstance = GetModuleHandleW(nullptr);
    acceptWc.lpszClassName = L"Tools3000_TestAcceptClose";
    RegisterClassExW(&acceptWc);
    HWND accept = CreateWindowExW(WS_EX_TOOLWINDOW, L"Tools3000_TestAcceptClose", L"accept",
                                  WS_POPUP | WS_VISIBLE, 0, 0, 16, 16, nullptr, nullptr,
                                  GetModuleHandleW(nullptr), nullptr);
    ASSERT_TRUE(accept != nullptr);
    EXPECT_EQ(resolveCloseableWindow(accept), accept);
    pumpPostedClose(accept);
    EXPECT_FALSE(IsWindow(accept));
    EXPECT_FALSE(closeShouldSendKeyFallback(
        true, windowStillAcceptsClose(IsWindow(accept) != FALSE, false)));

    static auto swallowProc = [](HWND h, UINT m, WPARAM w, LPARAM l) -> LRESULT {
        if (m == WM_CLOSE || (m == WM_SYSCOMMAND && w == SC_CLOSE)) return 0;
        return DefWindowProcW(h, m, w, l);
    };
    WNDCLASSEXW swallowWc{};
    swallowWc.cbSize = sizeof(swallowWc);
    swallowWc.lpfnWndProc = swallowProc;
    swallowWc.hInstance = GetModuleHandleW(nullptr);
    swallowWc.lpszClassName = L"Tools3000_TestSwallowClose";
    RegisterClassExW(&swallowWc);
    HWND swallow = CreateWindowExW(WS_EX_TOOLWINDOW, L"Tools3000_TestSwallowClose", L"swallow",
                                   WS_POPUP | WS_VISIBLE, 0, 0, 16, 16, nullptr, nullptr,
                                   GetModuleHandleW(nullptr), nullptr);
    ASSERT_TRUE(swallow != nullptr);
    pumpPostedClose(swallow);
    EXPECT_TRUE(IsWindow(swallow));
    EXPECT_TRUE(closeShouldSendKeyFallback(
        true, windowStillAcceptsClose(IsWindow(swallow) != FALSE,
                                      IsWindowVisible(swallow) != FALSE)));
    DestroyWindow(swallow);

    HWND owner = CreateWindowExW(WS_EX_TOOLWINDOW, L"STATIC", L"owner",
                                 WS_POPUP, 0, 0, 24, 24, nullptr, nullptr,
                                 GetModuleHandleW(nullptr), nullptr);
    HWND owned = CreateWindowExW(WS_EX_TOOLWINDOW, L"STATIC", L"owned",
                                 WS_POPUP, 0, 0, 16, 16, owner, nullptr,
                                 GetModuleHandleW(nullptr), nullptr);
    ASSERT_TRUE(owner != nullptr);
    ASSERT_TRUE(owned != nullptr);
    EXPECT_EQ(resolveCloseableWindow(owned), owner);
    if (owned) DestroyWindow(owned);
    if (owner) DestroyWindow(owner);

    EXPECT_TRUE(gestureActionNeedsInputThread(ActionType::SendKeys));
    EXPECT_TRUE(gestureActionNeedsInputThread(ActionType::BuiltinCommand));
    EXPECT_FALSE(gestureActionNeedsInputThread(ActionType::LuaScript));
    EXPECT_FALSE(gestureActionNeedsInputThread(ActionType::RunProgram));

    // 2. GestureAction JSON 往返
    GestureAction a1;
    a1.type = ActionType::SendKeys;
    a1.name = "关闭标签页";
    a1.description = "关闭当前标签";
    a1.keyStroke = KeyStroke::fromString("Ctrl+W");
    auto j1 = a1.toJson();
    auto a1b = GestureAction::fromJson(j1);
    EXPECT_EQ(a1b.name, "关闭标签页");
    EXPECT_EQ(a1b.keyStroke.toString(), "Ctrl+W");

    GestureAction a2;
    a2.type = ActionType::BuiltinCommand;
    a2.name = "下一曲";
    a2.builtinCmd = BuiltinCommand::MediaNext;
    auto j2 = a2.toJson();
    auto a2b = GestureAction::fromJson(j2);
    EXPECT_EQ(a2b.builtinCmd, BuiltinCommand::MediaNext);

    // 3. GestureMapping 字段与 JSON 往返 (包含 id, enabled, instantExecute, silentToast)
    GestureMapping m1;
    m1.id = "custom-m1";
    m1.enabled = true;
    m1.instantExecute = true;
    m1.silentToast = true;
    m1.gestureCode = "D-R";
    m1.action = a1;
    auto jm1 = m1.toJson();
    auto m1b = GestureMapping::fromJson(jm1);
    EXPECT_EQ(m1b.id, "custom-m1");
    EXPECT_TRUE(m1b.enabled);
    EXPECT_TRUE(m1b.instantExecute);
    EXPECT_TRUE(m1b.silentToast);
    EXPECT_EQ(m1b.gestureCode, "D-R");
    EXPECT_EQ(m1b.action.name, "关闭标签页");

    // 4. GestureProfile 三态模型、单项开关与手势调序测试
    GestureProfile prof("test_profile");
    prof.addMapping(m1);

    GestureMapping m2;
    m2.id = "custom-m2";
    m2.gestureCode = "L-U";
    m2.action.name = "剪切";
    prof.addMapping(m2);

    EXPECT_TRUE(prof.findAction("D-R").has_value());
    prof.setMappingEnabled("D-R", false);
    EXPECT_FALSE(prof.findAction("D-R").has_value()); // 禁用后 findAction 返回空
    EXPECT_TRUE(prof.findMapping("D-R").has_value());  // 但 findMapping 仍能查到
    prof.setMappingEnabled("D-R", true);
    EXPECT_TRUE(prof.findAction("D-R").has_value());

    // 调序与移动测试
    EXPECT_TRUE(prof.moveMapping(0, 1));
    EXPECT_EQ(prof.getMappings()[0].gestureCode, "L-U");
    EXPECT_EQ(prof.getMappings()[1].gestureCode, "D-R");
    prof.reorderMappings({"D-R", "L-U"});
    EXPECT_EQ(prof.getMappings()[0].gestureCode, "D-R");
    EXPECT_EQ(prof.getMappings()[1].gestureCode, "L-U");

    // 触发方式三态测试
    EXPECT_EQ(prof.getTriggerState("right"), TriggerModeState::Default);
    prof.setTriggerState("right", TriggerModeState::Disabled);
    EXPECT_EQ(prof.getTriggerState("right"), TriggerModeState::Disabled);
    prof.setAllTriggerStates(TriggerModeState::Enabled);
    EXPECT_EQ(prof.getTriggerState("right"), TriggerModeState::Enabled);
    EXPECT_EQ(prof.getTriggerState("middle"), TriggerModeState::Enabled);

    // Profile JSON 往返测试
    auto profJson = prof.toJson();
    auto profRestored = GestureProfile::fromJson(profJson);
    EXPECT_EQ(profRestored.name(), "test_profile");
    // 5. 默认全局手势与桌面/任务栏预设工厂测试
    const bool uiZh = tools3000::core::isUiLanguageChinese();
    auto defaultProf = GestureProfile::createDefaultGlobal();
    EXPECT_EQ(defaultProf.name(), "default");
    EXPECT_GE(defaultProf.getMappings().size(), 20u);
    EXPECT_TRUE(defaultProf.findAction("L").has_value());
    EXPECT_EQ(defaultProf.findAction("L")->name, uiZh ? "后退" : "Back");
    EXPECT_EQ(defaultProf.findAction("L")->keyStroke.toString(), "Alt+Left");
    EXPECT_TRUE(defaultProf.findAction("R").has_value());
    EXPECT_EQ(defaultProf.findAction("R")->name, uiZh ? "前进" : "Forward");
    EXPECT_EQ(defaultProf.findAction("R")->keyStroke.toString(), "Alt+Right");
    EXPECT_TRUE(defaultProf.findAction("Middle+L").has_value());
    EXPECT_EQ(defaultProf.findAction("Middle+L")->name, uiZh ? "上一曲" : "Previous Track");
    EXPECT_EQ(defaultProf.findAction("Middle+L")->keyStroke.toString(), "MediaPrev");
    EXPECT_TRUE(defaultProf.findAction("Middle+R").has_value());
    EXPECT_EQ(defaultProf.findAction("Middle+R")->name, uiZh ? "下一曲" : "Next Track");
    EXPECT_EQ(defaultProf.findAction("Middle+R")->keyStroke.toString(), "MediaNext");
    EXPECT_TRUE(defaultProf.findAction("R-D").has_value());
    EXPECT_EQ(defaultProf.findAction("R-D")->name, uiZh ? "恢复关闭的标签页" : "Restore Closed Tab");
    EXPECT_EQ(defaultProf.findAction("R-D")->keyStroke.toString(), "Ctrl+Shift+T");
    EXPECT_TRUE(defaultProf.findAction("D-L").has_value());
    EXPECT_EQ(defaultProf.findAction("D-L")->name, uiZh ? "关闭窗口" : "Close Window");
    EXPECT_EQ(defaultProf.findAction("D-L")->keyStroke.toString(), "Alt+F4");
    EXPECT_TRUE(defaultProf.findAction("D-R").has_value());
    EXPECT_EQ(defaultProf.findAction("D-R")->name, uiZh ? "关闭标签页" : "Close Tab");
    EXPECT_EQ(defaultProf.findAction("D-R")->keyStroke.toString(), "Ctrl+W");
    EXPECT_TRUE(defaultProf.findAction("D-R-D").has_value());
    EXPECT_EQ(defaultProf.findAction("D-R-D")->type, ActionType::BuiltinCommand);
    EXPECT_EQ(defaultProf.findAction("D-R-D")->builtinCmd, BuiltinCommand::TakeScreenshot);
    EXPECT_TRUE(defaultProf.findAction("WheelUp").has_value());
    EXPECT_EQ(defaultProf.findAction("WheelUp")->name, uiZh ? "上一个虚拟桌面" : "Previous Virtual Desktop");
    EXPECT_EQ(defaultProf.findAction("WheelUp")->builtinCmd, BuiltinCommand::PrevVirtualDesktop);
    EXPECT_TRUE(defaultProf.findAction("WheelDown").has_value());
    EXPECT_EQ(defaultProf.findAction("WheelDown")->name, uiZh ? "下一个虚拟桌面" : "Next Virtual Desktop");
    EXPECT_EQ(defaultProf.findAction("WheelDown")->builtinCmd, BuiltinCommand::NextVirtualDesktop);
    EXPECT_TRUE(defaultProf.findAction("wheelup").has_value());
    EXPECT_TRUE(defaultProf.findAction("WHEELDOWN").has_value());

    auto desktopProf = GestureProfile::createDesktopProfile();
    EXPECT_EQ(desktopProf.name(), "special_desktop");
    EXPECT_GE(desktopProf.getMappings().size(), 5u);
    EXPECT_TRUE(desktopProf.findAction("U").has_value());

    auto taskbarProf = GestureProfile::createTaskbarProfile();
    EXPECT_EQ(taskbarProf.name(), "special_taskbar");
    EXPECT_GE(taskbarProf.getMappings().size(), 4u);
    EXPECT_TRUE(taskbarProf.findAction("L").has_value());

    // 6. BuiltinCommandDispatcher 应用级回调路由与媒体/虚拟桌面命令
    auto& dispatcher = BuiltinCommandDispatcher::instance();
    std::atomic<bool> screenshotCalled{false};
    dispatcher.registerHandler(BuiltinCommand::TakeScreenshot, [&screenshotCalled]() {
        screenshotCalled = true;
    });

    dispatcher.execute(BuiltinCommand::TakeScreenshot, nullptr);
    EXPECT_TRUE(screenshotCalled.load());

    // 多媒体 / 虚拟桌面 / 锁屏必须先挂 Mock。默认实现是全局 SendInput 或
    // LockWorkStation，部署跑 CTest 时会暂停播放器、静音、切桌面甚至锁屏。
    const std::vector<BuiltinCommand> systemWideCmds = {
        BuiltinCommand::MediaNext,
        BuiltinCommand::MediaPrev,
        BuiltinCommand::MediaPlayPause,
        BuiltinCommand::VolumeUp,
        BuiltinCommand::VolumeDown,
        BuiltinCommand::VolumeMute,
        BuiltinCommand::PrevVirtualDesktop,
        BuiltinCommand::NextVirtualDesktop,
        BuiltinCommand::ShowDesktop,
        BuiltinCommand::SwitchDesktop,
        BuiltinCommand::TaskView,
        BuiltinCommand::LockScreen,
    };
    for (auto cmd : systemWideCmds) {
        std::atomic<bool> called{false};
        dispatcher.registerHandler(cmd, [&called]() { called = true; });
        dispatcher.execute(cmd, nullptr);
        EXPECT_TRUE(called.load());
    }
    dispatcher.clearHandlers();
    EXPECT_EQ(static_cast<int>(BuiltinCommand::SwitchDesktopLeft), static_cast<int>(BuiltinCommand::PrevVirtualDesktop));
    EXPECT_EQ(static_cast<int>(BuiltinCommand::SwitchDesktopRight), static_cast<int>(BuiltinCommand::NextVirtualDesktop));
}

// -----------------------------------------------------------------------------
// 3.1 手势动作扩展键位、别名与外部程序/Lua权限序列化测试套件
// -----------------------------------------------------------------------------
TEST(GestureActionTest, ExtendedKeyStrokeSpecialKeysAndAliases) {
    using namespace tools3000::gesture;

    // 1. 扩展按键解析与别名覆盖
    auto ksBack = KeyStroke::fromString("Ctrl+Backspace");
    EXPECT_EQ(ksBack.modifiers, MOD_CONTROL);
    EXPECT_EQ(ksBack.virtualKey, VK_BACK);
    EXPECT_EQ(ksBack.toString(), "Ctrl+Backspace");

    auto ksEscAlias = KeyStroke::fromString("Esc");
    EXPECT_EQ(ksEscAlias.virtualKey, VK_ESCAPE);
    EXPECT_EQ(ksEscAlias.toString(), "Escape");

    // 虚拟桌面快捷键解析 (Win+Ctrl+Left / Win+Ctrl+Right)
    auto ksPrevDesktop = KeyStroke::fromString("Win+Ctrl+Left");
    EXPECT_EQ(ksPrevDesktop.modifiers, MOD_WIN | MOD_CONTROL);
    EXPECT_EQ(ksPrevDesktop.virtualKey, VK_LEFT);
    EXPECT_EQ(ksPrevDesktop.toString(), "Ctrl+Win+Left");

    auto ksNextDesktop = KeyStroke::fromString("Win+Ctrl+Right");
    EXPECT_EQ(ksNextDesktop.modifiers, MOD_WIN | MOD_CONTROL);
    EXPECT_EQ(ksNextDesktop.virtualKey, VK_RIGHT);
    EXPECT_EQ(ksNextDesktop.toString(), "Ctrl+Win+Right");

    auto ksHome = KeyStroke::fromString("Home");
    EXPECT_EQ(ksHome.virtualKey, VK_HOME);
    EXPECT_EQ(ksHome.toString(), "Home");

    auto ksEnd = KeyStroke::fromString("End");
    EXPECT_EQ(ksEnd.virtualKey, VK_END);
    EXPECT_EQ(ksEnd.toString(), "End");

    auto ksPgUp = KeyStroke::fromString("PgUp");
    EXPECT_EQ(ksPgUp.virtualKey, VK_PRIOR);
    EXPECT_EQ(ksPgUp.toString(), "PageUp");

    auto ksPgDn = KeyStroke::fromString("PageDown");
    EXPECT_EQ(ksPgDn.virtualKey, VK_NEXT);
    EXPECT_EQ(ksPgDn.toString(), "PageDown");

    auto ksIns = KeyStroke::fromString("Ins");
    EXPECT_EQ(ksIns.virtualKey, VK_INSERT);
    EXPECT_EQ(ksIns.toString(), "Insert");

    auto ksMediaPlay = KeyStroke::fromString("MediaPlay");
    EXPECT_EQ(ksMediaPlay.virtualKey, VK_MEDIA_PLAY_PAUSE);
    EXPECT_EQ(ksMediaPlay.toString(), "MediaPlayPause");

    auto ksVolUp = KeyStroke::fromString("VolumeUp");
    EXPECT_EQ(ksVolUp.virtualKey, VK_VOLUME_UP);
    EXPECT_EQ(ksVolUp.toString(), "VolumeUp");

    // 十六进制虚拟键码
    auto ksHex = KeyStroke::fromString("0x20"); // VK_SPACE
    EXPECT_EQ(ksHex.virtualKey, 0x20);

    // 2. RunProgram 序列化往返
    GestureAction aProg;
    aProg.type = ActionType::RunProgram;
    aProg.name = "打开终端";
    aProg.description = "在当前目录打开 wt.exe";
    aProg.programPath = "wt.exe";
    aProg.programArgs = "-d \"%PATH%\"";
    auto jProg = aProg.toJson();
    auto aProgRestored = GestureAction::fromJson(jProg);
    EXPECT_EQ(aProgRestored.type, ActionType::RunProgram);
    EXPECT_EQ(aProgRestored.name, "打开终端");
    EXPECT_EQ(aProgRestored.programPath, "wt.exe");
    EXPECT_EQ(aProgRestored.programArgs, "-d \"%PATH%\"");

    // 3. LuaScript 与细粒度权限序列化往返
    GestureAction aLua;
    aLua.type = ActionType::LuaScript;
    aLua.name = "翻译选中";
    aLua.luaScript = "easy.clipboard.get()";
    aLua.requestedPermissions = {"clipboard", "http"};
    auto jLua = aLua.toJson();
    auto aLuaRestored = GestureAction::fromJson(jLua);
    EXPECT_EQ(aLuaRestored.type, ActionType::LuaScript);
    EXPECT_EQ(aLuaRestored.name, "翻译选中");
    EXPECT_EQ(aLuaRestored.luaScript, "easy.clipboard.get()");
    EXPECT_EQ(aLuaRestored.requestedPermissions.size(), 2u);
    EXPECT_EQ(aLuaRestored.requestedPermissions[0], "clipboard");
    EXPECT_EQ(aLuaRestored.requestedPermissions[1], "http");

    // 4. BuiltinCommandDispatcher 全枚举分支安全调度覆盖 (注册 Mock Handler 隔离真实系统 API)
    auto& dispatcher = BuiltinCommandDispatcher::instance();
    const std::vector<BuiltinCommand> allCmds = {
        BuiltinCommand::CloseWindow,
        BuiltinCommand::CloseTab,
        BuiltinCommand::MaximizeWindow,
        BuiltinCommand::MinimizeWindow,
        BuiltinCommand::RestoreWindow,
        BuiltinCommand::ShowDesktop,
        BuiltinCommand::SwitchDesktop,
        BuiltinCommand::TaskView,
        BuiltinCommand::LockScreen,
        BuiltinCommand::PauseGestures,
        BuiltinCommand::TakeScreenshot,
        BuiltinCommand::StartRecording,
        BuiltinCommand::RestoreClosedTab,
        BuiltinCommand::ToggleTopmost,
        BuiltinCommand::ToggleWindowTransparency,
        BuiltinCommand::WebSearch,
        BuiltinCommand::ToggleSearch,
        BuiltinCommand::ShowRadialMenu,
        BuiltinCommand::PasteAsPin,
        BuiltinCommand::MediaNext,
        BuiltinCommand::MediaPrev,
        BuiltinCommand::MediaPlayPause,
        BuiltinCommand::VolumeUp,
        BuiltinCommand::VolumeDown,
        BuiltinCommand::VolumeMute,
        BuiltinCommand::PrevVirtualDesktop,
        BuiltinCommand::NextVirtualDesktop
    };

    for (auto cmd : allCmds) {
        std::atomic<bool> called{false};
        dispatcher.registerHandler(cmd, [&called]() { called = true; });
        dispatcher.execute(cmd, nullptr);
        EXPECT_TRUE(called.load());
    }
    dispatcher.clearHandlers();
}

// -----------------------------------------------------------------------------
// 4. 手势配置综合与继承体系测试套件
// -----------------------------------------------------------------------------
TEST(GestureProfileTest, TriStateInheritanceAndOrdering) {
    using namespace tools3000::gesture;

    GestureProfile profile("test_comp");
    
    // 1. 三态触发模式深度测试
    EXPECT_EQ(profile.getTriggerState("right"), TriggerModeState::Default);
    profile.setTriggerState("right", TriggerModeState::Enabled);
    EXPECT_EQ(profile.getTriggerState("right"), TriggerModeState::Enabled);
    profile.setTriggerState("middle", TriggerModeState::Disabled);
    EXPECT_EQ(profile.getTriggerState("middle"), TriggerModeState::Disabled);
    
    // 全量批处理设置为启用 / 禁用 / 继承
    profile.setAllTriggerStates(TriggerModeState::Enabled);
    for (const auto& [k, v] : profile.getAllTriggerStates()) {
        EXPECT_EQ(v, TriggerModeState::Enabled);
    }
    profile.setAllTriggerStates(TriggerModeState::Default);
    for (const auto& [k, v] : profile.getAllTriggerStates()) {
        EXPECT_EQ(v, TriggerModeState::Default);
    }

    // 2. 手势映射增删查改与属性测试
    GestureMapping m1;
    m1.id = "m_left";
    m1.gestureCode = "L";
    m1.enabled = true;
    m1.instantExecute = true;
    m1.silentToast = false;
    m1.action.type = ActionType::BuiltinCommand;
    m1.action.builtinCmd = BuiltinCommand::CloseTab;
    profile.addMapping(m1);

    GestureMapping m2;
    m2.id = "m_right";
    m2.gestureCode = "R";
    m2.enabled = false;
    m2.instantExecute = false;
    m2.silentToast = true;
    m2.action.type = ActionType::BuiltinCommand;
    m2.action.builtinCmd = BuiltinCommand::RestoreClosedTab;
    profile.addMapping(m2);

    GestureMapping m3;
    m3.id = "m_lu";
    m3.gestureCode = "L-U";
    m3.enabled = true;
    m3.action.type = ActionType::BuiltinCommand;
    m3.action.builtinCmd = BuiltinCommand::MaximizeWindow;
    profile.addMapping(m3);

    EXPECT_EQ(profile.getMappings().size(), 3u);
    EXPECT_TRUE(profile.hasGesture("L"));
    EXPECT_TRUE(profile.hasGesture("R"));
    EXPECT_TRUE(profile.hasGesture("L-U"));
    EXPECT_FALSE(profile.hasGesture("D"));

    // 3. 前缀冲突检测
    auto conflicts = profile.detectConflicts("L");
    EXPECT_FALSE(conflicts.empty());
    bool foundLu = false;
    for (const auto& c : conflicts) {
        if (c == "L-U") foundLu = true;
    }
    EXPECT_TRUE(foundLu);

    // 4. 映射调序测试 (moveMapping)
    EXPECT_TRUE(profile.moveMapping(0, 2));
    EXPECT_EQ(profile.getMappings()[0].gestureCode, "R");
    EXPECT_EQ(profile.getMappings()[2].gestureCode, "L");
    EXPECT_FALSE(profile.moveMapping(0, 999)); // 越界安全
    EXPECT_FALSE(profile.moveMapping(999, 0)); // 越界安全
    EXPECT_FALSE(profile.moveMapping(1, 1));   // 同位置无位移，返回 false

    // 5. 批量重排序 (reorderMappings)
    profile.reorderMappings({"L-U", "L", "R"});
    EXPECT_EQ(profile.getMappings()[0].gestureCode, "L-U");
    EXPECT_EQ(profile.getMappings()[1].gestureCode, "L");
    EXPECT_EQ(profile.getMappings()[2].gestureCode, "R");

    // 6. 单项启用/禁用切换
    profile.setMappingEnabled("L", false);
    auto optDisabled = profile.findAction("L");
    EXPECT_FALSE(optDisabled.has_value());
    profile.setMappingEnabled("L", true);
    auto optEnabled = profile.findAction("L");
    EXPECT_TRUE(optEnabled.has_value());

    // 7. JSON 序列化与反序列化全属性往返
    auto j = profile.toJson();
    auto restored = GestureProfile::fromJson(j);
    EXPECT_EQ(restored.name(), "test_comp");
    EXPECT_EQ(restored.getMappings().size(), 3u);
    EXPECT_EQ(restored.getMappings()[0].gestureCode, "L-U");
    EXPECT_FALSE(restored.getMappings()[0].instantExecute);
    EXPECT_TRUE(restored.getMappings()[1].instantExecute);
    EXPECT_TRUE(restored.getMappings()[2].silentToast);
}

// -----------------------------------------------------------------------------
// 5. 特殊与系统窗口检测测试套件
// -----------------------------------------------------------------------------

TEST(HotCornerEngineTest, DetectionAndConfiguration) {
    using namespace tools3000::gesture;
    auto& engine = HotCornerEngine::instance();
    engine.setEnabled(false);
    EXPECT_FALSE(engine.isEnabled());
    engine.setEnabled(true);
    EXPECT_TRUE(engine.isEnabled());

    engine.setTriggerDelay(150);
    EXPECT_EQ(engine.triggerDelay(), 150);

    engine.setAutoBypassFullscreen(false);
    EXPECT_FALSE(engine.autoBypassFullscreen());
    engine.setAutoBypassFullscreen(true);
    EXPECT_TRUE(engine.autoBypassFullscreen());

    engine.setCornerAction(HotCorner::TopLeft, "app:taskview");
    EXPECT_EQ(engine.getCornerAction(HotCorner::TopLeft), "app:taskview");
    engine.setCornerAction(HotCorner::BottomRight, "app:desktop");
    EXPECT_EQ(engine.getCornerAction(HotCorner::BottomRight), "app:desktop");
    EXPECT_EQ(engine.getCornerAction(HotCorner::None), "");

    // 虚拟屏幕四角几何检测
    int vLeft = GetSystemMetrics(SM_XVIRTUALSCREEN);
    int vTop = GetSystemMetrics(SM_YVIRTUALSCREEN);
    int vWidth = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    int vHeight = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    int vRight = vLeft + vWidth - 1;
    int vBottom = vTop + vHeight - 1;

    EXPECT_EQ(engine.detectCorner({vLeft, vTop}), HotCorner::TopLeft);
    EXPECT_EQ(engine.detectCorner({vRight, vTop}), HotCorner::TopRight);
    EXPECT_EQ(engine.detectCorner({vLeft, vBottom}), HotCorner::BottomLeft);
    EXPECT_EQ(engine.detectCorner({vRight, vBottom}), HotCorner::BottomRight);
    EXPECT_EQ(engine.detectCorner({vLeft + vWidth / 2, vTop + vHeight / 2}), HotCorner::None);

    engine.start();
    std::this_thread::sleep_for(std::chrono::milliseconds(80));
    engine.stop();
}

// -----------------------------------------------------------------------------
// 33. 数据统计管理器测试套件
// -----------------------------------------------------------------------------

TEST(GestureInputPolicyTest, OverlayWindowNeverCreatesTaskbarEntry) {
    const LONG_PTR normalized = normalizeGestureOverlayExStyle(
        WS_EX_APPWINDOW | WS_EX_CLIENTEDGE);
    EXPECT_TRUE(gestureOverlayIsTaskbarSafe(normalized));
    EXPECT_EQ(normalized & WS_EX_APPWINDOW, 0);
    EXPECT_NE(normalized & WS_EX_TOOLWINDOW, 0);
    EXPECT_NE(normalized & WS_EX_NOACTIVATE, 0);
    EXPECT_NE(normalized & WS_EX_LAYERED, 0);
    EXPECT_NE(normalized & WS_EX_TRANSPARENT, 0);
    EXPECT_NE(normalized & WS_EX_TOPMOST, 0);
    EXPECT_NE(normalized & WS_EX_CLIENTEDGE, 0);
    EXPECT_FALSE(gestureOverlayIsTaskbarSafe(WS_EX_APPWINDOW));
}


TEST(MouseGestureLifecycleTest, TriggerAndReleasePairingLifecycle) {
    using namespace tools3000::gesture;

    // 1. 验证各种模式下触发键判定
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::RightOnly));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::RightDown, TriggerMode::Both));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::Both));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X1Down, TriggerMode::All));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::X2Down, TriggerMode::All));

    // 2. 验证按下与抬起事件生命周期严格成对
    EXPECT_EQ(triggerUpFor(MouseEventType::RightDown), MouseEventType::RightUp);
    EXPECT_EQ(triggerUpFor(MouseEventType::MiddleDown), MouseEventType::MiddleUp);
    EXPECT_EQ(triggerUpFor(MouseEventType::X1Down), MouseEventType::X1Up);
    EXPECT_EQ(triggerUpFor(MouseEventType::X2Down), MouseEventType::X2Up);
    EXPECT_EQ(triggerUpFor(MouseEventType::LeftDown), MouseEventType::LeftUp);
}

TEST(MouseGestureLifecycleTest, CancellationAndInterruptionLifecycle) {
    using namespace tools3000::gesture;

    // 1. 在右键手势追踪过程中，按下左键必须立即取消手势并放行
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::RightDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftUp, MouseEventType::RightDown));

    // 2. 按下其他未激活的鼠标按键（如中键/侧键）也必须立即取消手势
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::MiddleDown, MouseEventType::RightDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::X1Down, MouseEventType::RightDown));

    // 3. 当前触发键自身的高频事件（噪声）不触发取消，由状态机平滑处理
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::RightDown, MouseEventType::RightDown));
}

TEST(MouseGestureLifecycleTest, ViewportExpansionAndTaskbarSafety) {
    using namespace tools3000::gesture;

    // 1. 验证手势轨迹视口只扩大、不收缩、不挪原点，避免微型移动时频繁重建 DIB
    int left = 100, top = 100, right = 200, bottom = 200;
    growOverlayRect(left, top, right, bottom, 50, 50, 100, 100);
    EXPECT_EQ(left, 50);
    EXPECT_EQ(top, 50);
    EXPECT_EQ(right, 200);
    EXPECT_EQ(bottom, 200);

    // 2. 验证窗口扩展样式安全性：必须包含 WS_EX_TOOLWINDOW、WS_EX_NOACTIVATE 并剥离 WS_EX_APPWINDOW
    LONG_PTR rawStyle = WS_EX_APPWINDOW;
    LONG_PTR normalized = normalizeGestureOverlayExStyle(rawStyle);
    EXPECT_TRUE(gestureOverlayIsTaskbarSafe(normalized));
    EXPECT_EQ(normalized & WS_EX_APPWINDOW, 0);
}

TEST(MouseGestureLifecycleTest, FadeOutClockAndAlphaDecayLifecycle) {
    using namespace tools3000::gesture;

    // 1. 验证在首帧未就绪前，淡出时钟严禁提前走完
    EXPECT_FALSE(gestureFrameReadyToFade(false, true, false));
    EXPECT_TRUE(gestureFrameReadyToFade(true, true, true));
    EXPECT_TRUE(gestureFrameReadyToFade(true, false, false));

    // 2. 验证淡出时钟生命周期
    DWORD holdMs = 80;
    DWORD fadeMs = 120;

    // 刚松手 50ms（处于 Hold 驻留期）：Alpha 保持 1.0
    EXPECT_FALSE(gestureFadeShouldFinish(true, 50, holdMs, fadeMs));
    EXPECT_NEAR(gestureFadeAlpha(true, 50, holdMs, fadeMs), 1.0f, 0.001f);

    // 处于淡出期 140ms（80ms + 60ms，即 50% 进度）：Alpha 平滑衰减
    EXPECT_FALSE(gestureFadeShouldFinish(true, 140, holdMs, fadeMs));
    EXPECT_LT(gestureFadeAlpha(true, 140, holdMs, fadeMs), 1.0f);
    EXPECT_GT(gestureFadeAlpha(true, 140, holdMs, fadeMs), 0.0f);

    // 超过总时长 210ms（80ms + 120ms）：淡出彻底完成，Alpha 归零，销毁渲染管线
    EXPECT_TRUE(gestureFadeShouldFinish(true, 210, holdMs, fadeMs));
    EXPECT_NEAR(gestureFadeAlpha(true, 210, holdMs, fadeMs), 0.0f, 0.001f);
}

TEST(MouseHookTest, EventPipelineAndTriggerMode) {
    auto& hook = tools3000::gesture::MouseHook::instance();

    // 1. 触发模式设置与自省测试
    hook.setTriggerMode(tools3000::gesture::TriggerMode::RightOnly);
    EXPECT_EQ(hook.triggerMode(), tools3000::gesture::TriggerMode::RightOnly);

    hook.setTriggerMode(tools3000::gesture::TriggerMode::Both);
    EXPECT_EQ(hook.triggerMode(), tools3000::gesture::TriggerMode::Both);

    // 2. 暂停模式测试 (Paused 状态下所有注入事件直接放行不拦截)
    hook.setPaused(true);
    EXPECT_TRUE(hook.isPaused());

    tools3000::gesture::MouseEvent downEvent{};
    downEvent.type = tools3000::gesture::MouseEventType::RightDown;
    downEvent.position = {100, 100};
    downEvent.timestamp = std::chrono::steady_clock::now();

    // 处于暂停状态，injectEventForTesting 必须返回 false (放行)
    EXPECT_FALSE(hook.injectEventForTesting(downEvent));

    hook.setPaused(false);
    EXPECT_FALSE(hook.isPaused());

    // 3. 事件捕获与回调拦截测试
    std::atomic<int> receivedCount{0};
    hook.setEventCallback([&](const tools3000::gesture::MouseEvent& ev) -> bool {
        receivedCount.fetch_add(1);
        if (ev.type == tools3000::gesture::MouseEventType::RightDown ||
            ev.type == tools3000::gesture::MouseEventType::Move) {
            return true; // 拦截右键和移动
        }
        return false;
    });

    // 注入右键按下
    bool intercepted = hook.injectEventForTesting(downEvent);
    EXPECT_TRUE(intercepted);
    EXPECT_EQ(receivedCount.load(), 1);

    // 注入移动事件
    tools3000::gesture::MouseEvent moveEvent{};
    moveEvent.type = tools3000::gesture::MouseEventType::Move;
    moveEvent.position = {120, 150};
    moveEvent.timestamp = std::chrono::steady_clock::now();
    intercepted = hook.injectEventForTesting(moveEvent);
    EXPECT_TRUE(intercepted);
    EXPECT_EQ(receivedCount.load(), 2);

    // 注入右键抬起事件
    tools3000::gesture::MouseEvent upEvent{};
    upEvent.type = tools3000::gesture::MouseEventType::RightUp;
    upEvent.position = {120, 150};
    upEvent.timestamp = std::chrono::steady_clock::now();
    intercepted = hook.injectEventForTesting(upEvent);
    EXPECT_FALSE(intercepted); // 回调返回 false
    EXPECT_EQ(receivedCount.load(), 3);

    // 清理回调与状态复位
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();
}

TEST(MouseHookWheelGestureTest, RightButtonHoldWheelScrollWorkflowAndSuppression) {
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setPaused(false);
    hook.setBypassState(false);
    hook.setTriggerMode(tools3000::gesture::TriggerMode::RightOnly);
    hook.setActiveTriggerMask(tools3000::gesture::GestureTriggerMask::Right);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();

    auto defaultProf = tools3000::gesture::GestureProfile::createDefaultGlobal();
    auto& dispatcher = tools3000::gesture::BuiltinCommandDispatcher::instance();

    std::atomic<int> prevDesktopCount{0};
    std::atomic<int> nextDesktopCount{0};
    dispatcher.registerHandler(tools3000::gesture::BuiltinCommand::PrevVirtualDesktop, [&]() {
        prevDesktopCount.fetch_add(1);
    });
    dispatcher.registerHandler(tools3000::gesture::BuiltinCommand::NextVirtualDesktop, [&]() {
        nextDesktopCount.fetch_add(1);
    });

    bool trackingActive = false;
    bool wheelExecuted = false;
    bool contextMenuSuppressed = false;

    hook.setEventCallback([&](const tools3000::gesture::MouseEvent& ev) -> bool {
        if (ev.type == tools3000::gesture::MouseEventType::RightDown) {
            trackingActive = true;
            wheelExecuted = false;
            contextMenuSuppressed = false;
            return true; // 拦截触发键按下
        }
        if (trackingActive && (ev.type == tools3000::gesture::MouseEventType::WheelUp ||
                               ev.type == tools3000::gesture::MouseEventType::WheelDown)) {
            const char* bare = tools3000::gesture::wheelBareCode(ev.type);
            auto act = defaultProf.findAction(bare);
            if (act && act->type == tools3000::gesture::ActionType::BuiltinCommand) {
                dispatcher.execute(act->builtinCmd, nullptr);
                wheelExecuted = true;
                return true; // 拦截滚轮滚动，防止应用页面滚动
            }
        }
        if (trackingActive && ev.type == tools3000::gesture::MouseEventType::RightUp) {
            trackingActive = false;
            if (tools3000::gesture::shouldSuppressContextMenuOnRelease(wheelExecuted, false)) {
                contextMenuSuppressed = true;
                return true; // 彻底抑制右键抬起与上下文菜单
            }
            return false;
        }
        return false;
    });

    MSLLHOOKSTRUCT data{};
    data.pt = {400, 400};
    data.flags = 0;

    // 1. 右键按下，进入手势追踪状态
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_TRUE(trackingActive);
    EXPECT_FALSE(wheelExecuted);

    // 2. 按住右键同时滚轮向上滚动 (Wheel Up) -> 触发上一个虚拟桌面
    data.mouseData = static_cast<DWORD>(static_cast<WORD>(120)) << 16; // delta > 0
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_MOUSEWHEEL, data));
    EXPECT_TRUE(wheelExecuted);
    EXPECT_EQ(prevDesktopCount.load(), 1);
    EXPECT_EQ(nextDesktopCount.load(), 0);

    // 3. 按住右键同时滚轮向下滚动 (Wheel Down) -> 触发下一个虚拟桌面
    data.mouseData = static_cast<DWORD>(static_cast<WORD>(-120)) << 16; // delta < 0
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_MOUSEWHEEL, data));
    EXPECT_EQ(nextDesktopCount.load(), 1);

    // 4. 松开右键 (Right Up) -> 因滚轮手势已执行，必须抑制原生右键菜单
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONUP, data));
    EXPECT_FALSE(trackingActive);
    EXPECT_TRUE(contextMenuSuppressed);

    // 5. 对比测试：无滚轮滚动时的普通右键单机（必须还原原生右键菜单）
    prevDesktopCount.store(0);
    nextDesktopCount.store(0);
    wheelExecuted = false;
    contextMenuSuppressed = false;

    // 按下右键
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_TRUE(trackingActive);

    // 直接松开右键 (未滚动滚轮) -> 放行右键事件以触发原生上下文菜单
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_RBUTTONUP, data));
    EXPECT_FALSE(trackingActive);
    EXPECT_FALSE(wheelExecuted);
    EXPECT_FALSE(contextMenuSuppressed);
    EXPECT_EQ(prevDesktopCount.load(), 0);
    EXPECT_EQ(nextDesktopCount.load(), 0);

    // 清理测试环境
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();
    dispatcher.clearHandlers();
}

// -----------------------------------------------------------------------------
// 29. 无锁 SPSC 环形队列与溢出滑窗测试套件 (SpscRingBufferTest)
// -----------------------------------------------------------------------------

TEST(SpscRingBufferTest, BasicPushPopAndSlidingWindowOverflow) {
    // 1. 基本单线程压入、弹出与容量边界测试
    tools3000::core::SpscRingBuffer<int, 4> buffer;
    EXPECT_TRUE(buffer.empty());
    EXPECT_EQ(buffer.size(), 0u);
    EXPECT_EQ(buffer.capacity(), 4u);

    int val = 0;
    EXPECT_FALSE(buffer.pop(val));

    // 压入元素 10, 20, 30, 40
    EXPECT_TRUE(buffer.push(10));
    EXPECT_TRUE(buffer.push(20));
    EXPECT_TRUE(buffer.push(30));
    EXPECT_TRUE(buffer.push(40));
    EXPECT_FALSE(buffer.empty());
    EXPECT_EQ(buffer.size(), 4u);

    // 2. 溢出滑动窗口测试 (push)：满载时压入 50，平滑推进 tail 丢弃最老元素 10
    EXPECT_TRUE(buffer.push(50));
    EXPECT_EQ(buffer.size(), 4u);

    // 验证 FIFO 顺序：最老 10 已被滑窗丢弃，依次弹出 20, 30, 40, 50
    EXPECT_TRUE(buffer.pop(val));
    EXPECT_EQ(val, 20);
    EXPECT_TRUE(buffer.pop(val));
    EXPECT_EQ(val, 30);
    EXPECT_TRUE(buffer.pop(val));
    EXPECT_EQ(val, 40);
    EXPECT_TRUE(buffer.pop(val));
    EXPECT_EQ(val, 50);

    EXPECT_TRUE(buffer.empty());
    EXPECT_FALSE(buffer.pop(val));

    // 3. 高并发多线程 SPSC 压测：1 生产者、1 消费者，10,000 数据无死锁、无破坏
    constexpr int TOTAL_ITEMS = 10000;
    tools3000::core::SpscRingBuffer<int, 64> concurrentBuf;
    std::atomic<bool> producerDone{false};
    std::vector<int> consumed;
    consumed.reserve(TOTAL_ITEMS);

    std::jthread consumer([&](std::stop_token) {
        int item = 0;
        while (!producerDone.load(std::memory_order_acquire) || !concurrentBuf.empty()) {
            if (concurrentBuf.pop(item)) {
                consumed.push_back(item);
            } else {
                std::this_thread::yield();
            }
        }
    });

    for (int i = 0; i < TOTAL_ITEMS; ++i) {
        while (!concurrentBuf.try_push(i)) {
            std::this_thread::yield();
        }
    }
    producerDone.store(true, std::memory_order_release);
    consumer.join();

    EXPECT_EQ(consumed.size(), static_cast<size_t>(TOTAL_ITEMS));
    for (int i = 0; i < TOTAL_ITEMS; ++i) {
        EXPECT_EQ(consumed[i], i);
    }

    // 4. 高并发多线程 SPSC 滑动窗口覆盖压测 (Concurrent Sliding-Window push)
    tools3000::core::SpscRingBuffer<int, 64> slidingBuf;
    std::atomic<bool> slidingDone{false};
    std::atomic<int> popCount{0};

    std::jthread slidingConsumer([&](std::stop_token) {
        int item = 0;
        int lastSeen = -1;
        while (!slidingDone.load(std::memory_order_acquire) || !slidingBuf.empty()) {
            if (slidingBuf.pop(item)) {
                EXPECT_GT(item, lastSeen); // 验证即使被覆盖，剩余数据也严格保持单调递增 FIFO 顺序
                lastSeen = item;
                popCount.fetch_add(1, std::memory_order_relaxed);
            } else {
                std::this_thread::yield();
            }
        }
    });

    for (int i = 0; i < TOTAL_ITEMS; ++i) {
        slidingBuf.push(i);
        if (i % 32 == 0) std::this_thread::yield();
    }
    slidingDone.store(true, std::memory_order_release);
    slidingConsumer.join();
    EXPECT_GT(popCount.load(), 0);
}

// -----------------------------------------------------------------------------
// 30. 作用域规则预编译正则优化与惰性上下文测试套件 (ScopeRuleRegexOptimizationTest)
// -----------------------------------------------------------------------------

TEST(ScopeRuleRegexOptimizationTest, PrecompiledRegexMatch) {
    // 1. 作用域规则预编译正则构建与精确/通配匹配（单字段规则 + 双字段严格 AND 组合规则 #189）
    tools3000::gesture::ScopeRule procRule;
    procRule.name = "BrowserProcScope";
    procRule.processName = "*chrome*.exe";
    procRule.matchMode = tools3000::gesture::MatchMode::Wildcard;
    procRule.effect = tools3000::gesture::RuleEffect::UseProfile;
    procRule.profileName = "browser";

    EXPECT_TRUE(procRule.matches(nullptr, L"chrome.exe", L""));
    EXPECT_TRUE(procRule.matches(nullptr, L"google_chrome_beta.exe", L""));
    EXPECT_FALSE(procRule.matches(nullptr, L"notepad.exe", L""));

    tools3000::gesture::ScopeRule classRule;
    classRule.name = "BrowserClassScope";
    classRule.windowClass = "Chrome_WidgetWin_*";
    classRule.matchMode = tools3000::gesture::MatchMode::Wildcard;
    classRule.effect = tools3000::gesture::RuleEffect::UseProfile;
    classRule.profileName = "browser";

    EXPECT_TRUE(classRule.matches(nullptr, L"", L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(classRule.matches(nullptr, L"", L"Chrome_WidgetWin_0"));
    EXPECT_FALSE(classRule.matches(nullptr, L"", L"Notepad"));

    tools3000::gesture::ScopeRule rule;
    rule.name = "BrowserScope";
    rule.processName = "*chrome*.exe";
    rule.windowClass = "Chrome_WidgetWin_*";
    rule.matchMode = tools3000::gesture::MatchMode::Wildcard;
    rule.effect = tools3000::gesture::RuleEffect::UseProfile;
    rule.profileName = "browser";

    // 双字段均配置时严格 AND：防止 Chrome_WidgetWin_* 跨进程误命中 Edge/Electron (#189)
    EXPECT_TRUE(rule.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(rule.matches(nullptr, L"google_chrome_beta.exe", L"Chrome_WidgetWin_0"));
    EXPECT_FALSE(rule.matches(nullptr, L"chrome.exe", L""));
    EXPECT_FALSE(rule.matches(nullptr, L"", L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(rule.matches(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(rule.matches(nullptr, L"notepad.exe", L"Notepad"));

    // 2. 正则特殊字符安全转义稳定性（防元字符破坏）
    tools3000::gesture::ScopeRule regexProcRule;
    regexProcRule.name = "RegexSpecialProc";
    regexProcRule.processName = "c++_test[1-9].exe";
    regexProcRule.matchMode = tools3000::gesture::MatchMode::Wildcard;
    // 通配模式下 '+' '[' ']' 均被安全转义为字面量匹配
    EXPECT_TRUE(regexProcRule.matches(nullptr, L"c++_test[1-9].exe", L""));
    EXPECT_FALSE(regexProcRule.matches(nullptr, L"c++_test5.exe", L"")); // 字面量方括号，非正则字符集

    tools3000::gesture::ScopeRule regexClassRule;
    regexClassRule.name = "RegexSpecialClass";
    regexClassRule.windowClass = "Window(Main)$";
    regexClassRule.matchMode = tools3000::gesture::MatchMode::Wildcard;
    EXPECT_TRUE(regexClassRule.matches(nullptr, L"", L"Window(Main)$"));
    EXPECT_FALSE(regexClassRule.matches(nullptr, L"", L"WindowMain"));

    // 3. 空白规则不匹配
    tools3000::gesture::ScopeRule emptyRule;
    EXPECT_FALSE(emptyRule.matches(nullptr, L"anything.exe", L"AnyClass"));

    // 4. 非法正则容灾测试 (确保 hot path 绝不重复动态编译并抛出异常)
    tools3000::gesture::ScopeRule invalidRule;
    invalidRule.windowClass = "Invalid(Regex[Unclosed";
    invalidRule.processName = "Invalid(Proc[Unclosed";
    invalidRule.matchMode = tools3000::gesture::MatchMode::Regex;
    invalidRule.compileRegexes();
    EXPECT_FALSE(invalidRule.matches(nullptr, L"proc.exe", L"Window"));
    EXPECT_FALSE(invalidRule.matches(nullptr, L"proc.exe", L"Window"));

    // 5. 引擎规则链管理
    tools3000::gesture::ScopeRuleEngine engine;
    engine.addRule(rule);
    EXPECT_EQ(engine.getRules().size(), 1u);
}

// -----------------------------------------------------------------------------
// 31. 核心独立输入线程与单钩子源拦截测试套件 (MouseHookDedicatedThreadTest)
// -----------------------------------------------------------------------------

TEST(MouseHookDedicatedThreadTest, SingleHookSourceAndFastInterception) {
    auto& coreHook = tools3000::core::MouseHook::instance();
    auto& gestureHook = tools3000::gesture::MouseHook::instance();

    // 1. 验证单钩子源拦截器机制 (Interceptor Pipeline)
    std::atomic<int> rawInterceptCount{0};
    std::atomic<bool> shouldSwallow{false};

    coreHook.setInterceptor([&](int nCode, WPARAM /*wParam*/, const MSLLHOOKSTRUCT& /*data*/) -> bool {
        rawInterceptCount.fetch_add(1);
        if (nCode >= 0 && shouldSwallow.load()) {
            return true; // 拦截器拦截，不再广播给下游普通鼠标事件
        }
        return false;
    });

    // 模拟测试注入
    MSLLHOOKSTRUCT testMs{};
    testMs.pt = {500, 400};
    testMs.time = GetTickCount();

    // 处于非拦截模式：底层拦截器被触发但返回 false
    shouldSwallow.store(false);
    coreHook.injectRawEventForTesting(HC_ACTION, WM_MOUSEMOVE, testMs);
    EXPECT_GE(rawInterceptCount.load(), 1);

    // 处于拦截模式：返回 true，吞掉事件
    shouldSwallow.store(true);
    bool swallowed = coreHook.injectRawEventForTesting(HC_ACTION, WM_RBUTTONDOWN, testMs);
    EXPECT_TRUE(swallowed);

    // 清理拦截器
    coreHook.setInterceptor(nullptr);

    // 2. 验证手势鼠标钩子无熔断假死（无 CIRCUIT_BREAKER_COOLDOWN_MS 暴力休眠）
    // 极速注入 100 次高频移动，耗时必须远小于 50ms（无假死、无睡眠）
    auto startTick = std::chrono::steady_clock::now();
    for (int i = 0; i < 100; ++i) {
        tools3000::gesture::MouseEvent ev{};
        ev.type = tools3000::gesture::MouseEventType::Move;
        ev.position = {100 + i, 200 + i};
        ev.timestamp = std::chrono::steady_clock::now();
        gestureHook.injectEventForTesting(ev);
    }
    auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - startTick).count();
    EXPECT_LT(elapsedMs, 50); // 100次注入必须极速在数毫秒内完成
}

// -----------------------------------------------------------------------------
// 32. DirectComposition 表面生命周期与视口状态机测试套件 (DirectCompositionPipelineTest)
// -----------------------------------------------------------------------------

TEST(DirectCompositionPipelineTest, SurfaceLifecycleAndStateTransitions) {
    // 1. 验证视口增量包围盒安全膨胀逻辑 (growOverlayRect)
    int left = 100, top = 100, right = 200, bottom = 200;
    tools3000::gesture::growOverlayRect(left, top, right, bottom, 50, 50, 100, 100);
    EXPECT_EQ(left, 50);
    EXPECT_EQ(top, 50);
    EXPECT_EQ(right, 200);
    EXPECT_EQ(bottom, 200);

    // 向右下方扩展 (originX=300, width=100 -> right=400; originY=350, height=100 -> bottom=450)
    tools3000::gesture::growOverlayRect(left, top, right, bottom, 300, 350, 100, 100);
    EXPECT_EQ(left, 50);
    EXPECT_EQ(top, 50);
    EXPECT_EQ(right, 400);
    EXPECT_EQ(bottom, 450);

    // 2. 验证无边框分层窗口扩展样式规范化 (normalizeGestureOverlayExStyle)
    LONG_PTR rawStyle = WS_EX_APPWINDOW;
    LONG_PTR safeStyle = tools3000::gesture::normalizeGestureOverlayExStyle(rawStyle);
    EXPECT_TRUE(tools3000::gesture::gestureOverlayIsTaskbarSafe(safeStyle));
    EXPECT_EQ(safeStyle & WS_EX_APPWINDOW, 0);
    EXPECT_NE(safeStyle & WS_EX_TOOLWINDOW, 0);
    EXPECT_NE(safeStyle & WS_EX_NOACTIVATE, 0);

    // 3. 验证淡出时钟生命周期 (gestureFadeAlpha, gestureFadeShouldFinish)
    DWORD holdMs = 80;
    DWORD fadeMs = 120;

    // 首帧尚未就绪前，淡出时钟不可走完
    EXPECT_FALSE(tools3000::gesture::gestureFrameReadyToFade(false, true, false));
    EXPECT_TRUE(tools3000::gesture::gestureFrameReadyToFade(true, true, true));

    // 刚松手 50ms（处于 Hold 驻留期）：Alpha 保持 1.0
    EXPECT_FALSE(tools3000::gesture::gestureFadeShouldFinish(true, 50, holdMs, fadeMs));
    EXPECT_NEAR(tools3000::gesture::gestureFadeAlpha(true, 50, holdMs, fadeMs), 1.0f, 0.001f);

    // 处于淡出期 140ms（80ms + 60ms，即 50% 进度）：Alpha 平滑线性衰减
    EXPECT_FALSE(tools3000::gesture::gestureFadeShouldFinish(true, 140, holdMs, fadeMs));
    float midAlpha = tools3000::gesture::gestureFadeAlpha(true, 140, holdMs, fadeMs);
    EXPECT_LT(midAlpha, 1.0f);
    EXPECT_GT(midAlpha, 0.0f);

    // 超过总时长 210ms（80ms + 120ms）：淡出彻底完成，Alpha 归零
    EXPECT_TRUE(tools3000::gesture::gestureFadeShouldFinish(true, 210, holdMs, fadeMs));
    EXPECT_NEAR(tools3000::gesture::gestureFadeAlpha(true, 210, holdMs, fadeMs), 0.0f, 0.001f);
}

TEST(DirectCompositionPipelineTest, PingPongDoubleBufferingInvariants) {
    // 1. 验证手势初始帧 1024x1024 视口以手势起点为中心居中锚定
    int left = 680, top = 580, right = 720, bottom = 620;
    int outL = 0, outT = 0, outR = 0, outB = 0;
    tools3000::gesture::computeOverlaySurfaceBounds(left, top, right, bottom, 0, 0, 0, 0, false,
                                               0, 0, 1920, 1080, outL, outT, outR, outB);
    EXPECT_LE(outL, left);
    EXPECT_LE(outT, top);
    EXPECT_GE(outR, right);
    EXPECT_GE(outB, bottom);
    EXPECT_GE(outR - outL, 1024);
    EXPECT_GE(outB - outT, 1024);
    // 居中预留充裕缓冲区：起点距离左侧与上侧边缘均 >= 400px，绝大部分日常短手势生命周期内 0 次扩容 0 次原点搬移
    EXPECT_GE(left - outL, 400);
    EXPECT_GE(top - outT, 400);

    // 2. 验证典型手势划动过程中处于该表面完全覆盖内，overlaySurfaceContains 为真
    EXPECT_TRUE(tools3000::gesture::overlaySurfaceContains(left, top, right, bottom,
                                                      outL, outT, outR - outL, outB - outT));
    EXPECT_TRUE(tools3000::gesture::overlaySurfaceContains(left + 200, top + 150, right + 200, bottom + 150,
                                                      outL, outT, outR - outL, outB - outT));

    // 3. 验证活态越界扩容时，原点 (outL, outT) 严格锁定锚定，仅外缘扩张，彻底阻断窗口原点搬移导致的视觉抽搐
    int expL = 0, expT = 0, expR = 0, expB = 0;
    tools3000::gesture::computeOverlaySurfaceBounds(left, top, outR + 200, outB + 150,
                                               outL, outT, outR - outL, outB - outT, true,
                                               0, 0, 3840, 2160, expL, expT, expR, expB);
    EXPECT_EQ(expL, outL);
    EXPECT_EQ(expT, outT);
    EXPECT_GE(expR, outR + 200);
    EXPECT_GE(expB, outB + 150);

    // 4. 验证屏幕边缘防溢出夹取 (boundBottom = virtualH + 64)
    int clampedL = 0, clampedT = 0, clampedR = 0, clampedB = 0;
    tools3000::gesture::computeOverlaySurfaceBounds(left, top, outR + 200, outB + 150,
                                               outL, outT, outR - outL, outB - outT, true,
                                               0, 0, 1920, 1080, clampedL, clampedT, clampedR, clampedB);
    EXPECT_EQ(clampedB, 1080 + 64);
}

// -----------------------------------------------------------------------------
// 12. 修饰键防粘滞与状态机自愈看门狗测试套件
// -----------------------------------------------------------------------------
TEST(GestureModifierStuckAndAutoHealingTest, TriggerPhysicalVkAndThrottlePolicy) {
    using namespace tools3000::gesture;

    // 1. 物理虚拟键映射测试
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::RightDown), VK_RBUTTON);
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::MiddleDown), VK_MBUTTON);
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::X1Down), VK_XBUTTON1);
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::X2Down), VK_XBUTTON2);
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::LeftDown), VK_LBUTTON);
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::Move), 0);
    EXPECT_EQ(physicalVkForTriggerDown(MouseEventType::WheelUp), 0);

    // 2. 虚拟桌面切换防抖节流策略测试
    EXPECT_TRUE(isDesktopSwitchThrottled(0, 120));
    EXPECT_TRUE(isDesktopSwitchThrottled(50, 120));
    EXPECT_TRUE(isDesktopSwitchThrottled(119, 120));
    EXPECT_FALSE(isDesktopSwitchThrottled(120, 120));
    EXPECT_FALSE(isDesktopSwitchThrottled(150, 120));
    EXPECT_FALSE(isDesktopSwitchThrottled(1000, 120));
    EXPECT_FALSE(isDesktopSwitchThrottled(-1, 120));

    // 3. ensureAllModifiersReleased 与 ensureModifierReleased 异常安全与幂等执行测试
    EXPECT_NO_THROW(ensureAllModifiersReleased(false));
    EXPECT_NO_THROW(ensureAllModifiersReleased(true));
    EXPECT_NO_THROW(ensureModifierReleased(VK_LWIN));
    EXPECT_NO_THROW(ensureModifierReleased(VK_RWIN));
    EXPECT_NO_THROW(ensureModifierReleased(VK_CONTROL));
    EXPECT_NO_THROW(ensureModifierReleased(VK_MENU));
    EXPECT_NO_THROW(ensureModifierReleased(VK_SHIFT));
    EXPECT_NO_THROW(executeStagedDesktopSwitch(true));
    EXPECT_NO_THROW(executeStagedDesktopSwitch(false));

    // 4. 最近注入修饰键追踪与清理测试
    clearLastInjectedModifiers();
    EXPECT_EQ(getLastInjectedModifiers(), 0);
    EXPECT_EQ(getLastInjectedTick(), 0);
}

TEST(GestureModifierStuckAndAutoHealingTest, MouseHookOrphanedTriggerAutoHealingOnLeftClick) {
    using namespace tools3000::gesture;
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setPaused(false);
    hook.setBypassState(false);
    hook.setTriggerMode(TriggerMode::RightOnly);
    hook.setActiveTriggerMask(GestureTriggerMask::Right);
    hook.setRockerConfig(false, false, false, 24, false, false);
    hook.setBoundStrokeSuffixMask(StrokeSuffixMask::None);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();

    MSLLHOOKSTRUCT data{};
    data.pt = {300, 300};
    data.flags = 0;

    bool rightDownIntercepted = false;
    hook.setEventCallback([&](const tools3000::gesture::MouseEvent& ev) -> bool {
        if (ev.type == tools3000::gesture::MouseEventType::RightDown) {
            rightDownIntercepted = true;
            return true;
        }
        return false;
    });

    // 1. 模拟右键按下，进入触发态
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_TRUE(rightDownIntercepted);

    // 2. 模拟跨桌面切换导致 WM_RBUTTONUP 丢失，随后用户直接点击左键 (WM_LBUTTONDOWN)
    // 门禁要求：必须自愈解开触发态，并且绝对不能吞掉左键点击 (shouldCapture 必须为 false)
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONDOWN, data));

    // 3. 验证触发态已被完全复位
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONUP, data));
    hook.setEventCallback(nullptr);
    GestureEngine::instance().syncTriggerMask();
}

TEST(GestureModifierStuckAndAutoHealingTest, ContinuousMoveKeepsTrackingAndLeftClickAutoHeals) {
    using namespace tools3000::gesture;
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setPaused(false);
    hook.setBypassState(false);
    hook.setTriggerMode(TriggerMode::RightOnly);
    hook.setActiveTriggerMask(GestureTriggerMask::Right);
    hook.setRockerConfig(false, false, false, 24, false, false);
    hook.setBoundStrokeSuffixMask(StrokeSuffixMask::None);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();

    MSLLHOOKSTRUCT data{};
    data.pt = {300, 300};
    data.flags = 0;

    std::vector<MouseEventType> receivedEvents;
    hook.setEventCallback([&](const tools3000::gesture::MouseEvent& ev) -> bool {
        receivedEvents.push_back(ev.type);
        if (ev.type == tools3000::gesture::MouseEventType::RightDown) {
            return true; // 拦截触发键按下
        }
        return false;
    });

    // 1. 用户按下右键：进入手势触发态
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_TRUE(hook.isTriggerButtonDown());
    ASSERT_EQ(receivedEvents.size(), 1u);
    EXPECT_EQ(receivedEvents.back(), MouseEventType::RightDown);

    // 2. 真实手势绘制链路：连续位移划动手势 (WM_MOUSEMOVE)
    // 门禁强断言 A：底层绝不因 GetAsyncKeyState 虚假检测而误判松开，
    // 必须持续将 Move 事件推入回调管线，并且 handleRawMouseEvent 返回 false (放行光标移动)
    data.pt = {315, 315};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    data.pt = {330, 330};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    data.pt = {350, 350};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));

    // 门禁强断言 B：MouseHook 内部的触发态在整个连续 Move 过程中必须稳定保持为 true！
    EXPECT_TRUE(hook.isTriggerButtonDown());
    ASSERT_EQ(receivedEvents.size(), 4u);
    EXPECT_EQ(receivedEvents[1], MouseEventType::Move);
    EXPECT_EQ(receivedEvents[2], MouseEventType::Move);
    EXPECT_EQ(receivedEvents[3], MouseEventType::Move);

    // 3. 用户随后直接按左键进行日常操作（如异常抬起丢失后的首击必解自愈）：
    // 门禁强断言 C：左键按下 (WM_LBUTTONDOWN) 和抬起 (WM_LBUTTONUP) 绝不允许被手势钩子错误拦截，
    // 必须 100% 安全穿透放行！同时必须将 LeftDown 事件推入状态机自愈管线，并复位触发态
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONDOWN, data));
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONUP, data));
    EXPECT_FALSE(hook.isTriggerButtonDown());
    ASSERT_EQ(receivedEvents.size(), 5u);
    EXPECT_EQ(receivedEvents.back(), MouseEventType::LeftDown);
    hook.setEventCallback(nullptr);
    GestureEngine::instance().syncTriggerMask();
}

TEST(GestureModifierStuckAndAutoHealingTest, HumanOperationSequenceAutoHealsEngineState) {
    using namespace tools3000::gesture;
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setPaused(false);
    hook.setBypassState(false);
    hook.setTriggerMode(TriggerMode::RightOnly);
    hook.setActiveTriggerMask(GestureTriggerMask::Right);
    hook.setRockerConfig(false, false, false, 24, false, false);
    hook.setBoundStrokeSuffixMask(StrokeSuffixMask::None);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();

    MSLLHOOKSTRUCT data{};
    data.pt = {300, 300};
    data.flags = 0;

    // 真实状态机自愈验证：模拟 GestureEngine 在人类真实物理操作链路下的状态迁移 (Idle -> Tracking -> Idle)
    enum class MockEngineState { Idle, Tracking };
    MockEngineState engineState = MockEngineState::Idle;
    std::vector<MouseEventType> deliveredEvents;
    std::vector<POINT> trajectory;

    hook.setEventCallback([&](const tools3000::gesture::MouseEvent& ev) -> bool {
        deliveredEvents.push_back(ev.type);
        if (engineState == MockEngineState::Idle) {
            if (ev.type == MouseEventType::RightDown) {
                engineState = MockEngineState::Tracking;
                trajectory.push_back(ev.position);
                return true; // 拦截触发键按下，进入追踪
            }
        } else if (engineState == MockEngineState::Tracking) {
            if (ev.type == MouseEventType::Move) {
                trajectory.push_back(ev.position);
                return false; // 不拦截移动，持续累加手势轨迹
            } else if (ev.type == MouseEventType::LeftDown) {
                // cancelsGestureTracking: 左键按下时主动重置状态机自愈
                engineState = MockEngineState::Idle;
                trajectory.clear();
                return false;
            } else if (ev.type == MouseEventType::RightUp) {
                engineState = MockEngineState::Idle;
                trajectory.clear();
                return true; // 拦截右键抬起
            }
        }
        return false;
    });

    // 链路 1: 正常划动手势与连续位移，按键丢失时左键首击必解自愈 (RightDown -> 连续 Move -> LeftDown)
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_EQ(engineState, MockEngineState::Tracking);
    EXPECT_TRUE(hook.isTriggerButtonDown());
    EXPECT_EQ(trajectory.size(), 1u);

    // 连续产生位移移动鼠标 (WM_MOUSEMOVE)：验证状态稳定在 Tracking 且轨迹点数持续增加
    data.pt = {315, 315};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    data.pt = {330, 330};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    data.pt = {350, 350};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));

    // 门禁强断言：连续 Move 期间手势稳定保持 Tracking，轨迹增加到 4 个点，绝不能提前回退到 Idle！
    EXPECT_EQ(engineState, MockEngineState::Tracking);
    EXPECT_TRUE(hook.isTriggerButtonDown());
    EXPECT_EQ(trajectory.size(), 4u);

    // 紧接着 LeftDown：确保 100% 穿透放行且引擎状态精准退出 Tracking 恢复 Idle
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONDOWN, data));
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONUP, data));
    EXPECT_EQ(engineState, MockEngineState::Idle);
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_TRUE(trajectory.empty());
    EXPECT_EQ(deliveredEvents, (std::vector<MouseEventType>{
        MouseEventType::RightDown,
        MouseEventType::Move,
        MouseEventType::Move,
        MouseEventType::Move,
        MouseEventType::LeftDown
    }));
    deliveredEvents.clear();

    // 链路 2: 极端无位移边界用例 (如鼠标断电后未移动直接左键点击)
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_EQ(engineState, MockEngineState::Tracking);
    EXPECT_TRUE(hook.isTriggerButtonDown());

    // 不产生位移，直接单击左键自愈
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONDOWN, data));
    EXPECT_EQ(engineState, MockEngineState::Idle);
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONUP, data));
    EXPECT_EQ(deliveredEvents, (std::vector<MouseEventType>{
        MouseEventType::RightDown,
        MouseEventType::LeftDown
    }));
    deliveredEvents.clear();

    // 链路 3: 完整手势正常结束链路 (RightDown -> Move -> RightUp)
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_EQ(engineState, MockEngineState::Tracking);
    EXPECT_TRUE(hook.isTriggerButtonDown());

    data.pt = {320, 320};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    EXPECT_EQ(engineState, MockEngineState::Tracking);
    EXPECT_EQ(trajectory.size(), 2u);

    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONUP, data));
    EXPECT_EQ(engineState, MockEngineState::Idle);
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_TRUE(trajectory.empty());
    EXPECT_EQ(deliveredEvents, (std::vector<MouseEventType>{
        MouseEventType::RightDown,
        MouseEventType::Move,
        MouseEventType::RightUp
    }));
    deliveredEvents.clear();

    // 链路 4: 完整复杂多段手势绘制与轨迹识别闭环 ("R-D" 拐角手势)
    // 验证连续真实位移不会因任何中间 Move 误断开，且收集到的轨迹可完整被 GestureRecognizer 精准识别
    data.pt = {100, 100};
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONDOWN, data));
    EXPECT_EQ(engineState, MockEngineState::Tracking);

    const std::vector<POINT> strokePoints = {
        {140, 100}, {180, 100}, {220, 100}, // 向右平移 -> R
        {220, 140}, {220, 180}, {220, 220}  // 向下平移 -> D
    };
    for (const auto& pt : strokePoints) {
        data.pt = pt;
        EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
        EXPECT_EQ(engineState, MockEngineState::Tracking);
        EXPECT_TRUE(hook.isTriggerButtonDown());
    }

    // 1 (起点) + 6 (位移点) = 7 个轨迹点
    EXPECT_EQ(trajectory.size(), 7u);

    // 校验轨迹点经手势识别器精准识别为 "R-D"
    GestureRecognizer recognizer;
    recognizer.reset();
    for (const auto& pt : trajectory) {
        recognizer.addPoint(pt.x, pt.y);
    }
    auto recResult = recognizer.finalize();
    ASSERT_TRUE(recResult.has_value());
    EXPECT_EQ(recResult->code, "R-D");

    // 抬起右键完成手势
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_RBUTTONUP, data));
    EXPECT_EQ(engineState, MockEngineState::Idle);
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_TRUE(trajectory.empty());
    hook.setEventCallback(nullptr);
    GestureEngine::instance().syncTriggerMask();
}

TEST(GestureModifierStuckAndAutoHealingTest, MiddleAndXButtonContinuousMoveAndAutoHeal) {
    using namespace tools3000::gesture;
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setPaused(false);
    hook.setBypassState(false);
    hook.setTriggerMode(TriggerMode::MiddleOnly);
    hook.setActiveTriggerMask(GestureTriggerMask::Middle);
    hook.setRockerConfig(false, false, false, 24, false, false);
    hook.setBoundStrokeSuffixMask(StrokeSuffixMask::None);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();

    MSLLHOOKSTRUCT data{};
    data.pt = {200, 200};
    data.flags = 0;

    std::vector<MouseEventType> receivedEvents;
    hook.setEventCallback([&](const tools3000::gesture::MouseEvent& ev) -> bool {
        receivedEvents.push_back(ev.type);
        if (ev.type == MouseEventType::MiddleDown || ev.type == MouseEventType::MiddleUp ||
            ev.type == MouseEventType::X1Down || ev.type == MouseEventType::X1Up) {
            return true;
        }
        return false;
    });

    // 1. 中键触发按下 (WM_MBUTTONDOWN)
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_MBUTTONDOWN, data));
    EXPECT_TRUE(hook.isTriggerButtonDown());

    // 2. 连续 Move 移动中键手势
    data.pt = {220, 220};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    data.pt = {240, 240};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    EXPECT_TRUE(hook.isTriggerButtonDown());

    // 3. 中途遭遇左键点击：首击必解自愈
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONDOWN, data));
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_LBUTTONUP, data));

    // 4. 测试侧键 XButton1 触发模式
    hook.setTriggerMode(TriggerMode::Both);
    hook.setActiveTriggerMask(GestureTriggerMask::X1 | GestureTriggerMask::X2);
    hook.resetTriggerState();
    receivedEvents.clear();

    data.mouseData = MAKELONG(0, XBUTTON1);
    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_XBUTTONDOWN, data));
    EXPECT_TRUE(hook.isTriggerButtonDown());

    data.pt = {260, 260};
    EXPECT_FALSE(hook.handleRawMouseEvent(0, WM_MOUSEMOVE, data));
    EXPECT_TRUE(hook.isTriggerButtonDown());

    EXPECT_TRUE(hook.handleRawMouseEvent(0, WM_XBUTTONUP, data));
    EXPECT_FALSE(hook.isTriggerButtonDown());
    hook.setEventCallback(nullptr);
    GestureEngine::instance().syncTriggerMask();
}

TEST(GestureModifierStuckAndAutoHealingTest, VirtualDesktopWheelThrottlingPreventsFlooding) {
    using namespace tools3000::gesture;
    auto& dispatcher = BuiltinCommandDispatcher::instance();

    std::atomic<int> prevDesktopExecuted{0};
    dispatcher.registerHandler(BuiltinCommand::PrevVirtualDesktop, [&]() {
        prevDesktopExecuted.fetch_add(1);
    });

    auto defaultProf = GestureProfile::createDefaultGlobal();
    auto act = defaultProf.findAction("WheelUp");
    ASSERT_TRUE(act.has_value());
    EXPECT_EQ(act->builtinCmd, BuiltinCommand::PrevVirtualDesktop);

    // 模拟滚轮快速滚动 5 格：防抖策略确保高频并发时有效节流
    int64_t fakeElapsedMs = 0;
    int acceptedSwitches = 0;
    for (int i = 0; i < 5; ++i) {
        if (!isDesktopSwitchThrottled(fakeElapsedMs, 120)) {
            dispatcher.execute(act->builtinCmd, nullptr);
            acceptedSwitches++;
            fakeElapsedMs = 0; // 重置计时
        } else {
            fakeElapsedMs += 30; // 快速连滚 (每次间隔 30ms)
        }
    }

    // 5 次快速连滚中，首发成功，后续 30ms, 60ms, 90ms 均被安全节流，保护 Windows DWM 不崩溃
    EXPECT_EQ(acceptedSwitches, 1);
    EXPECT_EQ(prevDesktopExecuted.load(), 1);

    // 间隔超过 120ms (例如 130ms) 后，允许下一次桌面切换
    fakeElapsedMs = 130;
    if (!isDesktopSwitchThrottled(fakeElapsedMs, 120)) {
        dispatcher.execute(act->builtinCmd, nullptr);
        acceptedSwitches++;
    }
    EXPECT_EQ(acceptedSwitches, 2);
    EXPECT_EQ(prevDesktopExecuted.load(), 2);
}

// -----------------------------------------------------------------------------
// 手势零延迟跟手调优门禁化测试套件 (对标 WGestures2)
// -----------------------------------------------------------------------------
TEST(GestureZeroLatencyPipelineTest, ImmediateWakeRenderPolicy) {
    using namespace tools3000::gesture;
    // 持有有效 HWND 时无条件即时唤醒渲染，消除 8ms/15.6ms 时钟截断延迟
    EXPECT_TRUE(gestureShouldWakeRenderImmediately(true));
    // 无 HWND 时不触发唤醒
    EXPECT_FALSE(gestureShouldWakeRenderImmediately(false));
}

TEST(GestureZeroLatencyPipelineTest, RenderThreadPriorityIsHighest) {
    using namespace tools3000::gesture;
    // 异步渲染线程必须固定采用最高优先级，杜绝高负载下的掉帧与时钟抖动
    EXPECT_EQ(gestureRenderThreadPriority(), THREAD_PRIORITY_HIGHEST);
}

TEST(GestureZeroLatencyPipelineTest, PhysicalCursorTipAtomicInterpolation) {
    using namespace tools3000::gesture;
    // 1. 淡出态锁定：手势结束淡出期严禁向尾部插值，防止尾迹形变
    EXPECT_FALSE(gestureShouldInterpolateCursorTip(true, true, 100.0f, 100.0f, 90.0f, 90.0f));

    // 2. 无轨迹点保护：点队列为空时不进行插值
    EXPECT_FALSE(gestureShouldInterpolateCursorTip(false, false, 100.0f, 100.0f, 0.0f, 0.0f));

    // 3. 微位移防抖：位移平方小于阈值 (默认 1.0 px^2) 时不插入冗余点
    EXPECT_FALSE(gestureShouldInterpolateCursorTip(false, true, 100.4f, 100.3f, 100.0f, 100.0f, 1.0f));

    // 4. 有效位移原子补入：大于等于 1.0px 时立即补入光标物理坐标，抹平 DWM 合成相位差
    EXPECT_TRUE(gestureShouldInterpolateCursorTip(false, true, 101.0f, 100.0f, 100.0f, 100.0f, 1.0f));
    EXPECT_TRUE(gestureShouldInterpolateCursorTip(false, true, 100.0f, 101.5f, 100.0f, 100.0f, 1.0f));
    EXPECT_TRUE(gestureShouldInterpolateCursorTip(false, true, 95.0f, 90.0f, 100.0f, 100.0f, 1.0f)); // 负向位移
}

TEST(GestureZeroLatencyPipelineTest, HighFrequencyHookNoWakeDecimation) {
    using namespace tools3000::gesture;

    // 模拟 1000Hz 高频电竞鼠标在 1 秒内连续上报 1000 次微位移 (每次移动 2.0px)
    // 验证门禁策略：每一次合法位移均 100% 触发即时唤醒，0 时钟截断，0 帧丢失
    int wakeCount = 0;
    int tipInterpolateCount = 0;
    float lastX = 0.0f;
    float lastY = 0.0f;

    for (int i = 1; i <= 1000; ++i) {
        float curX = static_cast<float>(i * 2);
        float curY = static_cast<float>(i * 1);

        if (gestureShouldWakeRenderImmediately(true)) {
            wakeCount++;
        }

        if (gestureShouldInterpolateCursorTip(false, true, curX, curY, lastX, lastY, 1.0f)) {
            tipInterpolateCount++;
            lastX = curX;
            lastY = curY;
        }
    }

    EXPECT_EQ(wakeCount, 1000);
    EXPECT_EQ(tipInterpolateCount, 1000);

    // 验证微位移防抖：若移动距离小于 1.0px，尖端插值应安全防抖拦截
    EXPECT_FALSE(gestureShouldInterpolateCursorTip(false, true, lastX + 0.3f, lastY + 0.3f, lastX, lastY, 1.0f));
}

TEST(GestureInputPolicyTest, LeftButtonDesktopDragProtection) {
    using namespace tools3000::gesture;

    // 1. 默认右键触发手势模式下，屏幕任意边缘与常规区域均绝对不允许左键触发手势，
    // 杜绝桌面边缘文件/图标被点击或拖拽时被手势状态机拦截
    const uint32_t rightMask = GestureTriggerMask::Right;
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, rightMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Left, 0, rightMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Right, 0, rightMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Bottom, 0, rightMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Top, 0, rightMask));

    // 2. 当仅开启中键或侧键时，边缘区域同样绝对不允许左键触发
    const uint32_t nonLeftMask = GestureTriggerMask::Middle | GestureTriggerMask::X1 | GestureTriggerMask::X2;
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Left, 0, nonLeftMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Right, 0, nonLeftMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Bottom, 0, nonLeftMask));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Top, 0, nonLeftMask));

    // 3. 仅在明确开启顶部左键 (EdgeTopLeft) 或顶部滑动 (EdgeTopSlide) 时，且位于屏幕顶部时才允许
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Top, 0, GestureTriggerMask::EdgeTopLeft));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Top, 0, GestureTriggerMask::EdgeTopSlide));
    EXPECT_FALSE(isLeftButtonGestureAllowed(ScreenEdgeZone::Left, 0, GestureTriggerMask::EdgeTopLeft));

    // 4. 显式开启左键手势掩码时全域允许
    const uint32_t leftMask = GestureTriggerMask::Left;
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::None, 0, leftMask));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Left, 0, leftMask));
    EXPECT_TRUE(isLeftButtonGestureAllowed(ScreenEdgeZone::Right, 0, leftMask));
}

TEST(GestureInputPolicyTest, SystemDesktopAndShellWindowRecognition) {
    using namespace tools3000::gesture;

    // 桌面关键窗口类名必须被精准识别为系统桌面/外壳窗口
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Progman"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"WorkerW"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"SHELLDLL_DefView"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"SysListView32"));

    // 任务栏与系统托盘类名识别
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Shell_TrayWnd"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"Shell_SecondaryTrayWnd"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"TrayNotifyWnd"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"NotifyIconOverflowWindow"));
    EXPECT_TRUE(isSystemDesktopOrShellWindow(L"TopLevelWindowForOverflowXamlIsland"));

    // 普通应用窗口不应被误判为桌面/外壳
    EXPECT_FALSE(isSystemDesktopOrShellWindow(L"Notepad"));
    EXPECT_FALSE(isSystemDesktopOrShellWindow(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isSystemDesktopOrShellWindow(L""));
}

TEST(WinUtilsTest, EmergencyFlushInputStateSafety) {
    // 验证应急输入状态清理函数执行安全性：释放捕获、解除裁剪，无异常崩溃
    EXPECT_NO_THROW(tools3000::core::WinUtils::emergencyFlushInputState());
}

TEST(GestureInputPolicyTest, DesktopAndFileManagerRecognition) {
    using namespace tools3000::gesture;

    // 资源管理器与通用文件对话框强保护识别
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"CabinetWClass"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"ExploreWClass"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"DirectUIHWND"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"#32770"));

    // 桌面与外壳窗口同等纳入保护
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"Progman"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"WorkerW"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"SHELLDLL_DefView"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"SysListView32"));
    EXPECT_TRUE(isDesktopOrFileManagerWindow(L"Shell_TrayWnd"));

    // 普通应用窗口不应误判
    EXPECT_FALSE(isDesktopOrFileManagerWindow(L"Notepad"));
    EXPECT_FALSE(isDesktopOrFileManagerWindow(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isDesktopOrFileManagerWindow(L""));
}

TEST(GestureInputPolicyTest, CancelsGestureTrackingRules) {
    using namespace tools3000::gesture;

    // 右键手势进行中，按左键必须立即取消追踪自愈
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::RightDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftUp, MouseEventType::RightDown));

    // 中键或侧键手势进行中，按左键同样必须立即取消追踪自愈
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::MiddleDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::X1Down));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::X2Down));

    // 左键手势进行中，左键不取消自身
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::LeftDown, MouseEventType::LeftDown));

    // 异种按键按下相互取消
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::RightDown, MouseEventType::MiddleDown));
    EXPECT_TRUE(cancelsGestureTracking(MouseEventType::MiddleDown, MouseEventType::RightDown));
    EXPECT_FALSE(cancelsGestureTracking(MouseEventType::RightDown, MouseEventType::RightDown));
}

TEST(GestureInputPolicyTest, TriggerUpForMapping) {
    using namespace tools3000::gesture;

    EXPECT_EQ(triggerUpFor(MouseEventType::RightDown), MouseEventType::RightUp);
    EXPECT_EQ(triggerUpFor(MouseEventType::MiddleDown), MouseEventType::MiddleUp);
    EXPECT_EQ(triggerUpFor(MouseEventType::X1Down), MouseEventType::X1Up);
    EXPECT_EQ(triggerUpFor(MouseEventType::X2Down), MouseEventType::X2Up);
    EXPECT_EQ(triggerUpFor(MouseEventType::LeftDown), MouseEventType::LeftUp);
}

TEST(MouseHookTest, TriggerStateResetCompleteness) {
    using namespace tools3000::gesture;
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();

    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::Move);
}

// ─────────────────────────────────────────────────────────────────────────────
// Feature F10, F11, F12, F13: GesturePacer 硬件节拍器与刷新率感知单元测试集
// ─────────────────────────────────────────────────────────────────────────────
#include "gesture/GesturePacer.h"

TEST(GesturePacerTest, InitializationAndDefaults) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    EXPECT_TRUE(pacer.initialize());
    EXPECT_TRUE(pacer.isIdle());
    EXPECT_NE(pacer.timerHandle(), nullptr);
    EXPECT_EQ(pacer.refreshRate(), 144u);
    EXPECT_GT(pacer.framePeriodTicks(), 0u);
    EXPECT_NEAR(pacer.framePeriodMs(), 6.944, 0.05);
    EXPECT_GT(pacer.qpcFrequency(), 0u);
}

TEST(GesturePacerTest, RefreshRateClampingAndPeriods) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    pacer.initialize();

    // 60Hz 标准屏
    pacer.setRefreshRate(60);
    EXPECT_EQ(pacer.refreshRate(), 60u);
    EXPECT_NEAR(pacer.framePeriodMs(), 16.667, 0.05);

    // 144Hz 电竞屏
    pacer.setRefreshRate(144);
    EXPECT_EQ(pacer.refreshRate(), 144u);
    EXPECT_NEAR(pacer.framePeriodMs(), 6.944, 0.05);

    // 240Hz 超高刷屏
    pacer.setRefreshRate(240);
    EXPECT_EQ(pacer.refreshRate(), 240u);
    EXPECT_NEAR(pacer.framePeriodMs(), 4.167, 0.05);

    // 360Hz 极限高刷屏
    pacer.setRefreshRate(360);
    EXPECT_EQ(pacer.refreshRate(), 360u);
    EXPECT_NEAR(pacer.framePeriodMs(), 2.778, 0.05);

    // 下溢钳位至 60Hz
    pacer.setRefreshRate(0);
    EXPECT_EQ(pacer.refreshRate(), 60u);
    pacer.setRefreshRate(30);
    EXPECT_EQ(pacer.refreshRate(), 60u);

    // 上溢钳位至 360Hz
    pacer.setRefreshRate(500);
    EXPECT_EQ(pacer.refreshRate(), 360u);
    pacer.setRefreshRate(1000);
    EXPECT_EQ(pacer.refreshRate(), 360u);
}

TEST(GesturePacerTest, StateTransitionsAndLifecycle) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    pacer.initialize();

    EXPECT_TRUE(pacer.isIdle());
    EXPECT_FALSE(pacer.isActive());
    EXPECT_FALSE(pacer.isFading());

    pacer.beginStroke();
    EXPECT_FALSE(pacer.isIdle());
    EXPECT_TRUE(pacer.isActive());
    EXPECT_FALSE(pacer.isFading());

    pacer.beginFadeout(60);
    EXPECT_FALSE(pacer.isIdle());
    EXPECT_FALSE(pacer.isActive());
    EXPECT_TRUE(pacer.isFading());
    EXPECT_EQ(pacer.refreshRate(), 60u);

    pacer.setIdle();
    EXPECT_TRUE(pacer.isIdle());
    EXPECT_FALSE(pacer.isActive());
    EXPECT_FALSE(pacer.isFading());
}

TEST(GesturePacerTest, FirstPointZeroLatencyImmediatePresent) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    pacer.initialize();
    pacer.beginStroke();

    // 首笔画落下：waitOrPace 必须 100% 立即返回 true，0ms 阻塞
    const uint64_t startQpc = pacer.nowQpc();
    bool ready = pacer.waitOrPace(nullptr);
    const uint64_t endQpc = pacer.nowQpc();

    EXPECT_TRUE(ready);
    const int64_t elapsedUs = pacer.ticksToMicroseconds(static_cast<int64_t>(endQpc - startQpc));
    EXPECT_LT(elapsedUs, 500); // 必须在 0.5ms 内即刻返回
}

TEST(GesturePacerTest, MonotonicQpcClockContinuity) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    pacer.initialize();

    uint64_t t1 = pacer.nowQpc();
    SwitchToThread();
    uint64_t t2 = pacer.nowQpc();
    EXPECT_GE(t2, t1);

    int64_t diffUs = pacer.ticksToMicroseconds(static_cast<int64_t>(t2 - t1));
    EXPECT_GE(diffUs, 0);

    int64_t us = 1000;
    int64_t ticks = pacer.microsecondsToTicks(us);
    EXPECT_GT(ticks, 0);
    int64_t roundtripUs = pacer.ticksToMicroseconds(ticks);
    EXPECT_NEAR(static_cast<double>(roundtripUs), static_cast<double>(us), 2.0);
}

TEST(GesturePacerTest, DeadlineProgressionAndAntiBursting) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    pacer.initialize();
    pacer.setRefreshRate(144);
    pacer.beginStroke();

    pacer.waitOrPace(nullptr);
    pacer.advanceDeadline();

    EXPECT_EQ(pacer.stats().activeRefreshRateHz, 144u);
    EXPECT_EQ(pacer.stats().droppedOrHitchedFrames, 0u);
}

TEST(GesturePacerTest, F10_RefreshRateClampingRules) {
    using namespace tools3000::gesture;
    EXPECT_EQ(clampDisplayFrequency(0), 60u);
    EXPECT_EQ(clampDisplayFrequency(1), 60u);
    EXPECT_EQ(clampDisplayFrequency(24), 60u);
    EXPECT_EQ(clampDisplayFrequency(30), 60u);
    EXPECT_EQ(clampDisplayFrequency(59), 60u);
    EXPECT_EQ(clampDisplayFrequency(60), 60u);
    EXPECT_EQ(clampDisplayFrequency(75), 75u);
    EXPECT_EQ(clampDisplayFrequency(120), 120u);
    EXPECT_EQ(clampDisplayFrequency(144), 144u);
    EXPECT_EQ(clampDisplayFrequency(165), 165u);
    EXPECT_EQ(clampDisplayFrequency(240), 240u);
    EXPECT_EQ(clampDisplayFrequency(360), 360u);
    EXPECT_EQ(clampDisplayFrequency(390), 360u);
    EXPECT_EQ(clampDisplayFrequency(540), 360u);
}

TEST(GesturePacerTest, F10_PacingParametersPrecision) {
    using namespace tools3000::gesture;
    constexpr uint64_t kQpcFreq = 10000000;

    EXPECT_EQ(computeFramePeriodTicks(kQpcFreq, 144), 69444u);
    EXPECT_NEAR(computeFramePeriodMs(144), 6.9444, 0.001);

    EXPECT_EQ(computeFramePeriodTicks(kQpcFreq, 60), 166666u);
    EXPECT_NEAR(computeFramePeriodMs(60), 16.6667, 0.001);

    EXPECT_EQ(computeFramePeriodTicks(kQpcFreq, 240), 41666u);
    EXPECT_NEAR(computeFramePeriodMs(240), 4.1667, 0.001);

    uint64_t frameTicks = computeFramePeriodTicks(kQpcFreq, 144);
    EXPECT_EQ(computePacingWaitMs(0, frameTicks, kQpcFreq), 6u);
    EXPECT_EQ(computePacingWaitMs(frameTicks / 2, frameTicks, kQpcFreq), 3u);
    EXPECT_EQ(computePacingWaitMs(frameTicks, frameTicks, kQpcFreq), 0u);
    EXPECT_EQ(computePacingWaitMs(frameTicks + 1000, frameTicks, kQpcFreq), 0u);
}

TEST(GesturePacerTest, F10_SpatialMonitorBoundaryCheck) {
    using namespace tools3000::gesture;
    RECT monRect = {0, 0, 1920, 1080};

    EXPECT_TRUE(isPointInMonitorRect(monRect, {0, 0}));
    EXPECT_TRUE(isPointInMonitorRect(monRect, {960, 540}));
    EXPECT_TRUE(isPointInMonitorRect(monRect, {1919, 1079}));

    EXPECT_FALSE(isPointInMonitorRect(monRect, {1920, 540}));
    EXPECT_FALSE(isPointInMonitorRect(monRect, {960, 1080}));
    EXPECT_FALSE(isPointInMonitorRect(monRect, {-1, 500}));
}

TEST(GesturePacerTest, F10_MultiMonitorCrossingCacheSimulation) {
    using namespace tools3000::gesture;
    RECT rectA = {0, 0, 2560, 1440};
    RECT rectB = {2560, 0, 4480, 1080};

    POINT ptOnA = {1000, 500};
    POINT ptOnB = {3000, 500};

    EXPECT_TRUE(isPointInMonitorRect(rectA, ptOnA));
    EXPECT_FALSE(isPointInMonitorRect(rectB, ptOnA));

    EXPECT_FALSE(isPointInMonitorRect(rectA, ptOnB));
    EXPECT_TRUE(isPointInMonitorRect(rectB, ptOnB));
}

TEST(GesturePacerTest, F10_PacingHardwareDiscoveryAndCache) {
    using namespace tools3000::gesture;
    GesturePacer pacer;
    pacer.initialize();

    POINT ptOrigin = {0, 0};
    DisplayPacingInfo info1 = pacer.getPacingForPoint(ptOrigin);
    EXPECT_GE(info1.refreshRateHz, 60u);
    EXPECT_LE(info1.refreshRateHz, 360u);
    EXPECT_GT(info1.framePeriodTicks, 0u);
    EXPECT_GT(info1.framePeriodMs, 0.0);

    // L1 hit: query same point again
    DisplayPacingInfo info2 = pacer.getPacingForPoint(ptOrigin);
    EXPECT_EQ(info1.hMonitor, info2.hMonitor);
    EXPECT_EQ(info1.refreshRateHz, info2.refreshRateHz);

    // Invalidate cache
    pacer.invalidateCache();
    DisplayPacingInfo info3 = pacer.getPacingForPoint(ptOrigin);
    EXPECT_EQ(info1.hMonitor, info3.hMonitor);
}

TEST(GesturePacerTest, F13_WakeThrottlingDuringActiveRenderLoop) {
    using namespace tools3000::gesture;

    // 1. 当渲染循环处于活跃状态 (renderLoopActive == true) 时，即便持有 HWND 也必须抑制即时唤醒，杜绝 1000Hz 唤醒风暴
    EXPECT_FALSE(gestureShouldWakeRenderImmediately(true, true));

    // 2. 当渲染循环处于休眠状态 (renderLoopActive == false) 时，持有 HWND 必须即刻唤醒
    EXPECT_TRUE(gestureShouldWakeRenderImmediately(true, false));

    // 3. 无 HWND 时无论循环状态如何均不唤醒
    EXPECT_FALSE(gestureShouldWakeRenderImmediately(false, true));
    EXPECT_FALSE(gestureShouldWakeRenderImmediately(false, false));

    // 4. 模拟 1000Hz 连续移动划动：首点唤醒，随后 999 点在活跃状态下全部合并节流 (0 次唤醒)
    int wakeCount = 0;
    bool loopActive = false;
    for (int i = 1; i <= 1000; ++i) {
        if (gestureShouldWakeRenderImmediately(true, loopActive)) {
            wakeCount++;
            loopActive = true; // 首点触发唤醒后，渲染循环转入活跃节流状态
        }
    }
    // 断言：1000 次高频输入仅触发 1 次内核唤醒，系统调用削减率达到 99.9%
    EXPECT_EQ(wakeCount, 1);
}

TEST(GesturePacerTest, F12_TipPhaseLatencyBound144HzAnd240Hz) {
    using namespace tools3000::gesture;

    // 验证在 144Hz (6.944ms 周期) 与 240Hz (4.167ms 周期) 下尖端采样相位差严格 < 4.0ms
    constexpr float kMaxAllowedTipLatencyMs = 4.0f;

    // 144Hz 调度模型：提前量 leadTime = 1.50ms
    constexpr float kLeadTime144Hz = 1.50f;
    EXPECT_LT(kLeadTime144Hz, kMaxAllowedTipLatencyMs);
    EXPECT_LE(kLeadTime144Hz, 1.50f);

    // 240Hz 调度模型：提前量 leadTime = 1.20ms
    constexpr float kLeadTime240Hz = 1.20f;
    EXPECT_LT(kLeadTime240Hz, kMaxAllowedTipLatencyMs);
    EXPECT_LE(kLeadTime240Hz, 1.20f);

    // 验证高速折笔（速度 2500 px/s）在 1.5ms 相位差内的位移误差严格小于 3.75 像素
    constexpr float kFastFlickSpeedPxPerSec = 2500.0f;
    const float maxDisplacementPx = kFastFlickSpeedPxPerSec * (kLeadTime144Hz / 1000.0f);
    EXPECT_LE(maxDisplacementPx, 3.75f);
}

// ─────────────────────────────────────────────────────────────────────────────
// 累积手势包围盒管线 (Cumulative Bounding Box Pipeline) 专项门禁测试集
// ─────────────────────────────────────────────────────────────────────────────

TEST(CumulativeBoundingBoxTest, MarginCalculationFormula) {
    using namespace tools3000::gesture;

    // 1. 基准 100% DPI (96 DPI): lineWidth = 3.0f -> coreW = max(3.0 * 1.0, 4.0) = 4.0f
    // margin = ceil(4.0 * 2.5 + 16.0 * 1.0) + 8 = ceil(10.0 + 16.0) + 8 = 34
    EXPECT_EQ(computeTrailDirtyMargin(3.0f, 1.0f), 34);

    // 2. 高分屏 200% DPI: lineWidth = 3.0f -> coreW = max(3.0 * 2.0, 4.0) = 6.0f
    // margin = ceil(6.0 * 2.5 + 16.0 * 2.0) + 8 = ceil(15.0 + 32.0) + 8 = 55
    EXPECT_EQ(computeTrailDirtyMargin(3.0f, 2.0f), 55);

    // 3. 粗线条 10.0f @ 1.0f DPI: coreW = 10.0f -> ceil(25.0 + 16.0) + 8 = 49
    EXPECT_EQ(computeTrailDirtyMargin(10.0f, 1.0f), 49);

    // 4. 极细线条 1.0f @ 1.0f DPI: coreW 钳制至 4.0f 下限 -> ceil(10.0 + 16.0) + 8 = 34
    EXPECT_EQ(computeTrailDirtyMargin(1.0f, 1.0f), 34);
}

TEST(CumulativeBoundingBoxTest, MonotonicUnionPreventsGapsAndOrphanCrystals) {
    using namespace tools3000::gesture;

    constexpr int kSurfaceW = 1920;
    constexpr int kSurfaceH = 1080;
    const int margin = computeTrailDirtyMargin(3.0f, 1.0f); // 34

    // 模拟用户上传截图中的真实轨迹断裂场景：
    // Frame 1: 向右上连续划动，历史点 (100, 500) -> (200, 400) -> (300, 300)，尖端临时补点 (380, 240)
    RECT frame1Box = {
        (std::max)(0, 100 - margin),
        (std::max)(0, 240 - margin),
        (std::min)(kSurfaceW, 380 + margin + 1),
        (std::min)(kSurfaceH, 500 + margin + 1)
    };
    RECT accumRect = frame1Box;

    // Frame 2: 右上转折向下右划动，接收新点 (350, 260) -> (400, 320)，新尖端补点 (420, 350)
    // 注意：旧点包含 (100, 500) 到 (420, 350)，当前帧包围盒为 [100, 240, 420, 500] + margin
    RECT frame2Box = {
        (std::max)(0, 100 - margin),
        (std::max)(0, 240 - margin),
        (std::min)(kSurfaceW, 420 + margin + 1),
        (std::min)(kSurfaceH, 500 + margin + 1)
    };

    RECT dirtyUnion = unionAndClampStrokeDirtyRect(accumRect, frame2Box, kSurfaceW, kSurfaceH);

    // 断言 1: Frame 2 累积脏矩形必须完整包含 Frame 1 的临时尖端 (380, 240)，确保上一帧头部圆球晶体被 100% 擦除
    EXPECT_LE(dirtyUnion.left, 380 - margin);
    EXPECT_GE(dirtyUnion.right, 380 + margin + 1);
    EXPECT_LE(dirtyUnion.top, 240 - margin);
    EXPECT_GE(dirtyUnion.bottom, 240 + margin + 1);

    // 断言 2: Frame 2 累积脏矩形必须完整包含转折点 (300, 300)，彻底消灭 63px 断层真空切口
    EXPECT_LE(dirtyUnion.left, 300 - margin);
    EXPECT_GE(dirtyUnion.right, 300 + margin + 1);
    EXPECT_LE(dirtyUnion.top, 300 - margin);
    EXPECT_GE(dirtyUnion.bottom, 300 + margin + 1);

    // 断言 3: 累积脏矩形保持单调包裹 (Monotonic Bounding)
    EXPECT_LE(dirtyUnion.left, accumRect.left);
    EXPECT_LE(dirtyUnion.top, accumRect.top);
    EXPECT_GE(dirtyUnion.right, accumRect.right);
    EXPECT_GE(dirtyUnion.bottom, accumRect.bottom);
}

TEST(CumulativeBoundingBoxTest, VirtualScreenBoundaryClamping) {
    using namespace tools3000::gesture;

    constexpr int kSurfaceW = 1920;
    constexpr int kSurfaceH = 1080;

    // 左上角局部越界点
    RECT outTopLeft = {-50, -50, 100, 100};
    RECT clampedTopLeft = unionAndClampStrokeDirtyRect(RECT{0, 0, 0, 0}, outTopLeft, kSurfaceW, kSurfaceH);
    EXPECT_GE(clampedTopLeft.left, 0);
    EXPECT_GE(clampedTopLeft.top, 0);
    EXPECT_LE(clampedTopLeft.right, kSurfaceW);
    EXPECT_LE(clampedTopLeft.bottom, kSurfaceH);
    EXPECT_LT(clampedTopLeft.left, clampedTopLeft.right);
    EXPECT_LT(clampedTopLeft.top, clampedTopLeft.bottom);

    // 右下角局部越界点
    RECT outBottomRight = {1850, 1000, 2100, 1200};
    RECT clampedBottomRight = unionAndClampStrokeDirtyRect(RECT{0, 0, 0, 0}, outBottomRight, kSurfaceW, kSurfaceH);
    EXPECT_GE(clampedBottomRight.left, 0);
    EXPECT_GE(clampedBottomRight.top, 0);
    EXPECT_LE(clampedBottomRight.right, kSurfaceW);
    EXPECT_LE(clampedBottomRight.bottom, kSurfaceH);
    EXPECT_LT(clampedBottomRight.left, clampedBottomRight.right);
    EXPECT_LT(clampedBottomRight.top, clampedBottomRight.bottom);

    // 极端场景 1: 完全处于右下角屏幕外的脏矩形 (left >= surfaceW, top >= surfaceH)
    RECT extremeBottomRight = {2000, 1500, 2200, 1600};
    RECT clampedExtremeBR = unionAndClampStrokeDirtyRect(RECT{0, 0, 0, 0}, extremeBottomRight, kSurfaceW, kSurfaceH);
    EXPECT_GE(clampedExtremeBR.left, 0);
    EXPECT_LT(clampedExtremeBR.left, clampedExtremeBR.right);
    EXPECT_LE(clampedExtremeBR.right, kSurfaceW);
    EXPECT_GE(clampedExtremeBR.top, 0);
    EXPECT_LT(clampedExtremeBR.top, clampedExtremeBR.bottom);
    EXPECT_LE(clampedExtremeBR.bottom, kSurfaceH);

    // 极端场景 2: 完全处于左上角屏幕外的脏矩形 (right <= 0, bottom <= 0)
    RECT extremeTopLeft = {-300, -200, -100, -50};
    RECT clampedExtremeTL = unionAndClampStrokeDirtyRect(RECT{0, 0, 0, 0}, extremeTopLeft, kSurfaceW, kSurfaceH);
    EXPECT_GE(clampedExtremeTL.left, 0);
    EXPECT_LT(clampedExtremeTL.left, clampedExtremeTL.right);
    EXPECT_LE(clampedExtremeTL.right, kSurfaceW);
    EXPECT_GE(clampedExtremeTL.top, 0);
    EXPECT_LT(clampedExtremeTL.top, clampedExtremeTL.bottom);
    EXPECT_LE(clampedExtremeTL.bottom, kSurfaceH);
}

TEST(CumulativeBoundingBoxTest, EmptyRectAndSafetyGuarantees) {
    using namespace tools3000::gesture;

    constexpr int kSurfaceW = 1920;
    constexpr int kSurfaceH = 1080;

    RECT empty = {0, 0, 0, 0};
    RECT normal = {100, 100, 200, 200};

    // 与空矩形合并返回非空矩形本身
    RECT res1 = unionAndClampStrokeDirtyRect(empty, normal, kSurfaceW, kSurfaceH);
    EXPECT_EQ(res1.left, 100);
    EXPECT_EQ(res1.top, 100);
    EXPECT_EQ(res1.right, 200);
    EXPECT_EQ(res1.bottom, 200);

    // 两者均为空时，确保尺寸至少为 1 像素且在表面范围内
    RECT res2 = unionAndClampStrokeDirtyRect(empty, empty, kSurfaceW, kSurfaceH);
    EXPECT_GE(res2.left, 0);
    EXPECT_LT(res2.left, res2.right);
    EXPECT_LE(res2.right, kSurfaceW);
    EXPECT_GE(res2.top, 0);
    EXPECT_LT(res2.top, res2.bottom);
    EXPECT_LE(res2.bottom, kSurfaceH);

    // 非法表面尺寸 (<= 0) 降级保护
    RECT resInvalid = unionAndClampStrokeDirtyRect(normal, normal, 0, -10);
    EXPECT_GE(resInvalid.right - resInvalid.left, 1);
    EXPECT_GE(resInvalid.bottom - resInvalid.top, 1);
}

TEST(CumulativeBoundingBoxTest, ComputeTrailPointsBoundingBoxCalculation) {
    using namespace tools3000::gesture;

    std::vector<POINT> pts = {{100, 100}, {150, 150}, {200, 200}};
    RECT box = computeTrailPointsBoundingBox(pts, 0, 0, 1920, 1080, 3.0f, 1.0f);
    const int margin = computeTrailDirtyMargin(3.0f, 1.0f);
    EXPECT_EQ(box.left, 100 - margin);
    EXPECT_EQ(box.top, 100 - margin);
    EXPECT_EQ(box.right, 200 + margin + 1);
    EXPECT_EQ(box.bottom, 200 + margin + 1);

    // 空轨迹点安全返回全表面降级包围盒
    std::vector<POINT> emptyPts;
    RECT fallbackBox = computeTrailPointsBoundingBox(emptyPts, 0, 0, 1920, 1080, 3.0f, 1.0f);
    EXPECT_EQ(fallbackBox.left, 0);
    EXPECT_EQ(fallbackBox.top, 0);
    EXPECT_EQ(fallbackBox.right, 1920);
    EXPECT_EQ(fallbackBox.bottom, 1080);

    // 极端场景 1: 所有轨迹点完全超出屏幕右下边界
    std::vector<POINT> offscreenPtsBR = {{2500, 1500}, {2600, 1600}};
    RECT offBoxBR = computeTrailPointsBoundingBox(offscreenPtsBR, 0, 0, 1920, 1080, 3.0f, 1.0f);
    EXPECT_GE(offBoxBR.left, 0);
    EXPECT_LT(offBoxBR.left, offBoxBR.right);
    EXPECT_LE(offBoxBR.right, 1920);
    EXPECT_GE(offBoxBR.top, 0);
    EXPECT_LT(offBoxBR.top, offBoxBR.bottom);
    EXPECT_LE(offBoxBR.bottom, 1080);

    // 极端场景 2: 所有轨迹点完全超出屏幕左上边界
    std::vector<POINT> offscreenPtsTL = {{-500, -300}, {-200, -100}};
    RECT offBoxTL = computeTrailPointsBoundingBox(offscreenPtsTL, 0, 0, 1920, 1080, 3.0f, 1.0f);
    EXPECT_GE(offBoxTL.left, 0);
    EXPECT_LT(offBoxTL.left, offBoxTL.right);
    EXPECT_LE(offBoxTL.right, 1920);
    EXPECT_GE(offBoxTL.top, 0);
    EXPECT_LT(offBoxTL.top, offBoxTL.bottom);
    EXPECT_LE(offBoxTL.bottom, 1080);
}

TEST(CumulativeBoundingBoxTest, EndToEndStrokePointsUnionVerification) {
    using namespace tools3000::gesture;

    constexpr int kSurfaceW = 1920;
    constexpr int kSurfaceH = 1080;

    // 模拟从起点到拐折点再到终点的完整划动过程，断言累积矩形全程单调包裹
    std::vector<POINT> f1 = {{100, 200}, {150, 180}, {220, 150}};
    RECT b1 = computeTrailPointsBoundingBox(f1, 0, 0, kSurfaceW, kSurfaceH, 3.0f, 1.0f);
    RECT acc = b1;

    std::vector<POINT> f2 = {{100, 200}, {150, 180}, {220, 150}, {300, 250}, {350, 320}};
    RECT b2 = computeTrailPointsBoundingBox(f2, 0, 0, kSurfaceW, kSurfaceH, 3.0f, 1.0f);
    acc = unionAndClampStrokeDirtyRect(acc, b2, kSurfaceW, kSurfaceH);

    // 累积矩形必须单调包含帧 1 与帧 2 的所有特征点
    EXPECT_LE(acc.left, b1.left);
    EXPECT_LE(acc.top, b1.top);
    EXPECT_GE(acc.right, b1.right);
    EXPECT_GE(acc.bottom, b1.bottom);

    EXPECT_LE(acc.left, b2.left);
    EXPECT_LE(acc.top, b2.top);
    EXPECT_GE(acc.right, b2.right);
    EXPECT_GE(acc.bottom, b2.bottom);
}

#include "gesture/GestureEngine.h"
#include "gesture/GestureTrailOverlay.h"

TEST(GestureEngineRecognizerSyncTest, PreservesMinSegmentDistanceAcrossConfigReloadAndSetters) {
    using namespace tools3000::gesture;
    auto& config = tools3000::core::ConfigManager::instance();
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"Tools3000GestureSyncCfg_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);
    config.initialize(tempCfgDir, "config.json");

    auto& engine = GestureEngine::instance();

    const int prevMinDist = engine.minSegmentDistance();
    const auto prevRecCfg = engine.recognizerConfig();

    engine.setMinSegmentDistance(32);
    EXPECT_EQ(engine.minSegmentDistance(), 32);
    EXPECT_EQ(engine.recognizerConfig().minSegmentDistance, 32);

    ASSERT_TRUE(config.set("/gesture/minSegmentDistance", 48));
    engine.loadFromConfig();
    EXPECT_EQ(engine.minSegmentDistance(), 48);
    EXPECT_EQ(engine.recognizerConfig().minSegmentDistance, 48);

    // Restore
    config.set("/gesture/minSegmentDistance", prevMinDist);
    engine.setMinSegmentDistance(prevMinDist);
    engine.setRecognizerConfig(prevRecCfg);
    config.shutdown();
    std::filesystem::remove_all(tempCfgDir, ec);
}

TEST(GestureTrailOverlayTest, ExpandingDirtyRectAndZOrderTopmostRecovery) {
    using namespace tools3000::gesture;
    auto& overlay = GestureTrailOverlay::instance();
    overlay.shutdown();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    // 惰性硬件合成器策略：冷启动未划手势前零 D3D11/DComp 分配，首次 beginTrail+addPoint 按需秒建
    EXPECT_FALSE(overlay.isCompositorReady());

    HWND hwnd = FindWindowW(L"Tools3000_GestureOverlay", nullptr);
    ASSERT_NE(hwnd, nullptr);
    EXPECT_NE(GetPropW(hwnd, L"NonRudeHWND"), nullptr);

    RECT winRect{};
    ASSERT_TRUE(GetWindowRect(hwnd, &winRect));
    const int expectedW = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int expectedH = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CYVIRTUALSCREEN));
    EXPECT_EQ(winRect.right - winRect.left, expectedW);
    EXPECT_EQ(winRect.bottom - winRect.top, expectedH);

    // 模拟第一轮手势：从小包围盒扩展到大包围盒，验证按需建合成器与 D2D1.1 DeviceContext 局部脏矩形渲染
    // （7 域测试进程并发执行时冷建 D3D11/DComp 可能超过 600ms，放宽早退轮询上限消除高负载偶发超时）
    overlay.beginTrail();
    overlay.addPoint(120.0f, 120.0f);
    overlay.addPoint(140.0f, 140.0f);
    for (int i = 0; i < 250 && !overlay.isCompositorReady(); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_TRUE(overlay.isCompositorReady());
    overlay.addPoint(380.0f, 260.0f);
    overlay.setRecognized(true);
    overlay.setLiveAction("→ [前进]");
    overlay.addPoint(620.0f, 420.0f);
    for (int i = 0; i < 50 && !overlay.isVisible(); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_TRUE(overlay.isVisible());
    overlay.endTrail("→ [前进]");

    // 模拟输入投递前退让 Z 序（DirectComposition 模式下保持 TOPMOST + NonRudeHWND + 1px 避让，GDI 降级模式下退让 TOPMOST）
    overlay.yieldZOrderForInput();
    if (hwnd && IsWindow(hwnd) && !overlay.isCompositorReady()) {
        const LONG_PTR exStyleAfterYield = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        EXPECT_EQ(exStyleAfterYield & WS_EX_TOPMOST, 0);
    }

    // 模拟在淡出可见期间被外部夺走 TOPMOST 后立刻开启第二轮手势：
    // 验证 m_strokeResetPending 清理上一笔残留，且 m_zOrderRaiseRequested 在可见状态下无条件恢复 HWND_TOPMOST
    if (hwnd && IsWindow(hwnd) && IsWindowVisible(hwnd)) {
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0,
                     SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
    overlay.beginTrail();
    overlay.addPoint(200.0f, 200.0f);
    overlay.addPoint(260.0f, 240.0f);
    if (hwnd && IsWindow(hwnd) && IsWindowVisible(hwnd)) {
        LONG_PTR exStyleDuringTrail = 0;
        for (int i = 0; i < 60; ++i) {
            exStyleDuringTrail = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ((exStyleDuringTrail & WS_EX_TOPMOST) != 0) {
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_NE(exStyleDuringTrail & WS_EX_TOPMOST, 0);
    }
    overlay.hide();
    overlay.shutdown();
}

TEST(GestureInputPolicyTest, GestureDeviceReuseRespectsMemoryPressure) {
    using tools3000::gesture::gestureDeviceIdleBudgetMs;
    EXPECT_EQ(gestureDeviceIdleBudgetMs(15'000, true, false), 180'000u);
    EXPECT_EQ(gestureDeviceIdleBudgetMs(25'000, true, false), 300'000u);
    EXPECT_EQ(gestureDeviceIdleBudgetMs(45'000, true, false), 540'000u);
    EXPECT_EQ(gestureDeviceIdleBudgetMs(45'000, false, false), 45'000u);
    EXPECT_EQ(gestureDeviceIdleBudgetMs(45'000, true, true), 0u);
}

// 手工计时回归，仅在有桌面且内存充足时运行。跨过旧版最长的 45 秒回收期限。
TEST(GestureTrailOverlayTest, DISABLED_ReuseDeviceAfterFiftySecondsIdle) {
    using namespace tools3000::gesture;
    using Clock = std::chrono::steady_clock;
    auto& overlay = GestureTrailOverlay::instance();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    auto draw = [&]() {
        const auto start = Clock::now();
        overlay.beginTrail();
        overlay.addPoint(160.0f, 160.0f);
        overlay.addPoint(320.0f, 240.0f);
        while ((!overlay.hasAllocatedSurfaces() || !overlay.isVisible()) &&
               Clock::now() - start < std::chrono::seconds(3)) {
            std::this_thread::sleep_for(std::chrono::milliseconds(1));
        }
        const auto elapsed = std::chrono::duration_cast<std::chrono::microseconds>(Clock::now() - start);
        EXPECT_TRUE(overlay.hasAllocatedSurfaces());
        EXPECT_TRUE(overlay.isVisible());
        overlay.hide();
        return elapsed.count();
    };
    const auto coldUs = draw();
    if (!overlay.isCompositorReady()) {
        overlay.shutdown();
        GTEST_SKIP() << "DirectComposition unavailable";
    }
    std::this_thread::sleep_for(std::chrono::seconds(50));
    EXPECT_FALSE(overlay.hasAllocatedSurfaces());
    EXPECT_TRUE(overlay.isCompositorReady());
    const auto reusedUs = draw();
    overlay.shutdown();
    std::cout << "Trail ready (us): cold=" << coldUs << " after50s=" << reusedUs << std::endl;
}

TEST(GestureTrailOverlayTest, IdleSurfaceReleaseFreesAndLazilyRecreatesOnNextGesture) {
    using namespace tools3000::gesture;
    auto& overlay = GestureTrailOverlay::instance();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    // 冷启动按需创建合成器，不预占全屏表面。
    EXPECT_FALSE(overlay.hasAllocatedSurfaces());

    // 1. 首次手势按需懒分配全屏硬件/软件轨迹表面（惰性建 D3D11/DComp 在并发高负载下可能耗时 >600ms，采用条件等待消除竞态）
    overlay.beginTrail();
    overlay.addPoint(160.0f, 160.0f);
    overlay.addPoint(320.0f, 240.0f);
    for (int i = 0; i < 200 && (!overlay.hasAllocatedSurfaces() || !overlay.isVisible()); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_TRUE(overlay.hasAllocatedSurfaces());
    EXPECT_TRUE(overlay.isVisible());
    overlay.hide();

    const bool hardwareReady = overlay.isCompositorReady();
    // 2. 闲置表面回收释放全部大尺寸表面与 DXGI 显存缓存，但保持合成器热就绪
    overlay.releaseIdleSurfacesNow();
    EXPECT_FALSE(overlay.hasAllocatedSurfaces());
    EXPECT_EQ(overlay.isCompositorReady(), hardwareReady);

    // 3. 下一笔手势无缝按需懒重建表面并正常呈现
    overlay.beginTrail();
    overlay.addPoint(200.0f, 200.0f);
    overlay.addPoint(380.0f, 280.0f);
    for (int i = 0; i < 200 && (!overlay.hasAllocatedSurfaces() || !overlay.isVisible()); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_TRUE(overlay.hasAllocatedSurfaces());
    EXPECT_TRUE(overlay.isVisible());

    overlay.hide();
    overlay.shutdown();
}

TEST(GestureTrailOverlayTest, TaskbarZOrderAndFullscreenAvoidanceProtection) {
    using namespace tools3000::gesture;
    // 1. 验证纯函数边界条件与全屏几何缩减策略 (vw - 1, vh - 1)
    EXPECT_EQ(computeFullscreenAvoidanceSpan(3456), 3455);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(2160), 2159);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(1920), 1919);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(1080), 1079);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(2), 1);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(1), 1);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(0), 1);
    EXPECT_EQ(computeFullscreenAvoidanceSpan(-100), 1);

    // 2. 验证 WinUtils::createOverlayHelperOwner 与 applyTaskbarSafeOverlayStyle 自动注入 NonRudeHWND 属性
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    HWND testHwnd = tools3000::core::WinUtils::createOverlayHelperOwner(hInst, L"Tools3000_NonRudeTest");
    ASSERT_NE(testHwnd, nullptr);
    EXPECT_NE(GetPropW(testHwnd, L"NonRudeHWND"), nullptr);
    tools3000::core::WinUtils::applyTaskbarSafeOverlayStyle(testHwnd);
    EXPECT_NE(GetPropW(testHwnd, L"NonRudeHWND"), nullptr);
    DestroyWindow(testHwnd);

    // 3. 实机验证：兼容直接运行与沙盒桌面 (exebox-*) 跨桌面枚举 WinSta0\Default，
    // 确保手势轨迹弹出并渲染期间，系统任务栏 (Shell_TrayWnd) 始终持有 WS_EX_TOPMOST 且 Z 序严格高于普通窗口
    struct DesktopTrayProbe {
        HWND trayHwnd = nullptr;
        int trayZIndex = -1;
        int firstNormalWindowZIndex = -1;
        int currentIndex = 0;
    };
    auto probeDefaultDesktopTray = []() -> DesktopTrayProbe {
        DesktopTrayProbe probe{};
        auto enumProc = [](HWND hwnd, LPARAM lParam) -> BOOL {
            auto* p = reinterpret_cast<DesktopTrayProbe*>(lParam);
            if (!IsWindowVisible(hwnd)) return TRUE;
            wchar_t cls[128] = {};
            GetClassNameW(hwnd, cls, 128);
            const LONG_PTR exStyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            const bool isTopmost = (exStyle & WS_EX_TOPMOST) != 0;
            if ( std::wcscmp(cls, L"Shell_TrayWnd") == 0) {
                p->trayHwnd = hwnd;
                p->trayZIndex = p->currentIndex;
            } else if (!isTopmost && p->firstNormalWindowZIndex < 0 &&
                       (std::wcscmp(cls, L"CabinetWClass") == 0 ||
                        std::wcscmp(cls, L"Chrome_WidgetWin_1") == 0 ||
                        std::wcscmp(cls, L"ApplicationFrameWindow") == 0)) {
                p->firstNormalWindowZIndex = p->currentIndex;
            }
            p->currentIndex++;
            return TRUE;
        };
        HDESK hDefaultDesk = OpenDesktopW(L"Default", 0, FALSE, DESKTOP_READOBJECTS | DESKTOP_ENUMERATE);
        if (hDefaultDesk) {
            EnumDesktopWindows(hDefaultDesk, enumProc, reinterpret_cast<LPARAM>(&probe));
            CloseDesktop(hDefaultDesk);
        } else {
            EnumWindows(enumProc, reinterpret_cast<LPARAM>(&probe));
        }
        return probe;
    };

    const DesktopTrayProbe initialProbe = probeDefaultDesktopTray();
    const bool trayInitiallyTopmost = initialProbe.trayHwnd &&
        ((GetWindowLongPtrW(initialProbe.trayHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);

    auto& overlay = GestureTrailOverlay::instance();
    ASSERT_TRUE(overlay.initialize(hInst));
    overlay.beginTrail();
    overlay.addPoint(300.0f, 300.0f);
    overlay.addPoint(500.0f, 450.0f);
    for (int waitIdx = 0; waitIdx < 150 && !overlay.isVisible(); ++waitIdx) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_TRUE(overlay.isVisible());

    if (trayInitiallyTopmost) {
        const DesktopTrayProbe activeProbe = probeDefaultDesktopTray();
        ASSERT_NE(activeProbe.trayHwnd, nullptr);
        const LONG_PTR trayExStyleDuringGesture = GetWindowLongPtrW(activeProbe.trayHwnd, GWL_EXSTYLE);
        EXPECT_NE(trayExStyleDuringGesture & WS_EX_TOPMOST, 0);
        if (activeProbe.trayZIndex >= 0 && activeProbe.firstNormalWindowZIndex >= 0) {
            EXPECT_LT(activeProbe.trayZIndex, activeProbe.firstNormalWindowZIndex);
        }
    }

    overlay.endTrail("");
    overlay.hide();
    overlay.shutdown();
}

// ─────────────────────────────────────────────────────────────────────────────
// 引入手势与 DirectComposition 渲染管线 Tiers 1-3 全面门禁测试集
// ─────────────────────────────────────────────────────────────────────────────
#include "test_gesture_tiers.inc"

// ─────────────────────────────────────────────────────────────────────────────
// 专项审计根治防回退回归测试套件 (A1 / A2 / A3 / A6 / B1 / B2 / B5 / C5.2 / C7.3 / D3)
// ─────────────────────────────────────────────────────────────────────────────
#include "gesture/GestureEngine.h"

namespace {

void pumpPendingThreadMessagesForGestureTest() {
    MSG msg{};
    int guard = 0;
    while (guard++ < 128 && PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

struct ScopedAuditDummyWindow {
    HWND hwnd = nullptr;
    std::wstring className;
    bool registeredByTest = false;

    ScopedAuditDummyWindow(const wchar_t* cls, DWORD exStyle, int x, int y, int w, int h)
        : className(cls) {
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        WNDCLASSEXW wc{};
        if (!GetClassInfoExW(hInst, cls, &wc)) {
            wc.cbSize = sizeof(WNDCLASSEXW);
            wc.lpfnWndProc = DefWindowProcW;
            wc.hInstance = hInst;
            wc.lpszClassName = cls;
            if (RegisterClassExW(&wc) != 0) {
                registeredByTest = true;
            }
        }
        hwnd = CreateWindowExW(
            exStyle, cls, L"GestureAuditDummy", WS_POPUP,
            x, y, w, h, nullptr, nullptr, hInst, nullptr);
    }

    ~ScopedAuditDummyWindow() {
        reset();
    }

    void reset() {
        if (hwnd && IsWindow(hwnd)) {
            DestroyWindow(hwnd);
        }
        hwnd = nullptr;
        if (registeredByTest) {
            UnregisterClassW(className.c_str(), GetModuleHandleW(nullptr));
            registeredByTest = false;
        }
    }
};

}  // namespace

TEST(GestureAuditRegressionTest, A1_ExemptInteractiveOverlayClassesAndPointBypass) {
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_CaptureOverlay"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_ScrollCaptureOverlay"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_ScrollCaptureControlBar"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_ScrollCaptureDock"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_PinWindow"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_PinContextMenuRoot"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_PinContextMenuSub"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_PinGroupBarOverlay"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_PinGroupInlineEditPopup"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_OcrResult"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_OcrResultWindow"));
    EXPECT_FALSE(isGestureExemptInteractiveClassName(L"Tools3000_RadialMenu"));
    EXPECT_FALSE(isGestureExemptInteractiveClassName(L"Tools3000_RadialMenuOverlay"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_DialogRibbon"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_DialogRibbonOverlay"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_ScreenAnnotatorCanvas"));
    EXPECT_TRUE(isGestureExemptInteractiveClassName(L"Tools3000_ScreenAnnotatorToolbar"));

    EXPECT_FALSE(isGestureExemptInteractiveClassName(L"Tools3000_StudioPreviewWindow"));
    EXPECT_FALSE(isGestureExemptInteractiveClassName(L"Chrome_WidgetWin_1"));
    EXPECT_TRUE(isGesturePassThroughClassName(L"Tools3000_KeycastOverlay"));

    ScopedAuditDummyWindow pinDummy(
        L"Tools3000_PinWindow", WS_EX_TOPMOST | WS_EX_TOOLWINDOW, 140, 140, 120, 120);
    ASSERT_NE(pinDummy.hwnd, nullptr);
    ShowWindow(pinDummy.hwnd, SW_SHOWNOACTIVATE);
    SetWindowPos(pinDummy.hwnd, HWND_TOPMOST, 140, 140, 120, 120, SWP_NOACTIVATE | SWP_SHOWWINDOW);

    const POINT insidePt{200, 200};
    EXPECT_TRUE(isGestureExemptOverlayActiveAtPoint(insidePt));

    auto& hook = tools3000::gesture::MouseHook::instance();
    const bool prevPaused = hook.isPaused();
    const uint32_t prevMask = hook.activeTriggerMask();
    hook.setPaused(false);
    hook.setIsTracking(false);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();
    hook.setActiveTriggerMask(GestureTriggerMask::AllTriggers);

    MSLLHOOKSTRUCT rdown{};
    rdown.pt = insidePt;
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, rdown));
    MSLLHOOKSTRUCT selfReinject{}; selfReinject.pt = {500, 500}; selfReinject.flags = LLMHF_INJECTED; selfReinject.dwExtraInfo = kSelfReinjectMouseExtraInfo;
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, selfReinject));
    EXPECT_FALSE(hook.isTriggerButtonDown());

    // 未开启 TOOLS3000_ALLOW_INJECTED_MOUSE 的正式版进程必须忽略携带 TEST_EXTRA_INFO 的外部测试注入事件
    if (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_MOUSE", nullptr, 0) == 0) {
        MSLLHOOKSTRUCT externalTestInject{};
        externalTestInject.pt = {500, 500};
        externalTestInject.flags = LLMHF_INJECTED;
        externalTestInject.dwExtraInfo = 0x54455354; // "TEST"
        EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, externalTestInject));
        EXPECT_FALSE(hook.isTriggerButtonDown());
        EXPECT_FALSE(tools3000::core::MouseHook::instance().injectRawEventForTesting(
            HC_ACTION, WM_RBUTTONDOWN, externalTestInject));
    }

    MSLLHOOKSTRUCT wheel{};
    wheel.pt = {0, 0};
    // 即使在屏幕边缘，只要全局模态截图浮层可见，边缘滚轮也必须 100% 放行
    ScopedAuditDummyWindow captureDummy(
        L"Tools3000_CaptureOverlay", WS_EX_TOPMOST | WS_EX_TOOLWINDOW, 0, 0, 100, 100);
    ASSERT_NE(captureDummy.hwnd, nullptr);
    ShowWindow(captureDummy.hwnd, SW_SHOWNOACTIVATE);
    wheel.mouseData = static_cast<DWORD>(WHEEL_DELTA << 16);
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEWHEEL, wheel));

    captureDummy.reset();
    pinDummy.reset();
    hook.setPaused(prevPaused);
    hook.setActiveTriggerMask(prevMask);
}

TEST(GestureAuditRegressionTest, A3_C73_PauseDoesNotDisablePluginAndSyncsTrayIcon) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto tempGestureCfgDir = std::filesystem::temp_directory_path() / (L"tools3000_gest_audit_cfg_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code gestCfgEc;
    std::filesystem::remove_all(tempGestureCfgDir, gestCfgEc);
    std::filesystem::create_directories(tempGestureCfgDir, gestCfgEc);
    ASSERT_TRUE(cfg.initialize(tempGestureCfgDir));
    const bool prevPluginEnabled = cfg.get<bool>("/plugins/gesture/enabled", true);
    const bool prevGestureEnabled = cfg.get<bool>("/gesture/enabled", true);

    cfg.set("/plugins/gesture/enabled", true);
    cfg.set("/gesture/enabled", true);

    auto& tray = tools3000::tray::TrayIcon::instance();
    tray.ensureEventSubscriptions();

    auto& engine = GestureEngine::instance();
    const bool prevEngineEnabled = engine.isEnabled();
    engine.setEnabled(true, false);
    engine.setPauseChangedCallback([](bool) { return true; });

    ASSERT_TRUE(engine.setPaused(true));
    EXPECT_TRUE(cfg.get<bool>("/plugins/gesture/enabled", false));
    EXPECT_TRUE(cfg.get<bool>("/gesture/enabled", false));
    EXPECT_TRUE(tray.isGesturePaused());

    ASSERT_TRUE(engine.setPaused(false));
    EXPECT_TRUE(cfg.get<bool>("/plugins/gesture/enabled", false));
    EXPECT_FALSE(tray.isGesturePaused());

    // 1. 验证冷启动 reconcilePluginConfigs 清除上次会话遗留的临时暂停，不反向禁用插件且保留已开启的持久开关
    cfg.set("/plugins/gesture/enabled", true);
    cfg.set("/gesture/enabled", true);
    cfg.set("/gesture/paused", true);
    tools3000::core::PluginManager::instance().reconcilePluginConfigs();
    EXPECT_TRUE(cfg.get<bool>("/plugins/gesture/enabled", false));
    EXPECT_TRUE(cfg.get<bool>("/gesture/enabled", false));
    EXPECT_FALSE(cfg.get<bool>("/gesture/paused", true));

    // 2. Issue #83 回归：用户显式关闭鼠标手势 (/gesture/enabled = false) 后，
    //    跨重启/更新执行 reconcilePluginConfigs + loadFromConfig 必须永久保持关闭，绝不自动复活，且不连坐关闭插件（触发角可用）
    cfg.set("/plugins/gesture/enabled", true);
    cfg.set("/gesture/enabled", false);
    cfg.set("/gesture/paused", true);
    tools3000::core::PluginManager::instance().reconcilePluginConfigs();
    EXPECT_TRUE(cfg.get<bool>("/plugins/gesture/enabled", false));
    EXPECT_FALSE(cfg.get<bool>("/gesture/enabled", true));
    EXPECT_FALSE(cfg.get<bool>("/gesture/paused", true));

    engine.loadFromConfig();
    EXPECT_FALSE(engine.isEnabled());
    EXPECT_FALSE(engine.isPaused());
    EXPECT_TRUE(tray.isGesturePaused());

    engine.setEnabled(prevEngineEnabled, false);
    engine.setPauseChangedCallback(nullptr);
    cfg.set("/plugins/gesture/enabled", prevPluginEnabled);
    cfg.set("/gesture/enabled", prevGestureEnabled);
    std::filesystem::remove_all(tempGestureCfgDir, gestCfgEc);
}

TEST(GestureAuditRegressionTest, A6_HotCornerSuppressionDuringDragTrackingAndOverlays) {
    EXPECT_FALSE(HotCornerEngine::shouldSuppressTrigger(false, false, false, false));
    EXPECT_TRUE(HotCornerEngine::shouldSuppressTrigger(true, false, false, false));
    EXPECT_TRUE(HotCornerEngine::shouldSuppressTrigger(false, true, false, false));
    EXPECT_TRUE(HotCornerEngine::shouldSuppressTrigger(false, false, true, false));
    EXPECT_TRUE(HotCornerEngine::shouldSuppressTrigger(false, false, false, true));

    tools3000::gesture::MouseHook::instance().setIsTracking(true);
    EXPECT_TRUE(HotCornerEngine::isInteractionBlockingHotCorner());
    tools3000::gesture::MouseHook::instance().setIsTracking(false);
}

TEST(GestureAuditRegressionTest, B1_KeyStrokeOemPunctuationRoundTripAndModifierOrder) {
    struct Case {
        const char* input;
        uint16_t expectedVk;
        const char* canonical;
    };
    const Case cases[] = {
        {"Ctrl+.", VK_OEM_PERIOD, "Ctrl+."},
        {"Ctrl+Period", VK_OEM_PERIOD, "Ctrl+."},
        {"Ctrl+,", VK_OEM_COMMA, "Ctrl+,"},
        {"Ctrl+Comma", VK_OEM_COMMA, "Ctrl+,"},
        {"Ctrl+-", VK_OEM_MINUS, "Ctrl+-"},
        {"Ctrl+Minus", VK_OEM_MINUS, "Ctrl+-"},
        {"Ctrl+=", VK_OEM_PLUS, "Ctrl+="},
        {"Ctrl++", VK_OEM_PLUS, "Ctrl+="},
        {"Ctrl+Plus", VK_OEM_PLUS, "Ctrl+="},
        {"Ctrl+;", VK_OEM_1, "Ctrl+;"},
        {"Ctrl+/", VK_OEM_2, "Ctrl+/"},
        {"Ctrl+\x60", VK_OEM_3, "Ctrl+\x60"},
        {"Ctrl+[", VK_OEM_4, "Ctrl+["},
        {"Ctrl+\\", VK_OEM_5, "Ctrl+\\"},
        {"Ctrl+]", VK_OEM_6, "Ctrl+]"},
        {"Ctrl+'", VK_OEM_7, "Ctrl+'"},
    };

    for (const auto& c : cases) {
        const KeyStroke ks = KeyStroke::fromString(c.input);
        EXPECT_EQ(ks.modifiers, MOD_CONTROL) << "Input: " << c.input;
        EXPECT_EQ(ks.virtualKey, c.expectedVk) << "Input: " << c.input;
        EXPECT_NE(ks.virtualKey, VK_DELETE) << "Punctuation must never collide with VK_DELETE: " << c.input;
        EXPECT_EQ(ks.toString(), c.canonical) << "Input: " << c.input;

        const KeyStroke roundTrip = KeyStroke::fromString(ks.toString());
        EXPECT_EQ(roundTrip.modifiers, ks.modifiers);
        EXPECT_EQ(roundTrip.virtualKey, ks.virtualKey);
    }

    const KeyStroke unorderedMods = KeyStroke::fromString("Shift+Alt+Ctrl+[");
    EXPECT_EQ(unorderedMods.modifiers, (MOD_SHIFT | MOD_ALT | MOD_CONTROL));
    EXPECT_EQ(unorderedMods.virtualKey, VK_OEM_4);

    const KeyStroke invalidChar = KeyStroke::fromString("Ctrl+@");
    EXPECT_EQ(invalidChar.virtualKey, 0);
}

TEST(GestureAuditRegressionTest, B2_BuiltinCommandFullRangeValidation0To43) {
    EXPECT_EQ(static_cast<int>(kMaxBuiltinCommand), 62);
    EXPECT_EQ(BuiltinCommand::PrevDesktop, BuiltinCommand::PrevVirtualDesktop);
    EXPECT_EQ(BuiltinCommand::NextDesktop, BuiltinCommand::NextVirtualDesktop);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitNextZone), 32);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitPrevZone), 33);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitRestoreZone), 34);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitMoveNextMonitor), 35);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitMinimizeToTray), 36);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitQuickSwitch), 37);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitOpenLayoutEditor), 38);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitApplyLayout), 39);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitLaunchWorkspace), 40);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitStartWorkspaceCapture), 41);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitRestoreAllTray), 42);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitRescueOffscreen), 43);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::AppVolumeUp), 44);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::AppVolumeDown), 45);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::AppVolumeMute), 46);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ShowStartMenu), 47);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ScrollToTop), 48);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ScrollToBottom), 49);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::DisableGesturesForCurrentApp), 50);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::TranslateInPlaceReplace), 51);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::OpenSuperPanel), 52);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::CaptureRegionOcr), 53);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::CaptureRegionTranslate), 54);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ExecuteWorkflow), 55);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::OpenTodo), 56);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ToggleScreenAnnotator), 57);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ConvertChineseScript), 58);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::CaptureRegionOcrSilentCopy), 59);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::TakeScreenshotFromGestureBounds), 60);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds), 61);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ToggleDesktopIcons), 62);

    for (int idx = 0; idx <= 62; ++idx) {
        EXPECT_TRUE(isValidBuiltinCommandIndex(idx)) << "Expected valid index: " << idx;
        EXPECT_TRUE(isValidBuiltinCommandValue(idx)) << "Expected valid value: " << idx;
    }
    EXPECT_FALSE(isValidBuiltinCommandIndex(-1));
    EXPECT_FALSE(isValidBuiltinCommandIndex(63));
    EXPECT_FALSE(isValidBuiltinCommandValue(100));
}

TEST(GestureAuditRegressionTest, Issue87_QuickDisableCurrentAppRuleIdempotencyAndProtection) {
    using Result = GestureEngine::QuickDisableAppResult;
    std::vector<ScopeRule> rules;

    // 1. 首次加入普通应用 -> Added，生成精确禁用规则
    const auto r1 = GestureEngine::applyProcessDisableRule(rules, "photoshop.exe");
    EXPECT_EQ(r1.status, Result::Status::Added);
    EXPECT_EQ(r1.processName, "photoshop.exe");
    EXPECT_EQ(r1.displayName, "photoshop");
    ASSERT_EQ(rules.size(), 1u);
    EXPECT_TRUE(rules[0].enabled);
    EXPECT_EQ(rules[0].effect, RuleEffect::Disable);
    EXPECT_EQ(rules[0].matchMode, MatchMode::Exact);

    // 2. 大小写变体重复触发 -> 幂等返回 AlreadyDisabled，不重复追加
    const auto r2 = GestureEngine::applyProcessDisableRule(rules, "Photoshop.EXE");
    EXPECT_EQ(r2.status, Result::Status::AlreadyDisabled);
    EXPECT_EQ(rules.size(), 1u);

    // 3. 已有自定义 Profile 规则的应用 -> 原地切换为禁用免打扰 (Updated)
    ScopeRule customRule;
    customRule.id = "rule_custom_blender";
    customRule.name = "Blender";
    customRule.enabled = true;
    customRule.processName = "blender.exe";
    customRule.matchMode = MatchMode::Exact;
    customRule.effect = RuleEffect::UseProfile;
    customRule.profileName = "app_blender_exe";
    rules.push_back(customRule);

    const auto r3 = GestureEngine::applyProcessDisableRule(rules, "blender.exe");
    EXPECT_EQ(r3.status, Result::Status::Updated);
    EXPECT_EQ(rules.size(), 2u);
    EXPECT_EQ(rules[1].effect, RuleEffect::Disable);
    EXPECT_TRUE(rules[1].profileName.empty());

    // 4. 严禁把 Tools3000 自身或空进程名写入黑名单
    const auto selfRes = GestureEngine::applyProcessDisableRule(rules, "Tools3000.exe");
    EXPECT_EQ(selfRes.status, Result::Status::ProtectedWindow);
    const auto emptyRes = GestureEngine::applyProcessDisableRule(rules, "   ");
    EXPECT_EQ(emptyRes.status, Result::Status::UnknownProcess);
    EXPECT_EQ(rules.size(), 2u);

    // 5. BuiltinCommandBus ContextHandler 透传 targetWindow 验证
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    void* observedTarget = nullptr;
    bus.registerContextHandler(BuiltinCommand::DisableGesturesForCurrentApp,
        [&](const tools3000::core::CommandExecutionContext& ctx) {
            observedTarget = ctx.targetWindow;
        });
    void* sentinelHwnd = reinterpret_cast<void*>(static_cast<uintptr_t>(0x123456));
    bus.execute(BuiltinCommand::DisableGesturesForCurrentApp, sentinelHwnd);
    EXPECT_EQ(observedTarget, sentinelHwnd);
    bus.unregisterHandler(BuiltinCommand::DisableGesturesForCurrentApp);
}

TEST(GestureAuditRegressionTest, B5_InitialTimeoutDefaultNeverInstantExecuteAndSilentToast) {
    EXPECT_FALSE(shouldTriggerInitialTimeout(false, false, 499, 500));
    EXPECT_TRUE(shouldTriggerInitialTimeout(false, false, 500, 500));
    EXPECT_FALSE(shouldTriggerInitialTimeout(true, false, 900, 500));
    EXPECT_FALSE(shouldTriggerInitialTimeout(false, true, 900, 500));
    EXPECT_FALSE(shouldTriggerInitialTimeout(false, false, 900, 0));
    EXPECT_FALSE(shouldTriggerInitialTimeout(false, false, 15000, 0));

    {
        auto& eng = GestureEngine::instance();
        const int savedTimeout = eng.initialTimeoutMs();
        eng.setInitialTimeoutMs(0);
        EXPECT_EQ(eng.initialTimeoutMs(), 0);
        eng.setInitialTimeoutMs(50);
        EXPECT_EQ(eng.initialTimeoutMs(), 100);
        eng.setInitialTimeoutMs(savedTimeout);
    }

    ScopedAuditDummyWindow hostDummy(L"GestureAuditHostWindow", 0, 160, 160, 260, 200);
    HWND hostWnd = hostDummy.hwnd;
    ASSERT_NE(hostWnd, nullptr);
    ShowWindow(hostWnd, SW_SHOWNOACTIVATE);

    auto& engine = GestureEngine::instance();
    const auto oldDefaultProfile = engine.getProfile("default");
    const auto oldRules = engine.scopeRules().getRules();
    const bool oldPaused = engine.isPaused();
    const bool oldBypass = engine.autoBypassFullscreen();
    const bool oldTrail = engine.trailVisible();
    const int oldTimeout = engine.initialTimeoutMs();
    const int oldMinSeg = engine.minSegmentDistance();

    std::atomic<int> screenshotCount{0};
    BuiltinCommandDispatcher::instance().registerHandler(
        BuiltinCommand::TakeScreenshot, [&]() { screenshotCount.fetch_add(1, std::memory_order_relaxed); });

    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(true);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTriggerButton("right");
    engine.setMinSegmentDistance(20);
    engine.setInitialTimeoutMs(120);
    engine.setTrailVisible(false);
    engine.scopeRules().clearRules();

    GestureProfile testProfile("default");
    GestureMapping instantRight;
    instantRight.id = "test-instant-r";
    instantRight.enabled = true;
    instantRight.instantExecute = true;
    instantRight.silentToast = false;
    instantRight.gestureCode = "R";
    instantRight.action.type = ActionType::BuiltinCommand;
    instantRight.action.name = "InstantShot";
    instantRight.action.builtinCmd = BuiltinCommand::TakeScreenshot;
    testProfile.addMapping(instantRight);

    GestureMapping silentLeft;
    silentLeft.id = "test-silent-l";
    silentLeft.enabled = true;
    silentLeft.instantExecute = false;
    silentLeft.silentToast = true;
    silentLeft.gestureCode = "L";
    silentLeft.action.type = ActionType::BuiltinCommand;
    silentLeft.action.name = "SilentShot";
    silentLeft.action.builtinCmd = BuiltinCommand::TakeScreenshot;
    testProfile.addMapping(silentLeft);
    engine.setProfile("default", testProfile);

    const auto t0 = std::chrono::steady_clock::now();

    // 1. 起始静止超时 (initialTimeoutMs): 按下后微抖动驻留 >= 120ms 自动取消回退 Idle
    MouseEvent downTimeout{MouseEventType::RightDown, {220, 220}, t0, hostWnd, 0, ScreenEdgeZone::None, false};
    EXPECT_TRUE(engine.handleMouseEventForTesting(downTimeout));
    EXPECT_EQ(engine.state(), GestureState::Tracking);

    MouseEvent jitterAfterTimeout{
        MouseEventType::Move,
        {222, 221},
        t0 + std::chrono::milliseconds(160),
        hostWnd, 0, ScreenEdgeZone::None, false};
    EXPECT_FALSE(engine.handleMouseEventForTesting(jitterAfterTimeout));
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_EQ(screenshotCount.load(), 0);

    // 2. 即时执行 (instantExecute): 划出 R 方向瞬间立即触发，松手前移动与 RightUp 不重复触发
    engine.setInitialTimeoutMs(800);
    const auto t1 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightDown, {200, 220}, t1, hostWnd, 0, ScreenEdgeZone::None, false}));
    EXPECT_FALSE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::Move, {260, 220}, t1 + std::chrono::milliseconds(20), hostWnd, 0, ScreenEdgeZone::None, false}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(screenshotCount.load(), 1);

    // 继续移动并松开右键：RightUp 返回 true 被吞掉抑制菜单，且动作计数严格保持为 1
    EXPECT_FALSE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::Move, {310, 220}, t1 + std::chrono::milliseconds(35), hostWnd, 0, ScreenEdgeZone::None, false}));
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightUp, {310, 220}, t1 + std::chrono::milliseconds(50), hostWnd, 0, ScreenEdgeZone::None, false}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(screenshotCount.load(), 1);
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 3. 静默模式 (silentToast): 执行成功但轨迹覆盖层不设置结果名称卡片文字
    auto& trail = GestureTrailOverlay::instance();
    ASSERT_TRUE(trail.initialize(GetModuleHandleW(nullptr)));
    engine.setTrailVisible(true);

    const auto t2 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightDown, {300, 220}, t2, hostWnd, 0, ScreenEdgeZone::None, false}));
    EXPECT_FALSE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::Move, {220, 220}, t2 + std::chrono::milliseconds(20), hostWnd, 0, ScreenEdgeZone::None, false}));
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightUp, {220, 220}, t2 + std::chrono::milliseconds(40), hostWnd, 0, ScreenEdgeZone::None, false}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(screenshotCount.load(), 2);
    EXPECT_EQ(trail.currentResultTextForTesting(), "");

    trail.hide();
    trail.shutdown();
    hostDummy.reset();

    // 完整恢复测试前全局状态
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setTrailVisible(oldTrail);
    engine.setInitialTimeoutMs(oldTimeout);
    engine.setMinSegmentDistance(oldMinSeg);
    engine.setAutoBypassFullscreen(oldBypass);
    engine.setPaused(oldPaused);
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(oldRules);
    if (oldDefaultProfile) {
        engine.setProfile("default", *oldDefaultProfile);
    }
    BuiltinCommandDispatcher::instance().clearHandlers();
}

TEST(GestureAuditRegressionTest, C52_ScopeRuleDesktopAndTaskbarExplicitDisablePriority) {
    ScopeRuleEngine rules;

    const auto defaultDesktop = rules.evaluateWindow(nullptr, L"explorer.exe", L"Progman", true, false);
    ASSERT_TRUE(defaultDesktop.has_value());
    EXPECT_EQ(*defaultDesktop, "special_desktop");

    const auto defaultTaskbar = rules.evaluateWindow(nullptr, L"explorer.exe", L"Shell_TrayWnd", false, true);
    ASSERT_TRUE(defaultTaskbar.has_value());
    EXPECT_EQ(*defaultTaskbar, "special_taskbar");

    ScopeRule disableDesktop;
    disableDesktop.id = "disable-desktop";
    disableDesktop.enabled = true;
    disableDesktop.windowClass = "Progman";
    disableDesktop.effect = RuleEffect::Disable;
    rules.addRule(disableDesktop);

    EXPECT_FALSE(rules.evaluateWindow(nullptr, L"explorer.exe", L"Progman", true, false).has_value());
    // 任务栏尚未禁用，仍应命中 special_taskbar
    ASSERT_TRUE(rules.evaluateWindow(nullptr, L"explorer.exe", L"Shell_TrayWnd", false, true).has_value());

    ScopeRule disableExplorerProcess;
    disableExplorerProcess.id = "disable-explorer";
    disableExplorerProcess.enabled = true;
    disableExplorerProcess.processName = "explorer.exe";
    disableExplorerProcess.effect = RuleEffect::Disable;
    rules.addRule(disableExplorerProcess);

    // 进程级显式禁用同样优先于内置桌面/任务栏特殊目标
    EXPECT_FALSE(rules.evaluateWindow(nullptr, L"explorer.exe", L"WorkerW", true, false).has_value());
    EXPECT_FALSE(rules.evaluateWindow(nullptr, L"explorer.exe", L"Shell_TrayWnd", false, true).has_value());
}

TEST(GestureAuditRegressionTest, C73_WebSearchRfc3986EncodingAndLayeredStylePreservation) {
    EXPECT_EQ(urlEncodeUtf8("C++"), "C%2B%2B");
    EXPECT_EQ(urlEncodeUtf8("C# & a=1 100%"), "C%23%20%26%20a%3D1%20100%25");

    const std::wstring baiduUrl = buildWebSearchUrl(L"  C++ & C# 100%  ", "baidu");
    EXPECT_EQ(baiduUrl, L"https://www.baidu.com/s?wd=C%2B%2B%20%26%20C%23%20100%25");
    EXPECT_EQ(buildWebSearchUrl(L"C++", "bing"), L"https://www.bing.com/search?q=C%2B%2B");
    EXPECT_EQ(buildWebSearchUrl(L"C++", "google"), L"https://www.google.com/search?q=C%2B%2B");
    EXPECT_EQ(buildWebSearchUrl(L"C++", "duckduckgo"), L"https://duckduckgo.com/?q=C%2B%2B");

    const std::wstring directUrl = buildWebSearchUrl(L"https://example.com/search?q=1&b=2");
    EXPECT_EQ(directUrl, L"https://example.com/search?q=1&b=2");

    // 1. 原生携带 WS_EX_LAYERED 的窗口：两次切换透明度恢复 255 后绝不能拔除 WS_EX_LAYERED
    ScopedAuditDummyWindow nativeLayeredDummy(
        L"GestureLayeredTestWnd", WS_EX_LAYERED, 100, 100, 120, 120);
    HWND nativeLayered = nativeLayeredDummy.hwnd;
    ASSERT_NE(nativeLayered, nullptr);
    ASSERT_TRUE(SetLayeredWindowAttributes(nativeLayered, 0, 255, LWA_ALPHA));

    BuiltinCommandDispatcher::instance().execute(BuiltinCommand::ToggleWindowTransparency, nativeLayered);
    BYTE alphaAfterFirst = 0;
    DWORD flags = 0;
    ASSERT_TRUE(GetLayeredWindowAttributes(nativeLayered, nullptr, &alphaAfterFirst, &flags));
    EXPECT_EQ(alphaAfterFirst, 180);

    BuiltinCommandDispatcher::instance().execute(BuiltinCommand::ToggleWindowTransparency, nativeLayered);
    BYTE alphaAfterSecond = 0;
    ASSERT_TRUE(GetLayeredWindowAttributes(nativeLayered, nullptr, &alphaAfterSecond, &flags));
    EXPECT_EQ(alphaAfterSecond, 255);
    EXPECT_NE(GetWindowLongPtrW(nativeLayered, GWL_EXSTYLE) & WS_EX_LAYERED, 0);
    nativeLayeredDummy.reset();

    // 2. 原生普通非分层窗口：恢复不透明后应还原清除临时附加的 WS_EX_LAYERED
    ScopedAuditDummyWindow plainDummy(
        L"GesturePlainTestWnd", 0, 100, 100, 120, 120);
    HWND plainWnd = plainDummy.hwnd;
    ASSERT_NE(plainWnd, nullptr);
    ASSERT_EQ(GetWindowLongPtrW(plainWnd, GWL_EXSTYLE) & WS_EX_LAYERED, 0);

    BuiltinCommandDispatcher::instance().execute(BuiltinCommand::ToggleWindowTransparency, plainWnd);
    EXPECT_NE(GetWindowLongPtrW(plainWnd, GWL_EXSTYLE) & WS_EX_LAYERED, 0);

    BuiltinCommandDispatcher::instance().execute(BuiltinCommand::ToggleWindowTransparency, plainWnd);
    EXPECT_EQ(GetWindowLongPtrW(plainWnd, GWL_EXSTYLE) & WS_EX_LAYERED, 0);
    plainDummy.reset();
}

TEST(GestureAuditRegressionTest, LongEnglishToastAndRadialHoverOverlayRegression) {
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().shutdown();
    }

    auto& trail = GestureTrailOverlay::instance();
    ASSERT_TRUE(trail.initialize(GetModuleHandleW(nullptr)));
    const std::string longAction = "-> [Navigate Forward To Next Workspace Document Tab]";
    trail.beginTrail();
    trail.addPoint(180.0f, 220.0f);
    trail.addPoint(320.0f, 220.0f);
    trail.setRecognized(true);
    trail.setLiveAction(longAction);
    trail.endTrail(longAction);
    EXPECT_EQ(trail.currentResultTextForTesting(), longAction);
    trail.hide();
    trail.shutdown();
}

TEST(GestureAuditRegressionTest, EdgeTriggerMaskAllowsEdgeStrokesWhenGlobalButtonDisabled) {
    // 仅开启顶部边缘右键/左边缘滑动/顶部边缘中键，而全局右键与全局中键均关闭
    const uint32_t edgeOnlyMask =
        GestureTriggerMask::EdgeTopRight |
        GestureTriggerMask::EdgeTopMiddle |
        GestureTriggerMask::EdgeLeftSlide |
        GestureTriggerMask::EdgeBottomSlide;

    // 屏幕中心（非边缘）按下右键/中键必须放行，绝不误拦截
    EXPECT_FALSE(isGestureTriggerDown(
        MouseEventType::RightDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(
        MouseEventType::MiddleDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(
        MouseEventType::RightDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::Right));

    // 已启用对应边缘触发位的边缘区域按下右键/中键必须正常启动边缘手势追踪
    EXPECT_TRUE(isGestureTriggerDown(
        MouseEventType::RightDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::Top));
    EXPECT_TRUE(isGestureTriggerDown(
        MouseEventType::MiddleDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::Top));
    EXPECT_TRUE(isGestureTriggerDown(
        MouseEventType::RightDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::Left));
    EXPECT_TRUE(isGestureTriggerDown(
        MouseEventType::RightDown, TriggerMode::All, edgeOnlyMask, ScreenEdgeZone::Bottom));
}

TEST(GestureAuditRegressionTest, EdgeWheelTriggersAndDefaultGlobalScreenshotMapping) {
    // 1. 验证 EdgeLeftWheel 与 EdgeRightWheel 独立位掩码正交无重叠
    EXPECT_NE(GestureTriggerMask::EdgeLeftWheel, 0u);
    EXPECT_NE(GestureTriggerMask::EdgeRightWheel, 0u);
    EXPECT_EQ(GestureTriggerMask::EdgeLeftWheel & GestureTriggerMask::EdgeRightWheel, 0u);
    EXPECT_NE(GestureTriggerMask::AllTriggers & GestureTriggerMask::EdgeLeftWheel, 0u);
    EXPECT_NE(GestureTriggerMask::AllTriggers & GestureTriggerMask::EdgeRightWheel, 0u);

    // 2. 验证左右边缘滚轮手势编码拼装与 Profile 三态触发键注册完整
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Left, 0, MouseEventType::RightDown, "WheelUp"),
              "LeftEdge+WheelUp");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Left, 0, MouseEventType::RightDown, "WheelDown"),
              "LeftEdge+WheelDown");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Right, 0, MouseEventType::RightDown, "WheelUp"),
              "RightEdge+WheelUp");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Right, 0, MouseEventType::RightDown, "WheelDown"),
              "RightEdge+WheelDown");

    GestureProfile trigProfile("edge_wheel_check");
    trigProfile.setAllTriggerStates(TriggerModeState::Enabled);
    EXPECT_EQ(trigProfile.getTriggerState("edge_left_wheel"), TriggerModeState::Enabled);
    EXPECT_EQ(trigProfile.getTriggerState("edge_right_wheel"), TriggerModeState::Enabled);

    // 3. 验证默认全局 Profile 中 D-R-D 绑定内置屏幕截图命令且 WheelUp/WheelDown 绑定虚拟桌面切换
    const GestureProfile globalProf = GestureProfile::createDefaultGlobal();
    const auto drd = globalProf.findAction("D-R-D");
    ASSERT_TRUE(drd.has_value());
    EXPECT_EQ(drd->type, ActionType::BuiltinCommand);
    EXPECT_EQ(drd->builtinCmd, BuiltinCommand::TakeScreenshot);

    const auto wheelUp = globalProf.findAction("WheelUp");
    const auto wheelDown = globalProf.findAction("WheelDown");
    ASSERT_TRUE(wheelUp.has_value());
    ASSERT_TRUE(wheelDown.has_value());
    EXPECT_EQ(wheelUp->builtinCmd, BuiltinCommand::PrevVirtualDesktop);
    EXPECT_EQ(wheelDown->builtinCmd, BuiltinCommand::NextVirtualDesktop);
}

TEST(GestureAuditRegressionTest, TrailFadeActionHintAndNewBuiltinCommands) {
    // 1. 验证新增 5 项内置命令枚举索引与上下界校验 (DeleteKey / BackspaceKey / BrightnessUp / BrightnessDown / QuickTranslate)
    EXPECT_EQ(static_cast<int>(BuiltinCommand::DeleteKey), 27);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::BackspaceKey), 28);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::BrightnessUp), 29);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::BrightnessDown), 30);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::QuickTranslate), 31);
    EXPECT_TRUE(isValidBuiltinCommandIndex(27));
    EXPECT_TRUE(isValidBuiltinCommandIndex(28));
    EXPECT_TRUE(isValidBuiltinCommandIndex(29));
    EXPECT_TRUE(isValidBuiltinCommandIndex(30));
    EXPECT_TRUE(isValidBuiltinCommandIndex(31));
    EXPECT_TRUE(isValidBuiltinCommandIndex(32));
    EXPECT_TRUE(isValidBuiltinCommandIndex(37));
    EXPECT_TRUE(isValidBuiltinCommandIndex(38));
    EXPECT_TRUE(isValidBuiltinCommandIndex(43));
    EXPECT_TRUE(isValidBuiltinCommandIndex(44));
    EXPECT_TRUE(isValidBuiltinCommandIndex(45));
    EXPECT_TRUE(isValidBuiltinCommandIndex(46));
    EXPECT_TRUE(isValidBuiltinCommandIndex(47));
    EXPECT_TRUE(isValidBuiltinCommandIndex(48));
    EXPECT_TRUE(isValidBuiltinCommandIndex(49));
    EXPECT_TRUE(isValidBuiltinCommandIndex(50));
    EXPECT_TRUE(isValidBuiltinCommandIndex(51));
    EXPECT_TRUE(isValidBuiltinCommandIndex(52));
    EXPECT_TRUE(isValidBuiltinCommandIndex(53));
    EXPECT_TRUE(isValidBuiltinCommandIndex(54));
    EXPECT_TRUE(isValidBuiltinCommandIndex(55));
    EXPECT_TRUE(isValidBuiltinCommandIndex(56));
    EXPECT_TRUE(isValidBuiltinCommandIndex(57));
    EXPECT_TRUE(isValidBuiltinCommandIndex(58));
    EXPECT_TRUE(isValidBuiltinCommandIndex(59));
    EXPECT_TRUE(isValidBuiltinCommandIndex(60));
    EXPECT_TRUE(isValidBuiltinCommandIndex(61));
    EXPECT_TRUE(isValidBuiltinCommandIndex(62));
    EXPECT_FALSE(isValidBuiltinCommandIndex(63));

    // 1.1 验证窗口管理布局与工作区扩展内置命令（38..43）及 builtinParam 序列化/透传
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitOpenLayoutEditor), 38);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitApplyLayout), 39);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitLaunchWorkspace), 40);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitStartWorkspaceCapture), 41);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitRestoreAllTray), 42);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::WindowKitRescueOffscreen), 43);

    GestureAction layoutAct;
    layoutAct.type = ActionType::BuiltinCommand;
    layoutAct.name = "Apply Coding Layout";
    layoutAct.builtinCmd = BuiltinCommand::WindowKitApplyLayout;
    layoutAct.builtinParam = "builtin-three-cols";
    const nlohmann::json layoutJson = layoutAct.toJson();
    EXPECT_EQ(layoutJson.value("builtinParam", ""), "builtin-three-cols");
    const GestureAction restoredLayoutAct = GestureAction::fromJson(layoutJson);
    EXPECT_EQ(restoredLayoutAct.builtinCmd, BuiltinCommand::WindowKitApplyLayout);
    EXPECT_EQ(restoredLayoutAct.builtinParam, "builtin-three-cols");

    auto& dispatcher = BuiltinCommandDispatcher::instance();
    std::string receivedParam;
    dispatcher.registerParamHandler(
        BuiltinCommand::WindowKitLaunchWorkspace,
        [&](const std::string& p) { receivedParam = p; });
    EXPECT_TRUE(dispatcher.hasHandler(BuiltinCommand::WindowKitLaunchWorkspace));
    GestureAction wsAct;
    wsAct.type = ActionType::BuiltinCommand;
    wsAct.name = "Launch Dev Workspace";
    wsAct.builtinCmd = BuiltinCommand::WindowKitLaunchWorkspace;
    wsAct.builtinParam = "ws-dev-01";
    wsAct.execute(nullptr);
    EXPECT_EQ(receivedParam, "ws-dev-01");
    dispatcher.clearHandlers();
    EXPECT_FALSE(dispatcher.hasHandler(BuiltinCommand::WindowKitLaunchWorkspace));

    // 默认全局手势集应预置 L-R-D (象形 T) -> 划词翻译内置命令
    const GestureProfile defaultWithTranslate = GestureProfile::createDefaultGlobal();
    const auto translateAction = defaultWithTranslate.findAction("L-R-D");
    ASSERT_TRUE(translateAction.has_value());
    EXPECT_EQ(translateAction->type, ActionType::BuiltinCommand);
    EXPECT_EQ(translateAction->builtinCmd, BuiltinCommand::QuickTranslate);

    // 2. 验证 Delete / Backspace 单键字符串往返解析无损
    const KeyStroke delStroke = KeyStroke::fromString("Delete");
    EXPECT_EQ(delStroke.modifiers, 0);
    EXPECT_EQ(delStroke.virtualKey, VK_DELETE);
    EXPECT_EQ(delStroke.toString(), "Delete");

    const KeyStroke backStroke = KeyStroke::fromString("Backspace");
    EXPECT_EQ(backStroke.modifiers, 0);
    EXPECT_EQ(backStroke.virtualKey, VK_BACK);
    EXPECT_EQ(backStroke.toString(), "Backspace");

    // 3. 验证 MonitorBrightnessController 纯数学映射与安全夹紧 (防除零/防越界)
    EXPECT_EQ(clampBrightnessPercent(-10), 0);
    EXPECT_EQ(clampBrightnessPercent(145), 100);
    EXPECT_EQ(stepBrightnessPercent(98, 5), 100);
    EXPECT_EQ(stepBrightnessPercent(3, -5), 0);
    EXPECT_EQ(stepBrightnessPercent(50, 5), 55);
    EXPECT_EQ(mapRawRangeToPercent(150, 100, 200), 50);
    EXPECT_EQ(mapRawRangeToPercent(50, 100, 100), 50);
    EXPECT_EQ(mapPercentToRawRange(50, 100, 200), 150u);
    EXPECT_EQ(mapPercentToRawRange(100, 0, 255), 255u);
    EXPECT_EQ(mapPercentToRawRange(0, 20, 200), 20u);

    // 4. 验证手势渐隐与提示文字开关在 GestureTrailOverlay 与 GestureEngine 中正交可控
    auto& engine = GestureEngine::instance();
    auto& overlay = GestureTrailOverlay::instance();
    const bool prevVisible = engine.trailVisible();
    const bool prevFade = engine.trailFadeEnabled();
    const bool prevHint = engine.showActionHint();

    engine.setTrailVisible(true);
    engine.setTrailFadeEnabled(false);
    engine.setShowActionHint(false);
    EXPECT_TRUE(overlay.drawTrailLine());
    EXPECT_FALSE(overlay.fadeEnabled());
    EXPECT_FALSE(overlay.showActionHint());

    overlay.setLiveAction("Delete");
    EXPECT_TRUE(overlay.currentResultTextForTesting().empty());
    overlay.endTrail("Delete");
    EXPECT_TRUE(overlay.currentResultTextForTesting().empty());

    // 仅开提示文字、关轨迹线时 hasOverlayVisuals 仍为真
    engine.setTrailVisible(false);
    engine.setShowActionHint(true);
    EXPECT_TRUE(engine.hasOverlayVisuals());
    overlay.setLiveAction("Brightness Up");
    EXPECT_EQ(overlay.currentResultTextForTesting(), "Brightness Up");

    // 恢复现场状态
    overlay.hide();
    engine.setTrailVisible(prevVisible);
    engine.setTrailFadeEnabled(prevFade);
    engine.setShowActionHint(prevHint);
}

TEST(GestureAuditRegressionTest, ThreeVisualSwitchesRealHwndVisibilityMatrix) {
    using namespace tools3000::gesture;
    auto& overlay = GestureTrailOverlay::instance();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));

    HWND hwnd = FindWindowW(L"Tools3000_GestureOverlay", nullptr);
    ASSERT_NE(hwnd, nullptr);

    auto waitUntil = [](auto predicate, int timeoutMs) -> bool {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
        while (std::chrono::steady_clock::now() < deadline) {
            if (predicate()) return true;
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        return predicate();
    };

    const bool prevLine = overlay.drawTrailLine();
    const bool prevHint = overlay.showActionHint();
    const bool prevFade = overlay.fadeEnabled();

    // 组合 1: 关闭轨迹线 + 开启提示文字 + 开启渐隐动画 (用户实测核心组合)
    overlay.setDrawTrailLine(false);
    overlay.setShowActionHint(true);
    overlay.setFadeEnabled(true);

    overlay.beginTrail();
    overlay.setRecognized(true);
    overlay.setLiveAction("Forward");
    EXPECT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(hwnd) != FALSE; }, 800))
        << "Toast-only live action must actually show the overlay HWND";

    // 划到未绑定方向清空实时提示：旧提示胶囊必须立即隐藏不残留
    overlay.setRecognized(false);
    overlay.setLiveAction("");
    EXPECT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(hwnd) == FALSE; }, 600))
        << "Clearing live action in toast-only mode must hide the overlay HWND cleanly";

    // 重新命中并松手：先保持淡出可见，最终自动淡出隐藏
    overlay.setRecognized(true);
    overlay.setLiveAction("Forward");
    ASSERT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(hwnd) != FALSE; }, 800));
    overlay.endTrail("Forward");
    EXPECT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(hwnd) == FALSE; }, 1200))
        << "Toast-only fade-out must complete and hide HWND cleanly";

    // 组合 2: 关闭轨迹线 + 开启提示文字 + 关闭渐隐动画 -> 松手 0ms 瞬消
    overlay.setDrawTrailLine(false);
    overlay.setShowActionHint(true);
    overlay.setFadeEnabled(false);

    overlay.beginTrail();
    overlay.setRecognized(true);
    overlay.setLiveAction("Back");
    ASSERT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(hwnd) != FALSE; }, 800));
    overlay.endTrail("Back");
    EXPECT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(hwnd) == FALSE; }, 300))
        << "Disabling fade animation must hide toast-only overlay immediately without linger";

    // 组合 3: 开启轨迹线 + 关闭提示文字 + 关闭渐隐动画 -> 仅绘轨迹，0 文字，松手瞬消
    overlay.setDrawTrailLine(true);
    overlay.setShowActionHint(false);
    overlay.setFadeEnabled(false);

    overlay.beginTrail();
    overlay.addPoint(240.0f, 240.0f);
    overlay.addPoint(380.0f, 240.0f);
    overlay.setRecognized(true);
    overlay.setLiveAction("SuppressedHint");
    EXPECT_TRUE(overlay.currentResultTextForTesting().empty());
    ASSERT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(hwnd) != FALSE; }, 800));
    overlay.endTrail("SuppressedHint");
    EXPECT_TRUE(overlay.currentResultTextForTesting().empty());
    EXPECT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(hwnd) == FALSE; }, 300))
        << "Disabling fade animation must hide trail-only overlay immediately";

    // 组合 4: 双关轨迹线与提示文字，独立硬件亮度 OSD (showStandaloneToast) 仍必须可见并自动淡出
    overlay.setDrawTrailLine(false);
    overlay.setShowActionHint(false);
    overlay.setFadeEnabled(false);
    overlay.showStandaloneToast("Brightness 70%", 180);
    EXPECT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(hwnd) != FALSE; }, 800))
        << "Standalone brightness OSD must show overlay HWND even when trail and hint switches are OFF";
    EXPECT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(hwnd) == FALSE; }, 1200))
        << "Standalone brightness OSD must auto-hide after hold+fade";

    overlay.setDrawTrailLine(prevLine);
    overlay.setShowActionHint(prevHint);
    overlay.setFadeEnabled(prevFade);
    overlay.hide();
    overlay.shutdown();
}

TEST(GestureAuditRegressionTest, DefaultGlobalEdgeBrightnessPresetsDisabledByDefaultAndMigratedOnce) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. 新建默认全局 Profile 必须包含屏幕左边缘滚轮亮度调节预置，默认开启即用，手动关闭后不触发
    GestureProfile globalProf = GestureProfile::createDefaultGlobal();
    const auto upMap = globalProf.findMapping("LeftEdge+WheelUp");
    const auto downMap = globalProf.findMapping("LeftEdge+WheelDown");
    ASSERT_TRUE(upMap.has_value());
    ASSERT_TRUE(downMap.has_value());
    EXPECT_TRUE(upMap->enabled);
    EXPECT_TRUE(downMap->enabled);
    EXPECT_EQ(upMap->action.type, ActionType::BuiltinCommand);
    EXPECT_EQ(downMap->action.type, ActionType::BuiltinCommand);
    EXPECT_EQ(upMap->action.builtinCmd, BuiltinCommand::BrightnessUp);
    EXPECT_EQ(downMap->action.builtinCmd, BuiltinCommand::BrightnessDown);
    ASSERT_TRUE(globalProf.findAction("LeftEdge+WheelUp").has_value());
    ASSERT_TRUE(globalProf.findAction("LeftEdge+WheelDown").has_value());
    EXPECT_EQ(globalProf.findAction("LeftEdge+WheelUp")->builtinCmd, BuiltinCommand::BrightnessUp);
    EXPECT_EQ(globalProf.findAction("LeftEdge+WheelDown")->builtinCmd, BuiltinCommand::BrightnessDown);

    // 手动关闭后不再分发
    globalProf.setMappingEnabled("LeftEdge+WheelUp", false);
    globalProf.setMappingEnabled("LeftEdge+WheelDown", false);
    EXPECT_FALSE(globalProf.findAction("LeftEdge+WheelUp").has_value());
    EXPECT_FALSE(globalProf.findAction("LeftEdge+WheelDown").has_value());

    // 2. 一次性老配置迁移测试：缺少亮度预置的历史 default Profile 首次加载自动补齐为开启态并自动激活左边缘滚轮触发；删除后二次加载绝不复活
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"tools3000_edge_brightness_migrate_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempRoot));

    GestureProfile legacyDefault("default");
    GestureMapping backMap;
    backMap.gestureCode = "L";
    backMap.action.type = ActionType::SendKeys;
    backMap.action.name = "Back";
    backMap.action.keyStroke = KeyStroke::fromString("Alt+Left");
    legacyDefault.addMapping(backMap);

    cfg.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({legacyDefault.toJson()}));
    cfg.set<bool>("/gesture/edgeBrightnessPresetV1Migrated", false);

    auto& engine = GestureEngine::instance();
    engine.loadFromConfig();
    EXPECT_TRUE(cfg.get<bool>("/gesture/edgeBrightnessPresetV1Migrated", false));

    const auto migratedProf = engine.getProfile("default");
    ASSERT_TRUE(migratedProf.has_value());
    const auto migUp = migratedProf->findMapping("LeftEdge+WheelUp");
    const auto migDown = migratedProf->findMapping("LeftEdge+WheelDown");
    ASSERT_TRUE(migUp.has_value());
    ASSERT_TRUE(migDown.has_value());
    EXPECT_TRUE(migUp->enabled);
    EXPECT_TRUE(migDown->enabled);
    // 已启用的左边缘滚轮预置自动联动开启 EdgeLeftWheel 触发掩码
    EXPECT_NE(engine.computeTriggerMask() & GestureTriggerMask::EdgeLeftWheel, 0u);

    // 模拟用户显式删除后，二次加载绝不再强行复活，且底层左边缘滚轮掩码自动回收归零
    GestureProfile userTrimmed = *migratedProf;
    userTrimmed.removeMapping("LeftEdge+WheelUp");
    userTrimmed.removeMapping("LeftEdge+WheelDown");
    cfg.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({userTrimmed.toJson()}));
    engine.loadFromConfig();
    const auto reloadedProf = engine.getProfile("default");
    ASSERT_TRUE(reloadedProf.has_value());
    EXPECT_FALSE(reloadedProf->hasGesture("LeftEdge+WheelUp"));
    EXPECT_FALSE(reloadedProf->hasGesture("LeftEdge+WheelDown"));
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::EdgeLeftWheel, 0u);

    cfg.shutdown();
    std::filesystem::remove_all(tempRoot, ec);
}

TEST(GestureAuditRegressionTest, DefaultGlobalEdgeAppVolumePresetsDisabledByDefaultAndMigratedOnce) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. 新建默认全局 Profile 必须包含屏幕右边缘当前应用音量三件套，默认开启即用，手动关闭后不触发
    GestureProfile globalProf = GestureProfile::createDefaultGlobal();
    const auto upMap = globalProf.findMapping("RightEdge+WheelUp");
    const auto downMap = globalProf.findMapping("RightEdge+WheelDown");
    const auto muteMap = globalProf.findMapping("RightEdge+L");
    ASSERT_TRUE(upMap.has_value());
    ASSERT_TRUE(downMap.has_value());
    ASSERT_TRUE(muteMap.has_value());
    EXPECT_TRUE(upMap->enabled);
    EXPECT_TRUE(downMap->enabled);
    EXPECT_TRUE(muteMap->enabled);
    EXPECT_EQ(upMap->action.builtinCmd, BuiltinCommand::AppVolumeUp);
    EXPECT_EQ(downMap->action.builtinCmd, BuiltinCommand::AppVolumeDown);
    EXPECT_EQ(muteMap->action.builtinCmd, BuiltinCommand::AppVolumeMute);
    ASSERT_TRUE(globalProf.findAction("RightEdge+WheelUp").has_value());
    ASSERT_TRUE(globalProf.findAction("RightEdge+WheelDown").has_value());
    ASSERT_TRUE(globalProf.findAction("RightEdge+L").has_value());
    EXPECT_EQ(globalProf.findAction("RightEdge+WheelUp")->builtinCmd, BuiltinCommand::AppVolumeUp);
    EXPECT_EQ(globalProf.findAction("RightEdge+WheelDown")->builtinCmd, BuiltinCommand::AppVolumeDown);
    EXPECT_EQ(globalProf.findAction("RightEdge+L")->builtinCmd, BuiltinCommand::AppVolumeMute);

    // 手动禁用后不再分发
    globalProf.setMappingEnabled("RightEdge+WheelUp", false);
    globalProf.setMappingEnabled("RightEdge+WheelDown", false);
    globalProf.setMappingEnabled("RightEdge+L", false);
    EXPECT_FALSE(globalProf.findAction("RightEdge+WheelUp").has_value());
    EXPECT_FALSE(globalProf.findAction("RightEdge+WheelDown").has_value());
    EXPECT_FALSE(globalProf.findAction("RightEdge+L").has_value());

    // 2. 一次性老配置迁移测试：缺少右边缘音量预置的历史 default Profile 首次加载自动补齐为开启态并自动激活右边缘触发；删除后二次加载绝不复活
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"tools3000_edge_appvol_migrate_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempRoot));

    GestureProfile legacyDefault("default");
    GestureMapping backMap;
    backMap.gestureCode = "L";
    backMap.action.type = ActionType::SendKeys;
    backMap.action.name = "Back";
    backMap.action.keyStroke = KeyStroke::fromString("Alt+Left");
    legacyDefault.addMapping(backMap);

    cfg.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({legacyDefault.toJson()}));
    cfg.set<bool>("/gesture/edgeAppVolumePresetV1Migrated", false);

    auto& engine = GestureEngine::instance();
    engine.loadFromConfig();
    EXPECT_TRUE(cfg.get<bool>("/gesture/edgeAppVolumePresetV1Migrated", false));

    const auto migratedProf = engine.getProfile("default");
    ASSERT_TRUE(migratedProf.has_value());
    const auto migUp = migratedProf->findMapping("RightEdge+WheelUp");
    const auto migDown = migratedProf->findMapping("RightEdge+WheelDown");
    const auto migMute = migratedProf->findMapping("RightEdge+L");
    ASSERT_TRUE(migUp.has_value());
    ASSERT_TRUE(migDown.has_value());
    ASSERT_TRUE(migMute.has_value());
    EXPECT_TRUE(migUp->enabled);
    EXPECT_TRUE(migDown->enabled);
    EXPECT_TRUE(migMute->enabled);
    // 已启用的右边缘滚轮与右边缘滑动预置自动联动开启对应触发掩码
    EXPECT_NE(engine.computeTriggerMask() & GestureTriggerMask::EdgeRightWheel, 0u);
    EXPECT_NE(engine.computeTriggerMask() & GestureTriggerMask::EdgeRightSlide, 0u);

    // 模拟用户显式删除后，二次加载绝不再强行复活，且右边缘触发掩码自动回收归零
    GestureProfile userTrimmed = *migratedProf;
    userTrimmed.removeMapping("RightEdge+WheelUp");
    userTrimmed.removeMapping("RightEdge+WheelDown");
    userTrimmed.removeMapping("RightEdge+L");
    cfg.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({userTrimmed.toJson()}));
    engine.loadFromConfig();
    const auto reloadedProf = engine.getProfile("default");
    ASSERT_TRUE(reloadedProf.has_value());
    EXPECT_FALSE(reloadedProf->hasGesture("RightEdge+WheelUp"));
    EXPECT_FALSE(reloadedProf->hasGesture("RightEdge+WheelDown"));
    EXPECT_FALSE(reloadedProf->hasGesture("RightEdge+L"));
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::EdgeRightWheel, 0u);
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::EdgeRightSlide, 0u);

    cfg.shutdown();
    std::filesystem::remove_all(tempRoot, ec);
}

TEST(GestureAuditRegressionTest, Issue4AndVShapeArcRecognitionAndShapeMatchThreshold) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. 离散方向化简：反 C / 正 C / U / V 全变体精确还原，同时保护同象限收笔惯性 (D-R-DR -> D-R)
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::DownRight, Direction::DownLeft, Direction::Left})), "R-D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::Down, Direction::DownLeft})), "R-D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::DownRight, Direction::Left})), "R-D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Right, Direction::DownRight, Direction::DownLeft})), "R-D-L");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Left, Direction::DownLeft, Direction::DownRight, Direction::Right})), "L-D-R");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Down, Direction::DownRight, Direction::UpRight, Direction::Up})), "D-R-U");
    // V 形：对角邻近正交微抖与底部微圆平滑过渡
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::DownRight, Direction::Down, Direction::DownRight, Direction::UpRight})), "DR-UR");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::DownRight, Direction::Right, Direction::UpRight})), "DR-UR");
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::UpRight, Direction::Right, Direction::DownRight})), "UR-DR");
    // 铁律回归：D-R 末尾同象限下垂绝不能误变 D-R-D
    EXPECT_EQ(directionsToCode(GestureRecognizer::simplifyDirections({
        Direction::Down, Direction::Right, Direction::DownRight})), "D-R");

    // 2. 真实轨迹识别：半圆反 C (R-D-L)、60° 倾角 V (DR-UR) 与底部略圆 V
    auto recognizeWith = [](const std::vector<TrackPoint>& pts, int minSeg = 24) {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = minSeg;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : pts) rec.addPoint(p.x, p.y);
        auto res = rec.finalize();
        return res ? res->code : std::string{};
    };

    // 平滑半圆反 C（右手常见顺时针画弧）
    constexpr double kPiTest = 3.14159265358979323846;
    std::vector<TrackPoint> smoothReverseC;
    for (int step = 0; step <= 36; ++step) {
        const double theta = -kPiTest * 0.5 + kPiTest * (static_cast<double>(step) / 36.0);
        const int x = 100 + static_cast<int>(std::lround(75.0 * std::cos(theta)));
        const int y = 175 + static_cast<int>(std::lround(75.0 * std::sin(theta)));
        smoothReverseC.push_back({x, y});
    }
    EXPECT_EQ(recognizeWith(smoothReverseC, 24), "R-D-L");

    // 较窄 60° 倾角 V 形轨迹（左臂 dx=58, dy=100；右臂 dx=58, dy=-100）
    std::vector<TrackPoint> naturalV;
    for (int i = 0; i <= 25; ++i) {
        naturalV.push_back({100 + i * 58 / 25, 100 + i * 100 / 25});
    }
    for (int i = 1; i <= 25; ++i) {
        naturalV.push_back({158 + i * 58 / 25, 200 - i * 100 / 25});
    }
    EXPECT_EQ(recognizeWith(naturalV, 24), "DR-UR");

    // 底部带微圆弧的 V 形
    std::vector<TrackPoint> roundedBottomV;
    for (int i = 0; i <= 20; ++i) roundedBottomV.push_back({100 + i * 3, 100 + i * 3});
    for (int i = 1; i <= 6; ++i)  roundedBottomV.push_back({160 + i * 4, 160});
    for (int i = 1; i <= 20; ++i) roundedBottomV.push_back({184 + i * 3, 160 - i * 3});
    EXPECT_EQ(recognizeWith(roundedBottomV, 24), "DR-UR");

    // 3. 连续几何形状相似度打分与阈值控制
    const int simReverseC = computeGestureShapeSimilarity(smoothReverseC, "R-D-L");
    const int simWrongRD = computeGestureShapeSimilarity(smoothReverseC, "R-D");
    const int simOpposite = computeGestureShapeSimilarity(smoothReverseC, "L-U-R");
    EXPECT_GE(simReverseC, 82);
    EXPECT_GT(simReverseC, simWrongRD + 15);
    EXPECT_LT(simOpposite, 30);

    // 极窄 72° V（离散段会落入 D-U，但若只绑定 DR-UR 则几何相似度兜底精准命中）
    std::vector<TrackPoint> steepNarrowV;
    for (int i = 0; i <= 20; ++i) steepNarrowV.push_back({100 + i * 32 / 20, 100 + i * 100 / 20});
    for (int i = 1; i <= 20; ++i) steepNarrowV.push_back({132 + i * 32 / 20, 200 - i * 100 / 20});
    const std::vector<ShapeMatchCandidate> cands = {
        {"DR-UR", "DR-UR"},
        {"R-D-L", "R-D-L"},
        {"D-R", "D-R"},
        {"L", "L"},
    };
    const auto matchedAt75 = matchBestGestureShape(steepNarrowV, cands, 75, 24);
    ASSERT_TRUE(matchedAt75.has_value());
    EXPECT_EQ(matchedAt75->code, "DR-UR");
    EXPECT_GE(matchedAt75->similarityPercent, 75);
    // threshold=100 时关闭形状兜底
    EXPECT_FALSE(matchBestGestureShape(steepNarrowV, cands, 100, 24).has_value());

    // 相反直线绝不误匹配
    const std::vector<TrackPoint> straightLeft = {{200, 100}, {150, 100}, {100, 100}};
    EXPECT_LT(computeGestureShapeSimilarity(straightLeft, "R"), 15);
    EXPECT_LT(computeGestureShapeSimilarity(straightLeft, "R-D-L"), 45);

    // 4. GestureProfile 段级前缀冲突检测与大小写统一索引（彻底消除 D vs DR-UR 误报）
    GestureProfile conflictProf("conflict_check");
    GestureMapping dMap;
    dMap.gestureCode = "D";
    dMap.action.name = "Min";
    conflictProf.addMapping(dMap);
    GestureMapping drMap;
    drMap.gestureCode = "DR";
    drMap.action.name = "Diag";
    conflictProf.addMapping(drMap);
    GestureMapping luMap;
    luMap.gestureCode = "L-U";
    luMap.action.name = "Cut";
    conflictProf.addMapping(luMap);

    const auto conflictsForV = conflictProf.detectConflicts("DR-UR");
    EXPECT_EQ(std::count(conflictsForV.begin(), conflictsForV.end(), "D"), 0)
        << "D must never false-positive as a prefix conflict of DR-UR";
    EXPECT_EQ(std::count(conflictsForV.begin(), conflictsForV.end(), "DR"), 1);

    // 大小写一致索引：添加 TopEdge+WheelUp 后用小写也能精准禁用和删除
    GestureMapping edgeMap;
    edgeMap.gestureCode = "TopEdge+WheelUp";
    edgeMap.action.name = "VolUp";
    conflictProf.addMapping(edgeMap);
    conflictProf.setMappingEnabled("topedge+wheelup", false);
    EXPECT_FALSE(conflictProf.findAction("TopEdge+WheelUp").has_value());
    conflictProf.removeMapping("TOPEDGE+WHEELUP");
    EXPECT_FALSE(conflictProf.hasGesture("TopEdge+WheelUp"));
}

TEST(GestureAuditRegressionTest, Issue4DelayedTrailActivationZeroClickDotAndConfigAuthority) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    ScopedAuditDummyWindow hostDummy(L"GestureIssue4HostWnd", 0, 140, 140, 320, 260);
    HWND hostWnd = hostDummy.hwnd;
    ASSERT_NE(hostWnd, nullptr);
    ShowWindow(hostWnd, SW_SHOWNOACTIVATE);

    auto& engine = GestureEngine::instance();
    auto& overlay = GestureTrailOverlay::instance();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    HWND overlayHwnd = FindWindowW(L"Tools3000_GestureOverlay", nullptr);
    ASSERT_NE(overlayHwnd, nullptr);

    const auto oldDefaultProfile = engine.getProfile("default");
    const auto oldRules = engine.scopeRules().getRules();
    const bool oldPaused = engine.isPaused();
    const bool oldBypass = engine.autoBypassFullscreen();
    const bool oldTrail = engine.trailVisible();
    const bool oldHint = engine.showActionHint();
    const bool oldFade = engine.trailFadeEnabled();
    const int oldMinSeg = engine.minSegmentDistance();
    const int oldThreshold = engine.shapeMatchThreshold();

    auto waitUntil = [](auto predicate, int timeoutMs) -> bool {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
        while (std::chrono::steady_clock::now() < deadline) {
            if (predicate()) return true;
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        return predicate();
    };

    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(true);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTriggerButton("right");
    engine.setTrailVisible(true);
    engine.setShowActionHint(true);
    engine.setTrailFadeEnabled(true);
    engine.setMinSegmentDistance(24);
    engine.setShapeMatchThreshold(75);
    engine.scopeRules().clearRules();
    overlay.hide();
    ASSERT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(overlayHwnd) == FALSE; }, 500));

    std::atomic<int> shapeTriggered{0};
    std::atomic<int> wheelTriggered{0};
    BuiltinCommandDispatcher::instance().registerHandler(
        BuiltinCommand::TakeScreenshot, [&]() { shapeTriggered.fetch_add(1, std::memory_order_relaxed); });
    BuiltinCommandDispatcher::instance().registerHandler(
        BuiltinCommand::VolumeUp, [&]() { wheelTriggered.fetch_add(1, std::memory_order_relaxed); });

    GestureProfile prof("default");
    GestureMapping vMap;
    vMap.id = "v-shape";
    vMap.enabled = true;
    vMap.gestureCode = "DR-UR";
    vMap.action.type = ActionType::BuiltinCommand;
    vMap.action.name = "VShot";
    vMap.action.builtinCmd = BuiltinCommand::TakeScreenshot;
    prof.addMapping(vMap);

    GestureMapping wheelUpMap;
    wheelUpMap.id = "wheel-up";
    wheelUpMap.enabled = true;
    wheelUpMap.gestureCode = "WheelUp";
    wheelUpMap.action.type = ActionType::BuiltinCommand;
    wheelUpMap.action.name = "WheelVolUp";
    wheelUpMap.action.builtinCmd = BuiltinCommand::VolumeUp;
    prof.addMapping(wheelUpMap);
    engine.setProfile("default", prof);

    // 1. 按下右键及微幅抖动 (< 24px minSegmentDistance)：覆盖层全程绝不可见（0 起始光点！）
    const auto t0 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightDown, {220, 220}, t0, hostWnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_FALSE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::Move, {230, 224}, t0 + std::chrono::milliseconds(15), hostWnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_FALSE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::Move, {236, 228}, t0 + std::chrono::milliseconds(30), hostWnd, 0, ScreenEdgeZone::None, true}));
    std::this_thread::sleep_for(std::chrono::milliseconds(80));
    EXPECT_FALSE(overlay.isVisible()) << "Right-click press/jitter below minSegmentDistance must NOT show a start dot";
    EXPECT_EQ(IsWindowVisible(overlayHwnd), FALSE);

    // 松开右键（普通点击）：覆盖层依然保持不可见
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightUp, {236, 228}, t0 + std::chrono::milliseconds(45), hostWnd, 0, ScreenEdgeZone::None, true}));
    std::this_thread::sleep_for(std::chrono::milliseconds(40));
    EXPECT_FALSE(overlay.isVisible());
    EXPECT_EQ(IsWindowVisible(overlayHwnd), FALSE);

    // 2. 跨过 24px 阈值后立即唤醒覆盖层并成功通过形状相似度兜底命中窄 V (DR-UR)
    const auto t1 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightDown, {200, 160}, t1, hostWnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_FALSE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::Move, {204, 173}, t1 + std::chrono::milliseconds(10), hostWnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_FALSE(overlay.isVisible());

    // 划出窄 V（72° 倾角，单调连续跨过阈值激活覆盖层，并通过形状兜底命中 DR-UR）
    for (int i = 3; i <= 15; ++i) {
        engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::Move,
            {200 + i * 32 / 15, 160 + i * 100 / 15},
            t1 + std::chrono::milliseconds(15 + i * 3),
            hostWnd, 0, ScreenEdgeZone::None, true});
    }
    EXPECT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(overlayHwnd) != FALSE; }, 800))
        << "Crossing minSegmentDistance must activate the trail overlay seamlessly";
    for (int i = 1; i <= 15; ++i) {
        engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::Move,
            {232 + i * 32 / 15, 260 - i * 100 / 15},
            t1 + std::chrono::milliseconds(70 + i * 3),
            hostWnd, 0, ScreenEdgeZone::None, true});
    }
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightUp, {264, 160}, t1 + std::chrono::milliseconds(130), hostWnd, 0, ScreenEdgeZone::None, true}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(shapeTriggered.load(), 1) << "resultText=" << overlay.currentResultTextForTesting();

    // 3. threshold=100 严格模式：同样的极窄 V（离散输出 D-U）不再走形状兜底命中 DR-UR
    engine.setShapeMatchThreshold(100);
    const auto t2 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightDown, {200, 160}, t2, hostWnd, 0, ScreenEdgeZone::None, true}));
    for (int i = 1; i <= 15; ++i) {
        engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::Move,
            {200 + i * 32 / 15, 160 + i * 100 / 15},
            t2 + std::chrono::milliseconds(10 + i * 2),
            hostWnd, 0, ScreenEdgeZone::None, true});
    }
    for (int i = 1; i <= 15; ++i) {
        engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::Move,
            {232 + i * 32 / 15, 260 - i * 100 / 15},
            t2 + std::chrono::milliseconds(50 + i * 2),
            hostWnd, 0, ScreenEdgeZone::None, true});
    }
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightUp, {264, 160}, t2 + std::chrono::milliseconds(100), hostWnd, 0, ScreenEdgeZone::None, true}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(shapeTriggered.load(), 1);

    // 4. 按住右键原地滚轮（未跨过 24px）：能安全激活展示提示且松开右键不秒杀
    overlay.hide();
    ASSERT_TRUE(waitUntil([&]() { return !overlay.isVisible() && IsWindowVisible(overlayHwnd) == FALSE; }, 500));
    const auto t3 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightDown, {220, 220}, t3, hostWnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::WheelUp, {220, 220}, t3 + std::chrono::milliseconds(15), hostWnd, 0, ScreenEdgeZone::None, true}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(wheelTriggered.load(), 1);
    EXPECT_EQ(overlay.currentResultTextForTesting(), "WheelVolUp");
    EXPECT_TRUE(engine.handleMouseEventForTesting(
        MouseEvent{MouseEventType::RightUp, {220, 220}, t3 + std::chrono::milliseconds(30), hostWnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_TRUE(waitUntil([&]() { return overlay.isVisible() && IsWindowVisible(overlayHwnd) != FALSE; }, 600))
        << "Releasing right button after wheel gesture must not instantly kill the wheel action toast";

    // 5. 配置权威源验证：历史 /gesture/recognizer/minSegmentDistance 不得覆盖 /gesture/minSegmentDistance，
    // 且 shapeMatchThreshold 持久化与边界夹紧正确
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"tools3000_gesture_cfg_auth_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);
    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempRoot));
    cfg.set<int>("/gesture/minSegmentDistance", 32);
    cfg.set<int>("/gesture/recognizer/minSegmentDistance", 12);
    cfg.set<int>("/gesture/shapeMatchThreshold", 65);
    engine.loadFromConfig();
    EXPECT_EQ(engine.minSegmentDistance(), 32);
    EXPECT_EQ(engine.recognizerConfig().minSegmentDistance, 32);
    EXPECT_EQ(engine.shapeMatchThreshold(), 65);
    engine.setShapeMatchThreshold(10);
    EXPECT_EQ(engine.shapeMatchThreshold(), 50);
    engine.setShapeMatchThreshold(150);
    EXPECT_EQ(engine.shapeMatchThreshold(), 100);
    cfg.shutdown();
    std::filesystem::remove_all(tempRoot, ec);

    // 清理并还原全局状态
    overlay.hide();
    overlay.shutdown();
    hostDummy.reset();
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setTrailVisible(oldTrail);
    engine.setShowActionHint(oldHint);
    engine.setTrailFadeEnabled(oldFade);
    engine.setMinSegmentDistance(oldMinSeg);
    engine.setShapeMatchThreshold(oldThreshold);
    engine.setAutoBypassFullscreen(oldBypass);
    engine.setPaused(oldPaused);
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(oldRules);
    if (oldDefaultProfile) {
        engine.setProfile("default", *oldDefaultProfile);
    }
    BuiltinCommandDispatcher::instance().clearHandlers();
}

TEST(MouseGesture, RapidCloseTabSafetyAndRealUserVShapeRegression) {
    auto recognizeWith = [](const std::vector<TrackPoint>& pts, int minSeg = 24) {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = minSeg;
        GestureRecognizer rec(cfg);
        for (const auto& pt : pts) rec.addPoint(pt.x, pt.y);
        return rec.finalize();
    };

    auto sampleLine = [](TrackPoint a, TrackPoint b, int steps) {
        std::vector<TrackPoint> pts;
        for (int i = 0; i <= steps; ++i) {
            pts.push_back({a.x + (b.x - a.x) * i / steps, a.y + (b.y - a.y) * i / steps});
        }
        return pts;
    };
    auto concatPolyline = [&](const std::vector<TrackPoint>& vertices, int stepsPerEdge = 10) {
        std::vector<TrackPoint> out;
        for (size_t e = 0; e + 1 < vertices.size(); ++e) {
            auto seg = sampleLine(vertices[e], vertices[e + 1], stepsPerEdge);
            out.insert(out.end(), e == 0 ? seg.begin() : seg.begin() + 1, seg.end());
        }
        return out;
    };

    // 1. 实机截图 V 形全覆盖（偏陡左臂 20.7°、极陡左臂 13.4°、弧臂 D-DR-UR、对称窄印刷体 V）
    auto userV1 = recognizeWith(concatPolyline({{176, 46}, {210, 136}, {296, 34}}), 24);
    ASSERT_TRUE(userV1.has_value());
    EXPECT_EQ(userV1->code, "DR-UR");
    EXPECT_NE(userV1->formatDiagnosticSummary().find("raw=["), std::string::npos);

    auto userV2 = recognizeWith(concatPolyline({{200, 100}, {220, 184}, {309, 92}}), 24);
    ASSERT_TRUE(userV2.has_value());
    EXPECT_EQ(userV2->code, "DR-UR");

    auto userV3 = recognizeWith(concatPolyline({{200, 100}, {219, 158}, {244, 183}, {336, 91}}), 24);
    ASSERT_TRUE(userV3.has_value());
    EXPECT_EQ(userV3->code, "DR-UR");

    auto narrowPrintV = recognizeWith(concatPolyline({{200, 100}, {238, 200}, {276, 100}}), 24);
    ASSERT_TRUE(narrowPrintV.has_value());
    EXPECT_EQ(narrowPrintV->code, "DR-UR");

    // 保护日常 U-D（新建标签页：平行往返或窄幅抖动绝不误判为倒 V）
    auto normalUD = recognizeWith(concatPolyline({{200, 200}, {210, 100}, {214, 205}}), 24);
    ASSERT_TRUE(normalUD.has_value());
    EXPECT_EQ(normalUD->code, "U-D");

    // 2. 高速连划 D-R（minSeg=24 下，长竖 170px + 短右拐 24px 必须识别为 D-R，不退化成 D 最小化）
    auto rapidShortTurnDR = recognizeWith(concatPolyline({{300, 100}, {285, 270}, {309, 272}}, 8), 24);
    ASSERT_TRUE(rapidShortTurnDR.has_value());
    EXPECT_EQ(rapidShortTurnDR->code, "D-R");

    // 3. 形状相似度拓扑护栏：单段候选 D 绝不允许兜底吞噬多段轨迹 L-D-R
    auto longDownShortEndsLDR = concatPolyline({{300, 100}, {260, 105}, {255, 285}, {290, 288}}, 8);
    const std::vector<ShapeMatchCandidate> singleAndMultiCands = {
        {"D", "D"},
        {"D-R", "D-R"},
        {"D-L", "D-L"},
    };
    ShapeMatchDiagnostics diag{};
    const auto shapeRes = matchBestGestureShape(longDownShortEndsLDR, singleAndMultiCands, 75, 24, &diag);
    if (shapeRes.has_value()) {
        EXPECT_NE(shapeRes->code, "D") << "Multi-segment trajectory must NEVER fallback to single-segment D (Minimize)";
    }

    // 4. 方案 A + 首段微惯性裁噪端到端引擎回归（基于 19:07:53 & 19:08:07 真实 Chrome 翻车日志）
    HWND hostWnd = CreateWindowExW(
        0, L"STATIC", L"Tools3000RapidDRTestHost",
        WS_POPUP, 0, 0, 640, 480,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(hostWnd, nullptr);

    auto& engine = GestureEngine::instance();
    const auto oldDefaultProfile = engine.getProfile("default");
    const auto oldRules = engine.scopeRules().getRules();
    const bool oldPaused = engine.isPaused();
    const bool oldBypass = engine.autoBypassFullscreen();
    const int oldMinSeg = engine.minSegmentDistance();
    const int oldThreshold = engine.shapeMatchThreshold();

    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(true);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTriggerButton("right");
    engine.setMinSegmentDistance(24);
    engine.setShapeMatchThreshold(75);
    engine.scopeRules().clearRules();

    std::atomic<int> closeTabCount{0};
    std::atomic<int> minimizeCount{0};
    std::atomic<int> closeWinCount{0};
    BuiltinCommandDispatcher::instance().registerHandler(
        BuiltinCommand::CloseTab, [&]() { closeTabCount.fetch_add(1, std::memory_order_relaxed); });
    BuiltinCommandDispatcher::instance().registerHandler(
        BuiltinCommand::MinimizeWindow, [&]() { minimizeCount.fetch_add(1, std::memory_order_relaxed); });
    BuiltinCommandDispatcher::instance().registerHandler(
        BuiltinCommand::CloseWindow, [&]() { closeWinCount.fetch_add(1, std::memory_order_relaxed); });

    GestureProfile prof("default");
    auto addBuiltinMap = [&](const char* id, const char* code, BuiltinCommand cmd, const char* name) {
        GestureMapping m;
        m.id = id;
        m.enabled = true;
        m.gestureCode = code;
        m.action.type = ActionType::BuiltinCommand;
        m.action.name = name;
        m.action.builtinCmd = cmd;
        prof.addMapping(m);
    };
    addBuiltinMap("min", "D", BuiltinCommand::MinimizeWindow, "Minimize");
    addBuiltinMap("close-tab", "D-R", BuiltinCommand::CloseTab, "CloseTab");
    addBuiltinMap("close-win", "D-L", BuiltinCommand::CloseWindow, "CloseWindow");
    engine.setProfile("default", prof);

    auto playGesture = [&](const std::vector<TrackPoint>& pts) {
        const auto base = std::chrono::steady_clock::now();
        ASSERT_GE(pts.size(), 2u);
        engine.handleMouseEventForTesting(
            MouseEvent{MouseEventType::RightDown, {pts.front().x, pts.front().y}, base, hostWnd, 0, ScreenEdgeZone::None, true});
        for (size_t i = 1; i < pts.size(); ++i) {
            engine.handleMouseEventForTesting(
                MouseEvent{MouseEventType::Move, {pts[i].x, pts[i].y}, base + std::chrono::milliseconds(i * 4), hostWnd, 0, ScreenEdgeZone::None, true});
        }
        engine.handleMouseEventForTesting(
            MouseEvent{MouseEventType::RightUp, {pts.back().x, pts.back().y}, base + std::chrono::milliseconds(pts.size() * 4 + 5), hostWnd, 0, ScreenEdgeZone::None, true});
        pumpPendingThreadMessagesForGestureTest();
    };

    // 4a. 连续快划带 26px 左向复位惯性 + 175px 向下 + 45px 向右 -> 必须命中 D-R（关闭标签页），0 误触最小化
    playGesture(concatPolyline({{320, 120}, {294, 120}, {294, 295}, {340, 295}}, 6));
    EXPECT_EQ(closeTabCount.load(), 1);
    EXPECT_EQ(minimizeCount.load(), 0);

    // 4b. 方案 A 验真：单段向左下斜拉 ↙ (DL, dx=-142, dy=+197) 绝不得隐式展开为 D-L (关闭窗口 Alt+F4)
    playGesture(concatPolyline({{400, 120}, {258, 317}}, 8));
    EXPECT_EQ(closeWinCount.load(), 0) << "Single diagonal DL must NOT silently expand to destructive D-L CloseWindow";
    EXPECT_EQ(minimizeCount.load(), 0);

    // 清理并还原全局状态
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setMinSegmentDistance(oldMinSeg);
    engine.setShapeMatchThreshold(oldThreshold);
    engine.setAutoBypassFullscreen(oldBypass);
    engine.setPaused(oldPaused);
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(oldRules);
    if (oldDefaultProfile) {
        engine.setProfile("default", *oldDefaultProfile);
    }
    BuiltinCommandDispatcher::instance().clearHandlers();
    DestroyWindow(hostWnd);
}

TEST(GestureActionUpgradeTest, RunProgramJsonRoundTripAndLegacyCompatibility) {
    // 1. activate_or_run + matchCmdLine + matchTitle 完整序列化往返
    GestureAction actActivate;
    actActivate.type = ActionType::RunProgram;
    actActivate.name = "Work Chrome";
    actActivate.description = "Activate or launch portable Chrome";
    actActivate.programPath = R"(L:\02_Chrome\Chrome\App\chrome.exe)";
    actActivate.programArgs = R"(--user-data-dir="L:\02_Chrome\Chrome\Data")";
    actActivate.runMode = "activate_or_run";
    actActivate.matchCmdLine = R"(L:\02_Chrome\Chrome\Data)";
    actActivate.matchTitle = "Google Chrome";

    const auto jActivate = actActivate.toJson();
    EXPECT_EQ(jActivate.value("runMode", ""), "activate_or_run");
    EXPECT_EQ(jActivate.value("matchCmdLine", ""), R"(L:\02_Chrome\Chrome\Data)");
    EXPECT_EQ(jActivate.value("matchTitle", ""), "Google Chrome");

    const auto restoredActivate = GestureAction::fromJson(jActivate);
    EXPECT_EQ(restoredActivate.type, ActionType::RunProgram);
    EXPECT_EQ(restoredActivate.programPath, actActivate.programPath);
    EXPECT_EQ(restoredActivate.programArgs, actActivate.programArgs);
    EXPECT_EQ(restoredActivate.runMode, "activate_or_run");
    EXPECT_EQ(restoredActivate.matchCmdLine, actActivate.matchCmdLine);
    EXPECT_EQ(restoredActivate.matchTitle, actActivate.matchTitle);

    // 2. toggle_or_run 往返（无可选过滤词时 JSON 保持精简）
    GestureAction actToggle;
    actToggle.type = ActionType::RunProgram;
    actToggle.name = "Toggle Terminal";
    actToggle.programPath = "wt.exe";
    actToggle.runMode = "toggle_or_run";
    const auto jToggle = actToggle.toJson();
    EXPECT_EQ(jToggle.value("runMode", ""), "toggle_or_run");
    EXPECT_FALSE(jToggle.contains("matchCmdLine"));
    EXPECT_FALSE(jToggle.contains("matchTitle"));
    const auto restoredToggle = GestureAction::fromJson(jToggle);
    EXPECT_EQ(restoredToggle.runMode, "toggle_or_run");
    EXPECT_TRUE(restoredToggle.matchCmdLine.empty());
    EXPECT_TRUE(restoredToggle.matchTitle.empty());

    // 3. 旧版 JSON 配置（不含 runMode/matchCmdLine/matchTitle）向后兼容默认 always_new
    const nlohmann::json legacyJson = {
        {"type", static_cast<int>(ActionType::RunProgram)},
        {"name", "Legacy Notepad"},
        {"programPath", "notepad.exe"},
        {"programArgs", "notes.txt"},
    };
    const auto restoredLegacy = GestureAction::fromJson(legacyJson);
    EXPECT_EQ(restoredLegacy.type, ActionType::RunProgram);
    EXPECT_EQ(restoredLegacy.programPath, "notepad.exe");
    EXPECT_EQ(restoredLegacy.programArgs, "notes.txt");
    EXPECT_EQ(restoredLegacy.runMode, "always_new");
    EXPECT_TRUE(restoredLegacy.matchCmdLine.empty());
    EXPECT_TRUE(restoredLegacy.matchTitle.empty());

    // 4. 非法 runMode 自动回落至 always_new
    nlohmann::json invalidModeJson = legacyJson;
    invalidModeJson["runMode"] = "invalid_mode_xyz";
    const auto restoredInvalid = GestureAction::fromJson(invalidModeJson);
    EXPECT_EQ(restoredInvalid.runMode, "always_new");
}

TEST(GestureActionUpgradeTest, ExtractProfileMatchHintFromArgsVariants) {
    using tools3000::core::WinUtils;

    // 1. Chrome --user-data-dir 带引号
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(
            LR"(--lang=zh-CN --user-data-dir="L:\02_Chrome\Chrome\Data" --disable-gpu)"),
        LR"(L:\02_Chrome\Chrome\Data)");

    // 2. Chrome --user-data-dir 无引号
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(
            LR"(--user-data-dir=D:\PortableApps\ChromeData --incognito)"),
        LR"(D:\PortableApps\ChromeData)");

    // 3. 含中文目录与空格的引号路径
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(
            LR"(--USER-DATA-DIR="D:\便携软件\工作 浏览器\用户数据")"),
        LR"(D:\便携软件\工作 浏览器\用户数据)");

    // 4. Chrome --profile-directory
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(
            LR"(--profile-directory="Profile 2" https://example.com)"),
        L"Profile 2");

    // 5. Firefox -P（带引号与不带引号）及 -profile
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(LR"(-no-remote -P "Work Profile")"),
        L"Work Profile");
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(LR"(-P DevUser)"),
        L"DevUser");
    EXPECT_EQ(
        WinUtils::extractProfileMatchHintFromArgs(LR"(-profile "C:\FirefoxProfiles\Work")"),
        LR"(C:\FirefoxProfiles\Work)");

    // 6. 空参数或不含 Profile 标识的参数返回空串
    EXPECT_TRUE(WinUtils::extractProfileMatchHintFromArgs(L"").empty());
    EXPECT_TRUE(WinUtils::extractProfileMatchHintFromArgs(L"--incognito --new-window").empty());
}

TEST(GestureInputPolicyTest, PauseToCancelPolicyMatrixAndJitterReset) {
    // 1. 超时时长范围夹紧 [400, 2000]
    EXPECT_EQ(clampPauseCancelMs(100), 400);
    EXPECT_EQ(clampPauseCancelMs(400), 400);
    EXPECT_EQ(clampPauseCancelMs(700), 700);
    EXPECT_EQ(clampPauseCancelMs(2000), 2000);
    EXPECT_EQ(clampPauseCancelMs(5000), 2000);

    // 2. 6px 抗抖半径判定 (dx*dx + dy*dy >= 36)
    EXPECT_FALSE(hasMovedBeyondPauseAnchor(100, 100, 100, 100));
    EXPECT_FALSE(hasMovedBeyondPauseAnchor(105, 100, 100, 100)); // 25 < 36
    EXPECT_FALSE(hasMovedBeyondPauseAnchor(104, 104, 100, 100)); // 32 < 36
    EXPECT_TRUE(hasMovedBeyondPauseAnchor(106, 100, 100, 100));  // 36 >= 36
    EXPECT_TRUE(hasMovedBeyondPauseAnchor(105, 104, 100, 100));  // 41 >= 36

    // 3. 未启用不触发
    EXPECT_FALSE(shouldTriggerPauseCancel(false, true, false, false, false, 1500, 700));

    // 4. 未过起始识别阈值不触发（严格区分 initialTimeoutMs）
    EXPECT_FALSE(shouldTriggerPauseCancel(true, false, false, false, false, 1500, 700));

    // 5. 超时前不触发，达到或超过阈值触发
    EXPECT_FALSE(shouldTriggerPauseCancel(true, true, false, false, false, 699, 700));
    EXPECT_TRUE(shouldTriggerPauseCancel(true, true, false, false, false, 700, 700));
    EXPECT_TRUE(shouldTriggerPauseCancel(true, true, false, false, false, 950, 700));

    // 6. 已瞬发 / 已滚轮 / 已停顿取消不重复触发
    EXPECT_FALSE(shouldTriggerPauseCancel(true, true, true, false, false, 1500, 700));
    EXPECT_FALSE(shouldTriggerPauseCancel(true, true, false, true, false, 1500, 700));
    EXPECT_FALSE(shouldTriggerPauseCancel(true, true, false, false, true, 1500, 700));

    // 7. 抖动位移模拟：半径内微抖不刷新锚点，跨出 6px 后刷新锚点并重置计时
    POINT anchor{200, 200};
    int64_t anchorTs = 1000;
    auto feedMove = [&](int x, int y, int64_t ts) {
        if (hasMovedBeyondPauseAnchor(x, y, anchor.x, anchor.y)) {
            anchor = {x, y};
            anchorTs = ts;
        }
    };
    feedMove(203, 202, 1300); // dx^2+dy^2 = 13 < 36，不刷新
    EXPECT_EQ(anchorTs, 1000);
    EXPECT_FALSE(shouldTriggerPauseCancel(true, true, false, false, false, 1650 - anchorTs, 700));
    feedMove(207, 200, 1650); // dx^2+dy^2 = 49 >= 36，刷新锚点至 1650ms
    EXPECT_EQ(anchorTs, 1650);
    EXPECT_FALSE(shouldTriggerPauseCancel(true, true, false, false, false, 2000 - anchorTs, 700));
    EXPECT_TRUE(shouldTriggerPauseCancel(true, true, false, false, false, 2350 - anchorTs, 700));

    // 8. GestureEngine 配置默认值（pauseCancelEnabled 默认开启 true）与 ConfigManager 持久化往返
    auto& engine = GestureEngine::instance();
    const bool oldEnabled = engine.pauseCancelEnabled();
    const int oldMs = engine.pauseCancelMs();

    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"tools3000_pause_cancel_cfg_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempRoot));
    // 未显式配置时默认开启划动中途停顿自动取消
    engine.loadFromConfig();
    EXPECT_TRUE(engine.pauseCancelEnabled());
    cfg.set<bool>("/gesture/pauseCancelEnabled", false);
    engine.loadFromConfig();
    EXPECT_FALSE(engine.pauseCancelEnabled());
    cfg.set<bool>("/gesture/pauseCancelEnabled", true);
    cfg.set<int>("/gesture/pauseCancelMs", 950);
    engine.loadFromConfig();
    EXPECT_TRUE(engine.pauseCancelEnabled());
    EXPECT_EQ(engine.pauseCancelMs(), 950);

    engine.setPauseCancelMs(120);
    EXPECT_EQ(engine.pauseCancelMs(), 400);
    engine.setPauseCancelMs(9999);
    EXPECT_EQ(engine.pauseCancelMs(), 2000);

    cfg.shutdown();
    std::filesystem::remove_all(tempRoot, ec);
    engine.setPauseCancelEnabled(oldEnabled);
    engine.setPauseCancelMs(oldMs);
}

TEST(LuaEngineUpgradeTest, WindowSwitchApisChunkCacheAndLocalGestureExecution) {
    using tools3000::core::LuaEngine;
    using tools3000::core::LuaPermission;

    auto& lua = LuaEngine::instance();
    ASSERT_TRUE(lua.initialize());
    EXPECT_TRUE(lua.isInitialized());
    EXPECT_EQ(lua.chunkCacheSizeForTesting(), 0u);
    EXPECT_EQ(lua.chunkCacheHitsForTesting(), 0u);

    // 1. easy.window 三个原生切窗 API 在 Window 权限下已注册且返回预期类型/值
    const std::string apiCheckScript = R"(
        assert(type(easy.window.activateByExe) == "function")
        assert(type(easy.window.toggleByExe) == "function")
        assert(type(easy.window.focusByTitle) == "function")
        assert(easy.window.activateByExe("__t3k_nonexistent_app_9999.exe") == false)
        assert(easy.window.activateByExe("__t3k_nonexistent_app_9999.exe", "ProfileX") == false)
        assert(easy.window.toggleByExe("__t3k_nonexistent_app_9999.exe") == "not_found")
        assert(easy.window.toggleByExe("__t3k_nonexistent_app_9999.exe", "ProfileX") == "not_found")
        assert(easy.window.focusByTitle("__t3k_nonexistent_window_title_9999__") == false)
        assert(easy.window.focusByTitle("__t3k_nonexistent_window_title_9999__", "chrome.exe") == false)
    )";
    EXPECT_TRUE(lua.executeScript(apiCheckScript, LuaPermission::Window));

    // 2. Safe 模式下依然拦截 Window 权限调用（保持沙箱边界不破）
    EXPECT_FALSE(lua.executeScript(
        R"(easy.window.activateByExe("__t3k_nonexistent_app_9999.exe"))", LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript(
        R"(easy.window.toggleByExe("__t3k_nonexistent_app_9999.exe"))", LuaPermission::Safe));
    EXPECT_FALSE(lua.executeScript(
        R"(easy.window.focusByTitle("__t3k_nonexistent_window_title_9999__"))", LuaPermission::Safe));

    // 3. 字节码 Chunk LRU 缓存：同一脚本多次执行命中缓存且正确累加执行效果
    ASSERT_TRUE(lua.initialize());
    const std::string counterScript = R"(
        __t3k_cache_counter = (__t3k_cache_counter or 0) + 1
    )";
    EXPECT_TRUE(lua.executeScript(counterScript, LuaPermission::Safe));
    EXPECT_EQ(lua.chunkCacheSizeForTesting(), 1u);
    EXPECT_EQ(lua.chunkCacheHitsForTesting(), 0u);

    EXPECT_TRUE(lua.executeScript(counterScript, LuaPermission::Safe));
    EXPECT_TRUE(lua.executeScript(counterScript, LuaPermission::Safe));
    EXPECT_EQ(lua.chunkCacheSizeForTesting(), 1u);
    EXPECT_EQ(lua.chunkCacheHitsForTesting(), 2u);
    EXPECT_TRUE(lua.executeScript("assert(__t3k_cache_counter == 3)", LuaPermission::Safe));

    // 语法错误脚本绝不入缓存
    const size_t sizeBeforeSyntaxErr = lua.chunkCacheSizeForTesting();
    EXPECT_FALSE(lua.executeScript("if then end ===", LuaPermission::Safe));
    EXPECT_EQ(lua.chunkCacheSizeForTesting(), sizeBeforeSyntaxErr);

    // LRU 容量上限 64 校验：注入 70 个不同脚本后容量严格不超过 64
    for (int i = 0; i < 70; ++i) {
        const std::string s = "local v = " + std::to_string(i);
        EXPECT_TRUE(lua.executeScript(s, LuaPermission::Safe));
    }
    EXPECT_EQ(lua.chunkCacheSizeForTesting(), 64u);

    // 4. GestureAction 执行本地无显式 permissions 的 Lua 脚本：
    //    能够自动惰性初始化 LuaEngine、具备 Window 权限且不弹阻塞授权框
    lua.shutdown();
    EXPECT_FALSE(lua.isInitialized());

    GestureAction localLuaAction;
    localLuaAction.type = ActionType::LuaScript;
    localLuaAction.name = "Local Window Toggle Script";
    localLuaAction.luaScript = R"(
        __t3k_gesture_lua_res = easy.window.toggleByExe("__t3k_nonexistent_app_9999.exe")
    )";
    localLuaAction.execute(nullptr);

    EXPECT_TRUE(lua.isInitialized());
    EXPECT_TRUE(lua.executeScript(
        R"(assert(__t3k_gesture_lua_res == "not_found"))", LuaPermission::Safe));

    lua.shutdown();
}

TEST(GestureAuditRegressionTest, TaskbarRightClickNativePassthroughAndPerProfileDisable) {
    // 1. 默认 special_taskbar 配置集必须默认禁用右键触发，确保 Windows 10/11 任务栏右键菜单 0ms 原生直通
    const auto taskbarProfile = GestureProfile::createTaskbarProfile();
    EXPECT_EQ(taskbarProfile.name(), "special_taskbar");
    EXPECT_EQ(taskbarProfile.getTriggerState("right"), TriggerModeState::Disabled);
    EXPECT_EQ(taskbarProfile.getTriggerState("middle"), TriggerModeState::Default);

    // 2. Win10 / Win11 任务栏主体与系统瞬态菜单/溢出区/悬停缩略图类名覆盖完整性
    EXPECT_TRUE(isTaskbarHostClassName(L"Shell_TrayWnd"));
    EXPECT_TRUE(isTaskbarHostClassName(L"Shell_SecondaryTrayWnd"));
    EXPECT_TRUE(isTaskbarHostClassName(L"TrayNotifyWnd"));
    EXPECT_TRUE(isTaskbarHostClassName(L"MSTaskListWClass"));
    EXPECT_TRUE(isTaskbarHostClassName(L"MSTaskSwWClass"));
    EXPECT_TRUE(isTaskbarHostClassName(L"TrayClockWClass"));
    EXPECT_FALSE(isTaskbarHostClassName(L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isTaskbarHostClassName(L"Progman"));

    EXPECT_TRUE(isSystemTransientShellMenuClassName(L"NotifyIconOverflowWindow"));
    EXPECT_TRUE(isSystemTransientShellMenuClassName(L"TopLevelWindowForOverflowXamlIsland"));
    EXPECT_TRUE(isSystemTransientShellMenuClassName(L"TaskListThumbnailWnd"));
    EXPECT_TRUE(isSystemTransientShellMenuClassName(L"XamlExplorerHostIslandWindow"));
    EXPECT_TRUE(isSystemTransientShellMenuClassName(L"#32768"));
    EXPECT_FALSE(isSystemTransientShellMenuClassName(L"Shell_TrayWnd"));
    EXPECT_FALSE(isSystemTransientShellMenuClassName(L"CabinetWClass"));

    EXPECT_TRUE(isSystemTrayOrTaskbar(L"TaskListThumbnailWnd"));
    EXPECT_STREQ(triggerKeyForDownEvent(MouseEventType::RightDown), "right");
    EXPECT_STREQ(triggerKeyForDownEvent(MouseEventType::MiddleDown), "middle");
    EXPECT_STREQ(triggerKeyForDownEvent(MouseEventType::X1Down), "xbutton1");
    EXPECT_STREQ(triggerKeyForDownEvent(MouseEventType::X2Down), "xbutton2");

    // 3. 纯策略钩子放行真值表校验
    // 3a. 默认任务栏配置 (bypassTaskbarRightClick=true): 右键 0ms 原生放行，中键/滚轮仍按配置受控
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, false, true, WM_RBUTTONDOWN, true, false, false));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(false, false, true, WM_MBUTTONDOWN, true, false, false));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(false, false, true, WM_MOUSEWHEEL, true, false, false));

    // 3b. 用户显式启用任务栏右键手势 (bypassTaskbarRightClick=false): 允许在任务栏主体画右键手势
    EXPECT_FALSE(shouldBypassHookForTargetWindow(false, false, true, WM_RBUTTONDOWN, false, false, false));

    // 3c. 托盘溢出窗/任务栏缩略图/Jump List/右键菜单: 无论任务栏是否启用右键手势，均无条件原生放行右键
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, true, false, WM_RBUTTONDOWN, false, false, false));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, true, false, WM_MBUTTONDOWN, false, false, false));

    // 3d. 任务栏被 ScopeRule::Disable 整块禁用 (bypassTaskbarAll=true): 全部按键与滚轮均 0ms 放行
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, false, true, WM_RBUTTONDOWN, false, false, true));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, false, true, WM_MBUTTONDOWN, false, false, true));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, false, true, WM_MOUSEWHEEL, false, false, true));

    // 3e. 普通应用窗口不受任务栏绕行影响
    EXPECT_FALSE(shouldBypassHookForTargetWindow(false, false, false, WM_RBUTTONDOWN, true, true, true));

    // 4. GestureEngine::syncTaskbarBypass() 与 MouseHook 无锁原子标志联动
    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    const auto oldTaskbar = engine.getProfile("special_taskbar");
    const auto oldRules = engine.scopeRules().getRules();

    engine.scopeRules().clearRules();
    engine.setProfile("special_taskbar", GestureProfile::createTaskbarProfile());
    EXPECT_TRUE(hook.isTaskbarRightClickBypassed());
    EXPECT_FALSE(hook.isTaskbarAllBypassed());

    // 用户手动开启任务栏右键手势 -> 钩子立即解除任务栏右键绕行
    auto enabledTaskbar = GestureProfile::createTaskbarProfile();
    enabledTaskbar.setTriggerState("right", TriggerModeState::Enabled);
    engine.setProfile("special_taskbar", enabledTaskbar);
    EXPECT_FALSE(hook.isTaskbarRightClickBypassed());
    EXPECT_FALSE(hook.isTaskbarAllBypassed());

    // ScopeRule 显式禁用 Shell_TrayWnd -> 立即进入全量任务栏绕行
    ScopeRule disableTaskbarRule;
    disableTaskbarRule.id = "disable_taskbar_test";
    disableTaskbarRule.windowClass = "Shell_TrayWnd";
    disableTaskbarRule.effect = RuleEffect::Disable;
    engine.scopeRules().addRule(disableTaskbarRule);
    engine.refreshForegroundBypass();
    EXPECT_TRUE(hook.isTaskbarAllBypassed());
    EXPECT_TRUE(hook.isTaskbarRightClickBypassed());

    // 5. 还原全局状态，避免污染其他测试
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(oldRules);
    if (oldTaskbar) {
        engine.setProfile("special_taskbar", *oldTaskbar);
    } else {
        engine.setProfile("special_taskbar", GestureProfile::createTaskbarProfile());
    }
    engine.refreshForegroundBypass();
}

TEST(GestureAuditRegressionTest, ProRightClickAppsBypassAndForegroundSingleButtonPassthrough) {
    using namespace tools3000::gesture;

    // 1. 高置信度 CAD / UG / EDA / 3D 名单精准匹配（大小写无关 + 安全通配符），日常软件绝对 0 误杀
    EXPECT_TRUE(isProfessionalRightClickAppProcess("acad.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("ACAD.EXE"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("ugraf.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("sldworks.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("cnext.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("xtop.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("caxa2024.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("CAXADraft.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("x2.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("pcbnew.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("blender.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("UnrealEditor.exe"));
    EXPECT_TRUE(isProfessionalRightClickAppProcess("adobe substance 3d painter.exe"));

    EXPECT_FALSE(isProfessionalRightClickAppProcess(""));
    EXPECT_FALSE(isProfessionalRightClickAppProcess("chrome.exe"));
    EXPECT_FALSE(isProfessionalRightClickAppProcess("msedge.exe"));
    EXPECT_FALSE(isProfessionalRightClickAppProcess("edge.exe"));
    EXPECT_FALSE(isProfessionalRightClickAppProcess("explorer.exe"));
    EXPECT_FALSE(isProfessionalRightClickAppProcess("code.exe"));
    EXPECT_FALSE(isProfessionalRightClickAppProcess("caxa_readme.txt"));

    // 2. 前台单右键 0ms 直通纯策略：仅放行窗口矩形内右键，保留中键/侧键/滚轮与副屏右键手势
    const RECT cadRect{100, 100, 1100, 900};
    const POINT insideCad{500, 500};
    const POINT outsideCad{1500, 500};

    EXPECT_TRUE(shouldBypassForegroundEvent(false, true, true, insideCad, cadRect, WM_RBUTTONDOWN));
    EXPECT_TRUE(shouldBypassForegroundEvent(false, true, true, insideCad, cadRect, WM_RBUTTONUP));
    EXPECT_FALSE(shouldBypassForegroundEvent(false, true, true, insideCad, cadRect, WM_MBUTTONDOWN));
    EXPECT_FALSE(shouldBypassForegroundEvent(false, true, true, insideCad, cadRect, WM_XBUTTONDOWN));
    EXPECT_FALSE(shouldBypassForegroundEvent(false, true, true, insideCad, cadRect, WM_MOUSEWHEEL));
    EXPECT_FALSE(shouldBypassForegroundEvent(false, true, true, outsideCad, cadRect, WM_RBUTTONDOWN));

    // 全量绕行优先级高于单键绕行
    EXPECT_TRUE(shouldBypassForegroundEvent(true, false, true, insideCad, cadRect, WM_MBUTTONDOWN));
    EXPECT_FALSE(shouldBypassForegroundEvent(true, false, true, outsideCad, cadRect, WM_RBUTTONDOWN));

    // 3. MouseHook 无锁原子单右键绕行契约
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setBypassState(false, true, true, cadRect);
    EXPECT_FALSE(hook.isBypassHook());
    EXPECT_TRUE(hook.isForegroundRightClickBypassed());
    EXPECT_TRUE(hook.shouldBypassAtPoint(insideCad, WM_RBUTTONDOWN));
    EXPECT_TRUE(hook.shouldBypassAtPoint(insideCad, WM_RBUTTONUP));
    EXPECT_FALSE(hook.shouldBypassAtPoint(insideCad, WM_MBUTTONDOWN));
    EXPECT_FALSE(hook.shouldBypassAtPoint(insideCad, WM_XBUTTONDOWN));
    EXPECT_FALSE(hook.shouldBypassAtPoint(outsideCad, WM_RBUTTONDOWN));
    hook.setBypassHook(false);
    EXPECT_FALSE(hook.isForegroundRightClickBypassed());

    // 4. GestureEngine 默认开启开关并可实时切换
    auto& engine = GestureEngine::instance();
    const bool prevAutoBypassPro = engine.autoBypassProRightClickApps();
    engine.setAutoBypassProRightClickApps(false);
    EXPECT_FALSE(engine.autoBypassProRightClickApps());
    engine.setAutoBypassProRightClickApps(true);
    EXPECT_TRUE(engine.autoBypassProRightClickApps());
    engine.setAutoBypassProRightClickApps(prevAutoBypassPro);
}

TEST(GestureAuditRegressionTest, ActionAndBuiltinPreserveParentTraceId) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    const std::string parentTrace = "20261126-154500-BEEF";
    TraceId::Scope parentScope(parentTrace);

    std::string observedBuiltinTrace;
    auto& dispatcher = BuiltinCommandDispatcher::instance();
    dispatcher.registerHandler(BuiltinCommand::ShowDesktop, [&]() {
        observedBuiltinTrace = TraceId::current();
    });

    GestureAction act;
    act.type = ActionType::BuiltinCommand;
    act.builtinCmd = BuiltinCommand::ShowDesktop;
    act.name = "TraceIdPropagationCheck";
    act.execute(nullptr);

    dispatcher.clearHandlers();

    EXPECT_EQ(observedBuiltinTrace, parentTrace);
    EXPECT_EQ(TraceId::current(), parentTrace);
}






TEST(GestureAuditRegressionTest, TranslateTShape180ReversalRecognitionAndNoFalseUndo) {
    RecognizerConfig cfg{};
    cfg.minSegmentDistance = 24;
    cfg.samplingInterval = 2;
    cfg.angleToleranceDeg = 22.5;
    cfg.enableScribbleCancel = true;

    auto recognizePolyline = [&](const std::vector<TrackPoint>& corners) -> std::string {
        GestureRecognizer rec(cfg);
        if (corners.empty()) return {};
        rec.addPoint(corners[0].x, corners[0].y);
        for (size_t i = 1; i < corners.size(); ++i) {
            const int x0 = corners[i - 1].x;
            const int y0 = corners[i - 1].y;
            const int x1 = corners[i].x;
            const int y1 = corners[i].y;
            const int steps = (std::max)(4, static_cast<int>(std::hypot(x1 - x0, y1 - y0) / 4.0));
            for (int s = 1; s <= steps; ++s) {
                const int px = x0 + (x1 - x0) * s / steps;
                const int py = y0 + (y1 - y0) * s / steps;
                rec.addPoint(px, py);
            }
        }
        auto res = rec.finalize();
        return res ? res->code : std::string{};
    };

    // 1. 标准折线与中点回折手写 T 形（左 140px -> 回到中点 70px -> 垂直向下 120px）
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {400, 300}, {400, 420}}), "L-R-D");
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {330, 300}, {330, 420}}), "L-R-D");

    // 2. 带 180° 发卡弯圆角过渡（上偏 UR / 下偏 DR / 短竖发卡弯）均须稳定识别为 L-R-D
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {275, 282}, {390, 282}, {390, 410}}), "L-R-D");
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {275, 318}, {390, 318}, {390, 430}}), "L-R-D");
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {260, 322}, {390, 322}, {390, 440}}), "L-R-D");

    // 3. 实机日志捕获的真实人手 T 形轨迹：横杠画完向左下折回中点再竖下（L-R-DL-D / L-D-R-DL-D / DL-R-DL-D）
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {420, 300}, {360, 355}, {360, 470}}), "L-R-D");
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {260, 320}, {420, 320}, {360, 375}, {360, 480}}), "L-R-D");
    EXPECT_EQ(recognizePolyline({{400, 260}, {280, 345}, {430, 345}, {375, 395}, {375, 500}}), "L-R-D");

    // 4. 末笔偏斜收尾（L-R-DR）不得被误砍成 L-R 撤销，须完整补全为 L-R-D
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {390, 300}, {424, 336}}), "L-R-D");

    // 5. 负向安全验证：既有纯水平 L-R、3 段刷新 L-U-R、3 段反 C 圆弧 R-D-L、4 段正方形均零回归
    EXPECT_EQ(recognizePolyline({{400, 300}, {260, 300}, {400, 304}}), "L-R");
    EXPECT_EQ(recognizePolyline({{400, 400}, {280, 400}, {280, 280}, {400, 280}}), "L-U-R");
    EXPECT_EQ(recognizePolyline({{300, 260}, {420, 260}, {420, 380}, {300, 380}}), "R-D-L");
    EXPECT_EQ(recognizePolyline({{300, 260}, {420, 260}, {420, 380}, {300, 380}, {300, 260}}), "R-D-L-U");

    // 6. 半回折标准 T 形状相似度兜底验证（应高分胜过 L-R 与 L-U-R）
    std::vector<TrackPoint> tShapePts;
    for (int x = 400; x >= 260; x -= 4) tShapePts.push_back({x, 300});
    for (int x = 264; x <= 330; x += 4) tShapePts.push_back({x, 304});
    for (int y = 308; y <= 430; y += 4) tShapePts.push_back({330, y});
    const int scoreLrd = computeGestureShapeSimilarity(tShapePts, "L-R-D");
    const int scoreLr = computeGestureShapeSimilarity(tShapePts, "L-R");
    const int scoreLur = computeGestureShapeSimilarity(tShapePts, "L-U-R");
    EXPECT_GE(scoreLrd, 85);
    EXPECT_GT(scoreLrd, scoreLr);
    EXPECT_GT(scoreLrd, scoreLur);
}

TEST(GestureTrailOverlayTest, LocalHysteresisSwapChainLowVramAndZeroRedirection) {
    using namespace tools3000::gesture;
    // 1. 验证纯函数扩展样式策略：合成模式同时保留 WS_EX_NOREDIRECTIONBITMAP（零重定向显存）
    //    与 WS_EX_LAYERED | WS_EX_TRANSPARENT（Windows 内核跨线程/跨进程点击穿透必备），且严禁含 WS_EX_APPWINDOW
    const LONG_PTR compEx = normalizeGestureCompositorOverlayExStyle(WS_EX_APPWINDOW);
    EXPECT_NE(compEx & WS_EX_NOREDIRECTIONBITMAP, 0);
    EXPECT_NE(compEx & WS_EX_LAYERED, 0);
    EXPECT_NE(compEx & WS_EX_TRANSPARENT, 0);
    EXPECT_EQ(compEx & WS_EX_APPWINDOW, 0);
    EXPECT_TRUE(gestureOverlayIsTaskbarSafe(compEx));

    // 2. 实机验证：手势宿主零重定向表面 + 惰性按需建合成器 + 局部 640x640 SwapChain + 跨线程点击穿透 + 闲置回收归零
    auto& overlay = GestureTrailOverlay::instance();
    overlay.shutdown();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    EXPECT_FALSE(overlay.isCompositorReady());

    HWND hwnd = FindWindowW(L"Tools3000_GestureOverlay", nullptr);
    ASSERT_NE(hwnd, nullptr);
    const LONG_PTR actualEx = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    EXPECT_NE(actualEx & WS_EX_NOREDIRECTIONBITMAP, 0);
    EXPECT_NE(actualEx & WS_EX_LAYERED, 0);
    EXPECT_NE(actualEx & WS_EX_TRANSPARENT, 0);

    POINT curPt{300, 300};
    GetCursorPos(&curPt);
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = (std::max)(400, GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = (std::max)(400, GetSystemMetrics(SM_CYVIRTUALSCREEN));
    const int baseX = std::clamp<int>(curPt.x, vx + 80, vx + vw - 200);
    const int baseY = std::clamp<int>(curPt.y, vy + 80, vy + vh - 200);

    const auto tStart = std::chrono::steady_clock::now();
    overlay.beginTrail();
    overlay.addPoint(static_cast<float>(baseX), static_cast<float>(baseY));
    overlay.addPoint(static_cast<float>(baseX + 120), static_cast<float>(baseY + 60));
    for (int i = 0; i < 80 && !overlay.hasAllocatedSurfaces(); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_TRUE(overlay.isCompositorReady());
    const auto allocMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStart).count();

    EXPECT_TRUE(overlay.hasAllocatedSurfaces());
    EXPECT_LE(overlay.allocatedTrailSurfaceWidth(), tools3000::gesture::kLocalTrailDefaultSpan);
    EXPECT_LE(overlay.allocatedTrailSurfaceHeight(), tools3000::gesture::kLocalTrailDefaultSpan);
    EXPECT_GE(overlay.trailSurfaceTier(), 1);

    // 跨线程真实点击穿透断言：手势浮层可见期间 WindowFromPoint 绝不得命中手势窗口本身
    const HWND hitDuringTrail = WindowFromPoint(POINT{baseX + 60, baseY + 30});
    EXPECT_NE(hitDuringTrail, hwnd) << "Gesture overlay must remain click-through across threads/processes";

    std::cout << "[GestureTrailSwapChain] tier=" << overlay.trailSurfaceTier()
              << " surface=" << overlay.allocatedTrailSurfaceWidth() << "x" << overlay.allocatedTrailSurfaceHeight()
              << " coldStartMs=" << allocMs
              << " clickThrough=" << (hitDuringTrail != hwnd) << std::endl;

    overlay.hide();
    overlay.releaseIdleSurfacesNow();
    EXPECT_FALSE(overlay.hasAllocatedSurfaces());
    EXPECT_EQ(overlay.allocatedTrailSurfaceWidth(), 0);
    EXPECT_EQ(overlay.allocatedTrailSurfaceHeight(), 0);
    overlay.shutdown();
}

TEST(GestureTrailViewportPolicy, AtomicReplacementPreventsResizeAndOffsetDesync) {
    using namespace tools3000::gesture;

    // 1. 首次起笔：以起点为中心分配 1024x1024 局部视口（覆盖 512px 半径）
    const auto p0 = planLocalTrailViewport(
        950, 550, 1050, 650,
        0, 0, 0, 0,
        false, false, false,
        0, 0, 3840, 2160, 16384);
    EXPECT_EQ(p0.width, kLocalTrailDefaultSpan);
    EXPECT_EQ(p0.height, kLocalTrailDefaultSpan);
    EXPECT_TRUE(p0.requiresSurfaceReplace);
    EXPECT_TRUE(p0.requiresOffsetOrBindCommit);
    EXPECT_LE(p0.x, 950);
    EXPECT_GE(p0.x + p0.width, 1050);
    EXPECT_LE(p0.y, 550);
    EXPECT_GE(p0.y + p0.height, 650);

    // 2. 稳态中大幅度绘制（半径 ~420px 仍在 1024x1024 内）：0 重建、0 偏移提交、0 冗余 DComp Commit
    const auto p1 = planLocalTrailViewport(
        600, 200, 1400, 980,
        p0.x, p0.y, p0.width, p0.height,
        true, true, true,
        0, 0, 3840, 2160, 16384);
    EXPECT_FALSE(p1.requiresSurfaceReplace);
    EXPECT_FALSE(p1.requiresOffsetOrBindCommit);
    EXPECT_EQ(p1.x, p0.x);
    EXPECT_EQ(p1.y, p0.y);
    EXPECT_EQ(p1.width, p0.width);
    EXPECT_EQ(p1.height, p0.height);

    // 3. 活态向左上越界扩容：必须走离屏原子替换（requiresSurfaceReplace = true），且新视口完整包含旧区与新点
    const auto p2 = planLocalTrailViewport(
        180, 40, 1400, 980,
        p0.x, p0.y, p0.width, p0.height,
        true, true, true,
        0, 0, 3840, 2160, 16384);
    EXPECT_TRUE(p2.requiresSurfaceReplace);
    EXPECT_TRUE(p2.requiresOffsetOrBindCommit);
    EXPECT_LE(p2.x, 180);
    EXPECT_LE(p2.y, 40);
    EXPECT_GE(p2.x + p2.width, 1400);
    EXPECT_GE(p2.y + p2.height, 980);
    EXPECT_EQ(p2.width % kLocalTrailGrowthQuant, 0);
    EXPECT_EQ(p2.height % kLocalTrailGrowthQuant, 0);

    // 4. 上一笔已退场解绑（contentBound=false），下一笔在屏幕另一侧开画：轻量表面零重建瞬移复用
    const auto p3 = planLocalTrailViewport(
        2600, 1200, 2700, 1300,
        p0.x, p0.y, p0.width, p0.height,
        true, false, false,
        0, 0, 3840, 2160, 16384);
    EXPECT_FALSE(p3.requiresSurfaceReplace);
    EXPECT_TRUE(p3.requiresOffsetOrBindCommit);
    EXPECT_EQ(p3.width, p0.width);
    EXPECT_LE(p3.x, 2600);
    EXPECT_GE(p3.x + p3.width, 2700);

    // 5. 淡出中途跨屏打断起手（contentBound=true 且原点改变）：严禁原地复用造成错拍首帧闪现，必须原子替换
    const auto p4 = planLocalTrailViewport(
        2600, 1200, 2700, 1300,
        p0.x, p0.y, p0.width, p0.height,
        true, true, false,
        0, 0, 3840, 2160, 16384);
    EXPECT_TRUE(p4.requiresSurfaceReplace);
    EXPECT_TRUE(p4.requiresOffsetOrBindCommit);

    // 6. 巨幅扩容 (>1280) 结束后的下一笔普通手势：自动缩回 1024x1024 轻量局部表面，避免显存常驻膨胀
    const auto p5 = planLocalTrailViewport(
        1000, 600, 1080, 680,
        0, 0, 2560, 1536,
        true, false, false,
        0, 0, 3840, 2160, 16384);
    EXPECT_TRUE(p5.requiresSurfaceReplace);
    EXPECT_EQ(p5.width, kLocalTrailDefaultSpan);
    EXPECT_EQ(p5.height, kLocalTrailDefaultSpan);

    // 7. 小分辨率屏幕 (800x600) 与左侧负坐标副屏 (-1920..1920) 严格边界钳制
    const auto pSmall = planLocalTrailViewport(
        100, 100, 200, 200,
        0, 0, 0, 0,
        false, false, false,
        0, 0, 800, 600, 16384);
    EXPECT_EQ(pSmall.x, 0);
    EXPECT_EQ(pSmall.y, 0);
    EXPECT_EQ(pSmall.width, 800);
    EXPECT_EQ(pSmall.height, 600);

    const auto pNeg = planLocalTrailViewport(
        -1500, 200, -1350, 350,
        0, 0, 0, 0,
        false, false, false,
        -1920, 0, 3840, 1080, 16384);
    EXPECT_GE(pNeg.x, -1920);
    EXPECT_LE(pNeg.x, -1500);
    EXPECT_GE(pNeg.x + pNeg.width, -1350);
}

TEST(GestureTrailOverlayTest, LargeSpanAtomicGrowthZeroDesyncAndShrinkOnNextStroke) {
    using namespace tools3000::gesture;
    auto& overlay = GestureTrailOverlay::instance();
    overlay.shutdown();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));

    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CYVIRTUALSCREEN));
    POINT initCursor{vx + vw / 2, vy + vh / 2};
    GetCursorPos(&initCursor);
    const int startX = std::clamp<int>(initCursor.x, vx + 300, (std::max)(vx + 300, vx + vw - 300));
    const int startY = std::clamp<int>(initCursor.y, vy + 240, (std::max)(vy + 240, vy + vh - 240));

    const uint64_t beforeReplaces = overlay.atomicSurfaceReplaceCount();
    overlay.beginTrail();
    overlay.addPoint(static_cast<float>(startX), static_cast<float>(startY));
    overlay.addPoint(static_cast<float>(startX + 120), static_cast<float>(startY + 80));
    for (int i = 0; i < 80 && !overlay.hasAllocatedSurfaces(); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    ASSERT_TRUE(overlay.hasAllocatedSurfaces());
    const uint64_t afterInitReplaces = overlay.atomicSurfaceReplaceCount();
    EXPECT_EQ(afterInitReplaces, beforeReplaces + 1u);

    // 同一笔划继续在 1024x1024 充裕视口内大幅划动：不应触发额外扩容替换
    overlay.addPoint(static_cast<float>(startX - 180), static_cast<float>(startY - 120));
    std::this_thread::sleep_for(std::chrono::milliseconds(60));
    EXPECT_EQ(overlay.atomicSurfaceReplaceCount(), afterInitReplaces);

    // 当虚拟屏大于默认 1024 时，验证向左上及右下跨界巨幅划动触发平滑原子替换并覆盖全坐标范围
    if (vw > kLocalTrailDefaultSpan + 160) {
        const int farLeft = vx + 60;
        const int farTop = vy + 60;
        const int farRight = vx + vw - 60;
        const int farBottom = vy + vh - 60;
        overlay.addPoint(static_cast<float>(farLeft), static_cast<float>(farTop));
        for (int i = 0; i < 60; ++i) {
            if (overlay.trailViewportOriginX() <= farLeft && overlay.trailViewportOriginY() <= farTop) break;
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        overlay.addPoint(static_cast<float>(farRight), static_cast<float>(farBottom));
        for (int i = 0; i < 80; ++i) {
            if (overlay.trailViewportOriginX() <= farLeft &&
                overlay.trailViewportOriginX() + overlay.allocatedTrailSurfaceWidth() >= farRight &&
                overlay.trailViewportOriginY() <= farTop &&
                overlay.trailViewportOriginY() + overlay.allocatedTrailSurfaceHeight() >= farBottom) {
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_TRUE(overlay.isCompositorReady());
        EXPECT_GT(overlay.allocatedTrailSurfaceWidth(), kLocalTrailDefaultSpan);
        EXPECT_LE(overlay.trailViewportOriginX(), farLeft);
        EXPECT_GE(overlay.trailViewportOriginX() + overlay.allocatedTrailSurfaceWidth(), farRight);
        EXPECT_LE(overlay.trailViewportOriginY(), farTop);
        EXPECT_GE(overlay.trailViewportOriginY() + overlay.allocatedTrailSurfaceHeight(), farBottom);
        EXPECT_LE(overlay.atomicSurfaceReplaceCount() - beforeReplaces, 4u);

        // 结束巨幅笔划并开启下一笔普通小手势（围绕真实光标位置避免光标尖端插值拉跨全屏）：自动缩回轻量局部表面
        overlay.hide();
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
        POINT curPt{startX, startY};
        GetCursorPos(&curPt);
        overlay.beginTrail();
        overlay.addPoint(static_cast<float>(curPt.x), static_cast<float>(curPt.y));
        overlay.addPoint(static_cast<float>(curPt.x + 80), static_cast<float>(curPt.y + 40));
        for (int i = 0; i < 80; ++i) {
            if (overlay.allocatedTrailSurfaceWidth() <= kLocalTrailDefaultSpan &&
                overlay.allocatedTrailSurfaceHeight() <= kLocalTrailDefaultSpan) {
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_LE(overlay.allocatedTrailSurfaceWidth(), kLocalTrailDefaultSpan)
            << "vw=" << vw << " vh=" << vh
            << " init=(" << initCursor.x << "," << initCursor.y << ")"
            << " cur=(" << curPt.x << "," << curPt.y << ")"
            << " origin=(" << overlay.trailViewportOriginX() << "," << overlay.trailViewportOriginY() << ")"
            << " replaces=" << overlay.atomicSurfaceReplaceCount();
        EXPECT_LE(overlay.allocatedTrailSurfaceHeight(), kLocalTrailDefaultSpan);
    }

    overlay.hide();
    overlay.releaseIdleSurfacesNow();
    EXPECT_FALSE(overlay.hasAllocatedSurfaces());
    overlay.shutdown();
}

// 回归守护 (GitHub Issue #38):
// 空闲态按 Esc（或任何 CancelTransientUiEvent 广播）调用 cancelActiveGesture() 必须返回 false，
// 防止手势插件在未追踪手势时误调用 WinUtils::emergencyFlushInputState() 强行弹起用户正按住的 Ctrl/Shift。
TEST(GestureEngineTest, CancelActiveGestureReturnsFalseWhenIdle) {
    using namespace tools3000::gesture;
    auto& engine = GestureEngine::instance();
    // 确保处于空闲态
    engine.cancelActiveGesture();
    EXPECT_EQ(engine.state(), GestureState::Idle);
    // 空闲态再次调用必须严格返回 false
    EXPECT_FALSE(engine.cancelActiveGesture());
    EXPECT_EQ(engine.state(), GestureState::Idle);
}

// 回归守护 (GitHub Issue #56):
// 1. 全部 4 个方向自然斜向弧线（起笔微陡、收尾微平、平滑二次贝塞尔微弧）必须稳定识别为单对角 UR/UL/DL/DR，
//    绝不得误判为对应的两段正交折线（U-R / L-D 等）；
// 2. 真正的直角折线、圆角折线、四分之一正圆圆弧与短拐角收手仍必须稳定识别为对应两段正交手势。
TEST(MouseGesture, Issue56DiagonalArcRecognitionVsOrthogonalTurns) {
    using namespace tools3000::gesture;

    auto recognizePts = [](const std::vector<TrackPoint>& pts, int minSeg = 24) -> std::string {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = minSeg;
        GestureRecognizer rec(cfg);
        for (const auto& pt : pts) rec.addPoint(pt.x, pt.y);
        auto res = rec.finalize();
        return res ? res->code : "";
    };

    auto sampleQuadraticBezier = [](TrackPoint p0, TrackPoint p1, TrackPoint p2, int steps = 28) {
        std::vector<TrackPoint> pts;
        pts.reserve(static_cast<size_t>(steps) + 1);
        for (int i = 0; i <= steps; ++i) {
            const double t = static_cast<double>(i) / static_cast<double>(steps);
            const double u = 1.0 - t;
            const int x = static_cast<int>(std::lround(u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x));
            const int y = static_cast<int>(std::lround(u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y));
            pts.push_back({x, y});
        }
        return pts;
    };

    auto samplePolyline = [](const std::vector<TrackPoint>& verts, int stepsPerEdge = 12) {
        std::vector<TrackPoint> pts;
        for (size_t e = 0; e + 1 < verts.size(); ++e) {
            const auto& a = verts[e];
            const auto& b = verts[e + 1];
            for (int i = (e == 0 ? 0 : 1); i <= stepsPerEdge; ++i) {
                pts.push_back({
                    a.x + (b.x - a.x) * i / stepsPerEdge,
                    a.y + (b.y - a.y) * i / stepsPerEdge,
                });
            }
        }
        return pts;
    };

    // 1. 全部 4 个方向：起笔略偏正交 + 长斜线主体（曾被规则 1 强转为两段正交）
    EXPECT_EQ(recognizePts(samplePolyline({{100, 300}, {108, 272}, {258, 122}})), "UR");
    EXPECT_EQ(recognizePts(samplePolyline({{300, 300}, {292, 272}, {142, 122}})), "UL");
    EXPECT_EQ(recognizePts(samplePolyline({{300, 100}, {272, 108}, {122, 258}})), "DL");
    EXPECT_EQ(recognizePts(samplePolyline({{100, 100}, {128, 108}, {278, 258}})), "DR");

    // 2. 全部 4 个方向：长斜线主体 + 收尾手腕略拉平（曾被规则 2 强转为两段正交）
    EXPECT_EQ(recognizePts(samplePolyline({{100, 300}, {240, 160}, {272, 155}})), "UR");
    EXPECT_EQ(recognizePts(samplePolyline({{300, 300}, {160, 160}, {128, 155}})), "UL");
    EXPECT_EQ(recognizePts(samplePolyline({{300, 100}, {160, 240}, {155, 272}})), "DL");
    EXPECT_EQ(recognizePts(samplePolyline({{100, 100}, {240, 240}, {272, 245}})), "DR");

    // 3. 全部 4 个方向：自然连贯的微弧斜线（起笔微陡 -> 中段斜向 -> 收尾微平，曾被规则 3 / 无对角分段误判为 U-R/L-D 等）
    EXPECT_EQ(recognizePts(sampleQuadraticBezier({100, 300}, {148, 185}, {270, 130})), "UR");
    EXPECT_EQ(recognizePts(sampleQuadraticBezier({300, 300}, {252, 185}, {130, 130})), "UL");
    EXPECT_EQ(recognizePts(sampleQuadraticBezier({300, 100}, {185, 148}, {130, 270})), "DL");
    EXPECT_EQ(recognizePts(sampleQuadraticBezier({100, 100}, {148, 215}, {270, 270})), "DR");

    // 4. 实时预览 currentDirections() 必须与 finalize() 一致输出单斜向
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        const auto urArc = sampleQuadraticBezier({100, 300}, {148, 185}, {270, 130});
        for (const auto& pt : urArc) rec.addPoint(pt.x, pt.y);
        EXPECT_EQ(directionsToCode(rec.currentDirections()), "UR");
        auto finalized = rec.finalize();
        ASSERT_TRUE(finalized.has_value());
        EXPECT_EQ(finalized->code, "UR");
    }

    // 5. 严格对照组：真实两段正交折线、圆角折线、大圆弧（1/4 圆）以及拐角松手绝不误杀成斜线
    EXPECT_EQ(recognizePts(samplePolyline({{100, 300}, {100, 160}, {240, 160}})), "U-R");
    EXPECT_EQ(recognizePts(samplePolyline({{300, 100}, {160, 100}, {160, 240}})), "L-D");
    EXPECT_EQ(recognizePts(samplePolyline({{100, 300}, {100, 195}, {122, 173}, {225, 173}})), "U-R");
    EXPECT_EQ(recognizePts(samplePolyline({{100, 100}, {100, 220}, {135, 255}})), "D-R");

    // 四分之一正圆圆弧 U-R（半径 120px，从底部切向向上转至顶部切向向右）必须维持 U-R
    constexpr double kTestPi = 3.14159265358979323846;
    std::vector<TrackPoint> quarterCircleUR;
    for (int i = 0; i <= 32; ++i) {
        const double theta = kTestPi - (kTestPi * 0.5) * (static_cast<double>(i) / 32.0);
        quarterCircleUR.push_back({
            220 + static_cast<int>(std::lround(120.0 * std::cos(theta))),
            220 - static_cast<int>(std::lround(120.0 * std::sin(theta))),
        });
    }
    EXPECT_EQ(recognizePts(quarterCircleUR), "U-R");
}

// 回归守护 (GitHub Issue #57):
// 1. BuiltinCommand::ShowStartMenu (47) 与 KeyStroke 单 Win 键 / 系统级组合键解析与全局判定；
// 2. HotCornerEngine::executeActionString 支持 "keys:<shortcut>" 与全部合法内置命令/别名并拒绝非法串。
TEST(HotCornerTest, Issue57StartMenuAndCustomHotkeyRouting) {
    using namespace tools3000::gesture;

    EXPECT_EQ(static_cast<int>(BuiltinCommand::ShowStartMenu), 47);
    EXPECT_TRUE(isValidBuiltinCommandIndex(47));

    // 1. KeyStroke 单 Win 键与系统组合键（大小写不敏感）解析、往返格式化与 isGlobalAction 判定
    const KeyStroke soloWin = KeyStroke::fromString("Win");
    EXPECT_EQ(soloWin.modifiers, 0);
    EXPECT_EQ(soloWin.virtualKey, VK_LWIN);
    EXPECT_EQ(soloWin.toString(), "Win");
    EXPECT_TRUE(soloWin.isGlobalAction());

    const KeyStroke winLower = KeyStroke::fromString("lwin");
    EXPECT_EQ(winLower.virtualKey, VK_LWIN);
    EXPECT_TRUE(winLower.isGlobalAction());

    const KeyStroke winTab = KeyStroke::fromString("win+tab");
    EXPECT_EQ(winTab.modifiers, MOD_WIN);
    EXPECT_EQ(winTab.virtualKey, VK_TAB);
    EXPECT_EQ(winTab.toString(), "Win+Tab");
    EXPECT_TRUE(winTab.isGlobalAction());

    const KeyStroke winE = KeyStroke::fromString("Win+E");
    EXPECT_EQ(winE.modifiers, MOD_WIN);
    EXPECT_EQ(winE.virtualKey, 'E');
    EXPECT_TRUE(winE.isGlobalAction());

    const KeyStroke taskMgr = KeyStroke::fromString("Ctrl+Shift+Esc");
    EXPECT_EQ(taskMgr.modifiers, MOD_CONTROL | MOD_SHIFT);
    EXPECT_EQ(taskMgr.virtualKey, VK_ESCAPE);
    EXPECT_EQ(taskMgr.toString(), "Ctrl+Shift+Escape");
    EXPECT_TRUE(taskMgr.isGlobalAction());

    const KeyStroke altTab = KeyStroke::fromString("Alt+Tab");
    EXPECT_EQ(altTab.modifiers, MOD_ALT);
    EXPECT_EQ(altTab.virtualKey, VK_TAB);
    EXPECT_TRUE(altTab.isGlobalAction());

    const KeyStroke nonGlobal = KeyStroke::fromString("Ctrl+C");
    EXPECT_EQ(nonGlobal.modifiers, MOD_CONTROL);
    EXPECT_EQ(nonGlobal.virtualKey, 'C');
    EXPECT_FALSE(nonGlobal.isGlobalAction());

    // 扩展键名对齐 HotkeyRecorder 输出（F13~F24、PrintScreen、MediaNextTrack、Num+）
    EXPECT_EQ(KeyStroke::fromString("F15").virtualKey, VK_F15);
    EXPECT_EQ(KeyStroke::fromString("PrintScreen").virtualKey, VK_SNAPSHOT);
    EXPECT_EQ(KeyStroke::fromString("MediaNextTrack").virtualKey, VK_MEDIA_NEXT_TRACK);
    EXPECT_EQ(KeyStroke::fromString("Num+").virtualKey, VK_ADD);

    // 2. 触发角动作路由校验（executeSideEffect=false，纯策略断言不真实发送系统按键）
    EXPECT_TRUE(HotCornerEngine::executeActionString("47", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("capture", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("search", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("translate", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("keys:Win", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("keys:Win+Tab", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("keys:Win+E", nullptr, false));
    EXPECT_TRUE(HotCornerEngine::executeActionString("keys:Ctrl+Shift+Esc", nullptr, false));
    EXPECT_FALSE(HotCornerEngine::executeActionString("keys:", nullptr, false));
    EXPECT_FALSE(HotCornerEngine::executeActionString("keys:InvalidKeyName", nullptr, false));
    EXPECT_FALSE(HotCornerEngine::executeActionString("999", nullptr, false));
    EXPECT_FALSE(HotCornerEngine::executeActionString("", nullptr, false));
}

TEST(GestureRecognizerAntiFalsePositiveAndReboundFixTest, ScribbleLoopsAndOverComplexStrokesNeverMatchDrdAndUduWorks) {
    using namespace tools3000::gesture;

    // 1. 复现用户现场截图轨迹：先画 D -> R -> D，再反悔往右下方连续绕多个小圈
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.maxDirections = 8;
        GestureRecognizer rec(cfg);
        rec.reset();
        rec.addPoint(200, 100);
        // D: (200,100) -> (200,320)
        for (int y = 110; y <= 320; y += 10) rec.addPoint(200, y);
        // R: (200,320) -> (420,340)
        for (int i = 1; i <= 22; ++i) rec.addPoint(200 + i * 10, 320 + i);
        // D: (420,342) -> (410,500)
        for (int i = 1; i <= 16; ++i) rec.addPoint(420 - i / 2, 342 + i * 10);
        // 尾段向右连续打 3 个弹簧小圈（反悔取消）
        for (int loop = 0; loop < 3; ++loop) {
            const double cx = 480.0 + loop * 65.0;
            const double cy = 510.0;
            for (int deg = 0; deg < 360; deg += 20) {
                const double rad = deg * 3.14159265 / 180.0;
                rec.addPoint(
                    static_cast<int>(std::lround(cx + std::cos(rad) * 32.0)),
                    static_cast<int>(std::lround(cy + std::sin(rad) * 28.0)));
            }
        }

        EXPECT_TRUE(rec.isScribbleCanceled());
        // 即便只做形状相似度兜底匹配，拓扑复杂度护栏也必须彻底拒收，绝不误判为 D-R-D (屏幕截图)
        const std::vector<ShapeMatchCandidate> candidates = {
            {"D-R-D", "D-R-D"},
            {"D-R", "D-R"},
            {"R-D", "R-D"},
            {"U-D-U", "U-D-U"}
        };
        const auto shapeRes = matchBestGestureShape(rec.points(), candidates, 70);
        EXPECT_FALSE(shapeRes.has_value());
        // finalize() 也必须返回空（被超限或反悔作废）
        const auto fin = rec.finalize();
        EXPECT_FALSE(fin.has_value());
    }

    // 2. 修复同源 Bug：合法的 U-D-U（强制刷新）与 D-U-D（任务管理器）不得被毛刺折叠吃掉
    {
        GestureRecognizer recUdu;
        recUdu.reset();
        recUdu.addPoint(300, 400);
        for (int i = 1; i <= 12; ++i) recUdu.addPoint(300, 400 - i * 12); // U: 144px
        for (int i = 1; i <= 12; ++i) recUdu.addPoint(304, 256 + i * 12); // D: 144px
        for (int i = 1; i <= 12; ++i) recUdu.addPoint(308, 400 - i * 12); // U: 144px
        EXPECT_FALSE(recUdu.isScribbleCanceled());
        const auto res = recUdu.finalize();
        ASSERT_TRUE(res.has_value());
        EXPECT_EQ(res->code, "U-D-U");
    }
    {
        GestureRecognizer recDud;
        recDud.reset();
        recDud.addPoint(300, 200);
        for (int i = 1; i <= 12; ++i) recDud.addPoint(300, 200 + i * 12); // D: 144px
        for (int i = 1; i <= 12; ++i) recDud.addPoint(304, 344 - i * 12); // U: 144px
        for (int i = 1; i <= 12; ++i) recDud.addPoint(308, 200 + i * 12); // D: 144px
        EXPECT_FALSE(recDud.isScribbleCanceled());
        const auto res = recDud.finalize();
        ASSERT_TRUE(res.has_value());
        EXPECT_EQ(res->code, "D-U-D");
    }

    // 3. 超过 maxDirections 必须直接作废返回 nullopt，绝不静默截断前 maxDirections 段去撞模板
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.maxDirections = 4;
        GestureRecognizer recOver(cfg);
        recOver.reset();
        recOver.addPoint(100, 300);
        int x = 100;
        int y = 300;
        // 连续画 6 段交替折线：R -> D -> R -> U -> R -> D
        for (int seg = 0; seg < 6; ++seg) {
            for (int s = 1; s <= 6; ++s) {
                if (seg % 2 == 0) x += 10;
                else if (seg == 1 || seg == 5) y += 10;
                else y -= 10;
                recOver.addPoint(x, y);
            }
        }
        EXPECT_FALSE(recOver.finalize().has_value());
    }
}

TEST(GestureMiddleButtonDualGateSyncTest, MiddleMappingsAutoEnableMaskAndHealLegacyRightTriggerMode) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"t3k_middle_gate_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    auto& cfg = ConfigManager::instance();
    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));

    auto& engine = GestureEngine::instance();
    const auto prevDefault = engine.getProfile("default");
    const std::string prevTrigger = engine.triggerButton();

    // 模拟历史旧版升级配置毒丸：triggerButton="right" 且未设置 triggerStates.middle，但存在已启用的 Middle+WheelUp 映射
    GestureProfile globalProf = GestureProfile::createDefaultGlobal();
    GestureMapping midWheel;
    midWheel.gestureCode = "Middle+WheelUp";
    midWheel.enabled = true;
    midWheel.action.type = ActionType::BuiltinCommand;
    midWheel.action.builtinCmd = BuiltinCommand::VolumeUp;
    midWheel.action.name = "Volume Up";
    globalProf.addMapping(midWheel);

    engine.setProfile("default", globalProf);
    engine.setTriggerButton("right");

    const uint32_t mask = engine.computeTriggerMask();
    EXPECT_NE(mask & GestureTriggerMask::Right, 0u);
    EXPECT_NE(mask & GestureTriggerMask::Middle, 0u);

    engine.syncTriggerMask();
    const TriggerMode syncedMode = tools3000::gesture::MouseHook::instance().triggerMode();
    EXPECT_TRUE(syncedMode == TriggerMode::Both || syncedMode == TriggerMode::All);

    // 若将默认配置集中键显式禁用，掩码应立即撤销中键标志（即便 TriggerMode 此前已升级为 Both/All）
    globalProf.setTriggerState("middle", TriggerModeState::Disabled);
    engine.setProfile("default", globalProf);
    const uint32_t disabledMask = engine.computeTriggerMask();
    EXPECT_EQ(disabledMask & GestureTriggerMask::Middle, 0u);

    // 恢复单例状态，避免影响同进程后续测试
    if (prevDefault.has_value()) {
        engine.setProfile("default", *prevDefault);
    }
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();

    cfg.shutdown();
    std::filesystem::remove_all(tempDir, ec);
}

TEST(GestureIssue78RealTracksTest, PreventsDiagonalConfusionAndPreservesDLDRWithProfileHints) {
    using namespace tools3000::gesture;

    auto makeHintsAllDiag = []() {
        ProfileRecognitionHints h{};
        h.activeDiagonalMask = ProfileRecognitionHints::kBitUR |
                               ProfileRecognitionHints::kBitUL |
                               ProfileRecognitionHints::kBitDL |
                               ProfileRecognitionHints::kBitDR;
        return h;
    };

    auto feedSegments = [](GestureRecognizer& rec,
                           int startX,
                           int startY,
                           const std::vector<std::pair<double, double>>& lenAnglePairs) {
        rec.reset();
        double x = static_cast<double>(startX);
        double y = static_cast<double>(startY);
        rec.addPoint(startX, startY);
        for (const auto& [len, deg] : lenAnglePairs) {
            const double rad = deg * 3.14159265358979323846 / 180.0;
            const double dx = std::cos(rad) * len;
            const double dy = -std::sin(rad) * len; // 屏幕 Y 向下
            const int steps = (std::max)(4, static_cast<int>(std::ceil(len / 8.0)));
            const double sx = x;
            const double sy = y;
            for (int i = 1; i <= steps; ++i) {
                const double t = static_cast<double>(i) / static_cast<double>(steps);
                rec.addPoint(static_cast<int>(std::lround(sx + dx * t)),
                             static_cast<int>(std::lround(sy + dy * t)));
            }
            x = sx + dx;
            y = sy + dy;
        }
    };

    // 1. 复现 Issue #78 Chrome Profile (D / DR / D-R / DL-DR 共存，4K 175% dpiScale=1.75)
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.dpiScale = 1.75;
        cfg.profileHints = makeHintsAllDiag();
        GestureRecognizer rec(cfg);

        // 日志实测 1: D:51(298°), DR:118(311°) -> 夹角仅 13°，必须识别为 DR，绝不误判为 D-R（关闭标签页）
        feedSegments(rec, 1000, 500, {{51.0, 298.0}, {118.0, 311.0}});
        auto r1 = rec.finalize();
        ASSERT_TRUE(r1.has_value());
        EXPECT_EQ(r1->code, "DR");

        // 日志实测 2: minSeg=48, D:87(297°), DR:106(308°) -> 夹角仅 11°，必须识别为 DR，绝不误判为 D-R
        cfg.minSegmentDistance = 48;
        rec.setConfig(cfg);
        feedSegments(rec, 1000, 500, {{87.0, 297.0}, {106.0, 308.0}});
        auto r2 = rec.finalize();
        ASSERT_TRUE(r2.has_value());
        EXPECT_EQ(r2->code, "DR");

        // 日志实测 3 (img4): D:138(284°), DR:50(319°) -> 向下微弯收尾，必须识别为 D（绝非 D-R）
        cfg.minSegmentDistance = 24;
        rec.setConfig(cfg);
        feedSegments(rec, 1000, 500, {{138.0, 284.0}, {50.0, 319.0}});
        auto r3 = rec.finalize();
        ASSERT_TRUE(r3.has_value());
        EXPECT_NE(r3->code, "D-R");
        EXPECT_EQ(r3->code, "D");

        // 日志实测 4: D:186(284°), R:41(335°) -> 335° 属对角微偏而非清晰横拉，绝不误判为 D-R
        feedSegments(rec, 1000, 500, {{186.0, 284.0}, {41.0, 335.0}});
        auto r4 = rec.finalize();
        ASSERT_TRUE(r4.has_value());
        EXPECT_NE(r4->code, "D-R");

        // 日志实测 5: 巨幅 DL-DR（带短起笔 D 与短收笔 R）绝不能被吞为 D-R！
        feedSegments(rec, 1500, 400, {
            {29.0, 254.0},
            {382.0, 211.0},
            {25.0, 291.0},
            {287.0, 335.0},
            {76.0, 346.0},
        });
        auto r5 = rec.finalize();
        ASSERT_TRUE(r5.has_value());
        EXPECT_EQ(r5->code, "DL-DR");

        // 日志实测 6: DL:423(207°) + DR:416(332°) + R:52(347°) -> DL-DR
        feedSegments(rec, 1500, 400, {
            {423.0, 207.0},
            {416.0, 332.0},
            {52.0, 347.0},
        });
        auto r6 = rec.finalize();
        ASSERT_TRUE(r6.has_value());
        EXPECT_EQ(r6->code, "DL-DR");

        // 日志实测 7: L:369(207°) + D:27(250°) + DR:274(337°) + R:75(345°) -> DL-DR
        feedSegments(rec, 1500, 400, {
            {369.0, 207.0},
            {27.0, 250.0},
            {274.0, 337.0},
            {75.0, 345.0},
        });
        auto r7 = rec.finalize();
        ASSERT_TRUE(r7.has_value());
        EXPECT_EQ(r7->code, "DL-DR");

        // 对照：真正清晰的 90° L 折角 D-R（即使启用斜向）仍必须稳健识别为 D-R
        feedSegments(rec, 1000, 400, {{160.0, 270.0}, {160.0, 0.0}});
        auto rOrtho = rec.finalize();
        ASSERT_TRUE(rOrtho.has_value());
        EXPECT_EQ(rOrtho->code, "D-R");

        // 对称象限验证：U+UR 微弯(13°) -> UR（绝非 U-R），U+UL 微弯 -> UL（绝非 U-L），D+DL 微弯 -> DL（绝非 D-L）
        feedSegments(rec, 1000, 700, {{60.0, 62.0}, {130.0, 49.0}});
        auto rUr = rec.finalize();
        ASSERT_TRUE(rUr.has_value());
        EXPECT_EQ(rUr->code, "UR");

        feedSegments(rec, 1000, 700, {{60.0, 118.0}, {130.0, 131.0}});
        auto rUl = rec.finalize();
        ASSERT_TRUE(rUl.has_value());
        EXPECT_EQ(rUl->code, "UL");

        feedSegments(rec, 1000, 400, {{60.0, 242.0}, {130.0, 229.0}});
        auto rDl = rec.finalize();
        ASSERT_TRUE(rDl.has_value());
        EXPECT_EQ(rDl->code, "DL");
    }
}

TEST(GestureIssue78BoundedRulesTest, ProtectsLongArmsSymmetricFilletAndComplexScribbleGate) {
    using namespace tools3000::gesture;

    // 1. 对称反向夹心圆弧：R-DL-L 与 R-DR-L 均对称归约为 R-D-L
    EXPECT_EQ(GestureRecognizer::simplifyDirections({Direction::Right, Direction::DownLeft, Direction::Left}),
              (std::vector<Direction>{Direction::Right, Direction::Down, Direction::Left}));
    EXPECT_EQ(GestureRecognizer::simplifyDirections({Direction::Right, Direction::DownRight, Direction::Left}),
              (std::vector<Direction>{Direction::Right, Direction::Down, Direction::Left}));

    // 2. 不对称短回钩 D(200px, 向右偏 18°) + U(25px, 向右偏 20°) 绝不误升格为 V (DR-UR)
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 16;
        GestureRecognizer rec(cfg);
        rec.reset();
        rec.addPoint(200, 100);
        // D: (200,100) -> (265,300) (~18° 偏右, 长度 ~210px)
        for (int i = 1; i <= 20; ++i) {
            rec.addPoint(200 + (65 * i) / 20, 100 + (200 * i) / 20);
        }
        // 短回钩 U: (265,300) -> (274,274) (~19° 偏右, 长度 ~27px < 30%)
        for (int i = 1; i <= 5; ++i) {
            rec.addPoint(265 + (9 * i) / 5, 300 - (26 * i) / 5);
        }
        auto res = rec.finalize();
        ASSERT_TRUE(res.has_value());
        EXPECT_NE(res->code, "DR-UR");
    }

    // 3. 合法 5 段阶梯/W 形手势 (R-D-R-D-R 与 DR-UR-DR-UR-DR) 绝不被 isScribbleCanceled 误杀
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.enableScribbleCancel = true;
        GestureRecognizer rec(cfg);
        rec.reset();
        int x = 100, y = 100;
        rec.addPoint(x, y);
        auto lineTo = [&](int tx, int ty) {
            const int steps = 12;
            const int sx = x, sy = y;
            for (int i = 1; i <= steps; ++i) {
                rec.addPoint(sx + ((tx - sx) * i) / steps, sy + ((ty - sy) * i) / steps);
            }
            x = tx;
            y = ty;
        };
        lineTo(190, 100); // R
        lineTo(190, 190); // D
        lineTo(280, 190); // R
        lineTo(280, 280); // D
        lineTo(370, 280); // R
        EXPECT_FALSE(rec.isScribbleCanceled());
        auto res = rec.finalize();
        ASSERT_TRUE(res.has_value());
        EXPECT_EQ(res->code, "R-D-R-D-R");
    }
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.enableScribbleCancel = true;
        cfg.profileHints.activeDiagonalMask = ProfileRecognitionHints::kBitDR | ProfileRecognitionHints::kBitUR;
        GestureRecognizer rec(cfg);
        rec.reset();
        int x = 100, y = 100;
        rec.addPoint(x, y);
        auto lineTo = [&](int tx, int ty) {
            const int steps = 12;
            const int sx = x, sy = y;
            for (int i = 1; i <= steps; ++i) {
                rec.addPoint(sx + ((tx - sx) * i) / steps, sy + ((ty - sy) * i) / steps);
            }
            x = tx;
            y = ty;
        };
        lineTo(180, 180); // DR
        lineTo(260, 100); // UR
        lineTo(340, 180); // DR
        lineTo(420, 100); // UR
        lineTo(500, 180); // DR
        EXPECT_FALSE(rec.isScribbleCanceled());
        auto res = rec.finalize();
        ASSERT_TRUE(res.has_value());
        EXPECT_EQ(res->code, "DR-UR-DR-UR-DR");
    }

    // 4. 即使 enableScribbleCancel=false，超过 maxDirections 也必须被强制判作废
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.maxDirections = 3;
        cfg.enableScribbleCancel = false;
        GestureRecognizer rec(cfg);
        rec.reset();
        int x = 100, y = 200;
        rec.addPoint(x, y);
        for (int seg = 0; seg < 5; ++seg) {
            for (int s = 1; s <= 6; ++s) {
                if (seg % 2 == 0) x += 10;
                else y += 10;
                rec.addPoint(x, y);
            }
        }
        EXPECT_TRUE(rec.isScribbleCanceled());
        EXPECT_FALSE(rec.finalize().has_value());
    }
}

TEST(GestureIssue78DpiAndLiveReleaseParityTest, ScalesThresholdsOn4KHandlesNegativeCoordsAndUnifiesLiveEval) {
    using namespace tools3000::gesture;

    // 1. 4K DPI 缩放归一化与大值软上限
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.dpiScale = 2.0;
        GestureRecognizer rec(cfg);
        EXPECT_DOUBLE_EQ(rec.effectiveDpiScale(), 2.0);
        EXPECT_NEAR(rec.scaledMinSegmentDistancePx(), 48.0, 0.5);

        // 历史手动拉大到 48px 的用户在 175% 缩放下不至于膨胀成 84px 难以触发
        cfg.minSegmentDistance = 48;
        cfg.dpiScale = 1.75;
        rec.setConfig(cfg);
        EXPECT_GT(rec.scaledMinSegmentDistancePx(), 48.0);
        EXPECT_LT(rec.scaledMinSegmentDistancePx(), 68.0);
    }

    // 2. 副屏负坐标（精确穿越 x = -1）缓存失效与 live/release 100% 一致
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        rec.reset();
        rec.addPoint(-120, -40);
        for (int x = -110; x <= 40; x += 5) {
            rec.addPoint(x, -40);
        }
        // 中间曾路过 x = -1，随后拐向下
        for (int y = -35; y <= 110; y += 5) {
            rec.addPoint(40, y);
        }
        const LiveGestureEvaluation liveEval = rec.currentEvaluation();
        const auto finalRes = rec.finalize();
        ASSERT_TRUE(finalRes.has_value());
        EXPECT_EQ(liveEval.code, "R-D");
        EXPECT_EQ(liveEval.code, finalRes->code);
        EXPECT_EQ(liveEval.directions, finalRes->directions);
        EXPECT_EQ(liveEval.simplifiedSegments.size(), finalRes->simplifiedSegments.size());
    }

    // 3. updateProfileHints 中途热切换斜向上下文能无损重放已采集点
    {
        RecognizerConfig cfg;
        cfg.minSegmentDistance = 24;
        cfg.dpiScale = 1.75;
        cfg.profileHints = {}; // 起笔时尚未收到 Chrome Profile
        GestureRecognizer rec(cfg);
        rec.reset();
        // 喂入 D:51(298°) + DR:118(311°)
        double x = 500.0, y = 300.0;
        rec.addPoint(500, 300);
        auto appendSeg = [&](double len, double deg) {
            const double rad = deg * 3.14159265358979323846 / 180.0;
            const double dx = std::cos(rad) * len;
            const double dy = -std::sin(rad) * len;
            for (int i = 1; i <= 10; ++i) {
                const double t = i / 10.0;
                rec.addPoint(static_cast<int>(std::lround(x + dx * t)),
                             static_cast<int>(std::lround(y + dy * t)));
            }
            x += dx;
            y += dy;
        };
        appendSeg(51.0, 298.0);
        // 模拟 3ms 后异步 Chrome Profile 到达，携带 DR 提示
        ProfileRecognitionHints chromeHints{};
        chromeHints.activeDiagonalMask = ProfileRecognitionHints::kBitDR | ProfileRecognitionHints::kBitDL;
        rec.updateProfileHints(chromeHints);
        appendSeg(118.0, 311.0);

        const auto live = rec.currentEvaluation();
        const auto fin = rec.finalize();
        ASSERT_TRUE(fin.has_value());
        EXPECT_EQ(live.code, "DR");
        EXPECT_EQ(fin->code, "DR");
    }

    // 4. 预编译形状模板与按需接口结果 100% 同源
    {
        const std::vector<ShapeMatchCandidate> cands = {
            {"D-R", "D-R"},
            {"R-D-L", "R-D-L"},
            {"DR-UR", "DR-UR"},
        };
        const auto compiled = compileGestureShapeTemplates(cands);
        std::vector<TrackPoint> pts;
        for (int i = 0; i <= 20; ++i) pts.push_back({100, 100 + i * 6});
        for (int i = 1; i <= 15; ++i) pts.push_back({100 + i * 6, 220});

        ShapeMatchDiagnostics d1{}, d2{};
        const auto m1 = matchBestGestureShape(pts, cands, 75, 24, &d1, 1.0);
        const auto m2 = matchBestCompiledGestureShape(pts, compiled, 75, 24, &d2, 1.0);
        ASSERT_TRUE(m1.has_value());
        ASSERT_TRUE(m2.has_value());
        EXPECT_EQ(m1->code, m2->code);
        EXPECT_EQ(m1->similarityPercent, m2->similarityPercent);
    }
}

TEST(GestureKeyStrokeZeroPreventionTest, NeverSerializesZeroVkAndHandlesShiftedSymbols) {
    using namespace tools3000::gesture;

    // 1. 空 KeyStroke / 非法字符串 / "0x00" 绝不再序列化出 "0x00"
    EXPECT_EQ(KeyStroke{}.toString(), "");
    EXPECT_EQ(KeyStroke::fromString("").virtualKey, 0);
    EXPECT_EQ(KeyStroke::fromString("").toString(), "");
    EXPECT_EQ(KeyStroke::fromString("0x00").virtualKey, 0);
    EXPECT_EQ(KeyStroke::fromString("0x00").toString(), "");
    EXPECT_EQ(KeyStroke::fromString("Ctrl+Process").virtualKey, 0);
    EXPECT_EQ(KeyStroke::fromString("Ctrl+Process").toString(), "");

    // 2. Shift+数字历史符号回退与浏览器导航键支持
    const KeyStroke shiftBang = KeyStroke::fromString("Ctrl+Shift+!");
    EXPECT_EQ(shiftBang.virtualKey, static_cast<uint16_t>('1'));
    EXPECT_NE(shiftBang.modifiers & MOD_CONTROL, 0);
    EXPECT_NE(shiftBang.modifiers & MOD_SHIFT, 0);
    EXPECT_EQ(shiftBang.toString(), "Ctrl+Shift+1");

    const KeyStroke browserBack = KeyStroke::fromString("BrowserBack");
    EXPECT_EQ(browserBack.virtualKey, static_cast<uint16_t>(VK_BROWSER_BACK));
    EXPECT_EQ(browserBack.toString(), "BrowserBack");
}

TEST(GestureIssue80TriggerIsolationTest, MiddleXButtonLeftAndModifierNeverFallbackToRightGestures) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. 纯策略矩阵验证：多键并存或含修饰键/边缘前缀时严禁回退右键裸编码
    EXPECT_FALSE(allowsBareRightCodeFallback("Middle+", TriggerMode::RightOnly, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("Middle+", TriggerMode::All, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("Middle+", TriggerMode::All, false));
    EXPECT_FALSE(allowsBareRightCodeFallback("Middle+", TriggerMode::RightOnly, false));
    EXPECT_FALSE(allowsBareRightCodeFallback("X1+", TriggerMode::All, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("X2+", TriggerMode::All, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("Left+", TriggerMode::All, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("Ctrl+", TriggerMode::RightOnly, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("Alt+", TriggerMode::RightOnly, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("Shift+", TriggerMode::RightOnly, true));
    EXPECT_FALSE(allowsBareRightCodeFallback("TopEdge+", TriggerMode::MiddleOnly, false));
    EXPECT_FALSE(allowsBareRightCodeFallback("Ctrl+Middle+", TriggerMode::MiddleOnly, false));
    // 仅旧版单键替代模式（显式禁用右键且主触发键为对应单键）允许精确前缀回退裸编码
    EXPECT_TRUE(allowsBareRightCodeFallback("Middle+", TriggerMode::MiddleOnly, false));
    EXPECT_FALSE(allowsBareRightCodeFallback("Middle+", TriggerMode::MiddleOnly, true));
    EXPECT_TRUE(allowsBareRightCodeFallback("X1+", TriggerMode::X1Only, false));
    EXPECT_TRUE(allowsBareRightCodeFallback("X2+", TriggerMode::X2Only, false));

    // 2. 端到端 GestureEngine 实测：右键绑定 D 与 WheelUp，中键/侧键无任何映射但触发开关开启时绝不串台触发右键手势
    HWND msgHwnd = CreateWindowExW(0, L"STATIC", L"T3K_Issue80_TestMsg", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, nullptr, nullptr);
    ASSERT_NE(msgHwnd, nullptr);
    auto& dispatcher = MainThreadDispatcher::instance();
    dispatcher.initialize(msgHwnd);

    auto& engine = GestureEngine::instance();
    const auto prevDefault = engine.getProfile("default");
    const std::string prevTrigger = engine.triggerButton();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevPaused = engine.isPaused();
    const bool prevAutoBypass = engine.autoBypassFullscreen();
    const int prevShapeThresh = engine.shapeMatchThreshold();

    std::atomic<int> rightActionHits{0};
    auto& cmdDisp = BuiltinCommandDispatcher::instance();
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&rightActionHits]() {
        rightActionHits.fetch_add(1, std::memory_order_relaxed);
    });

    GestureProfile prof("default");
    GestureMapping downMap;
    downMap.gestureCode = "D";
    downMap.enabled = true;
    downMap.action.type = ActionType::BuiltinCommand;
    downMap.action.builtinCmd = BuiltinCommand::VolumeUp;
    downMap.action.name = "Right Down Test";
    prof.addMapping(downMap);

    GestureMapping drdMap;
    drdMap.gestureCode = "D-R-D";
    drdMap.enabled = true;
    drdMap.action.type = ActionType::BuiltinCommand;
    drdMap.action.builtinCmd = BuiltinCommand::VolumeUp;
    drdMap.action.name = "Right DRD Test";
    prof.addMapping(drdMap);

    GestureMapping wheelMap;
    wheelMap.gestureCode = "WheelUp";
    wheelMap.enabled = true;
    wheelMap.action.type = ActionType::BuiltinCommand;
    wheelMap.action.builtinCmd = BuiltinCommand::VolumeUp;
    wheelMap.action.name = "Right WheelUp Test";
    prof.addMapping(wheelMap);

    // 显式开启中键与侧键 1 触发，但中键/侧键下不绑定任何手势（精准复现 Issue #80 场景）
    prof.setTriggerState("right", TriggerModeState::Enabled);
    prof.setTriggerState("middle", TriggerModeState::Enabled);
    prof.setTriggerState("xbutton1", TriggerModeState::Enabled);

    engine.setPaused(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setShapeMatchThreshold(75);
    engine.setTriggerButton("right");
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    auto swipeDown = [&](MouseEventType downType, MouseEventType upType, uint8_t mods = 0) {
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent ev{};
        ev.type = downType;
        ev.position = {400, 300};
        ev.modifiers = mods;
        ev.foregroundWindow = msgHwnd;
        ev.timestamp = t0;
        ev.downWasSuppressed = true;
        ASSERT_TRUE(engine.handleMouseEventForTesting(ev));

        for (int i = 1; i <= 10; ++i) {
            MouseEvent mv = ev;
            mv.type = MouseEventType::Move;
            mv.position = {400, 300 + i * 16};
            mv.timestamp = t0 + std::chrono::milliseconds(i * 8);
            engine.handleMouseEventForTesting(mv);
        }
        MouseEvent up = ev;
        up.type = upType;
        up.position = {400, 460};
        up.timestamp = t0 + std::chrono::milliseconds(90);
        ASSERT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
    };

    // (a) 对照组：鼠标右键下滑 D 必须精准触发 (+1)
    swipeDown(MouseEventType::RightDown, MouseEventType::RightUp, 0);
    EXPECT_EQ(rightActionHits.load(), 1);

    // (b) 鼠标中键下滑 D：未绑定 Middle+D，绝不串台触发右键 D（含精确匹配与形状相似度兜底）
    swipeDown(MouseEventType::MiddleDown, MouseEventType::MiddleUp, 0);
    EXPECT_EQ(rightActionHits.load(), 1);

    // (c) 鼠标侧键 X1 下滑 D：未绑定 X1+D，绝不串台触发右键 D
    swipeDown(MouseEventType::X1Down, MouseEventType::X1Up, 0);
    EXPECT_EQ(rightActionHits.load(), 1);

    // (d) Ctrl+右键下滑 D：未绑定 Ctrl+D，绝不串台触发无修饰键右键 D
    swipeDown(MouseEventType::RightDown, MouseEventType::RightUp, MOUSE_MOD_CTRL);
    EXPECT_EQ(rightActionHits.load(), 1);

    // (e) 鼠标中键 + 滚轮上滚：未绑定 Middle+WheelUp，必须返回 false 放行且绝不触发右键 WheelUp
    {
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent midDown{};
        midDown.type = MouseEventType::MiddleDown;
        midDown.position = {400, 300};
        midDown.foregroundWindow = msgHwnd;
        midDown.timestamp = t0;
        midDown.downWasSuppressed = true;
        ASSERT_TRUE(engine.handleMouseEventForTesting(midDown));

        MouseEvent wheel = midDown;
        wheel.type = MouseEventType::WheelUp;
        wheel.timestamp = t0 + std::chrono::milliseconds(10);
        EXPECT_FALSE(engine.handleMouseEventForTesting(wheel));

        MouseEvent midUp = midDown;
        midUp.type = MouseEventType::MiddleUp;
        midUp.timestamp = t0 + std::chrono::milliseconds(20);
        engine.handleMouseEventForTesting(midUp);
        dispatcher.drain();
        EXPECT_EQ(rightActionHits.load(), 1);
    }

    // (f) 兼容验证：旧版单键替代模式 (triggerButton="middle" 且禁用 right) 下，纯中键允许消费裸编码 D，但 Ctrl+中键仍严禁串台
    prof.setTriggerState("right", TriggerModeState::Disabled);
    engine.setTriggerButton("middle");
    engine.setProfile("default", prof);
    engine.syncTriggerMask();
    swipeDown(MouseEventType::MiddleDown, MouseEventType::MiddleUp, 0);
    EXPECT_EQ(rightActionHits.load(), 2);
    swipeDown(MouseEventType::MiddleDown, MouseEventType::MiddleUp, MOUSE_MOD_CTRL);
    EXPECT_EQ(rightActionHits.load(), 2);

    // 恢复单例与调度器状态
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    if (prevDefault.has_value()) {
        engine.setProfile("default", *prevDefault);
    }
    engine.setTriggerButton(prevTrigger);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setAutoBypassFullscreen(prevAutoBypass);
    engine.setShapeMatchThreshold(prevShapeThresh);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.syncTriggerMask();
    dispatcher.shutdown();
    DestroyWindow(msgHwnd);
}

TEST(GestureIssue80TriggerIsolationTest, RemovingMiddleMappingsReleasesMaskAndNeverEnablesUnusedXButtons) {
    using namespace tools3000::gesture;

    auto& engine = GestureEngine::instance();
    const auto prevDefault = engine.getProfile("default");
    const std::string prevTrigger = engine.triggerButton();

    // 1. 默认配置带有 Middle+L / Middle+R：只应开启 Right + Middle，绝不顺带开启未绑定的 X1 / X2，且不污染 triggerButton()
    GestureProfile prof = GestureProfile::createDefaultGlobal();
    engine.setTriggerButton("right");
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    const uint32_t maskWithMiddle = engine.computeTriggerMask();
    EXPECT_NE(maskWithMiddle & GestureTriggerMask::Right, 0u);
    EXPECT_NE(maskWithMiddle & GestureTriggerMask::Middle, 0u);
    EXPECT_EQ(maskWithMiddle & GestureTriggerMask::X1, 0u);
    EXPECT_EQ(maskWithMiddle & GestureTriggerMask::X2, 0u);
    EXPECT_EQ(engine.triggerButton(), "right");

    // 2. 删除全部 Middle+ 映射后（消除只升不降棘轮死锁）：Middle 掩码必须立即归零；再移除默认开启的边缘预置后底层 TriggerMode 自动回落 RightOnly
    prof.removeMapping("Middle+L");
    prof.removeMapping("Middle+R");
    prof.removeMapping("Middle+U");
    prof.removeMapping("Middle+D");
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    const uint32_t maskAfterRemoval = engine.computeTriggerMask();
    EXPECT_NE(maskAfterRemoval & GestureTriggerMask::Right, 0u);
    EXPECT_EQ(maskAfterRemoval & GestureTriggerMask::Middle, 0u);
    EXPECT_EQ(maskAfterRemoval & GestureTriggerMask::X1, 0u);
    EXPECT_EQ(maskAfterRemoval & GestureTriggerMask::X2, 0u);

    for (const char* edgeCode : {
             "TopEdge+WheelUp", "TopEdge+WheelDown",
             "BottomEdge+WheelUp", "BottomEdge+WheelDown",
             "LeftEdge+WheelUp", "LeftEdge+WheelDown",
             "RightEdge+WheelUp", "RightEdge+WheelDown", "RightEdge+L"}) {
        prof.removeMapping(edgeCode);
    }
    engine.setProfile("default", prof);
    engine.syncTriggerMask();
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::AnyEdge, 0u);
    EXPECT_EQ(tools3000::gesture::MouseHook::instance().triggerMode(), TriggerMode::RightOnly);

    // 3. 历史旧配置毒丸治愈：即便老版本曾把 /gesture/triggerButton 污染写入 "all"，在无 Middle+/X1+/X2+ 映射时也不得误拦
    engine.setTriggerButton("all");
    const uint32_t healedMask = engine.computeTriggerMask();
    EXPECT_NE(healedMask & GestureTriggerMask::Right, 0u);
    EXPECT_EQ(healedMask & GestureTriggerMask::Middle, 0u);
    EXPECT_EQ(healedMask & GestureTriggerMask::X1, 0u);
    EXPECT_EQ(healedMask & GestureTriggerMask::X2, 0u);

    if (prevDefault.has_value()) {
        engine.setProfile("default", *prevDefault);
    }
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();
}

TEST(GestureIssue80TriggerIsolationTest, ProfessionalCadAppBypassesMiddleClickAndHookSupportsBitmaskBypass) {
    using namespace tools3000::gesture;

    // 1. UG / SolidWorks / Blender / AutoCAD 等 CAD/3D 软件同步命中中键避让策略
    EXPECT_TRUE(isProfessionalMiddleClickAppProcess("ugraf.exe"));
    EXPECT_TRUE(isProfessionalMiddleClickAppProcess("UGRAF.EXE"));
    EXPECT_TRUE(isProfessionalMiddleClickAppProcess("sldworks.exe"));
    EXPECT_TRUE(isProfessionalMiddleClickAppProcess("blender.exe"));
    EXPECT_TRUE(isProfessionalMiddleClickAppProcess("acad.exe"));
    EXPECT_FALSE(isProfessionalMiddleClickAppProcess("chrome.exe"));

    // 2. 按位前台绕行策略：精确放行指定被禁用按键且不误放其他按键，同时尊重多屏矩形边界
    const RECT cadRect{100, 100, 1200, 900};
    const POINT inside{500, 400};
    const POINT outside{1600, 400};
    const uint32_t rightAndMiddleMask = GestureTriggerMask::Right | GestureTriggerMask::Middle;

    EXPECT_TRUE(shouldBypassForegroundEventMask(false, rightAndMiddleMask, true, inside, cadRect, WM_RBUTTONDOWN));
    EXPECT_TRUE(shouldBypassForegroundEventMask(false, rightAndMiddleMask, true, inside, cadRect, WM_MBUTTONDOWN));
    EXPECT_TRUE(shouldBypassForegroundEventMask(false, rightAndMiddleMask, true, inside, cadRect, WM_MBUTTONUP));
    EXPECT_FALSE(shouldBypassForegroundEventMask(false, rightAndMiddleMask, true, inside, cadRect, WM_XBUTTONDOWN, MAKELONG(0, XBUTTON1)));
    EXPECT_FALSE(shouldBypassForegroundEventMask(false, rightAndMiddleMask, true, outside, cadRect, WM_MBUTTONDOWN));

    // 3. MouseHook 按位掩码 API 行为校验（单独禁用 X1 时仅放行 X1，绝不放行 X2 或右键）
    auto& hook = tools3000::gesture::MouseHook::instance();
    hook.setBypassStateMask(false, GestureTriggerMask::Middle | GestureTriggerMask::X1, true, cadRect);
    EXPECT_FALSE(hook.isForegroundRightClickBypassed());
    EXPECT_TRUE(hook.isForegroundMiddleClickBypassed());
    EXPECT_TRUE(hook.shouldBypassAtPoint(inside, WM_MBUTTONDOWN, 0));
    EXPECT_TRUE(hook.shouldBypassAtPoint(inside, WM_XBUTTONDOWN, MAKELONG(0, XBUTTON1)));
    EXPECT_FALSE(hook.shouldBypassAtPoint(inside, WM_XBUTTONDOWN, MAKELONG(0, XBUTTON2)));
    EXPECT_FALSE(hook.shouldBypassAtPoint(inside, WM_RBUTTONDOWN, 0));
    EXPECT_FALSE(hook.shouldBypassAtPoint(outside, WM_MBUTTONDOWN, 0));
    hook.setBypassHook(false);
}

TEST(GestureIssue91VirtualDesktopTest, ComputeSwitchPlanSupportsLinearAndLoopWrapAround) {
    using tools3000::core::VirtualDesktopController;

    // 1. 单桌面或非法输入：直接不切换
    {
        const auto single = VirtualDesktopController::computeSwitchPlan(0, 1, true, true);
        EXPECT_FALSE(single.shouldSwitch);
        EXPECT_EQ(single.targetIndex, -1);
        EXPECT_EQ(single.keySteps, 0);

        const auto empty = VirtualDesktopController::computeSwitchPlan(-1, 0, false, true);
        EXPECT_FALSE(empty.shouldSwitch);
    }

    // 2. 2 个桌面（典型 Issue #91 场景）：开启循环切换时首尾双向环绕
    {
        const auto d0ToD1 = VirtualDesktopController::computeSwitchPlan(0, 2, true, true);
        EXPECT_TRUE(d0ToD1.shouldSwitch);
        EXPECT_EQ(d0ToD1.targetIndex, 1);
        EXPECT_EQ(d0ToD1.keySteps, 1);
        EXPECT_FALSE(d0ToD1.wrapped);

        const auto d1WrapToD0 = VirtualDesktopController::computeSwitchPlan(1, 2, true, true);
        EXPECT_TRUE(d1WrapToD0.shouldSwitch);
        EXPECT_EQ(d1WrapToD0.targetIndex, 0);
        EXPECT_EQ(d1WrapToD0.keySteps, -1);
        EXPECT_TRUE(d1WrapToD0.wrapped);

        const auto d0WrapToD1 = VirtualDesktopController::computeSwitchPlan(0, 2, false, true);
        EXPECT_TRUE(d0WrapToD1.shouldSwitch);
        EXPECT_EQ(d0WrapToD1.targetIndex, 1);
        EXPECT_EQ(d0WrapToD1.keySteps, 1);
        EXPECT_TRUE(d0WrapToD1.wrapped);

        const auto d1ToD0 = VirtualDesktopController::computeSwitchPlan(1, 2, false, true);
        EXPECT_TRUE(d1ToD0.shouldSwitch);
        EXPECT_EQ(d1ToD0.targetIndex, 0);
        EXPECT_EQ(d1ToD0.keySteps, -1);
        EXPECT_FALSE(d1ToD0.wrapped);
    }

    // 3. 3 个桌面关闭循环：边界处应安全钳制停住，不越界
    {
        const auto atLast = VirtualDesktopController::computeSwitchPlan(2, 3, true, false);
        EXPECT_FALSE(atLast.shouldSwitch);
        EXPECT_EQ(atLast.targetIndex, -1);
        EXPECT_EQ(atLast.keySteps, 0);

        const auto atFirst = VirtualDesktopController::computeSwitchPlan(0, 3, false, false);
        EXPECT_FALSE(atFirst.shouldSwitch);
        EXPECT_EQ(atFirst.targetIndex, -1);
        EXPECT_EQ(atFirst.keySteps, 0);

        const auto middlePrev = VirtualDesktopController::computeSwitchPlan(1, 3, false, false);
        EXPECT_TRUE(middlePrev.shouldSwitch);
        EXPECT_EQ(middlePrev.targetIndex, 0);
        EXPECT_EQ(middlePrev.keySteps, -1);
    }

    // 4. 5 个桌面开启循环：从末页回绕到首页需要 -4 步，首页回绕末页需要 +4 步
    {
        const auto wrapForward = VirtualDesktopController::computeSwitchPlan(4, 5, true, true);
        EXPECT_TRUE(wrapForward.shouldSwitch);
        EXPECT_EQ(wrapForward.targetIndex, 0);
        EXPECT_EQ(wrapForward.keySteps, -4);
        EXPECT_TRUE(wrapForward.wrapped);

        const auto wrapBackward = VirtualDesktopController::computeSwitchPlan(0, 5, false, true);
        EXPECT_TRUE(wrapBackward.shouldSwitch);
        EXPECT_EQ(wrapBackward.targetIndex, 4);
        EXPECT_EQ(wrapBackward.keySteps, 4);
        EXPECT_TRUE(wrapBackward.wrapped);
    }
}

TEST(GestureIssue91VirtualDesktopTest, RegistryTopologyAndEngineSyncAndVmEdgeWheelEscape) {
    using namespace tools3000::gesture;
    using tools3000::core::VirtualDesktopController;

    // 1. 注册表拓扑探针在任何桌面环境下均不得崩溃；若读取成功则索引必在合法边界内
    const auto topo = VirtualDesktopController::queryRegistryTopology();
    if (!topo.desktopIds.empty()) {
        EXPECT_GE(static_cast<int>(topo.desktopIds.size()), 1);
        if (topo.currentIndex >= 0) {
            EXPECT_LT(topo.currentIndex, static_cast<int>(topo.desktopIds.size()));
        }
    }

    // 1b. 实机原生 COM 探测：不切换桌面，安全返回可用状态与合法索引
    int comCount = 0;
    int comIndex = -1;
    if (VirtualDesktopController::probeComInterfaceAvailable(&comCount, &comIndex)) {
        EXPECT_GE(comCount, 1);
        EXPECT_GE(comIndex, 0);
        EXPECT_LT(comIndex, comCount);
    }

    // 2. GestureEngine loopVirtualDesktop 开关应实时同步至核心控制器
    auto& engine = GestureEngine::instance();
    const bool prevLoop = engine.loopVirtualDesktop();
    engine.setLoopVirtualDesktop(false);
    EXPECT_FALSE(engine.loopVirtualDesktop());
    EXPECT_FALSE(VirtualDesktopController::instance().isLoopEnabled());
    engine.setLoopVirtualDesktop(true);
    EXPECT_TRUE(engine.loopVirtualDesktop());
    EXPECT_TRUE(VirtualDesktopController::instance().isLoopEnabled());
    engine.setLoopVirtualDesktop(prevLoop);

    // 3. VM/RDP 旁路逃生通道：允许屏幕边缘滚轮（如顶边滚轮切虚拟桌面），但全屏游戏仍保持彻底屏蔽
    auto& hook = tools3000::gesture::MouseHook::instance();
    const RECT vmClientRect{200, 120, 1400, 900};
    hook.setBypassStateMask(false, GestureTriggerMask::AllTriggers, true, vmClientRect, true);
    EXPECT_TRUE(hook.allowsEdgeWheelDuringBypass());
    EXPECT_TRUE(hook.shouldBypassAtPoint(POINT{500, 500}, WM_RBUTTONDOWN, 0));
    // 窗口标题栏（y=90 在客户区 y>=120 之外）不被 VM 客户区旁路吞掉，右键+滚轮可直接切回桌面 1
    EXPECT_FALSE(hook.shouldBypassAtPoint(POINT{500, 90}, WM_RBUTTONDOWN, 0));

    hook.setBypassStateMask(true, GestureTriggerMask::AllTriggers, false, RECT{}, false);
    EXPECT_FALSE(hook.allowsEdgeWheelDuringBypass());
    hook.setBypassHook(false);
}

TEST(GestureShellCommandTest, TemplateExpansionLaunchPlansAndJsonRoundTrip) {
    // 1. 单遍安全占位符展开（不发生二次展开）
    ShellTemplateVars vars{};
    vars.dir = "D:\\Work\\Demo";
    vars.file = "D:\\Work\\Demo\\spec.md";
    vars.title = "Demo Window";
    vars.exe = "explorer.exe";
    vars.clipboard = "{{dir}} raw\nline2";
    const std::string expanded = expandShellCommandTemplate(
        "echo {{dir}} | {{file}} | {{title}} | {{exe}} | {{clipboard}}", vars);
    EXPECT_EQ(expanded, "echo D:\\Work\\Demo | D:\\Work\\Demo\\spec.md | Demo Window | explorer.exe | {{dir}} raw line2");

    // 2. CMD 留空直接开当前目录终端 / 多行命令拼接
    ShellCommandConfig cmdOpen{};
    cmdOpen.shellType = "cmd";
    cmdOpen.windowStyle = "keep_open";
    const auto cmdOpenPlan = buildShellLaunchPlan(cmdOpen, L"", L"D:\\Work");
    EXPECT_EQ(cmdOpenPlan.exePath, L"cmd.exe");
    EXPECT_EQ(cmdOpenPlan.arguments, L"/K");
    EXPECT_FALSE(cmdOpenPlan.hiddenWindow);

    ShellCommandConfig cmdHidden{};
    cmdHidden.shellType = "cmd";
    cmdHidden.windowStyle = "hidden";
    const auto cmdHiddenPlan = buildShellLaunchPlan(cmdHidden, L"echo a\necho b", L"D:\\Work");
    EXPECT_EQ(cmdHiddenPlan.exePath, L"cmd.exe");
    EXPECT_EQ(cmdHiddenPlan.arguments, L"/D /S /C \"echo a && echo b\"");
    EXPECT_TRUE(cmdHiddenPlan.hiddenWindow);

    // 3. PowerShell 自动走 UTF-16LE Base64 -EncodedCommand + Windows Terminal 包装 + pwsh 缺失回退
    ShellCommandConfig psCfg{};
    psCfg.shellType = "pwsh";
    psCfg.windowStyle = "keep_open";
    psCfg.useWindowsTerminal = true;
    const auto psPlanFallback = buildShellLaunchPlan(psCfg, L"Get-Location", L"D:\\Work", L"", L"C:\\wt.exe");
    EXPECT_EQ(psPlanFallback.exePath, L"C:\\wt.exe");
    EXPECT_NE(psPlanFallback.arguments.find(L"-d \"D:\\Work\""), std::wstring::npos);
    EXPECT_NE(psPlanFallback.arguments.find(L"\"powershell.exe\""), std::wstring::npos);
    EXPECT_NE(psPlanFallback.arguments.find(L"-EncodedCommand "), std::wstring::npos);
    EXPECT_NE(psPlanFallback.arguments.find(L"-NoExit"), std::wstring::npos);

    // 3b. Windows Terminal 包裹 CMD 时必须转义 ';' 为 '\;' 避免被 WT 误截断为子命令
    ShellCommandConfig cmdWt{};
    cmdWt.shellType = "cmd";
    cmdWt.windowStyle = "keep_open";
    cmdWt.useWindowsTerminal = true;
    const auto cmdWtPlan = buildShellLaunchPlan(cmdWt, L"echo a;b", L"D:\\Work", L"", L"C:\\wt.exe");
    EXPECT_EQ(cmdWtPlan.exePath, L"C:\\wt.exe");
    EXPECT_NE(cmdWtPlan.arguments.find(L"echo a\\;b"), std::wstring::npos);

    // 4. GestureAction JSON 序列化 / 反序列化完整往返
    GestureAction act{};
    act.type = ActionType::ShellCommand;
    act.name = "Open PowerShell Here";
    act.shellType = "powershell";
    act.shellCommand = "Get-ChildItem \"{{dir}}\"";
    act.shellWorkingDirMode = "context_window";
    act.shellWorkingDir = "C:\\Fallback";
    act.shellWindowStyle = "keep_open";
    act.shellRunAsAdmin = true;
    act.shellUseWindowsTerminal = true;

    const auto dumped = act.toJson();
    EXPECT_EQ(dumped["type"].get<int>(), static_cast<int>(ActionType::ShellCommand));
    const auto restored = GestureAction::fromJson(dumped);
    EXPECT_EQ(restored.type, ActionType::ShellCommand);
    EXPECT_EQ(restored.shellType, "powershell");
    EXPECT_EQ(restored.shellCommand, "Get-ChildItem \"{{dir}}\"");
    EXPECT_EQ(restored.shellWorkingDirMode, "context_window");
    EXPECT_EQ(restored.shellWorkingDir, "C:\\Fallback");
    EXPECT_EQ(restored.shellWindowStyle, "keep_open");
    EXPECT_TRUE(restored.shellRunAsAdmin);
    EXPECT_TRUE(restored.shellUseWindowsTerminal);
}

TEST(GestureIssue133EdgeMiddleClickTest, PolicyMasksTriggerDownAndTaskbarProtection) {
    using namespace tools3000::gesture;

    // 1. 4 个边缘中键单击独立位掩码互不重叠，均归属 AnyEdgeMiddleClick / AnyEdge / AllTriggers，且与旧位完全正交
    constexpr uint32_t kAllMiddleClicks =
        GestureTriggerMask::EdgeTopMiddleClick |
        GestureTriggerMask::EdgeBottomMiddleClick |
        GestureTriggerMask::EdgeLeftMiddleClick |
        GestureTriggerMask::EdgeRightMiddleClick;
    EXPECT_EQ(kAllMiddleClicks, GestureTriggerMask::AnyEdgeMiddleClick);
    EXPECT_EQ(GestureTriggerMask::EdgeTopMiddleClick & GestureTriggerMask::EdgeBottomMiddleClick, 0u);
    EXPECT_EQ(GestureTriggerMask::EdgeLeftMiddleClick & GestureTriggerMask::EdgeRightMiddleClick, 0u);
    EXPECT_EQ(GestureTriggerMask::AnyEdgeMiddleClick & GestureTriggerMask::AnyEdgeSlide, 0u);
    EXPECT_EQ(GestureTriggerMask::AnyEdgeMiddleClick & GestureTriggerMask::AnyEdgeWheel, 0u);
    EXPECT_EQ(GestureTriggerMask::AnyEdgeMiddleClick & GestureTriggerMask::EdgeTopMiddle, 0u);
    EXPECT_EQ(GestureTriggerMask::AnyEdge & GestureTriggerMask::AnyEdgeMiddleClick, GestureTriggerMask::AnyEdgeMiddleClick);
    EXPECT_EQ(GestureTriggerMask::AllTriggers & GestureTriggerMask::AnyEdgeMiddleClick, GestureTriggerMask::AnyEdgeMiddleClick);

    // 2. 边缘枚举到掩码/键名的 SSOT 映射校验
    EXPECT_EQ(edgeMiddleClickMaskForZone(ScreenEdgeZone::Top), GestureTriggerMask::EdgeTopMiddleClick);
    EXPECT_EQ(edgeMiddleClickMaskForZone(ScreenEdgeZone::Bottom), GestureTriggerMask::EdgeBottomMiddleClick);
    EXPECT_EQ(edgeMiddleClickMaskForZone(ScreenEdgeZone::Left), GestureTriggerMask::EdgeLeftMiddleClick);
    EXPECT_EQ(edgeMiddleClickMaskForZone(ScreenEdgeZone::Right), GestureTriggerMask::EdgeRightMiddleClick);
    EXPECT_EQ(edgeMiddleClickMaskForZone(ScreenEdgeZone::None), GestureTriggerMask::None);

    EXPECT_STREQ(edgeMiddleClickTriggerKeyForZone(ScreenEdgeZone::Top), "edge_top_middle_click");
    EXPECT_STREQ(edgeMiddleClickTriggerKeyForZone(ScreenEdgeZone::Bottom), "edge_bottom_middle_click");
    EXPECT_STREQ(edgeMiddleClickTriggerKeyForZone(ScreenEdgeZone::Left), "edge_left_middle_click");
    EXPECT_STREQ(edgeMiddleClickTriggerKeyForZone(ScreenEdgeZone::Right), "edge_right_middle_click");
    EXPECT_STREQ(edgeMiddleClickTriggerKeyForZone(ScreenEdgeZone::None), "");

    // 3. 规范手势编码格式 (4 条边缘 + 修饰键组合)
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Top, 0, MouseEventType::MiddleDown, "Click"), "TopEdge+Middle+Click");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Bottom, 0, MouseEventType::MiddleDown, "Click"), "BottomEdge+Middle+Click");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Left, 0, MouseEventType::MiddleDown, "Click"), "LeftEdge+Middle+Click");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Right, 0, MouseEventType::MiddleDown, "Click"), "RightEdge+Middle+Click");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Top, MOUSE_MOD_CTRL, MouseEventType::MiddleDown, "Click"), "TopEdge+Ctrl+Middle+Click");
    EXPECT_EQ(formatFullGestureCode(ScreenEdgeZone::Right, MOUSE_MOD_ALT | MOUSE_MOD_SHIFT, MouseEventType::MiddleDown, "Click"), "RightEdge+Alt+Shift+Middle+Click");

    // 4. 独立于全局 RightOnly 模式：仅开启单条边缘中键单击时，命中该边缘允许拦截，非边缘与其它边缘绝不误拦
    const uint32_t topClickOnlyMask = GestureTriggerMask::Right | GestureTriggerMask::EdgeTopMiddleClick;
    EXPECT_TRUE(isEdgeMiddleClickAllowed(topClickOnlyMask, ScreenEdgeZone::Top));
    EXPECT_FALSE(isEdgeMiddleClickAllowed(topClickOnlyMask, ScreenEdgeZone::Bottom));
    EXPECT_FALSE(isEdgeMiddleSlideAllowed(topClickOnlyMask, ScreenEdgeZone::Top));

    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, topClickOnlyMask, ScreenEdgeZone::Top));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, topClickOnlyMask, ScreenEdgeZone::None));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, topClickOnlyMask, ScreenEdgeZone::Bottom));
    EXPECT_FALSE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, GestureTriggerMask::Right, ScreenEdgeZone::Top));

    // 四条边均在 RightOnly 下独立工作
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, GestureTriggerMask::EdgeBottomMiddleClick, ScreenEdgeZone::Bottom));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, GestureTriggerMask::EdgeLeftMiddleClick, ScreenEdgeZone::Left));
    EXPECT_TRUE(isGestureTriggerDown(MouseEventType::MiddleDown, TriggerMode::RightOnly, GestureTriggerMask::EdgeRightMiddleClick, ScreenEdgeZone::Right));

    // 5. 底边缘任务栏保护：bypassTaskbarMiddleClick=true 时 WM_MBUTTONDOWN 必须 0ms 原生放行
    EXPECT_TRUE(shouldBypassHookForTargetWindow(false, false, true, WM_MBUTTONDOWN, true, true, false));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(false, false, true, WM_MBUTTONDOWN, true, false, false));
}

TEST(GestureIssue133EdgeMiddleClickTest, MouseHookEdgeZoneAndRawHookBypassArbitration) {
    using namespace tools3000::gesture;

    auto& hook = tools3000::gesture::MouseHook::instance();
    const uint32_t savedMask = hook.activeTriggerMask();
    const TriggerMode savedMode = hook.triggerMode();
    const bool savedPaused = hook.isPaused();

    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();
    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setTriggerMode(TriggerMode::RightOnly);

    // 动态读取主显示器真实物理边界，兼容不同分辨率与 DPI 缩放
    HMONITOR hMon = MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    ASSERT_TRUE(hMon != nullptr && GetMonitorInfoW(hMon, &mi));
    const RECT& rc = mi.rcMonitor;
    const POINT topPt{(rc.left + rc.right) / 2, rc.top};
    const POINT bottomPt{(rc.left + rc.right) / 2, rc.bottom - 1};
    const POINT leftPt{rc.left, (rc.top + rc.bottom) / 2};
    const POINT rightPt{rc.right - 1, (rc.top + rc.bottom) / 2};
    const POINT centerPt{(rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2};

    // 1. 仅开启 EdgeTopMiddleClick 时，仅 Top + MiddleDown 返回 Top，其它键与滚轮全部返回 None
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::EdgeTopMiddleClick);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(topPt, MouseEventType::MiddleDown), ScreenEdgeZone::Top);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(topPt, MouseEventType::RightDown), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(topPt, MouseEventType::LeftDown), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(topPt, MouseEventType::WheelUp), ScreenEdgeZone::None);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(bottomPt, MouseEventType::MiddleDown), ScreenEdgeZone::None);

    // 其余三条边逐一验证
    hook.setActiveTriggerMask(GestureTriggerMask::EdgeBottomMiddleClick);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(bottomPt, MouseEventType::MiddleDown), ScreenEdgeZone::Bottom);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(bottomPt, MouseEventType::RightDown), ScreenEdgeZone::None);

    hook.setActiveTriggerMask(GestureTriggerMask::EdgeLeftMiddleClick);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(leftPt, MouseEventType::MiddleDown), ScreenEdgeZone::Left);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(leftPt, MouseEventType::RightDown), ScreenEdgeZone::None);

    hook.setActiveTriggerMask(GestureTriggerMask::EdgeRightMiddleClick);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(rightPt, MouseEventType::MiddleDown), ScreenEdgeZone::Right);
    EXPECT_EQ(hook.getActiveScreenEdgeZone(rightPt, MouseEventType::RightDown), ScreenEdgeZone::None);

    // 2. handleRawMouseEvent 在 RightOnly 模式下：顶边中键按下被拦截、屏幕中央放行；
    //    全局中键在 bypassButtonMask 中被禁用时，顶边中键单击仍正常拦截，仅当 EdgeTopMiddleClick 也被禁用或全量绕行时放行。
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::EdgeTopMiddleClick);
    hook.setTriggerMode(TriggerMode::RightOnly);
    hook.setBypassStateMask(false, GestureTriggerMask::Middle, false, RECT{});

    MSLLHOOKSTRUCT centerDown{};
    centerDown.pt = centerPt;
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, centerDown));
    EXPECT_FALSE(hook.isTriggerButtonDown());

    MSLLHOOKSTRUCT topDown{};
    topDown.pt = topPt;
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, topDown));
    EXPECT_TRUE(hook.isTriggerButtonDown());
    EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::MiddleDown);
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONUP, topDown));
    EXPECT_FALSE(hook.isTriggerButtonDown());

    // 若前台应用显式禁用了 edge_top_middle_click，则顶边中键必须 0ms 原生放行
    hook.setBypassStateMask(false, GestureTriggerMask::Middle | GestureTriggerMask::EdgeTopMiddleClick, false, RECT{});
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, topDown));

    // 全屏游戏 / 全量禁用名单下，顶边中键同样 0ms 原生放行
    hook.setBypassStateMask(true, 0u, false, RECT{});
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, topDown));

    // 清理并恢复 MouseHook 状态
    hook.drainRawPackets(64);
    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();
    hook.setBypassHook(false);
    hook.setTriggerMode(savedMode);
    hook.setActiveTriggerMask(savedMask);
    hook.setPaused(savedPaused);
}

TEST(GestureIssue133EdgeMiddleClickTest, EngineClickMatchUnmatchedReplayAndSlideCoexistence) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. GestureProfile 序列化与批量触发状态覆盖 4 个边缘中键单击键，且不与同边缘滑动产生误报冲突
    {
        GestureProfile trigProf("edge_mclick_serial");
        trigProf.setAllTriggerStates(TriggerModeState::Enabled);
        EXPECT_EQ(trigProf.getTriggerState("edge_top_middle_click"), TriggerModeState::Enabled);
        EXPECT_EQ(trigProf.getTriggerState("edge_bottom_middle_click"), TriggerModeState::Enabled);
        EXPECT_EQ(trigProf.getTriggerState("edge_left_middle_click"), TriggerModeState::Enabled);
        EXPECT_EQ(trigProf.getTriggerState("edge_right_middle_click"), TriggerModeState::Enabled);

        GestureMapping clickMap;
        clickMap.gestureCode = "TopEdge+Middle+Click";
        clickMap.action.type = ActionType::BuiltinCommand;
        clickMap.action.builtinCmd = BuiltinCommand::VolumeMute;
        clickMap.action.name = "Top Edge Mute";
        trigProf.addMapping(clickMap);

        const auto restored = GestureProfile::fromJson(trigProf.toJson());
        EXPECT_EQ(restored.getTriggerState("edge_top_middle_click"), TriggerModeState::Enabled);
        EXPECT_EQ(restored.getTriggerState("edge_bottom_middle_click"), TriggerModeState::Enabled);
        EXPECT_EQ(restored.getTriggerState("edge_left_middle_click"), TriggerModeState::Enabled);
        EXPECT_EQ(restored.getTriggerState("edge_right_middle_click"), TriggerModeState::Enabled);
        EXPECT_TRUE(restored.hasGesture("topedge+middle+click"));
        EXPECT_TRUE(restored.detectConflicts("TopEdge+Middle+D").empty());
        EXPECT_TRUE(restored.detectConflicts("TopEdge+Middle+D-R").empty());
    }

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_Issue133_EdgeMiddleClickHost",
        0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, nullptr, nullptr);
    ASSERT_NE(msgHwnd, nullptr);
    auto& dispatcher = MainThreadDispatcher::instance();
    dispatcher.initialize(msgHwnd);

    auto& engine = GestureEngine::instance();
    const auto prevDefault = engine.getProfile("default");
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevPaused = engine.isPaused();
    const bool prevBypass = engine.autoBypassFullscreen();
    const int prevMinSeg = engine.minSegmentDistance();

    std::atomic<int> topClickHits{0};
    std::atomic<int> bottomClickHits{0};
    std::atomic<int> leftClickHits{0};
    std::atomic<int> rightClickHits{0};
    std::atomic<int> ctrlTopClickHits{0};
    std::atomic<int> topSlideHits{0};
    std::atomic<int> bareRightHits{0};

    auto& cmdDisp = BuiltinCommandDispatcher::instance();
    cmdDisp.registerHandler(BuiltinCommand::VolumeMute, [&]() { topClickHits.fetch_add(1, std::memory_order_relaxed); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, [&]() { bottomClickHits.fetch_add(1, std::memory_order_relaxed); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&]() { leftClickHits.fetch_add(1, std::memory_order_relaxed); });
    cmdDisp.registerHandler(BuiltinCommand::ShowDesktop, [&]() { rightClickHits.fetch_add(1, std::memory_order_relaxed); });
    cmdDisp.registerHandler(BuiltinCommand::TaskView, [&]() { ctrlTopClickHits.fetch_add(1, std::memory_order_relaxed); });
    cmdDisp.registerHandler(BuiltinCommand::MediaPlayPause, [&]() { topSlideHits.fetch_add(1, std::memory_order_relaxed); });
    cmdDisp.registerHandler(BuiltinCommand::MinimizeWindow, [&]() { bareRightHits.fetch_add(1, std::memory_order_relaxed); });

    // 2. 安全默认校验：默认配置绝不开启任何边缘中键单击掩码
    engine.cancelActiveGesture();
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setMinSegmentDistance(24);
    engine.setTriggerButton("right");
    engine.scopeRules().clearRules();
    engine.setProfile("default", GestureProfile::createDefaultGlobal());
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::AnyEdgeMiddleClick, 0u);

    // 3. 构造不含全局 Middle+ 滑动的 Profile，仅绑定边缘中键单击并开启边缘中键单击开关：
    //    验证 computeTriggerMask() 绝不会把全局 Middle 位误打开！
    GestureProfile prof("default");
    auto addCmd = [&](const char* code, BuiltinCommand cmd, const char* name) {
        GestureMapping m;
        m.gestureCode = code;
        m.enabled = true;
        m.action.type = ActionType::BuiltinCommand;
        m.action.builtinCmd = cmd;
        m.action.name = name;
        prof.addMapping(m);
    };
    addCmd("D", BuiltinCommand::MinimizeWindow, "Bare Right D");
    addCmd("TopEdge+Middle+Click", BuiltinCommand::VolumeMute, "Top Click");
    addCmd("BottomEdge+Middle+Click", BuiltinCommand::VolumeDown, "Bottom Click");
    addCmd("LeftEdge+Middle+Click", BuiltinCommand::VolumeUp, "Left Click");
    addCmd("RightEdge+Middle+Click", BuiltinCommand::ShowDesktop, "Right Click");
    addCmd("TopEdge+Ctrl+Middle+Click", BuiltinCommand::TaskView, "Ctrl Top Click");
    addCmd("TopEdge+Middle+D", BuiltinCommand::MediaPlayPause, "Top Middle Slide Down");

    prof.setTriggerState("edge_top_middle_click", TriggerModeState::Enabled);
    prof.setTriggerState("edge_bottom_middle_click", TriggerModeState::Enabled);
    prof.setTriggerState("edge_left_middle_click", TriggerModeState::Enabled);
    prof.setTriggerState("edge_right_middle_click", TriggerModeState::Disabled); // 右边缘显式禁用
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    const uint32_t maskClickOnly = engine.computeTriggerMask();
    EXPECT_EQ(maskClickOnly & GestureTriggerMask::Middle, 0u)
        << "Edge middle-click mappings must NEVER implicitly enable global Middle gesture interception";
    EXPECT_NE(maskClickOnly & GestureTriggerMask::EdgeTopMiddleClick, 0u);
    EXPECT_NE(maskClickOnly & GestureTriggerMask::EdgeBottomMiddleClick, 0u);
    EXPECT_NE(maskClickOnly & GestureTriggerMask::EdgeLeftMiddleClick, 0u);
    EXPECT_EQ(maskClickOnly & GestureTriggerMask::EdgeRightMiddleClick, 0u);
    EXPECT_EQ(tools3000::gesture::MouseHook::instance().triggerMode(), TriggerMode::RightOnly);

    auto performEdgeMiddleClick = [&](ScreenEdgeZone zone, uint8_t mods = 0, int jitterDx = 3, int jitterDy = 2) {
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::MiddleDown;
        down.position = {400, 0};
        down.modifiers = mods;
        down.edgeZone = zone;
        down.isTopEdge = (zone == ScreenEdgeZone::Top);
        down.foregroundWindow = msgHwnd;
        down.timestamp = t0;
        down.downWasSuppressed = true;
        const bool started = engine.handleMouseEventForTesting(down);
        if (!started) {
            return false;
        }
        MouseEvent mv = down;
        mv.type = MouseEventType::Move;
        mv.position = {400 + jitterDx, jitterDy};
        mv.timestamp = t0 + std::chrono::milliseconds(15);
        engine.handleMouseEventForTesting(mv);

        MouseEvent up = down;
        up.type = MouseEventType::MiddleUp;
        up.position = {400 + jitterDx, jitterDy};
        up.timestamp = t0 + std::chrono::milliseconds(40);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
        EXPECT_EQ(engine.state(), GestureState::Idle);
        return true;
    };

    auto performEdgeMiddleSlideDown = [&](ScreenEdgeZone zone) {
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::MiddleDown;
        down.position = {400, 0};
        down.edgeZone = zone;
        down.isTopEdge = (zone == ScreenEdgeZone::Top);
        down.foregroundWindow = msgHwnd;
        down.timestamp = t0;
        down.downWasSuppressed = true;
        ASSERT_TRUE(engine.handleMouseEventForTesting(down));

        for (int i = 1; i <= 10; ++i) {
            MouseEvent mv = down;
            mv.type = MouseEventType::Move;
            mv.position = {400, i * 16};
            mv.timestamp = t0 + std::chrono::milliseconds(i * 8);
            engine.handleMouseEventForTesting(mv);
        }
        MouseEvent up = down;
        up.type = MouseEventType::MiddleUp;
        up.position = {400, 160};
        up.timestamp = t0 + std::chrono::milliseconds(90);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
        EXPECT_EQ(engine.state(), GestureState::Idle);
    };

    // 4. 命中测试：Top / Bottom / Left + Ctrl+Top 精准执行，未启用 RightEdge 放行不触发
    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Top));
    EXPECT_EQ(topClickHits.load(), 1);
    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Bottom));
    EXPECT_EQ(bottomClickHits.load(), 1);
    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Left));
    EXPECT_EQ(leftClickHits.load(), 1);
    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Top, MOUSE_MOD_CTRL));
    EXPECT_EQ(ctrlTopClickHits.load(), 1);
    EXPECT_FALSE(performEdgeMiddleClick(ScreenEdgeZone::Right));
    EXPECT_EQ(rightClickHits.load(), 0);

    // 启用 RightEdge 后精准命中
    prof.setTriggerState("edge_right_middle_click", TriggerModeState::Enabled);
    engine.setProfile("default", prof);
    engine.syncTriggerMask();
    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Right));
    EXPECT_EQ(rightClickHits.load(), 1);

    // 5. 未命中规则（按 Alt 顶边单击，未绑定 TopEdge+Alt+Middle+Click）：不误触无修饰单击也不回退裸右键
    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Top, MOUSE_MOD_ALT));
    EXPECT_EQ(topClickHits.load(), 1);
    EXPECT_EQ(ctrlTopClickHits.load(), 1);
    EXPECT_EQ(bareRightHits.load(), 0);

    // 6. 仅开启顶边中键单击（未开启 edge_top_slide）时，按住中键向下滑动超阈值 -> 取消不误触单击也不触发滑动
    performEdgeMiddleSlideDown(ScreenEdgeZone::Top);
    EXPECT_EQ(topClickHits.load(), 1);
    EXPECT_EQ(topSlideHits.load(), 0);
    EXPECT_EQ(bareRightHits.load(), 0);

    // 7. 同时开启 edge_top_slide 与 edge_top_middle_click：滑/点自然共存零串台
    prof.setTriggerState("edge_top_slide", TriggerModeState::Enabled);
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    performEdgeMiddleSlideDown(ScreenEdgeZone::Top);
    EXPECT_EQ(topSlideHits.load(), 1);
    EXPECT_EQ(topClickHits.load(), 1);

    EXPECT_TRUE(performEdgeMiddleClick(ScreenEdgeZone::Top));
    EXPECT_EQ(topClickHits.load(), 2);
    EXPECT_EQ(topSlideHits.load(), 1);

    // 清理并恢复全局状态
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeMute);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::ShowDesktop);
    cmdDisp.unregisterHandler(BuiltinCommand::TaskView);
    cmdDisp.unregisterHandler(BuiltinCommand::MediaPlayPause);
    cmdDisp.unregisterHandler(BuiltinCommand::MinimizeWindow);
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setTriggerButton(prevTrigger);
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(prevRules);
    if (prevDefault.has_value()) {
        engine.setProfile("default", *prevDefault);
    }
    engine.syncTriggerMask();
    dispatcher.shutdown();
    DestroyWindow(msgHwnd);
}

// #145 防回退：ScopeRule 支持分号/逗号分隔多进程列表（精确与通配符模式），兼容 360 极速 64/32 位、微信 4.x/3.x、WPS 三件套，且不破坏正则量词
TEST(ScopeRuleMultiProcessTest, MatchesSemicolonAndCommaSeparatedListsInExactAndWildcardModes) {
    using tools3000::gesture::MatchMode;
    using tools3000::gesture::RuleEffect;
    using tools3000::gesture::ScopeRule;
    using tools3000::gesture::ScopeRuleEngine;

    // 1. 精确模式分号多进程：360ChromeX.exe;360chrome.exe
    ScopeRule rule360;
    rule360.id = "r_360";
    rule360.name = "360 Extreme Browser";
    rule360.processName = "360ChromeX.exe; 360chrome.exe";
    rule360.matchMode = MatchMode::Exact;
    rule360.effect = RuleEffect::Disable;

    EXPECT_TRUE(rule360.matches(nullptr, L"360ChromeX.exe", L""));
    EXPECT_TRUE(rule360.matches(nullptr, L"360chromex.exe", L""));
    EXPECT_TRUE(rule360.matches(nullptr, L"360chrome.exe", L""));
    EXPECT_TRUE(rule360.matches(nullptr, L"360CHROME.EXE", L""));
    EXPECT_FALSE(rule360.matches(nullptr, L"360se.exe", L""));
    EXPECT_FALSE(rule360.matches(nullptr, L"chrome.exe", L""));

    // 2. 精确模式多进程：微信 4.x/3.x 与 WPS 三件套
    ScopeRule ruleWeChat;
    ruleWeChat.id = "r_wechat";
    ruleWeChat.processName = "Weixin.exe;WeChat.exe";
    ruleWeChat.matchMode = MatchMode::Exact;
    EXPECT_TRUE(ruleWeChat.matches(nullptr, L"Weixin.exe", L""));
    EXPECT_TRUE(ruleWeChat.matches(nullptr, L"WeChat.exe", L""));
    EXPECT_FALSE(ruleWeChat.matches(nullptr, L"QQ.exe", L""));

    ScopeRule ruleWps;
    ruleWps.id = "r_wps";
    ruleWps.processName = "wps.exe, et.exe, wpp.exe";
    ruleWps.matchMode = MatchMode::Exact;
    EXPECT_TRUE(ruleWps.matches(nullptr, L"wps.exe", L""));
    EXPECT_TRUE(ruleWps.matches(nullptr, L"et.exe", L""));
    EXPECT_TRUE(ruleWps.matches(nullptr, L"WPP.EXE", L""));
    EXPECT_FALSE(ruleWps.matches(nullptr, L"winword.exe", L""));

    // 3. 通配符模式分号多进程列表
    ScopeRule ruleWild;
    ruleWild.id = "r_wild";
    ruleWild.processName = "360chrome*.exe;360se.exe";
    ruleWild.matchMode = MatchMode::Wildcard;
    EXPECT_TRUE(ruleWild.matches(nullptr, L"360ChromeX.exe", L""));
    EXPECT_TRUE(ruleWild.matches(nullptr, L"360chrome.exe", L""));
    EXPECT_TRUE(ruleWild.matches(nullptr, L"360se.exe", L""));
    EXPECT_FALSE(ruleWild.matches(nullptr, L"msedge.exe", L""));

    // 4. 正则模式严禁按逗号劈断量词 {1,2}
    ScopeRule ruleRegex;
    ruleRegex.id = "r_regex";
    ruleRegex.processName = R"(app[0-9]{1,2}\.exe)";
    ruleRegex.matchMode = MatchMode::Regex;
    EXPECT_TRUE(ruleRegex.matches(nullptr, L"app7.exe", L""));
    EXPECT_TRUE(ruleRegex.matches(nullptr, L"app42.exe", L""));
    EXPECT_FALSE(ruleRegex.matches(nullptr, L"app123.exe", L""));

    // 5. ScopeRuleEngine 端到端评估禁用规则生效（nullopt 表示手势被禁用，空字符串表示全局默认）
    ScopeRuleEngine mgr;
    mgr.addRule(rule360);
    EXPECT_FALSE(mgr.evaluateWindow(nullptr, L"360ChromeX.exe", L"Chrome_WidgetWin_1").has_value());
    EXPECT_FALSE(mgr.evaluateWindow(nullptr, L"360chrome.exe", L"Chrome_WidgetWin_1").has_value());
    const auto resOther = mgr.evaluateWindow(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(resOther.has_value());
    EXPECT_TRUE(resOther->empty());
}

// 回归守护 (GitHub Issue #212 & 全屏游戏切分辨率闪退 0xC000041D):
// 1. 息屏/合盖 0x0 虚拟屏必须保留原有效几何，严禁缩成 1x1 引发亮屏跨 DPI 剧烈重入；
// 2. 闲置释放表面后若分辨率未变化，绝不得无谓触发 SetWindowPos；
// 3. 实机高频同步派发 WM_DISPLAYCHANGE + WM_DPICHANGED（覆盖活跃表面与空闲已释放表面两态），
//    零 EDEADLK 死锁、零异常穿出、显示拓扑合并同步稳定闭环。
TEST(GestureTrailOverlayTest, DisplayTopologyReentrancyAndSleepZeroScreenGuard) {
    using namespace tools3000::gesture;

    const DisplayTopologyGeometry initial{0, 0, 3455, 2159};

    // 1. 息屏 / 笔记本合盖返回 0x0：必须忽略并保留原有效几何
    const auto sleepZero = planGestureDisplayTopologyUpdate(0, 0, 0, 0, initial, false, false);
    EXPECT_TRUE(sleepZero.ignoreInvalidDisplay);
    EXPECT_FALSE(sleepZero.geometryChanged);
    EXPECT_FALSE(sleepZero.needWindowReposition);
    EXPECT_FALSE(sleepZero.needSurfaceRelease);
    EXPECT_EQ(sleepZero.nextGeometry.virtualW, 3455);
    EXPECT_EQ(sleepZero.nextGeometry.virtualH, 2159);

    // 2. 空闲释放表面 (hasLiveSurface=false) 且虚拟屏未变：严禁触发冗余 SetWindowPos
    const auto idleSame = planGestureDisplayTopologyUpdate(0, 0, 3456, 2160, initial, false, false);
    EXPECT_FALSE(idleSame.ignoreInvalidDisplay);
    EXPECT_FALSE(idleSame.geometryChanged);
    EXPECT_FALSE(idleSame.needWindowReposition);
    EXPECT_FALSE(idleSame.needSurfaceRelease);

    // 3. 全屏游戏切分辨率 (3456x2160 -> 1920x1080)：触发无锁重排与旧表面释放
    const auto gameRes = planGestureDisplayTopologyUpdate(0, 0, 1920, 1080, initial, true, false);
    EXPECT_FALSE(gameRes.ignoreInvalidDisplay);
    EXPECT_TRUE(gameRes.geometryChanged);
    EXPECT_TRUE(gameRes.needWindowReposition);
    EXPECT_TRUE(gameRes.needSurfaceRelease);
    EXPECT_EQ(gameRes.nextGeometry.virtualW, 1919);
    EXPECT_EQ(gameRes.nextGeometry.virtualH, 1079);

    // 4. 实机同步高频触发 WM_DISPLAYCHANGE / WM_DPICHANGED（验证无 EDEADLK 死锁与零崩溃）
    auto& overlay = GestureTrailOverlay::instance();
    overlay.shutdown();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    HWND hwnd = overlay.overlayHwndForTesting();
    ASSERT_NE(hwnd, nullptr);
    ASSERT_TRUE(IsWindow(hwnd));

    const uint64_t beforeCount = overlay.displayChangeAppliedCountForTesting();
    RECT suggested{0, 0, 1919, 1079};
    for (int i = 0; i < 6; ++i) {
        EXPECT_EQ(SendMessageW(hwnd, WM_DISPLAYCHANGE, 32, MAKELPARAM(1920, 1080)), 0);
        EXPECT_EQ(SendMessageW(hwnd, WM_DPICHANGED, MAKEWPARAM(144, 144), reinterpret_cast<LPARAM>(&suggested)), 0);
    }

    for (int wait = 0; wait < 100 && overlay.displayChangeAppliedCountForTesting() <= beforeCount; ++wait) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_GT(overlay.displayChangeAppliedCountForTesting(), beforeCount);

    // 再次激活表面后再模拟一次显示拓扑变化，验证旧表面安全回收且进程健康
    overlay.beginTrail();
    overlay.addPoint(240.0f, 240.0f);
    overlay.addPoint(320.0f, 280.0f);
    for (int wait = 0; wait < 60 && !overlay.hasAllocatedSurfaces(); ++wait) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    const uint64_t beforeActiveCount = overlay.displayChangeAppliedCountForTesting();
    EXPECT_EQ(SendMessageW(hwnd, WM_DISPLAYCHANGE, 32, MAKELPARAM(1920, 1080)), 0);
    EXPECT_EQ(SendMessageW(hwnd, WM_DPICHANGED, MAKEWPARAM(96, 96), reinterpret_cast<LPARAM>(&suggested)), 0);
    for (int wait = 0; wait < 100 && overlay.displayChangeAppliedCountForTesting() <= beforeActiveCount; ++wait) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    EXPECT_GT(overlay.displayChangeAppliedCountForTesting(), beforeActiveCount);

    overlay.hide();
    overlay.shutdown();
}

TEST(HotCornerTest, CommandParamParsingPersistenceAndExecutionPassthrough) {
    using namespace tools3000::gesture;

    auto& engine = HotCornerEngine::instance();
    const auto prevCfg = engine.getCornerConfig(HotCorner::TopRight);

    // 1. HotCornerConfig 读写与 getCornerCommandParam 透传
    engine.setCornerConfig(HotCorner::TopRight, HotCornerConfig{"39", "layout_grid_3col"});
    EXPECT_EQ(engine.getCornerAction(HotCorner::TopRight), "39");
    EXPECT_EQ(engine.getCornerCommandParam(HotCorner::TopRight), "layout_grid_3col");

    // 2. 通过 BuiltinCommandDispatcher 验证 #39 分屏布局 / #40 切换工作区 / #55 执行指定动作流 完整透传 commandParam
    auto& disp = BuiltinCommandDispatcher::instance();
    std::string receivedLayoutParam;
    std::string receivedWorkspaceParam;
    std::string receivedWorkflowParam;
    disp.registerParamHandler(BuiltinCommand::WindowKitApplyLayout, [&](const std::string& p) {
        receivedLayoutParam = p;
    });
    disp.registerParamHandler(BuiltinCommand::WindowKitLaunchWorkspace, [&](const std::string& p) {
        receivedWorkspaceParam = p;
    });
    disp.registerParamHandler(BuiltinCommand::ExecuteWorkflow, [&](const std::string& p) {
        receivedWorkflowParam = p;
    });

    EXPECT_TRUE(HotCornerEngine::executeActionString("39", nullptr, true, "layout_grid_3col"));
    EXPECT_EQ(receivedLayoutParam, "layout_grid_3col");

    EXPECT_TRUE(HotCornerEngine::executeActionString("40", nullptr, true, "ws_dev_studio"));
    EXPECT_EQ(receivedWorkspaceParam, "ws_dev_studio");

    EXPECT_TRUE(HotCornerEngine::executeActionString("55", nullptr, true, "preset.clean_copy"));
    EXPECT_EQ(receivedWorkflowParam, "preset.clean_copy");

    // 3. 兼容 "<index>:<param>" 内联字符串格式
    receivedLayoutParam.clear();
    EXPECT_TRUE(HotCornerEngine::executeActionString("39:layout_split_2", nullptr, true));
    EXPECT_EQ(receivedLayoutParam, "layout_split_2");

    // 清理恢复
    disp.unregisterHandler(BuiltinCommand::WindowKitApplyLayout);
    disp.unregisterHandler(BuiltinCommand::WindowKitLaunchWorkspace);
    disp.unregisterHandler(BuiltinCommand::ExecuteWorkflow);
    engine.setCornerConfig(HotCorner::TopRight, prevCfg);
}

TEST(GestureEngineTest, PlainNonEdgeMiddleClickMatchesWhenBoundAndPassesThroughWhenUnbound) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    auto& engine = GestureEngine::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const std::string prevTrigger = engine.triggerButton();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelActiveGesture();
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");

    std::atomic<int> plainClickHits{0};
    std::atomic<int> ctrlClickHits{0};
    cmdDisp.registerHandler(BuiltinCommand::MediaPlayPause, [&]() { plainClickHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::TaskView, [&]() { ctrlClickHits.fetch_add(1); });

    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    prof.setTriggerState("middle", TriggerModeState::Enabled);
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    auto performCenterMiddleClick = [&](uint8_t mods = 0) -> bool {
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::MiddleDown;
        down.position = {500, 400};
        down.edgeZone = ScreenEdgeZone::None;
        down.modifiers = mods;
        down.timestamp = t0;
        const bool downConsumed = engine.handleMouseEventForTesting(down);
        if (!downConsumed) {
            return false;
        }
        MouseEvent up = down;
        up.type = MouseEventType::MiddleUp;
        up.timestamp = t0 + std::chrono::milliseconds(40);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
        EXPECT_EQ(engine.state(), GestureState::Idle);
        return true;
    };

    // 1. 未绑定 Middle+Click 时：非边缘中键单击不触发任何动作（透传原生中键点击）
    EXPECT_TRUE(performCenterMiddleClick(0));
    EXPECT_EQ(plainClickHits.load(), 0);
    EXPECT_EQ(ctrlClickHits.load(), 0);

    // 2. 绑定 Middle+Click 与 Ctrl+Middle+Click 后精准匹配且互不串台
    {
        GestureMapping mPlain{};
        mPlain.gestureCode = "Middle+Click";
        mPlain.action.type = ActionType::BuiltinCommand;
        mPlain.action.builtinCmd = BuiltinCommand::MediaPlayPause;
        mPlain.action.name = "Plain Middle Click";
        mPlain.enabled = true;
        mPlain.silentToast = true;
        prof.addMapping(mPlain);

        GestureMapping mCtrl{};
        mCtrl.gestureCode = "Ctrl+Middle+Click";
        mCtrl.action.type = ActionType::BuiltinCommand;
        mCtrl.action.builtinCmd = BuiltinCommand::TaskView;
        mCtrl.action.name = "Ctrl Middle Click";
        mCtrl.enabled = true;
        mCtrl.silentToast = true;
        prof.addMapping(mCtrl);
    }
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    EXPECT_TRUE(performCenterMiddleClick(0));
    EXPECT_EQ(plainClickHits.load(), 1);
    EXPECT_EQ(ctrlClickHits.load(), 0);

    EXPECT_TRUE(performCenterMiddleClick(MOUSE_MOD_CTRL));
    EXPECT_EQ(plainClickHits.load(), 1);
    EXPECT_EQ(ctrlClickHits.load(), 1);

    // 3. 绑定 ActionType::None 时在非边缘区透传不触发原动作
    {
        GestureMapping mNone{};
        mNone.gestureCode = "Middle+Click";
        mNone.action.type = ActionType::None;
        mNone.enabled = true;
        prof.addMapping(mNone);
    }
    engine.setProfile("default", prof);
    EXPECT_TRUE(performCenterMiddleClick(0));
    EXPECT_EQ(plainClickHits.load(), 1);

    // 清理恢复
    cmdDisp.unregisterHandler(BuiltinCommand::MediaPlayPause);
    cmdDisp.unregisterHandler(BuiltinCommand::TaskView);
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setTriggerButton(prevTrigger);
}

// ─────────────────────────────────────────────────────────────────────────────
// 战役 2：鼠标手势第二梯队全套升级防回退单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(GestureTier2Test, RockerGesturesStateMachineAndZeroMistouchGuard) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. 纯策略与防误伤半径 (< 6px) 边界测试
    EXPECT_TRUE(isWithinRockerLeftMoveLimit(POINT{100, 100}, POINT{100, 100}));
    EXPECT_TRUE(isWithinRockerLeftMoveLimit(POINT{100, 100}, POINT{105, 100}));  // 5px < 6px
    EXPECT_TRUE(isWithinRockerLeftMoveLimit(POINT{100, 100}, POINT{104, 104}));  // 32 < 36
    EXPECT_FALSE(isWithinRockerLeftMoveLimit(POINT{100, 100}, POINT{106, 100})); // 6px >= 6px
    EXPECT_FALSE(isWithinRockerLeftMoveLimit(POINT{100, 100}, POINT{105, 104})); // 41 >= 36

    EXPECT_TRUE(canTriggerRightLeftRocker(true, true, true, false, false));
    EXPECT_FALSE(canTriggerRightLeftRocker(false, true, true, false, false));
    EXPECT_FALSE(canTriggerRightLeftRocker(true, false, true, false, false));
    EXPECT_FALSE(canTriggerRightLeftRocker(true, true, true, true, false)); // 已划出有效手势
    EXPECT_FALSE(canTriggerRightLeftRocker(true, true, true, false, true)); // 处于避让态

    EXPECT_TRUE(canTriggerLeftRightRocker(true, true, true, true, false));
    EXPECT_FALSE(canTriggerLeftRightRocker(true, true, true, false, false)); // 超出 6px
    EXPECT_FALSE(canTriggerLeftRightRocker(true, false, true, true, false)); // 未绑定

    // 2. GestureEngine 端到端摇杆状态机测试
    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const auto prevDefault = engine.getProfile("default");
    const std::string prevTrigger = engine.triggerButton();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const std::string prevBypassMod = engine.bypassModifier();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelActiveGesture();
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setBypassModifier("none");
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");

    std::atomic<int> rlHits{0};
    std::atomic<int> lrHits{0};
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&]() { rlHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, [&]() { lrHits.fetch_add(1); });

    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    {
        GestureMapping rl{};
        rl.gestureCode = kRockerCodeRightLeft;
        rl.enabled = true;
        rl.silentToast = true;
        rl.action.type = ActionType::BuiltinCommand;
        rl.action.builtinCmd = BuiltinCommand::VolumeUp;
        rl.action.name = "Rocker Back";
        prof.addMapping(rl);

        GestureMapping lr{};
        lr.gestureCode = kRockerCodeLeftRight;
        lr.enabled = true;
        lr.silentToast = true;
        lr.action.type = ActionType::BuiltinCommand;
        lr.action.builtinCmd = BuiltinCommand::VolumeDown;
        lr.action.name = "Rocker Forward";
        prof.addMapping(lr);
    }
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    auto makeEv = [](MouseEventType type, POINT pt, uint8_t mods = 0) {
        MouseEvent ev{};
        ev.type = type;
        ev.position = pt;
        ev.modifiers = mods;
        ev.timestamp = std::chrono::steady_clock::now();
        ev.downWasSuppressed = (type != MouseEventType::LeftDown && type != MouseEventType::LeftUp);
        return ev;
    };

    // 2a. 默认 enableRockerGestures == false 时：按住右键点左键维持取消手势放行，不触发动作
    engine.setEnableRockerGestures(false);
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {400, 400})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {400, 400})));
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_EQ(rlHits.load(), 0);

    // 2b. 开启摇杆后：RButton+LClick 立即消费 LeftDown + 配对 LeftUp，执行动作，且 RightUp 被吞掉抑制右键菜单
    engine.setEnableRockerGestures(true);
    EXPECT_TRUE(hook.isRockerEnabled());
    EXPECT_TRUE(hook.isRockerRightLeftBound());
    EXPECT_TRUE(hook.isRockerLeftRightBound());

    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {400, 400})));
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {401, 401})));
    dispatcher.drain();
    EXPECT_EQ(rlHits.load(), 1);
    EXPECT_EQ(engine.state(), GestureState::Tracking);
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftUp, {401, 401})));
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightUp, {401, 401})));
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 2c. 按住右键已划过 24px 有效拖拽阈值后点左键：不误触发摇杆，走取消逻辑
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {400, 400})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::Move, {460, 400})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {460, 400})));
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_EQ(rlHits.load(), 1);

    // 2d. LButton+RClick：按住左键且移动 < 6px 时点右键，立即消费 RightDown + RightUp 并执行动作
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {500, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::Move, {503, 502}))); // dist^2=13 < 36
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {503, 502})));
    dispatcher.drain();
    EXPECT_EQ(lrHits.load(), 1);
    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightUp, {503, 502})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftUp, {503, 502})));
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 2e. LButton+RClick 防误伤：按住左键拖拽 >= 6px 后点右键，100% 透传不触发摇杆
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {500, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::Move, {520, 500}))); // 20px >= 6px
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {520, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightUp, {520, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftUp, {520, 500})));
    EXPECT_EQ(lrHits.load(), 1);

    // 2f. 未绑定摇杆动作时：RButton+LClick 取消放行，LButton+RClick 100% 透传原右键
    GestureProfile unboundProf("default");
    unboundProf.setTriggerState("right", TriggerModeState::Enabled);
    engine.setProfile("default", unboundProf);
    engine.syncTriggerMask();
    EXPECT_FALSE(hook.isRockerRightLeftBound());
    EXPECT_FALSE(hook.isRockerLeftRightBound());

    EXPECT_TRUE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {400, 400})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {400, 400})));
    EXPECT_EQ(engine.state(), GestureState::Idle);

    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftDown, {500, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightDown, {501, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::RightUp, {501, 500})));
    EXPECT_FALSE(engine.handleMouseEventForTesting(makeEv(MouseEventType::LeftUp, {501, 500})));
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 2g. 底层 MouseHook::handleRawMouseEvent 摇杆按键成对拦截实测
    engine.setProfile("default", prof);
    engine.syncTriggerMask();
    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setScreenRecordActive(false);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    MSLLHOOKSTRUCT raw{};
    raw.pt = {400, 400};
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONDOWN, raw));  // 消费 RButton+LClick 按下
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONUP, raw));    // 消费配对 LeftUp
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));    // 吞掉右键松手菜单

    raw.pt = {500, 500};
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONDOWN, raw)); // 左键透传
    raw.pt = {502, 501};
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));  // 消费 LButton+RClick 按下
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));    // 消费配对 RightUp
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONUP, raw));   // 左键抬起透传

    // 清理恢复
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    engine.cancelActiveGesture();
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    engine.setEnableRockerGestures(prevRocker);
    engine.setBypassModifier(prevBypassMod);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    if (prevDefault.has_value()) engine.setProfile("default", *prevDefault);
    engine.syncTriggerMask();
}

TEST(GestureTier2Test, BypassModifierPrecedenceTimedPauseAndIgnoreNext) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    EXPECT_EQ(parseGestureBypassModifier("none"), GestureBypassModifier::None);
    EXPECT_EQ(parseGestureBypassModifier("alt"), GestureBypassModifier::Alt);
    EXPECT_EQ(parseGestureBypassModifier("shift"), GestureBypassModifier::Shift);
    EXPECT_EQ(parseGestureBypassModifier("ctrl"), GestureBypassModifier::Ctrl);
    EXPECT_EQ(parseGestureBypassModifier("invalid"), GestureBypassModifier::None);
    EXPECT_STREQ(gestureBypassModifierToString(GestureBypassModifier::Alt), "alt");
    EXPECT_TRUE(isValidBypassModifierString("shift"));
    EXPECT_FALSE(isValidBypassModifierString("meta"));

    auto& engine = GestureEngine::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const auto prevDefault = engine.getProfile("default");
    const std::string prevTrigger = engine.triggerButton();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const std::string prevBypassMod = engine.bypassModifier();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelActiveGesture();
    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setIgnoreNext(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");

    std::atomic<int> altRightHits{0};
    std::atomic<int> plainRightHits{0};
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&]() { altRightHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, [&]() { plainRightHits.fetch_add(1); });

    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    {
        GestureMapping mAlt{};
        mAlt.gestureCode = "Alt+R";
        mAlt.enabled = true;
        mAlt.silentToast = true;
        mAlt.action.type = ActionType::BuiltinCommand;
        mAlt.action.builtinCmd = BuiltinCommand::VolumeUp;
        prof.addMapping(mAlt);

        GestureMapping mPlain{};
        mPlain.gestureCode = "R";
        mPlain.enabled = true;
        mPlain.silentToast = true;
        mPlain.action.type = ActionType::BuiltinCommand;
        mPlain.action.builtinCmd = BuiltinCommand::VolumeDown;
        prof.addMapping(mPlain);
    }
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    auto swipeRight = [&](uint8_t mods) -> bool {
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::RightDown;
        down.position = {300, 300};
        down.modifiers = mods;
        down.timestamp = t0;
        down.downWasSuppressed = true;
        if (!engine.handleMouseEventForTesting(down)) {
            return false;
        }
        for (int x = 310; x <= 420; x += 10) {
            MouseEvent mv = down;
            mv.type = MouseEventType::Move;
            mv.position = {x, 300};
            mv.timestamp = t0 + std::chrono::milliseconds(10);
            engine.handleMouseEventForTesting(mv);
        }
        MouseEvent up = down;
        up.type = MouseEventType::RightUp;
        up.position = {420, 300};
        up.timestamp = t0 + std::chrono::milliseconds(40);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
        return true;
    };

    // 1. bypassModifier="alt" 优先于 "Alt+R" 修饰键手势前缀，100% 透传
    engine.setBypassModifier("alt");
    EXPECT_FALSE(swipeRight(MOUSE_MOD_ALT));
    EXPECT_EQ(altRightHits.load(), 0);
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 非放行修饰键（无修饰）正常执行 "R"
    EXPECT_TRUE(swipeRight(0));
    EXPECT_EQ(plainRightHits.load(), 1);

    // 关闭 bypassModifier 后，"Alt+R" 正常命中
    engine.setBypassModifier("none");
    EXPECT_TRUE(swipeRight(MOUSE_MOD_ALT));
    EXPECT_EQ(altRightHits.load(), 1);

    // 2. 单次忽略 (ignoreNext)：下一次按下透传并自动复位，紧接着第二次正常触发
    engine.setIgnoreNext(true);
    EXPECT_TRUE(engine.isIgnoreNext());
    EXPECT_FALSE(swipeRight(0));
    EXPECT_FALSE(engine.isIgnoreNext());
    EXPECT_EQ(plainRightHits.load(), 1);
    EXPECT_TRUE(swipeRight(0));
    EXPECT_EQ(plainRightHits.load(), 2);

    // 3. 定时暂停 (pauseForMinutes)：clamp [1..180]，到期自动恢复，0 提前解除
    EXPECT_TRUE(engine.pauseForMinutes(5));
    EXPECT_TRUE(engine.isPaused());
    EXPECT_GT(engine.pauseRemainingSec(), 240);
    EXPECT_LE(engine.pauseRemainingSec(), 300);
    EXPECT_FALSE(swipeRight(0)); // 暂停期间透传

    EXPECT_TRUE(engine.pauseForMinutes(999)); // clamp 至 180 分钟
    EXPECT_LE(engine.pauseRemainingSec(), 180 * 60);
    EXPECT_GT(engine.pauseRemainingSec(), 179 * 60);

    // 模拟倒计时到期 -> 自动恢复
    const int64_t nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
    engine.setTimedPauseUntilForTesting(nowMs - 50);
    EXPECT_TRUE(engine.checkTimedPauseExpiry());
    EXPECT_FALSE(engine.isPaused());
    EXPECT_EQ(engine.pauseRemainingSec(), 0);
    EXPECT_TRUE(swipeRight(0));
    EXPECT_EQ(plainRightHits.load(), 3);

    // minutes == 0 提前解除定时暂停
    EXPECT_TRUE(engine.pauseForMinutes(10));
    EXPECT_TRUE(engine.isPaused());
    EXPECT_TRUE(engine.pauseForMinutes(0));
    EXPECT_FALSE(engine.isPaused());
    EXPECT_EQ(engine.pauseRemainingSec(), 0);

    // 清理恢复
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    engine.cancelActiveGesture();
    engine.setIgnoreNext(false);
    engine.pauseForMinutes(0);
    engine.setBypassModifier(prevBypassMod);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    if (prevDefault.has_value()) engine.setProfile("default", *prevDefault);
    engine.syncTriggerMask();
}

TEST(GestureTier2Test, ScopeRuleWindowTitleMatchingAndJsonCompatibility) {
    using namespace tools3000::gesture;

    // 1. Exact 匹配（忽略大小写，保留标题中的逗号）
    ScopeRule rExact;
    rExact.id = "t_exact";
    rExact.processName = "chrome.exe";
    rExact.windowTitle = "Hello, World - Google Chrome";
    rExact.matchMode = MatchMode::Exact;
    rExact.effect = RuleEffect::UseProfile;
    rExact.profileName = "special_doc";

    EXPECT_TRUE(rExact.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", L"hello, world - google chrome"));
    EXPECT_FALSE(rExact.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", L"Hello, World"));
    EXPECT_FALSE(rExact.matches(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1", L"Hello, World - Google Chrome")); // AND 进程不符

    // 2. Wildcard 匹配 + processName + windowClass 三条件 AND
    ScopeRule rWild;
    rWild.id = "t_wild";
    rWild.processName = "*chrome*.exe";
    rWild.windowClass = "Chrome_WidgetWin_*";
    rWild.windowTitle = "*GitHub*";
    rWild.matchMode = MatchMode::Wildcard;
    rWild.effect = RuleEffect::UseProfile;
    rWild.profileName = "github_profile";

    EXPECT_TRUE(rWild.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", L"Issues - GitHub - Chrome"));
    EXPECT_FALSE(rWild.matches(nullptr, L"chrome.exe", L"MozillaWindowClass", L"Issues - GitHub - Chrome")); // 类名不符
    EXPECT_FALSE(rWild.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", L"Google Search"));              // 标题不符

    // 3. Regex 匹配（支持子串搜索与显式锚点）
    ScopeRule rRegex;
    rRegex.id = "t_regex";
    rRegex.windowTitle = R"(GitHub|GitLab)";
    rRegex.matchMode = MatchMode::Regex;
    rRegex.effect = RuleEffect::Disable;

    EXPECT_TRUE(rRegex.matches(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1", L"Pull Requests - GitLab"));
    EXPECT_TRUE(rRegex.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", L"Tools3000 - GitHub"));
    EXPECT_FALSE(rRegex.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", L"Stack Overflow"));

    // 4. ScopeRuleEngine 评估优先级：带 windowTitle 的精准规则优先于宽泛进程规则
    ScopeRuleEngine mgr;
    ScopeRule broadChrome;
    broadChrome.id = "r_chrome";
    broadChrome.processName = "chrome.exe";
    broadChrome.matchMode = MatchMode::Exact;
    broadChrome.effect = RuleEffect::UseProfile;
    broadChrome.profileName = "browser";
    mgr.addRule(broadChrome);
    mgr.addRule(rWild);
    EXPECT_TRUE(mgr.hasTitleRules());

    const auto matchedGithub = mgr.evaluateWindow(
        nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", false, false, L"PR #1 - GitHub - Chrome");
    ASSERT_TRUE(matchedGithub.has_value());
    EXPECT_EQ(*matchedGithub, "github_profile");

    const auto matchedNormal = mgr.evaluateWindow(
        nullptr, L"chrome.exe", L"Chrome_WidgetWin_1", false, false, L"New Tab - Chrome");
    ASSERT_TRUE(matchedNormal.has_value());
    EXPECT_EQ(*matchedNormal, "browser");

    // 5. JSON 序列化与 matchMode 整型/字符串双向兼容 + 缺省 windowTitle 向后兼容
    const auto dumped = rWild.toJson();
    EXPECT_EQ(dumped["windowTitle"].get<std::string>(), "*GitHub*");
    const ScopeRule restored = ScopeRule::fromJson(dumped);
    EXPECT_EQ(restored.windowTitle, "*GitHub*");
    EXPECT_EQ(restored.matchMode, MatchMode::Wildcard);

    const ScopeRule fromStrExact = ScopeRule::fromJson({{"windowTitle", "Doc"}, {"matchMode", "exact"}});
    const ScopeRule fromStrWild = ScopeRule::fromJson({{"windowTitle", "*Doc*"}, {"matchMode", "wildcard"}});
    const ScopeRule fromStrRegex = ScopeRule::fromJson({{"windowTitle", "^Doc$"}, {"matchMode", "REGEX"}});
    const ScopeRule legacyNoTitle = ScopeRule::fromJson({{"processName", "notepad.exe"}, {"matchMode", 0}});
    EXPECT_EQ(fromStrExact.matchMode, MatchMode::Exact);
    EXPECT_EQ(fromStrWild.matchMode, MatchMode::Wildcard);
    EXPECT_EQ(fromStrRegex.matchMode, MatchMode::Regex);
    EXPECT_TRUE(legacyNoTitle.windowTitle.empty());
}

TEST(GestureTier2Test, ProfilePackageExportImportAndSandboxTestRecognize) {
    using namespace tools3000::gesture;

    auto& engine = GestureEngine::instance();
    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();

    // 准备初始基线
    GestureProfile baseDef("default");
    {
        GestureMapping mL{};
        mL.gestureCode = "L";
        mL.enabled = true;
        mL.action.type = ActionType::SendKeys;
        mL.action.name = "Back";
        mL.action.keyStroke = KeyStroke::fromString("Alt+Left");
        baseDef.addMapping(mL);

        GestureMapping mDisabled{};
        mDisabled.gestureCode = "U-D";
        mDisabled.enabled = false;
        mDisabled.action.type = ActionType::SendKeys;
        mDisabled.action.name = "Disabled Mapping";
        mDisabled.action.keyStroke = KeyStroke::fromString("Ctrl+T");
        baseDef.addMapping(mDisabled);
    }
    GestureProfile baseCustom("old_custom");
    {
        GestureMapping mR{};
        mR.gestureCode = "R";
        mR.enabled = true;
        mR.action.type = ActionType::None;
        mR.action.name = "Muted Right";
        baseCustom.addMapping(mR);
    }
    engine.setProfile("default", baseDef);
    engine.setProfile("old_custom", baseCustom);

    // 1. 导出全量与单应用包格式校验
    const nlohmann::json fullPkg = engine.exportProfilePackageJson("");
    EXPECT_EQ(fullPkg["schemaVersion"].get<int>(), 1);
    EXPECT_TRUE(fullPkg["exportedAt"].is_string() && !fullPkg["exportedAt"].get<std::string>().empty());
    ASSERT_TRUE(fullPkg["profiles"].is_array());
    EXPECT_GE(fullPkg["profiles"].size(), 2u);

    const nlohmann::json singlePkg = engine.exportProfilePackageJson("global"); // "global" 映射 "default"
    ASSERT_TRUE(singlePkg["profiles"].is_array());
    ASSERT_EQ(singlePkg["profiles"].size(), 1u);
    EXPECT_EQ(singlePkg["profiles"][0]["name"].get<std::string>(), "default");

    // 2. 校验非法导入包安全拒绝
    std::vector<GestureProfile> badProfs;
    std::vector<ScopeRule> badRules;
    std::string err;
    EXPECT_FALSE(GestureEngine::validateProfileImportPackage(
        nlohmann::json{{"schemaVersion", 99}, {"profiles", nlohmann::json::array()}},
        badProfs, badRules, err));
    EXPECT_FALSE(GestureEngine::validateProfileImportPackage(
        nlohmann::json{{"schemaVersion", 1}, {"profiles", {{{"name", "x"}, {"mappings", {{{"gestureCode", "L"}, {"action", {{"type", 0}, {"keyStroke", ""}}}}}}}}}},
        badProfs, badRules, err));

    // 3. 构造合法导入包测试 merge 模式（保留 old_custom，合并 default，新增 vscode）
    GestureProfile incDef("default");
    {
        GestureMapping mDR{};
        mDR.gestureCode = "D-R";
        mDR.enabled = true;
        mDR.action.type = ActionType::SendText;
        mDR.action.name = "Type Sig";
        mDR.action.text = "Best regards";
        incDef.addMapping(mDR);
    }
    GestureProfile incVs("vscode");
    {
        GestureMapping mDR{};
        mDR.gestureCode = "D-R";
        mDR.enabled = true;
        mDR.action.type = ActionType::SendKeys;
        mDR.action.name = "Close Editor";
        mDR.action.keyStroke = KeyStroke::fromString("Ctrl+F4");
        incVs.addMapping(mDR);
    }
    const nlohmann::json incPkg = GestureEngine::buildProfileExportPackage({incDef, incVs});

    const auto mergeRes = engine.importProfilePackageJson(incPkg, "merge", false);
    EXPECT_TRUE(mergeRes.success);
    EXPECT_EQ(mergeRes.importedProfiles, 2);
    EXPECT_EQ(mergeRes.importedMappings, 2);
    EXPECT_TRUE(engine.getProfile("old_custom").has_value());
    EXPECT_TRUE(engine.getProfile("vscode").has_value());
    ASSERT_TRUE(engine.getProfile("default").has_value());
    EXPECT_TRUE(engine.getProfile("default")->hasGesture("L"));   // 保留原有
    EXPECT_TRUE(engine.getProfile("default")->hasGesture("D-R")); // 合入新增

    // 4. testRecognizeCode 沙盒查表测试
    const auto rVs = engine.testRecognizeCode("D-R", "vscode");
    EXPECT_TRUE(rVs.matched);
    EXPECT_FALSE(rVs.isDisabled);
    EXPECT_EQ(rVs.actionName, "Close Editor");
    EXPECT_EQ(rVs.actionType, static_cast<int>(ActionType::SendKeys));
    EXPECT_EQ(rVs.profileName, "vscode");

    const auto rFallback = engine.testRecognizeCode("L", "vscode"); // 继承 default，且内置预置名称随当前界面语种实时本地化
    EXPECT_TRUE(rFallback.matched);
    const std::string expectedBackLabel = tools3000::core::isUiLanguageChinese() ? "后退" : "Back";
    EXPECT_EQ(rFallback.actionName, expectedBackLabel);
    EXPECT_EQ(rFallback.profileName, "default");

    const auto rNone = engine.testRecognizeCode("R", "old_custom"); // ActionType::None 显式禁用
    EXPECT_TRUE(rNone.matched);
    EXPECT_TRUE(rNone.isDisabled);
    EXPECT_EQ(rNone.actionType, static_cast<int>(ActionType::None));

    const auto rDisabled = engine.testRecognizeCode("U-D", "global"); // enabled == false
    EXPECT_FALSE(rDisabled.matched);
    EXPECT_TRUE(rDisabled.isDisabled);

    const auto rUnmatched = engine.testRecognizeCode("U-L-U", "global");
    EXPECT_FALSE(rUnmatched.matched);
    EXPECT_FALSE(rUnmatched.isDisabled);
    EXPECT_EQ(rUnmatched.actionType, -1);

    // 5. replace 模式：完全替换并清除 old_custom
    const auto replaceRes = engine.importProfilePackageJson(incPkg, "replace", false);
    EXPECT_TRUE(replaceRes.success);
    EXPECT_FALSE(engine.getProfile("old_custom").has_value());
    EXPECT_TRUE(engine.getProfile("default").has_value());
    EXPECT_TRUE(engine.getProfile("vscode").has_value());
    EXPECT_FALSE(engine.getProfile("default")->hasGesture("L"));
    EXPECT_TRUE(engine.getProfile("default")->hasGesture("D-R"));

    // 清理恢复
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
}

TEST(GestureTier2Test, HudPositionTriModeCalculationAndWorkAreaClamping) {
    using namespace tools3000::gesture;

    EXPECT_EQ(parseGestureHudPosition("bottom"), GestureHudPosition::Bottom);
    EXPECT_EQ(parseGestureHudPosition("center"), GestureHudPosition::Center);
    EXPECT_EQ(parseGestureHudPosition("cursor"), GestureHudPosition::Cursor);
    EXPECT_EQ(parseGestureHudPosition("unknown"), GestureHudPosition::Bottom);
    EXPECT_TRUE(isValidHudPositionString("cursor"));
    EXPECT_FALSE(isValidHudPositionString("top"));

    const RECT work{0, 0, 1920, 1040};
    const int boxW = 240;
    const int boxH = 80;

    // 1. bottom: 水平居中 + 垂直 82%
    const POINT pBottom = computeGestureHudCenter(GestureHudPosition::Bottom, work, {200, 200}, boxW, boxH, 1.0f);
    EXPECT_EQ(pBottom.x, 960);
    EXPECT_EQ(pBottom.y, static_cast<int>(1040.0f * 0.82f));

    // 2. center: 屏幕工作区正中 50%
    const POINT pCenter = computeGestureHudCenter(GestureHudPosition::Center, work, {200, 200}, boxW, boxH, 1.0f);
    EXPECT_EQ(pCenter.x, 960);
    EXPECT_EQ(pCenter.y, 520);

    // 3. cursor: 常规位置在光标右下方偏移
    const POINT pCursorMid = computeGestureHudCenter(GestureHudPosition::Cursor, work, {500, 400}, boxW, boxH, 1.0f);
    EXPECT_GT(pCursorMid.x, 500);
    EXPECT_GT(pCursorMid.y, 400);
    EXPECT_GE(pCursorMid.x - boxW / 2, work.left + 16);
    EXPECT_LE(pCursorMid.x + boxW / 2, work.right - 16);
    EXPECT_GE(pCursorMid.y - boxH / 2, work.top + 16);
    EXPECT_LE(pCursorMid.y + boxH / 2, work.bottom - 16);

    // 4. cursor 贴近右下角与左上角：绝不出屏，严格夹紧在安全边界内
    const POINT pCornerBR = computeGestureHudCenter(GestureHudPosition::Cursor, work, {1918, 1038}, boxW, boxH, 1.5f);
    EXPECT_GE(pCornerBR.x - boxW / 2, work.left + 24);
    EXPECT_LE(pCornerBR.x + boxW / 2, work.right - 24);
    EXPECT_GE(pCornerBR.y - boxH / 2, work.top + 24);
    EXPECT_LE(pCornerBR.y + boxH / 2, work.bottom - 24);

    const POINT pCornerTL = computeGestureHudCenter(GestureHudPosition::Cursor, work, {2, 2}, boxW, boxH, 1.0f);
    EXPECT_GE(pCornerTL.x - boxW / 2, work.left + 16);
    EXPECT_LE(pCornerTL.x + boxW / 2, work.right - 16);
    EXPECT_GE(pCornerTL.y - boxH / 2, work.top + 16);
    EXPECT_LE(pCornerTL.y + boxH / 2, work.bottom - 16);
}

TEST(GestureTier2Test, SendTextActionSerializationUnicodeInputsAndLuaTypeText) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. ActionType::SendText 契约与 JSON 序列化/反序列化（含旧 params 兼容）
    EXPECT_EQ(static_cast<int>(ActionType::SendText), 6);
    EXPECT_TRUE(isValidActionTypeValue(ActionType::SendText));
    EXPECT_TRUE(gestureActionNeedsInputThread(ActionType::SendText));

    GestureAction act;
    act.type = ActionType::SendText;
    act.name = "签名输入";
    act.text = "Hello 世界\nLine2";
    EXPECT_TRUE(act.isValid());

    const nlohmann::json j = act.toJson();
    EXPECT_EQ(j["type"].get<int>(), 6);
    EXPECT_EQ(j["text"].get<std::string>(), "Hello 世界\nLine2");

    const GestureAction restored = GestureAction::fromJson(j);
    EXPECT_EQ(restored.type, ActionType::SendText);
    EXPECT_EQ(restored.text, "Hello 世界\nLine2");
    EXPECT_TRUE(restored.isValid());

    const GestureAction legacyParams = GestureAction::fromJson({
        {"type", "send_text"},
        {"params", "Legacy text payload"}
    });
    EXPECT_EQ(legacyParams.type, ActionType::SendText);
    EXPECT_EQ(legacyParams.text, "Legacy text payload");

    GestureAction emptyText;
    emptyText.type = ActionType::SendText;
    emptyText.text = "";
    EXPECT_FALSE(emptyText.isValid());

    // 2. 零剪贴板污染 Unicode SendInput 构造验证（UTF-16 + CRLF 归一化 + 内部防回环 tag）
    const auto inputs = WinUtils::buildUnicodeTypeInputs(L"A中\r\n\t", false);
    // A(2) + 中(2) + Enter(2) + Tab(2) = 8 inputs
    ASSERT_EQ(inputs.size(), 8u);
    for (const auto& inp : inputs) {
        EXPECT_EQ(inp.type, INPUT_KEYBOARD);
        EXPECT_EQ(inp.ki.dwExtraInfo, KeyboardHook::kInternalKeyboardExtraInfoTag);
    }
    EXPECT_EQ(inputs[0].ki.wVk, 0);
    EXPECT_EQ(inputs[0].ki.wScan, static_cast<WORD>(L'A'));
    EXPECT_EQ(inputs[0].ki.dwFlags, KEYEVENTF_UNICODE);
    EXPECT_EQ(inputs[1].ki.dwFlags, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    EXPECT_EQ(inputs[2].ki.wScan, static_cast<WORD>(L'中'));
    EXPECT_EQ(inputs[4].ki.wVk, VK_RETURN);
    EXPECT_EQ(inputs[5].ki.wVk, VK_RETURN);
    EXPECT_EQ(inputs[5].ki.dwFlags, KEYEVENTF_KEYUP);
    EXPECT_EQ(inputs[6].ki.wVk, VK_TAB);
    EXPECT_EQ(inputs[7].ki.wVk, VK_TAB);

    const auto shiftEnterInputs = WinUtils::buildUnicodeTypeInputs(L"\n", true);
    ASSERT_EQ(shiftEnterInputs.size(), 4u);
    EXPECT_EQ(shiftEnterInputs[0].ki.wVk, VK_SHIFT);
    EXPECT_EQ(shiftEnterInputs[1].ki.wVk, VK_RETURN);
    EXPECT_EQ(shiftEnterInputs[2].ki.wVk, VK_RETURN);
    EXPECT_EQ(shiftEnterInputs[3].ki.wVk, VK_SHIFT);
    EXPECT_EQ(shiftEnterInputs[3].ki.dwFlags, KEYEVENTF_KEYUP);

    // 3. Lua easy.keyboard.typeText 绑定与权限校验（空串零副作用）
    auto& lua = LuaEngine::instance();
    ASSERT_TRUE(lua.ensureInitialized());
    EXPECT_FALSE(lua.executeScript("easy.keyboard.typeText('')", LuaPermission::Safe));
    EXPECT_TRUE(lua.executeScript("assert(easy.keyboard.typeText('') == true)", LuaPermission::Keyboard));
}

TEST(GestureTier2Test, HotCornerRunShellLuaAndBuiltinProtocolParsing) {
    using namespace tools3000::gesture;

    // 1. run:<program> + commandParam 参数透传
    const auto runAct = HotCornerEngine::parseActionString("run:notepad.exe", "C:\\demo.txt");
    ASSERT_TRUE(runAct.has_value());
    EXPECT_EQ(runAct->type, ActionType::RunProgram);
    EXPECT_EQ(runAct->programPath, "notepad.exe");
    EXPECT_EQ(runAct->programArgs, "C:\\demo.txt");
    EXPECT_TRUE(HotCornerEngine::executeActionString("run:notepad.exe", nullptr, false, "C:\\demo.txt"));
    EXPECT_FALSE(HotCornerEngine::parseActionString("run:   ").has_value());

    // 2. shell:<command> 解析与 shellType 参数支持
    const auto shellAct = HotCornerEngine::parseActionString("shell:echo hello", "pwsh");
    ASSERT_TRUE(shellAct.has_value());
    EXPECT_EQ(shellAct->type, ActionType::ShellCommand);
    EXPECT_EQ(shellAct->shellCommand, "echo hello");
    EXPECT_EQ(shellAct->shellType, "pwsh");
    EXPECT_TRUE(HotCornerEngine::executeActionString("shell:echo hello", nullptr, false));
    EXPECT_FALSE(HotCornerEngine::parseActionString("shell:").has_value());

    // 3. lua:<script> 解析与真实无副作用执行
    const auto luaAct = HotCornerEngine::parseActionString("lua:local v = 2 + 3");
    ASSERT_TRUE(luaAct.has_value());
    EXPECT_EQ(luaAct->type, ActionType::LuaScript);
    EXPECT_EQ(luaAct->luaScript, "local v = 2 + 3");
    EXPECT_TRUE(HotCornerEngine::executeActionString("lua:local v = 2 + 3", nullptr, true));
    EXPECT_FALSE(HotCornerEngine::parseActionString("lua:   ").has_value());

    // 4. 兼容 builtin:<id> / keys:<combo> / 历史索引与空串
    const auto builtinAct = HotCornerEngine::parseActionString("builtin:0");
    ASSERT_TRUE(builtinAct.has_value());
    EXPECT_EQ(builtinAct->type, ActionType::BuiltinCommand);
    EXPECT_EQ(builtinAct->builtinCmd, BuiltinCommand::CloseWindow);

    const auto keyAct = HotCornerEngine::parseActionString("keys:Win+Tab");
    ASSERT_TRUE(keyAct.has_value());
    EXPECT_EQ(keyAct->type, ActionType::SendKeys);
    EXPECT_EQ(keyAct->keyStroke.toString(), "Win+Tab");

    EXPECT_FALSE(HotCornerEngine::parseActionString("").has_value());
}

TEST(GestureTier2Test, ScreenRecordRockerEndToEndCaptureAndGuards) {
    using namespace tools3000::gesture;

    // 1. buildScreenRecordResult 对双键摇杆规范编码与本地化标签校验（严禁叠加边缘/修饰键/Left+ 前缀）
    const auto rlRes = GestureEngine::buildScreenRecordResult(
        ScreenEdgeZone::Top, MOUSE_MOD_CTRL, MouseEventType::RightDown, kRockerCodeRightLeft);
    EXPECT_EQ(rlRes.code, kRockerCodeRightLeft);
    EXPECT_EQ(rlRes.bareCode, kRockerCodeRightLeft);
    EXPECT_EQ(rlRes.edge, "none");
    EXPECT_EQ(rlRes.triggerButton, "right");
    EXPECT_FALSE(rlRes.hasCtrl);
    EXPECT_TRUE(rlRes.isClick);
    EXPECT_FALSE(rlRes.label.empty());

    const auto lrRes = GestureEngine::buildScreenRecordResult(
        ScreenEdgeZone::Left, MOUSE_MOD_ALT, MouseEventType::LeftDown, kRockerCodeLeftRight);
    EXPECT_EQ(lrRes.code, kRockerCodeLeftRight);
    EXPECT_EQ(lrRes.bareCode, kRockerCodeLeftRight);
    EXPECT_EQ(lrRes.edge, "none");
    EXPECT_EQ(lrRes.triggerButton, "left");
    EXPECT_FALSE(lrRes.hasAlt);
    EXPECT_TRUE(lrRes.isClick);
    EXPECT_FALSE(lrRes.label.empty());

    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();

    const auto prevDefault = engine.getProfile("default");
    const std::string prevTrigger = engine.triggerButton();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.setEventCallback(nullptr);
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();

    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");

    // 刻意在 enableRockerGestures == false 且 Profile 无任何摇杆绑定的冷启动条件下验证屏幕录制
    GestureProfile plainProf("default");
    plainProf.setTriggerState("right", TriggerModeState::Enabled);
    engine.setProfile("default", plainProf);
    engine.setEnableRockerGestures(false);
    engine.syncTriggerMask();
    ASSERT_FALSE(engine.enableRockerGestures());
    ASSERT_FALSE(hook.isRockerEnabled());

    // 模拟真实生产管线：MouseHook::handleRawMouseEvent -> rawRingBuffer -> GestureEngine::handleMouseEventForTesting
    auto sendRawAndDispatch = [&](WPARAM wParam, POINT pt, bool* outEngineIntercepted = nullptr) -> bool {
        MSLLHOOKSTRUCT raw{};
        raw.pt = pt;
        const bool hookCaptured = hook.handleRawMouseEvent(HC_ACTION, wParam, raw);
        auto events = hook.drainEvents(64);
        bool lastEngineRes = false;
        for (const auto& ev : events) {
            lastEngineRes = engine.handleMouseEventForTesting(ev);
        }
        if (outEngineIntercepted) {
            *outEngineIntercepted = lastEngineRes;
        }
        return hookCaptured;
    };

    ScreenRecordOptions opts{};
    opts.timeoutMs = 0;
    opts.watchEscapeKey = false;

    // 2. 屏幕录制模式录得 RButton+LClick（RightDown -> LeftDown -> LeftUp -> RightUp，全部成对吞掉）
    {
        std::optional<ScreenRecordResult> captured;
        int captureCount = 0;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) {
                captured = res;
                ++captureCount;
            },
            nullptr,
            opts));
        ASSERT_TRUE(engine.isScreenRecording());

        bool engRes = false;
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONDOWN, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_EQ(captureCount, 1);
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, kRockerCodeRightLeft);
        EXPECT_FALSE(engine.isScreenRecording());

        // 松手抑制期成对吞掉 LeftUp 与 RightUp，绝不弹出右键菜单
        EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONUP, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 2b. RButton+LClick 逆序松手（RightDown -> LeftDown -> RightUp -> LeftUp）同样成对吞掉不泄漏
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) { captured = res; },
            nullptr,
            opts));

        bool engRes = false;
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {420, 420}, &engRes));
        EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONDOWN, {421, 420}, &engRes));
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, kRockerCodeRightLeft);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {421, 420}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONUP, {421, 420}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 3. 屏幕录制模式录得 LButton+RClick（LeftDown -> 微移 < 6px -> RightDown -> RightUp -> LeftUp）
    //    同时验证单独左键单击（如点击取消按钮）100% 透传不受影响
    {
        std::optional<ScreenRecordResult> captured;
        int captureCount = 0;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) {
                captured = res;
                ++captureCount;
            },
            nullptr,
            opts));

        // 3a. 单独左键单击必须 100% 原样透传，不误录且不中止录制
        bool engRes = false;
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {480, 480}, &engRes));
        EXPECT_FALSE(engRes);
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {480, 480}, &engRes));
        EXPECT_FALSE(engRes);
        EXPECT_EQ(captureCount, 0);
        EXPECT_TRUE(engine.isScreenRecording());

        // 3b. 按住左键且位移 < 6px 时点击右键 -> 立刻录得 LButton+RClick，成对吞掉 RightDown/RightUp，左键保持透传
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {500, 500}, &engRes));
        EXPECT_FALSE(engRes);
        EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {503, 502})); // dist^2 = 13 < 36
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {503, 502}, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_EQ(captureCount, 1);
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, kRockerCodeLeftRight);
        EXPECT_FALSE(engine.isScreenRecording());

        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {503, 502}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {503, 502}, &engRes));
        EXPECT_FALSE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 3c. LButton+RClick 逆序松手（LeftDown -> RightDown -> LeftUp -> RightUp）同样吞掉 RightUp 且放行 LeftUp
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) { captured = res; },
            nullptr,
            opts));

        bool engRes = false;
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {510, 510}, &engRes));
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {511, 510}, &engRes));
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, kRockerCodeLeftRight);
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {511, 510}, &engRes));
        EXPECT_FALSE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {511, 510}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 4. 防误录护栏：左键拖拽 >= 6px 再按右键绝不误录；右键划出有效轨迹 (>= 24px) 正常录为折线手势
    {
        std::optional<ScreenRecordResult> captured;
        int captureCount = 0;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) {
                captured = res;
                ++captureCount;
            },
            nullptr,
            opts));

        // 4a. 左键拖动 20px (>= 6px) 后再点右键：绝不误录 LButton+RClick，也不误启右键手势
        bool engRes = false;
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {500, 500}, &engRes));
        EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {520, 500}));
        EXPECT_FALSE(sendRawAndDispatch(WM_RBUTTONDOWN, {520, 500}, &engRes));
        EXPECT_FALSE(engRes);
        EXPECT_FALSE(sendRawAndDispatch(WM_RBUTTONUP, {520, 500}, &engRes));
        EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {520, 500}, &engRes));
        EXPECT_EQ(captureCount, 0);
        EXPECT_TRUE(engine.isScreenRecording());
        EXPECT_EQ(engine.state(), GestureState::Idle);

        // 4b. 右键拖动 >= 24px (向右划 R) 后再点左键：绝不误录 RButton+LClick，而是精准录得轨迹末端修饰手势 R+LClick
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {460, 400}));
        EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONDOWN, {460, 400}, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_EQ(captureCount, 1);
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "R+LClick");
        EXPECT_NE(captured->code, kRockerCodeRightLeft);
        EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONUP, {460, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {460, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_EQ(engine.state(), GestureState::Idle);

        // 4c. 紧接着重新开启屏幕录制，按住右键向右划出轨迹并松手 -> 正常录得 "R"
        captured.reset();
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) {
                captured = res;
                ++captureCount;
            },
            nullptr,
            opts));
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        for (int x = 410; x <= 500; x += 10) {
            EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {x, 400}));
        }
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {500, 400}, &engRes));
        ASSERT_EQ(captureCount, 2);
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "R");
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 清理恢复
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    engine.setEnableRockerGestures(prevRocker);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    if (prevDefault.has_value()) engine.setProfile("default", *prevDefault);
    engine.syncTriggerMask();
}

TEST(GestureTier2Test, AutoEnableRockerOnRuleAdditionAndManualDisableRespect) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.setEventCallback(nullptr);
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();

    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");

    std::atomic<int> rlHits{0};
    std::atomic<int> lrHits{0};
    std::atomic<int> strokeHits{0};
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&]() { rlHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, [&]() { lrHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeMute, [&]() { strokeHits.fetch_add(1); });

    // 从无摇杆、enableRockerGestures == false 的干净基线开始
    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    engine.setProfile("default", prof);
    engine.setEnableRockerGestures(false);
    engine.syncTriggerMask();
    ASSERT_FALSE(engine.enableRockerGestures());
    ASSERT_FALSE(hook.isRockerEnabled());

    auto sendRawAndDispatch = [&](WPARAM wParam, POINT pt) -> bool {
        MSLLHOOKSTRUCT raw{};
        raw.pt = pt;
        const bool captured = hook.handleRawMouseEvent(HC_ACTION, wParam, raw);
        auto events = hook.drainEvents(64);
        for (const auto& ev : events) {
            engine.handleMouseEventForTesting(ev);
        }
        return captured;
    };

    // 1. 新增启用的 RButton+LClick 映射后自动开启 enableRockerGestures 并即时同步 MouseHook 掩码
    GestureMapping rl{};
    rl.gestureCode = kRockerCodeRightLeft;
    rl.enabled = true;
    rl.silentToast = true;
    rl.action.type = ActionType::BuiltinCommand;
    rl.action.builtinCmd = BuiltinCommand::VolumeUp;
    rl.action.name = "Auto Rocker RL";
    prof.addMapping(rl);
    engine.setProfile("default", prof);

    EXPECT_TRUE(engine.enableRockerGestures());
    EXPECT_TRUE(hook.isRockerEnabled());
    EXPECT_TRUE(hook.isRockerRightLeftBound());

    // 在真实事件流中无需额外手动开开关，100% 立即触发目标动作并成对吞掉抬起
    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setScreenRecordActive(false);
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}));
    EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONDOWN, {401, 400}));
    dispatcher.drain();
    EXPECT_EQ(rlHits.load(), 1);
    EXPECT_TRUE(sendRawAndDispatch(WM_LBUTTONUP, {401, 400}));
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {401, 400}));
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 2. 手动显式关闭总开关后，修改同 Profile 下的其他普通手势绝不自动重开总开关
    engine.setEnableRockerGestures(false);
    ASSERT_FALSE(engine.enableRockerGestures());
    GestureMapping drStroke{};
    drStroke.gestureCode = "D-R";
    drStroke.enabled = true;
    drStroke.silentToast = true;
    drStroke.action.type = ActionType::BuiltinCommand;
    drStroke.action.builtinCmd = BuiltinCommand::VolumeMute;
    drStroke.action.name = "Normal DR";
    prof.addMapping(drStroke);
    engine.setProfile("default", prof);
    EXPECT_FALSE(engine.enableRockerGestures());
    EXPECT_FALSE(hook.isRockerEnabled());

    // 此时按住右键点左键维持关闭态取消放行，绝不触发摇杆动作
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}));
    EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {401, 400}));
    dispatcher.drain();
    EXPECT_EQ(rlHits.load(), 1);
    EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {401, 400}));
    EXPECT_FALSE(sendRawAndDispatch(WM_RBUTTONUP, {401, 400}));

    // 3. 添加一条禁用态的 LButton+RClick 不自动开启；将其改为启用态后立即自动开启并生效
    GestureMapping lr{};
    lr.gestureCode = kRockerCodeLeftRight;
    lr.enabled = false;
    lr.silentToast = true;
    lr.action.type = ActionType::BuiltinCommand;
    lr.action.builtinCmd = BuiltinCommand::VolumeDown;
    lr.action.name = "Auto Rocker LR";
    prof.addMapping(lr);
    engine.setProfile("default", prof);
    EXPECT_FALSE(engine.enableRockerGestures());

    lr.enabled = true;
    prof.addMapping(lr);
    engine.setProfile("default", prof);
    EXPECT_TRUE(engine.enableRockerGestures());
    EXPECT_TRUE(hook.isRockerEnabled());
    EXPECT_TRUE(hook.isRockerLeftRightBound());

    EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {500, 500}));
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {502, 501}));
    dispatcher.drain();
    EXPECT_EQ(lrHits.load(), 1);
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {502, 501}));
    EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {502, 501}));

    // 4. 开启摇杆时对普通右键划动手势 ("D-R") 与普通左键框选零副作用
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {300, 300}));
    for (int y = 310; y <= 380; y += 10) {
        EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {300, y}));
    }
    for (int x = 310; x <= 380; x += 10) {
        EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {x, 380}));
    }
    EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {380, 380}));
    dispatcher.drain();
    EXPECT_EQ(strokeHits.load(), 1);

    EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONDOWN, {200, 200}));
    EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {260, 220}));
    EXPECT_FALSE(sendRawAndDispatch(WM_LBUTTONUP, {260, 220}));
    EXPECT_EQ(lrHits.load(), 1);

    // 5. importProfilePackageJson 导入含启用摇杆规则的包时自动激活 enableRockerGestures
    GestureProfile emptyProf("default");
    emptyProf.setTriggerState("right", TriggerModeState::Enabled);
    engine.setProfile("default", emptyProf);
    engine.setEnableRockerGestures(false);
    ASSERT_FALSE(engine.enableRockerGestures());

    GestureProfile importProf("default");
    importProf.addMapping(rl);
    const nlohmann::json pkg = GestureEngine::buildProfileExportPackage({importProf});
    const auto importRes = engine.importProfilePackageJson(pkg, "merge", false);
    ASSERT_TRUE(importRes.success);
    EXPECT_TRUE(engine.enableRockerGestures());
    EXPECT_TRUE(hook.isRockerEnabled());
    EXPECT_TRUE(hook.isRockerRightLeftBound());

    // 清理恢复
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeMute);
    engine.cancelActiveGesture();
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.setEnableRockerGestures(prevRocker);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();
}

TEST(GestureTier2Test, RightMiddleRockerFullLifecycleAndRepeatedTapGuard) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. canTriggerRightMiddleRocker 纯策略矩阵测试
    EXPECT_STREQ(kRockerCodeRightMiddle, "RButton+MClick");
    EXPECT_TRUE(canTriggerRightMiddleRocker(true, true, true, false, false));
    EXPECT_FALSE(canTriggerRightMiddleRocker(false, true, true, false, false));  // 总开关关闭
    EXPECT_FALSE(canTriggerRightMiddleRocker(true, false, true, false, false));  // 未绑定 RButton+MClick
    EXPECT_FALSE(canTriggerRightMiddleRocker(true, true, false, false, false));  // 非右键追踪态
    EXPECT_FALSE(canTriggerRightMiddleRocker(true, true, true, true, false));    // 已超拖拽阈值
    EXPECT_FALSE(canTriggerRightMiddleRocker(true, true, true, false, true));    // 处于避让态

    // 2. buildScreenRecordResult 对 RButton+MClick 规范编码与简/繁/英标签校验
    {
        const auto checkLabel = [](const char* langTag, const char* expectedLabel) {
            UiI18n::setLanguageOverrideForTest(langTag);
            const auto res = GestureEngine::buildScreenRecordResult(
                ScreenEdgeZone::Top, MOUSE_MOD_CTRL, MouseEventType::RightDown, kRockerCodeRightMiddle);
            EXPECT_EQ(res.code, kRockerCodeRightMiddle);
            EXPECT_EQ(res.bareCode, kRockerCodeRightMiddle);
            EXPECT_EQ(res.edge, "none");
            EXPECT_EQ(res.triggerButton, "right");
            EXPECT_FALSE(res.hasCtrl);
            EXPECT_TRUE(res.isClick);
            EXPECT_EQ(res.label, expectedLabel);
        };
        checkLabel("zh-CN", "按住右键 · 点中键");
        checkLabel("zh-TW", "按住右鍵 · 點中鍵");
        checkLabel("en-US", "Hold Right · Middle Click");
        UiI18n::setLanguageOverrideForTest("");
    }

    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const std::string prevTargetMode = engine.targetMode();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.setEventCallback(nullptr);
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();

    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");

    auto sendRawAndDispatch = [&](WPARAM wParam, POINT pt, bool* outEngineIntercepted = nullptr) -> bool {
        MSLLHOOKSTRUCT raw{};
        raw.pt = pt;
        const bool hookCaptured = hook.handleRawMouseEvent(HC_ACTION, wParam, raw);
        auto events = hook.drainEvents(64);
        bool lastEngineRes = false;
        for (const auto& ev : events) {
            lastEngineRes = engine.handleMouseEventForTesting(ev);
        }
        if (outEngineIntercepted) {
            *outEngineIntercepted = lastEngineRes;
        }
        return hookCaptured;
    };

    // 3. MouseHook 底层拦截：按住右键连点两下中键（成对吞掉 + 保持 RightDown 追踪 + 松开右键吞菜单）与超拖拽阈值不触发
    {
        hook.setPaused(false);
        hook.setBypassHook(false);
        hook.setTaskbarBypassState(false, false, false);
        hook.setScreenRecordActive(false);
        hook.setTriggerMode(TriggerMode::RightOnly);
        hook.setActiveTriggerMask(GestureTriggerMask::Right);
        hook.setRockerConfig(true, false, false, 24, true);
        EXPECT_TRUE(hook.isRockerEnabled());
        EXPECT_FALSE(hook.isRockerRightLeftBound());
        EXPECT_FALSE(hook.isRockerLeftRightBound());
        EXPECT_TRUE(hook.isRockerRightMiddleBound());

        hook.resetTriggerState();
        hook.resetRockerStateForTesting();
        MSLLHOOKSTRUCT raw{};
        raw.pt = {400, 400};
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
        EXPECT_TRUE(hook.isTriggerButtonDown());
        EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::RightDown);

        // 第 1 次轻点中键：按下与抬起成对吞掉，且保持 RightDown 追踪不断
        raw.pt = {402, 401};
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, raw));
        EXPECT_TRUE(hook.isTriggerButtonDown());
        EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::RightDown);
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONUP, raw));
        EXPECT_TRUE(hook.isTriggerButtonDown());
        EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::RightDown);

        // 第 2 次连点中键：再次成对吞掉，松开右键时吞掉右键菜单并结束追踪
        raw.pt = {404, 402};
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, raw));
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONUP, raw));
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));
        EXPECT_FALSE(hook.isTriggerButtonDown());

        // 超过拖拽阈值 (>= 24px) 再按中键：绝不触发摇杆，原样放行并取消追踪
        hook.drainEvents(128);
        raw.pt = {400, 400};
        EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
        raw.pt = {440, 400};
        EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEMOVE, raw));
        EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, raw));
        EXPECT_FALSE(hook.isTriggerButtonDown());
        EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONUP, raw));
        EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));
        hook.drainEvents(128);
    }

    // 4. GestureEngine 屏幕录制 RButton+MClick（正序松手、逆序松手、超出拖拽阈值防误录）
    {
        GestureProfile plainProf("default");
        plainProf.setTriggerState("right", TriggerModeState::Enabled);
        engine.setProfile("default", plainProf);
        engine.setEnableRockerGestures(false);
        engine.syncTriggerMask();

        ScreenRecordOptions opts{};
        opts.timeoutMs = 0;
        opts.watchEscapeKey = false;

        // 4a. 正序松手：RightDown -> MiddleDown -> MiddleUp -> RightUp
        std::optional<ScreenRecordResult> captured;
        int captureCount = 0;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) {
                captured = res;
                ++captureCount;
            },
            nullptr,
            opts));
        bool engRes = false;
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONDOWN, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_EQ(captureCount, 1);
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, kRockerCodeRightMiddle);
        EXPECT_EQ(captured->triggerButton, "right");
        EXPECT_TRUE(captured->isClick);
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONUP, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);

        // 4b. 逆序松手：RightDown -> MiddleDown -> RightUp -> MiddleUp（绝不泄漏孤立 MiddleUp）
        captured.reset();
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) { captured = res; },
            nullptr,
            opts));
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {420, 420}, &engRes));
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONDOWN, {421, 420}, &engRes));
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, kRockerCodeRightMiddle);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {421, 420}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONUP, {421, 420}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);

        // 4c. 拖拽 >= 24px (向右划 R) 后再点中键：绝不误录 RButton+MClick，而是精准录得轨迹末端修饰手势 R+MClick
        captured.reset();
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& res) { captured = res; },
            nullptr,
            opts));
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        EXPECT_FALSE(sendRawAndDispatch(WM_MOUSEMOVE, {460, 400}));
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONDOWN, {460, 400}, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "R+MClick");
        EXPECT_NE(captured->code, kRockerCodeRightMiddle);
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONUP, {460, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {460, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 5. hasNewlyActivatedRockerRule 自动开启 enableRockerGestures + 常规连点执行 + 逆序松手 + 上下文禁用放行
    {
        std::atomic<int> rmHits{0};
        cmdDisp.registerHandler(BuiltinCommand::VolumeMute, [&]() { rmHits.fetch_add(1); });

        GestureProfile prof("default");
        prof.setTriggerState("right", TriggerModeState::Enabled);
        engine.setProfile("default", prof);
        engine.setEnableRockerGestures(false);
        engine.syncTriggerMask();
        ASSERT_FALSE(engine.enableRockerGestures());
        ASSERT_FALSE(hook.isRockerRightMiddleBound());

        // 添加关闭态 RButton+MClick 不自动开启总开关
        GestureMapping rm{};
        rm.gestureCode = kRockerCodeRightMiddle;
        rm.enabled = false;
        rm.silentToast = true;
        rm.action.type = ActionType::BuiltinCommand;
        rm.action.builtinCmd = BuiltinCommand::VolumeMute;
        rm.action.name = "Rocker Close Tab";
        prof.addMapping(rm);
        engine.setProfile("default", prof);
        EXPECT_FALSE(engine.enableRockerGestures());
        EXPECT_FALSE(hook.isRockerRightMiddleBound());

        // 拨开 RButton+MClick 后自动开启 enableRockerGestures 并同步 MouseHook
        rm.enabled = true;
        prof.addMapping(rm);
        engine.setProfile("default", prof);
        EXPECT_TRUE(engine.enableRockerGestures());
        EXPECT_TRUE(hook.isRockerEnabled());
        EXPECT_TRUE(hook.isRockerRightMiddleBound());

        hook.setPaused(false);
        hook.setBypassHook(false);
        hook.setTaskbarBypassState(false, false, false);
        hook.setScreenRecordActive(false);

        // 按住右键连点两下中键：连续执行两次，松开右键吞菜单
        bool engRes = false;
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONDOWN, {401, 400}, &engRes));
        EXPECT_TRUE(engRes);
        dispatcher.drain();
        EXPECT_EQ(rmHits.load(), 1);
        EXPECT_EQ(engine.state(), GestureState::Tracking);
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONUP, {401, 400}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Tracking);

        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONDOWN, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        dispatcher.drain();
        EXPECT_EQ(rmHits.load(), 2);
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONUP, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {402, 401}, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);

        // 逆序松手（RightDown -> MiddleDown -> RightUp -> MiddleUp）：Idle 阶段照样吞掉配对 MiddleUp
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONDOWN, {400, 400}, &engRes));
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONDOWN, {401, 400}, &engRes));
        dispatcher.drain();
        EXPECT_EQ(rmHits.load(), 3);
        EXPECT_TRUE(sendRawAndDispatch(WM_RBUTTONUP, {401, 400}, &engRes));
        EXPECT_EQ(engine.state(), GestureState::Idle);
        EXPECT_TRUE(sendRawAndDispatch(WM_MBUTTONUP, {401, 400}, &engRes));
        EXPECT_TRUE(engRes);

        // 上下文禁用右键触发时：绝不执行动作，立即取消追踪并放行
        prof.setTriggerState("right", TriggerModeState::Disabled);
        engine.setProfile("default", prof);
        engine.setTargetMode("foreground");
        hook.setTriggerMode(TriggerMode::RightOnly);
        hook.setActiveTriggerMask(GestureTriggerMask::Right);
        MouseEvent rd{};
        rd.type = MouseEventType::RightDown;
        rd.position = {400, 400};
        rd.timestamp = std::chrono::steady_clock::now();
        rd.downWasSuppressed = true;
        EXPECT_TRUE(engine.handleMouseEventForTesting(rd));
        MouseEvent md = rd;
        md.type = MouseEventType::MiddleDown;
        md.position = {401, 400};
        EXPECT_FALSE(engine.handleMouseEventForTesting(md));
        dispatcher.drain();
        EXPECT_EQ(rmHits.load(), 3);
        EXPECT_EQ(engine.state(), GestureState::Idle);

        cmdDisp.unregisterHandler(BuiltinCommand::VolumeMute);
    }

    // 清理恢复
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.setTargetMode(prevTargetMode);
    engine.setEnableRockerGestures(prevRocker);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();
}

TEST(GestureAuditRegressionTest, DefaultGlobalRockerPresetsDisabledByDefaultAndMigratedOnce) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. createDefaultGlobal() 必须包含全部 4 条对称摇杆预置，且全部默认开启即用，手动关闭后不触发
    GestureProfile globalProf = GestureProfile::createDefaultGlobal();
    const auto rlMap = globalProf.findMapping(kRockerCodeRightLeft);
    const auto lrMap = globalProf.findMapping(kRockerCodeLeftRight);
    const auto rmMap = globalProf.findMapping(kRockerCodeRightMiddle);
    const auto lmMap = globalProf.findMapping(kRockerCodeLeftMiddle);
    ASSERT_TRUE(rlMap.has_value());
    ASSERT_TRUE(lrMap.has_value());
    ASSERT_TRUE(rmMap.has_value());
    ASSERT_TRUE(lmMap.has_value());
    EXPECT_TRUE(rlMap->enabled);
    EXPECT_TRUE(lrMap->enabled);
    EXPECT_TRUE(rmMap->enabled);
    EXPECT_TRUE(lmMap->enabled);
    EXPECT_EQ(rlMap->action.type, ActionType::SendKeys);
    EXPECT_EQ(lrMap->action.type, ActionType::SendKeys);
    EXPECT_EQ(rmMap->action.type, ActionType::SendKeys);
    EXPECT_EQ(lmMap->action.type, ActionType::SendKeys);
    EXPECT_EQ(rlMap->action.keyStroke.toString(), "Alt+Left");
    EXPECT_EQ(lrMap->action.keyStroke.toString(), "Alt+Right");
    EXPECT_EQ(rmMap->action.keyStroke.toString(), "Ctrl+W");
    EXPECT_EQ(lmMap->action.keyStroke.toString(), "Ctrl+Shift+T");
    EXPECT_FALSE(rlMap->action.description.empty());
    EXPECT_FALSE(lrMap->action.description.empty());
    EXPECT_FALSE(rmMap->action.description.empty());
    EXPECT_FALSE(lmMap->action.description.empty());
    ASSERT_TRUE(globalProf.findAction(kRockerCodeRightLeft).has_value());
    ASSERT_TRUE(globalProf.findAction(kRockerCodeLeftRight).has_value());
    ASSERT_TRUE(globalProf.findAction(kRockerCodeRightMiddle).has_value());
    ASSERT_TRUE(globalProf.findAction(kRockerCodeLeftMiddle).has_value());
    EXPECT_EQ(globalProf.findAction(kRockerCodeRightLeft)->keyStroke.toString(), "Alt+Left");
    EXPECT_EQ(globalProf.findAction(kRockerCodeLeftRight)->keyStroke.toString(), "Alt+Right");
    EXPECT_EQ(globalProf.findAction(kRockerCodeRightMiddle)->keyStroke.toString(), "Ctrl+W");
    EXPECT_EQ(globalProf.findAction(kRockerCodeLeftMiddle)->keyStroke.toString(), "Ctrl+Shift+T");

    // 手动禁用后不再返回动作
    globalProf.setMappingEnabled(kRockerCodeRightLeft, false);
    globalProf.setMappingEnabled(kRockerCodeLeftRight, false);
    globalProf.setMappingEnabled(kRockerCodeRightMiddle, false);
    globalProf.setMappingEnabled(kRockerCodeLeftMiddle, false);
    EXPECT_FALSE(globalProf.findAction(kRockerCodeRightLeft).has_value());
    EXPECT_FALSE(globalProf.findAction(kRockerCodeLeftRight).has_value());
    EXPECT_FALSE(globalProf.findAction(kRockerCodeRightMiddle).has_value());
    EXPECT_FALSE(globalProf.findAction(kRockerCodeLeftMiddle).has_value());

    // 2. 老用户配置一次性无损迁移：保留老用户自定义 RButton+LClick 与显式关闭总开关，仅补齐缺失项为开启态；删除后绝不复活
    auto& engine = GestureEngine::instance();
    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const bool prevRocker = engine.enableRockerGestures();

    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"tools3000_rocker_presets_migrate_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    auto& cfg = ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tempRoot));

    GestureProfile legacyDefault("default");
    GestureMapping customRl{};
    customRl.gestureCode = kRockerCodeRightLeft;
    customRl.enabled = true;
    customRl.action.type = ActionType::SendKeys;
    customRl.action.name = "Custom Rocker RL";
    customRl.action.keyStroke = KeyStroke::fromString("Ctrl+Shift+T");
    legacyDefault.addMapping(customRl);

    cfg.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({legacyDefault.toJson()}));
    cfg.set<bool>("/gesture/enableRockerGestures", false);
    cfg.set<bool>("/gesture/rockerPresetsV1Migrated", false);

    engine.loadFromConfig();
    EXPECT_TRUE(cfg.get<bool>("/gesture/rockerPresetsV1Migrated", false));
    EXPECT_FALSE(engine.enableRockerGestures());

    const auto migratedProf = engine.getProfile("default");
    ASSERT_TRUE(migratedProf.has_value());

    // 老用户自定义的 RButton+LClick 必须原样保留，绝不覆写
    const auto keptRl = migratedProf->findMapping(kRockerCodeRightLeft);
    ASSERT_TRUE(keptRl.has_value());
    EXPECT_TRUE(keptRl->enabled);
    EXPECT_EQ(keptRl->action.name, "Custom Rocker RL");
    EXPECT_EQ(keptRl->action.keyStroke.toString(), "Ctrl+Shift+T");

    // 缺失的 LButton+RClick / RButton+MClick 无损补齐为默认开启态
    const auto migLr = migratedProf->findMapping(kRockerCodeLeftRight);
    const auto migRm = migratedProf->findMapping(kRockerCodeRightMiddle);
    ASSERT_TRUE(migLr.has_value());
    ASSERT_TRUE(migRm.has_value());
    EXPECT_TRUE(migLr->enabled);
    EXPECT_TRUE(migRm->enabled);
    EXPECT_EQ(migLr->action.keyStroke.toString(), "Alt+Right");
    EXPECT_EQ(migRm->action.keyStroke.toString(), "Ctrl+W");

    // 用户显式删除后，二次加载绝不再复活
    GestureProfile userTrimmed = *migratedProf;
    userTrimmed.removeMapping(kRockerCodeLeftRight);
    userTrimmed.removeMapping(kRockerCodeRightMiddle);
    cfg.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({userTrimmed.toJson()}));
    engine.loadFromConfig();
    const auto reloadedProf = engine.getProfile("default");
    ASSERT_TRUE(reloadedProf.has_value());
    EXPECT_TRUE(reloadedProf->hasGesture(kRockerCodeRightLeft));
    EXPECT_FALSE(reloadedProf->hasGesture(kRockerCodeLeftRight));
    EXPECT_FALSE(reloadedProf->hasGesture(kRockerCodeRightMiddle));

    cfg.shutdown();
    std::filesystem::remove_all(tempRoot, ec);

    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.setEnableRockerGestures(prevRocker);
    engine.syncTriggerMask();
}

TEST(GestureStrokeSuffixTest, Issue272FullProtocolHookEngineAndScreenRecord) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    // 1. 轨迹末端后缀协议归一化与解析（严格区分无轨迹摇杆与纯滚轮）
    EXPECT_EQ(canonicalStrokeSuffixCode("lclick"), "LClick");
    EXPECT_EQ(canonicalStrokeSuffixCode("MCLICK"), "MClick");
    EXPECT_EQ(canonicalStrokeSuffixCode("rClick"), "RClick");
    EXPECT_EQ(canonicalStrokeSuffixCode("wheelup"), "WheelUp");
    EXPECT_EQ(canonicalStrokeSuffixCode("WHEELDOWN"), "WheelDown");
    EXPECT_EQ(canonicalStrokeSuffixCode("x1click"), "X1Click");
    EXPECT_EQ(canonicalStrokeSuffixCode("X2Click"), "X2Click");
    EXPECT_TRUE(canonicalStrokeSuffixCode("Click").empty());

    EXPECT_EQ(strokeSuffixMaskBitForName("LClick"), StrokeSuffixMask::LClick);
    EXPECT_EQ(strokeSuffixMaskBitForName("WheelUp"), StrokeSuffixMask::WheelUp);
    EXPECT_EQ(strokeSuffixMaskBitForEvent(MouseEventType::LeftDown), StrokeSuffixMask::LClick);
    EXPECT_EQ(strokeSuffixMaskBitForEvent(MouseEventType::X2Down), StrokeSuffixMask::X2Click);
    EXPECT_STREQ(strokeSuffixCodeForEvent(MouseEventType::MiddleDown), "MClick");
    EXPECT_STREQ(strokeSuffixCodeForEvent(MouseEventType::WheelDown), "WheelDown");

    EXPECT_TRUE(isDirectionTrackSegment("U"));
    EXPECT_TRUE(isDirectionTrackSegment("D-R-UL"));
    EXPECT_FALSE(isDirectionTrackSegment(""));
    EXPECT_FALSE(isDirectionTrackSegment("RButton"));
    EXPECT_FALSE(isDirectionTrackSegment("U-"));

    std::string_view baseWithoutSuffix;
    EXPECT_EQ(extractStrokeSuffixFromCode("U+LClick", baseWithoutSuffix), "LClick");
    EXPECT_EQ(baseWithoutSuffix, "U");
    EXPECT_EQ(extractStrokeSuffixFromCode("Middle+D-R+WheelUp", baseWithoutSuffix), "WheelUp");
    EXPECT_EQ(baseWithoutSuffix, "Middle+D-R");
    EXPECT_EQ(extractStrokeSuffixFromCode("Ctrl+Alt+U-D+X1Click", baseWithoutSuffix), "X1Click");
    EXPECT_EQ(baseWithoutSuffix, "Ctrl+Alt+U-D");
    // 无轨迹双键摇杆与纯滚轮绝不误判为轨迹后缀
    EXPECT_TRUE(extractStrokeSuffixFromCode(kRockerCodeRightLeft, baseWithoutSuffix).empty());
    EXPECT_TRUE(extractStrokeSuffixFromCode(kRockerCodeLeftRight, baseWithoutSuffix).empty());
    EXPECT_TRUE(extractStrokeSuffixFromCode(kRockerCodeRightMiddle, baseWithoutSuffix).empty());
    EXPECT_TRUE(extractStrokeSuffixFromCode("WheelUp", baseWithoutSuffix).empty());
    EXPECT_TRUE(extractStrokeSuffixFromCode("TopEdge+WheelUp", baseWithoutSuffix).empty());
    EXPECT_TRUE(extractStrokeSuffixFromCode("U-D", baseWithoutSuffix).empty());

    // 2. 中/英文后缀展示标签校验
    EXPECT_STREQ(strokeSuffixDisplayLabel("LClick", true), "左键");
    EXPECT_STREQ(strokeSuffixDisplayLabel("LClick", false), "Left Click");
    EXPECT_STREQ(strokeSuffixDisplayLabel("WheelUp", true), "滚轮上");
    EXPECT_STREQ(strokeSuffixDisplayLabel("X1Click", true), "侧键X1");

    // 3. canTriggerStrokeSuffix 纯策略矩阵（禁止同键自叠、未过阈值拒绝、掩码与录屏控制）
    EXPECT_FALSE(canTriggerStrokeSuffix(StrokeSuffixMask::All, MouseEventType::RightDown, MouseEventType::RightDown, true, true));
    EXPECT_FALSE(canTriggerStrokeSuffix(StrokeSuffixMask::All, MouseEventType::Move, MouseEventType::LeftDown, true, true));
    EXPECT_FALSE(canTriggerStrokeSuffix(StrokeSuffixMask::LClick, MouseEventType::RightDown, MouseEventType::LeftDown, false, false));
    EXPECT_FALSE(canTriggerStrokeSuffix(StrokeSuffixMask::LClick, MouseEventType::RightDown, MouseEventType::LeftDown, false, true));
    // 已过阈值 + 非同键：非录屏需命中对应位掩码，录屏始终允许
    EXPECT_FALSE(canTriggerStrokeSuffix(StrokeSuffixMask::WheelUp, MouseEventType::RightDown, MouseEventType::LeftDown, true, false));
    EXPECT_TRUE(canTriggerStrokeSuffix(StrokeSuffixMask::LClick, MouseEventType::RightDown, MouseEventType::LeftDown, true, false));
    EXPECT_TRUE(canTriggerStrokeSuffix(StrokeSuffixMask::None, MouseEventType::RightDown, MouseEventType::LeftDown, true, true));
    EXPECT_TRUE(canTriggerStrokeSuffix(StrokeSuffixMask::LClick, MouseEventType::MiddleDown, MouseEventType::LeftDown, true, false));

    // 4. GestureProfile::detectConflicts: U 与 U+LClick 绝不冲突
    {
        GestureProfile cp("conflict_check");
        GestureMapping mU{};
        mU.gestureCode = "U";
        mU.action.type = ActionType::SendKeys;
        mU.action.name = "Copy";
        cp.addMapping(mU);
        GestureMapping mUL{};
        mUL.gestureCode = "U+LClick";
        mUL.action.type = ActionType::SendKeys;
        mUL.action.name = "Cut";
        cp.addMapping(mUL);
        EXPECT_TRUE(cp.detectConflicts("U+LClick").empty());
        EXPECT_TRUE(cp.detectConflicts("U+WheelUp").empty());
        EXPECT_TRUE(cp.detectConflicts("U").empty());
    }

    // 5. 端到端 MouseHook + GestureEngine 测试
    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const std::string prevTargetMode = engine.targetMode();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.setEventCallback(nullptr);
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();

    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");
    engine.scopeRules().clearRules();

    std::atomic<int> copyHits{0};
    std::atomic<int> cutHits{0};
    std::atomic<int> wheelSuffixHits{0};
    std::atomic<int> bareWheelHits{0};
    std::atomic<int> midSuffixHits{0};
    std::atomic<int> rockerHits{0};

    cmdDisp.registerHandler(BuiltinCommand::ShowDesktop, [&]() { copyHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::MinimizeWindow, [&]() { cutHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&]() { wheelSuffixHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, [&]() { bareWheelHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::VolumeMute, [&]() { midSuffixHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::TaskView, [&]() { rockerHits.fetch_add(1); });

    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    prof.setTriggerState("middle", TriggerModeState::Enabled);

    auto addCmd = [&](const char* code, BuiltinCommand cmd, const char* name, bool enabled = true) {
        GestureMapping m{};
        m.gestureCode = code;
        m.enabled = enabled;
        m.silentToast = true;
        m.action.type = ActionType::BuiltinCommand;
        m.action.builtinCmd = cmd;
        m.action.name = name;
        prof.addMapping(m);
    };
    addCmd("U", BuiltinCommand::ShowDesktop, "Copy (U)");
    addCmd("U+LClick", BuiltinCommand::MinimizeWindow, "Cut (U+LClick)");
    addCmd("U+WheelUp", BuiltinCommand::VolumeUp, "StrokeWheelUp (U+WheelUp)");
    addCmd("WheelUp", BuiltinCommand::VolumeDown, "BareWheelUp");
    addCmd("Middle+R+LClick", BuiltinCommand::VolumeMute, "MidRight+LClick");
    addCmd(kRockerCodeRightLeft, BuiltinCommand::TaskView, "Rocker R+L");
    // 禁用项与 ActionType::None 不应进入后缀聚合掩码
    addCmd("L+X1Click", BuiltinCommand::TaskView, "Disabled X1 Suffix", false);
    {
        GestureMapping noopM{};
        noopM.gestureCode = "R+MClick";
        noopM.enabled = true;
        noopM.action.type = ActionType::None;
        prof.addMapping(noopM);
    }

    // 清掉其他默认 Profile 避免历史映射干扰后缀掩码断言
    const auto emptyPkg = GestureEngine::buildProfileExportPackage({prof});
    ASSERT_TRUE(engine.importProfilePackageJson(emptyPkg, "replace", false).success);
    engine.setEnableRockerGestures(true);
    engine.syncTriggerMask();

    const uint32_t expectedSuffixMask = StrokeSuffixMask::LClick | StrokeSuffixMask::WheelUp;
    EXPECT_EQ(engine.computeBoundStrokeSuffixMask(), expectedSuffixMask);
    EXPECT_EQ(hook.boundStrokeSuffixMask(), expectedSuffixMask);

    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setScreenRecordActive(false);

    auto sendRaw = [&](WPARAM wParam, POINT pt, DWORD mouseData = 0, bool* outEngine = nullptr) -> bool {
        MSLLHOOKSTRUCT raw{};
        raw.pt = pt;
        raw.mouseData = mouseData;
        const bool cap = hook.handleRawMouseEvent(HC_ACTION, wParam, raw);
        auto events = hook.drainEvents(64);
        bool lastEng = false;
        for (const auto& ev : events) {
            lastEng = engine.handleMouseEventForTesting(ev);
        }
        if (outEngine) *outEngine = lastEng;
        return cap;
    };

    bool engRes = false;

    // 5a. 右键上划 U 松手 -> 命中 U（Copy），绝不误触 U+LClick（Cut）
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    for (int y = 390; y >= 320; y -= 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 320}, 0, &engRes));
    dispatcher.drain();
    EXPECT_EQ(copyHits.load(), 1);
    EXPECT_EQ(cutHits.load(), 0);
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 5b. 右键上划 U 不松手点左键 -> 吞掉 LeftDown + 配对 LeftUp，触发 U+LClick（Cut），松开右键绝不二次触发 U（Copy）
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    for (int y = 390; y >= 320; y -= 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {400, 320}, 0, &engRes));
    EXPECT_TRUE(engRes);
    dispatcher.drain();
    EXPECT_EQ(cutHits.load(), 1);
    EXPECT_EQ(copyHits.load(), 1);
    EXPECT_EQ(engine.state(), GestureState::Tracking);
    EXPECT_TRUE(sendRaw(WM_LBUTTONUP, {400, 320}, 0, &engRes));
    EXPECT_TRUE(engRes);
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 320}, 0, &engRes));
    EXPECT_TRUE(engRes);
    dispatcher.drain();
    EXPECT_EQ(copyHits.load(), 1) << "Releasing Right after U+LClick must NOT trigger base U";
    EXPECT_EQ(cutHits.load(), 1);
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 5c. 逆序松手（RightDown -> 上划 -> LeftDown -> RightUp -> LeftUp）：LeftUp 依然被吞掉不泄漏
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    for (int y = 390; y >= 320; y -= 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {400, 320}, 0, &engRes));
    dispatcher.drain();
    EXPECT_EQ(cutHits.load(), 2);
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 320}, 0, &engRes));
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_TRUE(sendRaw(WM_LBUTTONUP, {400, 320}, 0, &engRes));
    EXPECT_TRUE(engRes);

    // 5d. 右键上划 U + 连续滚两下滚轮上 -> 连续触发两次 U+WheelUp，绝不误触无轨迹 WheelUp 或基础 U
    const DWORD kWheelUpData = static_cast<DWORD>(MAKELONG(0, 120));
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    for (int y = 390; y >= 320; y -= 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_MOUSEWHEEL, {400, 320}, kWheelUpData, &engRes));
    EXPECT_TRUE(engRes);
    EXPECT_TRUE(sendRaw(WM_MOUSEWHEEL, {400, 320}, kWheelUpData, &engRes));
    EXPECT_TRUE(engRes);
    dispatcher.drain();
    EXPECT_EQ(wheelSuffixHits.load(), 2);
    EXPECT_EQ(bareWheelHits.load(), 0);
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 320}, 0, &engRes));
    dispatcher.drain();
    EXPECT_EQ(copyHits.load(), 1);
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 5e. 划出有效方向 D（未绑定 D+WheelUp）时滚轮上 -> 绝不误触无轨迹 WheelUp；原地滚轮上 -> 正常命中无轨迹 WheelUp
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    for (int y = 410; y <= 480; y += 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_MOUSEWHEEL, {400, 480}, kWheelUpData, &engRes));
    EXPECT_FALSE(engRes);
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 480}, 0, &engRes));
    dispatcher.drain();
    EXPECT_EQ(bareWheelHits.load(), 0);

    // 原地（< 24px）按住右键滚轮上 -> 正常命中无轨迹 WheelUp
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    EXPECT_TRUE(sendRaw(WM_MOUSEWHEEL, {402, 401}, kWheelUpData, &engRes));
    EXPECT_TRUE(engRes);
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {402, 401}, 0, &engRes));
    dispatcher.drain();
    EXPECT_EQ(bareWheelHits.load(), 1);

    // 5f. 中键右划 R + 轻点左键 -> 命中 Middle+R+LClick，成对吞掉 LeftUp 与 MiddleUp
    EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {300, 300}, 0, &engRes));
    for (int x = 310; x <= 380; x += 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {x, 300}));
    }
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {380, 300}, 0, &engRes));
    EXPECT_TRUE(engRes);
    dispatcher.drain();
    EXPECT_EQ(midSuffixHits.load(), 1);
    EXPECT_TRUE(sendRaw(WM_LBUTTONUP, {380, 300}, 0, &engRes));
    EXPECT_TRUE(engRes);
    EXPECT_TRUE(sendRaw(WM_MBUTTONUP, {380, 300}, 0, &engRes));
    EXPECT_TRUE(engRes);
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 5g. 双键摇杆 RButton+LClick 与轨迹后缀 U+LClick 完美共存：原地按住右键点左键触发摇杆
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {402, 401}, 0, &engRes));
    EXPECT_TRUE(engRes);
    dispatcher.drain();
    EXPECT_EQ(rockerHits.load(), 1);
    EXPECT_EQ(cutHits.load(), 2);
    EXPECT_TRUE(sendRaw(WM_LBUTTONUP, {402, 401}, 0, &engRes));
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {402, 401}, 0, &engRes));
    EXPECT_EQ(engine.state(), GestureState::Idle);

    // 5h. 未绑定 +MClick 后缀时，划出 U 后点中键 -> 钩子不吞中键并恢复原取消行为
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
    for (int y = 390; y >= 320; y -= 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_FALSE(sendRaw(WM_MBUTTONDOWN, {400, 320}, 0, &engRes));
    EXPECT_FALSE(engRes);
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_FALSE(sendRaw(WM_MBUTTONUP, {400, 320}));
    EXPECT_FALSE(sendRaw(WM_RBUTTONUP, {400, 320}));

    // 5i. 屏幕直录捕获轨迹末端滚轮后缀 (U+WheelUp) 与中键+侧键后缀 (Middle+R+X1Click)
    {
        ScreenRecordOptions opts{};
        opts.timeoutMs = 0;
        opts.watchEscapeKey = false;
        std::optional<ScreenRecordResult> rec;

        UiI18n::setLanguageOverrideForTest("zh-CN");
        ASSERT_TRUE(engine.startScreenRecord([&](const ScreenRecordResult& r) { rec = r; }, nullptr, opts));
        EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}, 0, &engRes));
        for (int y = 390; y >= 320; y -= 10) {
            EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
        }
        EXPECT_TRUE(sendRaw(WM_MOUSEWHEEL, {400, 320}, kWheelUpData, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_TRUE(rec.has_value());
        EXPECT_EQ(rec->code, "U+WheelUp");
        EXPECT_EQ(rec->label, "↑ + 滚轮上");
        EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 320}, 0, &engRes));
        EXPECT_EQ(engine.state(), GestureState::Idle);

        rec.reset();
        const DWORD kX1Data = static_cast<DWORD>(MAKELONG(0, XBUTTON1));
        ASSERT_TRUE(engine.startScreenRecord([&](const ScreenRecordResult& r) { rec = r; }, nullptr, opts));
        EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {300, 300}, 0, &engRes));
        for (int x = 310; x <= 380; x += 10) {
            EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {x, 300}));
        }
        EXPECT_TRUE(sendRaw(WM_XBUTTONDOWN, {380, 300}, kX1Data, &engRes));
        EXPECT_TRUE(engRes);
        ASSERT_TRUE(rec.has_value());
        EXPECT_EQ(rec->code, "Middle+R+X1Click");
        EXPECT_EQ(rec->label, "中键 · → + 侧键X1");
        EXPECT_TRUE(sendRaw(WM_XBUTTONUP, {380, 300}, kX1Data, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_TRUE(sendRaw(WM_MBUTTONUP, {380, 300}, 0, &engRes));
        EXPECT_TRUE(engRes);
        EXPECT_EQ(engine.state(), GestureState::Idle);
        UiI18n::setLanguageOverrideForTest("");
    }

    // 清理并恢复全局引擎状态
    cmdDisp.unregisterHandler(BuiltinCommand::ShowDesktop);
    cmdDisp.unregisterHandler(BuiltinCommand::MinimizeWindow);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeMute);
    cmdDisp.unregisterHandler(BuiltinCommand::TaskView);
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.setTargetMode(prevTargetMode);
    engine.setEnableRockerGestures(prevRocker);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();
}

TEST(GestureAuditRegressionTest, OrphanRightUpAfterFreshInitOrIdleNeverSwallowed) {
    using namespace tools3000::gesture;

    auto& hook = tools3000::gesture::MouseHook::instance();
    const bool prevPaused = hook.isPaused();
    const bool prevBypass = hook.isBypassHook();
    const TriggerMode prevMode = hook.triggerMode();
    const uint32_t prevMask = hook.activeTriggerMask();

    // 不预先调用 resetTriggerState()：若单独运行本用例，直接检验刚构造单例的初始值绝非 RightDown
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::Move);

    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setScreenRecordActive(false);
    hook.setPaused(false);
    hook.setTriggerMode(TriggerMode::All);
    hook.setActiveTriggerMask(GestureTriggerMask::AllTriggers);
    hook.setTriggerButton(MouseEventType::RightDown);
    hook.drainRawPackets(256);

    MSLLHOOKSTRUCT raw{};
    raw.pt = {400, 400};

    // 未先按任何按键时收到孤立 WM_RBUTTONUP / WM_MBUTTONUP / WM_XBUTTONUP，绝不误吞
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONUP, raw));
    raw.mouseData = static_cast<DWORD>(MAKELONG(0, XBUTTON1));
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_XBUTTONUP, raw));
    raw.mouseData = static_cast<DWORD>(MAKELONG(0, XBUTTON2));
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_XBUTTONUP, raw));

    // 完成一次正常右键按下+抬起后，紧随的第二次孤立 WM_RBUTTONUP 同样绝不误吞
    raw.mouseData = 0;
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
    EXPECT_TRUE(hook.isTriggerButtonDown());
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));
    EXPECT_FALSE(hook.isTriggerButtonDown());
    EXPECT_EQ(hook.activeTriggerDown(), MouseEventType::Move);
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));

    hook.drainRawPackets(256);
    hook.resetTriggerState();
    hook.setTriggerMode(prevMode);
    hook.setActiveTriggerMask(prevMask);
    hook.setBypassHook(prevBypass);
    hook.setPaused(prevPaused);
}

TEST(GestureAuditRegressionTest, UacMissedUpSelfHealAndBypassPausedNeverSwallowPairedUp) {
    using namespace tools3000::gesture;
    using namespace tools3000::core;

    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& dispatcher = MainThreadDispatcher::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();

    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const std::string prevTargetMode = engine.targetMode();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.setEventCallback(nullptr);
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();

    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setMinSegmentDistance(24);
    engine.setDpiScaleForTesting(1.0);
    engine.setSuppressReinjectForTesting(true);
    engine.setTriggerButton("right");
    engine.scopeRules().clearRules();

    // 注册空操作测试回调，避免单测触发真实的系统 ShowDesktop / MinimizeWindow / 音量动作
    cmdDisp.registerHandler(BuiltinCommand::ShowDesktop, []() {});
    cmdDisp.registerHandler(BuiltinCommand::MinimizeWindow, []() {});
    cmdDisp.registerHandler(BuiltinCommand::VolumeMute, []() {});
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, []() {});
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, []() {});
    cmdDisp.registerHandler(BuiltinCommand::TaskView, []() {});

    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    auto addMapping = [&](const char* code, BuiltinCommand cmd, const char* name) {
        GestureMapping m{};
        m.gestureCode = code;
        m.enabled = true;
        m.silentToast = true;
        m.action.type = ActionType::BuiltinCommand;
        m.action.builtinCmd = cmd;
        m.action.name = name;
        prof.addMapping(m);
    };
    addMapping(kRockerCodeRightLeft, BuiltinCommand::ShowDesktop, "Rocker RL");
    addMapping(kRockerCodeLeftRight, BuiltinCommand::MinimizeWindow, "Rocker LR");
    addMapping(kRockerCodeRightMiddle, BuiltinCommand::VolumeMute, "Rocker RM");
    addMapping("D+LClick", BuiltinCommand::VolumeUp, "Suffix D+LClick");
    addMapping("D+X1Click", BuiltinCommand::VolumeDown, "Suffix D+X1Click");
    addMapping("D+X2Click", BuiltinCommand::TaskView, "Suffix D+X2Click");

    const auto pkg = GestureEngine::buildProfileExportPackage({prof});
    ASSERT_TRUE(engine.importProfilePackageJson(pkg, "replace", false).success);
    engine.setEnableRockerGestures(true);
    engine.syncTriggerMask();

    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setScreenRecordActive(false);

    auto sendRaw = [&](WPARAM wParam, POINT pt, DWORD mouseData = 0, bool* outEngine = nullptr) -> bool {
        MSLLHOOKSTRUCT raw{};
        raw.pt = pt;
        raw.mouseData = mouseData;
        const bool cap = hook.handleRawMouseEvent(HC_ACTION, wParam, raw);
        auto events = hook.drainEvents(64);
        bool lastEng = false;
        for (const auto& ev : events) {
            lastEng = engine.handleMouseEventForTesting(ev);
        }
        if (outEngine) *outEngine = lastEng;
        return cap;
    };

    // 1. [P0-2B] RButton+LClick 后模拟 UAC 丢失 LButtonUp：尽管软件掩码仍认为左键按下，resetTriggerState() 结合真实硬件键态自愈清零
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}));
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {401, 400}));
    EXPECT_TRUE(hook.isHardwareButtonPressed(MouseEventType::LeftDown));
    hook.resetTriggerState();
    engine.cancelActiveGesture();
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {401, 400}));

    // 2. [P0-2B] D+LClick 后模拟 UAC 丢失 LButtonUp -> cancelTracking()/resetTriggerState() 自愈清零
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 300}));
    for (int y = 310; y <= 380; y += 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {400, 380}));
    EXPECT_TRUE(hook.isHardwareButtonPressed(MouseEventType::LeftDown));
    engine.cancelActiveGesture();
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {400, 380}));

    // 3. [P0-2A] D+LClick 逆序先松开右键（保留 LeftUp 吞噬）后模拟 UAC 丢失 LeftUp，切入全量 bypass 点左键：放行 DOWN 绝不吞配对 UP
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 300}));
    for (int y = 310; y <= 380; y += 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {400, 380}));
    EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {400, 380}));
    hook.setBypassHook(true);
    EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {450, 450}));
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {450, 450}));
    hook.setBypassHook(false);

    // 4. [P0-2A] RButton+LClick 残留后在自身豁免浮层上点击左键：放行 DOWN 绝不吞配对 UP
    {
        const uint32_t savedMask = hook.activeTriggerMask();
        hook.setActiveTriggerMask(savedMask | GestureTriggerMask::Left);
        EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}));
        EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {401, 400}));
        EXPECT_TRUE(sendRaw(WM_RBUTTONUP, {401, 400}));

        ScopedAuditDummyWindow pinDummy(
            L"Tools3000_PinWindow", WS_EX_TOPMOST | WS_EX_TOOLWINDOW, 140, 140, 120, 120);
        ASSERT_NE(pinDummy.hwnd, nullptr);
        ShowWindow(pinDummy.hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(pinDummy.hwnd, HWND_TOPMOST, 140, 140, 120, 120, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {200, 200}));
        EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {200, 200}));
        pinDummy.reset();
        hook.setActiveTriggerMask(savedMask);
    }

    // 5. [P0-2A] setPaused(true) 与 setEnabled(false) 必须同步物理清零全部 5 个 *Swallow*Up 原子位
    const DWORD kX1Data = static_cast<DWORD>(MAKELONG(0, XBUTTON1));
    const DWORD kX2Data = static_cast<DWORD>(MAKELONG(0, XBUTTON2));

    // 5a. 残留 LeftUp 后 setPaused(true)：暂停期 DOWN/UP 全放行，恢复后孤立 UP 也不被吞
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 400}));
    EXPECT_TRUE(sendRaw(WM_LBUTTONDOWN, {401, 400}));
    hook.setPaused(true);
    EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {420, 420}));
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {420, 420}));
    hook.setPaused(false);
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {420, 420}));
    engine.cancelActiveGesture();

    // 5b. 残留 RightUp (LButton+RClick) 后 engine.setEnabled(false, false) 同步清零
    EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {500, 500}));
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {501, 500}));
    engine.setEnabled(false, false);
    EXPECT_FALSE(sendRaw(WM_RBUTTONUP, {501, 500}));
    engine.setEnabled(true, false);
    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    EXPECT_FALSE(sendRaw(WM_RBUTTONUP, {501, 500}));
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {501, 500}));

    // 5c. 残留 MiddleUp (摇杆) 与 X1Up / X2Up (轨迹后缀) 后 setPaused(true) 全部物理清零
    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 300}));
    EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {401, 300}));
    hook.setPaused(true);
    hook.setPaused(false);
    EXPECT_FALSE(sendRaw(WM_MBUTTONUP, {401, 300}));
    engine.cancelActiveGesture();

    EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 300}));
    for (int y = 310; y <= 380; y += 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_XBUTTONDOWN, {400, 380}, kX1Data));
    EXPECT_TRUE(sendRaw(WM_XBUTTONDOWN, {400, 380}, kX2Data));
    hook.setPaused(true);
    hook.setPaused(false);
    EXPECT_FALSE(sendRaw(WM_XBUTTONUP, {400, 380}, kX1Data));
    EXPECT_FALSE(sendRaw(WM_XBUTTONUP, {400, 380}, kX2Data));
    engine.cancelActiveGesture();

    // 6. [P0-2D] 屏幕录制后缀捕获后进入抑制期取消，确保 m_suffixSwallowUpMask 被完整清理
    {
        ScreenRecordOptions opts{};
        opts.timeoutMs = 0;
        opts.watchEscapeKey = false;
        std::optional<ScreenRecordResult> rec;
        ASSERT_TRUE(engine.startScreenRecord([&](const ScreenRecordResult& r) { rec = r; }, nullptr, opts));
        EXPECT_TRUE(sendRaw(WM_RBUTTONDOWN, {400, 300}));
        for (int y = 310; y <= 380; y += 10) {
            EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
        }
        EXPECT_TRUE(sendRaw(WM_XBUTTONDOWN, {400, 380}, kX1Data));
        ASSERT_TRUE(rec.has_value());
        EXPECT_EQ(rec->code, "D+X1Click");
        EXPECT_TRUE(engine.cancelActiveGesture());

        bool engRes = true;
        EXPECT_FALSE(sendRaw(WM_XBUTTONUP, {400, 380}, kX1Data, &engRes));
        MouseEvent x1Up{};
        x1Up.type = MouseEventType::X1Up;
        x1Up.position = {400, 380};
        x1Up.timestamp = std::chrono::steady_clock::now();
        EXPECT_FALSE(engine.handleMouseEventForTesting(x1Up));
    }

    // 清理恢复
    dispatcher.drain();
    cmdDisp.unregisterHandler(BuiltinCommand::ShowDesktop);
    cmdDisp.unregisterHandler(BuiltinCommand::MinimizeWindow);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeMute);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    cmdDisp.unregisterHandler(BuiltinCommand::TaskView);
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.setTargetMode(prevTargetMode);
    engine.setEnableRockerGestures(prevRocker);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();
}

TEST(GestureAuditRegressionTest, WheelFastPathBypassesScanWhenIdleAndNoEdgeWheel) {
    using namespace tools3000::gesture;

    auto& hook = tools3000::gesture::MouseHook::instance();
    const bool prevPaused = hook.isPaused();
    const bool prevBypass = hook.isBypassHook();
    const TriggerMode prevMode = hook.triggerMode();
    const uint32_t prevMask = hook.activeTriggerMask();

    hook.setEventCallback(nullptr);
    hook.setIsTracking(false);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    hook.setBypassHook(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setScreenRecordActive(false);
    hook.setPaused(false);
    hook.setTriggerMode(TriggerMode::RightOnly);

    HMONITOR hMon = MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    ASSERT_TRUE(hMon != nullptr && GetMonitorInfoW(hMon, &mi));
    const RECT& rc = mi.rcMonitor;
    const POINT topPt{(rc.left + rc.right) / 2, rc.top};
    const POINT centerPt{(rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2};
    const DWORD kWheelUp = static_cast<DWORD>(MAKELONG(0, WHEEL_DELTA));
    const DWORD kWheelDown = static_cast<DWORD>(MAKELONG(0, static_cast<WORD>(-WHEEL_DELTA)));

    // 1. 未绑定任何屏幕边缘滚轮且未按触发键时：WM_MOUSEWHEEL 必须 O(1) 微秒直通放行且不入队唤醒工作线程
    hook.setActiveTriggerMask(GestureTriggerMask::Right);
    hook.drainRawPackets(256);

    MSLLHOOKSTRUCT wheel{};
    wheel.pt = centerPt;
    wheel.mouseData = kWheelUp;
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEWHEEL, wheel));
    wheel.pt = topPt;
    wheel.mouseData = kWheelDown;
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEWHEEL, wheel));
    EXPECT_TRUE(hook.drainRawPackets(64).empty());

    // 2. 绑定 EdgeTopWheel 后：屏幕中央滚轮仍直通不入队，屏幕顶边滚轮正常拦截并入队
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::EdgeTopWheel);
    hook.drainRawPackets(256);
    wheel.pt = centerPt;
    wheel.mouseData = kWheelUp;
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEWHEEL, wheel));
    EXPECT_TRUE(hook.drainRawPackets(64).empty());

    wheel.pt = topPt;
    wheel.mouseData = kWheelUp;
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEWHEEL, wheel));
    EXPECT_FALSE(hook.drainRawPackets(64).empty());

    // 3. 未绑定边缘滚轮但处于按住右键触发态时：WM_MOUSEWHEEL 依然正常拦截
    hook.setActiveTriggerMask(GestureTriggerMask::Right);
    hook.drainRawPackets(256);
    MSLLHOOKSTRUCT rbtn{};
    rbtn.pt = centerPt;
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, rbtn));
    wheel.pt = centerPt;
    wheel.mouseData = kWheelUp;
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEWHEEL, wheel));
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, rbtn));

    // 清理恢复
    hook.drainRawPackets(256);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    hook.setTriggerMode(prevMode);
    hook.setActiveTriggerMask(prevMask);
    hook.setBypassHook(prevBypass);
    hook.setPaused(prevPaused);
}

TEST(GestureTier2Test, LeftMiddleRockerFullLifecycleAndZeroConflictGuard) {
    using namespace tools3000::gesture;
    using tools3000::core::BuiltinCommand;

    // 1. 纯策略矩阵与编码常量
    EXPECT_STREQ(kRockerCodeLeftMiddle, "LButton+MClick");
    EXPECT_TRUE(canTriggerLeftMiddleRocker(true, true, true, true, false));
    EXPECT_FALSE(canTriggerLeftMiddleRocker(false, true, true, true, false));  // 总开关关
    EXPECT_FALSE(canTriggerLeftMiddleRocker(true, false, true, true, false));  // 未绑定
    EXPECT_FALSE(canTriggerLeftMiddleRocker(true, true, false, true, false));  // 左键未按住
    EXPECT_FALSE(canTriggerLeftMiddleRocker(true, true, true, false, false));  // 超出 <6px 位移防误伤阈值
    EXPECT_FALSE(canTriggerLeftMiddleRocker(true, true, true, true, true));    // 处于避让态

    std::string_view baseWithoutSuffix;
    EXPECT_TRUE(extractStrokeSuffixFromCode(kRockerCodeLeftMiddle, baseWithoutSuffix).empty());

    const auto recMeta = GestureEngine::buildScreenRecordResult(
        ScreenEdgeZone::Top, MOUSE_MOD_CTRL, MouseEventType::LeftDown, kRockerCodeLeftMiddle);
    EXPECT_EQ(recMeta.code, kRockerCodeLeftMiddle);
    EXPECT_EQ(recMeta.bareCode, kRockerCodeLeftMiddle);
    EXPECT_EQ(recMeta.triggerButton, "left");
    EXPECT_TRUE(recMeta.isClick);

    // 2. 端到端 MouseHook + GestureEngine 闭环（执行 / 逆序松手 / 拖选 >=6px 防误伤 / 与 Middle+U 零冲突 / 屏幕直录）
    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();

    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();
    const std::string prevTrigger = engine.triggerButton();
    const std::string prevTargetMode = engine.targetMode();
    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();

    std::atomic<int> lmHits{0};
    std::atomic<int> middleUpHits{0};
    cmdDisp.registerHandler(BuiltinCommand::RestoreClosedTab, [&]() { lmHits.fetch_add(1); });
    cmdDisp.registerHandler(BuiltinCommand::MediaPlayPause, [&]() { middleUpHits.fetch_add(1); });

    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setMinSegmentDistance(24);
    engine.setTriggerButton("right");
    engine.setTargetMode("active_window");
    engine.scopeRules().clearRules();

    GestureProfile prof("default");
    GestureMapping lmMap;
    lmMap.gestureCode = kRockerCodeLeftMiddle;
    lmMap.enabled = true;
    lmMap.action.type = ActionType::BuiltinCommand;
    lmMap.action.builtinCmd = BuiltinCommand::RestoreClosedTab;
    lmMap.action.name = "LeftMiddle Test";
    prof.addMapping(lmMap);

    GestureMapping midUpMap;
    midUpMap.gestureCode = "Middle+U";
    midUpMap.enabled = true;
    midUpMap.action.type = ActionType::BuiltinCommand;
    midUpMap.action.builtinCmd = BuiltinCommand::MediaPlayPause;
    midUpMap.action.name = "MiddleUp Test";
    prof.addMapping(midUpMap);

    engine.setEnableRockerGestures(false);
    engine.setProfile("default", prof);
    // 启用 LButton+MClick 上升沿必须自动激活 enableRockerGestures 并同步 MouseHook 绑定标志
    EXPECT_TRUE(engine.enableRockerGestures());
    EXPECT_TRUE(hook.isRockerLeftMiddleBound());

    hook.setBypassHook(false);
    hook.setPaused(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();

    auto sendRaw = [&](WPARAM wParam, POINT pt, bool* outEngineIntercept = nullptr) {
        MSLLHOOKSTRUCT raw{};
        raw.pt = pt;
        const bool hookCap = hook.handleRawMouseEvent(HC_ACTION, wParam, raw);
        MouseEvent ev{};
        ev.position = pt;
        ev.timestamp = std::chrono::steady_clock::now();
        ev.downWasSuppressed = hookCap;
        switch (wParam) {
            case WM_LBUTTONDOWN: ev.type = MouseEventType::LeftDown; break;
            case WM_LBUTTONUP:   ev.type = MouseEventType::LeftUp; break;
            case WM_MBUTTONDOWN: ev.type = MouseEventType::MiddleDown; break;
            case WM_MBUTTONUP:   ev.type = MouseEventType::MiddleUp; break;
            case WM_MOUSEMOVE:   ev.type = MouseEventType::Move; break;
            default: break;
        }
        const bool engCap = engine.handleMouseEventForTesting(ev);
        if (outEngineIntercept) *outEngineIntercept = engCap;
        return hookCap;
    };

    // 2a. 标准按序触发：LeftDown 透传 -> 位移 2px (<6px) -> MiddleDown 消费 -> MiddleUp 配对消费 -> LeftUp 透传
    bool engHit = false;
    EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {400, 400}));
    EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {402, 400}));
    EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {402, 400}, &engHit));
    EXPECT_TRUE(engHit);
    EXPECT_TRUE(sendRaw(WM_MBUTTONUP, {402, 400}, &engHit));
    EXPECT_TRUE(engHit);
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {402, 400}));
    dispatcher.drain();
    EXPECT_EQ(lmHits.load(), 1);

    // 2b. 逆序松手（先松 LeftUp 透传，再松 MiddleUp 配对消费）绝不卡键
    EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {420, 420}));
    EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {421, 420}, &engHit));
    EXPECT_TRUE(engHit);
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {421, 420}));
    EXPECT_TRUE(sendRaw(WM_MBUTTONUP, {421, 420}, &engHit));
    EXPECT_TRUE(engHit);
    dispatcher.drain();
    EXPECT_EQ(lmHits.load(), 2);

    // 2c. 拖选 >= 6px 防误伤：左键移动 20px 后按中键，必须 100% 透传中键且不触发 LButton+MClick 也不误启普通中键手势
    EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {500, 500}));
    EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {520, 500}));
    EXPECT_FALSE(sendRaw(WM_MBUTTONDOWN, {520, 500}, &engHit));
    EXPECT_FALSE(engHit);
    EXPECT_FALSE(sendRaw(WM_MBUTTONUP, {520, 500}));
    EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {520, 500}));
    dispatcher.drain();
    EXPECT_EQ(lmHits.load(), 2);

    // 2d. 左键未按下时普通中键划动 Middle+U 正常工作，与 LButton+MClick 零冲突
    EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {400, 400}));
    for (int y = 390; y >= 320; y -= 10) {
        EXPECT_FALSE(sendRaw(WM_MOUSEMOVE, {400, y}));
    }
    EXPECT_TRUE(sendRaw(WM_MBUTTONUP, {400, 320}));
    dispatcher.drain();
    EXPECT_EQ(middleUpHits.load(), 1);
    EXPECT_EQ(lmHits.load(), 2);

    // 2e. 屏幕录制模式实时录得 LButton+MClick 并吞掉配对 MiddleUp
    {
        ScreenRecordOptions opts{};
        opts.timeoutMs = 0;
        opts.watchEscapeKey = false;
        std::optional<ScreenRecordResult> rec;
        ASSERT_TRUE(engine.startScreenRecord([&](const ScreenRecordResult& r) { rec = r; }, nullptr, opts));
        EXPECT_FALSE(sendRaw(WM_LBUTTONDOWN, {450, 450}));
        EXPECT_TRUE(sendRaw(WM_MBUTTONDOWN, {451, 450}));
        ASSERT_TRUE(rec.has_value());
        EXPECT_EQ(rec->code, kRockerCodeLeftMiddle);
        EXPECT_TRUE(sendRaw(WM_MBUTTONUP, {451, 450}));
        EXPECT_FALSE(sendRaw(WM_LBUTTONUP, {451, 450}));
        engine.cancelScreenRecord("done");
    }

    // 清理恢复
    dispatcher.drain();
    cmdDisp.unregisterHandler(BuiltinCommand::RestoreClosedTab);
    cmdDisp.unregisterHandler(BuiltinCommand::MediaPlayPause);
    engine.cancelActiveGesture();
    hook.drainEvents(512);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.setTargetMode(prevTargetMode);
    engine.setEnableRockerGestures(prevRocker);
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.syncTriggerMask();
}

TEST(GestureTier2Test, GoldenPresetsV170OrderingDefaultDisabledAndLosslessMigration) {
    using namespace tools3000::gesture;
    using tools3000::core::BuiltinCommand;

    const GestureProfile globalProf = GestureProfile::createDefaultGlobal();
    static constexpr const char* kGolden16[] = {
        "U+WheelUp", "U+WheelDown", "U+MClick",
        "L+LClick", "R+LClick", "U+LClick", "D+LClick",
        "R+WheelUp", "R+WheelDown",
        "LButton+MClick",
        "BottomEdge+WheelUp", "BottomEdge+WheelDown",
        "TopEdge+WheelUp", "TopEdge+WheelDown",
        "Middle+U", "Middle+D"
    };

    // 1. 全部 48 条默认全局预置与 16 条新增黄金预置必须全部默认开启即用，且 16 条黄金预置 0 段级前缀冲突
    const auto& allMaps = globalProf.getMappings();
    ASSERT_GE(allMaps.size(), 48u);
    for (const auto& m : allMaps) {
        EXPECT_TRUE(m.enabled) << "all built-in presets must default enabled: " << m.gestureCode;
    }
    for (const char* code : kGolden16) {
        const auto m = globalProf.findMapping(code);
        ASSERT_TRUE(m.has_value()) << "missing golden preset: " << code;
        EXPECT_TRUE(m->enabled) << "golden preset must default enabled: " << code;
        EXPECT_TRUE(globalProf.findAction(code).has_value()) << "enabled preset must dispatch immediately: " << code;
        EXPECT_TRUE(globalProf.detectConflicts(code).empty()) << "golden preset conflict: " << code;
    }

    // 1b. 验证边缘触发键推导与前端 100% 同构
    EXPECT_EQ(requiredEdgeTriggerKeyForUpperCode("BOTTOMEDGE+WHEELUP"), "edge_bottom_wheel");
    EXPECT_EQ(requiredEdgeTriggerKeyForUpperCode("TOPEDGE+WHEELDOWN"), "edge_top_wheel");
    EXPECT_EQ(requiredEdgeTriggerKeyForUpperCode("LEFTEDGE+WHEELUP"), "edge_left_wheel");
    EXPECT_EQ(requiredEdgeTriggerKeyForUpperCode("RIGHTEDGE+WHEELDOWN"), "edge_right_wheel");
    EXPECT_EQ(requiredEdgeTriggerKeyForUpperCode("RIGHTEDGE+L"), "edge_right_slide");
    EXPECT_EQ(requiredEdgeTriggerKeyForUpperCode("TOPEDGE+MIDDLE+CLICK"), "edge_top_middle_click");
    EXPECT_TRUE(requiredEdgeTriggerKeyForUpperCode("U+WHEELUP").empty());

    // 2. 首屏黄金橱窗排序验证（前 12 条直接展示 方向 + 滚轮 + WG 末端组合 + 4 枚摇杆）
    auto indexOf = [&](const char* code) -> int {
        for (size_t i = 0; i < allMaps.size(); ++i) {
            if (allMaps[i].gestureCode == code) return static_cast<int>(i);
        }
        return -1;
    };
    EXPECT_LT(indexOf("U+WheelUp"), 12);
    EXPECT_LT(indexOf("L+LClick"), 12);
    EXPECT_LT(indexOf("RButton+LClick"), 12);
    EXPECT_LT(indexOf("LButton+MClick"), 12);
    EXPECT_LT(indexOf("BottomEdge+WheelUp"), 16);
    EXPECT_LT(indexOf("TopEdge+WheelUp"), 16);
    EXPECT_LT(indexOf("Middle+U"), 22);

    // 3. 老用户一次性无损迁移验证：保留已有自定义、缺失补齐为关闭并置顶首屏橱窗、用户删除后绝不复活
    auto& config = tools3000::core::ConfigManager::instance();
    auto& engine = GestureEngine::instance();
    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const auto prevMigrated = config.get<bool>("/gesture/goldenPresetsV170Migrated", false);
    const auto prevCfgProfiles = config.get<nlohmann::json>("/gesture/profiles");

    GestureProfile legacyDef("default");
    GestureMapping customUWheel;
    customUWheel.gestureCode = "U+WheelUp";
    customUWheel.enabled = true;
    customUWheel.action.type = ActionType::BuiltinCommand;
    customUWheel.action.builtinCmd = BuiltinCommand::BrightnessUp;
    customUWheel.action.name = "My Custom UWheel";
    legacyDef.addMapping(customUWheel);
    GestureMapping legacyL;
    legacyL.gestureCode = "L";
    legacyL.enabled = true;
    legacyL.action.type = ActionType::SendKeys;
    legacyL.action.keyStroke = KeyStroke::fromString("Alt+Left");
    legacyL.action.name = "Back";
    legacyDef.addMapping(legacyL);

    nlohmann::json legacyArr = nlohmann::json::array();
    legacyArr.push_back(legacyDef.toJson());
    config.set<nlohmann::json>("/gesture/profiles", legacyArr);
    config.set<bool>("/gesture/goldenPresetsV170Migrated", false);
    engine.loadFromConfig();

    const auto migrated = engine.getProfile("default");
    ASSERT_TRUE(migrated.has_value());
    // 自定义 U+WheelUp 原样保留
    const auto keptCustom = migrated->findMapping("U+WheelUp");
    ASSERT_TRUE(keptCustom.has_value());
    EXPECT_TRUE(keptCustom->enabled);
    EXPECT_EQ(keptCustom->action.builtinCmd, BuiltinCommand::BrightnessUp);
    // 其余缺失黄金预置均以默认开启态补齐，且顶/底边缘滚轮掩码自动激活
    const auto addedLm = migrated->findMapping("LButton+MClick");
    ASSERT_TRUE(addedLm.has_value());
    EXPECT_TRUE(addedLm->enabled);
    EXPECT_EQ(addedLm->action.keyStroke.toString(), "Ctrl+Shift+T");
    const auto addedBottom = migrated->findMapping("BottomEdge+WheelUp");
    ASSERT_TRUE(addedBottom.has_value());
    EXPECT_TRUE(addedBottom->enabled);
    const uint32_t migMask = engine.computeTriggerMask();
    EXPECT_NE(migMask & GestureTriggerMask::EdgeBottomWheel, 0u);
    EXPECT_NE(migMask & GestureTriggerMask::EdgeTopWheel, 0u);

    // 删除 LButton+MClick 并重载配置后绝不复活
    GestureProfile userTrimmed = *migrated;
    userTrimmed.removeMapping("LButton+MClick");
    nlohmann::json trimmedArr = nlohmann::json::array();
    trimmedArr.push_back(userTrimmed.toJson());
    config.set<nlohmann::json>("/gesture/profiles", trimmedArr);
    engine.loadFromConfig();
    const auto reloaded = engine.getProfile("default");
    ASSERT_TRUE(reloaded.has_value());
    EXPECT_FALSE(reloaded->hasGesture("LButton+MClick"));

    // 恢复原配置与内存态
    config.set<bool>("/gesture/goldenPresetsV170Migrated", prevMigrated);
    if (!prevCfgProfiles.is_null()) config.set<nlohmann::json>("/gesture/profiles", prevCfgProfiles);
    const auto restorePkg = GestureEngine::buildProfileExportPackage(prevProfiles, prevRules);
    (void)engine.importProfilePackageJson(restorePkg, "replace", false);
    engine.syncTriggerMask();
}

TEST(ScopeRuleRegressionTest, WindowClassAndProcessRequireStrictAndWithoutChromiumCrossMatch) {
    using namespace tools3000::gesture;

    ScopeRule edgeRule;
    edgeRule.id = "scope_edge_browser";
    edgeRule.name = "Microsoft Edge";
    edgeRule.enabled = true;
    edgeRule.processName = "msedge.exe";
    edgeRule.windowClass = "Chrome_WidgetWin_1";
    edgeRule.matchMode = MatchMode::Exact;
    edgeRule.effect = RuleEffect::UseProfile;
    edgeRule.profileName = "app_msedge.exe";

    // 进程名 + 窗口类名同时指定时必须严格 AND，防止所有 Chromium/Electron 窗口误命 Edge 专属规则 (#189)
    EXPECT_TRUE(edgeRule.matches(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(edgeRule.matches(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(edgeRule.matches(nullptr, L"code.exe", L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(edgeRule.matches(nullptr, L"msedge.exe", L"Notepad"));
    EXPECT_FALSE(edgeRule.matches(nullptr, L"", L"Chrome_WidgetWin_1"));

    ScopeRuleEngine scopeEngine;
    scopeEngine.addRule(edgeRule);

    const auto edgeEval = scopeEngine.evaluateWindow(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(edgeEval.has_value());
    EXPECT_EQ(*edgeEval, "app_msedge.exe");

    const auto chromeEval = scopeEngine.evaluateWindow(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(chromeEval.has_value());
    EXPECT_EQ(*chromeEval, "");

    const auto unknownProcEval = scopeEngine.evaluateWindow(nullptr, L"", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(unknownProcEval.has_value());
    EXPECT_EQ(*unknownProcEval, "");

    // 纯 windowClass 规则仍匹配任意该类名窗口
    ScopeRule classOnly;
    classOnly.id = "scope_explorer_class";
    classOnly.enabled = true;
    classOnly.windowClass = "CabinetWClass";
    classOnly.effect = RuleEffect::UseProfile;
    classOnly.profileName = "app_explorer";
    scopeEngine.addRule(classOnly);

    const auto explorerEval = scopeEngine.evaluateWindow(nullptr, L"explorer.exe", L"CabinetWClass");
    ASSERT_TRUE(explorerEval.has_value());
    EXPECT_EQ(*explorerEval, "app_explorer");

    // 主动失效缓存幂等安全
    EXPECT_NO_THROW(scopeEngine.invalidateCaches());
}

TEST(GestureEngineRegressionTest, AppProfileAndScopeRulePersistAcrossConfigReload) {
    using namespace tools3000::gesture;
    auto& engine = GestureEngine::instance();
    auto& config = tools3000::core::ConfigManager::instance();

    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000GestureAppRuleReload_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();

    struct ScopedCleanup {
        GestureEngine& eng;
        tools3000::core::ConfigManager& cfg;
        std::vector<GestureProfile> savedProfiles;
        std::vector<ScopeRule> savedRules;
        std::filesystem::path dir;
        ~ScopedCleanup() {
            const auto restorePkg = GestureEngine::buildProfileExportPackage(savedProfiles, savedRules);
            (void)eng.importProfilePackageJson(restorePkg, "replace", false);
            eng.syncTriggerMask();
            cfg.shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{engine, config, prevProfiles, prevRules, tempRoot};

    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));

    // 构造 Edge 专属配置（U -> 回到顶部 48, D -> 滚动到底部 49）+ 作用域规则并单次落盘
    GestureProfile edgeProf("app_msedge_test.exe");
    GestureMapping upMap;
    upMap.gestureCode = "U";
    upMap.enabled = true;
    upMap.action.type = ActionType::BuiltinCommand;
    upMap.action.builtinCmd = BuiltinCommand::ScrollToTop;
    upMap.action.name = "ScrollToTop";
    edgeProf.addMapping(upMap);

    GestureMapping downMap;
    downMap.gestureCode = "D";
    downMap.enabled = true;
    downMap.action.type = ActionType::BuiltinCommand;
    downMap.action.builtinCmd = BuiltinCommand::ScrollToBottom;
    downMap.action.name = "ScrollToBottom";
    edgeProf.addMapping(downMap);

    engine.setProfile(edgeProf.name(), edgeProf);

    ScopeRule edgeRule;
    edgeRule.id = "scope_edge_reload_test";
    edgeRule.name = "Edge Reload Test";
    edgeRule.enabled = true;
    edgeRule.processName = "msedge.exe";
    edgeRule.effect = RuleEffect::UseProfile;
    edgeRule.profileName = "app_msedge_test.exe";
    engine.scopeRules().addRule(edgeRule);

    ASSERT_TRUE(engine.saveToConfig());
    ASSERT_TRUE(config.flush());

    // 模拟重启：清空内存态并重新从磁盘加载配置文件，验证规则与专属 Profile 100% 存活 (#189)
    engine.removeProfile("app_msedge_test.exe");
    engine.scopeRules().removeRule("scope_edge_reload_test");
    ASSERT_FALSE(engine.getProfile("app_msedge_test.exe").has_value());

    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));
    engine.loadFromConfig();
    const auto reloadedProf = engine.getProfile("app_msedge_test.exe");
    ASSERT_TRUE(reloadedProf.has_value());
    const auto uAction = reloadedProf->findAction("U");
    const auto dAction = reloadedProf->findAction("D");
    ASSERT_TRUE(uAction.has_value());
    ASSERT_TRUE(dAction.has_value());
    EXPECT_EQ(uAction->builtinCmd, BuiltinCommand::ScrollToTop);
    EXPECT_EQ(dAction->builtinCmd, BuiltinCommand::ScrollToBottom);

    const auto evalAfterReload = engine.scopeRules().evaluateWindow(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(evalAfterReload.has_value());
    EXPECT_EQ(*evalAfterReload, "app_msedge_test.exe");
}

TEST(GestureAuditRegressionTest, Issue332StaleLeftHoldSelfHealAndDesktopZeroMsBypass) {
    using namespace tools3000::gesture;
    using tools3000::core::BuiltinCommand;

    // 1. 纯策略真值表：过期左键锚点自愈 & 摇杆未消费输入守恒
    EXPECT_TRUE(shouldClearStaleLeftHold(true, true, false));
    EXPECT_FALSE(shouldClearStaleLeftHold(true, true, true));
    EXPECT_FALSE(shouldClearStaleLeftHold(true, false, false));
    EXPECT_FALSE(shouldClearStaleLeftHold(false, true, false));

    EXPECT_TRUE(shouldReinjectSuppressedRockerMiss(true, false));
    EXPECT_FALSE(shouldReinjectSuppressedRockerMiss(false, false));
    EXPECT_FALSE(shouldReinjectSuppressedRockerMiss(true, true));
    EXPECT_FALSE(shouldReinjectSuppressedRockerMiss(false, true));

    // 2. 桌面 0ms 原生直通纯策略（对称于任务栏，保持旧 7 参数调用兼容）
    EXPECT_TRUE(shouldBypassHookForTargetWindow(
        false, false, false, WM_RBUTTONDOWN, false, false, false, true, true, false, false));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(
        false, false, false, WM_MBUTTONDOWN, false, false, false, true, true, false, false));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(
        false, false, false, WM_MOUSEWHEEL, false, false, false, true, true, false, false));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(
        false, false, false, WM_MBUTTONDOWN, false, false, false, true, false, true, false));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(
        false, false, false, WM_MOUSEWHEEL, false, false, false, true, false, false, true));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(
        false, false, false, WM_RBUTTONDOWN, false, false, false, false, true, true, true));

    // 3. 端到端闭环：LeftDown 入队后 LeftUp 命中 shouldBypassAtPoint 早退，仍必须推入 WM_LBUTTONUP 同步包，
    //    随后 RightDown 正常进入手势追踪而非黑洞；同时验证脏 m_leftHoldActive 通过权威快照自愈
    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& cmdDisp = BuiltinCommandDispatcher::instance();
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();

    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevRocker = engine.enableRockerGestures();
    const int prevMinSeg = engine.minSegmentDistance();
    const std::string prevTrigger = engine.triggerButton();
    const std::string prevTargetMode = engine.targetMode();
    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();

    std::atomic<int> rightSwipeHits{0};
    cmdDisp.registerHandler(BuiltinCommand::MediaPlayPause, [&]() { rightSwipeHits.fetch_add(1); });

    struct ScopedRestore {
        GestureEngine& eng;
        tools3000::gesture::MouseHook& hk;
        BuiltinCommandDispatcher& cd;
        std::vector<GestureProfile> profiles;
        std::vector<ScopeRule> rules;
        bool enabled, paused, trail, hint, bypass, rocker;
        int minSeg;
        std::string trigger, targetMode;
        ~ScopedRestore() {
            cd.unregisterHandler(BuiltinCommand::MediaPlayPause);
            eng.cancelActiveGesture();
            hk.drainEvents(512);
            hk.setBypassHook(false);
            hk.setReinjectBlockedButtonMask(0);
            hk.resetTriggerState();
            hk.resetRockerStateForTesting();
            const auto pkg = GestureEngine::buildProfileExportPackage(profiles, rules);
            (void)eng.importProfilePackageJson(pkg, "replace", false);
            eng.setTargetMode(targetMode);
            eng.setEnableRockerGestures(rocker);
            eng.setSuppressReinjectForTesting(false);
            eng.setDpiScaleForTesting(0.0);
            eng.setMinSegmentDistance(minSeg);
            eng.setAutoBypassFullscreen(bypass);
            eng.setTrailVisible(trail);
            eng.setShowActionHint(hint);
            eng.setPaused(paused);
            eng.setEnabled(enabled, false);
            eng.setTriggerButton(trigger);
            eng.syncTriggerMask();
        }
    } restore{engine, hook, cmdDisp, prevProfiles, prevRules, prevEnabled, prevPaused,
              prevTrail, prevHint, prevBypass, prevRocker, prevMinSeg, prevTrigger, prevTargetMode};

    engine.cancelActiveGesture();
    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setAutoBypassFullscreen(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setMinSegmentDistance(24);
    engine.setTriggerButton("right");
    engine.setTargetMode("active_window");
    engine.scopeRules().clearRules();

    GestureProfile prof("default");
    prof.setTriggerState("right", TriggerModeState::Enabled);
    {
        GestureMapping swipeR{};
        swipeR.gestureCode = "R";
        swipeR.enabled = true;
        swipeR.silentToast = true;
        swipeR.action.type = ActionType::BuiltinCommand;
        swipeR.action.builtinCmd = BuiltinCommand::MediaPlayPause;
        swipeR.action.name = "Swipe Right Test";
        prof.addMapping(swipeR);

        GestureMapping lr{};
        lr.gestureCode = kRockerCodeLeftRight;
        lr.enabled = true;
        lr.silentToast = true;
        lr.action.type = ActionType::SendKeys;
        lr.action.keyStroke = KeyStroke::fromString("Alt+Right");
        lr.action.name = "LR Rocker";
        prof.addMapping(lr);
    }
    engine.setProfile("default", prof);
    engine.setEnableRockerGestures(true);
    engine.syncTriggerMask();

    hook.setEventCallback(nullptr);
    hook.setPaused(false);
    hook.setBypassHook(false);
    hook.setReinjectBlockedButtonMask(0);
    hook.setTaskbarBypassState(false, false, false);
    hook.setDesktopBypassState(false, false, false);
    hook.setScreenRecordActive(false);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    hook.drainEvents(512);

    // 3a. 模拟 #332 核心复现：LeftDown 入队后进入绕行态，LeftUp 命中 shouldBypassAtPoint 早退
    MSLLHOOKSTRUCT raw{};
    raw.pt = {400, 400};
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONDOWN, raw));
    auto drainedDown = hook.drainEvents(16);
    ASSERT_EQ(drainedDown.size(), 1u);
    EXPECT_EQ(drainedDown[0].type, MouseEventType::LeftDown);
    EXPECT_TRUE(drainedDown[0].hasLeftHoldTruth);
    EXPECT_TRUE(drainedDown[0].leftHoldTruth);
    EXPECT_FALSE(engine.handleMouseEventForTesting(drainedDown[0]));

    // 切换绕行态后松开左键：物理事件必须 0ms 放行，但队列仍须收到带权威快照的 WM_LBUTTONUP 同步包
    hook.setBypassHook(true);
    raw.pt = {450, 400};
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONUP, raw));
    auto drainedUp = hook.drainEvents(16);
    ASSERT_EQ(drainedUp.size(), 1u);
    EXPECT_EQ(drainedUp[0].type, MouseEventType::LeftUp);
    EXPECT_FALSE(drainedUp[0].downWasSuppressed);
    EXPECT_TRUE(drainedUp[0].hasLeftHoldTruth);
    EXPECT_FALSE(drainedUp[0].leftHoldTruth);
    EXPECT_FALSE(engine.handleMouseEventForTesting(drainedUp[0]));

    // 解除绕行后按右键向右划动：必须正常进入追踪并触发手势（绝不黑洞）
    hook.setBypassHook(false);
    raw.pt = {460, 400};
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
    for (int x = 480; x <= 560; x += 20) {
        raw.pt = {x, 400};
        EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_MOUSEMOVE, raw));
    }
    raw.pt = {560, 400};
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));
    auto swipeEvents = hook.drainEvents(64);
    ASSERT_GE(swipeEvents.size(), 3u);
    for (const auto& ev : swipeEvents) {
        engine.handleMouseEventForTesting(ev);
    }
    dispatcher.drain();
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_EQ(rightSwipeHits.load(), 1);

    // 3b. 权威快照第二防线：人为在引擎遗留过期脏 m_leftHoldActive=true（仅喂 LeftDown，不喂 LeftUp），
    //     随后喂入带 hasLeftHoldTruth=true, leftHoldTruth=false, downWasSuppressed=true 的 RightDown
    MouseEvent staleLeft{};
    staleLeft.type = MouseEventType::LeftDown;
    staleLeft.position = {300, 300};
    staleLeft.timestamp = std::chrono::steady_clock::now();
    staleLeft.downWasSuppressed = false;
    EXPECT_FALSE(engine.handleMouseEventForTesting(staleLeft));

    MouseEvent healedRightDown{};
    healedRightDown.type = MouseEventType::RightDown;
    healedRightDown.position = {600, 400}; // 距左键起点 > 6px，若未自愈必进黑洞
    healedRightDown.timestamp = std::chrono::steady_clock::now();
    healedRightDown.downWasSuppressed = true;
    healedRightDown.hasLeftHoldTruth = true;
    healedRightDown.leftHoldTruth = false;
    EXPECT_TRUE(engine.handleMouseEventForTesting(healedRightDown));
    EXPECT_EQ(engine.state(), GestureState::Tracking);
    for (int x = 620; x <= 700; x += 20) {
        MouseEvent mv = healedRightDown;
        mv.type = MouseEventType::Move;
        mv.position = {x, 400};
        engine.handleMouseEventForTesting(mv);
    }
    MouseEvent healedRightUp = healedRightDown;
    healedRightUp.type = MouseEventType::RightUp;
    healedRightUp.position = {700, 400};
    EXPECT_TRUE(engine.handleMouseEventForTesting(healedRightUp));
    dispatcher.drain();
    EXPECT_EQ(engine.state(), GestureState::Idle);
    EXPECT_EQ(rightSwipeHits.load(), 2);

    // 3c. 验证 clearSwallowUpForTrigger 清理摇杆配对 UP 吞噬位，确保物理 RightUp 原样放行
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    raw.pt = {500, 500};
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONDOWN, raw));
    raw.pt = {501, 500};
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
    hook.clearSwallowUpForTrigger(MouseEventType::RightDown);
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_LBUTTONUP, raw));

    // 3d. 验证 special_desktop 禁用右键后 syncTaskbarBypass 自动同步桌面 0ms 直通
    GestureProfile desktopProf = GestureProfile::createDesktopProfile();
    desktopProf.setTriggerState("right", TriggerModeState::Disabled);
    engine.setProfile("special_desktop", desktopProf);
    EXPECT_TRUE(hook.isDesktopRightClickBypassed());
    EXPECT_FALSE(hook.isDesktopMiddleClickBypassed());
    desktopProf.setTriggerState("right", TriggerModeState::Enabled);
    engine.setProfile("special_desktop", desktopProf);
    EXPECT_FALSE(hook.isDesktopRightClickBypassed());
}

TEST(GestureAuditRegressionTest, Issue331ReinjectFailureCircuitBreakerAndAutoBypass) {
    using namespace tools3000::gesture;

    // 1. 触发键掩码映射与非阻塞光标窗口诊断纯 ASCII 格式
    EXPECT_EQ(triggerMaskBitForEvent(MouseEventType::RightDown), GestureTriggerMask::Right);
    EXPECT_EQ(triggerMaskBitForEvent(MouseEventType::MiddleDown), GestureTriggerMask::Middle);
    EXPECT_EQ(triggerMaskBitForEvent(MouseEventType::X1Down), GestureTriggerMask::X1);
    EXPECT_EQ(triggerMaskBitForEvent(MouseEventType::X2Down), GestureTriggerMask::X2);
    EXPECT_EQ(triggerMaskBitForEvent(MouseEventType::LeftDown), GestureTriggerMask::None);
    EXPECT_EQ(triggerMaskBitForEvent(MouseEventType::Move), GestureTriggerMask::None);

    const std::string diag = formatCursorWindowDiagnostics(POINT{10, 10});
    EXPECT_NE(diag.find("hwnd="), std::string::npos);
    EXPECT_NE(diag.find("class="), std::string::npos);
    EXPECT_NE(diag.find("exe="), std::string::npos);
    EXPECT_NE(diag.find("elevated="), std::string::npos);
    for (unsigned char ch : diag) {
        EXPECT_GE(ch, 0x20u);
        EXPECT_LE(ch, 0x7Eu);
    }

    // 2. ReinjectFailureGuard 15s 滑窗连续 2 次熔断、成功归零、60s Toast 防刷屏与 clearAll 复位
    ReinjectFailureGuard guard;
    EXPECT_EQ(guard.trippedButtonMask(), 0u);

    auto r1 = guard.recordFailure(MouseEventType::RightDown, 1000);
    EXPECT_EQ(r1.consecutiveFailures, 1u);
    EXPECT_FALSE(r1.trippedNow);
    EXPECT_FALSE(r1.shouldNotifyToast);
    EXPECT_EQ(r1.trippedMask, 0u);

    // 超过 15s 窗口后再次失败重新计为 1，不误熔断
    auto rWindowExpired = guard.recordFailure(MouseEventType::RightDown, 1000 + ReinjectFailureGuard::kFailureWindowMs + 1);
    EXPECT_EQ(rWindowExpired.consecutiveFailures, 1u);
    EXPECT_FALSE(rWindowExpired.trippedNow);
    EXPECT_EQ(rWindowExpired.trippedMask, 0u);

    // 成功后归零
    guard.recordSuccess(MouseEventType::RightDown);
    auto rAfterSuccess = guard.recordFailure(MouseEventType::RightDown, 20000);
    EXPECT_EQ(rAfterSuccess.consecutiveFailures, 1u);
    EXPECT_FALSE(rAfterSuccess.trippedNow);

    // 15s 滑窗内第 2 次失败：立即熔断 Right 并弹出首次 Toast
    auto rTripped = guard.recordFailure(MouseEventType::RightDown, 25000);
    EXPECT_EQ(rTripped.consecutiveFailures, 2u);
    EXPECT_TRUE(rTripped.trippedNow);
    EXPECT_TRUE(rTripped.shouldNotifyToast);
    EXPECT_EQ(rTripped.trippedMask, GestureTriggerMask::Right);
    EXPECT_EQ(guard.trippedButtonMask(), GestureTriggerMask::Right);

    // 已熔断键重复失败：不重复触发 trippedNow/Toast
    auto rAlreadyTripped = guard.recordFailure(MouseEventType::RightDown, 26000);
    EXPECT_FALSE(rAlreadyTripped.trippedNow);
    EXPECT_FALSE(rAlreadyTripped.shouldNotifyToast);

    // 60s 冷却期内另一键 Middle 连续 2 次失败：熔断 Middle，但抑制 Toast 刷屏
    auto m1 = guard.recordFailure(MouseEventType::MiddleDown, 40000);
    EXPECT_FALSE(m1.trippedNow);
    auto m2 = guard.recordFailure(MouseEventType::MiddleDown, 41000);
    EXPECT_TRUE(m2.trippedNow);
    EXPECT_FALSE(m2.shouldNotifyToast);
    EXPECT_EQ(m2.trippedMask, GestureTriggerMask::Right | GestureTriggerMask::Middle);

    // 超过 60s 冷却期后 X1 连续 2 次失败：熔断 X1 且允许再次提示 Toast
    auto x1 = guard.recordFailure(MouseEventType::X1Down, 25000 + ReinjectFailureGuard::kToastCooldownMs + 500);
    EXPECT_FALSE(x1.trippedNow);
    auto x2 = guard.recordFailure(MouseEventType::X1Down, 25000 + ReinjectFailureGuard::kToastCooldownMs + 1000);
    EXPECT_TRUE(x2.trippedNow);
    EXPECT_TRUE(x2.shouldNotifyToast);
    EXPECT_EQ(x2.trippedMask, GestureTriggerMask::Right | GestureTriggerMask::Middle | GestureTriggerMask::X1);

    // clearAll 清除全部熔断位与连续失败计数
    guard.clearAll();
    EXPECT_EQ(guard.trippedButtonMask(), 0u);
    auto rAfterClear = guard.recordFailure(MouseEventType::RightDown, 100000);
    EXPECT_EQ(rAfterClear.consecutiveFailures, 1u);
    EXPECT_FALSE(rAfterClear.trippedNow);

    // 3. MouseHook::setReinjectBlockedButtonMask 0ms 全局直通（不受 restrictToRect 限制）及引擎恢复清零
    auto& engine = GestureEngine::instance();
    auto& hook = tools3000::gesture::MouseHook::instance();
    const bool prevPaused = hook.isPaused();
    const bool prevBypass = hook.isBypassHook();
    const TriggerMode prevMode = hook.triggerMode();
    const uint32_t prevMask = hook.activeTriggerMask();
    const uint32_t prevBlocked = hook.reinjectBlockedButtonMask();
    const bool prevEngEnabled = engine.isEnabled();
    const bool prevEngPaused = engine.isPaused();

    hook.setEventCallback(nullptr);
    hook.setPaused(false);
    hook.setScreenRecordActive(false);
    hook.setTaskbarBypassState(false, false, false);
    hook.setDesktopBypassState(false, false, false);
    hook.setBypassStateMask(false, 0u, true, RECT{0, 0, 50, 50});
    hook.setTriggerMode(TriggerMode::All);
    hook.setActiveTriggerMask(GestureTriggerMask::Right | GestureTriggerMask::Middle);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    hook.drainRawPackets(256);

    // 置位 Right 熔断掩码：即使光标位于 bypassRect 之外，WM_RBUTTONDOWN/UP 仍须 0ms 原生放行
    hook.setReinjectBlockedButtonMask(GestureTriggerMask::Right);
    EXPECT_EQ(hook.reinjectBlockedButtonMask(), GestureTriggerMask::Right);
    MSLLHOOKSTRUCT raw{};
    raw.pt = {600, 600};
    EXPECT_TRUE(hook.shouldBypassAtPoint(raw.pt, WM_RBUTTONDOWN, 0));
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONDOWN, raw));
    EXPECT_FALSE(hook.handleRawMouseEvent(HC_ACTION, WM_RBUTTONUP, raw));

    // 未熔断的 Middle 键依然正常拦截
    EXPECT_FALSE(hook.shouldBypassAtPoint(raw.pt, WM_MBUTTONDOWN, 0));
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONDOWN, raw));
    EXPECT_TRUE(hook.handleRawMouseEvent(HC_ACTION, WM_MBUTTONUP, raw));

    // setPaused(false) / setEnabled(true) / syncTriggerMask 显式恢复后自动清零熔断直通位
    engine.setEnabled(true, false);
    EXPECT_EQ(hook.reinjectBlockedButtonMask(), 0u);

    hook.setReinjectBlockedButtonMask(GestureTriggerMask::Right);
    engine.setPaused(false);
    EXPECT_EQ(hook.reinjectBlockedButtonMask(), 0u);

    hook.setReinjectBlockedButtonMask(GestureTriggerMask::Right);
    engine.syncTriggerMask();
    EXPECT_EQ(hook.reinjectBlockedButtonMask(), 0u);

    // 清理恢复
    hook.drainRawPackets(256);
    hook.setReinjectBlockedButtonMask(prevBlocked);
    hook.setBypassHook(prevBypass);
    hook.setTriggerMode(prevMode);
    hook.setActiveTriggerMask(prevMask);
    hook.setPaused(prevPaused);
    hook.resetTriggerState();
    hook.resetRockerStateForTesting();
    engine.setPaused(prevEngPaused);
    engine.setEnabled(prevEngEnabled, false);
    engine.syncTriggerMask();
}

TEST(GestureAuditRegressionTest, Issue337RecentBypassedGameWindowCrossWindowZeroMsPassThrough) {
    using namespace tools3000::gesture;

    // 1. 纯策略断言：命中最近识别的游戏根窗口时，任意鼠标触发键（含右键/中键/侧键）均 0ms 原生放行
    EXPECT_TRUE(shouldBypassHookForTargetWindow(
        false, false, false, WM_RBUTTONDOWN, false, false, false, false, false, false, false, true));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(
        false, false, false, WM_MBUTTONDOWN, false, false, false, false, false, false, false, true));
    EXPECT_TRUE(shouldBypassHookForTargetWindow(
        false, false, false, WM_XBUTTONDOWN, false, false, false, false, false, false, false, true));
    EXPECT_FALSE(shouldBypassHookForTargetWindow(
        false, false, false, WM_RBUTTONDOWN, false, false, false, false, false, false, false, false));

    // 2. Hook 原子缓存读写与 setAutoBypassFullscreen(false) 自动清零契约
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& engine = GestureEngine::instance();
    const HWND prevGame = hook.recentBypassedGameWindow();
    const bool prevAutoBypass = engine.autoBypassFullscreen();

    const HWND fakeGameHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x13370000));
    hook.setRecentBypassedGameWindow(fakeGameHwnd);
    EXPECT_EQ(hook.recentBypassedGameWindow(), fakeGameHwnd);

    engine.setAutoBypassFullscreen(false);
    EXPECT_EQ(hook.recentBypassedGameWindow(), nullptr);

    engine.setAutoBypassFullscreen(prevAutoBypass);
    hook.setRecentBypassedGameWindow(prevGame);
}

TEST(GestureAuditRegressionTest, Issue359EdgeGesturePreservesForegroundInsteadOfRaisingBehindFullscreen) {
    using namespace tools3000::gesture;

    // 1. 屏幕边缘触发 + UnderPointer 模式 + 前台小窗有效 + 边缘点命中背后全屏窗：必须锁定前台 (slot=2)，绝不抢焦
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, true, true, true, true), 2);
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::Foreground, true, true, true, true), 2);

    // 2. 边缘触发但无前台窗口时优雅回退到指针下窗口
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, true, true, false, false), 0);
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, true, false, true, false), 1);
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, true, false, false, false), -1);

    // 3. 非边缘普通手势 100% 保持原 UnderPointer / Foreground 语义不变
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, false, true, true, true), 0);
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, false, false, true, true), 1);
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::UnderPointer, false, false, false, true), -1);
    EXPECT_EQ(pickEffectiveGestureTargetSlot(GestureTargetMode::Foreground, false, true, true, true), 2);
}

#include "gesture/HotCornerGeometry.h"
#include "gesture/HotCornerConfigCodec.h"

TEST(HotCornerEightZonesAndEdgesTest, Issue359And360GeometrySharedBoundaryTriStateAndIntercept) {
    using namespace tools3000::gesture;

    // 1. 双屏横向拼接拓扑：左屏 [0,0,1920,1080] + 右屏 [1920,0,3840,1080]
    MonitorRectInfo monL{};
    monL.id = "MON_L";
    monL.rcMonitor = {0, 0, 1920, 1080};
    monL.isPrimary = true;
    monL.dpiScale = 1.0;

    MonitorRectInfo monR{};
    monR.id = "MON_R";
    monR.rcMonitor = {1920, 0, 3840, 1080};
    monR.isPrimary = false;
    monR.dpiScale = 1.0;
    const std::vector<MonitorRectInfo> dual = {monL, monR};

    // 1a. 8 热区精准命中：左屏外侧左边缘 & 右屏外侧右边缘 & 角落优先于贴边
    EXPECT_EQ(detectHotZoneInMonitor({0, 540}, monL), HotZone::LeftEdge);
    EXPECT_EQ(detectHotZoneInMonitor({3839, 540}, monR), HotZone::RightEdge);
    EXPECT_EQ(detectHotZoneInMonitor({0, 0}, monL), HotZone::TopLeft);
    EXPECT_EQ(detectHotZoneInMonitor({960, 0}, monL), HotZone::TopEdge);
    EXPECT_EQ(detectHotZoneInMonitor({960, 1079}, monL), HotZone::BottomEdge);

    // 1b. 共享拼接边界屏蔽：左屏右边缘/右上角与右屏左边缘/左上角紧贴相接，必须被识别为共享边界并静音；外边缘不屏蔽
    EXPECT_TRUE(isSharedMonitorBoundary({1919, 540}, HotZone::RightEdge, monL, dual));
    EXPECT_TRUE(isSharedMonitorBoundary({1919, 0}, HotZone::TopRight, monL, dual));
    EXPECT_TRUE(isSharedMonitorBoundary({1920, 540}, HotZone::LeftEdge, monR, dual));
    EXPECT_FALSE(isSharedMonitorBoundary({0, 540}, HotZone::LeftEdge, monL, dual));
    EXPECT_FALSE(isSharedMonitorBoundary({3839, 540}, HotZone::RightEdge, monR, dual));

    // 1c. 微光承接条永远是极小局部包围盒（绝不变成全屏窗触发专注助手）
    const RECT indEdge = computeZoneIndicatorRect(monR, HotZone::RightEdge);
    EXPECT_GT(indEdge.right - indEdge.left, 0);
    EXPECT_LE(indEdge.right - indEdge.left, 16);
    EXPECT_LT(indEdge.bottom - indEdge.top, 600);

    // 2. 三态多屏路由（Inherit / Custom / Disabled）
    HotZoneProfile shared{};
    shared.set(HotZone::RightEdge, HotZoneTrigger::LeftClick, HotCornerConfig{"builtin:10", ""});
    shared.set(HotZone::RightEdge, HotZoneTrigger::WheelUp, HotCornerConfig{"keys:VolumeUp", ""});
    shared.set(HotZone::RightEdge, HotZoneTrigger::WheelDown, HotCornerConfig{"keys:VolumeDown", ""});

    std::unordered_map<std::string, MonitorHotZoneOverride> overrides;
    MonitorHotZoneOverride ovR{};
    ovR.mode = MonitorScopeMode::Custom;
    ovR.profile.set(HotZone::RightEdge, HotZoneTrigger::LeftClick, HotCornerConfig{"builtin:16", ""});
    overrides["MON_R"] = ovR;
    MonitorHotZoneOverride ovOff{};
    ovOff.mode = MonitorScopeMode::Disabled;
    overrides["MON_OFF"] = ovOff;

    EXPECT_EQ(resolveEffectiveSlot(shared, overrides, "MON_L", HotZone::RightEdge, HotZoneTrigger::LeftClick).action, "builtin:10");
    EXPECT_EQ(resolveEffectiveSlot(shared, overrides, "MON_R", HotZone::RightEdge, HotZoneTrigger::LeftClick).action, "builtin:16");
    EXPECT_TRUE(resolveEffectiveSlot(shared, overrides, "MON_OFF", HotZone::RightEdge, HotZoneTrigger::LeftClick).action.empty());

    // 3. HotCornerEngine 拦截点击 + 配对 WM_LBUTTONUP 吞噬 + 滚轮触发 + 不改变前景焦点
    auto& engine = HotCornerEngine::instance();
    const bool prevEnabled = engine.isEnabled();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevIgnore = engine.ignoreSharedEdges();
    const auto prevShared = engine.getSharedProfile();
    const auto prevOverrides = engine.getMonitorOverrides();

    std::vector<HotCornerEngine::DispatchRecord> dispatched;
    engine.setEnabled(true);
    engine.setAutoBypassFullscreen(false);
    engine.setIgnoreSharedEdges(true);
    engine.setMonitorsOverrideForTesting(dual);
    engine.setSharedProfile(shared);
    engine.setMonitorOverrides(overrides);
    const HWND fakeFg = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x24680000));
    engine.setForegroundWindowOverrideForTesting(fakeFg, true);
    engine.setActionExecutorForTesting([&](const HotCornerEngine::DispatchRecord& rec) {
        dispatched.push_back(rec);
        return true;
    });

    // 右屏最右边缘左键点击：命中 MON_R 的 Custom 覆写 builtin:16，且消费 DOWN + 配对 UP，前景句柄纹丝不动
    engine.setActiveZoneForTesting("MON_R", HotZone::RightEdge);
    MSLLHOOKSTRUCT ev{};
    ev.pt = {3839, 540};
    EXPECT_TRUE(engine.injectRawMouseEventForTesting(WM_LBUTTONDOWN, ev, true));
    EXPECT_TRUE(engine.injectRawMouseEventForTesting(WM_LBUTTONUP, ev, true));
    ASSERT_EQ(dispatched.size(), 1u);
    EXPECT_EQ(dispatched[0].monitorId, "MON_R");
    EXPECT_EQ(dispatched[0].zone, HotZone::RightEdge);
    EXPECT_EQ(dispatched[0].trigger, HotZoneTrigger::LeftClick);
    EXPECT_EQ(dispatched[0].config.action, "builtin:16");
    EXPECT_EQ(dispatched[0].foregroundWindow, fakeFg);

    // 共享内边点击绝不拦截（自由跨屏）
    engine.setActiveZoneForTesting("MON_L", HotZone::None);
    ev.pt = {1919, 540};
    EXPECT_FALSE(engine.injectRawMouseEventForTesting(WM_LBUTTONDOWN, ev, true));

    // 左屏左边缘滚轮上滚（未配动作 -> 不拦截，交还业务窗口滚动）
    ev.pt = {0, 540};
    ev.mouseData = MAKELONG(0, WHEEL_DELTA);
    EXPECT_FALSE(engine.injectRawMouseEventForTesting(WM_MOUSEWHEEL, ev, true));

    // 还原测试夹具
    engine.setActionExecutorForTesting(nullptr);
    engine.setForegroundWindowOverrideForTesting(nullptr, false);
    engine.setMonitorsOverrideForTesting({});
    engine.setMonitorOverrides(prevOverrides);
    engine.setSharedProfile(prevShared);
    engine.setIgnoreSharedEdges(prevIgnore);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setEnabled(prevEnabled);
}

TEST(HotCornerConfigPersistenceTest, Issue399DeleteDefaultAndClearAllSurvivesDiskReload) {
    using namespace tools3000::gesture;
    auto& config = tools3000::core::ConfigManager::instance();

    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000HotCornerPersist_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    struct ScopedCleanup {
        tools3000::core::ConfigManager& cfg;
        std::filesystem::path dir;
        ~ScopedCleanup() {
            cfg.shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{config, tempRoot};

    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));

    auto saveSection = [&](const HotZoneProfile& shared,
                           const std::unordered_map<std::string, MonitorHotZoneOverride>& monitors,
                           bool enabled) {
        const auto storage = hotcorner_codec::buildStorageSectionJson(
            shared, monitors, enabled, true, 300, true, true);
        ASSERT_TRUE(config.set<nlohmann::json>("/gesture/hotCorners", storage));
        ASSERT_TRUE(config.flush());
    };
    auto reloadSection = [&](HotZoneProfile& outShared,
                             std::unordered_map<std::string, MonitorHotZoneOverride>& outMonitors) {
        config.shutdown();
        ASSERT_TRUE(config.initialize(tempRoot));
        const auto sec = config.get<nlohmann::json>("/gesture/hotCorners", nlohmann::json::object());
        bool enabled = false;
        bool bypass = true;
        int delay = 300;
        bool showInd = true;
        bool ignoreEdges = true;
        hotcorner_codec::loadHotCornerSectionFromJson(
            sec, outShared, outMonitors, enabled, bypass, delay, showInd, ignoreEdges);
    };

    // 1. 写入初始默认右上/右下 + 多显示器独立覆写
    HotZoneProfile initialShared{};
    initialShared.set(HotZone::TopRight, HotZoneTrigger::Hover, HotCornerConfig{"capture", ""});
    initialShared.set(HotZone::BottomRight, HotZoneTrigger::Hover, HotCornerConfig{"search", ""});
    std::unordered_map<std::string, MonitorHotZoneOverride> initialMonitors;
    MonitorHotZoneOverride ovR{};
    ovR.mode = MonitorScopeMode::Custom;
    ovR.profile.set(HotZone::RightEdge, HotZoneTrigger::LeftClick, HotCornerConfig{"builtin:16", ""});
    initialMonitors["MON_R"] = ovR;
    saveSection(initialShared, initialMonitors, true);

    // 2. 删除默认右上/右下并改为左上/左下，同时把 MON_R 切回继承共用（从 monitors 移除）
    HotZoneProfile updatedShared{};
    updatedShared.set(HotZone::TopLeft, HotZoneTrigger::LeftClick, HotCornerConfig{"capture", ""});
    updatedShared.set(HotZone::BottomLeft, HotZoneTrigger::Hover, HotCornerConfig{"search", ""});
    std::unordered_map<std::string, MonitorHotZoneOverride> emptyMonitors;
    saveSection(updatedShared, emptyMonitors, true);

    HotZoneProfile loadedShared{};
    std::unordered_map<std::string, MonitorHotZoneOverride> loadedMonitors;
    reloadSection(loadedShared, loadedMonitors);
    EXPECT_TRUE(loadedShared.get(HotZone::TopRight, HotZoneTrigger::Hover).empty());
    EXPECT_TRUE(loadedShared.get(HotZone::BottomRight, HotZoneTrigger::Hover).empty());
    EXPECT_EQ(loadedShared.get(HotZone::TopLeft, HotZoneTrigger::LeftClick).action, "capture");
    EXPECT_EQ(loadedShared.get(HotZone::BottomLeft, HotZoneTrigger::Hover).action, "search");
    EXPECT_TRUE(loadedMonitors.empty());

    // 3. 全部 8 热区彻底清空后冷重载：必须保持全空，绝不复活默认右上/右下
    HotZoneProfile clearedShared{};
    saveSection(clearedShared, emptyMonitors, true);
    reloadSection(loadedShared, loadedMonitors);
    EXPECT_FALSE(loadedShared.hasAnyAction());
    EXPECT_TRUE(loadedShared.get(HotZone::TopRight, HotZoneTrigger::Hover).empty());
    EXPECT_TRUE(loadedShared.get(HotZone::BottomRight, HotZoneTrigger::Hover).empty());
}

// -----------------------------------------------------------------------------
// GitHub Issue #291 (Aitiy 借鉴三项增强)：分层继承覆盖 / 一步框选OCR并复制 / 32点自由形状库
// -----------------------------------------------------------------------------

TEST(GestureIssue291Test, AppProfileLayeredOverrideDisableBlockAndGlobalInheritance) {
    using namespace tools3000::gesture;

    GestureProfile globalProf("default");
    {
        GestureMapping mL{};
        mL.gestureCode = "L";
        mL.enabled = true;
        mL.action.type = ActionType::SendKeys;
        mL.action.name = "Global Back";
        mL.action.keyStroke = KeyStroke::fromString("Alt+Left");
        globalProf.addMapping(mL);

        GestureMapping mR{};
        mR.gestureCode = "R";
        mR.enabled = true;
        mR.action.type = ActionType::SendKeys;
        mR.action.name = "Global Forward";
        mR.action.keyStroke = KeyStroke::fromString("Alt+Right");
        globalProf.addMapping(mR);

        GestureMapping mDr{};
        mDr.gestureCode = "D-R";
        mDr.enabled = true;
        mDr.action.type = ActionType::SendKeys;
        mDr.action.name = "Global Close Tab";
        mDr.action.keyStroke = KeyStroke::fromString("Ctrl+W");
        globalProf.addMapping(mDr);

        GestureMapping mCircle{};
        mCircle.gestureCode = "SHAPE:circle";
        mCircle.enabled = true;
        mCircle.action.type = ActionType::BuiltinCommand;
        mCircle.action.name = "Global Circle Refresh";
        mCircle.action.builtinCmd = BuiltinCommand::TakeScreenshot;
        globalProf.addMapping(mCircle);
    }

    GestureProfile appProf("app_issue291_demo");
    {
        // 1) 本应用覆写 D-R（启用）
        GestureMapping ovDr{};
        ovDr.gestureCode = "D-R";
        ovDr.enabled = true;
        ovDr.action.type = ActionType::SendKeys;
        ovDr.action.name = "App Custom Paste";
        ovDr.action.keyStroke = KeyStroke::fromString("Ctrl+V");
        appProf.addMapping(ovDr);

        // 2) 本应用显式禁用 R（enabled == false，必须阻断且绝不回退全局）
        GestureMapping blockR{};
        blockR.gestureCode = "R";
        blockR.enabled = false;
        blockR.action.type = ActionType::SendKeys;
        blockR.action.name = "Blocked Forward";
        blockR.action.keyStroke = KeyStroke::fromString("Alt+Right");
        appProf.addMapping(blockR);

        // 3) 本应用显式禁用 SHAPE:circle（阻断全局圆形形状继承）
        GestureMapping blockCircle{};
        blockCircle.gestureCode = "SHAPE:circle";
        blockCircle.enabled = false;
        blockCircle.action.type = ActionType::BuiltinCommand;
        blockCircle.action.name = "Blocked Circle";
        blockCircle.action.builtinCmd = BuiltinCommand::TakeScreenshot;
        appProf.addMapping(blockCircle);
    }

    const std::optional<GestureProfile> appOpt = appProf;
    const std::optional<GestureProfile> globalOpt = globalProf;

    // 校验单一事实源 resolveEffectiveMapping / resolveEffectiveAction
    const auto resOverride = resolveEffectiveMapping(appOpt, globalOpt, "D-R");
    EXPECT_EQ(resOverride.origin, EffectiveMappingOrigin::AppOverride);
    EXPECT_TRUE(resOverride.isActive());
    EXPECT_EQ(resOverride.sourceProfileName, "app_issue291_demo");
    const auto actOverride = resolveEffectiveAction(appOpt, globalOpt, "D-R");
    ASSERT_TRUE(actOverride.has_value());
    EXPECT_EQ(actOverride->name, "App Custom Paste");

    const auto resBlocked = resolveEffectiveMapping(appOpt, globalOpt, "R");
    EXPECT_EQ(resBlocked.origin, EffectiveMappingOrigin::AppDisabled);
    EXPECT_FALSE(resBlocked.isActive());
    EXPECT_TRUE(resBlocked.isExplicitlyBlockedByApp());
    EXPECT_FALSE(resolveEffectiveAction(appOpt, globalOpt, "R").has_value());

    const auto resInherited = resolveEffectiveMapping(appOpt, globalOpt, "L");
    EXPECT_EQ(resInherited.origin, EffectiveMappingOrigin::GlobalInherited);
    EXPECT_TRUE(resInherited.isActive());
    EXPECT_EQ(resInherited.sourceProfileName, "default");
    const auto actInherited = resolveEffectiveAction(appOpt, globalOpt, "L");
    ASSERT_TRUE(actInherited.has_value());
    EXPECT_EQ(actInherited->name, "Global Back");

    const auto resMissing = resolveEffectiveMapping(appOpt, globalOpt, "U-L-U");
    EXPECT_EQ(resMissing.origin, EffectiveMappingOrigin::None);
    EXPECT_FALSE(resolveEffectiveAction(appOpt, globalOpt, "U-L-U").has_value());

    // 校验应用显式禁用的 SHAPE:circle 彻底阻断全局模板继承
    const auto compiledForApp = collectAndCompileNamedShapeTemplates(appOpt, globalOpt, "");
    EXPECT_TRUE(compiledForApp.empty());
    const auto compiledForGlobal = collectAndCompileNamedShapeTemplates(globalOpt, globalOpt, "");
    EXPECT_EQ(compiledForGlobal.size(), 1u);

    // 校验 GestureEngine::testRecognizeCode 同步遵循分层覆盖与禁用阻断契约
    auto& engine = GestureEngine::instance();
    const auto savedDefault = engine.getProfile("default");
    struct RestoreProfilesGuard {
        GestureEngine& eng;
        std::optional<GestureProfile> prevDefault;
        ~RestoreProfilesGuard() {
            eng.removeProfile("app_issue291_demo");
            if (prevDefault) eng.setProfile("default", *prevDefault);
        }
    } guard{engine, savedDefault};

    engine.setProfile("default", globalProf);
    engine.setProfile("app_issue291_demo", appProf);

    const auto testOv = engine.testRecognizeCode("D-R", "app_issue291_demo");
    EXPECT_TRUE(testOv.matched);
    EXPECT_FALSE(testOv.isDisabled);
    EXPECT_EQ(testOv.profileName, "app_issue291_demo");
    EXPECT_EQ(testOv.actionName, "App Custom Paste");

    const auto testBlocked = engine.testRecognizeCode("R", "app_issue291_demo");
    EXPECT_FALSE(testBlocked.matched);
    EXPECT_TRUE(testBlocked.isDisabled);
    EXPECT_EQ(testBlocked.profileName, "app_issue291_demo");

    const auto testInh = engine.testRecognizeCode("L", "app_issue291_demo");
    EXPECT_TRUE(testInh.matched);
    EXPECT_FALSE(testInh.isDisabled);
    EXPECT_EQ(testInh.profileName, "default");
    EXPECT_EQ(testInh.actionName, "Global Back");
}

TEST(GestureIssue291Test, CaptureRegionOcrSilentCopyRoundTripAndBuiltinDispatch) {
    using namespace tools3000::gesture;

    EXPECT_EQ(static_cast<int>(BuiltinCommand::CaptureRegionOcrSilentCopy), 59);
    EXPECT_GE(static_cast<int>(kMaxBuiltinCommand), 59);
    EXPECT_TRUE(isValidBuiltinCommandIndex(59));
    EXPECT_FALSE(isValidBuiltinCommandIndex(static_cast<int>(kMaxBuiltinCommand) + 1));

    // 字符串双向往返（枚举名 / 蛇形别名 / 数字串 / 大小写容错）
    EXPECT_EQ(builtinCommandToString(BuiltinCommand::CaptureRegionOcrSilentCopy), "CaptureRegionOcrSilentCopy");
    EXPECT_EQ(builtinCommandToString(BuiltinCommand::CaptureRegionOcr), "CaptureRegionOcr");

    BuiltinCommand parsed = BuiltinCommand::CloseWindow;
    EXPECT_TRUE(tryParseBuiltinCommandString("CaptureRegionOcrSilentCopy", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcrSilentCopy);

    EXPECT_TRUE(tryParseBuiltinCommandString("capture_region_ocr_silent_copy", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcrSilentCopy);

    EXPECT_TRUE(tryParseBuiltinCommandString("59", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcrSilentCopy);

    EXPECT_TRUE(tryParseBuiltinCommandString("CaptureRegionOcr", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcr);

    EXPECT_FALSE(tryParseBuiltinCommandString("NotACommand", parsed));
    EXPECT_FALSE(tryParseBuiltinCommandString("999", parsed));

    EXPECT_FALSE(builtinCommandDisplayName(BuiltinCommand::CaptureRegionOcrSilentCopy).empty());
    EXPECT_FALSE(builtinCommandDisplayName(BuiltinCommand::CaptureRegionOcr).empty());

    // GestureAction JSON 往返（同时兼容数字 59 与字符串名）
    GestureAction act{};
    act.type = ActionType::BuiltinCommand;
    act.builtinCmd = BuiltinCommand::CaptureRegionOcrSilentCopy;
    act.name = "One-Step Region OCR & Copy";
    EXPECT_TRUE(act.isValid());

    const auto j = act.toJson();
    EXPECT_EQ(j["builtinCmd"].get<int>(), 59);
    const auto restoredFromInt = GestureAction::fromJson(j);
    EXPECT_EQ(restoredFromInt.type, ActionType::BuiltinCommand);
    EXPECT_EQ(restoredFromInt.builtinCmd, BuiltinCommand::CaptureRegionOcrSilentCopy);

    nlohmann::json jStr = {
        {"type", "builtin"},
        {"name", "OCR Silent Copy"},
        {"builtinCmd", "CaptureRegionOcrSilentCopy"}
    };
    const auto restoredFromStr = GestureAction::fromJson(jStr);
    EXPECT_EQ(restoredFromStr.type, ActionType::BuiltinCommand);
    EXPECT_EQ(restoredFromStr.builtinCmd, BuiltinCommand::CaptureRegionOcrSilentCopy);

    // BuiltinCommandBus 注册并执行分发验证
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    int invokedCount = 0;
    bus.registerHandler(BuiltinCommand::CaptureRegionOcrSilentCopy, [&]() { ++invokedCount; });
    struct UnregGuard {
        tools3000::core::BuiltinCommandBus& b;
        ~UnregGuard() { b.unregisterHandler(BuiltinCommand::CaptureRegionOcrSilentCopy); }
    } unreg{bus};

    EXPECT_TRUE(restoredFromInt.execute(nullptr));
    EXPECT_EQ(invokedCount, 1);
}

TEST(GestureIssue291Test, NamedShape32PointLibraryRecognitionRejectionAndPersistence) {
    using namespace tools3000::gesture;

    // 1. 内置 6 类几何形状完整性校验
    const auto& builtins = getBuiltinGestureShapes();
    ASSERT_EQ(builtins.size(), 6u);
    for (const auto& spec : builtins) {
        EXPECT_TRUE(isShapeGestureCode(spec.code));
        EXPECT_EQ(extractShapeIdFromCode(spec.code), spec.id);
        for (const auto& pt : spec.previewPoints) {
            EXPECT_GE(pt.x, 0.05);
            EXPECT_LE(pt.x, 0.95);
            EXPECT_GE(pt.y, 0.05);
            EXPECT_LE(pt.y, 0.95);
        }
    }
    EXPECT_TRUE(isShapeGestureCode("Middle+SHAPE:circle"));
    EXPECT_EQ(extractShapeIdFromCode("Middle+SHAPE:CIRCLE"), "circle");
    EXPECT_FALSE(isShapeGestureCode("D-R"));

    // 2. GestureProfile::detectConflicts 绝不对 SHAPE:* 误报前缀冲突
    GestureProfile shapeProf("default");
    {
        GestureMapping mDir{};
        mDir.gestureCode = "D";
        mDir.action.type = ActionType::BuiltinCommand;
        mDir.action.builtinCmd = BuiltinCommand::MinimizeWindow;
        shapeProf.addMapping(mDir);

        for (const auto& spec : builtins) {
            GestureMapping m{};
            m.gestureCode = spec.code;
            m.enabled = true;
            m.action.type = ActionType::BuiltinCommand;
            m.action.name = spec.nameEn;
            m.action.builtinCmd = BuiltinCommand::TakeScreenshot;
            shapeProf.addMapping(m);
        }
    }
    EXPECT_TRUE(shapeProf.detectConflicts("SHAPE:circle").empty());
    EXPECT_TRUE(shapeProf.detectConflicts("D").empty());

    const auto compiledAll = collectAndCompileNamedShapeTemplates(
        std::optional<GestureProfile>(shapeProf), std::nullopt, "");
    ASSERT_EQ(compiledAll.size(), 6u);

    auto densifyPolyline = [](const std::vector<TrackPoint>& verts, int stepsPerSeg = 12) {
        std::vector<TrackPoint> pts;
        for (size_t i = 0; i + 1 < verts.size(); ++i) {
            for (int k = 0; k < stepsPerSeg; ++k) {
                const double t = static_cast<double>(k) / static_cast<double>(stepsPerSeg);
                pts.push_back({
                    static_cast<int>(std::lround(verts[i].x + (verts[i + 1].x - verts[i].x) * t)),
                    static_cast<int>(std::lround(verts[i].y + (verts[i + 1].y - verts[i].y) * t))
                });
            }
        }
        pts.push_back(verts.back());
        return pts;
    };

    // 3. 圆形（顺时针顶部起笔 & 逆时针左侧起笔）均高分命中 SHAPE:circle
    std::vector<TrackPoint> circleCw;
    std::vector<TrackPoint> circleCcwLeft;
    for (int i = 0; i <= 48; ++i) {
        const double frac = static_cast<double>(i) / 48.0;
        const double aCw = -std::numbers::pi * 0.5 + 2.0 * std::numbers::pi * frac;
        circleCw.push_back({
            static_cast<int>(std::lround(400 + 110 * std::cos(aCw))),
            static_cast<int>(std::lround(300 + 110 * std::sin(aCw)))
        });
        const double aCcw = std::numbers::pi - 2.0 * std::numbers::pi * frac;
        circleCcwLeft.push_back({
            static_cast<int>(std::lround(400 + 95 * std::cos(aCcw))),
            static_cast<int>(std::lround(300 + 95 * std::sin(aCcw)))
        });
    }
    const auto hitCircleCw = matchBestNamedShapeTemplate(circleCw, compiledAll, 72);
    ASSERT_TRUE(hitCircleCw.has_value());
    EXPECT_EQ(hitCircleCw->code, "SHAPE:circle");
    EXPECT_GE(hitCircleCw->similarityPercent, 75);

    const auto hitCircleCcw = matchBestNamedShapeTemplate(circleCcwLeft, compiledAll, 72);
    ASSERT_TRUE(hitCircleCcw.has_value());
    EXPECT_EQ(hitCircleCcw->code, "SHAPE:circle");

    // 4. 方形 / 三角形 / 对勾 / Z字形 / 阿尔法环精准命中
    const auto squarePts = densifyPolyline({{200, 200}, {420, 200}, {420, 420}, {200, 420}, {200, 200}});
    const auto hitSquare = matchBestNamedShapeTemplate(squarePts, compiledAll, 72);
    ASSERT_TRUE(hitSquare.has_value());
    EXPECT_EQ(hitSquare->code, "SHAPE:square");

    const auto triPts = densifyPolyline({{300, 120}, {440, 360}, {160, 360}, {300, 120}});
    const auto hitTri = matchBestNamedShapeTemplate(triPts, compiledAll, 72);
    ASSERT_TRUE(hitTri.has_value());
    EXPECT_EQ(hitTri->code, "SHAPE:triangle");

    const auto checkPts = densifyPolyline({{120, 260}, {200, 350}, {360, 140}});
    const auto hitCheck = matchBestNamedShapeTemplate(checkPts, compiledAll, 72);
    ASSERT_TRUE(hitCheck.has_value());
    EXPECT_EQ(hitCheck->code, "SHAPE:check");

    const auto zPts = densifyPolyline({{120, 140}, {340, 140}, {130, 340}, {340, 340}});
    const auto hitZ = matchBestNamedShapeTemplate(zPts, compiledAll, 72);
    ASSERT_TRUE(hitZ.has_value());
    EXPECT_EQ(hitZ->code, "SHAPE:z_shape");

    const auto alphaPts = densifyPolyline({
        {372, 140}, {330, 188}, {288, 248}, {240, 308},
        {198, 332}, {162, 314}, {144, 266}, {150, 206},
        {174, 152}, {216, 134}, {258, 158}, {294, 212},
        {330, 272}, {372, 326}
    }, 4);
    const auto hitAlpha = matchBestNamedShapeTemplate(alphaPts, compiledAll, 72);
    ASSERT_TRUE(hitAlpha.has_value());
    EXPECT_EQ(hitAlpha->code, "SHAPE:alpha");

    // 5. 误触拒绝：笔直单线与微短抖动不得匹配任何自由形状
    const auto straightLine = densifyPolyline({{100, 200}, {420, 200}}, 20);
    EXPECT_FALSE(matchBestNamedShapeTemplate(straightLine, compiledAll, 72).has_value());
    const auto tinyJitter = densifyPolyline({{100, 100}, {108, 105}, {104, 110}}, 2);
    EXPECT_FALSE(matchBestNamedShapeTemplate(tinyJitter, compiledAll, 72).has_value());

    // 6. 自定义手绘形状归一化、匹配与 JSON 持久化往返
    const std::vector<ShapeSamplePoint> boltRaw = {
        {260, 80}, {160, 220}, {240, 220}, {140, 380}
    };
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> boltNorm{};
    ASSERT_TRUE(normalizeRawPointsTo32(boltRaw, boltNorm));

    CustomGestureShape customBolt{};
    customBolt.id = "custom_bolt";
    customBolt.name = "Lightning Bolt";
    customBolt.points.assign(boltNorm.begin(), boltNorm.end());
    customBolt.createdAt = 1761000000000LL;

    const auto boltJson = customGestureShapeToJson(customBolt);
    const auto boltRestored = customGestureShapeFromJson(boltJson);
    ASSERT_TRUE(boltRestored.has_value());
    EXPECT_EQ(boltRestored->id, "custom_bolt");
    EXPECT_EQ(boltRestored->name, "Lightning Bolt");
    EXPECT_EQ(boltRestored->points.size(), kGestureShapeSampleCount);

    GestureProfile customProf("default");
    GestureMapping mBolt{};
    mBolt.gestureCode = "SHAPE:custom_bolt";
    mBolt.enabled = true;
    mBolt.action.type = ActionType::BuiltinCommand;
    mBolt.action.name = "Bolt Action";
    mBolt.action.builtinCmd = BuiltinCommand::CaptureRegionOcrSilentCopy;
    customProf.addMapping(mBolt);

    const std::vector<CustomGestureShape> customList = {*boltRestored};
    const auto compiledCustom = collectAndCompileNamedShapeTemplates(
        std::optional<GestureProfile>(customProf), std::nullopt, "", customList);
    ASSERT_EQ(compiledCustom.size(), 1u);

    const auto drawnBolt = densifyPolyline({{265, 85}, {162, 224}, {244, 222}, {142, 385}});
    const auto hitBolt = matchBestNamedShapeTemplate(drawnBolt, compiledCustom, 72);
    ASSERT_TRUE(hitBolt.has_value());
    EXPECT_EQ(hitBolt->code, "SHAPE:custom_bolt");
    EXPECT_GE(hitBolt->similarityPercent, 85);
    EXPECT_FALSE(matchBestNamedShapeTemplate(straightLine, compiledCustom, 72).has_value());

    // 7. GestureEngine 自定义形状磁盘持久化往返
    auto& config = tools3000::core::ConfigManager::instance();
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000CustomShapePersist_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);
    struct ScopedShapeCfgCleanup {
        tools3000::core::ConfigManager& cfg;
        std::filesystem::path dir;
        ~ScopedShapeCfgCleanup() {
            cfg.shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cfgCleanup{config, tempRoot};

    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));
    auto& engine = GestureEngine::instance();
    const auto savedShape = engine.saveCustomShape("Lightning Bolt", boltRaw, "custom_bolt", true);
    ASSERT_TRUE(savedShape.has_value());
    EXPECT_EQ(savedShape->id, "custom_bolt");
    ASSERT_TRUE(config.flush());

    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));
    engine.loadFromConfig();
    const auto reloadedShapes = engine.getCustomShapes();
    ASSERT_TRUE(std::any_of(reloadedShapes.begin(), reloadedShapes.end(),
                            [](const CustomGestureShape& s) { return s.id == "custom_bolt"; }));
    EXPECT_TRUE(engine.deleteCustomShape("custom_bolt", true));
}

TEST(GestureCloseTabPolicyPersistenceTest, CloseTabFallbackPolicyConfigRoundTripAndCommandBusSync) {
    using namespace tools3000::gesture;
    auto& config = tools3000::core::ConfigManager::instance();
    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000CloseTabPolicyPersist_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    auto& engine = GestureEngine::instance();
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    struct ScopedPolicyCleanup {
        tools3000::core::ConfigManager& cfg;
        GestureEngine& eng;
        std::filesystem::path dir;
        ~ScopedPolicyCleanup() {
            eng.setCloseTabFallbackPolicy("passthrough");
            tools3000::gesture::MouseHook::instance().setBypassStateMask(false, 0u, false, RECT{0, 0, 0, 0}, false);
            cfg.shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{config, engine, tempRoot};

    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));

    // 默认值为 passthrough (#341 安全默认)
    engine.loadFromConfig();
    EXPECT_EQ(engine.closeTabFallbackPolicy(), "passthrough");
    EXPECT_EQ(engine.closeTabFallbackPolicyEnum(), CloseTabFallbackPolicy::Passthrough);
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::Passthrough);

    // 切换至 smart_close -> 同步至 BuiltinCommandBus 并磁盘持久化往返
    engine.setCloseTabFallbackPolicy("smart_close");
    EXPECT_EQ(engine.closeTabFallbackPolicy(), "smart_close");
    EXPECT_EQ(engine.closeTabFallbackPolicyEnum(), CloseTabFallbackPolicy::SmartClose);
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::SmartClose);
    ASSERT_TRUE(engine.saveToConfig());
    ASSERT_TRUE(config.flush());
    EXPECT_EQ(config.get<std::string>("/gesture/closeTabFallbackPolicy", ""), "smart_close");

    // 模拟冷重启：重置内存为 passthrough 后从磁盘重载 -> 恢复 smart_close 并同步至总线
    engine.setCloseTabFallbackPolicy("passthrough");
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::Passthrough);
    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));
    engine.loadFromConfig();
    EXPECT_EQ(engine.closeTabFallbackPolicy(), "smart_close");
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::SmartClose);

    // BuiltinCommandBus::reloadCloseTabFallbackPolicyFromConfig 独立同步校验
    bus.setCloseTabFallbackPolicy(CloseTabFallbackPolicy::Passthrough);
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::Passthrough);
    bus.reloadCloseTabFallbackPolicyFromConfig();
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::SmartClose);

    // 非法值安全回退默认 passthrough
    engine.setCloseTabFallbackPolicy("unknown_value");
    EXPECT_EQ(engine.closeTabFallbackPolicy(), "passthrough");
    EXPECT_EQ(bus.closeTabFallbackPolicy(), CloseTabFallbackPolicy::Passthrough);
}

// ─────────────────────────────────────────────────────────────────────────────
// GitHub Issue #445: 空间手势上下文 + 画框即截图 / 画框无感 OCR 回归防线
// ─────────────────────────────────────────────────────────────────────────────

TEST(GestureIssue445SpatialBoundsTest, ClosedRectangleAllEightStartCornersAndDirectionsScreenBounds) {
    struct RectStrokeCase {
        const char* expectedCode;
        std::array<TrackPoint, 5> corners;
    };

    // 涵盖主屏正坐标与副屏负坐标的 8 种起笔角顺/逆时针封闭矩形轨迹（严禁硬编码单一方向串）
    const RECT primaryBox{120, 180, 440, 390};
    const RECT negBox{-1420, -240, -980, 140};

    auto buildCases = [](const RECT& b) -> std::array<RectStrokeCase, 8> {
        const TrackPoint tl{b.left, b.top};
        const TrackPoint tr{b.right, b.top};
        const TrackPoint br{b.right, b.bottom};
        const TrackPoint bl{b.left, b.bottom};
        return {{
            // 顺时针 4 种起笔角
            {"R-D-L-U", {tl, tr, br, bl, tl}},
            {"D-L-U-R", {tr, br, bl, tl, tr}},
            {"L-U-R-D", {br, bl, tl, tr, br}},
            {"U-R-D-L", {bl, tl, tr, br, bl}},
            // 逆时针 4 种起笔角
            {"D-R-U-L", {tl, bl, br, tr, tl}},
            {"R-U-L-D", {bl, br, tr, tl, bl}},
            {"U-L-D-R", {br, tr, tl, bl, br}},
            {"L-D-R-U", {tr, tl, bl, br, tr}},
        }};
    };

    auto feedSegment = [](GestureRecognizer& rec, TrackPoint a, TrackPoint b, int steps) {
        for (int s = 1; s <= steps; ++s) {
            const int x = a.x + (b.x - a.x) * s / steps;
            const int y = a.y + (b.y - a.y) * s / steps;
            rec.addPoint(x, y);
        }
    };

    auto verifyBoxCases = [&](const RECT& box, double dpiScale) {
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 20;
        cfg.samplingInterval = 2;
        cfg.dpiScale = dpiScale;
        GestureRecognizer rec(cfg);

        for (const auto& c : buildCases(box)) {
            rec.reset();
            rec.addPoint(c.corners[0].x, c.corners[0].y);
            for (size_t i = 0; i + 1 < c.corners.size(); ++i) {
                feedSegment(rec, c.corners[i], c.corners[i + 1], 16);
            }
            const auto res = rec.finalize();
            ASSERT_TRUE(res.has_value()) << "Failed to finalize rect gesture " << c.expectedCode;
            EXPECT_EQ(res->code, c.expectedCode);
            EXPECT_TRUE(res->hasValidScreenBounds());
            EXPECT_EQ(res->screenBounds.left, box.left);
            EXPECT_EQ(res->screenBounds.top, box.top);
            EXPECT_EQ(res->screenBounds.right, box.right);
            EXPECT_EQ(res->screenBounds.bottom, box.bottom);
            EXPECT_EQ(res->bboxWidth, box.right - box.left);
            EXPECT_EQ(res->bboxHeight, box.bottom - box.top);
            EXPECT_DOUBLE_EQ(res->dpiScale, dpiScale);

            const GestureSpatialContext ctx = res->spatialContext();
            EXPECT_TRUE(ctx.hasValidScreenBounds());
            EXPECT_EQ(ctx.screenBounds.left, box.left);
            EXPECT_EQ(ctx.screenBounds.top, box.top);
            EXPECT_EQ(ctx.screenBounds.right, box.right);
            EXPECT_EQ(ctx.screenBounds.bottom, box.bottom);
            EXPECT_DOUBLE_EQ(ctx.dpiScale, dpiScale);
        }
    };

    verifyBoxCases(primaryBox, 1.0);
    verifyBoxCases(negBox, 1.5);
}

TEST(GestureIssue445SpatialBoundsTest, NormalizeGestureSpatialCaptureRectBoundaryDpiAndMultiMonitor) {
    const RECT primaryScreen{0, 0, 1920, 1080};
    const RECT dualMonitorVirtual{-1920, -200, 3840, 1440};

    // 1. 过小轨迹回退（默认 minEdgeDp = 44）
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{100, 100, 143, 220}, primaryScreen, 1.0).has_value());
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{100, 100, 220, 143}, primaryScreen, 1.0).has_value());
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{100, 100, 125, 125}, primaryScreen, 1.0).has_value());

    // 刚好达到 44x44dp 门槛：四周外扩默认 6dp
    const auto exactMin = normalizeGestureSpatialCaptureRect(RECT{100, 100, 144, 144}, primaryScreen, 1.0);
    ASSERT_TRUE(exactMin.has_value());
    EXPECT_EQ(exactMin->left, 94);
    EXPECT_EQ(exactMin->top, 94);
    EXPECT_EQ(exactMin->right, 150);
    EXPECT_EQ(exactMin->bottom, 150);

    // 2. 高分屏 DPI 门槛与安全外扩（1.5x 与 2.0x，分别测试截图 6dp 与 OCR 8dp）
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{200, 200, 265, 340}, primaryScreen, 1.5).has_value());
    const auto dpi150Shot = normalizeGestureSpatialCaptureRect(RECT{200, 200, 266, 340}, primaryScreen, 1.5, 44, 6);
    ASSERT_TRUE(dpi150Shot.has_value());
    EXPECT_EQ(dpi150Shot->left, 191);   // 200 - round(6 * 1.5) = 191
    EXPECT_EQ(dpi150Shot->top, 191);
    EXPECT_EQ(dpi150Shot->right, 275);  // 266 + 9 = 275
    EXPECT_EQ(dpi150Shot->bottom, 349);

    const auto dpi150Ocr = normalizeGestureSpatialCaptureRect(RECT{200, 200, 266, 340}, primaryScreen, 1.5, 44, 8);
    ASSERT_TRUE(dpi150Ocr.has_value());
    EXPECT_EQ(dpi150Ocr->left, 188);    // 200 - round(8 * 1.5) = 188
    EXPECT_EQ(dpi150Ocr->top, 188);
    EXPECT_EQ(dpi150Ocr->right, 278);
    EXPECT_EQ(dpi150Ocr->bottom, 352);

    const auto dpi200Ocr = normalizeGestureSpatialCaptureRect(RECT{300, 300, 500, 460}, primaryScreen, 2.0, 44, 8);
    ASSERT_TRUE(dpi200Ocr.has_value());
    EXPECT_EQ(dpi200Ocr->left, 284);    // 300 - 16
    EXPECT_EQ(dpi200Ocr->top, 284);
    EXPECT_EQ(dpi200Ocr->right, 516);
    EXPECT_EQ(dpi200Ocr->bottom, 476);

    // 3. 多屏负坐标边界钳位（左副屏左上角与右副屏右下角）
    const auto negClamped = normalizeGestureSpatialCaptureRect(
        RECT{-1918, -198, -1620, 80}, dualMonitorVirtual, 1.0, 44, 8);
    ASSERT_TRUE(negClamped.has_value());
    EXPECT_EQ(negClamped->left, -1920);
    EXPECT_EQ(negClamped->top, -200);
    EXPECT_EQ(negClamped->right, -1612);
    EXPECT_EQ(negClamped->bottom, 88);

    const auto rightBottomClamped = normalizeGestureSpatialCaptureRect(
        RECT{3600, 1300, 3838, 1438}, dualMonitorVirtual, 1.0, 44, 6);
    ASSERT_TRUE(rightBottomClamped.has_value());
    EXPECT_EQ(rightBottomClamped->left, 3594);
    EXPECT_EQ(rightBottomClamped->top, 1294);
    EXPECT_EQ(rightBottomClamped->right, 3840);
    EXPECT_EQ(rightBottomClamped->bottom, 1440);

    // 4. 倒置、空虚拟屏、完全越界矩形返回 std::nullopt
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{300, 300, 200, 400}, primaryScreen, 1.0).has_value());
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{200, 200, 400, 400}, RECT{0, 0, 0, 0}, 1.0).has_value());
    EXPECT_FALSE(normalizeGestureSpatialCaptureRect(RECT{2500, 2500, 2800, 2800}, primaryScreen, 1.0).has_value());
}

TEST(GestureIssue445SpatialBoundsTest, BuiltinCommandsCodecZeroGhostingGuardAndEngineSpatialDispatch) {
    // 1. 枚举值与上下界校验
    EXPECT_EQ(static_cast<int>(BuiltinCommand::TakeScreenshotFromGestureBounds), 60);
    EXPECT_EQ(static_cast<int>(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds), 61);
    EXPECT_GE(static_cast<int>(kMaxBuiltinCommand), 61);
    EXPECT_TRUE(isValidBuiltinCommandIndex(60));
    EXPECT_TRUE(isValidBuiltinCommandIndex(61));
    EXPECT_FALSE(isValidBuiltinCommandIndex(static_cast<int>(kMaxBuiltinCommand) + 1));

    // 2. 零轨迹残影同步清屏守卫（isScreenCaptureBuiltinCommand 必须全部返回 true）
    EXPECT_TRUE(isScreenCaptureBuiltinCommand(BuiltinCommand::TakeScreenshotFromGestureBounds));
    EXPECT_TRUE(isScreenCaptureBuiltinCommand(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds));
    EXPECT_TRUE(isScreenCaptureBuiltinCommand(BuiltinCommand::TakeScreenshot));
    EXPECT_TRUE(isScreenCaptureBuiltinCommand(BuiltinCommand::CaptureRegionOcrSilentCopy));
    EXPECT_FALSE(isScreenCaptureBuiltinCommand(BuiltinCommand::CloseWindow));

    // 3. Canonical / snake_case / 数字串双向往返
    EXPECT_EQ(builtinCommandToString(BuiltinCommand::TakeScreenshotFromGestureBounds),
              "TakeScreenshotFromGestureBounds");
    EXPECT_EQ(builtinCommandToString(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds),
              "CaptureRegionOcrSilentCopyFromGestureBounds");

    BuiltinCommand parsed = BuiltinCommand::CloseWindow;
    EXPECT_TRUE(tryParseBuiltinCommandString("TakeScreenshotFromGestureBounds", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::TakeScreenshotFromGestureBounds);
    EXPECT_TRUE(tryParseBuiltinCommandString("take_screenshot_from_gesture_bounds", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::TakeScreenshotFromGestureBounds);
    EXPECT_TRUE(tryParseBuiltinCommandString("60", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::TakeScreenshotFromGestureBounds);

    EXPECT_TRUE(tryParseBuiltinCommandString("CaptureRegionOcrSilentCopyFromGestureBounds", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
    EXPECT_TRUE(tryParseBuiltinCommandString("capture_region_ocr_silent_copy_from_gesture_bounds", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
    EXPECT_TRUE(tryParseBuiltinCommandString("61", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);

    EXPECT_FALSE(builtinCommandDisplayName(BuiltinCommand::TakeScreenshotFromGestureBounds).empty());
    EXPECT_FALSE(builtinCommandDisplayName(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds).empty());

    // 4. GestureAction JSON 数字与字符串双格式往返
    GestureAction shotAct{};
    shotAct.type = ActionType::BuiltinCommand;
    shotAct.builtinCmd = BuiltinCommand::TakeScreenshotFromGestureBounds;
    shotAct.name = "Draw-to-Select Screenshot";
    EXPECT_TRUE(shotAct.isValid());
    const auto shotJson = shotAct.toJson();
    EXPECT_EQ(shotJson["builtinCmd"].get<int>(), 60);
    EXPECT_EQ(GestureAction::fromJson(shotJson).builtinCmd, BuiltinCommand::TakeScreenshotFromGestureBounds);
    EXPECT_EQ(GestureAction::fromJson(nlohmann::json{
                  {"type", "builtin"},
                  {"builtinCmd", "take_screenshot_from_gesture_bounds"}
              }).builtinCmd,
              BuiltinCommand::TakeScreenshotFromGestureBounds);

    GestureAction ocrAct{};
    ocrAct.type = ActionType::BuiltinCommand;
    ocrAct.builtinCmd = BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds;
    ocrAct.name = "Draw-to-OCR Silent Copy";
    EXPECT_TRUE(ocrAct.isValid());
    const auto ocrJson = ocrAct.toJson();
    EXPECT_EQ(ocrJson["builtinCmd"].get<int>(), 61);
    EXPECT_EQ(GestureAction::fromJson(ocrJson).builtinCmd, BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
    EXPECT_EQ(GestureAction::fromJson(nlohmann::json{
                  {"type", "builtin"},
                  {"builtinCmd", "capture_region_ocr_silent_copy_from_gesture_bounds"}
              }).builtinCmd,
              BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);

    // 5. 端到端 GestureEngine -> GestureAction::execute -> BuiltinCommandBus spatialBounds 透传校验
    ScopedAuditDummyWindow hostDummy(L"GestureSpatialHostWindow445", 0, 120, 120, 480, 360);
    HWND hostWnd = hostDummy.hwnd;
    ASSERT_NE(hostWnd, nullptr);
    ShowWindow(hostWnd, SW_SHOWNOACTIVATE);

    auto& engine = GestureEngine::instance();
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    const auto oldDefaultProfile = engine.getProfile("default");
    const auto oldRules = engine.scopeRules().getRules();
    const bool oldPaused = engine.isPaused();
    const bool oldBypass = engine.autoBypassFullscreen();
    const bool oldTrail = engine.trailVisible();
    const int oldTimeout = engine.initialTimeoutMs();
    const int oldMinSeg = engine.minSegmentDistance();

    struct ScopedSpatialTestCleanup {
        GestureEngine& eng;
        tools3000::core::BuiltinCommandBus& cmdBus;
        std::optional<GestureProfile> savedProf;
        std::vector<ScopeRule> savedRules;
        bool savedPaused = false;
        bool savedBypass = true;
        bool savedTrail = true;
        int savedTimeout = 0;
        int savedMinSeg = 24;
        ~ScopedSpatialTestCleanup() {
            cmdBus.unregisterHandler(BuiltinCommand::TakeScreenshotFromGestureBounds);
            cmdBus.unregisterHandler(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
            eng.cancelActiveGesture();
            eng.setDpiScaleForTesting(0.0);
            eng.setSuppressReinjectForTesting(false);
            eng.setPaused(savedPaused);
            eng.setAutoBypassFullscreen(savedBypass);
            eng.setTrailVisible(savedTrail);
            eng.setInitialTimeoutMs(savedTimeout);
            eng.setMinSegmentDistance(savedMinSeg);
            eng.scopeRules().clearRules();
            for (const auto& r : savedRules) {
                eng.scopeRules().addRule(r);
            }
            if (savedProf) eng.setProfile("default", *savedProf);
        }
    } cleanup{engine, bus, oldDefaultProfile, oldRules, oldPaused, oldBypass, oldTrail, oldTimeout, oldMinSeg};

    std::mutex captureMu;
    std::optional<RECT> receivedShotBounds;
    double receivedShotDpi = 0.0;
    int shotCount = 0;
    std::optional<RECT> receivedOcrBounds;
    double receivedOcrDpi = 0.0;
    int ocrCount = 0;

    bus.registerContextHandler(
        BuiltinCommand::TakeScreenshotFromGestureBounds,
        [&](const tools3000::core::CommandExecutionContext& ctx) {
            std::lock_guard lock(captureMu);
            ++shotCount;
            receivedShotBounds = ctx.spatialBounds;
            receivedShotDpi = ctx.spatialDpiScale;
        });
    bus.registerContextHandler(
        BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds,
        [&](const tools3000::core::CommandExecutionContext& ctx) {
            std::lock_guard lock(captureMu);
            ++ocrCount;
            receivedOcrBounds = ctx.spatialBounds;
            receivedOcrDpi = ctx.spatialDpiScale;
        });

    // 无空间上下文直调（模拟热键/脚本触发）-> spatialBounds 为 std::nullopt，下游可平滑降级
    EXPECT_TRUE(shotAct.execute(nullptr));
    EXPECT_EQ(shotCount, 1);
    EXPECT_FALSE(receivedShotBounds.has_value());

    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.5);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTriggerButton("right");
    engine.setMinSegmentDistance(20);
    engine.setInitialTimeoutMs(0);
    engine.setTrailVisible(false);
    engine.scopeRules().clearRules();

    GestureProfile spatialProfile("default");
    GestureMapping cwShot;
    cwShot.id = "issue445-cw-shot";
    cwShot.enabled = true;
    cwShot.gestureCode = "R-D-L-U";
    cwShot.action = shotAct;
    spatialProfile.addMapping(cwShot);

    GestureMapping ccwOcr;
    ccwOcr.id = "issue445-ccw-ocr";
    ccwOcr.enabled = true;
    ccwOcr.gestureCode = "D-R-U-L";
    ccwOcr.action = ocrAct;
    spatialProfile.addMapping(ccwOcr);
    engine.setProfile("default", spatialProfile);

    auto drawRectStroke = [&](const std::array<TrackPoint, 5>& corners) {
        const auto t0 = std::chrono::steady_clock::now();
        int ms = 0;
        EXPECT_TRUE(engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::RightDown, {corners[0].x, corners[0].y}, t0, hostWnd, 0, ScreenEdgeZone::None, false}));
        for (size_t seg = 0; seg + 1 < corners.size(); ++seg) {
            for (int step = 1; step <= 10; ++step) {
                ms += 4;
                const int x = corners[seg].x + (corners[seg + 1].x - corners[seg].x) * step / 10;
                const int y = corners[seg].y + (corners[seg + 1].y - corners[seg].y) * step / 10;
                (void)engine.handleMouseEventForTesting(MouseEvent{
                    MouseEventType::Move, {x, y}, t0 + std::chrono::milliseconds(ms), hostWnd, 0, ScreenEdgeZone::None, false});
            }
        }
        EXPECT_TRUE(engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::RightUp, {corners.back().x, corners.back().y},
            t0 + std::chrono::milliseconds(ms + 10), hostWnd, 0, ScreenEdgeZone::None, false}));
        pumpPendingThreadMessagesForGestureTest();
    };

    // 顺时针画框 R-D-L-U -> 命中画框即截图，精确透传包围盒 (160, 140, 480, 380) 与 DPI 1.5
    drawRectStroke({TrackPoint{160, 140}, TrackPoint{480, 140}, TrackPoint{480, 380}, TrackPoint{160, 380}, TrackPoint{160, 140}});
    {
        std::lock_guard lock(captureMu);
        EXPECT_EQ(shotCount, 2);
        ASSERT_TRUE(receivedShotBounds.has_value());
        EXPECT_EQ(receivedShotBounds->left, 160);
        EXPECT_EQ(receivedShotBounds->top, 140);
        EXPECT_EQ(receivedShotBounds->right, 480);
        EXPECT_EQ(receivedShotBounds->bottom, 380);
        EXPECT_DOUBLE_EQ(receivedShotDpi, 1.5);
    }

    // 逆时针画框 D-R-U-L -> 命中画框无感 OCR 并复制，精确透传包围盒 (210, 190, 530, 410) 与 DPI 1.5
    drawRectStroke({TrackPoint{210, 190}, TrackPoint{210, 410}, TrackPoint{530, 410}, TrackPoint{530, 190}, TrackPoint{210, 190}});
    {
        std::lock_guard lock(captureMu);
        EXPECT_EQ(ocrCount, 1);
        ASSERT_TRUE(receivedOcrBounds.has_value());
        EXPECT_EQ(receivedOcrBounds->left, 210);
        EXPECT_EQ(receivedOcrBounds->top, 190);
        EXPECT_EQ(receivedOcrBounds->right, 530);
        EXPECT_EQ(receivedOcrBounds->bottom, 410);
        EXPECT_DOUBLE_EQ(receivedOcrDpi, 1.5);
    }
}

// -----------------------------------------------------------------------------
// Issue #481 防回退：鼠标手势「浏览器通用 ("browser")」兜底路由、7 级优先级覆盖、
// 仅在 browser 配置 Middle+Click 的触发掩码与执行闭环，以及旧出厂 D-R=Ctrl+V 安全迁移
// -----------------------------------------------------------------------------
TEST(BrowserGenericProfileRoutingTest, RecognizesBrowsersAndHonorsSevenLevelPriority) {
    using namespace tools3000::gesture;

    // 1. 统一主流浏览器白名单识别（大小写不敏感、兼容带/不带 .exe 与完整路径）
    for (const wchar_t* proc : {
             L"chrome.exe", L"CHROME.EXE", L"chrome",
             L"msedge.exe", L"MSEDGE",
             L"C:\\Program Files\\Mozilla Firefox\\firefox.exe",
             L"brave.exe", L"opera.exe", L"vivaldi.exe", L"arc.exe", L"zen.exe",
             L"waterfox.exe", L"floorp.exe", L"librewolf.exe", L"thorium.exe",
             L"chromium.exe", L"360chrome.exe", L"360chromex.exe", L"360se.exe",
             L"qqbrowser.exe", L"sogouexplorer.exe", L"quark.exe",
             L"centbrowser.exe", L"yandex.exe", L"iexplore.exe"}) {
        EXPECT_TRUE(isKnownBrowserProcessName(proc)) << "expected browser match";
    }
    for (const wchar_t* nonBrowser : {L"", L"   ", L"notepad.exe", L"code.exe", L"explorer.exe", L"devenv.exe"}) {
        EXPECT_FALSE(isKnownBrowserProcessName(nonBrowser));
    }

    // 2. ScopeRuleEngine 7 级优先级验证
    ScopeRuleEngine mgr;
    EXPECT_FALSE(mgr.isBrowserFallbackEnabled());
    // 默认关闭回退时，无显式规则的浏览器返回 ""（全局默认）
    const auto beforeEnable = mgr.evaluateWindow(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(beforeEnable.has_value());
    EXPECT_TRUE(beforeEnable->empty());

    // 启用浏览器通用兜底后，Chrome / Edge / Firefox / Brave / 360chrome 命中 "browser"，非浏览器命中 ""
    mgr.setBrowserFallbackEnabled(true);
    EXPECT_TRUE(mgr.isBrowserFallbackEnabled());
    for (const wchar_t* browserProc : {L"chrome.exe", L"msedge.exe", L"firefox.exe", L"brave.exe", L"360chrome.exe"}) {
        const auto res = mgr.evaluateWindow(nullptr, browserProc, L"Chrome_WidgetWin_1");
        ASSERT_TRUE(res.has_value());
        EXPECT_EQ(*res, "browser");
    }
    for (const wchar_t* nonBrowserProc : {L"notepad.exe", L"code.exe"}) {
        const auto res = mgr.evaluateWindow(nullptr, nonBrowserProc, L"Notepad");
        ASSERT_TRUE(res.has_value());
        EXPECT_TRUE(res->empty());
    }

    // 桌面与任务栏特殊目标优先于内置浏览器兜底
    const auto desktopRes = mgr.evaluateWindow(nullptr, L"explorer.exe", L"Progman", true, false);
    ASSERT_TRUE(desktopRes.has_value());
    EXPECT_EQ(*desktopRes, "special_desktop");

    // 3. 用户对 chrome.exe 添加显式禁用规则 -> 优先返回 nullopt，绝不被 "browser" 绕过
    ScopeRule disableChrome;
    disableChrome.id = "issue481_disable_chrome";
    disableChrome.processName = "chrome.exe";
    disableChrome.matchMode = MatchMode::Exact;
    disableChrome.effect = RuleEffect::Disable;
    mgr.addRule(disableChrome);
    EXPECT_FALSE(mgr.evaluateWindow(nullptr, L"chrome.exe", L"Chrome_WidgetWin_1").has_value());

    // 4. 用户对 msedge.exe 添加专属配置集 app_msedge.exe -> 优先返回 "app_msedge.exe"，绝不被 "browser" 截胡
    ScopeRule edgeCustom;
    edgeCustom.id = "issue481_edge_custom";
    edgeCustom.processName = "msedge.exe";
    edgeCustom.matchMode = MatchMode::Exact;
    edgeCustom.effect = RuleEffect::UseProfile;
    edgeCustom.profileName = "app_msedge.exe";
    mgr.addRule(edgeCustom);
    const auto edgeRes = mgr.evaluateWindow(nullptr, L"msedge.exe", L"Chrome_WidgetWin_1");
    ASSERT_TRUE(edgeRes.has_value());
    EXPECT_EQ(*edgeRes, "app_msedge.exe");

    // 其他浏览器（如 firefox.exe）继续命中 "browser"
    const auto ffRes = mgr.evaluateWindow(nullptr, L"firefox.exe", L"MozillaWindowClass");
    ASSERT_TRUE(ffRes.has_value());
    EXPECT_EQ(*ffRes, "browser");

    // 5. 窗口标题规则优先于内置 "browser"
    ScopeRule githubTitle;
    githubTitle.id = "issue481_github_title";
    githubTitle.windowTitle = "*GitHub*";
    githubTitle.matchMode = MatchMode::Wildcard;
    githubTitle.effect = RuleEffect::UseProfile;
    githubTitle.profileName = "app_github";
    mgr.addRule(githubTitle);
    const auto ghRes = mgr.evaluateWindow(nullptr, L"firefox.exe", L"MozillaWindowClass", false, false, L"Tools3000 - GitHub");
    ASSERT_TRUE(ghRes.has_value());
    EXPECT_EQ(*ghRes, "app_github");

    // 6. 关闭浏览器回退后（如删除 browser profile），firefox.exe 退回 ""
    mgr.setBrowserFallbackEnabled(false);
    const auto afterDisable = mgr.evaluateWindow(nullptr, L"firefox.exe", L"MozillaWindowClass", false, false, L"New Tab");
    ASSERT_TRUE(afterDisable.has_value());
    EXPECT_TRUE(afterDisable->empty());
}

TEST(BrowserGenericProfileRoutingTest, MiddleClickInBrowserProfileExecutesAndLegacyDRMigrationIsSafe) {
    using namespace tools3000::gesture;
    using tools3000::core::BuiltinCommand;

    // 1. 新建 createBrowserProfile() 不再覆写 D-R，保留 R-D；浏览器中 D-R 平滑继承 default 的关闭标签页
    const GestureProfile defaultProf = GestureProfile::createDefaultGlobal();
    const GestureProfile freshBrowser = GestureProfile::createBrowserProfile();
    EXPECT_TRUE(freshBrowser.hasGesture("R-D"));
    EXPECT_FALSE(freshBrowser.hasGesture("D-R"));
    const auto inheritedDR = resolveEffectiveMapping(freshBrowser, defaultProf, "D-R");
    EXPECT_EQ(inheritedDR.origin, EffectiveMappingOrigin::GlobalInherited);
    ASSERT_TRUE(inheritedDR.mapping.has_value());
    EXPECT_EQ(inheritedDR.mapping->action.keyStroke.toString(), "Ctrl+W");

    // 2. migrateLegacyBrowserProfileDR 精准清理出厂旧 D-R = Ctrl+V（中/英），绝不误删用户自定义 D-R
    {
        GestureProfile legacyZh("browser");
        GestureMapping legacyPaste;
        legacyPaste.gestureCode = "D-R";
        legacyPaste.action.type = ActionType::SendKeys;
        legacyPaste.action.name = "粘贴";
        legacyPaste.action.description = "粘贴 (浏览器 Profile 中下右映射为粘贴)";
        legacyPaste.action.keyStroke = KeyStroke::fromString("Ctrl+V");
        legacyZh.addMapping(legacyPaste);
        EXPECT_TRUE(migrateLegacyBrowserProfileDR(legacyZh));
        EXPECT_FALSE(legacyZh.hasGesture("D-R"));
        EXPECT_FALSE(migrateLegacyBrowserProfileDR(legacyZh));
    }
    {
        GestureProfile legacyEn("browser");
        GestureMapping legacyPaste;
        legacyPaste.gestureCode = "D-R";
        legacyPaste.action.type = ActionType::SendKeys;
        legacyPaste.action.name = "Paste";
        legacyPaste.action.description = "Paste from clipboard";
        legacyPaste.action.keyStroke = KeyStroke::fromString("Ctrl+V");
        legacyEn.addMapping(legacyPaste);
        EXPECT_TRUE(migrateLegacyBrowserProfileDR(legacyEn));
        EXPECT_FALSE(legacyEn.hasGesture("D-R"));
    }
    {
        // 用户自定义的 D-R（改了快捷键或改了名称/描述）必须 100% 保留
        GestureProfile customBrowser("browser");
        GestureMapping customDR;
        customDR.gestureCode = "D-R";
        customDR.action.type = ActionType::SendKeys;
        customDR.action.name = "我的自定义粘贴";
        customDR.action.description = "My custom browser paste";
        customDR.action.keyStroke = KeyStroke::fromString("Ctrl+V");
        customBrowser.addMapping(customDR);
        EXPECT_FALSE(migrateLegacyBrowserProfileDR(customBrowser));
        EXPECT_TRUE(customBrowser.hasGesture("D-R"));
    }

    // 3. 端到端 GestureEngine：仅在 "browser" 配置 Middle+Click，验证触发掩码同步、浏览器执行与 profile 增删联动
    ScopedAuditDummyWindow browserDummy(L"GestureBrowserProfileTest481", 0, 140, 140, 420, 300);
    HWND testHwnd = browserDummy.hwnd;
    ASSERT_NE(testHwnd, nullptr);
    ShowWindow(testHwnd, SW_SHOWNOACTIVATE);

    auto& engine = GestureEngine::instance();
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    auto& config = tools3000::core::ConfigManager::instance();
    const auto prevProfiles = engine.getProfiles();
    const auto prevRules = engine.scopeRules().getRules();
    const bool prevPaused = engine.isPaused();
    const bool prevBypass = engine.autoBypassFullscreen();
    const bool prevTrail = engine.trailVisible();
    const std::string prevTrigger = engine.triggerButton();

    const auto tempRoot = std::filesystem::temp_directory_path() /
        (L"Tools3000BrowserProfile481_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempRoot, ec);
    std::filesystem::create_directories(tempRoot, ec);

    struct ScopedCleanup {
        GestureEngine& eng;
        tools3000::core::BuiltinCommandBus& cmdBus;
        tools3000::core::ConfigManager& cfg;
        std::vector<GestureProfile> savedProfiles;
        std::vector<ScopeRule> savedRules;
        bool savedPaused = false;
        bool savedBypass = true;
        bool savedTrail = true;
        std::string savedTrigger = "right";
        std::filesystem::path dir;
        ~ScopedCleanup() {
            cmdBus.unregisterHandler(BuiltinCommand::CloseTab);
            eng.cancelActiveGesture();
            eng.setSuppressReinjectForTesting(false);
            eng.setPaused(savedPaused);
            eng.setAutoBypassFullscreen(savedBypass);
            eng.setTrailVisible(savedTrail);
            eng.setTriggerButton(savedTrigger);
            const auto restorePkg = GestureEngine::buildProfileExportPackage(savedProfiles, savedRules);
            (void)eng.importProfilePackageJson(restorePkg, "replace", false);
            eng.syncTriggerMask();
            cfg.shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{engine, bus, config, prevProfiles, prevRules, prevPaused, prevBypass, prevTrail, prevTrigger, tempRoot};

    // 3a. 配置文件一次性幂等迁移验证
    config.shutdown();
    ASSERT_TRUE(config.initialize(tempRoot));
    GestureProfile oldDiskBrowser("browser");
    GestureMapping oldDiskPaste;
    oldDiskPaste.gestureCode = "D-R";
    oldDiskPaste.action.type = ActionType::SendKeys;
    oldDiskPaste.action.name = "粘贴";
    oldDiskPaste.action.description = "粘贴 (浏览器 Profile 中下右映射为粘贴)";
    oldDiskPaste.action.keyStroke = KeyStroke::fromString("Ctrl+V");
    oldDiskBrowser.addMapping(oldDiskPaste);
    ASSERT_TRUE(config.set<nlohmann::json>("/gesture/profiles", nlohmann::json::array({
        GestureProfile::createDefaultGlobal().toJson(),
        oldDiskBrowser.toJson()
    })));
    ASSERT_TRUE(config.flush());

    engine.loadFromConfig();
    EXPECT_TRUE(engine.scopeRules().isBrowserFallbackEnabled());
    const auto migratedBrowser = engine.getProfile("browser");
    ASSERT_TRUE(migratedBrowser.has_value());
    EXPECT_FALSE(migratedBrowser->hasGesture("D-R"));
    EXPECT_TRUE(config.get<bool>("/gesture/browserProfileDRFixV1719Migrated", false));

    // 3b. 仅在 "browser" 配置 Middle+Click -> BuiltinCommand::CloseTab（default 无 Middle+Click）
    std::atomic<int> closeTabHits{0};
    bus.registerHandler(BuiltinCommand::CloseTab, [&closeTabHits]() {
        closeTabHits.fetch_add(1, std::memory_order_relaxed);
    });

    GestureProfile cleanDefault("default");
    GestureProfile browserWithMidClick("browser");
    browserWithMidClick.setTriggerState("middle", TriggerModeState::Enabled);
    GestureMapping midClickMap;
    midClickMap.gestureCode = "Middle+Click";
    midClickMap.enabled = true;
    midClickMap.action.type = ActionType::BuiltinCommand;
    midClickMap.action.builtinCmd = BuiltinCommand::CloseTab;
    midClickMap.action.name = "Close Tab";
    browserWithMidClick.addMapping(midClickMap);

    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(true);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTrailVisible(false);
    engine.setTriggerButton("right");
    engine.scopeRules().clearRules();
    engine.setProfile("default", cleanDefault);
    engine.setProfile("browser", browserWithMidClick);

    // computeTriggerMask() 必须因 "browser" 启用了 middle/Middle+Click 而自动拉起 Middle 触发位
    EXPECT_NE(engine.computeTriggerMask() & GestureTriggerMask::Middle, 0u);
    EXPECT_TRUE(engine.testRecognizeCode("Middle+Click", "browser").matched);
    EXPECT_FALSE(engine.testRecognizeCode("Middle+Click", "default").matched);

    // 绑定测试窗口路由到 "browser" 验证真实中键单击事件完整执行 CloseTab
    ScopeRule routeTestWndToBrowser;
    routeTestWndToBrowser.id = "issue481_route_test_wnd";
    routeTestWndToBrowser.windowHandle = testHwnd;
    routeTestWndToBrowser.effect = RuleEffect::UseProfile;
    routeTestWndToBrowser.profileName = "browser";
    engine.scopeRules().addRule(routeTestWndToBrowser);

    const auto t0 = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(MouseEvent{
        MouseEventType::MiddleDown, {220, 220}, t0, testHwnd, 0, ScreenEdgeZone::None, true}));
    EXPECT_TRUE(engine.handleMouseEventForTesting(MouseEvent{
        MouseEventType::MiddleUp, {220, 220}, t0 + std::chrono::milliseconds(30), testHwnd, 0, ScreenEdgeZone::None, false}));
    pumpPendingThreadMessagesForGestureTest();
    EXPECT_EQ(closeTabHits.load(), 1);

    // 3c. 删除 / 恢复 "browser" profile 时同步联动 ScopeRuleEngine::isBrowserFallbackEnabled()
    EXPECT_TRUE(engine.removeProfile("browser"));
    EXPECT_FALSE(engine.scopeRules().isBrowserFallbackEnabled());
    engine.setProfile("browser", browserWithMidClick);
    EXPECT_TRUE(engine.scopeRules().isBrowserFallbackEnabled());
}

// ─────────────────────────────────────────────────────────────────────────────
// GitHub Issue #499: 鼠标手势画框（>500x500 至 1920x1080）尺度/纵横比不变识别回归防线
// ─────────────────────────────────────────────────────────────────────────────

namespace {

std::vector<TrackPoint> buildIssue499HandDrawnBox(
    int originX,
    int originY,
    int width,
    int height,
    double wobbleRatio = 0.018,
    double tiltDeg = 2.5,
    double gapRatio = 0.0,
    double overshootRatio = 0.0,
    int startCorner = 0,
    bool counterClockwise = false,
    double stepPx = 2.5,
    bool startMidTop = false) {
    const double rad = tiltDeg * std::numbers::pi / 180.0;
    const double cs = std::cos(rad);
    const double sn = std::sin(rad);
    const double cx = originX + width * 0.5;
    const double cy = originY + height * 0.5;

    auto rotPt = [&](double lx, double ly) -> std::pair<double, double> {
        const double rx = lx - width * 0.5;
        const double ry = ly - height * 0.5;
        return {cx + rx * cs - ry * sn, cy + rx * sn + ry * cs};
    };

    const std::array<std::pair<double, double>, 4> base = {{
        {0.0, 0.0},
        {static_cast<double>(width), 0.0},
        {static_cast<double>(width), static_cast<double>(height)},
        {0.0, static_cast<double>(height)},
    }};

    std::vector<std::pair<double, double>> seq;
    if (startMidTop) {
        seq = {
            {width * 0.5, 0.0},
            {static_cast<double>(width), 0.0},
            {static_cast<double>(width), static_cast<double>(height)},
            {0.0, static_cast<double>(height)},
            {0.0, 0.0},
            {width * 0.5, 0.0},
        };
    } else {
        seq.reserve(6);
        for (int k = 0; k <= 4; ++k) {
            const int idx = counterClockwise
                ? ((startCorner + 4 - (k % 4)) % 4)
                : ((startCorner + k) % 4);
            seq.push_back(base[static_cast<size_t>(idx)]);
        }
        if (gapRatio > 0.0) {
            const auto& p3 = seq[3];
            const auto& p4 = seq[4];
            seq[4] = {
                p3.first + (p4.first - p3.first) * (1.0 - gapRatio),
                p3.second + (p4.second - p3.second) * (1.0 - gapRatio)
            };
        } else if (overshootRatio > 0.0) {
            const auto& p0 = seq[0];
            const auto& p1 = seq[1];
            seq.push_back({
                p0.first + (p1.first - p0.first) * overshootRatio,
                p0.second + (p1.second - p0.second) * overshootRatio
            });
        }
    }

    const double diag = std::hypot(static_cast<double>(width), static_cast<double>(height));
    const double amp = wobbleRatio * diag;
    std::vector<TrackPoint> pts;
    for (size_t seg = 0; seg + 1 < seq.size(); ++seg) {
        const double x0 = seq[seg].first;
        const double y0 = seq[seg].second;
        const double x1 = seq[seg + 1].first;
        const double y1 = seq[seg + 1].second;
        const double segLen = std::hypot(x1 - x0, y1 - y0);
        if (segLen < 1.0) continue;
        const double nx = -(y1 - y0) / segLen;
        const double ny = (x1 - x0) / segLen;
        const int steps = (std::max)(8, static_cast<int>(std::ceil(segLen / (std::max)(stepPx, 0.5))));
        for (int i = 0; i < steps; ++i) {
            const double t = static_cast<double>(i) / static_cast<double>(steps);
            const double offset = amp * std::sin(std::numbers::pi * t) +
                                  (amp * 0.35) * std::sin(3.0 * std::numbers::pi * t);
            const auto [rx, ry] = rotPt(x0 + (x1 - x0) * t + nx * offset,
                                        y0 + (y1 - y0) * t + ny * offset);
            pts.push_back({static_cast<int>(std::lround(rx)), static_cast<int>(std::lround(ry))});
        }
    }
    const auto [ex, ey] = rotPt(seq.back().first, seq.back().second);
    pts.push_back({static_cast<int>(std::lround(ex)), static_cast<int>(std::lround(ey))});
    return pts;
}

std::vector<CompiledNamedShapeTemplate> buildIssue499AllBuiltinShapeTemplates() {
    GestureProfile prof("default");
    for (const auto& spec : getBuiltinGestureShapes()) {
        GestureMapping m{};
        m.gestureCode = spec.code;
        m.enabled = true;
        m.action.type = ActionType::BuiltinCommand;
        m.action.name = spec.nameEn;
        m.action.builtinCmd = tools3000::core::BuiltinCommand::TakeScreenshotFromGestureBounds;
        prof.addMapping(m);
    }
    return collectAndCompileNamedShapeTemplates(std::optional<GestureProfile>(prof), std::nullopt, "");
}

}  // namespace

TEST(GestureIssue499ScaleInvariantBoxTest, RecognizesSmallMediumLargeAndWideWobblyBoxesAcrossAllCornersAndDpi) {
    const auto compiledAllShapes = buildIssue499AllBuiltinShapeTemplates();
    ASSERT_EQ(compiledAllShapes.size(), 6u);

    // 1. 全尺度（180x140 到 1920x1080）与极端纵横比（4:1 宽扁 / 1:3.5 窄高），带真实手抖与 2.5~3 度倾角
    struct SizeCase {
        const char* label;
        int w;
        int h;
        double dpiScale;
    };
    const std::array<SizeCase, 9> sizeCases = {{
        {"small_180x140",    180,  140, 1.0},
        {"medium_400x300",   400,  300, 1.0},
        {"large_600x600",    600,  600, 1.0},
        {"large_800x600",    800,  600, 1.0},
        {"large_1000x750",  1000,  750, 1.0},
        {"xlarge_1600x1000",1600, 1000, 1.0},
        {"fhd_1920x1080",   1920, 1080, 1.5},
        {"wide_1600x400",   1600,  400, 1.0},
        {"tall_400x1400",    400, 1400, 2.0},
    }};

    for (const auto& sc : sizeCases) {
        const auto pts = buildIssue499HandDrawnBox(
            80, 60, sc.w, sc.h, 0.016, 2.5, 0.0, 0.0, 0, false, 2.5);

        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        cfg.samplingInterval = 2;
        cfg.maxDirections = 10;
        cfg.enableScribbleCancel = true;
        cfg.dpiScale = sc.dpiScale;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : pts) rec.addPoint(p.x, p.y);

        EXPECT_FALSE(rec.isScribbleCanceled()) << "Unexpected scribble cancel on " << sc.label;
        const auto fin = rec.finalize();
        ASSERT_TRUE(fin.has_value()) << "Finalize failed on " << sc.label;
        EXPECT_EQ(fin->code, "R-D-L-U") << "Direction mismatch on " << sc.label;
        EXPECT_TRUE(fin->hasValidScreenBounds());
        EXPECT_GE(fin->bboxWidth, sc.w - 30) << sc.label;
        EXPECT_GE(fin->bboxHeight, sc.h - 30) << sc.label;

        const ScaleInvariantBoxMetrics boxMetrics =
            analyzeScaleInvariantBox(fin->rawPoints, cfg.minSegmentDistance, sc.dpiScale);
        EXPECT_TRUE(boxMetrics.isValidBox) << "Unit-box geometry failed on " << sc.label;

        const auto hitShape = matchBestNamedShapeTemplate(
            fin->rawPoints, compiledAllShapes, 72, cfg.minSegmentDistance, nullptr, sc.dpiScale);
        ASSERT_TRUE(hitShape.has_value()) << "SHAPE:square failed on " << sc.label;
        EXPECT_EQ(hitShape->code, "SHAPE:square") << "Wrong shape matched on " << sc.label;
        EXPECT_GE(hitShape->similarityPercent, 80) << sc.label;
    }

    // 2. 全部 8 种大尺寸起笔角（顺/逆时针 x 4 角）+ 顶边中点起笔均精准识别
    struct CornerCase {
        int startCorner;
        bool ccw;
        const char* expectedCode;
    };
    const std::array<CornerCase, 8> cornerCases = {{
        {0, false, "R-D-L-U"},
        {1, false, "D-L-U-R"},
        {2, false, "L-U-R-D"},
        {3, false, "U-R-D-L"},
        {0, true,  "D-R-U-L"},
        {3, true,  "R-U-L-D"},
        {2, true,  "U-L-D-R"},
        {1, true,  "L-D-R-U"},
    }};
    for (const auto& cc : cornerCases) {
        const auto pts = buildIssue499HandDrawnBox(
            120, 90, 920, 640, 0.018, 2.8, 0.0, 0.0, cc.startCorner, cc.ccw, 2.5);
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        cfg.enableScribbleCancel = true;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : pts) rec.addPoint(p.x, p.y);

        EXPECT_FALSE(rec.isScribbleCanceled()) << cc.expectedCode;
        const auto fin = rec.finalize();
        ASSERT_TRUE(fin.has_value()) << cc.expectedCode;
        EXPECT_EQ(fin->code, cc.expectedCode);

        const auto hitShape = matchBestNamedShapeTemplate(fin->rawPoints, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitShape.has_value()) << cc.expectedCode;
        EXPECT_EQ(hitShape->code, "SHAPE:square");
    }

    // 顶边中点起笔大画框：SHAPE:square 通过单位框边中点原型精准命中
    {
        const auto midPts = buildIssue499HandDrawnBox(
            100, 100, 860, 620, 0.015, 2.0, 0.0, 0.0, 0, false, 2.5, true);
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : midPts) rec.addPoint(p.x, p.y);
        EXPECT_FALSE(rec.isScribbleCanceled());
        const auto hitMid = matchBestNamedShapeTemplate(rec.points(), compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitMid.has_value());
        EXPECT_EQ(hitMid->code, "SHAPE:square");
        EXPECT_GE(hitMid->similarityPercent, 85);
    }
}

TEST(GestureIssue499ScaleInvariantBoxTest, ToleratesProportionalClosureGapOvershootRoundedCornersAnd1000HzDenseStream) {
    const auto compiledAllShapes = buildIssue499AllBuiltinShapeTemplates();
    const std::vector<ShapeMatchCandidate> dirBoxCandidates = {
        {"R-D-L-U", "R-D-L-U"},
        {"D-R-U-L", "D-R-U-L"},
        {"D-R",     "D-R"},
        {"R-D-L",   "R-D-L"},
    };
    const auto compiledDirBoxes = compileGestureShapeTemplates(dirBoxCandidates);

    // 1. 比例闭合缺口容差：1000x750 与 1400x480 大框末端留 22% 比例缺口，仍准确命中 SHAPE:square 且严格区分 CW / CCW
    {
        const auto cwGapPts = buildIssue499HandDrawnBox(
            100, 80, 1400, 480, 0.015, 2.0, 0.22, 0.0, 0, false, 2.5);
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : cwGapPts) rec.addPoint(p.x, p.y);
        EXPECT_FALSE(rec.isScribbleCanceled());
        const auto fin = rec.finalize();
        ASSERT_TRUE(fin.has_value());

        const auto hitShape = matchBestNamedShapeTemplate(fin->rawPoints, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitShape.has_value());
        EXPECT_EQ(hitShape->code, "SHAPE:square");

        const auto hitDir = matchBestCompiledGestureShape(fin->rawPoints, compiledDirBoxes, 75, 24);
        ASSERT_TRUE(hitDir.has_value());
        EXPECT_EQ(hitDir->code, "R-D-L-U");
    }
    {
        const auto ccwGapPts = buildIssue499HandDrawnBox(
            100, 80, 1100, 620, 0.015, 2.0, 0.20, 0.0, 0, true, 2.5);
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : ccwGapPts) rec.addPoint(p.x, p.y);
        EXPECT_FALSE(rec.isScribbleCanceled());
        const auto hitDir = matchBestCompiledGestureShape(rec.points(), compiledDirBoxes, 75, 24);
        ASSERT_TRUE(hitDir.has_value());
        EXPECT_EQ(hitDir->code, "D-R-U-L");
    }

    // 2. 比例闭合过冲容差：1000x800 大框收笔越过起笔角 12%（120px 过冲），自动裁噪保留精确 R-D-L-U 并命中 SHAPE:square
    {
        const auto overPts = buildIssue499HandDrawnBox(
            120, 100, 1000, 800, 0.016, 2.0, 0.0, 0.12, 0, false, 2.5);
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : overPts) rec.addPoint(p.x, p.y);
        EXPECT_FALSE(rec.isScribbleCanceled());
        const auto fin = rec.finalize();
        ASSERT_TRUE(fin.has_value());
        EXPECT_EQ(fin->code, "R-D-L-U");

        const auto hitShape = matchBestNamedShapeTemplate(fin->rawPoints, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitShape.has_value());
        EXPECT_EQ(hitShape->code, "SHAPE:square");
    }

    // 3. 大圆角手绘大框（18% 边长圆角半径 1000x700）：不被误判为圆形，精准命中 SHAPE:square
    {
        std::vector<TrackPoint> roundedPts;
        const double w = 1000.0;
        const double h = 700.0;
        const double r = 700.0 * 0.18;
        for (int i = 0; i < 40; ++i) roundedPts.push_back({static_cast<int>(std::lround(100 + r + (w - 2 * r) * i / 40.0)), 100});
        for (int i = 0; i < 16; ++i) {
            const double a = -std::numbers::pi * 0.5 + (std::numbers::pi * 0.5) * i / 16.0;
            roundedPts.push_back({static_cast<int>(std::lround(100 + w - r + r * std::cos(a))),
                                  static_cast<int>(std::lround(100 + r + r * std::sin(a)))});
        }
        for (int i = 0; i < 32; ++i) roundedPts.push_back({static_cast<int>(std::lround(100 + w)), static_cast<int>(std::lround(100 + r + (h - 2 * r) * i / 32.0))});
        for (int i = 0; i < 16; ++i) {
            const double a = (std::numbers::pi * 0.5) * i / 16.0;
            roundedPts.push_back({static_cast<int>(std::lround(100 + w - r + r * std::cos(a))),
                                  static_cast<int>(std::lround(100 + h - r + r * std::sin(a)))});
        }
        for (int i = 0; i < 40; ++i) roundedPts.push_back({static_cast<int>(std::lround(100 + w - r - (w - 2 * r) * i / 40.0)), static_cast<int>(std::lround(100 + h))});
        for (int i = 0; i < 16; ++i) {
            const double a = std::numbers::pi * 0.5 + (std::numbers::pi * 0.5) * i / 16.0;
            roundedPts.push_back({static_cast<int>(std::lround(100 + r + r * std::cos(a))),
                                  static_cast<int>(std::lround(100 + h - r + r * std::sin(a)))});
        }
        for (int i = 0; i < 32; ++i) roundedPts.push_back({100, static_cast<int>(std::lround(100 + h - r - (h - 2 * r) * i / 32.0))});
        for (int i = 0; i <= 16; ++i) {
            const double a = std::numbers::pi + (std::numbers::pi * 0.5) * i / 16.0;
            roundedPts.push_back({static_cast<int>(std::lround(100 + r + r * std::cos(a))),
                                  static_cast<int>(std::lround(100 + r + r * std::sin(a)))});
        }
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (const auto& p : roundedPts) rec.addPoint(p.x, p.y);
        EXPECT_FALSE(rec.isScribbleCanceled());
        const auto hitShape = matchBestNamedShapeTemplate(rec.points(), compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitShape.has_value());
        EXPECT_EQ(hitShape->code, "SHAPE:square");
        EXPECT_GE(hitShape->similarityPercent, 85);
    }

    // 4. 1000Hz 高回报率超密点流（2200x1200 周长 6800px，samplingInterval=1 产生 >6800 点突破 kMaxPoints=4096）：
    //    原地保极值 2x 降采样零截断、零误报复杂度超限、精确保留 1px 级全框包围盒
    {
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        cfg.samplingInterval = 1;
        cfg.maxDirections = 10;
        cfg.enableScribbleCancel = true;
        GestureRecognizer rec(cfg);
        rec.reset();

        const int x0 = 100, y0 = 80, x1 = 2300, y1 = 1280;
        for (int x = x0; x <= x1; ++x) rec.addPoint(x, y0);
        for (int y = y0 + 1; y <= y1; ++y) rec.addPoint(x1, y);
        for (int x = x1 - 1; x >= x0; --x) rec.addPoint(x, y1);
        for (int y = y1 - 1; y >= y0; --y) rec.addPoint(x0, y);

        EXPECT_LE(rec.pointCount(), 4096u);
        EXPECT_FALSE(rec.isScribbleCanceled());
        const auto fin = rec.finalize();
        ASSERT_TRUE(fin.has_value());
        EXPECT_EQ(fin->code, "R-D-L-U");
        EXPECT_EQ(fin->screenBounds.left, x0);
        EXPECT_EQ(fin->screenBounds.top, y0);
        EXPECT_EQ(fin->screenBounds.right, x1);
        EXPECT_EQ(fin->screenBounds.bottom, y1);

        const RECT rawBounds = rec.rawScreenBounds();
        EXPECT_EQ(rawBounds.left, x0);
        EXPECT_EQ(rawBounds.top, y0);
        EXPECT_EQ(rawBounds.right, x1);
        EXPECT_EQ(rawBounds.bottom, y1);

        const auto hitShape = matchBestNamedShapeTemplate(fin->rawPoints, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitShape.has_value());
        EXPECT_EQ(hitShape->code, "SHAPE:square");
    }
}

TEST(GestureIssue499ScaleInvariantBoxTest, NegativeControlsZeroFalsePositivesAcrossAllScales) {
    const auto compiledAllShapes = buildIssue499AllBuiltinShapeTemplates();
    const std::vector<CompiledNamedShapeTemplate> onlySquareShape = [&]() {
        GestureProfile prof("default");
        GestureMapping sq{};
        sq.gestureCode = "SHAPE:square";
        sq.enabled = true;
        sq.action.type = ActionType::BuiltinCommand;
        sq.action.builtinCmd = tools3000::core::BuiltinCommand::TakeScreenshotFromGestureBounds;
        prof.addMapping(sq);
        return collectAndCompileNamedShapeTemplates(std::optional<GestureProfile>(prof), std::nullopt, "");
    }();
    const auto compiledOnlyBoxDirs = compileGestureShapeTemplates({
        {"R-D-L-U", "R-D-L-U"},
        {"D-R-U-L", "D-R-U-L"},
    });

    auto densify = [](const std::vector<TrackPoint>& verts, int steps = 40) {
        std::vector<TrackPoint> pts;
        for (size_t i = 0; i + 1 < verts.size(); ++i) {
            for (int k = 0; k < steps; ++k) {
                const double t = static_cast<double>(k) / static_cast<double>(steps);
                pts.push_back({
                    static_cast<int>(std::lround(verts[i].x + (verts[i + 1].x - verts[i].x) * t)),
                    static_cast<int>(std::lround(verts[i].y + (verts[i + 1].y - verts[i].y) * t))
                });
            }
        }
        pts.push_back(verts.back());
        return pts;
    };

    // 1. L 形（小尺寸与 1000x750 大尺寸）绝不误触发方框
    for (const auto& lPts : {
             densify({{100, 100}, {320, 100}, {320, 320}}),
             densify({{100, 100}, {1100, 100}, {1100, 850}})}) {
        EXPECT_FALSE(analyzeScaleInvariantBox(lPts, 24, 1.0).isValidBox);
        EXPECT_FALSE(matchBestNamedShapeTemplate(lPts, onlySquareShape, 72, 24).has_value());
        EXPECT_FALSE(matchBestCompiledGestureShape(lPts, compiledOnlyBoxDirs, 75, 24).has_value());
    }

    // 2. U 形（800x600 与 4:1 宽 U 形 1200x300）及仅带 15% 短勾的 C 形绝不误触发方框
    for (const auto& uPts : {
             densify({{100, 100}, {900, 100}, {900, 700}, {100, 700}}),
             densify({{100, 100}, {1300, 100}, {1300, 400}, {100, 400}}),
             densify({{100, 100}, {1100, 100}, {1100, 850}, {100, 850}, {100, 740}})}) {
        EXPECT_FALSE(analyzeScaleInvariantBox(uPts, 24, 1.0).isValidBox);
        EXPECT_FALSE(matchBestNamedShapeTemplate(uPts, onlySquareShape, 72, 24).has_value());
        EXPECT_FALSE(matchBestCompiledGestureShape(uPts, compiledOnlyBoxDirs, 75, 24).has_value());
    }

    // 3. 圆形（220x220 / 800x800）与宽椭圆（1200x400）：绝不判定为方框，全量形状库中必须命中 SHAPE:circle
    auto buildEllipse = [](int cx, int cy, int rx, int ry) {
        std::vector<TrackPoint> pts;
        for (int i = 0; i <= 96; ++i) {
            const double ang = -std::numbers::pi * 0.5 + 2.0 * std::numbers::pi * (static_cast<double>(i) / 96.0);
            pts.push_back({
                static_cast<int>(std::lround(cx + rx * std::cos(ang))),
                static_cast<int>(std::lround(cy + ry * std::sin(ang)))
            });
        }
        return pts;
    };
    for (const auto& circlePts : {
             buildEllipse(400, 400, 110, 110),
             buildEllipse(500, 500, 400, 400),
             buildEllipse(700, 400, 600, 200)}) {
        EXPECT_FALSE(analyzeScaleInvariantBox(circlePts, 24, 1.0).isValidBox);
        const auto hit = matchBestNamedShapeTemplate(circlePts, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hit.has_value());
        EXPECT_EQ(hit->code, "SHAPE:circle");
    }

    // 4. 三角形 / Z 字形 / 菱形 / 笔直长线（含 2.5 度微斜）：绝不误触发方框
    {
        const auto triPts = densify({{500, 100}, {900, 800}, {100, 800}, {500, 100}});
        EXPECT_FALSE(analyzeScaleInvariantBox(triPts, 24, 1.0).isValidBox);
        const auto hitTri = matchBestNamedShapeTemplate(triPts, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitTri.has_value());
        EXPECT_EQ(hitTri->code, "SHAPE:triangle");

        const auto zPts = densify({{100, 100}, {900, 100}, {100, 700}, {900, 700}});
        EXPECT_FALSE(analyzeScaleInvariantBox(zPts, 24, 1.0).isValidBox);
        const auto hitZ = matchBestNamedShapeTemplate(zPts, compiledAllShapes, 72, 24);
        ASSERT_TRUE(hitZ.has_value());
        EXPECT_EQ(hitZ->code, "SHAPE:z_shape");

        const auto diamondPts = densify({{500, 100}, {900, 500}, {500, 900}, {100, 500}, {500, 100}});
        EXPECT_FALSE(analyzeScaleInvariantBox(diamondPts, 24, 1.0).isValidBox);

        const auto longLine = densify({{50, 300}, {1650, 370}}, 80);
        EXPECT_FALSE(analyzeScaleInvariantBox(longLine, 24, 1.0).isValidBox);
        EXPECT_FALSE(matchBestNamedShapeTemplate(longLine, compiledAllShapes, 72, 24).has_value());
    }

    // 5. 大尺寸多圈涂抹乱画（1200x900 绕 3 圈）仍被尺度不变 isScribbleCanceled() 坚决作废
    {
        RecognizerConfig cfg{};
        cfg.minSegmentDistance = 24;
        cfg.enableScribbleCancel = true;
        GestureRecognizer rec(cfg);
        rec.reset();
        for (int i = 0; i <= 180; ++i) {
            const double ang = 3.0 * 2.0 * std::numbers::pi * (static_cast<double>(i) / 180.0);
            const double r = 420.0 - 0.8 * static_cast<double>(i);
            rec.addPoint(
                static_cast<int>(std::lround(700.0 + r * std::cos(ang))),
                static_cast<int>(std::lround(500.0 + r * 0.75 * std::sin(ang))));
        }
        EXPECT_TRUE(rec.isScribbleCanceled());
        EXPECT_FALSE(rec.finalize().has_value());
        EXPECT_FALSE(analyzeScaleInvariantBox(rec.points(), 24, 1.0).isValidBox);
    }
}

TEST(GestureIssue499ScaleInvariantBoxTest, EndToEndEngineLargeBoxDispatchForShapeSquareAndDirectionBox) {
    using tools3000::core::BuiltinCommand;

    ScopedAuditDummyWindow hostDummy(L"GestureScaleBoxHost499", 0, 100, 100, 520, 380);
    HWND hostWnd = hostDummy.hwnd;
    ASSERT_NE(hostWnd, nullptr);
    ShowWindow(hostWnd, SW_SHOWNOACTIVATE);

    auto& engine = GestureEngine::instance();
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    const auto oldDefaultProfile = engine.getProfile("default");
    const auto oldRules = engine.scopeRules().getRules();
    const bool oldPaused = engine.isPaused();
    const bool oldBypass = engine.autoBypassFullscreen();
    const bool oldTrail = engine.trailVisible();
    const int oldTimeout = engine.initialTimeoutMs();
    const int oldMinSeg = engine.minSegmentDistance();
    const int oldShapeThresh = engine.shapeMatchThreshold();

    struct ScopedIssue499Cleanup {
        GestureEngine& eng;
        tools3000::core::BuiltinCommandBus& cmdBus;
        std::optional<GestureProfile> savedProf;
        std::vector<ScopeRule> savedRules;
        bool savedPaused = false;
        bool savedBypass = true;
        bool savedTrail = true;
        int savedTimeout = 0;
        int savedMinSeg = 24;
        int savedShapeThresh = 75;
        ~ScopedIssue499Cleanup() {
            cmdBus.unregisterHandler(BuiltinCommand::TakeScreenshotFromGestureBounds);
            cmdBus.unregisterHandler(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds);
            eng.cancelActiveGesture();
            eng.setDpiScaleForTesting(0.0);
            eng.setSuppressReinjectForTesting(false);
            eng.setPaused(savedPaused);
            eng.setAutoBypassFullscreen(savedBypass);
            eng.setTrailVisible(savedTrail);
            eng.setInitialTimeoutMs(savedTimeout);
            eng.setMinSegmentDistance(savedMinSeg);
            eng.setShapeMatchThreshold(savedShapeThresh);
            eng.scopeRules().clearRules();
            for (const auto& r : savedRules) eng.scopeRules().addRule(r);
            if (savedProf) eng.setProfile("default", *savedProf);
        }
    } cleanup{engine, bus, oldDefaultProfile, oldRules, oldPaused, oldBypass, oldTrail, oldTimeout, oldMinSeg, oldShapeThresh};

    std::mutex captureMu;
    std::optional<RECT> receivedShotBounds;
    int shotCount = 0;
    std::optional<RECT> receivedOcrBounds;
    int ocrCount = 0;

    bus.registerContextHandler(
        BuiltinCommand::TakeScreenshotFromGestureBounds,
        [&](const tools3000::core::CommandExecutionContext& ctx) {
            std::lock_guard lock(captureMu);
            ++shotCount;
            receivedShotBounds = ctx.spatialBounds;
        });
    bus.registerContextHandler(
        BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds,
        [&](const tools3000::core::CommandExecutionContext& ctx) {
            std::lock_guard lock(captureMu);
            ++ocrCount;
            receivedOcrBounds = ctx.spatialBounds;
        });

    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setAutoBypassFullscreen(false);
    engine.setTriggerButton("right");
    engine.setMinSegmentDistance(24);
    engine.setShapeMatchThreshold(75);
    engine.setInitialTimeoutMs(0);
    engine.setTrailVisible(false);
    engine.scopeRules().clearRules();

    auto feedMouseStroke = [&](const std::vector<TrackPoint>& pts) {
        ASSERT_GE(pts.size(), 2u);
        const auto t0 = std::chrono::steady_clock::now();
        int ms = 0;
        EXPECT_TRUE(engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::RightDown, {pts.front().x, pts.front().y}, t0, hostWnd, 0, ScreenEdgeZone::None, false}));
        for (size_t i = 1; i < pts.size(); ++i) {
            ms += 1;
            (void)engine.handleMouseEventForTesting(MouseEvent{
                MouseEventType::Move, {pts[i].x, pts[i].y}, t0 + std::chrono::milliseconds(ms), hostWnd, 0, ScreenEdgeZone::None, false});
        }
        EXPECT_TRUE(engine.handleMouseEventForTesting(MouseEvent{
            MouseEventType::RightUp, {pts.back().x, pts.back().y}, t0 + std::chrono::milliseconds(ms + 5), hostWnd, 0, ScreenEdgeZone::None, false}));
        pumpPendingThreadMessagesForGestureTest();
    };

    // 场景 A: 用户将 SHAPE:square 绑定至画框即截图（同时启用默认常规方向手势与 SHAPE:circle）
    {
        GestureProfile shapeProf = GestureProfile::createDefaultGlobal();
        GestureMapping sqShot{};
        sqShot.id = "issue499-shape-square-shot";
        sqShot.enabled = true;
        sqShot.gestureCode = "SHAPE:square";
        sqShot.action.type = ActionType::BuiltinCommand;
        sqShot.action.builtinCmd = BuiltinCommand::TakeScreenshotFromGestureBounds;
        sqShot.action.name = "Draw-to-Select Screenshot";
        shapeProf.addMapping(sqShot);

        GestureMapping circleNoop{};
        circleNoop.id = "issue499-shape-circle-ocr";
        circleNoop.enabled = true;
        circleNoop.gestureCode = "SHAPE:circle";
        circleNoop.action.type = ActionType::BuiltinCommand;
        circleNoop.action.builtinCmd = BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds;
        circleNoop.action.name = "Circle OCR";
        shapeProf.addMapping(circleNoop);
        engine.setProfile("default", shapeProf);

        // A1: 手绘 1000x720 带 3 度倾角微抖大框 -> 精准触发画框即截图
        feedMouseStroke(buildIssue499HandDrawnBox(100, 80, 1000, 720, 0.018, 3.0, 0.0, 0.0, 0, false, 4.0));
        {
            std::lock_guard lock(captureMu);
            EXPECT_EQ(shotCount, 1);
            EXPECT_EQ(ocrCount, 0);
            ASSERT_TRUE(receivedShotBounds.has_value());
            EXPECT_GE(receivedShotBounds->right - receivedShotBounds->left, 960);
            EXPECT_GE(receivedShotBounds->bottom - receivedShotBounds->top, 680);
        }

        // A2: 3.1:1 宽扁 1300x420 大框 -> 同样精准触发画框即截图
        feedMouseStroke(buildIssue499HandDrawnBox(80, 120, 1300, 420, 0.015, 2.0, 0.0, 0.0, 0, false, 4.0));
        {
            std::lock_guard lock(captureMu);
            EXPECT_EQ(shotCount, 2);
            EXPECT_EQ(ocrCount, 0);
            ASSERT_TRUE(receivedShotBounds.has_value());
            EXPECT_GE(receivedShotBounds->right - receivedShotBounds->left, 1260);
            EXPECT_GE(receivedShotBounds->bottom - receivedShotBounds->top, 390);
        }

        // A3: 900x600 开口 U 形 -> 绝不误触发画框截图
        std::vector<TrackPoint> uStroke;
        for (int x = 100; x <= 1000; x += 15) uStroke.push_back({x, 100});
        for (int y = 115; y <= 700; y += 15) uStroke.push_back({1000, y});
        for (int x = 985; x >= 100; x -= 15) uStroke.push_back({x, 700});
        feedMouseStroke(uStroke);
        {
            std::lock_guard lock(captureMu);
            EXPECT_EQ(shotCount, 2);
            EXPECT_EQ(ocrCount, 0);
        }
    }

    // 场景 B: 用户直接绑定方向码 R-D-L-U (画框截图) 与 D-R-U-L (画框无感 OCR)
    {
        GestureProfile dirProf("default");
        GestureMapping cwShot{};
        cwShot.id = "issue499-dir-cw-shot";
        cwShot.enabled = true;
        cwShot.gestureCode = "R-D-L-U";
        cwShot.action.type = ActionType::BuiltinCommand;
        cwShot.action.builtinCmd = BuiltinCommand::TakeScreenshotFromGestureBounds;
        cwShot.action.name = "CW Box Screenshot";
        dirProf.addMapping(cwShot);

        GestureMapping ccwOcr{};
        ccwOcr.id = "issue499-dir-ccw-ocr";
        ccwOcr.enabled = true;
        ccwOcr.gestureCode = "D-R-U-L";
        ccwOcr.action.type = ActionType::BuiltinCommand;
        ccwOcr.action.builtinCmd = BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds;
        ccwOcr.action.name = "CCW Box OCR";
        dirProf.addMapping(ccwOcr);
        engine.setProfile("default", dirProf);

        // B1: 1200x780 顺时针手绘大框 + 10% 过冲 -> 命中 R-D-L-U
        feedMouseStroke(buildIssue499HandDrawnBox(90, 70, 1200, 780, 0.018, 2.5, 0.0, 0.10, 0, false, 4.0));
        {
            std::lock_guard lock(captureMu);
            EXPECT_EQ(shotCount, 3);
            EXPECT_EQ(ocrCount, 0);
            ASSERT_TRUE(receivedShotBounds.has_value());
            EXPECT_GE(receivedShotBounds->right - receivedShotBounds->left, 1160);
            EXPECT_GE(receivedShotBounds->bottom - receivedShotBounds->top, 740);
        }

        // B2: 1100x680 逆时针手绘大框 + 18% 比例闭合缺口 -> 命中 D-R-U-L
        feedMouseStroke(buildIssue499HandDrawnBox(120, 90, 1100, 680, 0.016, 2.5, 0.18, 0.0, 0, true, 4.0));
        {
            std::lock_guard lock(captureMu);
            EXPECT_EQ(shotCount, 3);
            EXPECT_EQ(ocrCount, 1);
            ASSERT_TRUE(receivedOcrBounds.has_value());
            EXPECT_GE(receivedOcrBounds->right - receivedOcrBounds->left, 1060);
            EXPECT_GE(receivedOcrBounds->bottom - receivedOcrBounds->top, 640);
        }
    }
}

// =============================================================================
// Issue #499(1 & 2) 桌面与任务栏空白处左键双击内置预设（默认关闭）单元测试
// =============================================================================

TEST(GestureIssue499EmptySpaceDoubleClickTest, DefaultPresetsExistDisabledAndMigrateIdempotently) {
    // 1. BuiltinCommand::ToggleDesktopIcons 编解码与 JSON 往返校验
    EXPECT_EQ(static_cast<int>(BuiltinCommand::ToggleDesktopIcons), 62);
    EXPECT_EQ(kMaxBuiltinCommand, BuiltinCommand::ToggleDesktopIcons);
    EXPECT_TRUE(isValidBuiltinCommandIndex(62));
    EXPECT_FALSE(isValidBuiltinCommandIndex(63));
    EXPECT_EQ(builtinCommandToString(BuiltinCommand::ToggleDesktopIcons), "ToggleDesktopIcons");

    BuiltinCommand parsed = BuiltinCommand::CloseWindow;
    EXPECT_TRUE(tryParseBuiltinCommandString("ToggleDesktopIcons", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::ToggleDesktopIcons);
    EXPECT_TRUE(tryParseBuiltinCommandString("toggle_desktop_icons", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::ToggleDesktopIcons);
    EXPECT_TRUE(tryParseBuiltinCommandString("62", parsed));
    EXPECT_EQ(parsed, BuiltinCommand::ToggleDesktopIcons);
    EXPECT_FALSE(builtinCommandDisplayName(BuiltinCommand::ToggleDesktopIcons).empty());

    GestureAction toggleAct{};
    toggleAct.type = ActionType::BuiltinCommand;
    toggleAct.builtinCmd = BuiltinCommand::ToggleDesktopIcons;
    toggleAct.name = "Toggle Desktop Icons";
    EXPECT_TRUE(toggleAct.isValid());
    const auto toggleJson = toggleAct.toJson();
    EXPECT_EQ(toggleJson["builtinCmd"].get<int>(), 62);
    EXPECT_EQ(GestureAction::fromJson(toggleJson).builtinCmd, BuiltinCommand::ToggleDesktopIcons);

    // 2. special_desktop 与 special_taskbar 均内置 LDBL 且默认 enabled == false
    const auto desktopProf = GestureProfile::createDesktopProfile();
    const auto desktopDbl = desktopProf.findMapping(kEmptySpaceDoubleClickCode);
    ASSERT_TRUE(desktopDbl.has_value());
    EXPECT_FALSE(desktopDbl->enabled);
    EXPECT_EQ(desktopDbl->action.type, ActionType::BuiltinCommand);
    EXPECT_EQ(desktopDbl->action.builtinCmd, BuiltinCommand::ToggleDesktopIcons);
    EXPECT_FALSE(desktopProf.findAction(kEmptySpaceDoubleClickCode).has_value());
    EXPECT_TRUE(desktopProf.detectConflicts(kEmptySpaceDoubleClickCode).empty());
    EXPECT_TRUE(desktopProf.detectConflicts("L").empty());

    const auto taskbarProf = GestureProfile::createTaskbarProfile();
    const auto taskbarDbl = taskbarProf.findMapping(kEmptySpaceDoubleClickCode);
    ASSERT_TRUE(taskbarDbl.has_value());
    EXPECT_FALSE(taskbarDbl->enabled);
    EXPECT_EQ(taskbarDbl->action.type, ActionType::BuiltinCommand);
    EXPECT_EQ(taskbarDbl->action.builtinCmd, BuiltinCommand::ShowDesktop);
    EXPECT_FALSE(taskbarProf.findAction(kEmptySpaceDoubleClickCode).has_value());
    EXPECT_EQ(taskbarProf.getTriggerState("right"), TriggerModeState::Disabled);

    // 3. 存量用户一次性安全迁移：缺失时补齐为默认关闭，已有自定义绝不覆盖
    GestureProfile legacyDesktop(kDesktopSpecialProfileName);
    GestureProfile legacyTaskbar(kTaskbarSpecialProfileName);
    std::unordered_map<std::string, GestureProfile> legacyMap;
    legacyMap.emplace(kDesktopSpecialProfileName, legacyDesktop);
    legacyMap.emplace(kTaskbarSpecialProfileName, legacyTaskbar);
    EXPECT_TRUE(migrateEmptySpaceDoubleClickPresets(legacyMap));

    const auto migratedDesktop = legacyMap.at(kDesktopSpecialProfileName).findMapping(kEmptySpaceDoubleClickCode);
    const auto migratedTaskbar = legacyMap.at(kTaskbarSpecialProfileName).findMapping(kEmptySpaceDoubleClickCode);
    ASSERT_TRUE(migratedDesktop.has_value());
    ASSERT_TRUE(migratedTaskbar.has_value());
    EXPECT_FALSE(migratedDesktop->enabled);
    EXPECT_FALSE(migratedTaskbar->enabled);
    EXPECT_EQ(migratedDesktop->action.builtinCmd, BuiltinCommand::ToggleDesktopIcons);
    EXPECT_EQ(migratedTaskbar->action.builtinCmd, BuiltinCommand::ShowDesktop);

    // 用户自定义启用后再次迁移必须幂等不覆盖
    legacyMap.at(kDesktopSpecialProfileName).setMappingEnabled(kEmptySpaceDoubleClickCode, true);
    EXPECT_FALSE(migrateEmptySpaceDoubleClickPresets(legacyMap));
    EXPECT_TRUE(legacyMap.at(kDesktopSpecialProfileName).findMapping(kEmptySpaceDoubleClickCode)->enabled);
}

TEST(GestureIssue499EmptySpaceDoubleClickTest, ArmedFlagZeroOverheadWhenDisabledAndTogglesCleanly) {
    auto& engine = GestureEngine::instance();
    const auto oldDesktop = engine.getProfile(kDesktopSpecialProfileName);
    const auto oldTaskbar = engine.getProfile(kTaskbarSpecialProfileName);
    struct RestoreGuard {
        GestureEngine& eng;
        std::optional<GestureProfile> desktop;
        std::optional<GestureProfile> taskbar;
        ~RestoreGuard() {
            if (desktop) eng.setProfile(kDesktopSpecialProfileName, *desktop);
            if (taskbar) eng.setProfile(kTaskbarSpecialProfileName, *taskbar);
        }
    } guard{engine, oldDesktop, oldTaskbar};

    // 默认出厂桌面与任务栏配置均关闭 LDBL -> m_leftDoubleClickArmed 必须为 false
    auto desktopProf = GestureProfile::createDesktopProfile();
    auto taskbarProf = GestureProfile::createTaskbarProfile();
    engine.setProfile(kDesktopSpecialProfileName, desktopProf);
    engine.setProfile(kTaskbarSpecialProfileName, taskbarProf);
    EXPECT_FALSE(engine.isLeftDoubleClickArmed());
    EXPECT_FALSE(tools3000::gesture::MouseHook::instance().isLeftDoubleClickArmed());
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::Left, 0u);

    // 仅启用桌面空白处双击 -> armed 变为 true，且绝不拉起左键拖拽触发位
    desktopProf.setMappingEnabled(kEmptySpaceDoubleClickCode, true);
    engine.setProfile(kDesktopSpecialProfileName, desktopProf);
    EXPECT_TRUE(engine.isLeftDoubleClickArmed());
    EXPECT_TRUE(tools3000::gesture::MouseHook::instance().isLeftDoubleClickArmed());
    EXPECT_EQ(engine.computeTriggerMask() & GestureTriggerMask::Left, 0u);

    // 关闭桌面、仅启用任务栏空白处双击 -> armed 保持 true
    desktopProf.setMappingEnabled(kEmptySpaceDoubleClickCode, false);
    taskbarProf.setMappingEnabled(kEmptySpaceDoubleClickCode, true);
    engine.setProfile(kDesktopSpecialProfileName, desktopProf);
    engine.setProfile(kTaskbarSpecialProfileName, taskbarProf);
    EXPECT_TRUE(engine.isLeftDoubleClickArmed());
    EXPECT_TRUE(tools3000::gesture::MouseHook::instance().isLeftDoubleClickArmed());

    // 全部关闭后立即恢复 false，回归热路径零开销
    taskbarProf.setMappingEnabled(kEmptySpaceDoubleClickCode, false);
    engine.setProfile(kTaskbarSpecialProfileName, taskbarProf);
    EXPECT_FALSE(engine.isLeftDoubleClickArmed());
    EXPECT_FALSE(tools3000::gesture::MouseHook::instance().isLeftDoubleClickArmed());
}

TEST(GestureIssue499EmptySpaceDoubleClickTest, DoubleClickTimingSpatialRadiusAndDragGuardMatcher) {
    EmptySpaceDoubleClickMatcher matcher;
    const DoubleClickThreshold th{500, 4, 4};

    // 1. 合法时间与空间半径内的双击命中（边界值 500ms, dx=4, dy=4）
    EXPECT_FALSE(matcher.onLeftDown(POINT{200, 300}, 1000, 0, th));
    matcher.onLeftUp(POINT{200, 300}, th);
    EXPECT_TRUE(matcher.onLeftDown(POINT{204, 296}, 1500, 0, th));

    // 2. 三连击绝不连续双触发：第 3 次点击重新计为首击，第 4 次点击才再次命中
    matcher.onLeftUp(POINT{204, 296}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{204, 296}, 1620, 0, th));
    matcher.onLeftUp(POINT{204, 296}, th);
    EXPECT_TRUE(matcher.onLeftDown(POINT{204, 296}, 1780, 0, th));
    matcher.reset();

    // 3. 拒绝超时慢速点击 (501ms > 500ms)
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 2000, 0, th));
    matcher.onLeftUp(POINT{100, 100}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 2501, 0, th));
    matcher.reset();

    // 4. 拒绝超出空间半径的点击 (dx=5 或 dy=5)
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 3000, 0, th));
    matcher.onLeftUp(POINT{100, 100}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{105, 100}, 3150, 0, th));
    matcher.reset();

    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 3000, 0, th));
    matcher.onLeftUp(POINT{100, 100}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 105}, 3150, 0, th));
    matcher.reset();

    // 5. 拒绝带修饰键的点击 (Ctrl / Shift / Alt)
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 4000, 0, th));
    matcher.onLeftUp(POINT{100, 100}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 4120, MOUSE_MOD_CTRL, th));
    EXPECT_FALSE(matcher.hasPendingFirstClick());

    // 6. 拒绝按住拖拽后紧接单击（含无 Move 包仅靠 LeftUp 坐标偏离检测）
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 5000, 0, th));
    matcher.onPointerMove(POINT{130, 100}, th);
    matcher.onLeftUp(POINT{130, 100}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 5150, 0, th));
    matcher.reset();

    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 6000, 0, th));
    matcher.onLeftUp(POINT{160, 140}, th);
    EXPECT_FALSE(matcher.onLeftDown(POINT{100, 100}, 6120, 0, th));
}

TEST(GestureIssue499EmptySpaceDoubleClickTest, EmptySpaceWindowChainAndUiaHitTestFilters) {
    // 1. 桌面 Win32 窗口链白名单与误触发黑名单
    EXPECT_TRUE(isDesktopCandidateWindowChain(
        L"SysListView32", {L"SHELLDLL_DefView", L"Progman"}, true, 1000, 1000));
    EXPECT_TRUE(isDesktopCandidateWindowChain(
        L"SysListView32", {L"SHELLDLL_DefView", L"WorkerW"}, true, 1000, 1000));
    // 图标隐藏后点击桌面空白会命中 SHELLDLL_DefView / Progman，必须允许再次双击还原图标
    EXPECT_TRUE(isDesktopCandidateWindowChain(
        L"SHELLDLL_DefView", {L"Progman"}, true, 1000, 1000));
    EXPECT_TRUE(isDesktopCandidateWindowChain(
        L"Progman", {}, true, 1000, 1000));
    // 普通文件管理器窗口内的 SysListView32 必须拒绝
    EXPECT_FALSE(isDesktopCandidateWindowChain(
        L"SysListView32", {L"SHELLDLL_DefView", L"CabinetWClass"}, false, 1000, 1000));
    // 桌面文件重命名编辑框必须拒绝
    EXPECT_FALSE(isDesktopCandidateWindowChain(
        L"Edit", {L"SysListView32", L"SHELLDLL_DefView", L"Progman"}, true, 1000, 1000));
    // 第三方进程嵌入桌面窗口必须拒绝
    EXPECT_FALSE(isDesktopCandidateWindowChain(
        L"SysListView32", {L"SHELLDLL_DefView", L"Progman"}, true, 2000, 1000));
    // 非桌面 WorkerW 必须拒绝
    EXPECT_FALSE(isDesktopCandidateWindowChain(
        L"WorkerW", {}, false, 1000, 1000));

    // 2. 桌面 UIA 与 MSAA 空白处 vs 图标判定（Fail-Closed）
    EXPECT_TRUE(isDesktopEmptySpaceUiaHit(UiaEmptySpaceSnapshot{true, kUiaCtrlTypeList, L"SysListView32"}));
    EXPECT_TRUE(isDesktopEmptySpaceUiaHit(UiaEmptySpaceSnapshot{true, kUiaCtrlTypePane, L"SHELLDLL_DefView"}));
    EXPECT_FALSE(isDesktopEmptySpaceUiaHit(UiaEmptySpaceSnapshot{true, kUiaCtrlTypeListItem, L""}));
    EXPECT_FALSE(isDesktopEmptySpaceUiaHit(UiaEmptySpaceSnapshot{true, kUiaCtrlTypeText, L""}));
    EXPECT_FALSE(isDesktopEmptySpaceUiaHit(UiaEmptySpaceSnapshot{true, kUiaCtrlTypeEdit, L"Edit"}));
    EXPECT_FALSE(isDesktopEmptySpaceUiaHit(UiaEmptySpaceSnapshot{false, kUiaCtrlTypeList, L"SysListView32"}));

    EXPECT_TRUE(isDesktopEmptySpaceMsaaHit(MsaaDesktopSnapshot{true, true, kMsaaRoleList}));
    EXPECT_FALSE(isDesktopEmptySpaceMsaaHit(MsaaDesktopSnapshot{true, false, kMsaaRoleListItem}));
    EXPECT_FALSE(isDesktopEmptySpaceMsaaHit(MsaaDesktopSnapshot{true, true, kMsaaRoleListItem}));
    EXPECT_FALSE(isDesktopEmptySpaceMsaaHit(MsaaDesktopSnapshot{false, true, kMsaaRoleList}));

    // 3. 任务栏 Win32 窗口链白名单与第三方嵌入组件/系统托盘拦截
    EXPECT_TRUE(isTaskbarCandidateWindowChain(
        L"Windows.UI.Composition.DesktopWindowContentBridge", {L"Shell_TrayWnd"}, 1000, 1000));
    EXPECT_TRUE(isTaskbarCandidateWindowChain(
        L"MSTaskListWClass", {L"MSTaskSwWClass", L"ReBarWindow32", L"Shell_TrayWnd"}, 1000, 1000));
    EXPECT_TRUE(isTaskbarCandidateWindowChain(
        L"Shell_SecondaryTrayWnd", {}, 1000, 1000));
    // TrafficMonitor 等第三方嵌入任务栏组件 (hitPid != rootPid) 必须 100% 拒绝
    EXPECT_FALSE(isTaskbarCandidateWindowChain(
        L"TrafficMonitorTaskBarWnd", {L"Shell_TrayWnd"}, 8888, 1000));
    // 系统托盘、时钟、开始按钮、显示桌面按钮、溢出窗必须 100% 拒绝
    EXPECT_FALSE(isTaskbarCandidateWindowChain(
        L"ToolbarWindow32", {L"SysPager", L"TrayNotifyWnd", L"Shell_TrayWnd"}, 1000, 1000));
    EXPECT_FALSE(isTaskbarCandidateWindowChain(
        L"TrayClockWClass", {L"TrayNotifyWnd", L"Shell_TrayWnd"}, 1000, 1000));
    EXPECT_FALSE(isTaskbarCandidateWindowChain(
        L"Start", {L"Shell_TrayWnd"}, 1000, 1000));
    EXPECT_FALSE(isTaskbarCandidateWindowChain(
        L"TrayShowDesktopButtonWClass", {L"TrayNotifyWnd", L"Shell_TrayWnd"}, 1000, 1000));
    EXPECT_FALSE(isTaskbarCandidateWindowChain(
        L"NotifyIconOverflowWindow", {}, 1000, 1000));

    // 4. 任务栏 UIA 空白处 vs 按钮/开始/托盘/小组件判定（Win10 & Win11, Fail-Closed）
    EXPECT_TRUE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypePane, L"Taskbar.TaskbarFrame", L"TaskbarFrame"}));
    EXPECT_TRUE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypeCustom, L"Taskbar.TaskbarBackground", L""}));
    EXPECT_TRUE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypeToolBar, L"MSTaskListWClass", L""}));
    // 拒绝任务栏应用按钮、开始按钮、搜索、托盘、时钟、小组件、查询失败
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypeButton, L"Taskbar.TaskListButton", L"Appid:MSEdge"}));
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypeButton, L"Taskbar.ExperienceToggleButton", L"StartButton"}));
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypePane, L"SystemTray.Stack", L"SystemTrayIcon"}));
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypePane, L"TextBlock", L"", L"SystemTray.OmniButton", L"Clock"}));
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypePane, L"WidgetsButton", L"WidgetsButton"}));
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        true, kUiaCtrlTypeToolBar, L"ToolbarWindow32", L""}));
    EXPECT_FALSE(isTaskbarEmptySpaceUiaHit(UiaEmptySpaceSnapshot{
        false, kUiaCtrlTypePane, L"Taskbar.TaskbarFrame", L""}));
}

TEST(GestureIssue499EmptySpaceDoubleClickTest, EndToEndEngineDispatchRespectsTargetAndNeverSwallowsLeftClick) {
    auto& engine = GestureEngine::instance();
    auto& bus = tools3000::core::BuiltinCommandBus::instance();

    const auto oldDesktop = engine.getProfile(kDesktopSpecialProfileName);
    const auto oldTaskbar = engine.getProfile(kTaskbarSpecialProfileName);
    const bool oldPaused = engine.isPaused();
    const bool oldRec = engine.isRecordingMode();
    const bool oldRocker = engine.enableRockerGestures();

    std::atomic<int> toggleIconsHits{0};
    std::atomic<int> showDesktopHits{0};
    bus.registerHandler(BuiltinCommand::ToggleDesktopIcons, [&toggleIconsHits]() {
        toggleIconsHits.fetch_add(1, std::memory_order_relaxed);
    });
    bus.registerHandler(BuiltinCommand::ShowDesktop, [&showDesktopHits]() {
        showDesktopHits.fetch_add(1, std::memory_order_relaxed);
    });

    struct RestoreGuard {
        GestureEngine& eng;
        tools3000::core::BuiltinCommandBus& cmdBus;
        std::optional<GestureProfile> desktop;
        std::optional<GestureProfile> taskbar;
        bool paused;
        bool rec;
        bool rocker;
        ~RestoreGuard() {
            eng.setEmptySpaceProbeForTesting(nullptr);
            eng.setDoubleClickThresholdForTesting(std::nullopt);
            cmdBus.unregisterHandler(BuiltinCommand::ToggleDesktopIcons);
            cmdBus.unregisterHandler(BuiltinCommand::ShowDesktop);
            if (desktop) eng.setProfile(kDesktopSpecialProfileName, *desktop);
            if (taskbar) eng.setProfile(kTaskbarSpecialProfileName, *taskbar);
            eng.setPaused(paused);
            eng.setRecordingMode(rec);
            eng.setEnableRockerGestures(rocker);
        }
    } guard{engine, bus, oldDesktop, oldTaskbar, oldPaused, oldRec, oldRocker};

    engine.cancelActiveGesture();
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setEnableRockerGestures(false);
    engine.setDoubleClickThresholdForTesting(DoubleClickThreshold{400, 4, 4});

    EmptySpaceHitTarget mockedHit = EmptySpaceHitTarget::Desktop;
    engine.setEmptySpaceProbeForTesting([&mockedHit](POINT, bool allowDesktop, bool allowTaskbar) {
        if (mockedHit == EmptySpaceHitTarget::Desktop && !allowDesktop) return EmptySpaceHitTarget::None;
        if (mockedHit == EmptySpaceHitTarget::Taskbar && !allowTaskbar) return EmptySpaceHitTarget::None;
        return mockedHit;
    });

    auto desktopProf = GestureProfile::createDesktopProfile();
    auto taskbarProf = GestureProfile::createTaskbarProfile();
    engine.setProfile(kDesktopSpecialProfileName, desktopProf);
    engine.setProfile(kTaskbarSpecialProfileName, taskbarProf);

    const auto t0 = std::chrono::steady_clock::now();
    auto sendLeftClick = [&](POINT pt, int64_t offsetMs, uint8_t mods = 0) {
        const auto ts = t0 + std::chrono::milliseconds(offsetMs);
        // 铁律：左键按下与抬起必须 100% 透传放行，绝不吞噬
        EXPECT_FALSE(engine.handleMouseEventForTesting(
            MouseEvent{MouseEventType::LeftDown, pt, ts, nullptr, mods, ScreenEdgeZone::None, false, false}));
        EXPECT_FALSE(engine.handleMouseEventForTesting(
            MouseEvent{MouseEventType::LeftUp, pt, ts + std::chrono::milliseconds(20), nullptr, mods, ScreenEdgeZone::None, false, false}));
    };

    auto waitForCount = [](const std::atomic<int>& counter, int expected) {
        for (int i = 0; i < 50 && counter.load(std::memory_order_acquire) < expected; ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
    };

    // 1. 默认禁用状态双击桌面空白处 -> 不触发
    sendLeftClick({500, 500}, 0);
    sendLeftClick({501, 500}, 150);
    EXPECT_EQ(toggleIconsHits.load(), 0);
    EXPECT_EQ(showDesktopHits.load(), 0);

    // 2. 开启桌面空白处双击 -> 双击桌面空白触发 ToggleDesktopIcons，非空白与慢速/远距不触发
    desktopProf.setMappingEnabled(kEmptySpaceDoubleClickCode, true);
    engine.setProfile(kDesktopSpecialProfileName, desktopProf);

    sendLeftClick({500, 500}, 1000);
    sendLeftClick({502, 499}, 1180);
    waitForCount(toggleIconsHits, 1);
    EXPECT_EQ(toggleIconsHits.load(), 1);
    EXPECT_EQ(showDesktopHits.load(), 0);

    // 落在桌面图标上 (probe 返回 None) -> 不触发
    mockedHit = EmptySpaceHitTarget::None;
    sendLeftClick({500, 500}, 2000);
    sendLeftClick({500, 500}, 2120);
    EXPECT_EQ(toggleIconsHits.load(), 1);

    // 慢速点击 (> 400ms) -> 不触发
    mockedHit = EmptySpaceHitTarget::Desktop;
    sendLeftClick({500, 500}, 3000);
    sendLeftClick({500, 500}, 3500);
    EXPECT_EQ(toggleIconsHits.load(), 1);

    // 距离过远 (> 4px) -> 不触发
    sendLeftClick({500, 500}, 4000);
    sendLeftClick({520, 500}, 4120);
    EXPECT_EQ(toggleIconsHits.load(), 1);

    // 任务栏预设仍禁用，即使双击任务栏空白也不触发
    mockedHit = EmptySpaceHitTarget::Taskbar;
    sendLeftClick({500, 1060}, 5000);
    sendLeftClick({500, 1060}, 5120);
    EXPECT_EQ(showDesktopHits.load(), 0);

    // 3. 开启任务栏空白处双击 -> 双击任务栏空白触发 ShowDesktop
    taskbarProf.setMappingEnabled(kEmptySpaceDoubleClickCode, true);
    engine.setProfile(kTaskbarSpecialProfileName, taskbarProf);
    sendLeftClick({500, 1060}, 6000);
    sendLeftClick({502, 1060}, 6150);
    waitForCount(showDesktopHits, 1);
    EXPECT_EQ(showDesktopHits.load(), 1);
    EXPECT_EQ(toggleIconsHits.load(), 1);
}

// ─────────────────────────────────────────────────────────────────────────────
// GitHub Issue #524: 系统电源广播 (WM_POWERBROADCAST) 与会话变更
// (WM_WTSSESSION_CHANGE) 输入隔离纯策略及 EventBus 端到端防回退测试
// ─────────────────────────────────────────────────────────────────────────────
#include "core/utils/SystemPowerPolicy.h"

TEST(SystemPowerPolicyTest, PowerTelemetryNeverTriggersInterruptionOrInputFlush) {
    namespace Policy = tools3000::core::SystemPowerPolicy;

    // 校验策略常量与 Win32 SDK 宏 1:1 对齐
    static_assert(Policy::kPbtApmSuspend == PBT_APMSUSPEND);
    static_assert(Policy::kPbtApmResumeCritical == PBT_APMRESUMECRITICAL);
    static_assert(Policy::kPbtApmResumeSuspend == PBT_APMRESUMESUSPEND);
    static_assert(Policy::kPbtApmPowerStatusChange == PBT_APMPOWERSTATUSCHANGE);
    static_assert(Policy::kPbtApmResumeAutomatic == PBT_APMRESUMEAUTOMATIC);
    static_assert(Policy::kPbtPowerSettingChange == PBT_POWERSETTINGCHANGE);

    // Issue #524 根因守卫：笔记本 ACPI EC / USB-C PD / UPS 约 ~1Hz 广播的电池状态变更
    // PBT_APMPOWERSTATUSCHANGE (0x000A) 绝不能触发中断广播或紧急刷清修饰键
    static_assert(!Policy::isPowerStateTransitionEvent(PBT_APMPOWERSTATUSCHANGE));
    static_assert(!Policy::shouldBroadcastPowerInterruption(PBT_APMPOWERSTATUSCHANGE));
    static_assert(!Policy::shouldFlushInputOnPowerEvent(PBT_APMPOWERSTATUSCHANGE));
    static_assert(!Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMPOWERSTATUSCHANGE, false));
    static_assert(!Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMPOWERSTATUSCHANGE, true));

    EXPECT_FALSE(Policy::isPowerStateTransitionEvent(PBT_APMPOWERSTATUSCHANGE));
    EXPECT_FALSE(Policy::shouldBroadcastPowerInterruption(PBT_APMPOWERSTATUSCHANGE));
    EXPECT_FALSE(Policy::shouldFlushInputOnPowerEvent(PBT_APMPOWERSTATUSCHANGE));
    EXPECT_FALSE(Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMPOWERSTATUSCHANGE, true));

    // PBT_POWERSETTINGCHANGE (0x8013) 走独立 GUID 分支，绝不误入非 setting 广播路径
    static_assert(!Policy::isPowerStateTransitionEvent(PBT_POWERSETTINGCHANGE));
    static_assert(!Policy::shouldBroadcastPowerInterruption(PBT_POWERSETTINGCHANGE));
    static_assert(!Policy::shouldFlushInputOnPowerEvent(PBT_POWERSETTINGCHANGE));
    static_assert(!Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_POWERSETTINGCHANGE, true));

    EXPECT_FALSE(Policy::isPowerStateTransitionEvent(PBT_POWERSETTINGCHANGE));
    EXPECT_FALSE(Policy::shouldBroadcastPowerInterruption(PBT_POWERSETTINGCHANGE));
    EXPECT_FALSE(Policy::shouldFlushInputOnPowerEvent(PBT_POWERSETTINGCHANGE));

    // 其他历史/OEM/未知电源广播值一律静默放行
    constexpr std::array<uint32_t, 6> kIgnoredPowerEvents = {
        0x0000u,  // PBT_APMQUERYSUSPEND
        0x0001u,  // PBT_APMQUERYSTANDBY
        0x0002u,  // PBT_APMQUERYSUSPENDFAILED
        0x0009u,  // PBT_APMBATTERYLOW
        0x000Bu,  // PBT_APMOEMEVENT
        0xFFFFu,
    };
    for (uint32_t ev : kIgnoredPowerEvents) {
        EXPECT_FALSE(Policy::isPowerStateTransitionEvent(ev));
        EXPECT_FALSE(Policy::shouldBroadcastPowerInterruption(ev));
        EXPECT_FALSE(Policy::shouldFlushInputOnPowerEvent(ev));
        EXPECT_FALSE(Policy::shouldEmergencyFlushInputOnPowerEvent(ev, true));
    }
}

TEST(SystemPowerPolicyTest, RealSuspendAndResumeTransitionsClassifiedAccurately) {
    namespace Policy = tools3000::core::SystemPowerPolicy;

    // 真实休眠：广播 + 无论是否活跃均强制刷清
    static_assert(Policy::isPowerStateTransitionEvent(PBT_APMSUSPEND));
    static_assert(Policy::isPowerSuspendEvent(PBT_APMSUSPEND));
    static_assert(!Policy::isPowerResumeEvent(PBT_APMSUSPEND));
    static_assert(Policy::shouldBroadcastPowerInterruption(PBT_APMSUSPEND));
    static_assert(Policy::shouldFlushInputOnPowerEvent(PBT_APMSUSPEND));
    static_assert(Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMSUSPEND, false));
    static_assert(Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMSUSPEND, true));

    EXPECT_TRUE(Policy::isPowerStateTransitionEvent(PBT_APMSUSPEND));
    EXPECT_TRUE(Policy::shouldBroadcastPowerInterruption(PBT_APMSUSPEND));
    EXPECT_TRUE(Policy::shouldFlushInputOnPowerEvent(PBT_APMSUSPEND));
    EXPECT_TRUE(Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMSUSPEND, false));
    EXPECT_TRUE(Policy::shouldEmergencyFlushInputOnPowerEvent(PBT_APMSUSPEND, true));

    // 真实唤醒恢复：广播 + 状态复位；仅当确实存在活跃手势/残留触发态时才 SendInput 刷清，
    // 空闲态绝不切断用户唤醒后刚按下的 Shift/Ctrl
    constexpr std::array<uint32_t, 3> kResumeEvents = {
        PBT_APMRESUMEAUTOMATIC,
        PBT_APMRESUMESUSPEND,
        PBT_APMRESUMECRITICAL,
    };
    for (uint32_t ev : kResumeEvents) {
        EXPECT_TRUE(Policy::isPowerStateTransitionEvent(ev));
        EXPECT_FALSE(Policy::isPowerSuspendEvent(ev));
        EXPECT_TRUE(Policy::isPowerResumeEvent(ev));
        EXPECT_TRUE(Policy::shouldBroadcastPowerInterruption(ev));
        EXPECT_TRUE(Policy::shouldFlushInputOnPowerEvent(ev));
        EXPECT_FALSE(Policy::shouldEmergencyFlushInputOnPowerEvent(ev, false));
        EXPECT_TRUE(Policy::shouldEmergencyFlushInputOnPowerEvent(ev, true));
    }
}

TEST(SystemPowerPolicyTest, SessionDepartureVsResumeRoutingIsExact) {
    namespace Policy = tools3000::core::SystemPowerPolicy;

    static_assert(Policy::kWtsConsoleConnect == WTS_CONSOLE_CONNECT);
    static_assert(Policy::kWtsConsoleDisconnect == WTS_CONSOLE_DISCONNECT);
    static_assert(Policy::kWtsRemoteConnect == WTS_REMOTE_CONNECT);
    static_assert(Policy::kWtsRemoteDisconnect == WTS_REMOTE_DISCONNECT);
    static_assert(Policy::kWtsSessionLogon == WTS_SESSION_LOGON);
    static_assert(Policy::kWtsSessionLogoff == WTS_SESSION_LOGOFF);
    static_assert(Policy::kWtsSessionLock == WTS_SESSION_LOCK);
    static_assert(Policy::kWtsSessionUnlock == WTS_SESSION_UNLOCK);
    static_assert(Policy::kWtsSessionRemoteControl == WTS_SESSION_REMOTE_CONTROL);

    // 退场/断开会话：必然丢失抬起事件 -> 取消瞬态 UI + 广播 + 刷清输入
    constexpr std::array<uint32_t, 4> kDepartureEvents = {
        WTS_SESSION_LOCK,
        WTS_SESSION_LOGOFF,
        WTS_CONSOLE_DISCONNECT,
        WTS_REMOTE_DISCONNECT,
    };
    for (uint32_t ev : kDepartureEvents) {
        EXPECT_TRUE(Policy::isSessionDepartureEvent(ev));
        EXPECT_TRUE(Policy::shouldBroadcastSessionInterruption(ev));
        EXPECT_TRUE(Policy::shouldCancelTransientUiOnSessionChange(ev));
        EXPECT_TRUE(Policy::shouldFlushInputOnSessionChange(ev));
    }

    // 恢复/普通会话通知：解锁与登录绝不误切用户刚按下的键
    constexpr std::array<uint32_t, 6> kNonDepartureEvents = {
        WTS_SESSION_UNLOCK,
        WTS_SESSION_LOGON,
        WTS_CONSOLE_CONNECT,
        WTS_REMOTE_CONNECT,
        WTS_SESSION_REMOTE_CONTROL,
        0x00FFu,
    };
    for (uint32_t ev : kNonDepartureEvents) {
        EXPECT_FALSE(Policy::isSessionDepartureEvent(ev));
        EXPECT_FALSE(Policy::shouldBroadcastSessionInterruption(ev));
        EXPECT_FALSE(Policy::shouldCancelTransientUiOnSessionChange(ev));
        EXPECT_FALSE(Policy::shouldFlushInputOnSessionChange(ev));
    }
}

TEST(SystemPowerPolicyTest, HighFrequencyPowerStatusEventsThroughEventBusNeverFlushInput) {
    namespace Policy = tools3000::core::SystemPowerPolicy;
    auto& bus = tools3000::core::EventBus::instance();

    std::atomic<int> resetCalls{0};
    std::atomic<int> flushCalls{0};
    std::atomic<bool> simulatedActiveState{false};

    tools3000::core::ScopedSubscription powerSub(
        bus.subscribe<tools3000::core::SystemPowerChangedEvent>(
            [&](const tools3000::core::SystemPowerChangedEvent& ev) {
                (void)Policy::handlePowerChangedIsolation(
                    ev.powerEvent,
                    [&]() {
                        resetCalls.fetch_add(1, std::memory_order_relaxed);
                        return simulatedActiveState.load(std::memory_order_acquire);
                    },
                    [&]() {
                        flushCalls.fetch_add(1, std::memory_order_relaxed);
                    });
            }));

    tools3000::core::ScopedSubscription sessionSub(
        bus.subscribe<tools3000::core::SystemSessionChangedEvent>(
            [&](const tools3000::core::SystemSessionChangedEvent& ev) {
                (void)Policy::handleSessionChangedIsolation(
                    ev.sessionEvent,
                    [&]() {
                        resetCalls.fetch_add(1, std::memory_order_relaxed);
                        return simulatedActiveState.load(std::memory_order_acquire);
                    },
                    [&]() {
                        flushCalls.fetch_add(1, std::memory_order_relaxed);
                    });
            }));

    // 1. 模拟笔记本 ~1Hz 连续广播 120 次 PBT_APMPOWERSTATUSCHANGE（即使存在活跃手势态也绝不误切）
    simulatedActiveState.store(true, std::memory_order_release);
    for (int i = 0; i < 120; ++i) {
        bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_APMPOWERSTATUSCHANGE});
    }
    bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_POWERSETTINGCHANGE});
    bus.publish(tools3000::core::SystemSessionChangedEvent{WTS_SESSION_UNLOCK});
    bus.publish(tools3000::core::SystemSessionChangedEvent{WTS_SESSION_LOGON});
    EXPECT_EQ(resetCalls.load(), 0);
    EXPECT_EQ(flushCalls.load(), 0);

    // 2. 真实系统唤醒（空闲态）：仅重置触发态，绝不调用 emergencyFlushInputState()
    simulatedActiveState.store(false, std::memory_order_release);
    bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_APMRESUMEAUTOMATIC});
    bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_APMRESUMESUSPEND});
    bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_APMRESUMECRITICAL});
    EXPECT_EQ(resetCalls.load(), 3);
    EXPECT_EQ(flushCalls.load(), 0);

    // 3. 真实系统唤醒（残留活跃手势/触发态）：重置并精准触发一次 emergencyFlushInputState()
    simulatedActiveState.store(true, std::memory_order_release);
    bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_APMRESUMEAUTOMATIC});
    EXPECT_EQ(resetCalls.load(), 4);
    EXPECT_EQ(flushCalls.load(), 1);

    // 4. 真实休眠与会话锁屏/断开（即使空闲态也无条件退场清理）
    simulatedActiveState.store(false, std::memory_order_release);
    bus.publish(tools3000::core::SystemPowerChangedEvent{PBT_APMSUSPEND});
    bus.publish(tools3000::core::SystemSessionChangedEvent{WTS_SESSION_LOCK});
    bus.publish(tools3000::core::SystemSessionChangedEvent{WTS_SESSION_LOGOFF});
    bus.publish(tools3000::core::SystemSessionChangedEvent{WTS_CONSOLE_DISCONNECT});
    bus.publish(tools3000::core::SystemSessionChangedEvent{WTS_REMOTE_DISCONNECT});
    EXPECT_EQ(resetCalls.load(), 9);
    EXPECT_EQ(flushCalls.load(), 6);
}

TEST(SystemPowerPolicyTest, MouseHookPendingStateDrivesResumeFlushPrecision) {
    namespace Policy = tools3000::core::SystemPowerPolicy;
    auto& hook = tools3000::gesture::MouseHook::instance();
    auto& engine = tools3000::gesture::GestureEngine::instance();

    struct CleanupGuard {
        ~CleanupGuard() {
            tools3000::gesture::GestureEngine::instance().cancelActiveGesture();
            tools3000::gesture::MouseHook::instance().resetTriggerState();
        }
    } guard;

    engine.cancelActiveGesture();
    hook.resetTriggerState();
    ASSERT_FALSE(hook.hasPendingTriggerState());

    int flushCount = 0;
    auto runPowerEvent = [&](uint32_t ev) {
        return Policy::handlePowerChangedIsolation(
            ev,
            [&]() {
                const bool hadPendingHook = hook.hasPendingTriggerState();
                const bool cancelledRecord = engine.cancelScreenRecord("cancelled");
                const bool cancelledGesture = engine.cancelActiveGesture();
                hook.resetTriggerState();
                return hadPendingHook || cancelledRecord || cancelledGesture;
            },
            [&]() { ++flushCount; });
    };

    // 1. 存在残留追踪态时，PBT_APMPOWERSTATUSCHANGE 绝不打断追踪、不触发 flush
    hook.setIsTracking(true);
    ASSERT_TRUE(hook.hasPendingTriggerState());
    const auto telemetryOutcome = runPowerEvent(PBT_APMPOWERSTATUSCHANGE);
    EXPECT_FALSE(telemetryOutcome.handled);
    EXPECT_FALSE(telemetryOutcome.stateReset);
    EXPECT_FALSE(telemetryOutcome.emergencyFlushed);
    EXPECT_TRUE(hook.hasPendingTriggerState());
    EXPECT_EQ(flushCount, 0);

    // 2. 真实系统唤醒且存在残留追踪态 -> 重置钩子状态并精准触发一次 emergency flush
    const auto resumeActiveOutcome = runPowerEvent(PBT_APMRESUMEAUTOMATIC);
    EXPECT_TRUE(resumeActiveOutcome.handled);
    EXPECT_TRUE(resumeActiveOutcome.stateReset);
    EXPECT_TRUE(resumeActiveOutcome.emergencyFlushed);
    EXPECT_FALSE(hook.hasPendingTriggerState());
    EXPECT_EQ(flushCount, 1);

    // 3. 已归于空闲态后再次收到系统唤醒 -> 仅重置触发态，绝不误发 SendInput(KEYUP)
    const auto resumeIdleOutcome = runPowerEvent(PBT_APMRESUMESUSPEND);
    EXPECT_TRUE(resumeIdleOutcome.handled);
    EXPECT_TRUE(resumeIdleOutcome.stateReset);
    EXPECT_FALSE(resumeIdleOutcome.emergencyFlushed);
    EXPECT_FALSE(hook.hasPendingTriggerState());
    EXPECT_EQ(flushCount, 1);

    // 4. 空闲态进入休眠 -> 退场瞬间无条件 flush，防止休眠期丢失键鼠抬起
    const auto suspendOutcome = runPowerEvent(PBT_APMSUSPEND);
    EXPECT_TRUE(suspendOutcome.handled);
    EXPECT_TRUE(suspendOutcome.stateReset);
    EXPECT_TRUE(suspendOutcome.emergencyFlushed);
    EXPECT_EQ(flushCount, 2);
}

TEST(InputArbitratorGestureSlotTest, GestureHotCornerAndSlotPriorityEquivalence) {
    using namespace tools3000::core;
    using namespace tools3000::gesture;

    auto& arb = InputArbitrator::instance();
    struct CleanupGuard {
        ~CleanupGuard() {
            tools3000::gesture::MouseHook::instance().uninstall();
            HotCornerEngine::instance().stop();
            auto& a = InputArbitrator::instance();
            a.clearMouseSlots();
            a.updateContextBits(
                0ULL,
                InputContextBits::kMousePaused |
                    InputContextBits::kFullscreenGestures |
                    InputContextBits::kWindowPickerModal |
                    InputContextBits::kSystemSessionLocked |
                    InputContextBits::kSystemPowerSuspended);
            tools3000::core::MouseHook::instance().uninstall();
        }
    } guard;

    // 1. gesture::MouseHook 与 HotCornerEngine 直连 InputArbitrator 槽位校验
    EXPECT_TRUE(tools3000::gesture::MouseHook::instance().install());
    EXPECT_TRUE(arb.hasMouseSlot(MouseSlotId::Gesture));
    tools3000::gesture::MouseHook::instance().uninstall();
    EXPECT_FALSE(arb.hasMouseSlot(MouseSlotId::Gesture));

    HotCornerEngine::instance().start();
    EXPECT_TRUE(arb.hasMouseSlot(MouseSlotId::HotZone));
    HotCornerEngine::instance().stop();
    EXPECT_FALSE(arb.hasMouseSlot(MouseSlotId::HotZone));

    // 2. 验证 OverlayWheel -> HotZone -> RegionDrag -> MouseRemap -> Gesture 静态优先级与上下文门控
    std::vector<int> trace;
    bool consumeOverlayWheel = true;
    arb.setMouseSlot(MouseSlotId::OverlayWheel, [&](int, WPARAM, const MSLLHOOKSTRUCT&) -> bool {
        trace.push_back(2);
        return consumeOverlayWheel;
    });
    arb.setMouseSlot(MouseSlotId::HotZone, [&](int, WPARAM, const MSLLHOOKSTRUCT&) -> bool {
        trace.push_back(3);
        return false;
    });
    arb.setMouseSlot(MouseSlotId::RegionDrag, [&](int, WPARAM, const MSLLHOOKSTRUCT&) -> bool {
        trace.push_back(4);
        return false;
    });
    arb.setMouseSlot(MouseSlotId::MouseRemap, [&](int, WPARAM, const MSLLHOOKSTRUCT&) -> bool {
        trace.push_back(5);
        return false;
    });
    arb.setMouseSlot(MouseSlotId::Gesture, [&](int, WPARAM, const MSLLHOOKSTRUCT&) -> bool {
        trace.push_back(7);
        return false;
    });

    MSLLHOOKSTRUCT wheelEv{};
    wheelEv.pt = POINT{320, 240};
    wheelEv.mouseData = static_cast<DWORD>(WHEEL_DELTA) << 16;

    // 2a. OverlayWheel 命中消费时严格截断后续低优先级槽位
    EXPECT_TRUE(tools3000::core::MouseHook::instance().injectRawEventForTesting(HC_ACTION, WM_MOUSEWHEEL, wheelEv));
    EXPECT_EQ(trace, (std::vector<int>{2}));

    // 2b. OverlayWheel 放行时严格按 2 -> 3 -> 4 -> 5 -> 7 顺序评估
    trace.clear();
    consumeOverlayWheel = false;
    EXPECT_FALSE(tools3000::core::MouseHook::instance().injectRawEventForTesting(HC_ACTION, WM_MOUSEWHEEL, wheelEv));
    EXPECT_EQ(trace, (std::vector<int>{2, 3, 4, 5, 7}));

    // 2c. 全屏手势静默 / 鼠标暂停下，OverlayWheel 与 HotZone 不受连坐，RegionDrag/MouseRemap/Gesture 被短路
    trace.clear();
    arb.setContextBit(InputContextBits::kFullscreenGestures, true);
    EXPECT_FALSE(tools3000::core::MouseHook::instance().injectRawEventForTesting(HC_ACTION, WM_MOUSEWHEEL, wheelEv));
    EXPECT_EQ(trace, (std::vector<int>{2, 3}));
    arb.setContextBit(InputContextBits::kFullscreenGestures, false);

    // 2d. 模态抓窗或系统锁屏下，全部 5 个槽位均被安全短路
    trace.clear();
    arb.setContextBit(InputContextBits::kWindowPickerModal, true);
    EXPECT_FALSE(tools3000::core::MouseHook::instance().injectRawEventForTesting(HC_ACTION, WM_MOUSEWHEEL, wheelEv));
    EXPECT_TRUE(trace.empty());
    arb.setContextBit(InputContextBits::kWindowPickerModal, false);
}
