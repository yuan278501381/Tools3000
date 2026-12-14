// ─────────────────────────────────────────────────────────────────────────────
// test_gesture_suite.cpp — 鼠标手势与热角领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <shellapi.h>

#include "gesture/GestureRecognizer.h"
#include "gesture/GestureAction.h"
#include "gesture/ShellCommandBuilder.h"
#include "gesture/GestureProfile.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/MonitorBrightnessController.h"
#include "gesture/HotCornerEngine.h"
#include "gesture/ScopeRule.h"
#include "gesture/RadialMenuStyle.h"
#include "gesture/MouseHook.h"
#include "gesture/GestureEngine.h"
#include "gesture/GestureTrailOverlay.h"
#include "tray/TrayIcon.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/lua/LuaEngine.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/SpscRingBuffer.h"
#include "core/utils/VirtualDesktopController.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <initializer_list>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

using namespace tools3000::gesture;

#include "test_gesture.inc"

// ─────────────────────────────────────────────────────────────────────────────
// 全屏屏幕直接绘制手势录制 (WGestures 2 风格) 防回退单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(GestureScreenRecordTest, BuildScreenRecordResultMatchesProfileContract) {
    using tools3000::core::UiI18n;
    struct LangGuard {
        ~LangGuard() { UiI18n::setLanguageOverrideForTest(""); }
    } langGuard;

    UiI18n::setLanguageOverrideForTest("zh-CN");

    {
        const auto res = GestureEngine::buildScreenRecordResult(
            ScreenEdgeZone::Top, 0, MouseEventType::Move, "WheelUp");
        EXPECT_EQ(res.code, "TopEdge+WheelUp");
        EXPECT_EQ(res.bareCode, "WheelUp");
        EXPECT_EQ(res.edge, "top");
        EXPECT_EQ(res.triggerButton, "right");
        EXPECT_FALSE(res.hasCtrl);
        EXPECT_FALSE(res.hasAlt);
        EXPECT_FALSE(res.hasShift);
        EXPECT_TRUE(res.isWheel);
        EXPECT_FALSE(res.isClick);
        EXPECT_EQ(res.label, "上边缘 · 滚轮上");
    }
    {
        const auto res = GestureEngine::buildScreenRecordResult(
            ScreenEdgeZone::Top, MOUSE_MOD_CTRL, MouseEventType::MiddleDown, "Click");
        EXPECT_EQ(res.code, "TopEdge+Ctrl+Middle+Click");
        EXPECT_EQ(res.bareCode, "Click");
        EXPECT_EQ(res.edge, "top");
        EXPECT_EQ(res.triggerButton, "middle");
        EXPECT_TRUE(res.hasCtrl);
        EXPECT_FALSE(res.hasAlt);
        EXPECT_FALSE(res.hasShift);
        EXPECT_FALSE(res.isWheel);
        EXPECT_TRUE(res.isClick);
        EXPECT_EQ(res.label, "上边缘 · Ctrl · 中键 · 单击");
    }
    {
        const auto res = GestureEngine::buildScreenRecordResult(
            ScreenEdgeZone::None, MOUSE_MOD_CTRL | MOUSE_MOD_SHIFT, MouseEventType::LeftDown, "D-R");
        EXPECT_EQ(res.code, "Ctrl+Shift+Left+D-R");
        EXPECT_EQ(res.bareCode, "D-R");
        EXPECT_EQ(res.edge, "none");
        EXPECT_EQ(res.triggerButton, "left");
        EXPECT_TRUE(res.hasCtrl);
        EXPECT_FALSE(res.hasAlt);
        EXPECT_TRUE(res.hasShift);
        EXPECT_FALSE(res.isWheel);
        EXPECT_FALSE(res.isClick);
        EXPECT_EQ(res.label, "Ctrl+Shift · 左键 · ↓ →");
    }
    {
        const auto res = GestureEngine::buildScreenRecordResult(
            ScreenEdgeZone::None, 0, MouseEventType::RightDown, "WheelDown");
        EXPECT_EQ(res.code, "WheelDown");
        EXPECT_EQ(res.triggerButton, "right");
        EXPECT_TRUE(res.isWheel);
        EXPECT_EQ(res.label, "右键 · 滚轮下");
    }

    // 英文界面下 label 无汉字污染
    UiI18n::setLanguageOverrideForTest("en-US");
    {
        const auto res = GestureEngine::buildScreenRecordResult(
            ScreenEdgeZone::Top, 0, MouseEventType::Move, "WheelUp");
        EXPECT_EQ(res.code, "TopEdge+WheelUp");
        EXPECT_EQ(res.label, "Top Edge · Wheel Up");
    }
}

