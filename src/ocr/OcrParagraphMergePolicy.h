#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrParagraphMergePolicy.h — OCR 文本来源隔离与 2D 几何/文本双轨段落合并策略
//
// 职责：
//   1. 定义强类型内容来源 OcrTextSource（正文 / 二维码 / 精准选区 / 译文 / 加载态 / 状态提示），
//      保证只有真实 OCR 正文参与自动段落合并，绝不误合并多行二维码、局部选区或状态文案；
//   2. 提供统一页文本收集 collectOcrPageText 与安全剪贴板复制 copyOcrTextToClipboard，
//      100% 复用 /ocr/lineBreakMode 三档模式（preserve / smart_merge / single_line）；
//   3. 提供「2D 几何排版优先 + 纯文本启发式兜底」双轨段落合并引擎，并输出
//      lineToParagraph 物理行 -> 合并后非空显示行映射表，支撑 Split 左右对照精准高亮联动。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRPARAGRAPHMERGEPOLICY_H
#define TOOLS3000_OCR_OCRPARAGRAPHMERGEPOLICY_H

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::ocr {

struct OcrResult;
struct OcrQrResult;

/// OCR 文本内容来源（由识别/展示入口显式标注，防止非正文内容被误合并）
enum class OcrTextSource : uint8_t {
    Body = 0,        // OCR 识别出的文档正文
    QrCode = 1,      // 二维码 / 条码原始载荷（多行载荷绝不合并）
    Selection = 2,   // 用户精准选中的局部行或字符选区
    Translation = 3, // 翻译结果文本
    Loading = 4,     // 异步识别加载占位文案
    Notice = 5,      // 空结果 / 状态提示 / 错误提示
};

struct OcrPageText {
    std::string text;
    OcrTextSource source = OcrTextSource::Notice;
};

/// 仅当来源为 Body 且包含非空白字符时，才视作可参与自动段落合并的正文
inline bool isOcrBody(std::string_view text, OcrTextSource source) noexcept {
    return source == OcrTextSource::Body &&
           text.find_first_not_of(" \t\r\n") != std::string_view::npos;
}

/// 统一收集页面 OCR 正文（无有效正文时回退二维码载荷，并准确标注 OcrTextSource）
OcrPageText collectOcrPageText(const std::vector<OcrResult>& lines,
                               const std::vector<OcrQrResult>& qrCodes,
                               bool trailingCrlf = false);

/// 纯文本启发式智能段落合并（保留标题后断行、首行缩进、表格空单元格 Tab 与无尾随空行），
/// 可选输出按输入物理行索引的非空显示段落序号（空行对应 -1）
std::wstring smartMergeParagraphsText(const std::wstring& rawMultiLineText,
                                      std::vector<int>* lineToParagraph = nullptr);

/// 2D 几何排版优先智能段落合并：利用每行 OcrResult::box 的行高、列左右边界、视觉段距、
/// 首行缩进、居中/大字标题与 layoutRegionId 分栏信息精准判定真实换行；
/// 若缺乏有效几何坐标则自动无缝回退纯文本启发式。
/// lineToParagraph 长度与 lines 一致，空行对应 -1，非空行对应合并后非空显示行索引。
std::wstring smartMergeParagraphsWithLayout(const std::vector<OcrResult>& lines,
                                            std::vector<int>* lineToParagraph = nullptr,
                                            const std::vector<bool>* explicitBlankBefore = nullptr);

/// 按指定换行模式格式化纯文本（preserve / smart_merge / single_line），并可选输出物理行映射
std::wstring formatTextForLineBreakModeWithMap(const std::wstring& rawMultiLineText,
                                               std::string_view mode,
                                               std::vector<int>* lineToParagraph = nullptr);

/// 按指定换行模式格式化带 2D 几何坐标的 OCR 行列表，并可选输出每个 OcrResult 对应的显示行索引
std::wstring formatLayoutForLineBreakModeWithMap(const std::vector<OcrResult>& lines,
                                                 std::string_view mode,
                                                 std::vector<int>* lineToParagraph = nullptr,
                                                 const std::vector<bool>* explicitBlankBefore = nullptr);

/// 校验 rawText 的非空物理行序列是否与 layoutLines 逐一对齐；对齐时填充每条行前是否含显式空行
bool alignRawTextWithOcrLines(std::string_view rawText,
                              const std::vector<OcrResult>& layoutLines,
                              std::vector<bool>* outExplicitBlankBefore = nullptr);

/// 按来源与换行模式格式化待复制文本（非 Body 来源 100% 原样保留）
std::string formatOcrTextForClipboardWithSource(const std::string& raw,
                                                OcrTextSource source,
                                                std::string_view lineBreakMode,
                                                const std::vector<OcrResult>* layoutLines = nullptr);

/// 读取当前 /ocr/lineBreakMode 策略并安全写入系统剪贴板（空串不写入并返回 false）
bool copyOcrTextToClipboard(const std::string& raw,
                            OcrTextSource source,
                            const std::vector<OcrResult>* layoutLines = nullptr);

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRPARAGRAPHMERGEPOLICY_H
