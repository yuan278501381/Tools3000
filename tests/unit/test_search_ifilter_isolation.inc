// ─────────────────────────────────────────────────────────────────────────────
// test_search_ifilter_isolation.inc — GitHub Issue #540 COM IFilter 进程隔离与防回归单元测试
// ─────────────────────────────────────────────────────────────────────────────

namespace tools3000_ifilter_isolation_test_helpers {

inline std::wstring resolveCmdExePath() {
    wchar_t buf[MAX_PATH]{};
    const DWORD len = GetEnvironmentVariableW(L"ComSpec", buf, MAX_PATH);
    if (len > 0 && len < MAX_PATH) {
        return std::wstring(buf, len);
    }
    wchar_t sysDir[MAX_PATH]{};
    const DWORD sysLen = GetSystemDirectoryW(sysDir, MAX_PATH);
    if (sysLen > 0 && sysLen < MAX_PATH) {
        return std::wstring(sysDir, sysLen) + L"\\cmd.exe";
    }
    return L"C:\\Windows\\System32\\cmd.exe";
}

inline std::wstring makeTempFilePath(const wchar_t* stem, const wchar_t* ext) {
    wchar_t tempDir[MAX_PATH]{};
    GetTempPathW(MAX_PATH, tempDir);
    static std::atomic<uint64_t> s_seq{1};
    const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed);
    return std::wstring(tempDir) + L"Tools3000_IFilterIso_" + stem + L"_" +
           std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(seq) + ext;
}

inline bool writeBinaryFile(const std::wstring& path, const void* data, size_t len) {
    std::ofstream ofs(path, std::ios::binary | std::ios::trunc);
    if (!ofs) return false;
    ofs.write(static_cast<const char*>(data), static_cast<std::streamsize>(len));
    return ofs.good();
}

inline std::vector<uint8_t> buildSyntheticOle2DocWithUtf16Text(std::wstring_view bodyText) {
    std::vector<uint8_t> bytes = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    bytes.resize(512, 0x00);
    for (size_t i = 8; i < 128; ++i) {
        bytes[i] = static_cast<uint8_t>((i * 29u + 7u) & 0xFFu);
    }
    const auto* raw = reinterpret_cast<const uint8_t*>(bodyText.data());
    bytes.insert(bytes.end(), raw, raw + bodyText.size() * sizeof(wchar_t));
    bytes.resize(bytes.size() + 256, 0x00);
    return bytes;
}

inline std::vector<uint8_t> buildSyntheticEncryptedOle2Ooxml() {
    std::vector<uint8_t> bytes = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    bytes.resize(512, 0x00);
    auto appendUtf16 = [&](std::wstring_view s) {
        const auto* p = reinterpret_cast<const uint8_t*>(s.data());
        bytes.insert(bytes.end(), p, p + s.size() * sizeof(wchar_t));
        bytes.push_back(0x00);
        bytes.push_back(0x00);
    };
    appendUtf16(L"Root Entry");
    bytes.resize(bytes.size() + 64, 0x00);
    appendUtf16(L"EncryptionInfo");
    bytes.resize(bytes.size() + 64, 0x00);
    appendUtf16(L"EncryptedPackage");
    bytes.resize(bytes.size() + 512, 0xAB);
    return bytes;
}

}  // namespace tools3000_ifilter_isolation_test_helpers

