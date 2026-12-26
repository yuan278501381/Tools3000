// ─────────────────────────────────────────────────────────────────────────────
// test_virtual_desktop_compat.inc — 虚拟桌面 DWMWA_CLOAKED 与跨桌面迁移兼容性单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/VirtualDesktopController.h"

#include <cstring>
#include <future>

namespace {

GUID makeTestDesktopGuid(uint32_t seed) noexcept {
    GUID g{};
    g.Data1 = 0x10000000u + seed;
    g.Data2 = static_cast<uint16_t>(0x2000u + seed);
    g.Data3 = static_cast<uint16_t>(0x3000u + seed);
    for (int i = 0; i < 8; ++i) {
        g.Data4[i] = static_cast<unsigned char>((seed * 17u + static_cast<uint32_t>(i)) & 0xFFu);
    }
    return g;
}

bool testGuidEquals(const GUID& a, const GUID& b) noexcept {
    return std::memcmp(&a, &b, sizeof(GUID)) == 0;
}

}  // namespace

TEST(VirtualDesktopCompatTest, MigrationDecisionSkipsSingleDesktopAndCurrentDesktop) {
    using tools3000::core::VirtualDesktopController;
    using tools3000::core::VirtualDesktopTopologySnapshot;

    const GUID desktop0 = makeTestDesktopGuid(1);
    const GUID desktop1 = makeTestDesktopGuid(2);

    // 1. 空拓扑与单虚拟桌面：零开销短路不迁移
    VirtualDesktopTopologySnapshot emptyTopo{};
    EXPECT_FALSE(VirtualDesktopController::decideWindowDesktopMigration(true, false, emptyTopo).shouldMigrate);

    VirtualDesktopTopologySnapshot singleTopo{};
    singleTopo.desktopIds = {desktop0};
    singleTopo.currentIndex = 0;
    EXPECT_FALSE(VirtualDesktopController::decideWindowDesktopMigration(true, false, singleTopo).shouldMigrate);

    // 2. 多虚拟桌面但窗口已在当前桌面：不迁移
    VirtualDesktopTopologySnapshot multiTopo{};
    multiTopo.desktopIds = {desktop0, desktop1};
    multiTopo.currentIndex = 1;
    EXPECT_FALSE(VirtualDesktopController::decideWindowDesktopMigration(true, true, multiTopo).shouldMigrate);

    // 3. 非顶层子窗口即使位于其他桌面也不迁移
    EXPECT_FALSE(VirtualDesktopController::decideWindowDesktopMigration(false, false, multiTopo).shouldMigrate);

    // 4. 非法 currentIndex（负值或越界）安全短路不迁移
    VirtualDesktopTopologySnapshot negativeIdxTopo = multiTopo;
    negativeIdxTopo.currentIndex = -1;
    EXPECT_FALSE(VirtualDesktopController::decideWindowDesktopMigration(true, false, negativeIdxTopo).shouldMigrate);

    VirtualDesktopTopologySnapshot overflowIdxTopo = multiTopo;
    overflowIdxTopo.currentIndex = 2;
    EXPECT_FALSE(VirtualDesktopController::decideWindowDesktopMigration(true, false, overflowIdxTopo).shouldMigrate);
}

TEST(VirtualDesktopCompatTest, MigrationDecisionReturnsCurrentGuidWhenOnOtherDesktop) {
    using tools3000::core::VirtualDesktopController;
    using tools3000::core::VirtualDesktopTopologySnapshot;

    const GUID desktop0 = makeTestDesktopGuid(10);
    const GUID desktop1 = makeTestDesktopGuid(20);
    const GUID desktop2 = makeTestDesktopGuid(30);

    VirtualDesktopTopologySnapshot topo{};
    topo.desktopIds = {desktop0, desktop1, desktop2};
    topo.currentIndex = 1;

    const auto decision1 = VirtualDesktopController::decideWindowDesktopMigration(true, false, topo);
    EXPECT_TRUE(decision1.shouldMigrate);
    EXPECT_TRUE(testGuidEquals(decision1.targetDesktopId, desktop1));

    topo.currentIndex = 2;
    const auto decision2 = VirtualDesktopController::decideWindowDesktopMigration(true, false, topo);
    EXPECT_TRUE(decision2.shouldMigrate);
    EXPECT_TRUE(testGuidEquals(decision2.targetDesktopId, desktop2));
}

TEST(VirtualDesktopCompatTest, InvalidHwndAndLiveSmokeChecksAreSafeAndNonCrashing) {
    using tools3000::core::VirtualDesktopController;

    const HWND bogusHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x12345678));

    // 1. 空句柄与无效句柄均须安全不崩溃，isWindowOnCurrentVirtualDesktop 兜底返回 true
    EXPECT_FALSE(VirtualDesktopController::isWindowCloaked(nullptr));
    EXPECT_FALSE(VirtualDesktopController::isWindowCloaked(bogusHwnd));
    EXPECT_TRUE(VirtualDesktopController::isWindowOnCurrentVirtualDesktop(nullptr));
    EXPECT_TRUE(VirtualDesktopController::isWindowOnCurrentVirtualDesktop(bogusHwnd));
    EXPECT_FALSE(VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(nullptr));
    EXPECT_FALSE(VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(bogusHwnd));

    // 2. 真实顶层隐藏窗与 WS_CHILD 子窗口实机冒烟（含未预先 CoInitializeEx 的干净工作线程）
    HWND topWnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"STATIC",
        L"Tools3000_VDesktopCompatSmokeTop",
        WS_POPUP,
        0, 0, 120, 80,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(topWnd, nullptr);

    HWND childWnd = CreateWindowExW(
        0,
        L"STATIC",
        L"Tools3000_VDesktopCompatSmokeChild",
        WS_CHILD,
        4, 4, 40, 20,
        topWnd, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(childWnd, nullptr);

    struct WindowCleanupGuard {
        HWND parent = nullptr;
        ~WindowCleanupGuard() {
            if (parent && IsWindow(parent)) {
                DestroyWindow(parent);
            }
        }
    } guard{topWnd};

    // WS_CHILD 子窗口绝不可触发跨桌面迁移
    EXPECT_FALSE(VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(childWnd));

    // 在全新未初始化 COM 的线程中调用全部实机接口，验证 ComApartmentGuard 自洽配对且无崩溃
    auto workerResult = std::async(std::launch::async, [topWnd]() {
        const bool cloaked = VirtualDesktopController::isWindowCloaked(topWnd);
        const bool onCurrent = VirtualDesktopController::isWindowOnCurrentVirtualDesktop(topWnd);
        const bool migrated = VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(topWnd);
        (void)cloaked;
        (void)onCurrent;
        (void)migrated;
        return true;
    });
    EXPECT_TRUE(workerResult.get());
}
