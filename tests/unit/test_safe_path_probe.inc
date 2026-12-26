// ─────────────────────────────────────────────────────────────────────────────
// test_safe_path_probe.inc — SafePathProbe 存储安全底座确定性单元测试
//
// 覆盖 5 大核心防线:
//   1. UNC / WSL / 映射盘 / 扩展长路径拓扑解析与介质分类；
//   2. OneDrive / iCloud 云占位符属性掩码单一事实源 (SSOT) 零水合守卫；
//   3. UAC 提权态网络映射盘 Z: -> UNC 透明改写与边界用例；
//   4. NetworkPathCircuitBreaker 超时跳闸、分桶隔离、冷却短路与 HalfOpen 恢复；
//   5. probePathSafe 本地探测 + 混沌慢路径超时取消 + 熔断器联动闭环。
// ─────────────────────────────────────────────────────────────────────────────

#include "common/SafePathProbe.h"
#include "service/content/IContentExtractor.h"

TEST(SafePathProbeTest, PathClassificationUncWslMappedAndLongPaths) {
    namespace sp = tools3000::common::safe_path;

    // 1. 标准 UNC 与扩展长路径 UNC
    EXPECT_TRUE(sp::isUncPath(L"\\\\nas01\\share\\docs\\spec.pdf"));
    EXPECT_TRUE(sp::isUncPath(L"//nas01/share/docs/spec.pdf"));
    EXPECT_TRUE(sp::isUncPath(L"\\\\?\\UNC\\NAS01\\TeamShare\\a.txt"));
    EXPECT_TRUE(sp::isUncPath(L"\\\\?\\unc\\nas01\\teamshare\\a.txt"));
    EXPECT_TRUE(sp::hasValidUncShareSyntax(L"\\\\nas01\\share\\docs"));
    EXPECT_TRUE(sp::hasValidUncShareSyntax(L"\\\\?\\UNC\\nas01\\share"));
    EXPECT_FALSE(sp::hasValidUncShareSyntax(L"\\\\nas01"));
    EXPECT_FALSE(sp::hasValidUncShareSyntax(L"\\\\nas01\\"));

    // 非 UNC：本地盘、本地扩展长路径、设备命名空间、空串
    EXPECT_FALSE(sp::isUncPath(L"C:\\Windows\\System32"));
    EXPECT_FALSE(sp::isUncPath(L"\\\\?\\C:\\Windows\\System32"));
    EXPECT_FALSE(sp::isUncPath(L"\\\\.\\PhysicalDrive0"));
    EXPECT_FALSE(sp::isUncPath(L""));

    // 2. WSL 路径识别（含大小写与扩展前缀）
    EXPECT_TRUE(sp::isWslPath(L"\\\\wsl$\\Ubuntu\\home\\dev"));
    EXPECT_TRUE(sp::isWslPath(L"\\\\WSL.LOCALHOST\\Ubuntu-24.04\\etc\\hosts"));
    EXPECT_TRUE(sp::isWslPath(L"\\\\?\\UNC\\wsl$\\Debian\\tmp"));
    EXPECT_TRUE(sp::isWslPath(L"//wsl.localhost/Arch/var"));
    EXPECT_FALSE(sp::isWslPath(L"\\\\nas01\\wsl$\\share"));
    EXPECT_FALSE(sp::isWslPath(L"C:\\wsl$\\local"));

    // 3. 盘符提取（大小写、斜杠、长路径前缀、边界非法输入）
    EXPECT_EQ(sp::extractDriveLetter(L"z:\\work\\doc.pdf"), L'Z');
    EXPECT_EQ(sp::extractDriveLetter(L"Z:/work/doc.pdf"), L'Z');
    EXPECT_EQ(sp::extractDriveLetter(L"z:"), L'Z');
    EXPECT_EQ(sp::extractDriveLetter(L"\\\\?\\d:\\Long\\Path.txt"), L'D');
    EXPECT_EQ(sp::extractDriveLetter(L"\\\\?\\C:"), L'C');
    EXPECT_EQ(sp::extractDriveLetter(L"\\\\nas\\share\\file.txt"), L'\0');
    EXPECT_EQ(sp::extractDriveLetter(L"\\\\?\\UNC\\nas\\share\\file.txt"), L'\0');
    EXPECT_EQ(sp::extractDriveLetter(L"C:relative.txt"), L'\0');
    EXPECT_EQ(sp::extractDriveLetter(L"http://example.com"), L'\0');
    EXPECT_EQ(sp::extractDriveLetter(L""), L'\0');

    // 4. 熔断器分桶键提取（全部小写归一化，不同共享严格隔离）
    EXPECT_EQ(sp::extractNetworkScopeKey(L"\\\\NAS01\\TeamShare\\sub\\a.pdf"), L"\\\\nas01\\teamshare");
    EXPECT_EQ(sp::extractNetworkScopeKey(L"\\\\?\\UNC\\NAS01\\TeamShare\\sub\\b.pdf"), L"\\\\nas01\\teamshare");
    EXPECT_EQ(sp::extractNetworkScopeKey(L"//NAS01/OtherShare/c.pdf"), L"\\\\nas01\\othershare");
    EXPECT_EQ(sp::extractNetworkScopeKey(L"\\\\wsl.localhost\\Ubuntu\\home"), L"\\\\wsl.localhost\\ubuntu");
    EXPECT_EQ(sp::extractNetworkScopeKey(L"Z:\\work\\doc.pdf"), L"z:");
    EXPECT_EQ(sp::extractNetworkScopeKey(L"\\\\?\\Z:\\work\\doc.pdf"), L"z:");
    EXPECT_TRUE(sp::extractNetworkScopeKey(L"relative\\file.txt").empty());

    // 5. 介质分类（纯语法优先 + 本地系统盘缓存刷新校验）
    EXPECT_EQ(sp::classifyPathMedia(L"\\\\wsl$\\Ubuntu\\home"), sp::PathMediaClass::Wsl);
    EXPECT_EQ(sp::classifyPathMedia(L"\\\\wsl.localhost\\Ubuntu\\home"), sp::PathMediaClass::Wsl);
    EXPECT_EQ(sp::classifyPathMedia(L"\\\\nas01\\share\\a.txt"), sp::PathMediaClass::NetworkUnc);
    EXPECT_EQ(sp::classifyPathMedia(L"\\\\?\\UNC\\nas01\\share\\a.txt"), sp::PathMediaClass::NetworkUnc);
    EXPECT_EQ(sp::classifyPathMedia(L""), sp::PathMediaClass::Unknown);
    EXPECT_TRUE(sp::isNetworkOrRemoteMedia(sp::PathMediaClass::NetworkUnc));
    EXPECT_TRUE(sp::isNetworkOrRemoteMedia(sp::PathMediaClass::NetworkMapped));
    EXPECT_TRUE(sp::isNetworkOrRemoteMedia(sp::PathMediaClass::Wsl));
    EXPECT_FALSE(sp::isNetworkOrRemoteMedia(sp::PathMediaClass::LocalFixed));

    wchar_t winDir[MAX_PATH]{};
    const UINT winLen = GetWindowsDirectoryW(winDir, MAX_PATH);
    ASSERT_GT(winLen, 2u);
    sp::invalidateDriveTypeCache();
    EXPECT_EQ(sp::classifyPathMedia(std::wstring(winDir, winLen)), sp::PathMediaClass::LocalFixed);
    // 二次命中 15s TTL 缓存仍保持一致
    EXPECT_EQ(sp::classifyPathMedia(L"\\\\?\\" + std::wstring(winDir, winLen)), sp::PathMediaClass::LocalFixed);
}

