#pragma once
#include "core/utils/Export.h"
#include <cstdint>
#include <string>
#include <vector>

namespace tools3000::core {

struct SpreadsheetMergeRange {
    uint32_t startRow = 0;
    uint32_t startCol = 0;
    uint32_t endRow = 0;
    uint32_t endCol = 0;
};

struct SpreadsheetSheetPreview {
    std::string name;
    std::vector<std::vector<std::string>> rows;
    std::vector<SpreadsheetMergeRange> merges;
    std::vector<double> colWidths;
    bool truncatedRows = false;
    bool truncatedCols = false;
};

struct SpreadsheetPreviewResult {
    bool ok = false;
    bool encryptedOrUnsupported = false;
    bool truncatedSheets = false;
    size_t totalSheetCount = 0;
    std::vector<SpreadsheetSheetPreview> sheets;
};

struct DocumentPreviewResult {
    bool ok = false;
    bool encryptedOrUnsupported = false;
    bool truncated = false;
    bool emptyDocument = false;
    bool hasInlineImageMarkers = false;
    std::string markdownText;
    std::vector<std::string> embeddedImages;
};

struct PresentationSlideTable {
    std::vector<std::vector<std::string>> rows;
};

struct PresentationSlidePreview {
    int slideNumber = 0;
    std::string title;
    std::vector<std::string> bodyBlocks;
    std::vector<PresentationSlideTable> tables;
    std::vector<std::string> images;
    std::string notes;
};

struct PresentationPreviewResult {
    bool ok = false;
    bool encryptedOrUnsupported = false;
    bool truncated = false;
    bool emptyPresentation = false;
    double slideAspectRatio = 16.0 / 9.0;
    size_t totalSlideCount = 0;
    std::vector<PresentationSlidePreview> slides;
};

struct PdfPreviewResult {
    bool ok = false;
    bool passwordProtected = false;
    uint32_t totalPageCount = 0;
    std::vector<std::string> pageDataUris;
};

struct PdfSinglePageResult {
    bool ok = false;
    bool passwordProtected = false;
    uint32_t totalPageCount = 0;
    uint32_t pageIndex = 0;
    std::string pageDataUri;
};

class TOOLS3000CORE_API OfficeAndPdfPreview {
public:
    static SpreadsheetPreviewResult extractXlsxPreview(
        const std::wstring& filePath,
        size_t maxSheets = 24,
        size_t maxRowsPerSheet = 200,
        size_t maxColsPerRow = 64);

    static DocumentPreviewResult extractDocxOrPptxPreview(
        const std::wstring& filePath,
        const std::string& lowerExt,
        size_t maxChars = 131072);

    static PresentationPreviewResult extractPptxPresentationPreview(
        const std::wstring& filePath,
        size_t maxSlides = 40);

    static PresentationPreviewResult extractLegacyPptPresentationPreview(
        const std::wstring& filePath,
        size_t maxSlides = 40);

    static DocumentPreviewResult extractLegacyOfficePreview(
        const std::wstring& filePath,
        size_t maxChars = 131072);

    static PdfPreviewResult renderPdfPreviewPages(
        const std::wstring& filePath,
        uint32_t maxPages = 6,
        uint32_t targetWidthPx = 1240);

    static PdfSinglePageResult renderPdfSinglePage(
        const std::wstring& filePath,
        uint32_t pageIndex,
        uint32_t targetWidthPx = 1440);

    static PdfPreviewResult renderPdfPreviewPagesFromMemory(
        const uint8_t* pdfBytes,
        size_t pdfSize,
        uint32_t maxPages = 6,
        uint32_t targetWidthPx = 1240);

    static PdfPreviewResult renderAiOrEpsPreviewPages(
        const std::wstring& filePath,
        uint32_t maxPages = 6,
        uint32_t targetWidthPx = 1240);
};

} // namespace tools3000::core
