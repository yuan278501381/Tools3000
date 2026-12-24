// ─────────────────────────────────────────────────────────────────────────────
// test_process_shutdown.inc — Issue #498 关机分层次序、两阶段握手与极速快车道防回退测试
// ─────────────────────────────────────────────────────────────────────────────

namespace {

struct ScopedProcessShutdownReset {
    ScopedProcessShutdownReset() {
        ProcessShutdownCoordinator::instance().resetForTest();
        ProcessShutdownCoordinator::instance().clearFastFlushCallbacksForTest();
    }
    ~ScopedProcessShutdownReset() {
        ProcessShutdownCoordinator::instance().resetForTest();
        ProcessShutdownCoordinator::instance().clearFastFlushCallbacksForTest();
    }
};

}  // namespace

TEST(ProcessShutdownCoordinatorTest, ShutdownHierarchyLevelsAndExitPolicies) {
    // 1. 子 UI 进程关机层级 (0x300) 必须严格高于主控宿主 (0x280)，确保子 UI 先行安全退场
    EXPECT_EQ(ProcessShutdownCoordinator::kChildUiShutdownLevel, 0x300u);
    EXPECT_EQ(ProcessShutdownCoordinator::kHostShutdownLevel, 0x280u);
    EXPECT_GT(ProcessShutdownCoordinator::kChildUiShutdownLevel,
              ProcessShutdownCoordinator::kHostShutdownLevel);

    // 2. 关机/注销时强制跳过云端备份与主进程 SCM 同步轮询；用户手动退出则完整保留
    EXPECT_TRUE(ProcessShutdownCoordinator::shouldSkipCloudBackupOnExit(true));
    EXPECT_FALSE(ProcessShutdownCoordinator::shouldSkipCloudBackupOnExit(false));
    EXPECT_TRUE(ProcessShutdownCoordinator::shouldSkipScmServiceStopOnExit(true));
    EXPECT_FALSE(ProcessShutdownCoordinator::shouldSkipScmServiceStopOnExit(false));

    // 3. 验证 SetProcessShutdownParameters 可正常写入等级与 SHUTDOWN_NORETRY（测试后恢复原值）
    DWORD origLevel = 0x280;
    DWORD origFlags = 0;
    const BOOL gotOrig = GetProcessShutdownParameters(&origLevel, &origFlags);
    EXPECT_TRUE(ProcessShutdownCoordinator::applyProcessShutdownPriority(
        ProcessShutdownCoordinator::kHostShutdownLevel));
    DWORD appliedLevel = 0;
    DWORD appliedFlags = 0;
    ASSERT_NE(GetProcessShutdownParameters(&appliedLevel, &appliedFlags), FALSE);
    EXPECT_EQ(appliedLevel, ProcessShutdownCoordinator::kHostShutdownLevel);
    EXPECT_NE((appliedFlags & SHUTDOWN_NORETRY), 0u);
    if (gotOrig) {
        SetProcessShutdownParameters(origLevel, origFlags);
    }
}

TEST(ProcessShutdownCoordinatorTest, QueryEndSessionCancelResetsStateCleanly) {
    ScopedProcessShutdownReset guard;
    auto& coord = ProcessShutdownCoordinator::instance();

    EXPECT_EQ(coord.state(), ShutdownState::Running);
    EXPECT_FALSE(coord.isOsShutdownInProgress());
    EXPECT_FALSE(coord.isFastShutdownCompleted());

    // 阶段 1：收到 WM_QUERYENDSESSION -> QueryPending
    coord.onQueryEndSession();
    EXPECT_EQ(coord.state(), ShutdownState::QueryPending);
    EXPECT_TRUE(coord.isOsShutdownInProgress());

    // 阶段 2：用户取消关机 WM_ENDSESSION(FALSE) -> 完整复位回 Running
    coord.onEndSession(false, 0);
    EXPECT_EQ(coord.state(), ShutdownState::Running);
    EXPECT_FALSE(coord.isOsShutdownInProgress());

    // 再次进入真实确认关机 WM_QUERYENDSESSION -> WM_ENDSESSION(TRUE, ENDSESSION_CLOSEAPP)
    coord.onQueryEndSession();
    coord.onEndSession(true, ENDSESSION_CLOSEAPP);
    EXPECT_EQ(coord.state(), ShutdownState::FastShutdownExecuting);
    EXPECT_TRUE(coord.isOsShutdownInProgress());
    EXPECT_EQ(coord.lastEndSessionFlags(), static_cast<DWORD>(ENDSESSION_CLOSEAPP));

    // 一旦进入不可逆 FastShutdownExecuting，迟到的取消事件绝不可逆向回退状态
    coord.onEndSession(false, 0);
    EXPECT_EQ(coord.state(), ShutdownState::FastShutdownExecuting);
    EXPECT_TRUE(coord.isOsShutdownInProgress());
}