TEST(SafePathProbeTest, CloudPlaceholderAttributeMaskMatchesOfflineAndRecallFlags) {
    namespace sp = tools3000::common::safe_path;

    // 1. 单一事实源一致性：IContentExtractor.h 与 SafePathProbe.h 掩码完全等价
    constexpr DWORD kExpectedMask = 0x00001000u | 0x00040000u | 0x00400000u;
    EXPECT_EQ(sp::kCloudPlaceholderAttrMask, kExpectedMask);
    EXPECT_EQ(tools3000::service::content::kCloudPlaceholderFileAttributes, kExpectedMask);

    // 2. 三类云占位属性单 bit 与组合 bit 全部精准拦截
    EXPECT_TRUE(sp::isCloudPlaceholderAttributes(FILE_ATTRIBUTE_OFFLINE));
    EXPECT_TRUE(sp::isCloudPlaceholderAttributes(0x00040000u /* FILE_ATTRIBUTE_RECALL_ON_OPEN */));
    EXPECT_TRUE(sp::isCloudPlaceholderAttributes(0x00400000u /* FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS */));
    EXPECT_TRUE(sp::isCloudPlaceholderAttributes(
        FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_REPARSE_POINT | 0x00400000u));
    EXPECT_TRUE(tools3000::service::content::isCloudPlaceholderAttributes(FILE_ATTRIBUTE_OFFLINE));
    EXPECT_TRUE(tools3000::service::content::isCloudPlaceholderAttributes(0x00400000u));

    // 3. 普通本地文件与 INVALID_FILE_ATTRIBUTES 绝不误判为云占位符
    EXPECT_FALSE(sp::isCloudPlaceholderAttributes(FILE_ATTRIBUTE_NORMAL));
    EXPECT_FALSE(sp::isCloudPlaceholderAttributes(FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_READONLY));
    EXPECT_FALSE(sp::isCloudPlaceholderAttributes(INVALID_FILE_ATTRIBUTES));
    EXPECT_FALSE(tools3000::service::content::isCloudPlaceholderAttributes(INVALID_FILE_ATTRIBUTES));

    // 4. 内容安全可读判定：必须存在、非目录、非云占位
    EXPECT_TRUE(sp::isSafeToReadFileContentAttributes(FILE_ATTRIBUTE_NORMAL));
    EXPECT_TRUE(sp::isSafeToReadFileContentAttributes(FILE_ATTRIBUTE_ARCHIVE));
    EXPECT_FALSE(sp::isSafeToReadFileContentAttributes(FILE_ATTRIBUTE_DIRECTORY));
    EXPECT_FALSE(sp::isSafeToReadFileContentAttributes(FILE_ATTRIBUTE_OFFLINE));
    EXPECT_FALSE(sp::isSafeToReadFileContentAttributes(FILE_ATTRIBUTE_ARCHIVE | 0x00040000u));
    EXPECT_FALSE(sp::isSafeToReadFileContentAttributes(FILE_ATTRIBUTE_ARCHIVE | 0x00400000u));
    EXPECT_FALSE(sp::isSafeToReadFileContentAttributes(INVALID_FILE_ATTRIBUTES));
}