TEST(GestureScreenRecordTest, CapturesStrokesModifiersAndDiagonalsWithoutExecutingActions) {
    using namespace tools3000::core;

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_ScreenRecord_StrokesTest", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, nullptr, nullptr);
    ASSERT_NE(msgHwnd, nullptr);
    auto& dispatcher = MainThreadDispatcher::instance();
    dispatcher.initialize(msgHwnd);

    auto& engine = GestureEngine::instance();
    const auto prevDefault = engine.getProfile("default");
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevRecording = engine.isRecordingMode();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const int prevMinSeg = engine.minSegmentDistance();

    std::atomic<int> actionHits{0};
    auto& cmdDisp = BuiltinCommandDispatcher::instance();
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&actionHits]() {
        actionHits.fetch_add(1, std::memory_order_relaxed);
    });
    cmdDisp.registerHandler(BuiltinCommand::VolumeDown, [&actionHits]() {
        actionHits.fetch_add(1, std::memory_order_relaxed);
    });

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
    addCmd("D-R", BuiltinCommand::VolumeUp, "Bound D-R");
    addCmd("Ctrl+R", BuiltinCommand::VolumeDown, "Bound Ctrl+R");

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setEnabled(true, false);
    engine.setPaused(true);        // 刻意处于暂停态 + 画板放行态，验证屏幕录制仍可正常接管捕获
    engine.setRecordingMode(true);
    engine.setAutoBypassFullscreen(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setMinSegmentDistance(24);
    engine.setTriggerButton("right");
    engine.scopeRules().clearRules();
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    auto feedStroke = [&](MouseEventType downType,
                          const std::vector<POINT>& pts,
                          uint8_t mods = 0,
                          ScreenEdgeZone edge = ScreenEdgeZone::None) {
        ASSERT_GE(pts.size(), 2u);
        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = downType;
        down.position = pts.front();
        down.modifiers = mods;
        down.edgeZone = edge;
        down.isTopEdge = (edge == ScreenEdgeZone::Top);
        down.foregroundWindow = msgHwnd;
        down.timestamp = t0;
        down.downWasSuppressed = (downType != MouseEventType::LeftDown);
        EXPECT_TRUE(engine.handleMouseEventForTesting(down));

        for (size_t i = 1; i < pts.size(); ++i) {
            MouseEvent mv = down;
            mv.type = MouseEventType::Move;
            mv.position = pts[i];
            mv.timestamp = t0 + std::chrono::milliseconds(static_cast<int>(i) * 6);
            EXPECT_FALSE(engine.handleMouseEventForTesting(mv));
        }

        MouseEvent up = down;
        up.type = triggerUpFor(downType);
        up.position = pts.back();
        up.timestamp = t0 + std::chrono::milliseconds(static_cast<int>(pts.size()) * 6 + 10);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
    };

    ScreenRecordOptions opts;
    opts.timeoutMs = 0;
    opts.watchEscapeKey = false;

    // 1. 暂停态 + 放行态下录制已绑定规则 "D-R"：精准捕获，绝不执行动作，结束后自动恢复暂停态
    {
        std::optional<ScreenRecordResult> captured;
        int cancelCount = 0;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; },
            [&](const std::string&) { ++cancelCount; },
            opts));
        EXPECT_TRUE(engine.isScreenRecording());
        EXPECT_FALSE(tools3000::gesture::MouseHook::instance().isPaused());

        std::vector<POINT> pts;
        for (int y = 200; y <= 320; y += 10) pts.push_back({300, y});
        for (int x = 310; x <= 420; x += 10) pts.push_back({x, 320});
        feedStroke(MouseEventType::RightDown, pts);

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "D-R");
        EXPECT_EQ(captured->bareCode, "D-R");
        EXPECT_EQ(captured->edge, "none");
        EXPECT_EQ(captured->triggerButton, "right");
        EXPECT_FALSE(captured->hasCtrl);
        EXPECT_FALSE(captured->isWheel);
        EXPECT_FALSE(captured->isClick);
        EXPECT_EQ(cancelCount, 0);
        EXPECT_EQ(actionHits.load(), 0);
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_TRUE(tools3000::gesture::MouseHook::instance().isPaused());
    }

    // 2. 修饰键组合：Ctrl + 右键向右 -> "Ctrl+R"（不执行已绑定的 VolumeDown）
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));
        std::vector<POINT> pts;
        for (int x = 200; x <= 340; x += 10) pts.push_back({x, 200});
        feedStroke(MouseEventType::RightDown, pts, MOUSE_MOD_CTRL);

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "Ctrl+R");
        EXPECT_EQ(captured->bareCode, "R");
        EXPECT_TRUE(captured->hasCtrl);
        EXPECT_FALSE(captured->hasAlt);
        EXPECT_FALSE(captured->hasShift);
        EXPECT_EQ(captured->triggerButton, "right");
        EXPECT_EQ(actionHits.load(), 0);
    }

    // 3. 斜向笔画（即便 Profile 无任何斜向绑定，屏幕录制均衡 8 方向依然精准识别 "DR"）
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));
        std::vector<POINT> pts;
        for (int i = 0; i <= 14; ++i) pts.push_back({200 + i * 10, 200 + i * 10});
        feedStroke(MouseEventType::RightDown, pts);

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "DR");
        EXPECT_EQ(captured->bareCode, "DR");
    }

    // 4. 侧键 X1 + 左划，以及 Ctrl + 左键向右
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));
        std::vector<POINT> pts;
        for (int x = 340; x >= 200; x -= 10) pts.push_back({x, 220});
        feedStroke(MouseEventType::X1Down, pts);

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "X1+L");
        EXPECT_EQ(captured->bareCode, "L");
        EXPECT_EQ(captured->triggerButton, "x1");
    }
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));
        std::vector<POINT> pts;
        for (int x = 200; x <= 340; x += 10) pts.push_back({x, 220});
        feedStroke(MouseEventType::LeftDown, pts, MOUSE_MOD_CTRL);

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "Ctrl+Left+R");
        EXPECT_EQ(captured->bareCode, "R");
        EXPECT_EQ(captured->triggerButton, "left");
        EXPECT_TRUE(captured->hasCtrl);
    }

    // 清理恢复
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeDown);
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setRecordingMode(prevRecording);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(prevRules);
    if (prevDefault.has_value()) engine.setProfile("default", *prevDefault);
    engine.syncTriggerMask();
    dispatcher.shutdown();
    DestroyWindow(msgHwnd);
}

