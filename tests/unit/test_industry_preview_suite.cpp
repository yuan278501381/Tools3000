// ─────────────────────────────────────────────────────────────────────────────
// test_industry_preview_suite.cpp — 行业文件预览（CAD/Office/文本编码）领域单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <windows.h>
#include <zlib.h>

#include "core/utils/TextFilePreviewDecoder.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/DesignAndCadPreview.h"

#include <chrono>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <vector>

#include "test_industry_preview.inc"