TEST(SafePathProbeTest, ElevatedMappedDriveUncRewriteHandlesCaseSlashesAndEdgeCases) {
    namespace sp = tools3000::common::safe_path;

    // 标准映射盘路径改写
    EXPECT_EQ(
        sp::rewriteMappedDriveToUnc(L"Z:\\work\\doc.pdf", L"\\\\nas\\team"),
        L"\\\\nas\\team\\work\\doc.pdf");
    // 大小写、正斜杠与尾反斜杠兼容
    EXPECT_EQ(
        sp::rewriteMappedDriveToUnc(L"z:/Work/Sub/Report.xlsx", L"\\\\NAS\\Team\\"),
        L"\\\\NAS\\Team\\Work\\Sub\\Report.xlsx");
    // 驱动器根路径（无子路径）不产生多余尾斜杠
    EXPECT_EQ(sp::rewriteMappedDriveToUnc(L"Z:", L"\\\\nas\\team"), L"\\\\nas\\team");
    EXPECT_EQ(sp::rewriteMappedDriveToUnc(L"z:\\", L"\\\\nas\\team\\"), L"\\\\nas\\team");
    EXPECT_EQ(sp::rewriteMappedDriveToUnc(L"\\\\?\\Z:\\", L"\\\\nas\\team\\\\"), L"\\\\nas\\team");
    // 扩展长路径源 + 扩展长路径 UNC 远端根
    EXPECT_EQ(
        sp::rewriteMappedDriveToUnc(L"\\\\?\\z:\\work\\nested\\a.txt", L"\\\\?\\UNC\\nas\\team\\"),
        L"\\\\nas\\team\\work\\nested\\a.txt");
    // 重复分隔符折叠防双斜杠
    EXPECT_EQ(
        sp::rewriteMappedDriveToUnc(L"Z:\\\\\\work//dir\\\\file.txt", L"//nas//team///"),
        L"\\\\nas\\team\\work\\dir\\file.txt");
    // 目录路径尾斜杠收敛
    EXPECT_EQ(
        sp::rewriteMappedDriveToUnc(L"Z:\\work\\folder\\", L"\\\\nas\\team"),
        L"\\\\nas\\team\\work\\folder");

    // 非法/非映射盘输入安全返回空串
    EXPECT_TRUE(sp::rewriteMappedDriveToUnc(L"", L"\\\\nas\\team").empty());
    EXPECT_TRUE(sp::rewriteMappedDriveToUnc(L"Z:\\work\\a.txt", L"").empty());
    EXPECT_TRUE(sp::rewriteMappedDriveToUnc(L"Z:\\work\\a.txt", L"C:\\local\\dir").empty());
    EXPECT_TRUE(sp::rewriteMappedDriveToUnc(L"\\\\already\\unc\\a.txt", L"\\\\nas\\team").empty());
    EXPECT_TRUE(sp::rewriteMappedDriveToUnc(L"relative\\a.txt", L"\\\\nas\\team").empty());
    EXPECT_TRUE(sp::rewriteMappedDriveToUnc(L"Z:relative.txt", L"\\\\nas\\team").empty());
}

