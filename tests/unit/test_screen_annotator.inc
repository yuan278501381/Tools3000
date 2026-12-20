// ─────────────────────────────────────────────────────────────────────────────
// test_screen_annotator.inc — 屏幕实时画图 / 标注子系统 (Issue #217) 防回退单测
// ─────────────────────────────────────────────────────────────────────────────

namespace {

using namespace tools3000::ui;

AnnotatorStroke makeLineStroke(float x0, float y0, float x1, float y1,
                               AnnotatorTool tool = AnnotatorTool::Line,
                               float width = 4.0f) {
    AnnotatorStroke s{};
    s.tool = tool;
    s.strokeWidth = width;
    s.color = resolveAnnotatorColor("#EF4444", 1.0f);
    s.points = {AnnotatorPoint{x0, y0, 0.5f}, AnnotatorPoint{x1, y1, 0.5f}};
    return s;
}

}  // namespace

TEST(ScreenAnnotatorTest, ToolEnumStringAndShortcutMapping) {
    const std::array<std::pair<AnnotatorTool, const char*>, 8> cases = {{
        {AnnotatorTool::Pen, "pen"},
        {AnnotatorTool::Highlighter, "highlighter"},
        {AnnotatorTool::Line, "line"},
        {AnnotatorTool::Arrow, "arrow"},
        {AnnotatorTool::Rect, "rect"},
        {AnnotatorTool::Ellipse, "ellipse"},
        {AnnotatorTool::Text, "text"},
        {AnnotatorTool::Eraser, "eraser"},
    }};

    for (size_t i = 0; i < cases.size(); ++i) {
        EXPECT_STREQ(annotatorToolToString(cases[i].first), cases[i].second);
        EXPECT_EQ(annotatorToolFromString(cases[i].second), cases[i].first);

        const uint32_t digitVk = static_cast<uint32_t>('1' + i);
        const uint32_t numpadVk = static_cast<uint32_t>(0x61 + i);
        EXPECT_EQ(annotatorToolForShortcutVk(digitVk), cases[i].first);
        EXPECT_EQ(annotatorToolForShortcutVk(numpadVk), cases[i].first);
    }

    EXPECT_EQ(annotatorToolForShortcutVk('T'), AnnotatorTool::Text);
    EXPECT_EQ(annotatorToolFromString("text_note"), AnnotatorTool::Text);
    EXPECT_EQ(annotatorToolFromString("rectangle"), AnnotatorTool::Rect);
    EXPECT_EQ(annotatorToolFromString("circle"), AnnotatorTool::Ellipse);
    EXPECT_EQ(annotatorToolFromString("unknown_tool"), AnnotatorTool::Pen);
    EXPECT_FALSE(annotatorToolForShortcutVk('9').has_value());
}

TEST(ScreenAnnotatorTest, ColorPaletteParsingAndZoomItShortcuts) {
    EXPECT_EQ(kAnnotatorColorPalette.size(), 6u);
    const std::array<std::pair<uint32_t, const char*>, 6> expected = {{
        {'R', "#EF4444"},
        {'B', "#3B82F6"},
        {'Y', "#FACC15"},
        {'G', "#10B981"},
        {'O', "#F97316"},
        {'W', "#FFFFFF"},
    }};

    for (size_t i = 0; i < expected.size(); ++i) {
        const auto idx = annotatorColorIndexForShortcutVk(expected[i].first);
        ASSERT_TRUE(idx.has_value());
        EXPECT_EQ(*idx, i);
        EXPECT_STREQ(kAnnotatorColorPalette[*idx].hex, expected[i].second);

        AnnotatorColorF parsed{};
        EXPECT_TRUE(parseAnnotatorHexColor(expected[i].second, parsed, 0.8f));
        EXPECT_NEAR(parsed.a, 0.8f, 1e-4f);
    }

    EXPECT_FALSE(annotatorColorIndexForShortcutVk('Z').has_value());
    EXPECT_EQ(normalizeAnnotatorHexColor("3b82f6"), "#3B82F6");
    EXPECT_EQ(normalizeAnnotatorHexColor("#facc15"), "#FACC15");
    EXPECT_EQ(normalizeAnnotatorHexColor("not-a-color", "#10B981"), "#10B981");
}

