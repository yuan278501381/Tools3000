// ─────────────────────────────────────────────────────────────────────────────
// test_industry_preview.inc — 工程制图与设计格式空格快速预览引擎单元测试套件
// 覆盖:
//   1. Illustrator (.ai / .eps) 跳过 PostScript 包装头与尾注无锁多页 PDF 光栅化
//   2. Photoshop (.psd / .psb) PackBits RLE & Raw 合成图解码、CMYK 还原与 0x040C 缩略图回退
//   3. CorelDRAW (.cdr) 新版 ZIP 多页预览与老版 RIFF DISP 裸 DIB 位图自动补齐头提取
//   4. AutoCAD / 天正 (.dwg) AC1032/AC1018 Sentinel 快照直提与 SolidWorks (.sldprt) 最大 PNG 提取
//   5. AutoCAD (.dxf) GBK 中文图层名、几何图元、凸度圆弧与 MTEXT 控制符清洗
//   6. 三维网格 (.stl Binary/ASCII & .obj 四边形/负索引) 归一化、包围盒尺寸与均匀步进采样
// ─────────────────────────────────────────────────────────────────────────────

namespace industry_preview_test {

void appendBe16(std::vector<uint8_t>& buf, uint16_t v) {
    buf.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
    buf.push_back(static_cast<uint8_t>(v & 0xFFu));
}

void appendBe32(std::vector<uint8_t>& buf, uint32_t v) {
    buf.push_back(static_cast<uint8_t>((v >> 24) & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 16) & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
    buf.push_back(static_cast<uint8_t>(v & 0xFFu));
}

void appendLe16(std::vector<uint8_t>& buf, uint16_t v) {
    buf.push_back(static_cast<uint8_t>(v & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
}

void appendLe32(std::vector<uint8_t>& buf, uint32_t v) {
    buf.push_back(static_cast<uint8_t>(v & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 8) & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 16) & 0xFFu));
    buf.push_back(static_cast<uint8_t>((v >> 24) & 0xFFu));
}

void appendFloatLe(std::vector<uint8_t>& buf, float f) {
    uint8_t raw[4]{};
    std::memcpy(raw, &f, 4);
    buf.insert(buf.end(), raw, raw + 4);
}

std::vector<uint8_t> makeTinyValidPng(uint32_t w, uint32_t h, uint8_t r, uint8_t g, uint8_t b) {
    std::vector<uint8_t> rawScan((1u + static_cast<size_t>(w) * 4u) * h, 0);
    for (uint32_t y = 0; y < h; ++y) {
        uint8_t* row = rawScan.data() + static_cast<size_t>(y) * (1u + w * 4u);
        row[0] = 0; // Filter None
        for (uint32_t x = 0; x < w; ++x) {
            row[1 + x * 4 + 0] = r;
            row[1 + x * 4 + 1] = g;
            row[1 + x * 4 + 2] = b;
            row[1 + x * 4 + 3] = 255;
        }
    }
    uLongf compLen = compressBound(static_cast<uLong>(rawScan.size()));
    std::vector<uint8_t> comp(compLen);
    compress2(comp.data(), &compLen, rawScan.data(), static_cast<uLong>(rawScan.size()), Z_BEST_SPEED);
    comp.resize(compLen);

    std::vector<uint8_t> png = {0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A};
    auto writeChunk = [&](const char type[4], const uint8_t* data, size_t len) {
        appendBe32(png, static_cast<uint32_t>(len));
        const size_t tPos = png.size();
        png.insert(png.end(), reinterpret_cast<const uint8_t*>(type), reinterpret_cast<const uint8_t*>(type) + 4);
        if (data && len > 0) png.insert(png.end(), data, data + len);
        uLong c = crc32(0L, Z_NULL, 0);
        c = crc32(c, png.data() + tPos, static_cast<uInt>(4 + len));
        appendBe32(png, static_cast<uint32_t>(c));
    };

    uint8_t ihdr[13]{};
    ihdr[0] = static_cast<uint8_t>((w >> 24) & 0xFFu);
    ihdr[1] = static_cast<uint8_t>((w >> 16) & 0xFFu);
    ihdr[2] = static_cast<uint8_t>((w >> 8) & 0xFFu);
    ihdr[3] = static_cast<uint8_t>(w & 0xFFu);
    ihdr[4] = static_cast<uint8_t>((h >> 24) & 0xFFu);
    ihdr[5] = static_cast<uint8_t>((h >> 16) & 0xFFu);
    ihdr[6] = static_cast<uint8_t>((h >> 8) & 0xFFu);
    ihdr[7] = static_cast<uint8_t>(h & 0xFFu);
    ihdr[8] = 8;
    ihdr[9] = 6;
    writeChunk("IHDR", ihdr, sizeof(ihdr));
    writeChunk("IDAT", comp.data(), comp.size());
    writeChunk("IEND", nullptr, 0);
    return png;
}

std::vector<uint8_t> makeBare24BitDib(uint32_t w, uint32_t h, uint8_t r, uint8_t g, uint8_t b) {
    const size_t rowStride = ((static_cast<size_t>(w) * 24u + 31u) / 32u) * 4u;
    std::vector<uint8_t> dib;
    dib.reserve(40u + rowStride * h);
    appendLe32(dib, 40u); // biSize
    appendLe32(dib, w);
    appendLe32(dib, h);
    appendLe16(dib, 1u);  // biPlanes
    appendLe16(dib, 24u); // biBitCount
    appendLe32(dib, 0u);  // BI_RGB
    appendLe32(dib, static_cast<uint32_t>(rowStride * h));
    appendLe32(dib, 2835u);
    appendLe32(dib, 2835u);
    appendLe32(dib, 0u);
    appendLe32(dib, 0u);

    std::vector<uint8_t> row(rowStride, 0);
    for (uint32_t x = 0; x < w; ++x) {
        row[x * 3 + 0] = b;
        row[x * 3 + 1] = g;
        row[x * 3 + 2] = r;
    }
    for (uint32_t y = 0; y < h; ++y) {
        dib.insert(dib.end(), row.begin(), row.end());
    }
    return dib;
}

void writeBinaryZipArchive(
    const std::filesystem::path& zipPath,
    const std::vector<std::pair<std::string, std::vector<uint8_t>>>& entries) {
    struct CdRec {
        std::string name;
        uint32_t crc;
        uint32_t compLen;
        uint32_t uncompLen;
        uint32_t localOff;
    };
    std::vector<uint8_t> out;
    std::vector<CdRec> cds;

    for (const auto& [name, data] : entries) {
        const uint32_t localOff = static_cast<uint32_t>(out.size());
        const uint32_t crc = static_cast<uint32_t>(
            crc32(0L, data.data(), static_cast<uInt>(data.size())));

        std::vector<uint8_t> compBuf(data.size() + 64u);
        z_stream zs{};
        deflateInit2(&zs, Z_DEFAULT_COMPRESSION, Z_DEFLATED, -MAX_WBITS, 8, Z_DEFAULT_STRATEGY);
        zs.next_in = const_cast<Bytef*>(data.data());
        zs.avail_in = static_cast<uInt>(data.size());
        zs.next_out = compBuf.data();
        zs.avail_out = static_cast<uInt>(compBuf.size());
        deflate(&zs, Z_FINISH);
        const uint32_t compLen = static_cast<uint32_t>(zs.total_out);
        deflateEnd(&zs);

        appendLe32(out, 0x04034b50u);
        appendLe16(out, 20u);
        appendLe16(out, 0u);
        appendLe16(out, 8u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe32(out, crc);
        appendLe32(out, compLen);
        appendLe32(out, static_cast<uint32_t>(data.size()));
        appendLe16(out, static_cast<uint16_t>(name.size()));
        appendLe16(out, 0u);
        out.insert(out.end(), name.begin(), name.end());
        out.insert(out.end(), compBuf.begin(), compBuf.begin() + compLen);

        cds.push_back({name, crc, compLen, static_cast<uint32_t>(data.size()), localOff});
    }

    const uint32_t cdOff = static_cast<uint32_t>(out.size());
    for (const auto& c : cds) {
        appendLe32(out, 0x02014b50u);
        appendLe16(out, 20u);
        appendLe16(out, 20u);
        appendLe16(out, 0u);
        appendLe16(out, 8u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe32(out, c.crc);
        appendLe32(out, c.compLen);
        appendLe32(out, c.uncompLen);
        appendLe16(out, static_cast<uint16_t>(c.name.size()));
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe32(out, 0u);
        appendLe32(out, c.localOff);
        out.insert(out.end(), c.name.begin(), c.name.end());
    }
    const uint32_t cdLen = static_cast<uint32_t>(out.size()) - cdOff;
    appendLe32(out, 0x06054b50u);
    appendLe16(out, 0u);
    appendLe16(out, 0u);
    appendLe16(out, static_cast<uint16_t>(cds.size()));
    appendLe16(out, static_cast<uint16_t>(cds.size()));
    appendLe32(out, cdLen);
    appendLe32(out, cdOff);
    appendLe16(out, 0u);

    std::ofstream f(zipPath, std::ios::binary | std::ios::trunc);
    f.write(reinterpret_cast<const char*>(out.data()), static_cast<std::streamsize>(out.size()));
}

std::string buildSinglePagePdfBytes() {
    std::string pdf = "%PDF-1.5\n";
    std::vector<size_t> offsets(5, 0);
    offsets[1] = pdf.size();
    pdf += "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
    offsets[2] = pdf.size();
    pdf += "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";
    offsets[3] = pdf.size();
    pdf += "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Contents 4 0 R >>\nendobj\n";
    const std::string body = "0.85 0.22 0.22 rg 40 40 320 220 re f\n";
    offsets[4] = pdf.size();
    pdf += "4 0 obj\n<< /Length " + std::to_string(body.size()) + " >>\nstream\n" + body + "endstream\nendobj\n";
    const size_t xrefPos = pdf.size();
    pdf += "xref\n0 5\n0000000000 65535 f \n";
    for (size_t i = 1; i <= 4; ++i) {
        char line[32]{};
        std::snprintf(line, sizeof(line), "%010zu 00000 n \n", offsets[i]);
        pdf += line;
    }
    pdf += "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n" + std::to_string(xrefPos) + "\n%%EOF\n";
    return pdf;
}

void writeAllBytes(const std::filesystem::path& p, const void* data, size_t len) {
    std::ofstream f(p, std::ios::binary | std::ios::trunc);
    f.write(reinterpret_cast<const char*>(data), static_cast<std::streamsize>(len));
}

} // namespace industry_preview_test

TEST(IndustryPreviewTest, ExtractsAiAndEpsEmbeddedPdfPagesZeroLock) {
    using tools3000::core::OfficeAndPdfPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_IndustryAi_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // Wrap a valid PDF stream inside a PostScript / Illustrator header and trailer
    const std::string psPrefix =
        "%!PS-Adobe-3.1 EPSF-3.0\n"
        "%%Creator: Adobe Illustrator(R) 28.0\n"
        "%%BoundingBox: 0 0 400 300\n"
        "%AI9_PrivateDataBegin\n";
    const std::string pdfCore = industry_preview_test::buildSinglePagePdfBytes();
    const std::string psSuffix(1500, '%'); // Large trailing PS comment block after %%EOF
    const std::string fullEps = psPrefix + pdfCore + "\n" + psSuffix + "\n%%Trailer\n";

    const auto aiPath = tempDir / L"brand_guideline.ai";
    industry_preview_test::writeAllBytes(aiPath, fullEps.data(), fullEps.size());

    const auto aiRes = OfficeAndPdfPreview::renderAiOrEpsPreviewPages(aiPath.wstring(), 4, 800);
    EXPECT_TRUE(aiRes.ok);
    EXPECT_FALSE(aiRes.passwordProtected);
    EXPECT_EQ(aiRes.totalPageCount, 1u);
    ASSERT_EQ(aiRes.pageDataUris.size(), 1u);
    EXPECT_EQ(aiRes.pageDataUris[0].rfind("data:image/png;base64,", 0), 0u);

    // Zero file lock check: immediate removal must succeed
    EXPECT_TRUE(std::filesystem::remove(aiPath, ec));
    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, DecodesPsdPackBitsRleCompositeAndResource040CFallback) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_IndustryPsd_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 1. Construct 8BPS Version 1 PSD (32x24, RGB 8-bit, 3 layers, PackBits RLE Compression = 1)
    std::vector<uint8_t> psd = {'8', 'B', 'P', 'S'};
    industry_preview_test::appendBe16(psd, 1u); // Version 1 PSD
    psd.insert(psd.end(), 6, 0);                // Reserved
    industry_preview_test::appendBe16(psd, 3u); // 3 channels (RGB)
    industry_preview_test::appendBe32(psd, 24u); // Height = 24
    industry_preview_test::appendBe32(psd, 32u); // Width = 32
    industry_preview_test::appendBe16(psd, 8u);  // 8-bit depth
    industry_preview_test::appendBe16(psd, 3u);  // ColorMode = RGB (3)

    industry_preview_test::appendBe32(psd, 0u); // Section 2: Color Mode Data empty
    industry_preview_test::appendBe32(psd, 0u); // Section 3: Image Resources empty

    // Section 4: Layer and Mask Info (6 bytes: layerInfoLen=2, layerCount=3)
    industry_preview_test::appendBe32(psd, 6u);
    industry_preview_test::appendBe32(psd, 2u);
    industry_preview_test::appendBe16(psd, 3u);

    // Section 5: Image Data (Compression = 1 PackBits RLE)
    // Each row of 32 identical pixels encodes in PackBits as 2 bytes: [hdr = -31 (0xE1), value]
    industry_preview_test::appendBe16(psd, 1u);
    for (int ch = 0; ch < 3; ++ch) {
        for (int y = 0; y < 24; ++y) {
            industry_preview_test::appendBe16(psd, 2u); // 2 compressed bytes per scanline
        }
    }
    const uint8_t channelVals[3] = {230u, 90u, 45u};
    for (int ch = 0; ch < 3; ++ch) {
        for (int y = 0; y < 24; ++y) {
            psd.push_back(static_cast<uint8_t>(static_cast<int8_t>(-31))); // Repeat 1 - (-31) = 32 times
            psd.push_back(channelVals[ch]);
        }
    }

    const auto psdPath = tempDir / L"poster_design.psd";
    industry_preview_test::writeAllBytes(psdPath, psd.data(), psd.size());

    const auto res = DesignAndCadPreview::extractPsdPreview(psdPath.wstring(), 2560, false);
    ASSERT_TRUE(res.ok);
    EXPECT_FALSE(res.isSnapshot);
    EXPECT_EQ(res.width, 32u);
    EXPECT_EQ(res.height, 24u);
    EXPECT_EQ(res.layerCount, 3u);
    EXPECT_NE(res.metaSummary.find("32×24 · RGB/8 · 3 layers"), std::string::npos);
    EXPECT_EQ(res.dataUri.rfind("data:image/png;base64,", 0), 0u);
    EXPECT_TRUE(std::filesystem::remove(psdPath, ec));

    // 2. Construct PSD with ZIP compression (2) that falls back to Section 3 Resource 0x040C RawRGB thumbnail
    std::vector<uint8_t> psdZip = {'8', 'B', 'P', 'S'};
    industry_preview_test::appendBe16(psdZip, 1u);
    psdZip.insert(psdZip.end(), 6, 0);
    industry_preview_test::appendBe16(psdZip, 3u);
    industry_preview_test::appendBe32(psdZip, 100u);
    industry_preview_test::appendBe32(psdZip, 200u);
    industry_preview_test::appendBe16(psdZip, 8u);
    industry_preview_test::appendBe16(psdZip, 3u);
    industry_preview_test::appendBe32(psdZip, 0u);

    // Build 0x040C resource block (4x4 kRawRGB = 0)
    std::vector<uint8_t> resBlk = {'8', 'B', 'I', 'M'};
    industry_preview_test::appendBe16(resBlk, 0x040Cu);
    industry_preview_test::appendBe16(resBlk, 0u); // Empty Pascal string padded to 2 bytes
    const uint32_t thumbPayloadBytes = 28u + 4u * 12u;
    industry_preview_test::appendBe32(resBlk, thumbPayloadBytes);
    industry_preview_test::appendBe32(resBlk, 0u);  // format = 0 (kRawRGB)
    industry_preview_test::appendBe32(resBlk, 4u);  // width = 4
    industry_preview_test::appendBe32(resBlk, 4u);  // height = 4
    industry_preview_test::appendBe32(resBlk, 12u); // widthBytes = 12
    industry_preview_test::appendBe32(resBlk, 48u); // totalSize
    industry_preview_test::appendBe32(resBlk, 48u); // compressedSize
    industry_preview_test::appendBe16(resBlk, 24u); // bitsPerPixel
    industry_preview_test::appendBe16(resBlk, 1u);  // planes
    resBlk.insert(resBlk.end(), 48u, 180u);

    industry_preview_test::appendBe32(psdZip, static_cast<uint32_t>(resBlk.size()));
    psdZip.insert(psdZip.end(), resBlk.begin(), resBlk.end());
    industry_preview_test::appendBe32(psdZip, 0u);  // Section 4 empty
    industry_preview_test::appendBe16(psdZip, 2u);  // Section 5: Compression = 2 (ZIP)

    const auto psdZipPath = tempDir / L"zip_predicted.psd";
    industry_preview_test::writeAllBytes(psdZipPath, psdZip.data(), psdZip.size());

    const auto zipFallbackRes = DesignAndCadPreview::extractPsdPreview(psdZipPath.wstring(), 2560, false);
    ASSERT_TRUE(zipFallbackRes.ok);
    EXPECT_TRUE(zipFallbackRes.isSnapshot);
    EXPECT_EQ(zipFallbackRes.dataUri.rfind("data:image/png;base64,", 0), 0u);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ExtractsCorelDrawZipMultiPageAndLegacyRiffDispPreview) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_IndustryCdr_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 1. Modern ZIP CorelDRAW (.cdr) with page1.png + page2.bmp
    const auto pngPage1 = industry_preview_test::makeTinyValidPng(64, 48, 20, 120, 220);
    const auto dibPage2 = industry_preview_test::makeBare24BitDib(64, 48, 220, 80, 40);
    const auto zipCdrPath = tempDir / L"modern_x8.cdr";
    industry_preview_test::writeBinaryZipArchive(zipCdrPath, {
        {"previews/page1.png", pngPage1},
        {"metadata/thumbnails/page2.bmp", dibPage2}
    });

    const auto zipRes = DesignAndCadPreview::extractCdrPreview(zipCdrPath.wstring(), false);
    ASSERT_TRUE(zipRes.ok);
    EXPECT_EQ(zipRes.width, 64u);
    EXPECT_EQ(zipRes.height, 48u);
    ASSERT_EQ(zipRes.pageDataUris.size(), 2u);
    EXPECT_EQ(zipRes.pageDataUris[0].rfind("data:image/png;base64,", 0), 0u);
    EXPECT_EQ(zipRes.pageDataUris[1].rfind("data:image/png;base64,", 0), 0u);

    // 2. Legacy RIFF CorelDRAW X3 ("RIFF....CDR9") with DISP chunk containing CF_DIB=8 + bare DIB
    const auto riffDib = industry_preview_test::makeBare24BitDib(40, 30, 50, 180, 90);
    std::vector<uint8_t> dispPayload;
    industry_preview_test::appendLe32(dispPayload, 8u); // CF_DIB = 8
    dispPayload.insert(dispPayload.end(), riffDib.begin(), riffDib.end());

    std::vector<uint8_t> riffFile = {'R', 'I', 'F', 'F'};
    const uint32_t riffTotalBody = static_cast<uint32_t>(4u + 8u + ((dispPayload.size() + 1u) & ~size_t(1u)));
    industry_preview_test::appendLe32(riffFile, riffTotalBody);
    riffFile.insert(riffFile.end(), {'C', 'D', 'R', '9'});
    riffFile.insert(riffFile.end(), {'D', 'I', 'S', 'P'});
    industry_preview_test::appendLe32(riffFile, static_cast<uint32_t>(dispPayload.size()));
    riffFile.insert(riffFile.end(), dispPayload.begin(), dispPayload.end());
    if (dispPayload.size() % 2u != 0) riffFile.push_back(0);

    const auto riffCdrPath = tempDir / L"legacy_v9.cdr";
    industry_preview_test::writeAllBytes(riffCdrPath, riffFile.data(), riffFile.size());

    const auto riffRes = DesignAndCadPreview::extractCdrPreview(riffCdrPath.wstring(), false);
    ASSERT_TRUE(riffRes.ok);
    EXPECT_EQ(riffRes.width, 40u);
    EXPECT_EQ(riffRes.height, 30u);
    EXPECT_EQ(riffRes.dataUri.rfind("data:image/png;base64,", 0), 0u);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ExtractsDwgHeaderSnapshotsAndSolidWorksEmbeddedPng) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_IndustryDwg_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 1. Construct AC1032 (AutoCAD 2018+ / TArch) DWG with Sentinel at 0x80 and PNG preview
    const auto previewPng = industry_preview_test::makeTinyValidPng(120, 90, 12, 160, 200);
    std::vector<uint8_t> dwg(0x80, 0);
    const char ver[] = "AC1032";
    std::memcpy(dwg.data(), ver, 6);
    const uint32_t seekerOffset = 0x80u;
    dwg[0x0D] = static_cast<uint8_t>(seekerOffset & 0xFFu);
    dwg[0x0E] = static_cast<uint8_t>((seekerOffset >> 8) & 0xFFu);
    dwg[0x0F] = static_cast<uint8_t>((seekerOffset >> 16) & 0xFFu);
    dwg[0x10] = static_cast<uint8_t>((seekerOffset >> 24) & 0xFFu);