TEST(ProcessShutdownCoordinatorTest, FastShutdownExecutesOrderedCallbacksOnceUnderConcurrency) {
    ScopedProcessShutdownReset guard;
    auto& coord = ProcessShutdownCoordinator::instance();

    std::mutex traceMutex;
    std::vector<std::string> callOrder;
    auto record = [&](const std::string& step) {
        std::lock_guard<std::mutex> lk(traceMutex);
        callOrder.push_back(step);
    };

    std::atomic<int> detachCount{0};
    std::atomic<int> flushCount{0};
    std::atomic<int> pluginFlushCount{0};
    std::atomic<int> cleanMarkerCount{0};
    std::atomic<int> terminateCount{0};
    std::atomic<uint32_t> capturedExitCode{999u};

    coord.registerFastFlushCallback("TestPinSessionStore", [&]() {
        pluginFlushCount.fetch_add(1, std::memory_order_relaxed);
        record("pluginFlush");
    });

    coord.onQueryEndSession();
    coord.onEndSession(true, ENDSESSION_LOGOFF);
    EXPECT_TRUE(ProcessShutdownCoordinator::shouldSkipCloudBackupOnExit(coord.isOsShutdownInProgress()));
    EXPECT_TRUE(ProcessShutdownCoordinator::shouldSkipScmServiceStopOnExit(coord.isOsShutdownInProgress()));

    FastShutdownCallbacks cbs;
    cbs.detachHooksAndShell = [&]() {
        detachCount.fetch_add(1, std::memory_order_relaxed);
        record("detach");
    };
    cbs.flushLocalState = [&]() {
        flushCount.fetch_add(1, std::memory_order_relaxed);
        record("flushLocal");
    };
    cbs.finalizeCleanMarkerAndLogs = [&]() {
        cleanMarkerCount.fetch_add(1, std::memory_order_relaxed);
        record("cleanMarkerAndLogs");
    };
    cbs.terminateFn = [&](uint32_t code) {
        terminateCount.fetch_add(1, std::memory_order_relaxed);
        capturedExitCode.store(code, std::memory_order_release);
        record("terminate");
    };

    // 8 线程并发重入 executeFastShutdown，必须严格幂等仅执行一次
    constexpr int kThreads = 8;
    std::atomic<int> startedCount{0};
    std::atomic<bool> go{false};
    std::vector<std::thread> workers;
    workers.reserve(kThreads);
    for (int i = 0; i < kThreads; ++i) {
        workers.emplace_back([&]() {
            while (!go.load(std::memory_order_acquire)) {
                std::this_thread::yield();
            }
            if (coord.executeFastShutdown(cbs, 1500)) {
                startedCount.fetch_add(1, std::memory_order_relaxed);
            }
        });
    }
    go.store(true, std::memory_order_release);
    for (auto& t : workers) {
        t.join();
    }

    EXPECT_EQ(startedCount.load(), 1);
    EXPECT_EQ(detachCount.load(), 1);
    EXPECT_EQ(flushCount.load(), 1);
    EXPECT_EQ(pluginFlushCount.load(), 1);
    EXPECT_EQ(cleanMarkerCount.load(), 1);
    EXPECT_EQ(terminateCount.load(), 1);
    EXPECT_EQ(capturedExitCode.load(), 0u);
    EXPECT_TRUE(coord.isFastShutdownCompleted());

    const std::vector<std::string> expectedOrder = {
        "detach", "flushLocal", "pluginFlush", "cleanMarkerAndLogs", "terminate"
    };
    EXPECT_EQ(callOrder, expectedOrder);
}

TEST(ProcessShutdownCoordinatorTest, WatchdogTriggersFallbackTerminateWhenCallbackStalls) {
    ScopedProcessShutdownReset guard;
    auto& coord = ProcessShutdownCoordinator::instance();

    std::mutex unblockMutex;
    std::condition_variable unblockCv;
    bool watchdogFired = false;
    std::atomic<int> terminateCalls{0};
    std::atomic<uint32_t> terminateCode{42u};

    FastShutdownCallbacks cbs;
    cbs.detachHooksAndShell = []() {};
    cbs.flushLocalState = [&]() {
        // 模拟本地刷盘阻塞，直至看门狗超时兜底触发 terminateFn 才放行（上限 2500ms 防测试挂死）
        std::unique_lock<std::mutex> lk(unblockMutex);
        unblockCv.wait_for(lk, std::chrono::milliseconds(2500), [&]() { return watchdogFired; });
    };
    cbs.finalizeCleanMarkerAndLogs = []() {};
    cbs.terminateFn = [&](uint32_t code) {
        terminateCalls.fetch_add(1, std::memory_order_acq_rel);
        terminateCode.store(code, std::memory_order_release);
        {
            std::lock_guard<std::mutex> lk(unblockMutex);
            watchdogFired = true;
        }
        unblockCv.notify_all();
    };

    const auto t0 = std::chrono::steady_clock::now();
    EXPECT_TRUE(coord.executeFastShutdown(cbs, /*watchdogMs=*/120));
    const auto elapsedMs =
        std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();

    EXPECT_TRUE(watchdogFired);
    EXPECT_EQ(terminateCalls.load(), 1);
    EXPECT_EQ(terminateCode.load(), 0u);
    EXPECT_GE(elapsedMs, 80);
    EXPECT_LT(elapsedMs, 1500);
}

TEST(ProcessShutdownCoordinatorTest, FastDetachHooksAreNoThrowAndNonBlockingWhenIdle) {
    const auto t0 = std::chrono::steady_clock::now();
    KeyboardHook::instance().fastDetachForOsShutdown();
    MouseHook::instance().fastDetachForOsShutdown();
    const auto elapsedMs =
        std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
    EXPECT_LT(elapsedMs, 200);
    EXPECT_FALSE(KeyboardHook::instance().isInstalled());
    EXPECT_FALSE(MouseHook::instance().isInstalled());
}