TEST(IFilterIsolationTest, ExtensionClassificationSsotAndEmlDecoupling) {
    namespace cp = tools3000::service::content;
    using namespace tools3000_ifilter_isolation_test_helpers;

    cp::WindowsIFilterExtractor ifilterExtractor;
    cp::PlainTextExtractor plainExtractor;

    std::unordered_set<std::wstring> ifilterExts;
    ifilterExtractor.appendSupportedExtensions(ifilterExts);
    ASSERT_FALSE(ifilterExts.empty());
    ASSERT_EQ(ifilterExts.size(), cp::kWindowsIFilterExtensions.size());

    // 1. 强制 SSOT 一致性：每一个走 WindowsIFilterExtractor 的扩展名必须 100% 归入重型与高危 COM 保护表
    for (const auto& ext : ifilterExts) {
        EXPECT_TRUE(cp::isWindowsIFilterExtension(ext)) << "ext mismatch in kWindowsIFilterExtensions";
        EXPECT_TRUE(cp::isHighRiskComIFilterExtension(ext)) << "ext leaked out of isHighRiskComIFilterExtension";
        EXPECT_TRUE(cp::isHeavyContentExtension(ext)) << "ext leaked out of isHeavyContentExtension";
        EXPECT_EQ(
            cp::classifyContentCandidateLane(L"sample." + ext, 1024, true),
            cp::ContentCandidateLane::HeavyComOrPdf);
    }

    // 2. `.eml` 必须彻底从 WindowsIFilterExtractor 解绑，转由纯内存安全 PlainTextExtractor 承接
    EXPECT_FALSE(ifilterExtractor.canHandle(L"eml"));
    EXPECT_FALSE(cp::isWindowsIFilterExtension(L"eml"));
    EXPECT_FALSE(cp::isHighRiskComIFilterExtension(L"eml"));
    EXPECT_TRUE(plainExtractor.canHandle(L"eml"));
    EXPECT_TRUE(cp::ContentSearchEngine::instance().canSearchContent(L"eml"));

    // 3. 真实 .eml 文件搜索端到端验证：纯内存检索命中且主进程绝不加载 query.dll
    const std::wstring emlPath = makeTempFilePath(L"MailSample", L".eml");
    tools3000_content_search_test_helpers::TempFileDeleter emlGuard{emlPath};
    const std::string emlPayload =
        "From: architect@tools3000.local\r\n"
        "To: team@tools3000.local\r\n"
        "Subject: Issue540 Isolation Verification\r\n"
        "Content-Type: text/plain; charset=utf-8\r\n\r\n"
        "OutOfProcessIFilter_Eml_Safe_PlainText_Token_2026\r\n";
    ASSERT_TRUE(writeBinaryFile(emlPath, emlPayload.data(), emlPayload.size()));

    std::vector<cp::ContentSnippet> snippets;
    ASSERT_TRUE(cp::ContentSearchEngine::instance().searchFile(
        emlPath,
        std::vector<std::wstring>{L"OutOfProcessIFilter_Eml_Safe_PlainText_Token_2026"},
        false,
        snippets,
        3));
    ASSERT_FALSE(snippets.empty());
    EXPECT_EQ(GetModuleHandleW(L"query.dll"), nullptr);
}