TEST(ScreenAnnotatorTest, ShiftConstraintSnapsLineArrow45DegAndLocksSquareCircle) {
    const AnnotatorPoint start{100.0f, 100.0f, 0.5f};

    // 接近 0° -> 水平吸附
    const auto snappedHoriz = constrainShapeEndpoint(
        AnnotatorTool::Line, start, AnnotatorPoint{200.0f, 112.0f, 0.5f}, true);
    EXPECT_NEAR(snappedHoriz.y, 100.0f, 1e-3f);
    EXPECT_GT(snappedHoriz.x, 195.0f);

    // 接近 45° -> 45° 吸附 (dx == dy)
    const auto snappedDiag = constrainShapeEndpoint(
        AnnotatorTool::Arrow, start, AnnotatorPoint{210.0f, 190.0f, 0.5f}, true);
    EXPECT_NEAR(snappedDiag.x - start.x, snappedDiag.y - start.y, 1e-3f);

    // 接近 90° -> 垂直吸附
    const auto snappedVert = constrainShapeEndpoint(
        AnnotatorTool::Line, start, AnnotatorPoint{108.0f, 260.0f, 0.5f}, true);
    EXPECT_NEAR(snappedVert.x, 100.0f, 1e-3f);
    EXPECT_GT(snappedVert.y, 255.0f);

    // 未按 Shift 保持原始坐标
    const auto raw = constrainShapeEndpoint(
        AnnotatorTool::Line, start, AnnotatorPoint{210.0f, 137.0f, 0.5f}, false);
    EXPECT_FLOAT_EQ(raw.x, 210.0f);
    EXPECT_FLOAT_EQ(raw.y, 137.0f);

    // 矩形锁定正方形（包含负象限拖动）
    const auto sqPos = constrainShapeEndpoint(
        AnnotatorTool::Rect, start, AnnotatorPoint{180.0f, 130.0f, 0.5f}, true);
    EXPECT_FLOAT_EQ(sqPos.x, 180.0f);
    EXPECT_FLOAT_EQ(sqPos.y, 180.0f);

    const auto sqNeg = constrainShapeEndpoint(
        AnnotatorTool::Ellipse, start, AnnotatorPoint{70.0f, 10.0f, 0.5f}, true);
    EXPECT_FLOAT_EQ(sqNeg.x, 10.0f);
    EXPECT_FLOAT_EQ(sqNeg.y, 10.0f);
}

TEST(ScreenAnnotatorTest, ArrowGeometryAndDegenerateSafety) {
    const auto deg = computeArrowGeometry(
        AnnotatorPoint{10.0f, 10.0f, 0.5f},
        AnnotatorPoint{10.5f, 10.5f, 0.5f},
        4.0f);
    EXPECT_FALSE(deg.valid);

    const auto geo = computeArrowGeometry(
        AnnotatorPoint{0.0f, 0.0f, 0.5f},
        AnnotatorPoint{200.0f, 0.0f, 0.5f},
        6.0f);
    ASSERT_TRUE(geo.valid);
    EXPECT_FLOAT_EQ(geo.tip.x, 200.0f);
    EXPECT_FLOAT_EQ(geo.tip.y, 0.0f);
    // 杆身必须短于尖端且左右翼对称
    EXPECT_LT(geo.shaftEnd.x, geo.tip.x);
    EXPECT_LT(geo.leftWing.x, geo.tip.x);
    EXPECT_NEAR(geo.leftWing.x, geo.rightWing.x, 1e-4f);
    EXPECT_NEAR(geo.leftWing.y, -geo.rightWing.y, 1e-4f);
    EXPECT_GT(geo.notch.x, geo.leftWing.x);
    EXPECT_LT(geo.notch.x, geo.tip.x);
}

TEST(ScreenAnnotatorTest, CatmullRomSmoothingAndPointDeduplication) {
    std::vector<AnnotatorPoint> pts;
    EXPECT_TRUE(shouldAppendFreehandPoint(pts, AnnotatorPoint{10.0f, 10.0f, 0.5f}));
    pts.push_back(AnnotatorPoint{10.0f, 10.0f, 0.5f});
    // 距离过近 (< 1.75px) 应过滤抖动
    EXPECT_FALSE(shouldAppendFreehandPoint(pts, AnnotatorPoint{10.8f, 10.6f, 0.5f}));
    // 超过阈值应接纳
    EXPECT_TRUE(shouldAppendFreehandPoint(pts, AnnotatorPoint{15.0f, 12.0f, 0.6f}));

    pts.push_back(AnnotatorPoint{30.0f, 20.0f, 0.6f});
    pts.push_back(AnnotatorPoint{60.0f, 50.0f, 0.8f});
    pts.push_back(AnnotatorPoint{90.0f, 40.0f, 0.5f});

    const auto segs = buildCatmullRomCubicSegments(pts);
    ASSERT_EQ(segs.size(), 3u);
    EXPECT_FLOAT_EQ(segs.front().p0.x, 10.0f);
    EXPECT_FLOAT_EQ(segs.back().p1.x, 90.0f);
    for (const auto& seg : segs) {
        EXPECT_TRUE(std::isfinite(seg.c1.x));
        EXPECT_TRUE(std::isfinite(seg.c1.y));
        EXPECT_TRUE(std::isfinite(seg.c2.x));
        EXPECT_TRUE(std::isfinite(seg.c2.y));
    }
}

TEST(ScreenAnnotatorTest, PenPressureMappingSmoothingAndStrokeWidthClamping) {
    EXPECT_FLOAT_EQ(normalizePenPressureRaw(0), 0.0f);
    EXPECT_FLOAT_EQ(normalizePenPressureRaw(512), 0.5f);
    EXPECT_FLOAT_EQ(normalizePenPressureRaw(1024), 1.0f);
    EXPECT_FLOAT_EQ(normalizePenPressureRaw(2048), 1.0f);

    // 禁用压感时始终返回恒定基础线宽
    EXPECT_FLOAT_EQ(computePressureStrokeWidth(6.0f, 0.0f, false), 6.0f);
    EXPECT_FLOAT_EQ(computePressureStrokeWidth(6.0f, 1.0f, false), 6.0f);

    // 启用压感时单调映射 0.45x ~ 1.65x
    const float wMin = computePressureStrokeWidth(10.0f, 0.0f, true);
    const float wMid = computePressureStrokeWidth(10.0f, 0.5f, true);
    const float wMax = computePressureStrokeWidth(10.0f, 1.0f, true);
    EXPECT_NEAR(wMin, 4.5f, 1e-3f);
    EXPECT_GT(wMid, wMin);
    EXPECT_LT(wMid, wMax);
    EXPECT_NEAR(wMax, 16.5f, 1e-3f);

    // EMA 低通平滑
    const float sm = smoothPenPressure(0.2f, 1.0f, 0.35f);
    EXPECT_NEAR(sm, 0.48f, 1e-4f);

    // 线宽调节与钳制 [2, 24]
    EXPECT_FLOAT_EQ(clampAnnotatorStrokeWidth(0.5f), 2.0f);
    EXPECT_FLOAT_EQ(clampAnnotatorStrokeWidth(99.0f), 24.0f);
    EXPECT_FLOAT_EQ(stepAnnotatorStrokeWidthByWheel(4.0f, 120), 5.0f);
    EXPECT_FLOAT_EQ(stepAnnotatorStrokeWidthByWheel(4.0f, -120), 3.0f);
    EXPECT_FLOAT_EQ(stepAnnotatorStrokeWidthByWheel(14.0f, 120), 16.0f);
}