TEST(GestureScreenRecordTest, CapturesEdgeWheelEdgeClickAndButtonWheelWithReleaseSuppression) {
    using namespace tools3000::core;

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3K_ScreenRecord_EdgeWheelTest", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, nullptr, nullptr);
    ASSERT_NE(msgHwnd, nullptr);
    auto& dispatcher = MainThreadDispatcher::instance();
    dispatcher.initialize(msgHwnd);

    auto& engine = GestureEngine::instance();
    const auto prevDefault = engine.getProfile("default");
    const auto prevRules = engine.scopeRules().getRules();
    const std::string prevTrigger = engine.triggerButton();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevRecording = engine.isRecordingMode();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const bool prevBypass = engine.autoBypassFullscreen();
    const int prevMinSeg = engine.minSegmentDistance();

    std::atomic<int> actionHits{0};
    auto& cmdDisp = BuiltinCommandDispatcher::instance();
    cmdDisp.registerHandler(BuiltinCommand::VolumeUp, [&actionHits]() {
        actionHits.fetch_add(1, std::memory_order_relaxed);
    });
    cmdDisp.registerHandler(BuiltinCommand::VolumeMute, [&actionHits]() {
        actionHits.fetch_add(1, std::memory_order_relaxed);
    });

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
    addCmd("TopEdge+WheelUp", BuiltinCommand::VolumeUp, "Top Wheel Up");
    addCmd("WheelUp", BuiltinCommand::VolumeUp, "Right Wheel Up");
    addCmd("TopEdge+Middle+Click", BuiltinCommand::VolumeMute, "Top Middle Click");
    prof.setTriggerState("edge_top_wheel", TriggerModeState::Enabled);
    prof.setTriggerState("edge_top_middle_click", TriggerModeState::Enabled);

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setEnabled(true, false);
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
    engine.setProfile("default", prof);
    engine.syncTriggerMask();

    ScreenRecordOptions opts;
    opts.timeoutMs = 0;
    opts.watchEscapeKey = false;

    // 1. 屏幕顶边独立滚轮上 -> TopEdge+WheelUp，绝不执行动作
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));

        MouseEvent wheel{};
        wheel.type = MouseEventType::WheelUp;
        wheel.position = {500, 0};
        wheel.edgeZone = ScreenEdgeZone::Top;
        wheel.isTopEdge = true;
        wheel.foregroundWindow = msgHwnd;
        wheel.timestamp = std::chrono::steady_clock::now();
        EXPECT_TRUE(engine.handleMouseEventForTesting(wheel));
        dispatcher.drain();

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "TopEdge+WheelUp");
        EXPECT_EQ(captured->bareCode, "WheelUp");
        EXPECT_EQ(captured->edge, "top");
        EXPECT_EQ(captured->triggerButton, "right");
        EXPECT_TRUE(captured->isWheel);
        EXPECT_FALSE(captured->isClick);
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_EQ(actionHits.load(), 0);
    }

    // 2. 屏幕左边缘独立滚轮下 -> LeftEdge+WheelDown
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));

        MouseEvent wheel{};
        wheel.type = MouseEventType::WheelDown;
        wheel.position = {0, 400};
        wheel.edgeZone = ScreenEdgeZone::Left;
        wheel.foregroundWindow = msgHwnd;
        wheel.timestamp = std::chrono::steady_clock::now();
        EXPECT_TRUE(engine.handleMouseEventForTesting(wheel));

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "LeftEdge+WheelDown");
        EXPECT_EQ(captured->bareCode, "WheelDown");
        EXPECT_EQ(captured->edge, "left");
        EXPECT_TRUE(captured->isWheel);
    }

    // 3. 屏幕顶边中键单击 -> TopEdge+Middle+Click，绝不执行动作
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));

        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::MiddleDown;
        down.position = {500, 0};
        down.edgeZone = ScreenEdgeZone::Top;
        down.isTopEdge = true;
        down.foregroundWindow = msgHwnd;
        down.timestamp = t0;
        down.downWasSuppressed = true;
        EXPECT_TRUE(engine.handleMouseEventForTesting(down));

        MouseEvent mv = down;
        mv.type = MouseEventType::Move;
        mv.position = {502, 2};
        mv.timestamp = t0 + std::chrono::milliseconds(15);
        EXPECT_FALSE(engine.handleMouseEventForTesting(mv));

        MouseEvent up = down;
        up.type = MouseEventType::MiddleUp;
        up.position = {502, 2};
        up.timestamp = t0 + std::chrono::milliseconds(30);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "TopEdge+Middle+Click");
        EXPECT_EQ(captured->bareCode, "Click");
        EXPECT_EQ(captured->edge, "top");
        EXPECT_EQ(captured->triggerButton, "middle");
        EXPECT_FALSE(captured->isWheel);
        EXPECT_TRUE(captured->isClick);
        EXPECT_EQ(actionHits.load(), 0);
    }

    // 4. 按住右键 + 滚轮上 -> 立即捕获 WheelUp，且吞掉后续 RightUp 绝不弹右键菜单、不执行动作
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));

        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::RightDown;
        down.position = {400, 400};
        down.foregroundWindow = msgHwnd;
        down.timestamp = t0;
        down.downWasSuppressed = true;
        EXPECT_TRUE(engine.handleMouseEventForTesting(down));

        MouseEvent wheel = down;
        wheel.type = MouseEventType::WheelUp;
        wheel.timestamp = t0 + std::chrono::milliseconds(20);
        EXPECT_TRUE(engine.handleMouseEventForTesting(wheel));
        dispatcher.drain();

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "WheelUp");
        EXPECT_EQ(captured->bareCode, "WheelUp");
        EXPECT_EQ(captured->edge, "none");
        EXPECT_EQ(captured->triggerButton, "right");
        EXPECT_TRUE(captured->isWheel);
        EXPECT_FALSE(engine.isScreenRecording());

        // 松开右键必须被拦截吞掉，且状态机恢复 Idle，不重复触发捕获，不执行真实动作
        MouseEvent up = down;
        up.type = MouseEventType::RightUp;
        up.timestamp = t0 + std::chrono::milliseconds(60);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        dispatcher.drain();
        EXPECT_EQ(engine.state(), GestureState::Idle);
        EXPECT_EQ(actionHits.load(), 0);
    }

    // 5. 按住中键 + 滚轮下 -> Middle+WheelDown
    {
        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, opts));

        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent down{};
        down.type = MouseEventType::MiddleDown;
        down.position = {400, 400};
        down.foregroundWindow = msgHwnd;
        down.timestamp = t0;
        down.downWasSuppressed = true;
        EXPECT_TRUE(engine.handleMouseEventForTesting(down));

        MouseEvent wheel = down;
        wheel.type = MouseEventType::WheelDown;
        wheel.timestamp = t0 + std::chrono::milliseconds(20);
        EXPECT_TRUE(engine.handleMouseEventForTesting(wheel));

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "Middle+WheelDown");
        EXPECT_EQ(captured->triggerButton, "middle");
        EXPECT_TRUE(captured->isWheel);

        MouseEvent up = down;
        up.type = MouseEventType::MiddleUp;
        up.timestamp = t0 + std::chrono::milliseconds(50);
        EXPECT_TRUE(engine.handleMouseEventForTesting(up));
        EXPECT_EQ(engine.state(), GestureState::Idle);
    }

    // 清理恢复
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeUp);
    cmdDisp.unregisterHandler(BuiltinCommand::VolumeMute);
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setAutoBypassFullscreen(prevBypass);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setRecordingMode(prevRecording);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.setTriggerButton(prevTrigger);
    engine.scopeRules().clearRules();
    engine.scopeRules().addRules(prevRules);
    if (prevDefault.has_value()) engine.setProfile("default", *prevDefault);
    engine.syncTriggerMask();
    dispatcher.shutdown();
    DestroyWindow(msgHwnd);
}