TEST(IFilterIsolationTest, SafeStreamsHandleThrowingCancelCallbackBoundarySeekAndCloneLifetime) {
    namespace cp = tools3000::service::content;
    using namespace tools3000_ifilter_isolation_test_helpers;

    // ── A. MemoryViewReadStream 异常取消回调 + 溢出 Seek + Clone 生命周期验证 ──
    {
        std::atomic<bool> shouldThrow{false};
        auto throwingCancel = [&shouldThrow]() -> bool {
            if (shouldThrow.load(std::memory_order_acquire)) {
                throw std::runtime_error("simulated cancel callback exception");
            }
            return false;
        };

        const std::string payload = "Tools3000_SafeMemoryStream_Payload_2026";
        std::vector<uint8_t> owned(payload.begin(), payload.end());
        IStream* rawStream = cp::WindowsIFilterExtractor::createMemoryViewReadStreamForTest(
            std::move(owned), L"sample.doc", throwingCancel, /*deadlineTick=*/0);
        ASSERT_NE(rawStream, nullptr);

        // 1. 正常读取与 Stat 校验
        STATSTG stg{};
        ASSERT_EQ(rawStream->Stat(&stg, STATFLAG_DEFAULT), S_OK);
        EXPECT_EQ(stg.cbSize.QuadPart, payload.size());
        if (stg.pwcsName) {
            EXPECT_STREQ(stg.pwcsName, L"sample.doc");
            CoTaskMemFree(stg.pwcsName);
        }

        // 2. 边界参数与溢出 Seek 不崩溃不 UB
        ULONG readBytes = 0;
        EXPECT_EQ(rawStream->Read(nullptr, 8, &readBytes), STG_E_INVALIDPOINTER);
        EXPECT_EQ(rawStream->Read(nullptr, 0, &readBytes), S_OK);

        LARGE_INTEGER mv{};
        ULARGE_INTEGER newPos{};
        mv.QuadPart = -1;
        EXPECT_EQ(rawStream->Seek(mv, STREAM_SEEK_SET, &newPos), STG_E_INVALIDFUNCTION);
        mv.QuadPart = (std::numeric_limits<int64_t>::min)();
        EXPECT_EQ(rawStream->Seek(mv, STREAM_SEEK_CUR, &newPos), STG_E_INVALIDFUNCTION);
        mv.QuadPart = (std::numeric_limits<int64_t>::max)();
        EXPECT_EQ(rawStream->Seek(mv, STREAM_SEEK_END, &newPos), S_OK);
        EXPECT_EQ(newPos.QuadPart, payload.size());
        mv.QuadPart = 0;
        EXPECT_EQ(rawStream->Seek(mv, 99u, &newPos), STG_E_INVALIDFUNCTION);

        // 3. Clone 后立即销毁原流，克隆流仍可安全 Seek + Read 全部字节
        mv.QuadPart = 0;
        ASSERT_EQ(rawStream->Seek(mv, STREAM_SEEK_SET, &newPos), S_OK);
        IStream* cloned = nullptr;
        ASSERT_EQ(rawStream->Clone(&cloned), S_OK);
        ASSERT_NE(cloned, nullptr);
        rawStream->Release();
        rawStream = nullptr;

        std::string readBack(payload.size(), '\0');
        ASSERT_EQ(cloned->Read(readBack.data(), static_cast<ULONG>(readBack.size()), &readBytes), S_OK);
        EXPECT_EQ(readBytes, payload.size());
        EXPECT_EQ(readBack, payload);

        // 4. 取消回调抛异常时 Read / Seek 安全返回 E_ABORT（绝不 std::terminate）
        shouldThrow.store(true, std::memory_order_release);
        mv.QuadPart = 0;
        EXPECT_EQ(cloned->Seek(mv, STREAM_SEEK_SET, &newPos), E_ABORT);
        char oneByte = 0;
        EXPECT_EQ(cloned->Read(&oneByte, 1, &readBytes), E_ABORT);
        EXPECT_EQ(readBytes, 0u);
        cloned->Release();
    }

    // ── B. FileHandleReadStream 异常取消回调 + 溢出 Seek + 原句柄关闭后 Clone 仍有效 ──
    {
        const std::wstring tmpPath = makeTempFilePath(L"FileStream", L".bin");
        tools3000_content_search_test_helpers::TempFileDeleter guard{tmpPath};
        const std::string payload = "Tools3000_SafeFileHandleStream_Payload_2026";
        ASSERT_TRUE(writeBinaryFile(tmpPath, payload.data(), payload.size()));

        HANDLE hFile = CreateFileW(
            tmpPath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hFile, INVALID_HANDLE_VALUE);

        std::atomic<bool> shouldThrow{false};
        auto throwingCancel = [&shouldThrow]() -> bool {
            if (shouldThrow.load(std::memory_order_acquire)) {
                throw std::logic_error("simulated file-stream cancel throw");
            }
            return false;
        };

        IStream* rawStream = cp::WindowsIFilterExtractor::createFileHandleReadStreamForTest(
            hFile, payload.size(), L"sample.xls", throwingCancel, /*deadlineTick=*/0);
        // 立刻关闭调用方原始句柄：验证 FileHandleReadStream 内部持有独立 DuplicateHandle 副本不悬垂！
        CloseHandle(hFile);
        ASSERT_NE(rawStream, nullptr);

        IStream* cloned = nullptr;
        ASSERT_EQ(rawStream->Clone(&cloned), S_OK);
        ASSERT_NE(cloned, nullptr);
        rawStream->Release();
        rawStream = nullptr;

        LARGE_INTEGER mv{};
        ULARGE_INTEGER newPos{};
        mv.QuadPart = (std::numeric_limits<int64_t>::min)();
        EXPECT_EQ(cloned->Seek(mv, STREAM_SEEK_END, &newPos), STG_E_INVALIDFUNCTION);

        mv.QuadPart = 0;
        ASSERT_EQ(cloned->Seek(mv, STREAM_SEEK_SET, &newPos), S_OK);
        std::string readBack(payload.size(), '\0');
        ULONG readBytes = 0;
        ASSERT_EQ(cloned->Read(readBack.data(), static_cast<ULONG>(readBack.size()), &readBytes), S_OK);
        EXPECT_EQ(readBytes, payload.size());
        EXPECT_EQ(readBack, payload);

        shouldThrow.store(true, std::memory_order_release);
        EXPECT_EQ(cloned->Seek(mv, STREAM_SEEK_SET, &newPos), E_ABORT);
        char ch = 0;
        EXPECT_EQ(cloned->Read(&ch, 1, &readBytes), E_ABORT);
        cloned->Release();
    }
}