TEST(ScreenAnnotatorTest, ObjectEraserHitTestsAllPrimitivesAccurately) {
    // 1. 自由画笔曲线
    AnnotatorStroke pen{};
    pen.tool = AnnotatorTool::Pen;
    pen.strokeWidth = 4.0f;
    pen.points = {{0.0f, 0.0f, 0.5f}, {50.0f, 0.0f, 0.5f}, {100.0f, 50.0f, 0.5f}};
    EXPECT_TRUE(hitTestStrokePoint(pen, 25.0f, 3.0f, 10.0f));
    EXPECT_FALSE(hitTestStrokePoint(pen, 25.0f, 40.0f, 10.0f));
    // 高速划擦跨越线段应准确命中
    EXPECT_TRUE(hitTestStrokeSegment(pen, {25.0f, -30.0f, 0.5f}, {25.0f, 30.0f, 0.5f}, 8.0f));

    // 2. 直线与箭头
    const auto line = makeLineStroke(10.0f, 10.0f, 110.0f, 10.0f, AnnotatorTool::Line, 4.0f);
    EXPECT_TRUE(hitTestStrokePoint(line, 60.0f, 15.0f, 10.0f));
    EXPECT_FALSE(hitTestStrokePoint(line, 60.0f, 35.0f, 10.0f));

    const auto arrow = makeLineStroke(0.0f, 100.0f, 200.0f, 100.0f, AnnotatorTool::Arrow, 6.0f);
    const auto arrowGeo = computeArrowGeometry(arrow.points[0], arrow.points[1], arrow.strokeWidth);
    ASSERT_TRUE(arrowGeo.valid);
    EXPECT_TRUE(hitTestStrokePoint(arrow, arrowGeo.leftWing.x, arrowGeo.leftWing.y, 6.0f));
    EXPECT_FALSE(hitTestStrokePoint(arrow, 100.0f, 160.0f, 6.0f));

    // 3. 矩形四边命中，内部中空绝不误擦
    const auto rect = makeLineStroke(100.0f, 100.0f, 300.0f, 260.0f, AnnotatorTool::Rect, 4.0f);
    EXPECT_TRUE(hitTestStrokePoint(rect, 200.0f, 102.0f, 8.0f));   // 上边
    EXPECT_TRUE(hitTestStrokePoint(rect, 300.0f, 180.0f, 8.0f));   // 右边
    EXPECT_FALSE(hitTestStrokePoint(rect, 200.0f, 180.0f, 8.0f));  // 正中心留空不误擦

    // 4. 椭圆轮廓命中，中心空白绝不误擦
    const auto ellipse = makeLineStroke(100.0f, 100.0f, 300.0f, 220.0f, AnnotatorTool::Ellipse, 4.0f);
    EXPECT_TRUE(hitTestStrokePoint(ellipse, 200.0f, 100.0f, 8.0f));   // 顶部顶点
    EXPECT_TRUE(hitTestStrokePoint(ellipse, 300.0f, 160.0f, 8.0f));   // 右侧顶点
    EXPECT_FALSE(hitTestStrokePoint(ellipse, 200.0f, 160.0f, 8.0f));  // 椭圆中心不误擦
}