TEST(GestureScreenRecordTest, IgnoresPlainLeftClickShortJittersAndRespectsCancelAndAllowedMask) {
    auto& engine = GestureEngine::instance();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevRecording = engine.isRecordingMode();
    const bool prevTrail = engine.trailVisible();
    const bool prevHint = engine.showActionHint();
    const int prevMinSeg = engine.minSegmentDistance();

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setTrailVisible(false);
    engine.setShowActionHint(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);
    engine.setMinSegmentDistance(24);

    ScreenRecordOptions opts;
    opts.timeoutMs = 0;
    opts.watchEscapeKey = false;

    // 1. 普通左键（无修饰、非边缘）单击/拖动绝不误捕获，且不退出录制态
    {
        int capturedCount = 0;
        int cancelCount = 0;
        std::string lastCancelReason;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult&) { ++capturedCount; },
            [&](const std::string& reason) {
                ++cancelCount;
                lastCancelReason = reason;
            },
            opts));

        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent lDown{};
        lDown.type = MouseEventType::LeftDown;
        lDown.position = {300, 300};
        lDown.timestamp = t0;
        lDown.downWasSuppressed = false;
        EXPECT_FALSE(engine.handleMouseEventForTesting(lDown));

        MouseEvent lMove = lDown;
        lMove.type = MouseEventType::Move;
        lMove.position = {450, 300};
        lMove.timestamp = t0 + std::chrono::milliseconds(15);
        EXPECT_FALSE(engine.handleMouseEventForTesting(lMove));

        MouseEvent lUp = lDown;
        lUp.type = MouseEventType::LeftUp;
        lUp.position = {450, 300};
        lUp.timestamp = t0 + std::chrono::milliseconds(30);
        EXPECT_FALSE(engine.handleMouseEventForTesting(lUp));

        EXPECT_EQ(capturedCount, 0);
        EXPECT_EQ(cancelCount, 0);
        EXPECT_TRUE(engine.isScreenRecording());

        // 2. 非边缘右键轻微手抖（5px < 24px 阈值）不误捕获，继续等待下一笔
        MouseEvent rDown{};
        rDown.type = MouseEventType::RightDown;
        rDown.position = {300, 300};
        rDown.timestamp = t0 + std::chrono::milliseconds(50);
        rDown.downWasSuppressed = true;
        EXPECT_TRUE(engine.handleMouseEventForTesting(rDown));

        MouseEvent rUp = rDown;
        rUp.type = MouseEventType::RightUp;
        rUp.position = {305, 302};
        rUp.timestamp = t0 + std::chrono::milliseconds(70);
        EXPECT_TRUE(engine.handleMouseEventForTesting(rUp));
        EXPECT_EQ(capturedCount, 0);
        EXPECT_TRUE(engine.isScreenRecording());

        // 3. 取消录制触发 onCancelled("escape")，且不再捕获后续手势
        EXPECT_TRUE(engine.cancelScreenRecord("escape"));
        EXPECT_FALSE(engine.isScreenRecording());
        EXPECT_EQ(cancelCount, 1);
        EXPECT_EQ(lastCancelReason, "escape");
        EXPECT_FALSE(engine.cancelScreenRecord("cancelled")); // 幂等
        EXPECT_EQ(cancelCount, 1);

        // 取消后划手势绝不触发旧回调
        MouseEvent afterDown = rDown;
        afterDown.timestamp = t0 + std::chrono::milliseconds(100);
        engine.handleMouseEventForTesting(afterDown);
        for (int x = 310; x <= 440; x += 10) {
            MouseEvent mv = afterDown;
            mv.type = MouseEventType::Move;
            mv.position = {x, 300};
            engine.handleMouseEventForTesting(mv);
        }
        MouseEvent afterUp = afterDown;
        afterUp.type = MouseEventType::RightUp;
        afterUp.position = {440, 300};
        engine.handleMouseEventForTesting(afterUp);
        EXPECT_EQ(capturedCount, 0);
    }

    // 4. allowedTriggerMask 仅允许中键时，右键被拒，中键精准捕获
    {
        ScreenRecordOptions middleOnly = opts;
        middleOnly.allowedTriggerMask = GestureTriggerMask::Middle;
        middleOnly.allowButtonWheel = false;

        std::optional<ScreenRecordResult> captured;
        ASSERT_TRUE(engine.startScreenRecord(
            [&](const ScreenRecordResult& r) { captured = r; }, nullptr, middleOnly));

        MouseEvent rDown{};
        rDown.type = MouseEventType::RightDown;
        rDown.position = {300, 300};
        rDown.timestamp = std::chrono::steady_clock::now();
        EXPECT_FALSE(engine.handleMouseEventForTesting(rDown));
        EXPECT_TRUE(engine.isScreenRecording());

        const auto t0 = std::chrono::steady_clock::now();
        MouseEvent mDown{};
        mDown.type = MouseEventType::MiddleDown;
        mDown.position = {300, 300};
        mDown.timestamp = t0;
        mDown.downWasSuppressed = true;
        EXPECT_TRUE(engine.handleMouseEventForTesting(mDown));
        for (int x = 310; x <= 430; x += 10) {
            MouseEvent mv = mDown;
            mv.type = MouseEventType::Move;
            mv.position = {x, 300};
            mv.timestamp = t0 + std::chrono::milliseconds(10);
            engine.handleMouseEventForTesting(mv);
        }
        MouseEvent mUp = mDown;
        mUp.type = MouseEventType::MiddleUp;
        mUp.position = {430, 300};
        mUp.timestamp = t0 + std::chrono::milliseconds(40);
        EXPECT_TRUE(engine.handleMouseEventForTesting(mUp));

        ASSERT_TRUE(captured.has_value());
        EXPECT_EQ(captured->code, "Middle+R");
        EXPECT_EQ(captured->triggerButton, "middle");
    }

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setMinSegmentDistance(prevMinSeg);
    engine.setTrailVisible(prevTrail);
    engine.setShowActionHint(prevHint);
    engine.setRecordingMode(prevRecording);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.syncTriggerMask();
}

