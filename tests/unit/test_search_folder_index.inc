// ─────────────────────────────────────────────────────────────────────────────
// test_search_folder_index.inc — Issue #363 网络盘 / UNC / 自定义目录索引全链路单测
// ─────────────────────────────────────────────────────────────────────────────

namespace {

std::filesystem::path makeTempFolderIndexTestDir(const wchar_t* tag) {
    const auto base = std::filesystem::temp_directory_path() /
        (std::wstring(L"t3k_fidx_test_") + tag + L"_" +
         std::to_wstring(GetCurrentProcessId()) + L"_" +
         std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(base, ec);
    return base;
}

bool waitUntilCondition(const std::function<bool()>& pred, int timeoutMs = 8000, int pollMs = 25) {
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
    while (std::chrono::steady_clock::now() < deadline) {
        if (pred()) return true;
        std::this_thread::sleep_for(std::chrono::milliseconds(pollMs));
    }
    return pred();
}

void writeSimpleTextFile(const std::filesystem::path& p, const std::string& content) {
    std::error_code ec;
    std::filesystem::create_directories(p.parent_path(), ec);
    std::ofstream ofs(p, std::ios::binary | std::ios::trunc);
    ofs.write(content.data(), static_cast<std::streamsize>(content.size()));
}

}  // namespace

TEST(VolumeMountPolicyFolderIndexTest, UncAndCustomFolderNormalizationAndVolumeKeys) {
    namespace vm = tools3000::common::volume_mount;

    // 1. UNC 路径规范化
    EXPECT_TRUE(vm::isUncPath(L"\\\\192.168.1.10\\Media"));
    EXPECT_TRUE(vm::isUncPath(L"//nas.local/share/sub"));
    EXPECT_TRUE(vm::isUncPath(L"\\\\?\\UNC\\Synology\\Photos"));
    EXPECT_FALSE(vm::isUncPath(L"\\\\?\\C:\\Work"));
    EXPECT_FALSE(vm::isUncPath(L"C:\\Work"));

    EXPECT_EQ(vm::normalizeFolderRoot(L"\\\\192.168.1.10\\Media"), L"\\\\192.168.1.10\\Media\\");
    EXPECT_EQ(vm::normalizeFolderRoot(L"//nas/share//movies/"), L"\\\\nas\\share\\movies\\");
    EXPECT_EQ(vm::normalizeFolderRoot(L"\\\\?\\UNC\\fnOS\\Docs\\2026"), L"\\\\fnOS\\Docs\\2026\\");
    EXPECT_EQ(vm::normalizeFolderRoot(L"z:"), L"Z:\\");
    EXPECT_EQ(vm::normalizeFolderRoot(L"d:/Projects//Tools3000/"), L"D:\\Projects\\Tools3000\\");

    // 拒绝非法路径：裸主机名、相对路径、目录遍历、裸 Volume GUID
    EXPECT_TRUE(vm::normalizeFolderRoot(L"\\\\onlyserver").empty());
    EXPECT_TRUE(vm::normalizeFolderRoot(L"\\\\onlyserver\\").empty());
    EXPECT_TRUE(vm::normalizeFolderRoot(L"relative\\path").empty());
    EXPECT_TRUE(vm::normalizeFolderRoot(L"D:\\Work\\..\\Secret").empty());
    EXPECT_TRUE(vm::normalizeFolderRoot(L"\\\\nas\\share\\..\\etc").empty());
    EXPECT_TRUE(vm::normalizeFolderRoot(L"\\\\?\\Volume{11111111-2222-3333-4444-555555555555}\\").empty());

    // 2. 展示路径与外部卷键唯一性及大小写无关
    EXPECT_EQ(vm::formatFolderDisplayPath(L"Z:\\"), L"Z:\\");
    EXPECT_EQ(vm::formatFolderDisplayPath(L"\\\\NAS\\Media\\"), L"\\\\NAS\\Media");
    EXPECT_EQ(vm::formatFolderDisplayPath(L"D:\\Work\\Sub\\"), L"D:\\Work\\Sub");

    EXPECT_EQ(vm::makeExternalFolderVolumeKey(L"Z:\\"), "ext:z:");
    EXPECT_EQ(vm::makeExternalFolderVolumeKey(L"z:"), "ext:z:");
    EXPECT_EQ(vm::makeExternalFolderVolumeKey(L"\\\\NAS\\Media\\"), "ext:\\\\nas\\media");
    EXPECT_EQ(vm::makeExternalFolderVolumeKey(L"//nas/MEDIA"), "ext:\\\\nas\\media");
    EXPECT_EQ(vm::makeExternalFolderVolumeKey(L"D:/Projects/"), "ext:d:\\projects");
    EXPECT_TRUE(vm::isExternalFolderVolumeKey("ext:z:"));
    EXPECT_FALSE(vm::isExternalFolderVolumeKey("C"));

    // 3. UNC 分段提取与父子包含判定
    const auto uncSegs = vm::splitMountRootSegments(L"\\\\NAS\\Media\\Movies\\");
    ASSERT_EQ(uncSegs.size(), 3u);
    EXPECT_EQ(uncSegs[0], L"NAS");
    EXPECT_EQ(uncSegs[1], L"Media");
    EXPECT_EQ(uncSegs[2], L"Movies");

    std::wstring server, share;
    EXPECT_TRUE(vm::extractUncServerAndShare(L"\\\\192.168.1.10\\Media\\4K\\", server, share));
    EXPECT_EQ(server, L"192.168.1.10");
    EXPECT_EQ(share, L"Media");

    EXPECT_TRUE(vm::isPathWithinRoot(L"D:\\Projects\\App\\", L"D:\\"));
    EXPECT_TRUE(vm::isPathWithinRoot(L"d:\\projects\\app\\", L"D:\\Projects\\"));
    EXPECT_FALSE(vm::isPathWithinRoot(L"Z:\\Movies\\", L"D:\\"));
}

TEST(FolderIndexStoreTest, BinarySnapshotRoundTripAndTamperRejection) {
    namespace fi = tools3000::service::folder_index;

    const auto tmpDir = makeTempFolderIndexTestDir(L"snap");
    struct DirCleanup {
        std::filesystem::path p;
        ~DirCleanup() {
            std::error_code ec;
            std::filesystem::remove_all(p, ec);
        }
    } cleanup{tmpDir};

    const auto snapFile = fi::snapshotPathForFolder(tmpDir, "ext:\\\\nas01\\media");

    fi::ExternalFolderSnapshot src{};
    src.folderId = "nas-media-01";
    src.rootPath = L"\\\\NAS01\\Media\\";
    src.displayLabel = L"群晖影音库";
    src.remoteUnc = L"\\\\NAS01\\Media";
    src.isNetworkDrive = true;
    src.lastSyncEpochSec = 1790000123ULL;
    src.records = {
        fi::ExternalFolderRecord{1, 0, L"电影", true, FILE_ATTRIBUTE_DIRECTORY, 0, 1000, 2000},
        fi::ExternalFolderRecord{2, 1, L"流浪地球4K.mkv", false, FILE_ATTRIBUTE_ARCHIVE, 9ULL * 1024ULL * 1024ULL * 1024ULL, 1001, 2001},
        fi::ExternalFolderRecord{3, 0, L"财务报表_2026.xlsx", false, FILE_ATTRIBUTE_ARCHIVE, 65536ULL, 1002, 2002},
    };

    ASSERT_TRUE(fi::saveFolderSnapshot(snapFile, src));
    ASSERT_TRUE(std::filesystem::exists(snapFile));

    fi::ExternalFolderSnapshot loaded{};
    ASSERT_TRUE(fi::loadFolderSnapshot(snapFile, loaded));
    EXPECT_EQ(loaded.folderId, src.folderId);
    EXPECT_EQ(loaded.rootPath, src.rootPath);
    EXPECT_EQ(loaded.displayLabel, src.displayLabel);
    EXPECT_EQ(loaded.remoteUnc, src.remoteUnc);
    EXPECT_TRUE(loaded.isNetworkDrive);
    EXPECT_EQ(loaded.lastSyncEpochSec, src.lastSyncEpochSec);
    ASSERT_EQ(loaded.records.size(), 3u);
    EXPECT_EQ(loaded.records[1].fileName, L"流浪地球4K.mkv");
    EXPECT_EQ(loaded.records[1].fileSize, 9ULL * 1024ULL * 1024ULL * 1024ULL);

    // 篡改载荷任一字节 -> 双重校验和必须拒绝加载
    {
        std::fstream fs(snapFile, std::ios::in | std::ios::out | std::ios::binary);
        ASSERT_TRUE(fs.is_open());
        fs.seekp(70, std::ios::beg);
        char b = 0;
        fs.read(&b, 1);
        b ^= 0x5A;
        fs.seekp(70, std::ios::beg);
        fs.write(&b, 1);
        fs.flush();
    }
    fi::ExternalFolderSnapshot tampered{};
    EXPECT_FALSE(fi::loadFolderSnapshot(snapFile, tampered));

    EXPECT_TRUE(fi::deleteFolderSnapshot(snapFile));
    EXPECT_FALSE(std::filesystem::exists(snapFile));
}

TEST(MftParserExternalFolderTest, UncAndMappedDriveSearchViewportOfflineRetentionAndContentSkip) {
    // 1. UNC 外部卷测试（完全无需该 UNC 真实在线，直接验证零网络 I/O）
    MftParser uncParser;
    MftParser::ExternalFolderDescriptor uncDesc{};
    uncDesc.folderId = "ext:\\\\nas01\\media";
    uncDesc.rootPath = L"\\\\NAS01\\Media\\";
    uncDesc.displayLabel = L"NAS 影音";
    uncDesc.remoteUnc = L"\\\\NAS01\\Media";
    uncDesc.isNetworkDrive = true;
    uncDesc.online = true;
    uncDesc.lastSyncEpochSec = 1790001000ULL;

    ASSERT_TRUE(uncParser.InitializeExternalFolder(uncDesc));
    EXPECT_TRUE(uncParser.isExternalFolderVolume());
    EXPECT_TRUE(uncParser.isNetworkVolume());
    EXPECT_EQ(uncParser.getDriveLetter(), 0);
    EXPECT_EQ(uncParser.getVolumeKey(), "ext:\\\\nas01\\media");

    std::vector<FileRecordInit> recs;
    recs.push_back(FileRecordInit{1, 0, L"电影", true, FILE_ATTRIBUTE_DIRECTORY, 0, 100, 200});
    recs.push_back(FileRecordInit{2, 1, L"流浪地球.mkv", false, FILE_ATTRIBUTE_ARCHIVE, 5ULL * 1024ULL * 1024ULL * 1024ULL, 101, 201});
    recs.push_back(FileRecordInit{3, 0, L"readme.txt", false, FILE_ATTRIBUTE_ARCHIVE, 1280ULL, 102, 202});
    ASSERT_TRUE(uncParser.replaceExternalRecords(std::move(recs), /*online=*/true, 1790001000ULL));
    EXPECT_TRUE(uncParser.isReadyForQuery());
    EXPECT_EQ(uncParser.getFileCount(), 3u);

    // 拼音首字母 + ext: + path: 检索 + 完整 UNC 路径物化
    SearchParseOptions parseOpts{};
    parseOpts.pinyinEnabled = true;
    auto pyHits = uncParser.Search(L"lldq ext:mkv", 20, {}, {}, parseOpts);
    ASSERT_EQ(pyHits.size(), 1u);
    EXPECT_EQ(pyHits[0].fullPath, L"\\\\NAS01\\Media\\电影\\流浪地球.mkv");
    EXPECT_EQ(pyHits[0].fileSize, 5ULL * 1024ULL * 1024ULL * 1024ULL);

    // 虚拟视口收集与物化（绝不因文件不在线被剔除或触发网络 stat）
    std::vector<ViewportSlotHit> vpHits;
    uncParser.CollectViewportSlots(0, L"size:>1gb", {}, {}, parseOpts, vpHits);
    ASSERT_EQ(vpHits.size(), 1u);
    auto materialized = uncParser.MaterializeViewportSlice({vpHits[0].slotIdx}, /*hydrateMissingMetadata=*/true);
    ASSERT_EQ(materialized.size(), 1u);
    EXPECT_EQ(materialized[0].fullPath, L"\\\\NAS01\\Media\\电影\\流浪地球.mkv");
    EXPECT_EQ(materialized[0].fileSize, 5ULL * 1024ULL * 1024ULL * 1024ULL);

    // 增量 Delta 更新（新增 + 删除 + 重命名）
    std::vector<uint64_t> delIds = {3};
    std::vector<FileRecordInit> upserts = {
        FileRecordInit{4, 1, L"三体剧集.mp4", false, FILE_ATTRIBUTE_ARCHIVE, 2048000ULL, 105, 205}
    };
    EXPECT_EQ(uncParser.applyExternalDelta(delIds, upserts, true, 1790002000ULL), 2u);
    EXPECT_EQ(uncParser.getFileCount(), 3u);
    EXPECT_TRUE(uncParser.Search(L"readme.txt", 10).empty());
    auto newHits = uncParser.Search(L"三体", 10);
    ASSERT_EQ(newHits.size(), 1u);
    EXPECT_EQ(newHits[0].fullPath, L"\\\\NAS01\\Media\\电影\\三体剧集.mp4");

    // 切换离线缓存态：绝不清空索引，依然秒搜命中！
    uncParser.setExternalOnlineState(/*online=*/false, 1790002000ULL, "offline_cached", 3, "network_disconnected");
    EXPECT_FALSE(uncParser.isExternalOnline());
    EXPECT_EQ(uncParser.getExternalPhase(), "offline_cached");
    EXPECT_EQ(uncParser.getFileCount(), 3u);
    EXPECT_EQ(uncParser.Search(L"三体", 10).size(), 1u);

    // 全文内容搜索防护：未指定路径时跳过外部卷，显式指定 UNC 路径时放行
    {
        const SearchExpression genericContentExpr = SearchExpression::parse(L"content:hello");
        auto skipped = uncParser.CollectContentCandidates(genericContentExpr);
        EXPECT_TRUE(skipped.empty());

        // 重新插入一个 txt 文件用于显式路径内容候选校验
        uncParser.applyExternalDelta({}, {FileRecordInit{5, 0, L"notes.txt", false, FILE_ATTRIBUTE_ARCHIVE, 512ULL, 110, 210}}, true, 1790002100ULL);
        const SearchExpression targetedExpr = SearchExpression::parse(L"\\\\nas01\\media\\ notes");
        auto targeted = uncParser.CollectContentCandidates(targetedExpr);
        EXPECT_EQ(targeted.size(), 1u);
    }

    // 2. 映射网络盘 Z:\ 校验 drive 过滤与 DatabaseManager 隔离
    MftParser mappedParser;
    MftParser::ExternalFolderDescriptor mapDesc{};
    mapDesc.folderId = "ext:z:";
    mapDesc.rootPath = L"Z:\\";
    mapDesc.displayLabel = L"WorkShare (Z:)";
    mapDesc.remoteUnc = L"\\\\NAS01\\Work";
    mapDesc.isNetworkDrive = true;
    mapDesc.online = true;
    ASSERT_TRUE(mappedParser.InitializeExternalFolder(mapDesc));
    EXPECT_EQ(mappedParser.getDriveLetter(), 'Z');
    ASSERT_TRUE(mappedParser.replaceExternalRecords(
        {FileRecordInit{10, 0, L"invoice_2026.pdf", false, FILE_ATTRIBUTE_ARCHIVE, 4096ULL, 300, 400}},
        true, 1790003000ULL));

    auto zHits = mappedParser.Search(L"z: invoice", 10);
    ASSERT_EQ(zHits.size(), 1u);
    EXPECT_EQ(zHits[0].fullPath, L"Z:\\invoice_2026.pdf");
    EXPECT_TRUE(mappedParser.Search(L"c: invoice", 10).empty());

    // 验证 DatabaseManager::saveSnapshot 忽略外部文件夹卷（不写入 EASYDB03）
    const auto dbTmpDir = makeTempFolderIndexTestDir(L"dbiso");
    struct DbDirCleanup {
        std::filesystem::path p;
        ~DbDirCleanup() {
            std::error_code ec;
            std::filesystem::remove_all(p, ec);
        }
    } dbCleanup{dbTmpDir};
    auto& dbMgr = tools3000::service::db::DatabaseManager::instance();
    const std::wstring prevDbPath = dbMgr.getDbPath();
    dbMgr.init((dbTmpDir / L"test_iso.db").wstring());
    std::vector<MftParser*> onlyExternal = {&uncParser, &mappedParser};
    EXPECT_FALSE(dbMgr.saveSnapshot(onlyExternal));
    EXPECT_FALSE(std::filesystem::exists(dbTmpDir / L"test_iso.db"));
    dbMgr.init(prevDbPath);
}

TEST(UserFolderIndexWorkerTest, DemandStartRealTimeWatchDisconnectRetentionAndColdOfflineRestore) {
    namespace vm = tools3000::common::volume_mount;
    namespace fi = tools3000::service::folder_index;
    using namespace tools3000::search;

    const auto rootDir = makeTempFolderIndexTestDir(L"worker_root");
    const auto snapDir = makeTempFolderIndexTestDir(L"worker_snap");
    struct CleanupBoth {
        std::filesystem::path a;
        std::filesystem::path b;
        ~CleanupBoth() {
            std::error_code ec;
            std::filesystem::remove_all(a, ec);
            std::filesystem::remove_all(b, ec);
        }
    } cleanup{rootDir, snapDir};

    // 准备初始测试目录与文件
    writeSimpleTextFile(rootDir / L"alpha.txt", "hello world");
    writeSimpleTextFile(rootDir / L"sub" / L"测试文档.md", "# Tools3000");

    // 内存模拟 Service 侧接收器：直接对接真实 MftParser，并严格校验每帧 < PipeProtocol::MaxRequestBytes
    struct MockServiceEndpoint {
        std::mutex mtx;
        MftParser parser;
        bool initialized = false;
        std::vector<FileRecordInit> staging;
        size_t maxFrameBytesSeen = 0;
        size_t pipeCallCount = 0;

        bool handle(const nlohmann::json& req, nlohmann::json& resp) {
            const std::string serialized = req.dump();
            std::lock_guard<std::mutex> lk(mtx);
            ++pipeCallCount;
            if (serialized.size() > maxFrameBytesSeen) {
                maxFrameBytesSeen = serialized.size();
            }
            // 红线断言：任意单帧严格小于 1 MiB MaxRequestBytes
            if (serialized.size() >= tools3000::service::pipe::MaxRequestBytes) {
                resp = {{"success", false}, {"error", "frame exceeds MaxRequestBytes"}};
                return false;
            }
            const std::string act = req.value("action", std::string{});
            auto decodeRow = [](const nlohmann::json& row) -> FileRecordInit {
                FileRecordInit rec{};
                rec.fileReferenceNumber = row[0].get<uint64_t>();
                rec.parentFileReferenceNumber = row[1].get<uint64_t>();
                rec.fileName = vm::utf8ToWide(row[2].get<std::string>());
                rec.isDirectory = row[3].get<int>() != 0;
                rec.fileAttributes = row[4].get<uint32_t>();
                rec.fileSize = rec.isDirectory ? 0ULL : row[5].get<uint64_t>();
                rec.creationTime = row[6].get<uint64_t>();
                rec.lastWriteTime = row[7].get<uint64_t>();
                return rec;
            };

            if (act == "folderIndexBegin") {
                if (!initialized) {
                    MftParser::ExternalFolderDescriptor d{};
                    d.folderId = req.value("folderId", std::string{});
                    d.rootPath = vm::utf8ToWide(req.value("rootPath", std::string{}));
                    d.displayLabel = vm::utf8ToWide(req.value("displayLabel", std::string{}));
                    d.isNetworkDrive = req.value("isNetworkDrive", false);
                    d.online = req.value("online", true);
                    initialized = parser.InitializeExternalFolder(d);
                }
                staging.clear();
                resp = {{"success", initialized}};
                return initialized;
            }
            if (act == "folderIndexChunk") {
                for (const auto& row : req["records"]) {
                    staging.push_back(decodeRow(row));
                }
                resp = {{"success", true}};
                return true;
            }
            if (act == "folderIndexCommit") {
                const bool ok = parser.replaceExternalRecords(
                    std::move(staging), req.value("online", true), req.value("lastSyncEpochSec", uint64_t{0}));
                resp = {{"success", ok}, {"fileCount", parser.getFileCount()}};
                return ok;
            }
            if (act == "folderIndexDelta") {
                std::vector<uint64_t> dels;
                for (const auto& v : req["deletes"]) dels.push_back(v.get<uint64_t>());
                std::vector<FileRecordInit> ups;
                for (const auto& row : req["upserts"]) ups.push_back(decodeRow(row));
                parser.applyExternalDelta(dels, ups, req.value("online", true), req.value("lastSyncEpochSec", uint64_t{0}));
                resp = {{"success", true}, {"fileCount", parser.getFileCount()}};
                return true;
            }
            if (act == "folderIndexSetState") {
                if (initialized) {
                    parser.setExternalOnlineState(
                        req.value("online", false),
                        req.value("lastSyncEpochSec", uint64_t{0}),
                        req.value("phase", std::string{}),
                        req.value("scannedCount", uint64_t{0}),
                        req.value("lastError", std::string{}));
                }
                resp = {{"success", true}};
                return true;
            }
            if (act == "folderIndexRemove") {
                resp = {{"success", true}};
                return true;
            }
            resp = {{"success", true}};
            return true;
        }
    };

    MockServiceEndpoint mockSvc;
    std::atomic<bool> simulatedOnline{true};

    IndexedFolderConfig cfg{};
    cfg.id = "test-nas-folder";
    cfg.path = vm::normalizeFolderRoot(rootDir.wstring());
    cfg.displayLabel = L"SimulatedNAS";
    cfg.isNetworkDrive = true;
    cfg.enabled = true;
    cfg.monitorChanges = true;
    cfg.rescanIntervalMinutes = 360;

    // 1. DEMAND_START 验证：仅 setConfigs 绝不唤醒服务、绝不发管道请求
    UserFolderIndexWorker worker;
    worker.setSnapshotDirectory(snapDir);
    worker.setTimingsForTesting(/*debounceMs=*/80u, /*reconnectBackoffMs=*/{60u, 120u, 240u}, /*snapshotFlushDebounceMs=*/80u);
    worker.setReachabilityProbe([&](const std::wstring&, std::string& outErr) {
        if (simulatedOnline.load(std::memory_order_acquire)) {
            outErr.clear();
            return true;
        }
        outErr = "simulated_nas_offline";
        return false;
    });
    worker.setConfigs({cfg}, false);
    EXPECT_FALSE(worker.isActive());
    EXPECT_EQ(mockSvc.pipeCallCount, 0u);

    // 2. 激活扫描并同步至模拟 Service
    worker.activate([&](const nlohmann::json& req, nlohmann::json& resp) {
        return mockSvc.handle(req, resp);
    });
    ASSERT_TRUE(waitUntilCondition([&]() {
        const auto sts = worker.getStatuses();
        return !sts.empty() && sts[0].phase == "watching" && sts[0].fileCount >= 3;
    }));
    EXPECT_LT(mockSvc.maxFrameBytesSeen, tools3000::service::pipe::MaxRequestBytes);
    EXPECT_EQ(mockSvc.parser.Search(L"alpha.txt", 10).size(), 1u);
    EXPECT_EQ(mockSvc.parser.Search(L"测试文档", 10).size(), 1u);

    // 3. 实时 ReadDirectoryChangesW 监听：新建、重命名、删除
    writeSimpleTextFile(rootDir / L"live_added.txt", "realtime");
    ASSERT_TRUE(waitUntilCondition([&]() {
        return mockSvc.parser.Search(L"live_added.txt", 10).size() == 1u;
    }));

    std::error_code ec;
    std::filesystem::rename(rootDir / L"live_added.txt", rootDir / L"live_renamed.txt", ec);
    ASSERT_FALSE(ec);
    ASSERT_TRUE(waitUntilCondition([&]() {
        return mockSvc.parser.Search(L"live_renamed.txt", 10).size() == 1u &&
               mockSvc.parser.Search(L"live_added.txt", 10).empty();
    }));

    std::filesystem::remove(rootDir / L"alpha.txt", ec);
    ASSERT_FALSE(ec);
    ASSERT_TRUE(waitUntilCondition([&]() {
        return mockSvc.parser.Search(L"alpha.txt", 10).empty();
    }));

    // 4. 模拟断网：状态切换 offline_cached，已有索引绝不清空！
    simulatedOnline.store(false, std::memory_order_release);
    worker.notifyDeviceChange();
    ASSERT_TRUE(waitUntilCondition([&]() {
        const auto sts = worker.getStatuses();
        return !sts.empty() && sts[0].phase == "offline_cached" && !sts[0].online;
    }));
    EXPECT_EQ(mockSvc.parser.Search(L"live_renamed.txt", 10).size(), 1u);
    EXPECT_EQ(mockSvc.parser.Search(L"测试文档", 10).size(), 1u);

    // 5. 断网期间 NAS 侧新增文件 -> 恢复网络 -> 自动重连校准补齐！
    writeSimpleTextFile(rootDir / L"added_while_offline.txt", "back online");
    simulatedOnline.store(true, std::memory_order_release);
    worker.notifyDeviceChange();
    ASSERT_TRUE(waitUntilCondition([&]() {
        const auto sts = worker.getStatuses();
        return !sts.empty() && sts[0].phase == "watching" && sts[0].online &&
               mockSvc.parser.Search(L"added_while_offline.txt", 10).size() == 1u;
    }));
    worker.shutdown();

    // 6. 冷启动离线缓存秒恢复：在 NAS 全程离线的状态下启动新 Worker，必须从 .t3kfidx 恢复全部索引！
    MockServiceEndpoint coldSvc;
    simulatedOnline.store(false, std::memory_order_release);
    UserFolderIndexWorker coldWorker;
    coldWorker.setSnapshotDirectory(snapDir);
    coldWorker.setTimingsForTesting(50u, {100u, 200u}, 100u);
    coldWorker.setReachabilityProbe([&](const std::wstring&, std::string& outErr) {
        outErr = "nas_powered_off";
        return false;
    });
    coldWorker.setConfigs({cfg}, false);
    coldWorker.activate([&](const nlohmann::json& req, nlohmann::json& resp) {
        return coldSvc.handle(req, resp);
    });
    ASSERT_TRUE(waitUntilCondition([&]() {
        const auto sts = coldWorker.getStatuses();
        return !sts.empty() && sts[0].phase == "offline_cached" && sts[0].hasCachedIndex &&
               coldSvc.parser.Search(L"added_while_offline.txt", 10).size() == 1u;
    }));
    EXPECT_FALSE(coldSvc.parser.isExternalOnline());
    EXPECT_EQ(coldSvc.parser.Search(L"live_renamed.txt", 10).size(), 1u);
    coldWorker.shutdown();
}