TEST(IFilterIsolationTest, OutOfProcessWorkerIsolatesCrashAndTimeoutTripsCircuitBreakerAndFallsBack) {
    namespace cp = tools3000::service::content;
    using namespace tools3000_ifilter_isolation_test_helpers;

    auto& breaker = cp::SlowFileCircuitBreaker::instance();
    breaker.clear();
    cp::ContentTextCache::instance().clear();

    const std::wstring cmdExe = resolveCmdExePath();
    ASSERT_FALSE(cmdExe.empty());

    // 1. 架构红线守卫：在非 --ifilter-worker 进程直接调用进程内 COM 入口必须硬拦截返回 false
    {
        EXPECT_FALSE(cp::isInsideIFilterWorkerProcess());
        std::wstring dummyText;
        EXPECT_FALSE(cp::WindowsIFilterExtractor::extractViaSystemIFilterInWorkerProcess(
            INVALID_HANDLE_VALUE, L"dummy.doc", true, 500u, dummyText));
        EXPECT_EQ(GetModuleHandleW(L"query.dll"), nullptr);
    }

    // 2. 真实子进程模拟 0xC0000409 (STATUS_STACK_BUFFER_OVERRUN / ucrtbase!abort fastfail)：
    //    宿主进程 100% 存活、准确识别崩溃退出码、登记 SlowFileCircuitBreaker、并可优雅降级提取 OLE2 老文档文本！
    {
        const std::wstring docPath = makeTempFilePath(L"CrashDoc", L".doc");
        tools3000_content_search_test_helpers::TempFileDeleter docGuard{docPath};
        const auto ole2Bytes = buildSyntheticOle2DocWithUtf16Text(
            L"Issue540_进程外崩溃隔离后仍可优雅降级检索到的老文档正文2026\r\n");
        ASSERT_TRUE(writeBinaryFile(docPath, ole2Bytes.data(), ole2Bytes.size()));

        HANDLE hDoc = CreateFileW(
            docPath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hDoc, INVALID_HANDLE_VALUE);
        const cp::FileCacheStamp stamp = cp::queryFileCacheStampByHandle(hDoc);
        ASSERT_TRUE(stamp.valid);

        // -1073740791 == static_cast<int32_t>(0xC0000409u)
        cp::ScopedIFilterWorkerLaunchOverrideForTest crashWorkerOverride(cp::IFilterWorkerLaunchOverride{
            .executablePath = cmdExe,
            .arguments = L"/c exit -1073740791",
            .useRawArguments = true,
        });

        const cp::OutOfProcessIFilterResult res = cp::runOutOfProcessIFilterExtraction(
            hDoc, docPath, L"doc", stamp.fileSize, stamp.lastWriteTime, {}, 1000u);
        CloseHandle(hDoc);

        EXPECT_EQ(res.outcome, cp::OutOfProcessIFilterOutcome::WorkerCrashed);
        EXPECT_EQ(res.exitCode, 0xC0000409u);
        EXPECT_TRUE(res.circuitBreakerTripped);
        EXPECT_TRUE(breaker.shouldSkip(docPath, stamp.fileSize, stamp.lastWriteTime, GetTickCount64()));

        // 继续走 WindowsIFilterExtractor::searchContentTerms：即便 Worker 仍以 0xC0000409 崩溃，
        // 宿主依然毫发无损，并自动降级到纯内存安全的 extractViaBinaryTextScan 命中老文档正文！
        cp::WindowsIFilterExtractor extractor;
        std::vector<cp::ContentSnippet> snippets;
        ASSERT_TRUE(extractor.searchContentTerms(
            docPath,
            std::vector<std::wstring>{L"优雅降级检索到的老文档正文2026"},
            false,
            snippets,
            3));
        ASSERT_FALSE(snippets.empty());
        EXPECT_EQ(GetModuleHandleW(L"query.dll"), nullptr);
    }

    // 3. 真实子进程模拟挂起超时：Job Object 在 200ms 硬超时后立即连坐强杀进程树并触发毒丸熔断
    {
        breaker.clear();
        const std::wstring hangPath = makeTempFilePath(L"HangDoc", L".doc");
        tools3000_content_search_test_helpers::TempFileDeleter hangGuard{hangPath};
        const auto ole2Bytes = buildSyntheticOle2DocWithUtf16Text(L"HangTimeoutPlaceholder");
        ASSERT_TRUE(writeBinaryFile(hangPath, ole2Bytes.data(), ole2Bytes.size()));

        HANDLE hHang = CreateFileW(
            hangPath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(hHang, INVALID_HANDLE_VALUE);
        const cp::FileCacheStamp stamp = cp::queryFileCacheStampByHandle(hHang);
        ASSERT_TRUE(stamp.valid);

        cp::ScopedIFilterWorkerLaunchOverrideForTest hangWorkerOverride(cp::IFilterWorkerLaunchOverride{
            .executablePath = cmdExe,
            .arguments = L"/c ping -n 10 127.0.0.1 >nul",
            .useRawArguments = true,
        });

        const auto t0 = std::chrono::steady_clock::now();
        const cp::OutOfProcessIFilterResult res = cp::runOutOfProcessIFilterExtraction(
            hHang, hangPath, L"doc", stamp.fileSize, stamp.lastWriteTime, {}, /*timeoutMs=*/200u);
        const auto wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - t0).count();
        CloseHandle(hHang);

        EXPECT_EQ(res.outcome, cp::OutOfProcessIFilterOutcome::TimedOut);
        EXPECT_LT(wallMs, 3000);
        EXPECT_TRUE(res.circuitBreakerTripped);
        EXPECT_TRUE(breaker.shouldSkip(hangPath, stamp.fileSize, stamp.lastWriteTime, GetTickCount64()));
    }

    breaker.clear();
}