TEST(GestureScreenRecordTest, OverlayBannerLifecycleAndZeroDeadlockReentrantCallback) {
    auto& overlay = GestureTrailOverlay::instance();
    overlay.shutdown();
    ASSERT_TRUE(overlay.initialize(GetModuleHandleW(nullptr)));
    EXPECT_FALSE(overlay.isScreenRecordBannerActive());

    overlay.setScreenRecordBanner("屏幕录制手势中：在任意位置或屏幕边缘绘制手势 / 滚轮 · 按 Esc 取消");
    EXPECT_TRUE(overlay.isScreenRecordBannerActive());

    overlay.beginTrail();
    overlay.addPoint(240.0f, 240.0f);
    overlay.addPoint(340.0f, 240.0f);
    EXPECT_TRUE(overlay.isScreenRecordBannerActive());

    // 清除无效临时轨迹但保持顶部横幅持续活跃
    overlay.clearTrailForScreenRecord();
    EXPECT_TRUE(overlay.isScreenRecordBannerActive());

    // 捕获完成平滑退场横幅
    overlay.finishScreenRecordBanner("上边缘 · 滚轮上");
    EXPECT_FALSE(overlay.isScreenRecordBannerActive());

    // 显式传空串取消横幅并立即隐藏
    overlay.setScreenRecordBanner("Recording test");
    EXPECT_TRUE(overlay.isScreenRecordBannerActive());
    overlay.setScreenRecordBanner("");
    EXPECT_FALSE(overlay.isScreenRecordBannerActive());
    overlay.shutdown();

    // 验证回调内部同步重入 isScreenRecording / startScreenRecord / cancelScreenRecord 零死锁
    auto& engine = GestureEngine::instance();
    const bool prevEnabled = engine.isEnabled();
    const bool prevPaused = engine.isPaused();
    const bool prevRecording = engine.isRecordingMode();
    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setEnabled(true, false);
    engine.setPaused(false);
    engine.setRecordingMode(false);
    engine.setSuppressReinjectForTesting(true);
    engine.setDpiScaleForTesting(1.0);

    ScreenRecordOptions opts;
    opts.timeoutMs = 0;
    opts.watchEscapeKey = false;

    bool reentrantChecked = false;
    ASSERT_TRUE(engine.startScreenRecord(
        [&](const ScreenRecordResult& res) {
            EXPECT_EQ(res.code, "TopEdge+WheelUp");
            EXPECT_FALSE(engine.isScreenRecording());
            // 在回调内重入开启与取消屏幕录制，验证锁已提前释放零死锁
            EXPECT_TRUE(engine.startScreenRecord(nullptr, nullptr, opts));
            EXPECT_TRUE(engine.isScreenRecording());
            EXPECT_TRUE(engine.cancelScreenRecord("cancelled"));
            EXPECT_FALSE(engine.isScreenRecording());
            reentrantChecked = true;
        },
        nullptr,
        opts));

    MouseEvent wheel{};
    wheel.type = MouseEventType::WheelUp;
    wheel.position = {500, 0};
    wheel.edgeZone = ScreenEdgeZone::Top;
    wheel.isTopEdge = true;
    wheel.timestamp = std::chrono::steady_clock::now();
    EXPECT_TRUE(engine.handleMouseEventForTesting(wheel));
    EXPECT_TRUE(reentrantChecked);

    engine.cancelScreenRecord("cancelled");
    engine.cancelActiveGesture();
    engine.setSuppressReinjectForTesting(false);
    engine.setDpiScaleForTesting(0.0);
    engine.setRecordingMode(prevRecording);
    engine.setPaused(prevPaused);
    engine.setEnabled(prevEnabled, false);
    engine.syncTriggerMask();
}