TEST(ScreenAnnotatorTest, UndoRedoHistorySupportsAddEraseClearAndDepthLimit) {
    AnnotatorHistoryDocument doc;
    EXPECT_FALSE(doc.canUndo());
    EXPECT_FALSE(doc.canRedo());
    EXPECT_FALSE(doc.undo());
    EXPECT_FALSE(doc.redo());
    EXPECT_FALSE(doc.clearAll());  // 空画布清屏幂等返回 false

    const uint64_t id1 = doc.addStroke(makeLineStroke(0, 0, 50, 0));
    const uint64_t id2 = doc.addStroke(makeLineStroke(0, 20, 50, 20));
    const uint64_t id3 = doc.addStroke(makeLineStroke(0, 40, 50, 40));
    EXPECT_EQ(doc.strokeCount(), 3u);
    EXPECT_TRUE(doc.canUndo());

    // 1. 对象级擦除中间图元，撤销后精准原位恢复到索引 1
    ASSERT_TRUE(doc.eraseStrokeById(id2));
    ASSERT_EQ(doc.strokeCount(), 2u);
    EXPECT_EQ(doc.strokes()[0].id, id1);
    EXPECT_EQ(doc.strokes()[1].id, id3);

    ASSERT_TRUE(doc.undo());
    ASSERT_EQ(doc.strokeCount(), 3u);
    EXPECT_EQ(doc.strokes()[1].id, id2);
    EXPECT_TRUE(doc.canRedo());

    // 重做擦除
    ASSERT_TRUE(doc.redo());
    EXPECT_EQ(doc.strokeCount(), 2u);

    // 2. 一键清屏后可 Ctrl+Z 完整恢复全部图元
    ASSERT_TRUE(doc.clearAll());
    EXPECT_TRUE(doc.empty());
    ASSERT_TRUE(doc.undo());
    EXPECT_EQ(doc.strokeCount(), 2u);

    // 3. 新绘制会截断 redo 栈
    EXPECT_TRUE(doc.canRedo());
    (void)doc.addStroke(makeLineStroke(10, 10, 80, 80));
    EXPECT_FALSE(doc.canRedo());

    // 4. 超过历史深度上限自动淘汰最旧条目，内存恒定有界
    for (size_t i = 0; i < kAnnotatorMaxHistoryDepth + 20; ++i) {
        (void)doc.addStroke(makeLineStroke(0, static_cast<float>(i), 10, static_cast<float>(i)));
    }
    EXPECT_EQ(doc.undoDepth(), kAnnotatorMaxHistoryDepth);
}

TEST(ScreenAnnotatorTest, ToggleStateMachineAndExitBehaviorPolicy) {
    // 1. Inactive -> Drawing
    const auto d1 = resolveAnnotatorToggleTransition(AnnotatorMode::Inactive, "clear", false);
    EXPECT_EQ(d1.nextMode, AnnotatorMode::Drawing);
    EXPECT_FALSE(d1.shouldClearDocument);
    EXPECT_FALSE(d1.shouldReleaseResources);

    // 2. Drawing + exitBehavior="clear" -> 立刻清空并释放资源退出
    const auto d2 = resolveAnnotatorToggleTransition(AnnotatorMode::Drawing, "clear", true);
    EXPECT_EQ(d2.nextMode, AnnotatorMode::Inactive);
    EXPECT_TRUE(d2.shouldClearDocument);
    EXPECT_TRUE(d2.shouldReleaseResources);

    // 3. Drawing + exitBehavior="keep" + 有笔迹 -> 转入穿透保留态
    const auto d3 = resolveAnnotatorToggleTransition(AnnotatorMode::Drawing, "keep", true);
    EXPECT_EQ(d3.nextMode, AnnotatorMode::Passthrough);
    EXPECT_FALSE(d3.shouldClearDocument);
    EXPECT_FALSE(d3.shouldReleaseResources);

    // 4. Drawing + exitBehavior="keep" + 无笔迹 -> 直接释放退出（不留空透明窗占用显存）
    const auto d4 = resolveAnnotatorToggleTransition(AnnotatorMode::Drawing, "keep", false);
    EXPECT_EQ(d4.nextMode, AnnotatorMode::Inactive);
    EXPECT_TRUE(d4.shouldReleaseResources);

    // 5. Passthrough -> 切回 Drawing 继续画图
    const auto d5 = resolveAnnotatorToggleTransition(AnnotatorMode::Passthrough, "keep", true);
    EXPECT_EQ(d5.nextMode, AnnotatorMode::Drawing);
    EXPECT_FALSE(d5.shouldClearDocument);
}

TEST(ScreenAnnotatorTest, FocusAssistAvoidanceCanvasBoundsComputation) {
    // 单 1080p 屏：严格缩减 1px 打破 Focus Assist 全屏独占判定
    const auto r1 = computeFocusAssistSafeCanvasRect(0, 0, 1920, 1080);
    EXPECT_EQ(r1, (AnnotatorIntRect{0, 0, 1919, 1079}));

    // 多显示器含负坐标左副屏：保留原始负原点且宽/高均 -1px
    const auto r2 = computeFocusAssistSafeCanvasRect(-2560, 0, 6400, 2160);
    EXPECT_EQ(r2, (AnnotatorIntRect{-2560, 0, 6399, 2159}));

    // 老显卡 FeatureLevel 10_0 最大纹理上限 (8192px) 安全钳制
    const auto r3 = computeFocusAssistSafeCanvasRect(0, 0, 11520, 2160, 8192);
    EXPECT_EQ(r3.width, 8192);
    EXPECT_EQ(r3.height, 2159);
}