TEST(SafePathProbeTest, NetworkCircuitBreakerOpensOnTimeoutShortCircuitsAndRecoversAfterCooldown) {
    namespace sp = tools3000::common::safe_path;

    uint64_t fakeNowMs = 10000u;
    sp::CircuitBreakerConfig cfg;
    cfg.timeoutFailureThreshold = 1u;
    cfg.networkErrorFailureThreshold = 2u;
    cfg.cooldownMs = 30000u;

    sp::NetworkPathCircuitBreaker breaker(cfg, [&]() { return fakeNowMs; });

    const std::wstring badScope = L"\\\\nas-offline\\share";
    const std::wstring goodScope = L"\\\\nas-online\\share";
    const std::wstring errScope = L"z:";

    // 1. 初始状态为 Closed，正常放行
    sp::CircuitState observed = sp::CircuitState::Open;
    EXPECT_TRUE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::Closed);

    // 2. 1 次超时即跳闸 Open，冷却期内 0ms 立即短路；其他共享分桶 100% 隔离不受影响
    breaker.recordTimeout(badScope);
    EXPECT_EQ(breaker.inspectState(badScope), sp::CircuitState::Open);
    EXPECT_FALSE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::Open);
    EXPECT_TRUE(breaker.tryAcquireProbe(goodScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::Closed);

    // 冷却尚未到期 (+29999ms) 仍严格短路
    fakeNowMs += 29999u;
    EXPECT_FALSE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::Open);

    // 3. 冷却到期 (+1ms -> 满 30000ms) 自动升为 HalfOpen，仅放行 1 枚试探针防惊群
    fakeNowMs += 1u;
    EXPECT_EQ(breaker.inspectState(badScope), sp::CircuitState::HalfOpen);
    EXPECT_TRUE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::HalfOpen);
    // 第二枚并发试探针必须被阻塞，避免惊群压垮刚恢复的 NAS
    EXPECT_FALSE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::Open);

    // 4. HalfOpen 探针失败 -> 重新进入 Open 并重新开始 30s 冷却
    breaker.recordNetworkError(badScope, ERROR_BAD_NETPATH);
    EXPECT_EQ(breaker.inspectState(badScope), sp::CircuitState::Open);
    fakeNowMs += 15000u;
    EXPECT_FALSE(breaker.tryAcquireProbe(badScope, &observed));

    // 5. 再次冷却期满，HalfOpen 探针成功 -> 完整恢复 Closed
    fakeNowMs += 15000u;
    EXPECT_TRUE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::HalfOpen);
    breaker.recordSuccess(badScope);
    EXPECT_EQ(breaker.inspectState(badScope), sp::CircuitState::Closed);
    EXPECT_TRUE(breaker.tryAcquireProbe(badScope, &observed));
    EXPECT_EQ(observed, sp::CircuitState::Closed);

    // 6. 明确网络离线错误需连续 2 次跳闸；非网络错 (FILE_NOT_FOUND / ACCESS_DENIED) 绝不误熔断
    breaker.recordNetworkError(errScope, ERROR_FILE_NOT_FOUND);
    breaker.recordNetworkError(errScope, ERROR_ACCESS_DENIED);
    EXPECT_EQ(breaker.inspectState(errScope), sp::CircuitState::Closed);

    breaker.recordNetworkError(errScope, ERROR_BAD_NETPATH);
    EXPECT_EQ(breaker.inspectState(errScope), sp::CircuitState::Closed);
    breaker.recordNetworkError(errScope, ERROR_NETNAME_DELETED);
    EXPECT_EQ(breaker.inspectState(errScope), sp::CircuitState::Open);
    EXPECT_FALSE(breaker.tryAcquireProbe(errScope));
}