TEST(IFilterIsolationTest, EncryptedOoxmlAndMalformedOrEncryptedPdfNeverLoadQueryDllInHost) {
    namespace cp = tools3000::service::content;
    using namespace tools3000_ifilter_isolation_test_helpers;

    auto& engine = cp::ContentSearchEngine::instance();
    cp::ContentTextCache::instance().clear();

    // 1. 伪装 OLE2 头的加密 .docx（内含 EncryptedPackage / EncryptionInfo）
    {
        const std::wstring encDocxPath = makeTempFilePath(L"EncryptedOoxml", L".docx");
        tools3000_content_search_test_helpers::TempFileDeleter guard{encDocxPath};
        const auto encBytes = buildSyntheticEncryptedOle2Ooxml();
        ASSERT_TRUE(writeBinaryFile(encDocxPath, encBytes.data(), encBytes.size()));

        std::vector<cp::ContentSnippet> snippets;
        EXPECT_FALSE(engine.searchFile(
            encDocxPath, std::vector<std::wstring>{L"EncryptedPackage"}, false, snippets, 3));
        EXPECT_TRUE(snippets.empty());
    }

    // 2. 含 /Encrypt 标记的加密 .pdf
    {
        const std::wstring encPdfPath = makeTempFilePath(L"EncryptedPdf", L".pdf");
        tools3000_content_search_test_helpers::TempFileDeleter guard{encPdfPath};
        const std::string encPdf =
            "%PDF-1.7\n"
            "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n"
            "2 0 obj << /Type /Pages /Kids [] /Count 0 >> endobj\n"
            "3 0 obj << /Filter /Standard /V 4 /R 4 /O <0011> /U <2233> /P -4 >> endobj\n"
            "trailer << /Root 1 0 R /Encrypt 3 0 R >>\n%%EOF\n";
        ASSERT_TRUE(writeBinaryFile(encPdfPath, encPdf.data(), encPdf.size()));

        std::vector<cp::ContentSnippet> snippets;
        EXPECT_FALSE(engine.searchFile(
            encPdfPath, std::vector<std::wstring>{L"SecretInvoice"}, false, snippets, 3));
        EXPECT_TRUE(snippets.empty());
    }

    // 3. 无 %PDF- 头的损坏/伪装 .pdf
    {
        const std::wstring badPdfPath = makeTempFilePath(L"CorruptPdf", L".pdf");
        tools3000_content_search_test_helpers::TempFileDeleter guard{badPdfPath};
        const std::string corruptBytes = "NOT_A_VALID_PDF_HEADER_CORRUPT_BINARY_PAYLOAD_1234567890";
        ASSERT_TRUE(writeBinaryFile(badPdfPath, corruptBytes.data(), corruptBytes.size()));

        std::vector<cp::ContentSnippet> snippets;
        EXPECT_FALSE(engine.searchFile(
            badPdfPath, std::vector<std::wstring>{L"CORRUPT"}, false, snippets, 3));
        EXPECT_TRUE(snippets.empty());
    }

    // 4. 强硬实证断言：整个测试进程主空间绝未加载 query.dll！
    EXPECT_EQ(GetModuleHandleW(L"query.dll"), nullptr);

    // 5. 零分配 SensitivePathGuard 边界匹配回归校验
    EXPECT_TRUE(tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\Alice\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Cookies"));
    EXPECT_TRUE(tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:/Users/Alice/AppData/Roaming/Microsoft/Protect"));
    EXPECT_FALSE(tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(
        L"C:\\Users\\Alice\\AppData\\Local\\Google\\Chrome\\User DataBackup\\notes.txt"));
}

TEST(IFilterIsolationTest, RealServiceBinaryWorkerEndToEndProtocolAndZeroHostQueryDll) {
    namespace cp = tools3000::service::content;
    using namespace tools3000_ifilter_isolation_test_helpers;

    // 仅当同目录存在已构建的 Tools3000_Service.exe 时执行真实 Worker 二进制端到端协议握手验证
    wchar_t selfPathBuf[MAX_PATH]{};
    const DWORD selfLen = GetModuleFileNameW(nullptr, selfPathBuf, MAX_PATH);
    ASSERT_GT(selfLen, 0u);
    const std::filesystem::path siblingService =
        std::filesystem::path(std::wstring(selfPathBuf, selfLen)).parent_path() / L"Tools3000_Service.exe";
    std::error_code ec;
    if (!std::filesystem::is_regular_file(siblingService, ec) || ec) {
        GTEST_SKIP() << "Sibling Tools3000_Service.exe not present next to test binary";
    }

    const std::wstring txtPath = makeTempFilePath(L"RealWorkerE2E", L".txt");
    tools3000_content_search_test_helpers::TempFileDeleter guard{txtPath};
    const std::string utf8Payload =
        "\xEF\xBB\xBF"
        "Issue540_Real_Tools3000_Service_IFilter_Worker_E2E_Token_2026\r\n"
        "中文端到端进程隔离文本提取验证\r\n";
    ASSERT_TRUE(writeBinaryFile(txtPath, utf8Payload.data(), utf8Payload.size()));

    HANDLE hTxt = CreateFileW(
        txtPath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    ASSERT_NE(hTxt, INVALID_HANDLE_VALUE);
    const cp::FileCacheStamp stamp = cp::queryFileCacheStampByHandle(hTxt);
    ASSERT_TRUE(stamp.valid);

    const cp::OutOfProcessIFilterResult res = cp::runOutOfProcessIFilterExtraction(
        hTxt, txtPath, L"txt", stamp.fileSize, stamp.lastWriteTime, {}, 2500u);
    CloseHandle(hTxt);

    // 真实 Tools3000_Service.exe --ifilter-worker 必须以 0 正常退出且通过 Windows 内置纯文本 IFilter 返回正文
    EXPECT_EQ(res.exitCode, 0u);
    EXPECT_FALSE(res.circuitBreakerTripped);
    EXPECT_EQ(res.outcome, cp::OutOfProcessIFilterOutcome::ExtractedOk);
    EXPECT_NE(res.extractedText.find(L"Issue540_Real_Tools3000_Service_IFilter_Worker_E2E_Token_2026"),
              std::wstring::npos);
    EXPECT_NE(res.extractedText.find(L"中文端到端进程隔离文本提取验证"),
              std::wstring::npos);

    // 铁律终检：即便是真实跑完端到端 COM IFilter 提取后，宿主进程依旧 0 加载 query.dll！
    EXPECT_EQ(GetModuleHandleW(L"query.dll"), nullptr);
}