    const uint8_t sentinel[16] = {
        0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28,
        0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B
    };
    dwg.insert(dwg.end(), std::begin(sentinel), std::end(sentinel));
    const uint32_t pngAbsStart = seekerOffset + 16u + 4u + 1u + 9u;
    industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(14u + previewPng.size())); // overall size
    dwg.push_back(1u); // 1 directory entry
    dwg.push_back(3u); // Code 3 PNG preview
    industry_preview_test::appendLe32(dwg, pngAbsStart);
    industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(previewPng.size()));
    dwg.insert(dwg.end(), previewPng.begin(), previewPng.end());

    const auto dwgPath = tempDir / L"tarch_elevation.dwg";
    industry_preview_test::writeAllBytes(dwgPath, dwg.data(), dwg.size());

    const auto dwgRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(dwgPath.wstring(), "dwg", false);
    ASSERT_TRUE(dwgRes.ok);
    EXPECT_TRUE(dwgRes.isSnapshot);
    EXPECT_EQ(dwgRes.formatLabel, "AutoCAD 2018+ / TArch");
    EXPECT_EQ(dwgRes.width, 120u);
    EXPECT_EQ(dwgRes.height, 90u);
    EXPECT_EQ(dwgRes.dataUri.rfind("data:image/png;base64,", 0), 0u);
    EXPECT_TRUE(std::filesystem::remove(dwgPath, ec));

    // 2. SolidWorks (.sldprt) binary stream with both small 8x8 icon and large 96x72 preview PNG
    const auto smallIcon = industry_preview_test::makeTinyValidPng(8, 8, 100, 100, 100);
    const auto hiResSnap = industry_preview_test::makeTinyValidPng(96, 72, 40, 140, 240);
    std::vector<uint8_t> sld = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    sld.insert(sld.end(), 128, 0xAA);
    sld.insert(sld.end(), smallIcon.begin(), smallIcon.end());
    sld.insert(sld.end(), 64, 0x55);
    sld.insert(sld.end(), hiResSnap.begin(), hiResSnap.end());
    sld.insert(sld.end(), 32, 0x00);

    const auto sldPath = tempDir / L"flange_shaft.sldprt";
    industry_preview_test::writeAllBytes(sldPath, sld.data(), sld.size());

    const auto sldRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(sldPath.wstring(), "sldprt", false);
    ASSERT_TRUE(sldRes.ok);
    EXPECT_EQ(sldRes.width, 96u);
    EXPECT_EQ(sldRes.height, 72u);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ParsesDxfGbkChineseLayersEntitiesAndCleansMTextFormatting) {
    using tools3000::core::DesignAndCadPreview;
    using tools3000::core::DxfEntityKind;

    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_IndustryDxf_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    const std::wstring dxfWide =
        L"0\r\nSECTION\r\n"
        L"2\r\nTABLES\r\n"
        L"0\r\nTABLE\r\n2\r\nLAYER\r\n"
        L"0\r\nLAYER\r\n2\r\n墙体层\r\n62\r\n4\r\n"
        L"0\r\nLAYER\r\n2\r\n轴网标注\r\n62\r\n1\r\n"
        L"0\r\nENDTAB\r\n"
        L"0\r\nENDSEC\r\n"
        L"0\r\nSECTION\r\n"
        L"2\r\nENTITIES\r\n"
        L"0\r\nLINE\r\n8\r\n墙体层\r\n10\r\n0.0\r\n20\r\n0.0\r\n11\r\n600.0\r\n21\r\n0.0\r\n"
        L"0\r\nLWPOLYLINE\r\n8\r\n墙体层\r\n70\r\n1\r\n10\r\n0.0\r\n20\r\n0.0\r\n42\r\n0.4142\r\n10\r\n600.0\r\n20\r\n400.0\r\n"
        L"0\r\nCIRCLE\r\n8\r\n轴网标注\r\n10\r\n300.0\r\n20\r\n200.0\r\n40\r\n50.0\r\n"
        L"0\r\nTEXT\r\n8\r\n轴网标注\r\n10\r\n50.0\r\n20\r\n50.0\r\n40\r\n14.0\r\n1\r\n%%c25%%p0.02\r\n"
        L"0\r\nMTEXT\r\n8\r\n轴网标注\r\n10\r\n120.0\r\n20\r\n80.0\r\n40\r\n16.0\r\n1\r\n{\\fSimSun|b0|i0;承重剪力墙\\P厚240mm}\r\n"
        L"0\r\nENDSEC\r\n0\r\nEOF\r\n";

    // Encode explicitly as GBK (CP 936) to verify zero-garble Chinese decoding
    const UINT cp = IsValidCodePage(936) ? 936u : CP_UTF8;
    const int mbLen = WideCharToMultiByte(
        cp, 0, dxfWide.data(), static_cast<int>(dxfWide.size()), nullptr, 0, nullptr, nullptr);
    ASSERT_GT(mbLen, 0);
    std::string dxfBytes(static_cast<size_t>(mbLen), '\0');
    WideCharToMultiByte(
        cp, 0, dxfWide.data(), static_cast<int>(dxfWide.size()), dxfBytes.data(), mbLen, nullptr, nullptr);

    const auto dxfPath = tempDir / L"floorplan_gbk.dxf";
    industry_preview_test::writeAllBytes(dxfPath, dxfBytes.data(), dxfBytes.size());

    const auto dxfRes = DesignAndCadPreview::extractDxfVectorPreview(dxfPath.wstring(), 30000);
    ASSERT_TRUE(dxfRes.ok);
    if (cp == 936u) {
        EXPECT_EQ(dxfRes.encoding, "GBK");
    }
    ASSERT_EQ(dxfRes.layers.size(), 2u);
    EXPECT_EQ(dxfRes.layers[0].name, "\xE5\xA2\x99\xE4\xBD\x93\xE5\xB1\x82");     // UTF-8 "墙体层"
    EXPECT_EQ(dxfRes.layers[1].name, "\xE8\xBD\xB4\xE7\xBD\x91\xE6\xA0\x87\xE6\xB3\xA8"); // UTF-8 "轴网标注"

    ASSERT_EQ(dxfRes.entities.size(), 5u);
    EXPECT_EQ(dxfRes.entities[0].kind, DxfEntityKind::Line);
    EXPECT_EQ(dxfRes.entities[0].colorHex, "#06B6D4"); // Inherited ACI 4 Cyan from 墙体层
    EXPECT_EQ(dxfRes.entities[3].kind, DxfEntityKind::Text);
    EXPECT_EQ(dxfRes.entities[3].text, "\xE2\x8C\x80" "25" "\xC2\xB1" "0.02"); // "⌀25±0.02"
    EXPECT_EQ(dxfRes.entities[4].kind, DxfEntityKind::Text);
    EXPECT_EQ(dxfRes.entities[4].text, "\xE6\x89\xBF\xE9\x87\x8D\xE5\x89\xAA\xE5\x8A\x9B\xE5\xA2\x99\n\xE5\x8E\x9A" "240mm"); // "承重剪力墙\n厚240mm"

    EXPECT_LE(dxfRes.bounds[0], 0.0);
    EXPECT_GE(dxfRes.bounds[2], 600.0);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ParsesBinaryAndAsciiStlAndObjMeshesWithUniformSampling) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_Industry3d_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 1. Binary STL whose 80-byte header starts with "solid " trap, containing 6 triangles spanning [0..20, 0..30, 0..40]
    std::vector<uint8_t> binStl(80, 0);
    const char trapHdr[] = "solid tricky_binary_stl_export";
    std::memcpy(binStl.data(), trapHdr, sizeof(trapHdr) - 1);
    industry_preview_test::appendLe32(binStl, 6u); // 6 triangles

    auto pushBinTri = [&](float x0, float y0, float z0, float x1, float y1, float z1, float x2, float y2, float z2) {
        industry_preview_test::appendFloatLe(binStl, 0.0f);
        industry_preview_test::appendFloatLe(binStl, 0.0f);
        industry_preview_test::appendFloatLe(binStl, 1.0f);
        industry_preview_test::appendFloatLe(binStl, x0);
        industry_preview_test::appendFloatLe(binStl, y0);
        industry_preview_test::appendFloatLe(binStl, z0);
        industry_preview_test::appendFloatLe(binStl, x1);
        industry_preview_test::appendFloatLe(binStl, y1);
        industry_preview_test::appendFloatLe(binStl, z1);
        industry_preview_test::appendFloatLe(binStl, x2);
        industry_preview_test::appendFloatLe(binStl, y2);
        industry_preview_test::appendFloatLe(binStl, z2);
        industry_preview_test::appendLe16(binStl, 0u);
    };
    pushBinTri(0, 0, 0, 20, 0, 0, 20, 30, 0);
    pushBinTri(0, 0, 0, 20, 30, 0, 0, 30, 0);
    pushBinTri(0, 0, 40, 20, 0, 40, 20, 30, 40);
    pushBinTri(0, 0, 40, 20, 30, 40, 0, 30, 40);
    pushBinTri(0, 0, 0, 20, 0, 0, 20, 0, 40);
    pushBinTri(0, 0, 0, 20, 0, 40, 0, 0, 40);

    const auto binStlPath = tempDir / L"bracket_bin.stl";
    industry_preview_test::writeAllBytes(binStlPath, binStl.data(), binStl.size());

    const auto binRes = DesignAndCadPreview::extract3dMeshPreview(binStlPath.wstring(), "stl", 4);
    ASSERT_TRUE(binRes.ok);
    EXPECT_TRUE(binRes.isBinary);
    EXPECT_TRUE(binRes.truncated);
    EXPECT_EQ(binRes.totalTriangles, 6u);
    EXPECT_EQ(binRes.sampledTriangles, 4u);
    EXPECT_DOUBLE_EQ(binRes.dimensions[0], 20.0);
    EXPECT_DOUBLE_EQ(binRes.dimensions[1], 30.0);
    EXPECT_DOUBLE_EQ(binRes.dimensions[2], 40.0);
    ASSERT_EQ(binRes.positions.size(), 36u);
    for (float v : binRes.positions) {
        EXPECT_GE(v, -1.001f);
        EXPECT_LE(v, 1.001f);
    }

    // 2. ASCII STL + Wavefront OBJ with quad fan triangulation and negative indices
    const std::string asciiStl =
        "solid wedge\n"
        "  facet normal 0 0 1\n"
        "    outer loop\n"
        "      vertex 0 0 0\n"
        "      vertex 10 0 0\n"
        "      vertex 0 15 5\n"
        "    endloop\n"
        "  endfacet\n"
        "endsolid wedge\n";
    const auto asciiStlPath = tempDir / L"wedge_ascii.stl";
    industry_preview_test::writeAllBytes(asciiStlPath, asciiStl.data(), asciiStl.size());

    const auto asciiRes = DesignAndCadPreview::extract3dMeshPreview(asciiStlPath.wstring(), "stl", 50000);
    ASSERT_TRUE(asciiRes.ok);
    EXPECT_FALSE(asciiRes.isBinary);
    EXPECT_EQ(asciiRes.totalTriangles, 1u);
    EXPECT_DOUBLE_EQ(asciiRes.dimensions[0], 10.0);
    EXPECT_DOUBLE_EQ(asciiRes.dimensions[1], 15.0);
    EXPECT_DOUBLE_EQ(asciiRes.dimensions[2], 5.0);

    const std::string objContent =
        "# Quad plate\n"
        "v 0.0 0.0 0.0\n"
        "v 50.0 0.0 0.0\n"
        "v 50.0 25.0 0.0\n"
        "v 0.0 25.0 10.0\n"
        "f -4/1/1 -3/2/1 -2/3/1 -1/4/1\n";
    const auto objPath = tempDir / L"plate.obj";
    industry_preview_test::writeAllBytes(objPath, objContent.data(), objContent.size());

    const auto objRes = DesignAndCadPreview::extract3dMeshPreview(objPath.wstring(), "obj", 50000);
    ASSERT_TRUE(objRes.ok);
    EXPECT_EQ(objRes.totalTriangles, 2u); // Quad triangulated into 2 triangles
    EXPECT_DOUBLE_EQ(objRes.dimensions[0], 50.0);
    EXPECT_DOUBLE_EQ(objRes.dimensions[1], 25.0);
    EXPECT_DOUBLE_EQ(objRes.dimensions[2], 10.0);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, DecodesPsbVersion2Cmyk16BitAndShellThumbnailZeroGdiLeak) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_IndustryPsb_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // Construct Version 2 PSB (16x12, CMYK=4, 16-bit depth, Raw Uncompressed = 0)
    std::vector<uint8_t> psb = {'8', 'B', 'P', 'S'};
    industry_preview_test::appendBe16(psb, 2u);  // Version 2 PSB
    psb.insert(psb.end(), 6, 0);
    industry_preview_test::appendBe16(psb, 4u);  // 4 channels (CMYK)
    industry_preview_test::appendBe32(psb, 12u); // Height = 12
    industry_preview_test::appendBe32(psb, 16u); // Width = 16
    industry_preview_test::appendBe16(psb, 16u); // 16-bit depth
    industry_preview_test::appendBe16(psb, 4u);  // ColorMode = CMYK (4)

    industry_preview_test::appendBe32(psb, 0u);  // Section 2 empty
    industry_preview_test::appendBe32(psb, 0u);  // Section 3 empty
    // Section 4: PSB uses 8-byte length!
    industry_preview_test::appendBe32(psb, 0u);
    industry_preview_test::appendBe32(psb, 0u);

    // Section 5: Compression = 0 (Raw), 4 channels * 12 rows * 16 cols * 2 bytes
    industry_preview_test::appendBe16(psb, 0u);
    const uint16_t chSamples[4] = {0x1000u, 0x8000u, 0xFF00u, 0xE000u};
    for (int ch = 0; ch < 4; ++ch) {
        for (int i = 0; i < 12 * 16; ++i) {
            industry_preview_test::appendBe16(psb, chSamples[ch]);
        }
    }

    const auto psbPath = tempDir / L"print_master.psb";
    industry_preview_test::writeAllBytes(psbPath, psb.data(), psb.size());

    // Downsample maxDimensionPx capped at 256 in engine, verify formatLabel == PSB and CMYK/16 metadata
    const auto psbRes = DesignAndCadPreview::extractPsdPreview(psbPath.wstring(), 1024, false);
    ASSERT_TRUE(psbRes.ok);
    EXPECT_EQ(psbRes.formatLabel, "PSB");
    EXPECT_NE(psbRes.metaSummary.find("16×12 · CMYK/16"), std::string::npos);
    EXPECT_EQ(psbRes.dataUri.rfind("data:image/png;base64,", 0), 0u);

    // Verify extractShellThumbnailPng gracefully handles non-existent files & real PNGs with zero GDI handle leak
    const auto realPngBytes = industry_preview_test::makeTinyValidPng(64, 64, 30, 144, 255);
    const auto realPngPath = tempDir / L"shell_probe.png";
    industry_preview_test::writeAllBytes(realPngPath, realPngBytes.data(), realPngBytes.size());

    // Warm up COM / Shell / PNG thumbnail provider once before measuring steady-state GDI object count
    (void)DesignAndCadPreview::extractShellThumbnailPng((tempDir / L"missing.dwg").wstring(), 256, 1500);
    (void)DesignAndCadPreview::extractShellThumbnailPng(realPngPath.wstring(), 256, 1500);
    const DWORD gdiBefore = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
    for (int iter = 0; iter < 3; ++iter) {
        (void)DesignAndCadPreview::extractShellThumbnailPng(realPngPath.wstring(), 256, 1500);
    }
    const DWORD gdiAfter = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
    EXPECT_LE(gdiAfter, gdiBefore + 2u);

    std::filesystem::remove_all(tempDir, ec);
}