TEST(ScreenAnnotatorTest, FloatingToolbarCrossDpiLayoutAndHitTesting) {
    for (float dpi : {1.0f, 1.5f, 2.0f}) {
        const auto layout = computeAnnotatorToolbarLayout(dpi);
        EXPECT_GT(layout.windowWidth, 0);
        EXPECT_GT(layout.windowHeight, 0);
        EXPECT_GE(layout.capsuleRect.left, 0.0f);
        EXPECT_LE(layout.capsuleRect.right, static_cast<float>(layout.windowWidth));
        EXPECT_LE(layout.capsuleRect.bottom, static_cast<float>(layout.windowHeight));

        // 验证全部 7 工具与 6 色点中心命中测试 100% 精确且严格自左向右无重叠
        float prevRight = layout.gripRect.right;
        for (size_t i = 0; i < layout.toolRects.size(); ++i) {
            const auto& r = layout.toolRects[i];
            EXPECT_GT(r.left, prevRight);
            prevRight = r.right;
            const auto expected = static_cast<ToolbarItemKind>(
                static_cast<int>(ToolbarItemKind::ToolPen) + static_cast<int>(i));
            EXPECT_EQ(hitTestAnnotatorToolbar(layout, r.centerX(), r.centerY()), expected);
        }
        for (size_t i = 0; i < layout.colorRects.size(); ++i) {
            const auto& r = layout.colorRects[i];
            EXPECT_GT(r.left, prevRight);
            prevRight = r.right;
            const auto expected = static_cast<ToolbarItemKind>(
                static_cast<int>(ToolbarItemKind::Color0) + static_cast<int>(i));
            EXPECT_EQ(hitTestAnnotatorToolbar(layout, r.centerX(), r.centerY()), expected);
        }

        EXPECT_EQ(hitTestAnnotatorToolbar(layout, layout.widthBadgeRect.centerX(), layout.widthBadgeRect.centerY()),
                  ToolbarItemKind::StrokeWidthBadge);
        EXPECT_EQ(hitTestAnnotatorToolbar(layout, layout.passthroughRect.centerX(), layout.passthroughRect.centerY()),
                  ToolbarItemKind::TogglePassthrough);
        EXPECT_EQ(hitTestAnnotatorToolbar(layout, layout.undoRect.centerX(), layout.undoRect.centerY()),
                  ToolbarItemKind::Undo);
        EXPECT_EQ(hitTestAnnotatorToolbar(layout, layout.redoRect.centerX(), layout.redoRect.centerY()),
                  ToolbarItemKind::Redo);
        EXPECT_EQ(hitTestAnnotatorToolbar(layout, layout.clearRect.centerX(), layout.clearRect.centerY()),
                  ToolbarItemKind::Clear);
        EXPECT_EQ(hitTestAnnotatorToolbar(layout, layout.closeRect.centerX(), layout.closeRect.centerY()),
                  ToolbarItemKind::Close);
        EXPECT_EQ(hitTestAnnotatorToolbar(layout, -5.0f, -5.0f), ToolbarItemKind::None);

        // 主屏顶部居中默认停靠合法
        const auto pos = computeDefaultToolbarPosition(0, 0, 1920, 1040, layout.windowWidth, layout.windowHeight, dpi);
        EXPECT_GE(pos.x, 0);
        EXPECT_GT(pos.y, 0);
        EXPECT_LE(pos.x + pos.width, 1920);
    }
}

TEST(ScreenAnnotatorTest, SettingsNormalizationJsonPatchAndBuiltinCommandSlot) {
    ScreenAnnotatorSettings raw{};
    raw.defaultTool = "eraser";  // 不允许默认启动就落在橡皮擦
    raw.defaultColor = "invalid";
    raw.defaultStrokeWidth = 100.0f;
    raw.highlighterOpacity = 0.01f;
    raw.exitBehavior = "weird";

    const auto norm = normalizeScreenAnnotatorSettings(raw);
    EXPECT_EQ(norm.defaultTool, "pen");
    EXPECT_EQ(norm.defaultColor, "#EF4444");
    EXPECT_FLOAT_EQ(norm.defaultStrokeWidth, kAnnotatorMaxStrokeWidth);
    EXPECT_FLOAT_EQ(norm.highlighterOpacity, kAnnotatorMinHighlighterOpacity);
    EXPECT_EQ(norm.exitBehavior, "clear");

    const nlohmann::json patch = {
        {"defaultTool", "arrow"},
        {"defaultColor", "#3b82f6"},
        {"defaultStrokeWidth", 8.0},
        {"exitBehavior", "keep"},
        {"enablePenPressure", false},
        {"showToolbar", false},
    };
    const auto patched = applyScreenAnnotatorSettingsPatch(norm, patch);
    EXPECT_EQ(patched.defaultTool, "arrow");
    EXPECT_EQ(patched.defaultColor, "#3B82F6");
    EXPECT_FLOAT_EQ(patched.defaultStrokeWidth, 8.0f);
    EXPECT_EQ(patched.exitBehavior, "keep");
    EXPECT_FALSE(patched.enablePenPressure);
    EXPECT_FALSE(patched.showToolbar);
    EXPECT_TRUE(patched.enabled);  // 未在补丁中的字段保持原值

    const nlohmann::json serialized = screenAnnotatorSettingsToJson(patched);
    EXPECT_EQ(serialized["defaultTool"].get<std::string>(), "arrow");
    EXPECT_EQ(serialized["defaultColor"].get<std::string>(), "#3B82F6");
    EXPECT_EQ(serialized["exitBehavior"].get<std::string>(), "keep");

    // 校验 BuiltinCommand::ToggleScreenAnnotator 槽位与合法边界
    EXPECT_EQ(static_cast<int>(tools3000::core::BuiltinCommand::ToggleScreenAnnotator), 57);
    EXPECT_TRUE(tools3000::core::isValidBuiltinCommandIndex(57));
    EXPECT_TRUE(tools3000::core::isValidBuiltinCommandIndex(static_cast<int>(tools3000::core::kMaxBuiltinCommand)));
    EXPECT_FALSE(tools3000::core::isValidBuiltinCommandIndex(static_cast<int>(tools3000::core::kMaxBuiltinCommand) + 1));
}