TEST(SafePathProbeTest, ProbeSafeLocalAndSimulatedSlowPathTriggersTimeoutAndBreaker) {
    namespace sp = tools3000::common::safe_path;

    std::error_code ec;
    const std::filesystem::path tempRoot =
        std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_SafePathProbeTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    const std::filesystem::path slowDir = tempRoot / L"slow_zone";
    const std::filesystem::path fastDir = tempRoot / L"fast_zone";
    ASSERT_TRUE(std::filesystem::create_directories(slowDir, ec));
    ASSERT_TRUE(std::filesystem::create_directories(fastDir, ec));

    const std::filesystem::path slowFile = slowDir / L"sample.txt";
    const std::filesystem::path fastFile = fastDir / L"normal.txt";
    {
        std::ofstream ofs1(slowFile, std::ios::binary);
        ofs1 << "simulated slow nas payload";
        std::ofstream ofs2(fastFile, std::ios::binary);
        ofs2 << "normal local file";
    }

    struct CleanupTemp {
        std::filesystem::path dir;
        ~CleanupTemp() {
            SetEnvironmentVariableW(L"TOOLS3000_SIMULATE_SLOW_PATH", nullptr);
            sp::reloadSimulatedSlowPathFromEnv();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } cleanup{tempRoot};

    // 1. 普通本地文件/目录/不存在路径探测
    const auto fastRes = sp::probePathSafe(fastFile.wstring());
    EXPECT_EQ(fastRes.status, sp::ProbeStatus::Ok);
    EXPECT_TRUE(fastRes.isAccessibleFile());
    EXPECT_FALSE(fastRes.isDirectory);
    EXPECT_FALSE(fastRes.isCloudPlaceholder);
    EXPECT_FALSE(fastRes.fromCircuitBreaker);
    EXPECT_GT(fastRes.fileSize, 0u);
    EXPECT_EQ(fastRes.resolvedPath, fastFile.wstring());

    const auto dirRes = sp::probePathSafe(fastDir.wstring());
    EXPECT_EQ(dirRes.status, sp::ProbeStatus::Ok);
    EXPECT_TRUE(dirRes.isAccessibleDirectory());
    EXPECT_TRUE(dirRes.isDirectory);

    const auto missingRes = sp::probePathSafe((fastDir / L"does_not_exist.bin").wstring());
    EXPECT_EQ(missingRes.status, sp::ProbeStatus::NotFound);
    EXPECT_FALSE(missingRes.isOk());

    // 2. 混沌慢路径超时取消 + 局部熔断器跳闸与 0ms 短路验证
    uint64_t fakeNowMs = 50000u;
    sp::CircuitBreakerConfig cfg;
    cfg.timeoutFailureThreshold = 1u;
    cfg.cooldownMs = 30000u;
    sp::NetworkPathCircuitBreaker localBreaker(cfg, [&]() { return fakeNowMs; });

    sp::SafeProbeOptions opts;
    opts.timeoutMs = 60u;
    opts.breaker = &localBreaker;
    opts.simulatedSlowPathOverride = slowDir.wstring() + L"|800";

    const auto t0 = std::chrono::steady_clock::now();
    const auto timeoutRes = sp::probePathSafe(slowFile.wstring(), opts);
    const auto elapsedTimeoutMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t0).count();

    EXPECT_EQ(timeoutRes.status, sp::ProbeStatus::NetworkTimeout);
    EXPECT_TRUE(timeoutRes.isNetworkFailure());
    EXPECT_FALSE(timeoutRes.fromCircuitBreaker);
    EXPECT_EQ(timeoutRes.win32Error, static_cast<DWORD>(WAIT_TIMEOUT));
    EXPECT_LT(elapsedTimeoutMs, 450);

    // 第二次立即命中熔断器 0ms 短路，不再等待 60ms 超时
    const auto t1 = std::chrono::steady_clock::now();
    const auto openRes = sp::probePathSafe(slowFile.wstring(), opts);
    const auto elapsedOpenMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t1).count();

    EXPECT_EQ(openRes.status, sp::ProbeStatus::CircuitOpen);
    EXPECT_TRUE(openRes.isNetworkFailure());
    EXPECT_TRUE(openRes.fromCircuitBreaker);
    EXPECT_LT(elapsedOpenMs, 35);

    // 未命中慢前缀的正常文件完全不受影响
    const auto unaffectedRes = sp::probePathSafe(fastFile.wstring(), opts);
    EXPECT_EQ(unaffectedRes.status, sp::ProbeStatus::Ok);
    EXPECT_TRUE(unaffectedRes.isAccessibleFile());

    // 3. 冷却期满 + 延迟恢复正常 -> HalfOpen 探针成功并关闭熔断器
    fakeNowMs += 30000u;
    opts.timeoutMs = 300u;
    opts.simulatedSlowPathOverride = slowDir.wstring() + L"|10";
    const auto recoveredRes = sp::probePathSafe(slowFile.wstring(), opts);
    EXPECT_EQ(recoveredRes.status, sp::ProbeStatus::Ok);
    EXPECT_TRUE(recoveredRes.isAccessibleFile());
    EXPECT_FALSE(recoveredRes.fromCircuitBreaker);

    // 4. 环境变量 TOOLS3000_SIMULATE_SLOW_PATH 解析钩子联动校验
    const std::wstring envVal = slowDir.wstring() + L"|600";
    ASSERT_NE(SetEnvironmentVariableW(L"TOOLS3000_SIMULATE_SLOW_PATH", envVal.c_str()), FALSE);
    sp::reloadSimulatedSlowPathFromEnv();

    sp::NetworkPathCircuitBreaker envBreaker(cfg, [&]() { return fakeNowMs; });
    sp::SafeProbeOptions envOpts;
    envOpts.timeoutMs = 50u;
    envOpts.breaker = &envBreaker;
    const auto envTimeoutRes = sp::probePathSafe(slowFile.wstring(), envOpts);
    EXPECT_EQ(envTimeoutRes.status, sp::ProbeStatus::NetworkTimeout);
    const auto envOpenRes = sp::probePathSafe(slowFile.wstring(), envOpts);
    EXPECT_EQ(envOpenRes.status, sp::ProbeStatus::CircuitOpen);
    EXPECT_TRUE(envOpenRes.fromCircuitBreaker);
}