#include "ui/QuickLookOfficePdfWorker.h"

namespace industry_preview_test {

void appendLe64(std::vector<uint8_t>& buf, uint64_t v) {
    for (int i = 0; i < 8; ++i) {
        buf.push_back(static_cast<uint8_t>((v >> (i * 8)) & 0xFFu));
    }
}

void writeZip64Archive(
    const std::filesystem::path& zipPath,
    const std::vector<std::pair<std::string, std::vector<uint8_t>>>& entries) {
    struct CdRec {
        std::string name;
        uint32_t crc;
        uint64_t compLen;
        uint64_t uncompLen;
        uint64_t localOff;
    };
    std::vector<uint8_t> out;
    std::vector<CdRec> cds;

    for (const auto& [name, data] : entries) {
        const uint64_t localOff = out.size();
        const uint32_t crc = static_cast<uint32_t>(
            crc32(0L, data.data(), static_cast<uInt>(data.size())));

        std::vector<uint8_t> compBuf(data.size() + 64u);
        z_stream zs{};
        deflateInit2(&zs, Z_DEFAULT_COMPRESSION, Z_DEFLATED, -MAX_WBITS, 8, Z_DEFAULT_STRATEGY);
        zs.next_in = const_cast<Bytef*>(data.data());
        zs.avail_in = static_cast<uInt>(data.size());
        zs.next_out = compBuf.data();
        zs.avail_out = static_cast<uInt>(compBuf.size());
        deflate(&zs, Z_FINISH);
        const uint64_t compLen = zs.total_out;
        deflateEnd(&zs);

        appendLe32(out, 0x04034b50u);
        appendLe16(out, 45u); // Version needed 4.5 (ZIP64)
        appendLe16(out, 0u);
        appendLe16(out, 8u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe32(out, crc);
        appendLe32(out, 0xFFFFFFFFu); // ZIP64 sentinel in local header
        appendLe32(out, 0xFFFFFFFFu);
        appendLe16(out, static_cast<uint16_t>(name.size()));
        appendLe16(out, 20u); // Extra field: 4B hdr + 16B sizes
        out.insert(out.end(), name.begin(), name.end());
        appendLe16(out, 0x0001u);
        appendLe16(out, 16u);
        appendLe64(out, static_cast<uint64_t>(data.size()));
        appendLe64(out, compLen);
        out.insert(out.end(), compBuf.begin(), compBuf.begin() + static_cast<std::ptrdiff_t>(compLen));

        cds.push_back({name, crc, compLen, static_cast<uint64_t>(data.size()), localOff});
    }

    const uint64_t cdOff = out.size();
    for (const auto& c : cds) {
        // ZIP64 Extra Field (0x0001): uncompressedSize -> compressedSize -> localHeaderOffset
        std::vector<uint8_t> extra;
        appendLe16(extra, 0x0001u);
        appendLe16(extra, 24u);
        appendLe64(extra, c.uncompLen);
        appendLe64(extra, c.compLen);
        appendLe64(extra, c.localOff);

        appendLe32(out, 0x02014b50u);
        appendLe16(out, 45u);
        appendLe16(out, 45u);
        appendLe16(out, 0u);
        appendLe16(out, 8u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe32(out, c.crc);
        appendLe32(out, 0xFFFFFFFFu); // Trigger ZIP64 Extra Field parse
        appendLe32(out, 0xFFFFFFFFu);
        appendLe16(out, static_cast<uint16_t>(c.name.size()));
        appendLe16(out, static_cast<uint16_t>(extra.size()));
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe16(out, 0u);
        appendLe32(out, 0u);
        appendLe32(out, 0xFFFFFFFFu); // Trigger ZIP64 localHeaderOffset parse
        out.insert(out.end(), c.name.begin(), c.name.end());
        out.insert(out.end(), extra.begin(), extra.end());
    }
    const uint64_t cdLen = out.size() - cdOff;

    // ZIP64 End of Central Directory Record (0x06064b50)
    const uint64_t eocd64Off = out.size();
    appendLe32(out, 0x06064b50u);
    appendLe64(out, 44u);
    appendLe16(out, 45u);
    appendLe16(out, 45u);
    appendLe32(out, 0u);
    appendLe32(out, 0u);
    appendLe64(out, static_cast<uint64_t>(cds.size()));
    appendLe64(out, static_cast<uint64_t>(cds.size()));
    appendLe64(out, cdLen);
    appendLe64(out, cdOff);

    // ZIP64 EOCD Locator (0x07064b50)
    appendLe32(out, 0x07064b50u);
    appendLe32(out, 0u);
    appendLe64(out, eocd64Off);
    appendLe32(out, 1u);

    // Standard EOCD with ZIP64 sentinels
    appendLe32(out, 0x06054b50u);
    appendLe16(out, 0u);
    appendLe16(out, 0u);
    appendLe16(out, 0xFFFFu);
    appendLe16(out, 0xFFFFu);
    appendLe32(out, 0xFFFFFFFFu);
    appendLe32(out, 0xFFFFFFFFu);
    appendLe16(out, 0u);

    writeAllBytes(zipPath, out.data(), out.size());
}

std::vector<uint8_t> makePptRecord(uint16_t recVer, uint16_t recInst, uint16_t recType, const std::vector<uint8_t>& body) {
    std::vector<uint8_t> out;
    out.reserve(8 + body.size());
    const uint16_t verInst = static_cast<uint16_t>((recVer & 0x0Fu) | ((recInst & 0x0FFFu) << 4));
    appendLe16(out, verInst);
    appendLe16(out, recType);
    appendLe32(out, static_cast<uint32_t>(body.size()));
    out.insert(out.end(), body.begin(), body.end());
    return out;
}

std::vector<uint8_t> makePptTextCharsAtom(const std::u16string& text) {
    std::vector<uint8_t> body;
    body.reserve(text.size() * 2);
    for (char16_t ch : text) {
        appendLe16(body, static_cast<uint16_t>(ch));
    }
    return makePptRecord(0x0u, 0x0u, 0x0FA0u, body);
}

std::vector<uint8_t> makePptTextBytesAtom(const std::string& asciiOrCp1252) {
    std::vector<uint8_t> body(asciiOrCp1252.begin(), asciiOrCp1252.end());
    return makePptRecord(0x0u, 0x0u, 0x0FA8u, body);
}

std::vector<uint8_t> makePptTextHeaderAtom(uint32_t textType) {
    std::vector<uint8_t> body;
    appendLe32(body, textType);
    return makePptRecord(0x0u, 0x0u, 0x0F9Fu, body);
}

void writeDirEntry128(
    uint8_t* dst,
    const std::u16string& name,
    uint8_t objType,
    uint32_t startSec,
    uint32_t sizeBytes) {
    std::memset(dst, 0, 128);
    const size_t chars = (std::min<size_t>)(name.size(), 31u);
    for (size_t i = 0; i < chars; ++i) {
        dst[i * 2] = static_cast<uint8_t>(name[i] & 0xFFu);
        dst[i * 2 + 1] = static_cast<uint8_t>((name[i] >> 8) & 0xFFu);
    }
    const uint16_t nameByteLen = static_cast<uint16_t>((chars + 1u) * 2u);
    dst[64] = static_cast<uint8_t>(nameByteLen & 0xFFu);
    dst[65] = static_cast<uint8_t>((nameByteLen >> 8) & 0xFFu);
    dst[66] = objType;
    dst[67] = 1; // Black node
    const uint32_t noStream = 0xFFFFFFFFu;
    std::memcpy(dst + 68, &noStream, 4);
    std::memcpy(dst + 72, &noStream, 4);
    std::memcpy(dst + 76, &noStream, 4);
    std::memcpy(dst + 116, &startSec, 4);
    std::memcpy(dst + 120, &sizeBytes, 4);
}

std::vector<uint8_t> buildOle2CompoundFileV3(
    const std::vector<std::pair<std::u16string, std::vector<uint8_t>>>& streams,
    bool useMiniStreamForSmall = false) {
    static constexpr size_t kSec = 512;
    static constexpr size_t kMiniSec = 64;
    static constexpr uint32_t kEndOfChain = 0xFFFFFFFEu;
    static constexpr uint32_t kFreeSect = 0xFFFFFFFFu;
    static constexpr uint32_t kFatSect = 0xFFFFFFFDu;

    std::vector<std::vector<uint8_t>> sectors;
    std::vector<uint32_t> fat;
    auto allocChain = [&](const std::vector<uint8_t>& data) -> uint32_t {
        if (data.empty()) return kEndOfChain;
        const size_t nSec = (data.size() + kSec - 1) / kSec;
        const uint32_t first = static_cast<uint32_t>(sectors.size());
        for (size_t i = 0; i < nSec; ++i) {
            std::vector<uint8_t> blk(kSec, 0);
            const size_t off = i * kSec;
            const size_t take = (std::min<size_t>)(kSec, data.size() - off);
            std::memcpy(blk.data(), data.data() + off, take);
            sectors.push_back(std::move(blk));
            fat.push_back((i + 1 < nSec) ? static_cast<uint32_t>(first + i + 1) : kEndOfChain);
        }
        return first;
    };

    std::vector<uint8_t> miniStreamBytes;
    std::vector<uint32_t> miniFat;
    auto allocMiniChain = [&](const std::vector<uint8_t>& data) -> uint32_t {
        if (data.empty()) return kEndOfChain;
        const size_t nMini = (data.size() + kMiniSec - 1) / kMiniSec;
        const uint32_t first = static_cast<uint32_t>(miniFat.size());
        for (size_t i = 0; i < nMini; ++i) {
            const size_t off = i * kMiniSec;
            const size_t take = (std::min<size_t>)(kMiniSec, data.size() - off);
            const size_t dstOff = miniStreamBytes.size();
            miniStreamBytes.resize(dstOff + kMiniSec, 0);
            std::memcpy(miniStreamBytes.data() + dstOff, data.data() + off, take);
            miniFat.push_back((i + 1 < nMini) ? static_cast<uint32_t>(first + i + 1) : kEndOfChain);
        }
        return first;
    };

    struct PlacedStream {
        std::u16string name;
        uint32_t startSec;
        uint32_t size;
    };
    std::vector<PlacedStream> placed;
    for (const auto& [name, data] : streams) {
        uint32_t startSec = kEndOfChain;
        if (useMiniStreamForSmall && data.size() < 4096) {
            startSec = allocMiniChain(data);
        } else {
            startSec = allocChain(data);
        }
        placed.push_back({name, startSec, static_cast<uint32_t>(data.size())});
    }

    const uint32_t miniStreamStart = miniStreamBytes.empty() ? kEndOfChain : allocChain(miniStreamBytes);
    uint32_t miniFatStart = kEndOfChain;
    uint32_t numMiniFatSectors = 0;
    if (!miniFat.empty()) {
        std::vector<uint8_t> mfRaw;
        mfRaw.reserve(miniFat.size() * 4);
        for (uint32_t v : miniFat) appendLe32(mfRaw, v);
        miniFatStart = allocChain(mfRaw);
        numMiniFatSectors = static_cast<uint32_t>((mfRaw.size() + kSec - 1) / kSec);
    }

    const size_t totalDirEntries = 1 + placed.size();
    const size_t dirBytesLen = ((totalDirEntries * 128u + kSec - 1) / kSec) * kSec;
    std::vector<uint8_t> dirBuf(dirBytesLen, 0);
    writeDirEntry128(dirBuf.data(), u"Root Entry", 5, miniStreamStart, static_cast<uint32_t>(miniStreamBytes.size()));
    for (size_t i = 0; i < placed.size(); ++i) {
        writeDirEntry128(dirBuf.data() + (i + 1) * 128u, placed[i].name, 2, placed[i].startSec, placed[i].size);
    }
    const uint32_t firstDirSec = allocChain(dirBuf);

    // Reserve 1 FAT sector (handles up to 128 sectors = 64 KB)
    const uint32_t fatSecId = static_cast<uint32_t>(sectors.size());
    fat.push_back(kFatSect);
    std::vector<uint8_t> fatSecBytes(kSec, 0xFF);
    for (size_t i = 0; i < fat.size() && i < 128u; ++i) {
        std::memcpy(fatSecBytes.data() + i * 4u, &fat[i], 4);
    }
    sectors.push_back(std::move(fatSecBytes));

    // Build 512-byte CFBF v3 Header
    std::vector<uint8_t> file(kSec, 0);
    const uint8_t sig[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    std::memcpy(file.data(), sig, 8);
    const uint16_t minorVer = 0x003Eu, majorVer = 0x0003u, byteOrder = 0xFFFEu, secShift = 9u, miniShift = 6u;
    std::memcpy(file.data() + 0x18, &minorVer, 2);
    std::memcpy(file.data() + 0x1A, &majorVer, 2);
    std::memcpy(file.data() + 0x1C, &byteOrder, 2);
    std::memcpy(file.data() + 0x1E, &secShift, 2);
    std::memcpy(file.data() + 0x20, &miniShift, 2);
    const uint32_t numFat = 1u, miniCutoff = 4096u;
    std::memcpy(file.data() + 0x2C, &numFat, 4);
    std::memcpy(file.data() + 0x30, &firstDirSec, 4);
    std::memcpy(file.data() + 0x38, &miniCutoff, 4);
    std::memcpy(file.data() + 0x3C, &miniFatStart, 4);
    std::memcpy(file.data() + 0x40, &numMiniFatSectors, 4);
    std::memcpy(file.data() + 0x44, &kEndOfChain, 4);
    for (size_t i = 0; i < 109u; ++i) {
        const uint32_t val = (i == 0) ? fatSecId : kFreeSect;
        std::memcpy(file.data() + 0x4C + i * 4u, &val, 4);
    }
    for (const auto& s : sectors) {
        file.insert(file.end(), s.begin(), s.end());
    }
    return file;
}

} // namespace industry_preview_test

TEST(IndustryPreviewTest, ParsesZip64PptxArchiveWithExtraFieldAndEocd64) {
    using tools3000::core::OfficeAndPdfPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_Zip64Pptx_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    const auto imgPng = industry_preview_test::makeTinyValidPng(32, 24, 15, 130, 210);
    auto toBytes = [](const std::string& s) { return std::vector<uint8_t>(s.begin(), s.end()); };

    const std::string presXml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>)";
    const std::string presRels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="/ppt/slides/slide1.xml"/></Relationships>)";
    const std::string slideRels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="/ppt/media/hero.png"/></Relationships>)";
    const std::string slideXml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>ZIP64 Deck Cover</a:t></a:r></a:p></p:txBody></p:sp><p:pic><p:blipFill><a:blip r:embed="rIdImg1"/></p:blipFill></p:pic></p:spTree></p:cSld></p:sld>)";

    const auto pptxPath = tempDir / L"large_export_zip64.pptx";
    industry_preview_test::writeZip64Archive(pptxPath, {
        {"ppt/presentation.xml", toBytes(presXml)},
        {"ppt/_rels/presentation.xml.rels", toBytes(presRels)},
        {"ppt/slides/slide1.xml", toBytes(slideXml)},
        {"ppt/slides/_rels/slide1.xml.rels", toBytes(slideRels)},
        {"ppt/media/hero.png", imgPng}
    });

    const auto res = OfficeAndPdfPreview::extractPptxPresentationPreview(pptxPath.wstring());
    ASSERT_TRUE(res.ok);
    EXPECT_FALSE(res.emptyPresentation);
    ASSERT_EQ(res.slides.size(), 1u);
    EXPECT_EQ(res.slides[0].title, "ZIP64 Deck Cover");
    ASSERT_EQ(res.slides[0].images.size(), 1u);
    EXPECT_EQ(res.slides[0].images[0].rfind("data:image/png;base64,", 0), 0u);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ExtractsPptxShapeFillBackgroundGroupAlternateContentAndThumbnailFallback) {
    using tools3000::core::OfficeAndPdfPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_PptxBlindSpots_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    const auto pngShape = industry_preview_test::makeTinyValidPng(24, 24, 200, 40, 40);
    const auto pngBg = industry_preview_test::makeTinyValidPng(24, 24, 40, 200, 40);
    const auto pngGrp = industry_preview_test::makeTinyValidPng(24, 24, 40, 40, 200);
    const auto pngChoice = industry_preview_test::makeTinyValidPng(24, 24, 240, 180, 20);
    const auto pngFallback = industry_preview_test::makeTinyValidPng(24, 24, 180, 20, 240);
    const auto pngLayout = industry_preview_test::makeTinyValidPng(24, 24, 20, 180, 240);
    auto toBytes = [](const std::string& s) { return std::vector<uint8_t>(s.begin(), s.end()); };

    const std::string presXml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/><p:sldId id="258" r:id="rId3"/></p:sldIdLst></p:presentation>)";
    const std::string presRels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships><Relationship Id="rId1" Type=".../slide" Target="slides/slide1.xml"/><Relationship Id="rId2" Type=".../slide" Target="/ppt/slides/slide2.xml"/><Relationship Id="rId3" Type=".../slide" Target="slides/slide3.xml"/></Relationships>)";

    // Slide 1: <p:bg> background image (backslash + uppercase path) + <p:sp><p:spPr><a:blipFill> shape-fill image (leading slash)
    const std::string slide1Rels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships><Relationship Id="rIdShape" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="/ppt/media/shape_fill.png"/><Relationship Id="rIdBg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="\PPT\Media\SlideBg.PNG"/></Relationships>)";
    const std::string slide1Xml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:bg><p:bgPr><a:blipFill><a:blip r:embed="rIdBg"/></a:blipFill></p:bgPr></p:bg><p:spTree><p:sp><p:spPr><a:blipFill><a:blip r:embed="rIdShape"/></a:blipFill></p:spPr><p:txBody><a:p><a:r><a:t>Shape With Fill Image</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>)";

    // Slide 2: <p:grpSp> nested shapes + <mc:AlternateContent> (non-empty Choice must NOT duplicate Fallback; empty Choice MUST fall back)
    const std::string slide2Rels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships><Relationship Id="rIdGrp" Type=".../image" Target="../media/grp.png"/><Relationship Id="rIdCh" Type=".../image" Target="../media/choice.png"/><Relationship Id="rIdFb" Type=".../image" Target="../media/fallback.png"/></Relationships>)";
    const std::string slide2Xml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:grpSp><p:sp><p:txBody><a:p><a:r><a:t>Grouped Title</a:t></a:r></a:p></p:txBody></p:sp><p:pic><p:blipFill><a:blip embed="rIdGrp"/></p:blipFill></p:pic></p:grpSp><mc:AlternateContent><mc:Choice Requires="a14"><p:sp><p:txBody><a:p><a:r><a:t>Choice Unique Text</a:t></a:r></a:p></p:txBody></p:sp><p:pic><p:blipFill><a:blip r:embed="rIdCh"/></p:blipFill></p:pic></mc:Choice><mc:Fallback><p:sp><p:txBody><a:p><a:r><a:t>Duplicate Fallback Must Skip</a:t></a:r></a:p></p:txBody></p:sp></mc:Fallback></mc:AlternateContent><mc:AlternateContent><mc:Choice Requires="p15"><p:unknown3dModel/></mc:Choice><mc:Fallback><p:sp><p:txBody><a:p><a:r><a:t>Fallback Triggered Text</a:t></a:r></a:p></p:txBody></p:sp><p:pic><p:blipFill><a:blip r:embed="rIdFb"/></p:blipFill></p:pic></mc:Fallback></mc:AlternateContent></p:spTree></p:cSld></p:sld>)";

    // Slide 3: Empty slide body with slideLayout relationship containing a layout background image
    const std::string slide3Rels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships><Relationship Id="rIdLay" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>)";
    const std::string slide3Xml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree/></p:cSld></p:sld>)";
    const std::string layout1Rels =
        R"(<?xml version="1.0" encoding="UTF-8"?><Relationships><Relationship Id="rIdLayImg" Type=".../image" Target="../media/layout_bg.png"/></Relationships>)";
    const std::string layout1Xml =
        R"(<?xml version="1.0" encoding="UTF-8"?><p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:bg><p:bgPr><a:blipFill><a:blip r:embed="rIdLayImg"/></a:blipFill></p:bgPr></p:bg></p:cSld></p:sldLayout>)";

    const auto complexPath = tempDir / L"design_wps.pptx";
    industry_preview_test::writeBinaryZipArchive(complexPath, {
        {"ppt/presentation.xml", toBytes(presXml)},
        {"ppt/_rels/presentation.xml.rels", toBytes(presRels)},
        {"ppt/slides/slide1.xml", toBytes(slide1Xml)},
        {"ppt/slides/_rels/slide1.xml.rels", toBytes(slide1Rels)},
        {"ppt/slides/slide2.xml", toBytes(slide2Xml)},
        {"ppt/slides/_rels/slide2.xml.rels", toBytes(slide2Rels)},
        {"ppt/slides/slide3.xml", toBytes(slide3Xml)},
        {"ppt/slides/_rels/slide3.xml.rels", toBytes(slide3Rels)},
        {"ppt/slideLayouts/slideLayout1.xml", toBytes(layout1Xml)},
        {"ppt/slideLayouts/_rels/slideLayout1.xml.rels", toBytes(layout1Rels)},
        {"ppt/media/shape_fill.png", pngShape},
        {"ppt/media/slidebg.png", pngBg},
        {"ppt/media/grp.png", pngGrp},
        {"ppt/media/choice.png", pngChoice},
        {"ppt/media/fallback.png", pngFallback},
        {"ppt/media/layout_bg.png", pngLayout}
    });

    const auto res = OfficeAndPdfPreview::extractPptxPresentationPreview(complexPath.wstring());
    ASSERT_TRUE(res.ok);
    EXPECT_FALSE(res.emptyPresentation);
    ASSERT_EQ(res.slides.size(), 3u);

    // Slide 1: shape fill + bg image
    EXPECT_EQ(res.slides[0].title, "Shape With Fill Image");
    ASSERT_EQ(res.slides[0].images.size(), 2u);

    // Slide 2: grpSp + Choice (no duplicate Fallback) + Fallback when Choice empty
    EXPECT_EQ(res.slides[1].title, "Grouped Title");
    ASSERT_EQ(res.slides[1].images.size(), 3u);
    std::string joinedSlide2;
    for (const auto& blk : res.slides[1].bodyBlocks) joinedSlide2 += blk + "\n";
    EXPECT_NE(joinedSlide2.find("Choice Unique Text"), std::string::npos);
    EXPECT_EQ(joinedSlide2.find("Duplicate Fallback Must Skip"), std::string::npos);
    EXPECT_NE(joinedSlide2.find("Fallback Triggered Text"), std::string::npos);

    // Slide 3: layout fallback image
    ASSERT_EQ(res.slides[2].images.size(), 1u);

    // Thumbnail fallback test: completely empty slides + docProps/thumbnail.jpeg
    const std::vector<uint8_t> minimalJpeg = {
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 'J', 'F', 'I', 'F', 0x00, 0x01,
        0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9
    };
    const auto thumbDeckPath = tempDir / L"empty_with_thumb.pptx";
    industry_preview_test::writeBinaryZipArchive(thumbDeckPath, {
        {"ppt/presentation.xml", toBytes(R"(<?xml version="1.0"?><p:presentation><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>)")},
        {"ppt/_rels/presentation.xml.rels", toBytes(R"(<?xml version="1.0"?><Relationships><Relationship Id="rId1" Type=".../slide" Target="slides/slide1.xml"/></Relationships>)")},
        {"ppt/slides/slide1.xml", toBytes(R"(<?xml version="1.0"?><p:sld><p:cSld><p:spTree/></p:cSld></p:sld>)")},
        {"docProps/thumbnail.jpeg", minimalJpeg}
    });

    const auto thumbRes = OfficeAndPdfPreview::extractPptxPresentationPreview(thumbDeckPath.wstring());
    ASSERT_TRUE(thumbRes.ok);
    EXPECT_FALSE(thumbRes.emptyPresentation);
    ASSERT_EQ(thumbRes.slides.size(), 1u);
    ASSERT_EQ(thumbRes.slides[0].images.size(), 1u);
    EXPECT_EQ(thumbRes.slides[0].images[0].rfind("data:image/jpeg;base64,", 0), 0u);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ExtractsLegacyOle2PptSlidesChineseTextNotesAndPicturesZeroLock) {
    using tools3000::core::OfficeAndPdfPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_LegacyPpt_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // Current User stream (RT_CurrentUserAtom 0x0FF6, unencrypted token 0xE391C05F)
    std::vector<uint8_t> curUserBody;
    industry_preview_test::appendLe32(curUserBody, 0x14u);       // size
    industry_preview_test::appendLe32(curUserBody, 0xE391C05Fu); // unencrypted headerToken
    industry_preview_test::appendLe32(curUserBody, 0u);
    const auto curUserStream = industry_preview_test::makePptRecord(0u, 0u, 0x0FF6u, curUserBody);

    // PowerPoint Document stream:
    // 1. RT_DocumentAtom (16:9 slideSize)
    std::vector<uint8_t> docAtomBody;
    industry_preview_test::appendLe32(docAtomBody, 5760u);
    industry_preview_test::appendLe32(docAtomBody, 3240u);
    auto pptDocStream = industry_preview_test::makePptRecord(0u, 0u, 0x03E9u, docAtomBody);

    // 2. RT_MainMaster (0x03F8) containing master placeholder noise (must be ignored)
    const auto masterNoise = industry_preview_test::makePptTextBytesAtom("Click to edit Master title style");
    const auto masterRec = industry_preview_test::makePptRecord(0xFu, 0u, 0x03F8u, masterNoise);
    pptDocStream.insert(pptDocStream.end(), masterRec.begin(), masterRec.end());

    // 3. RT_Slide #1 (0x03EE): UTF-16LE Chinese Title ("2026 季度架构复盘") + Body ("零依赖解析\r秒开渲染") + placeholder noise
    std::vector<uint8_t> slide1Inner;
    auto appendRec = [](std::vector<uint8_t>& dst, const std::vector<uint8_t>& src) {
        dst.insert(dst.end(), src.begin(), src.end());
    };
    appendRec(slide1Inner, industry_preview_test::makePptTextHeaderAtom(0u)); // Title
    appendRec(slide1Inner, industry_preview_test::makePptTextCharsAtom(u"2026 \u5B63\u5EA6\u67B6\u6784\u590D\u76D8"));
    appendRec(slide1Inner, industry_preview_test::makePptTextHeaderAtom(1u)); // Body
    appendRec(slide1Inner, industry_preview_test::makePptTextCharsAtom(u"\u96F6\u4F9D\u8D56\u89E3\u6790\r\u79D2\u5F00\u6E32\u67D3"));
    appendRec(slide1Inner, industry_preview_test::makePptTextBytesAtom("Click to add subtitle"));
    const auto slide1Rec = industry_preview_test::makePptRecord(0xFu, 0u, 0x03EEu, slide1Inner);
    appendRec(pptDocStream, slide1Rec);

    // 4. RT_Slide #2 (0x03EE): RT_TextBytesAtom English bullets
    std::vector<uint8_t> slide2Inner;
    appendRec(slide2Inner, industry_preview_test::makePptTextBytesAtom("Legacy PPT 97-2003 Slide Two\rZero External Dependencies"));
    const auto slide2Rec = industry_preview_test::makePptRecord(0xFu, 0u, 0x03EEu, slide2Inner);
    appendRec(pptDocStream, slide2Rec);

    // 5. RT_Notes (0x03F0)
    const auto noteAtom = industry_preview_test::makePptTextBytesAtom("Speaker note for slide one");
    const auto notesRec = industry_preview_test::makePptRecord(0xFu, 0u, 0x03F0u, noteAtom);
    appendRec(pptDocStream, notesRec);

    // Pictures stream: OfficeArt PNG BLIP (0xF01E, instance 0x6E0, 16B UID + 1B tag + PNG)
    const auto embeddedPng = industry_preview_test::makeTinyValidPng(48, 36, 30, 120, 220);
    std::vector<uint8_t> blipPayload(17, 0x42);
    blipPayload[16] = 0xFF;
    blipPayload.insert(blipPayload.end(), embeddedPng.begin(), embeddedPng.end());
    const auto picturesStream = industry_preview_test::makePptRecord(0u, 0x6E0u, 0xF01Eu, blipPayload);

    // Verify both regular FAT chain and MiniFAT/MiniStream storage modes!
    for (bool useMini : {false, true}) {
        const auto pptBytes = industry_preview_test::buildOle2CompoundFileV3({
            {u"Current User", curUserStream},
            {u"PowerPoint Document", pptDocStream},
            {u"Pictures", picturesStream}
        }, useMini);

        const auto pptPath = tempDir / (useMini ? L"legacy_mini.ppt" : L"legacy_fat.ppt");
        industry_preview_test::writeAllBytes(pptPath, pptBytes.data(), pptBytes.size());

        const auto res = OfficeAndPdfPreview::extractLegacyPptPresentationPreview(pptPath.wstring(), 40);
        ASSERT_TRUE(res.ok);
        EXPECT_FALSE(res.emptyPresentation);
        EXPECT_FALSE(res.encryptedOrUnsupported);
        EXPECT_NEAR(res.slideAspectRatio, 16.0 / 9.0, 0.02);
        ASSERT_EQ(res.slides.size(), 2u);

        EXPECT_EQ(res.slides[0].title, "2026 \xE5\xAD\xA3\xE5\xBA\xA6\xE6\x9E\xB6\xE6\x9E\x84\xE5\xA4\x8D\xE7\x9B\x98");
        ASSERT_EQ(res.slides[0].bodyBlocks.size(), 2u);
        EXPECT_EQ(res.slides[0].bodyBlocks[0], "\xE9\x9B\xB6\xE4\xBE\x9D\xE8\xB5\x96\xE8\xA7\xA3\xE6\x9E\x90");
        EXPECT_EQ(res.slides[0].bodyBlocks[1], "\xE7\xA7\x92\xE5\xBC\x80\xE6\xB8\xB2\xE6\x9F\x93");
        EXPECT_EQ(res.slides[0].notes, "Speaker note for slide one");
        ASSERT_EQ(res.slides[0].images.size(), 1u);
        EXPECT_EQ(res.slides[0].images[0].rfind("data:image/png;base64,", 0), 0u);

        EXPECT_EQ(res.slides[1].title, "Legacy PPT 97-2003 Slide Two");
        ASSERT_EQ(res.slides[1].bodyBlocks.size(), 1u);
        EXPECT_EQ(res.slides[1].bodyBlocks[0], "Zero External Dependencies");

        // Zero file lock verification
        EXPECT_TRUE(std::filesystem::remove(pptPath, ec));
    }

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, HandlesMalformedCyclicAndEncryptedLegacyPptSafely) {
    using tools3000::core::OfficeAndPdfPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_LegacyPptBad_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    // 1. Truncated OLE2 file (128 bytes)
    std::vector<uint8_t> truncated(128, 0);
    const uint8_t sig[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    std::memcpy(truncated.data(), sig, 8);
    const auto truncPath = tempDir / L"truncated.ppt";
    industry_preview_test::writeAllBytes(truncPath, truncated.data(), truncated.size());
    const auto truncRes = OfficeAndPdfPreview::extractLegacyPptPresentationPreview(truncPath.wstring());
    EXPECT_FALSE(truncRes.ok);

    // 2. Malicious cyclic FAT chain (FAT[0] = 0 self-loop) -> must return cleanly without hanging
    auto cyclicBytes = industry_preview_test::buildOle2CompoundFileV3({
        {u"PowerPoint Document", std::vector<uint8_t>(600, 0x11)}
    }, false);
    ASSERT_GE(cyclicBytes.size(), 1024u);
    const size_t lastSecOff = cyclicBytes.size() - 512u;
    const uint32_t selfLoop = 0u;
    std::memcpy(cyclicBytes.data() + lastSecOff, &selfLoop, 4);
    const auto cyclicPath = tempDir / L"cyclic_fat.ppt";
    industry_preview_test::writeAllBytes(cyclicPath, cyclicBytes.data(), cyclicBytes.size());
    const auto cyclicRes = OfficeAndPdfPreview::extractLegacyPptPresentationPreview(cyclicPath.wstring());
    EXPECT_FALSE(cyclicRes.ok);

    // 3. Encrypted OLE2 PPT via Current User encrypted headerToken (0xF3D1C4DF)
    std::vector<uint8_t> encCurBody;
    industry_preview_test::appendLe32(encCurBody, 0x14u);
    industry_preview_test::appendLe32(encCurBody, 0xF3D1C4DFu); // Encrypted token
    industry_preview_test::appendLe32(encCurBody, 0u);
    const auto encCurStream = industry_preview_test::makePptRecord(0u, 0u, 0x0FF6u, encCurBody);
    const auto encPptBytes = industry_preview_test::buildOle2CompoundFileV3({
        {u"Current User", encCurStream},
        {u"PowerPoint Document", industry_preview_test::makePptTextBytesAtom("Hidden")}
    }, false);
    const auto encPptPath = tempDir / L"encrypted_curuser.ppt";
    industry_preview_test::writeAllBytes(encPptPath, encPptBytes.data(), encPptBytes.size());
    const auto encRes = OfficeAndPdfPreview::extractLegacyPptPresentationPreview(encPptPath.wstring());
    EXPECT_FALSE(encRes.ok);
    EXPECT_TRUE(encRes.encryptedOrUnsupported);

    // 4. Encrypted OLE2 PPT via RT_DocumentEncryptionAtom (0x2F18)
    const auto encAtomStream = industry_preview_test::makePptRecord(0u, 0u, 0x2F18u, {1, 2, 3, 4});
    const auto encAtomBytes = industry_preview_test::buildOle2CompoundFileV3({
        {u"PowerPoint Document", encAtomStream}
    }, false);
    const auto encAtomPath = tempDir / L"encrypted_atom.ppt";
    industry_preview_test::writeAllBytes(encAtomPath, encAtomBytes.data(), encAtomBytes.size());
    const auto encAtomRes = OfficeAndPdfPreview::extractLegacyPptPresentationPreview(encAtomPath.wstring());
    EXPECT_FALSE(encAtomRes.ok);
    EXPECT_TRUE(encAtomRes.encryptedOrUnsupported);

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, OfficePdfWorkerExtensionCacheKeyAndLruEviction) {
    using tools3000::ui::isOfficePdfConvertibleExtension;
    using tools3000::ui::computeOfficePdfCacheKey;
    using tools3000::ui::pruneOfficePdfCacheDirectory;

    // 1. Convertible extension allowlist coverage
    for (const char* ext : {"ppt", "pptx", "pptm", "ppsx", "dps", "doc", "docx", "docm", "wps", "rtf"}) {
        EXPECT_TRUE(isOfficePdfConvertibleExtension(ext)) << "ext=" << ext;
    }
    for (const char* ext : {"", "pdf", "png", "jpg", "txt", "xlsx", "xls", "exe", "zip", ".ppt"}) {
        EXPECT_FALSE(isOfficePdfConvertibleExtension(ext)) << "ext=" << ext;
    }

    // 2. Deterministic SHA-256 cache key verification
    const std::string k1 = computeOfficePdfCacheKey(L"c:\\docs\\deck.ppt", 7700000ULL, 133500000000000000ULL);
    const std::string k2 = computeOfficePdfCacheKey(L"c:\\docs\\deck.ppt", 7700000ULL, 133500000000000000ULL);
    const std::string kDiffSize = computeOfficePdfCacheKey(L"c:\\docs\\deck.ppt", 7700001ULL, 133500000000000000ULL);
    const std::string kDiffTime = computeOfficePdfCacheKey(L"c:\\docs\\deck.ppt", 7700000ULL, 133500000000000001ULL);
    const std::string kDiffPath = computeOfficePdfCacheKey(L"d:\\docs\\deck.ppt", 7700000ULL, 133500000000000000ULL);

    EXPECT_EQ(k1.size(), 64u);
    EXPECT_EQ(k1, k2);
    EXPECT_NE(k1, kDiffSize);
    EXPECT_NE(k1, kDiffTime);
    EXPECT_NE(k1, kDiffPath);
    for (char c : k1) {
        const bool isLowerHex = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
        EXPECT_TRUE(isLowerHex);
    }

    // 3. LRU eviction by file count and total bytes
    std::error_code ec;
    const auto cacheDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_OfficePdfLru_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(cacheDir, ec);
    ASSERT_TRUE(std::filesystem::create_directories(cacheDir, ec));

    auto setMtime = [](const std::filesystem::path& p, uint64_t ticks) {
        HANDLE h = CreateFileW(p.wstring().c_str(), FILE_WRITE_ATTRIBUTES,
                               FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                               nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        ASSERT_NE(h, INVALID_HANDLE_VALUE);
        FILETIME ft{};
        ft.dwLowDateTime = static_cast<DWORD>(ticks & 0xFFFFFFFFULL);
        ft.dwHighDateTime = static_cast<DWORD>((ticks >> 32) & 0xFFFFFFFFULL);
        ASSERT_TRUE(SetFileTime(h, nullptr, nullptr, &ft));
        CloseHandle(h);
    };

    const std::string fakePdf1KB = "%PDF-1.7\n" + std::string(1015, 'A');
    const uint64_t baseTicks = 133500000000000000ULL;
    for (int i = 0; i < 6; ++i) {
        const auto p = cacheDir / (L"item_" + std::to_wstring(i) + L".pdf");
        industry_preview_test::writeAllBytes(p, fakePdf1KB.data(), fakePdf1KB.size());
        setMtime(p, baseTicks + static_cast<uint64_t>(i) * 10000000ULL); // item_0 oldest, item_5 newest
    }

    // Evict down to 3 files -> item_0, item_1, item_2 must be removed; item_3, item_4, item_5 kept
    pruneOfficePdfCacheDirectory(cacheDir, 3, 10ULL * 1024ULL * 1024ULL);
    EXPECT_FALSE(std::filesystem::exists(cacheDir / L"item_0.pdf", ec));
    EXPECT_FALSE(std::filesystem::exists(cacheDir / L"item_1.pdf", ec));
    EXPECT_FALSE(std::filesystem::exists(cacheDir / L"item_2.pdf", ec));
    EXPECT_TRUE(std::filesystem::exists(cacheDir / L"item_3.pdf", ec));
    EXPECT_TRUE(std::filesystem::exists(cacheDir / L"item_4.pdf", ec));
    EXPECT_TRUE(std::filesystem::exists(cacheDir / L"item_5.pdf", ec));

    // Evict down to 2048 bytes -> item_3 (oldest remaining) must be removed; item_4 & item_5 kept
    pruneOfficePdfCacheDirectory(cacheDir, 10, 2048ULL);
    EXPECT_FALSE(std::filesystem::exists(cacheDir / L"item_3.pdf", ec));
    EXPECT_TRUE(std::filesystem::exists(cacheDir / L"item_4.pdf", ec));
    EXPECT_TRUE(std::filesystem::exists(cacheDir / L"item_5.pdf", ec));

    std::filesystem::remove_all(cacheDir, ec);
}

#include "ui/QuickLookPreviewHost.h"

namespace industry_preview_test {

// ODA R2004/R18 LZ77 编码器（测试辅助：覆盖长字面量 0x00、短后向引用 0x40..0xFF、2 字节偏移 0x21..0x3F 与 0x11 结束符）
std::vector<uint8_t> compressDwgR2004Lz77ForTest(const std::vector<uint8_t>& plain) {
    std::vector<uint8_t> out;
    if (plain.size() < 4u) return out;
    auto emitLiteralRun = [&](const uint8_t* ptr, size_t len) {
        if (len < 4u) return;
        const size_t adj = len - 3u;
        if (adj <= 0x0Fu) {
            out.push_back(static_cast<uint8_t>(adj));
        } else {
            out.push_back(0x00u);
            size_t rem = adj - 0x0Fu;
            while (rem > 0xFFu) {
                out.push_back(0x00u);
                rem -= 0xFFu;
            }
            out.push_back(static_cast<uint8_t>(rem));
        }
        out.insert(out.end(), ptr, ptr + len);
    };

    size_t i = 0;
    size_t litStart = 0;
    while (i < plain.size()) {
        size_t bestOff = 0;
        size_t bestLen = 0;
        if (i >= 4u && (i - litStart) >= 4u) {
            const size_t maxLookback = (std::min<size_t>)(i, 1024u);
            for (size_t dist = 1; dist <= maxLookback; ++dist) {
                size_t mLen = 0;
                while (mLen < 33u && i + mLen < plain.size() && plain[i - dist + mLen] == plain[i + mLen]) {
                    ++mLen;
                }
                if (mLen >= 4u && mLen > bestLen) {
                    bestLen = mLen;
                    bestOff = dist;
                    if (bestLen >= 33u) break;
                }
            }
        }

        if (bestLen >= 4u) {
            emitLiteralRun(plain.data() + litStart, i - litStart);
            const uint32_t encOff = static_cast<uint32_t>(bestOff - 1u);
            if (bestLen <= 14u && encOff <= 1023u) {
                const uint8_t op1 = static_cast<uint8_t>(((bestLen + 1u) << 4) | ((encOff & 0x03u) << 2));
                const uint8_t op2 = static_cast<uint8_t>((encOff >> 2) & 0xFFu);
                out.push_back(op1);
                out.push_back(op2);
            } else {
                const size_t clampedLen = (std::min<size_t>)(bestLen, 33u);
                out.push_back(static_cast<uint8_t>(0x20u | (clampedLen - 2u)));
                out.push_back(static_cast<uint8_t>((encOff & 0x3Fu) << 2));
                out.push_back(static_cast<uint8_t>((encOff >> 6) & 0xFFu));
                bestLen = clampedLen;
            }
            i += bestLen;
            litStart = i;
        } else {
            ++i;
        }
    }

    if (litStart < plain.size()) {
        const size_t rem = plain.size() - litStart;
        if (rem >= 4u) {
            emitLiteralRun(plain.data() + litStart, rem);
        } else {
            out.clear();
            emitLiteralRun(plain.data(), plain.size());
        }
    }

    out.push_back(0x11u); // R2004 LZ77 stream terminator
    return out;
}

void appendMaskedR2004PageHeader(
    std::vector<uint8_t>& fileBuf,
    uint32_t sectionNumber,
    uint32_t dataSize,
    uint32_t pageSize,
    uint64_t startOffset) {
    const uint32_t pageOff = static_cast<uint32_t>(fileBuf.size());
    const uint32_t mask = 0x4164536Bu ^ pageOff;
    const uint32_t words[8] = {
        0x4163043Bu,
        sectionNumber,
        dataSize,
        pageSize,
        static_cast<uint32_t>(startOffset & 0xFFFFFFFFULL),
        static_cast<uint32_t>((startOffset >> 32) & 0xFFFFFFFFULL),
        0u,
        0u
    };
    for (uint32_t w : words) {
        appendLe32(fileBuf, w ^ mask);
    }
}

std::vector<uint8_t> makeMinimalJpegWithSof0(uint16_t w, uint16_t h) {
    std::vector<uint8_t> jpg = {
        0xFF, 0xD8,
        0xFF, 0xE0, 0x00, 0x10, 'J', 'F', 'I', 'F', 0x00, 0x01,
        0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
        0xFF, 0xC0, 0x00, 0x0B, 0x08
    };
    appendBe16(jpg, h);
    appendBe16(jpg, w);
    jpg.push_back(0x01);
    jpg.push_back(0x01);
    jpg.push_back(0x11);
    jpg.push_back(0x00);
    jpg.push_back(0xFF);
    jpg.push_back(0xD9);
    return jpg;
}

std::vector<uint8_t> makeAldusPlaceableWmfBytes(int16_t widthUnits, int16_t heightUnits) {
    HDC hMetaDc = CreateMetaFileW(nullptr);
    if (!hMetaDc) return {};
    SetMapMode(hMetaDc, MM_ANISOTROPIC);
    SetWindowOrgEx(hMetaDc, 0, 0, nullptr);
    SetWindowExtEx(hMetaDc, widthUnits, heightUnits, nullptr);
    Rectangle(hMetaDc, 20, 20, widthUnits - 20, heightUnits - 20);
    MoveToEx(hMetaDc, 0, 0, nullptr);
    LineTo(hMetaDc, widthUnits, heightUnits);
    HMETAFILE hmf = CloseMetaFile(hMetaDc);
    if (!hmf) return {};

    const UINT rawSize = GetMetaFileBitsEx(hmf, 0, nullptr);
    std::vector<uint8_t> rawWmf(rawSize);
    if (rawSize > 0) {
        GetMetaFileBitsEx(hmf, rawSize, rawWmf.data());
    }
    DeleteMetaFile(hmf);
    if (rawWmf.size() < 18u) return {};

    // 22-byte Aldus Placeable Header (0x9AC6CDD7 little-endian)
    std::vector<uint8_t> apm;
    apm.reserve(22u + rawWmf.size());
    appendLe32(apm, 0x9AC6CDD7u);
    appendLe16(apm, 0u);
    appendLe16(apm, 0u);
    appendLe16(apm, 0u);
    appendLe16(apm, static_cast<uint16_t>(widthUnits));
    appendLe16(apm, static_cast<uint16_t>(heightUnits));
    appendLe16(apm, 1440u);
    appendLe32(apm, 0u);
    appendLe16(apm, 0u);
    apm.insert(apm.end(), rawWmf.begin(), rawWmf.end());
    return apm;
}

std::vector<uint8_t> makeBareRle8Dib(uint32_t w, uint32_t h) {
    std::vector<uint8_t> rle;
    for (uint32_t y = 0; y < h; ++y) {
        rle.push_back(static_cast<uint8_t>(w));
        rle.push_back(1u);
        rle.push_back(0u);
        rle.push_back(0u);
    }
    rle.push_back(0u);
    rle.push_back(1u);

    std::vector<uint8_t> dib;
    appendLe32(dib, 40u);
    appendLe32(dib, w);
    appendLe32(dib, h);
    appendLe16(dib, 1u);
    appendLe16(dib, 8u);
    appendLe32(dib, 1u); // BI_RLE8
    appendLe32(dib, static_cast<uint32_t>(rle.size()));
    appendLe32(dib, 2835u);
    appendLe32(dib, 2835u);
    appendLe32(dib, 2u);
    appendLe32(dib, 0u);
    dib.insert(dib.end(), {255, 255, 255, 0, 180, 140, 20, 0});
    dib.insert(dib.end(), rle.begin(), rle.end());
    return dib;
}

} // namespace industry_preview_test

TEST(IndustryPreviewTest, ExtractsDwgSequentialPayloadR2004Lz77MultiPageAndFallbackScan) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_DwgAdv_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    const uint8_t sentinel[16] = {
        0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28,
        0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B
    };

    // 1. AC1032 sequential payload DWG (entryStart = 0, code 1 header + code 6 PNG)
    {
        const auto png = industry_preview_test::makeTinyValidPng(140, 100, 16, 130, 210);
        std::vector<uint8_t> dwg(0x80, 0);
        std::memcpy(dwg.data(), "AC1032", 6);
        const uint32_t seeker = 0x80u;
        std::memcpy(dwg.data() + 0x0D, &seeker, 4);

        dwg.insert(dwg.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(1u + 18u + 48u + png.size()));
        dwg.push_back(2u);
        dwg.push_back(1u);
        industry_preview_test::appendLe32(dwg, 0u);
        industry_preview_test::appendLe32(dwg, 48u);
        dwg.push_back(6u);
        industry_preview_test::appendLe32(dwg, 0u);
        industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(png.size()));
        dwg.insert(dwg.end(), 48u, 0x2Au);
        dwg.insert(dwg.end(), png.begin(), png.end());

        const auto p = tempDir / L"seq_ac1032.dwg";
        industry_preview_test::writeAllBytes(p, dwg.data(), dwg.size());

        const auto res = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(res.ok);
        EXPECT_EQ(res.formatLabel, "AutoCAD 2018+ / TArch");
        EXPECT_EQ(res.width, 140u);
        EXPECT_EQ(res.height, 100u);
        EXPECT_EQ(res.dataUri.rfind("data:image/png;base64,", 0), 0u);
    }

    // 2. R2004 Data Section Page Header (XOR 0x4164536B ^ off -> 0x4163043B) + LZ77 compressed AcDb:Preview
    {
        const auto png = industry_preview_test::makeTinyValidPng(112, 84, 240, 120, 40);
        std::vector<uint8_t> plainPreview;
        plainPreview.insert(plainPreview.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(plainPreview, static_cast<uint32_t>(1u + 18u + 64u + png.size()));
        plainPreview.push_back(2u);
        plainPreview.push_back(1u);
        industry_preview_test::appendLe32(plainPreview, 0u);
        industry_preview_test::appendLe32(plainPreview, 64u);
        plainPreview.push_back(6u);
        industry_preview_test::appendLe32(plainPreview, 0u);
        industry_preview_test::appendLe32(plainPreview, static_cast<uint32_t>(png.size()));
        plainPreview.insert(plainPreview.end(), 64u, 0x33u);
        plainPreview.insert(plainPreview.end(), png.begin(), png.end());
        plainPreview.insert(plainPreview.end(), 32u, 0x00u);

        const auto comp = industry_preview_test::compressDwgR2004Lz77ForTest(plainPreview);
        ASSERT_FALSE(comp.empty());

        std::vector<uint8_t> dwg(0x100, 0);
        std::memcpy(dwg.data(), "AC1027", 6);
        const uint32_t seeker = 0x100u;
        std::memcpy(dwg.data() + 0x0D, &seeker, 4);

        const uint32_t paddedPageSize = static_cast<uint32_t>((32u + comp.size() + 31u) & ~size_t(31u));
        industry_preview_test::appendMaskedR2004PageHeader(
            dwg, 5u, static_cast<uint32_t>(comp.size()), paddedPageSize, 0u);
        dwg.insert(dwg.end(), comp.begin(), comp.end());
        dwg.resize(0x100u + paddedPageSize, 0u);

        const auto p = tempDir / L"r2004_lz77_ac1027.dwg";
        industry_preview_test::writeAllBytes(p, dwg.data(), dwg.size());

        const auto res = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(res.ok);
        EXPECT_EQ(res.formatLabel, "AutoCAD 2013");
        EXPECT_EQ(res.width, 112u);
        EXPECT_EQ(res.height, 84u);
        EXPECT_EQ(res.dataUri.rfind("data:image/png;base64,", 0), 0u);
    }

    // 3. Multi-page R2004 compressed AcDb:Preview spanning 2 contiguous pages
    {
        const auto png = industry_preview_test::makeTinyValidPng(160, 120, 60, 180, 90);
        std::vector<uint8_t> plainPreview;
        plainPreview.insert(plainPreview.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(plainPreview, static_cast<uint32_t>(1u + 9u + png.size()));
        plainPreview.push_back(1u);
        plainPreview.push_back(6u);
        industry_preview_test::appendLe32(plainPreview, 0u);
        industry_preview_test::appendLe32(plainPreview, static_cast<uint32_t>(png.size()));
        plainPreview.insert(plainPreview.end(), png.begin(), png.end());

        const size_t splitAt = plainPreview.size() / 2u;
        std::vector<uint8_t> part1(plainPreview.begin(), plainPreview.begin() + static_cast<std::ptrdiff_t>(splitAt));
        std::vector<uint8_t> part2(plainPreview.begin() + static_cast<std::ptrdiff_t>(splitAt), plainPreview.end());
        const auto comp1 = industry_preview_test::compressDwgR2004Lz77ForTest(part1);
        const auto comp2 = industry_preview_test::compressDwgR2004Lz77ForTest(part2);

        std::vector<uint8_t> dwg(0x120, 0);
        std::memcpy(dwg.data(), "AC1032", 6);
        const uint32_t seeker = 0x120u;
        std::memcpy(dwg.data() + 0x0D, &seeker, 4);

        const uint32_t page1Size = static_cast<uint32_t>((32u + comp1.size() + 31u) & ~size_t(31u));
        industry_preview_test::appendMaskedR2004PageHeader(
            dwg, 5u, static_cast<uint32_t>(comp1.size()), page1Size, 0u);
        dwg.insert(dwg.end(), comp1.begin(), comp1.end());
        dwg.resize(0x120u + page1Size, 0u);

        const size_t page2Start = dwg.size();
        const uint32_t page2Size = static_cast<uint32_t>((32u + comp2.size() + 31u) & ~size_t(31u));
        industry_preview_test::appendMaskedR2004PageHeader(
            dwg, 5u, static_cast<uint32_t>(comp2.size()), page2Size, splitAt);
        dwg.insert(dwg.end(), comp2.begin(), comp2.end());
        dwg.resize(page2Start + page2Size, 0u);

        const auto p = tempDir / L"r2004_multipage.dwg";
        industry_preview_test::writeAllBytes(p, dwg.data(), dwg.size());

        const auto res = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(res.ok);
        EXPECT_EQ(res.width, 160u);
        EXPECT_EQ(res.height, 120u);
        EXPECT_EQ(res.dataUri.rfind("data:image/png;base64,", 0), 0u);
    }

    // 4. previewBuf fallback embedded PNG scan + tail 1 MiB fallback scan when imageSeeker == 0
    {
        const auto fallbackPng = industry_preview_test::makeTinyValidPng(88, 66, 90, 90, 210);
        std::vector<uint8_t> dwg(0x80, 0);
        std::memcpy(dwg.data(), "AC1018", 6);
        const uint32_t seeker = 0x80u;
        std::memcpy(dwg.data() + 0x0D, &seeker, 4);
        dwg.insert(dwg.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(dwg, 24u);
        dwg.push_back(1u);
        dwg.push_back(1u);
        industry_preview_test::appendLe32(dwg, 0u);
        industry_preview_test::appendLe32(dwg, 8u);
        dwg.insert(dwg.end(), 64u, 0x77u);
        dwg.insert(dwg.end(), fallbackPng.begin(), fallbackPng.end());

        const auto p = tempDir / L"fallback_in_buf.dwg";
        industry_preview_test::writeAllBytes(p, dwg.data(), dwg.size());
        const auto res = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(res.ok);
        EXPECT_EQ(res.width, 88u);
        EXPECT_EQ(res.height, 66u);
    }
    {
        const auto tailPng = industry_preview_test::makeTinyValidPng(104, 76, 30, 200, 150);
        std::vector<uint8_t> bigDwg(1150u * 1024u, 0u);
        std::memcpy(bigDwg.data(), "AC1032", 6);
        bigDwg.insert(bigDwg.end(), tailPng.begin(), tailPng.end());
        bigDwg.insert(bigDwg.end(), 64u, 0u);

        const auto p = tempDir / L"tail_scan_zero_seeker.dwg";
        industry_preview_test::writeAllBytes(p, bigDwg.data(), bigDwg.size());
        const auto res = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(res.ok);
        EXPECT_EQ(res.width, 104u);
        EXPECT_EQ(res.height, 76u);
    }

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ExtractsDwgWmfAldusAndRle8DibWithZeroGdiLeak) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_DwgWmfDib_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    const uint8_t sentinel[16] = {
        0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28,
        0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B
    };

    // 1. WMF (code == 3) with 22-byte Aldus Placeable Header (2:1 aspect ratio) + GDI leak check
    const auto wmfBytes = industry_preview_test::makeAldusPlaceableWmfBytes(2000, 1000);
    ASSERT_GT(wmfBytes.size(), 40u);
    {
        std::vector<uint8_t> dwg(0x80, 0);
        std::memcpy(dwg.data(), "AC1018", 6);
        const uint32_t seeker = 0x80u;
        std::memcpy(dwg.data() + 0x0D, &seeker, 4);
        dwg.insert(dwg.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(10u + wmfBytes.size()));
        dwg.push_back(1u);
        dwg.push_back(3u);
        industry_preview_test::appendLe32(dwg, 0u);
        industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(wmfBytes.size()));
        dwg.insert(dwg.end(), wmfBytes.begin(), wmfBytes.end());

        const auto p = tempDir / L"aldus_wmf.dwg";
        industry_preview_test::writeAllBytes(p, dwg.data(), dwg.size());

        const auto warmup = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(warmup.ok);
        EXPECT_EQ(warmup.dataUri.rfind("data:image/png;base64,", 0), 0u);
        EXPECT_EQ(warmup.width, 800u);
        EXPECT_EQ(warmup.height, 400u);

        const DWORD gdiBefore = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        for (int iter = 0; iter < 3; ++iter) {
            const auto r = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
            EXPECT_TRUE(r.ok);
        }
        const DWORD gdiAfter = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        EXPECT_LE(gdiAfter, gdiBefore + 1u);
    }

    // 2. BI_RLE8 compressed DIB (code == 2) -> decoded via WIC to PNG DataURI
    {
        const auto rleDib = industry_preview_test::makeBareRle8Dib(16, 16);
        std::vector<uint8_t> dwg(0x80, 0);
        std::memcpy(dwg.data(), "AC1024", 6);
        const uint32_t seeker = 0x80u;
        std::memcpy(dwg.data() + 0x0D, &seeker, 4);
        dwg.insert(dwg.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(10u + rleDib.size()));
        dwg.push_back(1u);
        dwg.push_back(2u);
        industry_preview_test::appendLe32(dwg, 0u);
        industry_preview_test::appendLe32(dwg, static_cast<uint32_t>(rleDib.size()));
        dwg.insert(dwg.end(), rleDib.begin(), rleDib.end());

        const auto p = tempDir / L"rle8_dib.dwg";
        industry_preview_test::writeAllBytes(p, dwg.data(), dwg.size());

        const auto res = DesignAndCadPreview::extractCadOr3dSnapshotPreview(p.wstring(), "dwg", false);
        ASSERT_TRUE(res.ok);
        EXPECT_EQ(res.formatLabel, "AutoCAD 2010");
        EXPECT_EQ(res.width, 16u);
        EXPECT_EQ(res.height, 16u);
        EXPECT_EQ(res.dataUri.rfind("data:image/png;base64,", 0), 0u);
    }

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, ExtractsDwfDwfxZipThumbnailsDwtDwsLabelsAndSlddrwSnapshot) {
    using tools3000::core::DesignAndCadPreview;
    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_CadExt_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    const uint8_t sentinel[16] = {
        0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28,
        0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B
    };
    const auto pngSnap = industry_preview_test::makeTinyValidPng(128, 96, 15, 110, 220);

    // 1. .dwt (AutoCAD Template) & .dws (AutoCAD Standards)
    {
        std::vector<uint8_t> raw(0x80, 0);
        std::memcpy(raw.data(), "AC1032", 6);
        const uint32_t seeker = 0x80u;
        std::memcpy(raw.data() + 0x0D, &seeker, 4);
        raw.insert(raw.end(), std::begin(sentinel), std::end(sentinel));
        industry_preview_test::appendLe32(raw, static_cast<uint32_t>(10u + pngSnap.size()));
        raw.push_back(1u);
        raw.push_back(6u);
        industry_preview_test::appendLe32(raw, 0u);
        industry_preview_test::appendLe32(raw, static_cast<uint32_t>(pngSnap.size()));
        raw.insert(raw.end(), pngSnap.begin(), pngSnap.end());

        const auto dwtPath = tempDir / L"sheet_a3.dwt";
        industry_preview_test::writeAllBytes(dwtPath, raw.data(), raw.size());
        const auto dwtRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(dwtPath.wstring(), "dwt", false);
        ASSERT_TRUE(dwtRes.ok);
        EXPECT_EQ(dwtRes.formatLabel, "AutoCAD Template");
        EXPECT_EQ(dwtRes.width, 128u);
        EXPECT_EQ(dwtRes.height, 96u);

        const auto dwsPath = tempDir / L"layer_std.dws";
        industry_preview_test::writeAllBytes(dwsPath, raw.data(), raw.size());
        const auto dwsRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(dwsPath.wstring(), "dws", false);
        ASSERT_TRUE(dwsRes.ok);
        EXPECT_EQ(dwsRes.formatLabel, "AutoCAD Standards");
        EXPECT_EQ(dwsRes.width, 128u);
        EXPECT_EQ(dwsRes.height, 96u);
    }

    // 2. .dwf ZIP PNG thumbnail & .dwfx ZIP JPEG thumbnail
    {
        const auto tinyIcon = industry_preview_test::makeTinyValidPng(16, 16, 120, 120, 120);
        const auto dwfPath = tempDir / L"assembly_sheet.dwf";
        industry_preview_test::writeBinaryZipArchive(dwfPath, {
            {"com.autodesk.dwf.ePlotGlobal/icon.png", tinyIcon},
            {"com.autodesk.dwf.ePlotGlobal/thumbnail.png", pngSnap}
        });
        const auto dwfRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(dwfPath.wstring(), "dwf", false);
        ASSERT_TRUE(dwfRes.ok);
        EXPECT_EQ(dwfRes.formatLabel, "Autodesk DWF");
        EXPECT_EQ(dwfRes.width, 128u);
        EXPECT_EQ(dwfRes.height, 96u);
        EXPECT_EQ(dwfRes.dataUri.rfind("data:image/png;base64,", 0), 0u);

        const auto jpgThumb = industry_preview_test::makeMinimalJpegWithSof0(96, 64);
        const auto dwfxPath = tempDir / L"model_publish.dwfx";
        industry_preview_test::writeBinaryZipArchive(dwfxPath, {
            {"docProps/thumbnail.jpeg", jpgThumb}
        });
        const auto dwfxRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(dwfxPath.wstring(), "dwfx", false);
        ASSERT_TRUE(dwfxRes.ok);
        EXPECT_EQ(dwfxRes.formatLabel, "Autodesk DWFx");
        EXPECT_EQ(dwfxRes.width, 96u);
        EXPECT_EQ(dwfxRes.height, 64u);
        EXPECT_EQ(dwfxRes.dataUri.rfind("data:image/jpeg;base64,", 0), 0u);
    }

    // 3. .slddrw SolidWorks Drawing embedded PNG snapshot
    {
        std::vector<uint8_t> slddrw = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
        slddrw.insert(slddrw.end(), 64u, 0x5Au);
        slddrw.insert(slddrw.end(), pngSnap.begin(), pngSnap.end());
        const auto slddrwPath = tempDir / L"housing_2d.slddrw";
        industry_preview_test::writeAllBytes(slddrwPath, slddrw.data(), slddrw.size());

        const auto slddrwRes = DesignAndCadPreview::extractCadOr3dSnapshotPreview(slddrwPath.wstring(), "slddrw", false);
        ASSERT_TRUE(slddrwRes.ok);
        EXPECT_EQ(slddrwRes.formatLabel, "SolidWorks Drawing");
        EXPECT_EQ(slddrwRes.width, 128u);
        EXPECT_EQ(slddrwRes.height, 96u);
    }

    std::filesystem::remove_all(tempDir, ec);
}

TEST(IndustryPreviewTest, NativeShellPreviewExtensionMatrixCoversOfficeAndCad) {
    using tools3000::ui::isNativeCadPreviewExtension;
    using tools3000::ui::isNativeOfficePreviewExtension;
    using tools3000::ui::isNativeShellPreviewExtension;

    for (const char* cadExt : {"dwg", "dwt", "dws", "dxf", "dwf", "dwfx", "sldprt", "sldasm", "slddrw", "skp"}) {
        EXPECT_TRUE(isNativeCadPreviewExtension(cadExt)) << "cadExt=" << cadExt;
        EXPECT_TRUE(isNativeShellPreviewExtension(cadExt)) << "cadExt=" << cadExt;
        EXPECT_FALSE(isNativeOfficePreviewExtension(cadExt)) << "cadExt=" << cadExt;
    }

    for (const char* officeExt : {"doc", "docx", "xlsx", "pptx", "wps", "et", "dps", "rtf"}) {
        EXPECT_TRUE(isNativeOfficePreviewExtension(officeExt)) << "officeExt=" << officeExt;
        EXPECT_TRUE(isNativeShellPreviewExtension(officeExt)) << "officeExt=" << officeExt;
        EXPECT_FALSE(isNativeCadPreviewExtension(officeExt)) << "officeExt=" << officeExt;
    }

    for (const char* otherExt : {"", "png", "jpg", "pdf", "txt", "exe", "zip", ".dwg"}) {
        EXPECT_FALSE(isNativeCadPreviewExtension(otherExt)) << "otherExt=" << otherExt;
        EXPECT_FALSE(isNativeOfficePreviewExtension(otherExt)) << "otherExt=" << otherExt;
        EXPECT_FALSE(isNativeShellPreviewExtension(otherExt)) << "otherExt=" << otherExt;
    }
}