TEST(ScreenAnnotatorTest, OverlaySingletonStateJsonContractWithoutShowingWindows) {
    auto& overlay = ScreenAnnotatorOverlay::instance();
    EXPECT_FALSE(overlay.isActive());
    EXPECT_FALSE(overlay.isPassthrough());
    const nlohmann::json state = overlay.getStateJson();
    EXPECT_EQ(state["mode"].get<std::string>(), "inactive");
    EXPECT_FALSE(state["active"].get<bool>());
    EXPECT_FALSE(state["passthrough"].get<bool>());
    EXPECT_TRUE(state.contains("defaultTool"));
    EXPECT_TRUE(state.contains("defaultColor"));
    EXPECT_TRUE(state.contains("defaultStrokeWidth"));
    EXPECT_TRUE(state.contains("defaultFontSize"));
    EXPECT_TRUE(state.contains("currentFontSize"));
    EXPECT_TRUE(state.contains("editingText"));
    EXPECT_TRUE(state.contains("exitBehavior"));
    EXPECT_TRUE(state.contains("enablePenPressure"));
    EXPECT_TRUE(state.contains("showToolbar"));
}

TEST(ScreenAnnotatorTest, PassthroughExStyleToolbarHoleAndDoubleEscapePolicy) {
    constexpr uint64_t kBaseHwStyle = 0x00200088ULL;  // WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW

    // 1. 硬件合成管线切入穿透态必须同时置位 WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE
    const uint64_t hwPassthrough = computeCanvasExStyleForPassthrough(kBaseHwStyle, /*passthrough=*/true, /*usingHardwareCanvas=*/true);
    EXPECT_NE(hwPassthrough & kAnnotatorExLayeredBit, 0ULL);
    EXPECT_NE(hwPassthrough & kAnnotatorExTransparentBit, 0ULL);
    EXPECT_NE(hwPassthrough & kAnnotatorExNoActivateBit, 0ULL);

    // 2. 硬件合成管线切回绘画态必须同步清除 WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE
    const uint64_t hwDrawing = computeCanvasExStyleForPassthrough(hwPassthrough, /*passthrough=*/false, /*usingHardwareCanvas=*/true);
    EXPECT_EQ(hwDrawing & kAnnotatorExLayeredBit, 0ULL);
    EXPECT_EQ(hwDrawing & kAnnotatorExTransparentBit, 0ULL);
    EXPECT_EQ(hwDrawing & kAnnotatorExNoActivateBit, 0ULL);

    // 3. Layered DIB 回退管线在绘画态必须永久保留 WS_EX_LAYERED，仅清除穿透与无激活位
    const uint64_t fallbackPassthrough = computeCanvasExStyleForPassthrough(
        kAnnotatorExLayeredBit | 0x88ULL, /*passthrough=*/true, /*usingHardwareCanvas=*/false);
    const uint64_t fallbackDrawing = computeCanvasExStyleForPassthrough(
        fallbackPassthrough, /*passthrough=*/false, /*usingHardwareCanvas=*/false);
    EXPECT_NE(fallbackDrawing & kAnnotatorExLayeredBit, 0ULL);
    EXPECT_EQ(fallbackDrawing & kAnnotatorExTransparentBit, 0ULL);
    EXPECT_EQ(fallbackDrawing & kAnnotatorExNoActivateBit, 0ULL);

    // 4. 画布 WM_NCHITTEST 工具栏物理镂空判定（左闭右开）
    EXPECT_TRUE(shouldTreatCanvasPointAsToolbarHole(true, 1000, 20, 2200, 140, 1500, 80));
    EXPECT_TRUE(shouldTreatCanvasPointAsToolbarHole(true, 1000, 20, 2200, 140, 1000, 20));
    EXPECT_FALSE(shouldTreatCanvasPointAsToolbarHole(true, 1000, 20, 2200, 140, 2200, 80));
    EXPECT_FALSE(shouldTreatCanvasPointAsToolbarHole(true, 1000, 20, 2200, 140, 999, 80));
    EXPECT_FALSE(shouldTreatCanvasPointAsToolbarHole(false, 1000, 20, 2200, 140, 1500, 80));

    // 5. 穿透态快速双击 Esc 强制退出时间窗判定
    EXPECT_FALSE(shouldExitPassthroughOnDoubleEscape(0, 1000));
    EXPECT_TRUE(shouldExitPassthroughOnDoubleEscape(1000, 1250));
    EXPECT_TRUE(shouldExitPassthroughOnDoubleEscape(1000, 1000 + kAnnotatorDoubleEscapeWindowMs));
    EXPECT_FALSE(shouldExitPassthroughOnDoubleEscape(1000, 1000 + kAnnotatorDoubleEscapeWindowMs + 1));
    EXPECT_FALSE(shouldExitPassthroughOnDoubleEscape(2000, 1500));
}

TEST(ScreenAnnotatorTest, ToolbarMouseClickReentrancyAndCanvasOwnerLock) {
    // 真实 Win32 窗口级防回退测试：锁死 ReleaseCapture() 同步重入 WM_CAPTURECHANGED 吞掉按钮点击的致命缺陷
    auto& overlay = ScreenAnnotatorOverlay::instance();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    overlay.enterDrawing();
    ASSERT_TRUE(overlay.isActive());

    const HWND canvas = overlay.canvasHwndForTesting();
    const HWND toolbar = overlay.toolbarHwndForTesting();
    ASSERT_NE(canvas, nullptr);
    ASSERT_NE(toolbar, nullptr);
    EXPECT_EQ(GetWindow(toolbar, GW_OWNER), canvas);

    RECT trc{};
    ASSERT_TRUE(GetWindowRect(toolbar, &trc));
    const float baseToolbarW = static_cast<float>(computeAnnotatorToolbarLayout(1.0f).windowWidth);
    const float approxScale = static_cast<float>(trc.right - trc.left) / baseToolbarW;
    const auto layout = computeAnnotatorToolbarLayout(approxScale);
    auto clickToolbarRect = [&](const AnnotatorRectF& r) {
        const LPARAM lp = MAKELPARAM(static_cast<int>(std::lround(r.centerX())),
                                     static_cast<int>(std::lround(r.centerY())));
        SendMessageW(toolbar, WM_LBUTTONDOWN, MK_LBUTTON, lp);
        SendMessageW(toolbar, WM_LBUTTONUP, 0, lp);
    };

    // 1. 模拟点击工具栏「矩形」与「电光蓝」按钮，断言真实生效（绝不被 WM_CAPTURECHANGED 吞噬）
    clickToolbarRect(layout.toolRects[static_cast<size_t>(AnnotatorTool::Rect)]);
    clickToolbarRect(layout.colorRects[1]);  // #3B82F6 电光蓝
    {
        const auto st = overlay.getStateJson();
        EXPECT_EQ(st["currentTool"].get<std::string>(), "rect");
        EXPECT_EQ(st["currentColor"].get<std::string>(), "#3B82F6");
    }

    // 2. 模拟点击工具栏「穿透」按钮，断言进入穿透态且同时置位 WS_EX_LAYERED | WS_EX_TRANSPARENT
    clickToolbarRect(layout.passthroughRect);
    EXPECT_TRUE(overlay.isPassthrough());
    const LONG_PTR exPass = GetWindowLongPtrW(canvas, GWL_EXSTYLE);
    EXPECT_NE(exPass & WS_EX_LAYERED, 0);
    EXPECT_NE(exPass & WS_EX_TRANSPARENT, 0);

    // 3. 穿透态下再点击工具栏「文本备注」按钮，断言自动切回绘画态并支持点击落点输入 + Esc 仅退出编辑不关画布
    clickToolbarRect(layout.toolRects[static_cast<size_t>(AnnotatorTool::Text)]);
    EXPECT_FALSE(overlay.isPassthrough());
    EXPECT_EQ(overlay.getStateJson()["currentTool"].get<std::string>(), "text");
    const LPARAM textPt = MAKELPARAM(220, 220);
    SendMessageW(canvas, WM_LBUTTONDOWN, MK_LBUTTON, textPt);
    SendMessageW(canvas, WM_LBUTTONUP, 0, textPt);
    EXPECT_TRUE(overlay.getStateJson()["editingText"].get<bool>());
    SendMessageW(canvas, WM_CHAR, static_cast<WPARAM>(L'A'), 0);
    SendMessageW(canvas, WM_CHAR, static_cast<WPARAM>(L'B'), 0);
    // 编辑态按 Esc 仅提交当前文本并退出编辑态，画布保持激活
    SendMessageW(canvas, WM_KEYDOWN, VK_ESCAPE, 0);
    EXPECT_TRUE(overlay.isActive());
    EXPECT_FALSE(overlay.getStateJson()["editingText"].get<bool>());
    EXPECT_EQ(overlay.strokeCount(), 1u);

    // 4. 点击工具栏最右侧「× 关闭」按钮，断言干净退出释放
    clickToolbarRect(layout.closeRect);
    EXPECT_FALSE(overlay.isActive());
    overlay.shutdown();
}

TEST(ScreenAnnotatorTest, TextNoteEditorOperationsImeCompositionAndHighContrastOutline) {
    using namespace tools3000::ui::annotator_text;

    std::wstring buf;
    size_t caret = 0;
    size_t anchor = 0;

    // 1. 插入、CRLF 规范化、多行光标跳转与 Shift 划词替换
    EXPECT_TRUE(insertText(buf, caret, anchor, L"Hello\r\n世界"));
    EXPECT_EQ(buf, L"Hello\n世界");
    EXPECT_EQ(caret, 8u);
    EXPECT_EQ(anchor, 8u);

    // 上移一行保持列号 -> 第 1 行第 2 列 ("He|llo")
    moveCaretVertical(buf, caret, anchor, -1, false);
    EXPECT_EQ(caret, 2u);
    moveCaretLineBoundary(buf, caret, anchor, true, true);
    EXPECT_EQ(selectedText(buf, caret, anchor), L"llo");
    EXPECT_TRUE(insertText(buf, caret, anchor, L"y"));
    EXPECT_EQ(buf, L"Hey\n世界");

    // 2. 退格、Delete 与 Ctrl+A 全选
    EXPECT_TRUE(deleteForward(buf, caret, anchor, false));  // 删掉 '\n'
    EXPECT_EQ(buf, L"Hey世界");
    selectAll(buf, caret, anchor);
    EXPECT_EQ(selectedText(buf, caret, anchor), L"Hey世界");

    // 3. IME 未上屏组合串快照（有选区时临时覆盖选区显示）
    const auto compSnap = buildCompositionDisplay(buf, caret, anchor, L"beizhu");
    EXPECT_EQ(compSnap.displayText, L"beizhu");
    EXPECT_EQ(compSnap.compStart, 0u);
    EXPECT_EQ(compSnap.compLength, 6u);
    EXPECT_EQ(compSnap.caretPos, 6u);

    EXPECT_TRUE(backspace(buf, caret, anchor, false));
    EXPECT_TRUE(buf.empty());
    EXPECT_TRUE(isWhitespaceOnly(L"  \t\n "));
    EXPECT_FALSE(isWhitespaceOnly(L"  备注 "));

    // 4. 高反差矢量描边色智能计算：亮色/演示色配曜石黑，极暗色自动反纯白
    const auto onWhite = resolveHighContrastOutlineColor(AnnotatorColorF{1.0f, 1.0f, 1.0f, 1.0f});
    EXPECT_LT(onWhite.r, 0.15f);
    EXPECT_LT(onWhite.b, 0.25f);
    const auto onRed = resolveHighContrastOutlineColor(resolveAnnotatorColor("#EF4444", 1.0f));
    EXPECT_LT(onRed.r, 0.15f);
    const auto onNearBlack = resolveHighContrastOutlineColor(AnnotatorColorF{0.02f, 0.02f, 0.03f, 1.0f});
    EXPECT_FLOAT_EQ(onNearBlack.r, 1.0f);
    EXPECT_FLOAT_EQ(onNearBlack.g, 1.0f);
    EXPECT_FLOAT_EQ(onNearBlack.b, 1.0f);
}

TEST(ScreenAnnotatorTest, TextStrokeHitTestUpdateUndoRedoAndDefaultToolSettings) {
    // 1. 文本备注默认起手工具与独立字号配置契约
    ScreenAnnotatorSettings raw{};
    raw.defaultTool = "text";
    raw.defaultFontSize = 120.0f;
    const auto norm = normalizeScreenAnnotatorSettings(raw);
    EXPECT_EQ(norm.defaultTool, "text");
    EXPECT_FLOAT_EQ(norm.defaultFontSize, kAnnotatorMaxFontSize);

    const auto patched = applyScreenAnnotatorSettingsPatch(norm, nlohmann::json{
        {"defaultTool", "text"},
        {"defaultFontSize", 34.0},
    });
    EXPECT_EQ(patched.defaultTool, "text");
    EXPECT_FLOAT_EQ(patched.defaultFontSize, 34.0f);
    EXPECT_FLOAT_EQ(screenAnnotatorSettingsToJson(patched)["defaultFontSize"].get<float>(), 34.0f);

    // 独立字号滚轮与预设循环
    EXPECT_FLOAT_EQ(clampAnnotatorFontSize(6.0f), kAnnotatorMinFontSize);
    EXPECT_FLOAT_EQ(stepAnnotatorFontSizeByWheel(26.0f, 120), 28.0f);
    EXPECT_FLOAT_EQ(stepAnnotatorFontSizeByWheel(26.0f, -120), 24.0f);
    EXPECT_FLOAT_EQ(cycleAnnotatorFontSizePreset(24.0f), 32.0f);
    EXPECT_FLOAT_EQ(cycleAnnotatorFontSizePreset(56.0f), 18.0f);

    // 2. 文本图元包围盒命中 + findTopmostHitTextStroke 忽略重叠线条 + UpdateStroke 可逆撤销重做
    AnnotatorHistoryDocument doc;
    AnnotatorStroke txt{};
    txt.tool = AnnotatorTool::Text;
    txt.color = resolveAnnotatorColor("#FFFFFF", 1.0f);
    txt.fontSize = 26.0f;
    txt.text = "重点标注";
    txt.points = {AnnotatorPoint{100.0f, 100.0f, 0.5f}, AnnotatorPoint{260.0f, 140.0f, 0.5f}};
    const uint64_t tid = doc.addStroke(txt);
    (void)doc.addStroke(makeLineStroke(90.0f, 120.0f, 270.0f, 120.0f, AnnotatorTool::Line, 4.0f));

    // 对象级橡皮擦与文本命中测试均精准命中文本内部区域
    EXPECT_TRUE(hitTestStrokePoint(txt, 180.0f, 120.0f, 6.0f));
    EXPECT_FALSE(hitTestStrokePoint(txt, 400.0f, 400.0f, 6.0f));
    EXPECT_EQ(doc.findTopmostHitTextStroke(180.0f, 120.0f, 4.0f), tid);

    // 模拟双击重编辑文本内容与拖拽平移 -> Undo/Redo 100% 精确往返
    AnnotatorStroke edited = txt;
    edited.text = "已修改备注";
    edited.fontSize = 36.0f;
    edited.points = {AnnotatorPoint{140.0f, 150.0f, 0.5f}, AnnotatorPoint{320.0f, 200.0f, 0.5f}};
    ASSERT_TRUE(doc.updateStrokeById(tid, edited));
    ASSERT_TRUE(doc.findStrokeById(tid).has_value());
    EXPECT_EQ(doc.findStrokeById(tid)->text, "已修改备注");
    EXPECT_FLOAT_EQ(doc.findStrokeById(tid)->fontSize, 36.0f);

    ASSERT_TRUE(doc.undo());
    EXPECT_EQ(doc.findStrokeById(tid)->text, "重点标注");
    EXPECT_FLOAT_EQ(doc.findStrokeById(tid)->fontSize, 26.0f);

    ASSERT_TRUE(doc.redo());
    EXPECT_EQ(doc.findStrokeById(tid)->text, "已修改备注");
    EXPECT_FLOAT_EQ(doc.findStrokeById(tid)->fontSize, 36.0f);
}
