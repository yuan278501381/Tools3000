#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrWorkbenchDocument — OCR 工作台不可变底稿、行级多对多溯源、事务级 Undo/Redo、
//                        智能文本净化与表格同步领域模型
//
// 职责:
//   1. 永久保存不可变原始识别底稿 (m_originalOcrLines / m_originalRawText)，任何编辑/净化/模式切换绝不污染底稿
//   2. 维护行级多对多溯源模型 DocumentRow { text, sourceOcrLineIds, paragraphBreakBefore }，
//      在去空行、智能去空格、简繁互转、正则替换、拆行、并行等全操作下 100% 保持左右画布双向高亮联动
//   3. 以 paragraphBreakBefore 语义承载段落分隔，彻底消灭撤销/编辑时凭空炸出的幽灵空行
//   4. 提供完整事务级 Undo / Redo / 还原原文与诚实无变化拦截（无改动绝不入栈）
//   5. 提供表格导出/复制同步引擎：无编辑时零开销复用原表，校对/净化后精准同步更新对应单元格
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRWORKBENCHDOCUMENT_H
#define TOOLS3000_OCR_OCRWORKBENCHDOCUMENT_H

#include "ocr/OcrEngine.h"
#include "ocr/OcrParagraphMergePolicy.h"
#include "ocr/OcrTableReconstructor.h"
#include "core/text/ChineseScriptConverter.h"

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::ocr {

struct DocumentRow {
    std::wstring text;
    /// 关联的左侧原始 OCR 物理行索引（升序去重，支持 1:1、多对一合并、一对多拆行、多对多并行）
    std::vector<int> sourceOcrLineIds;
    /// 序列化时在本行前输出空行分隔 (\n\n)，UI 渲染表现为空隙段距，不额外生成幽灵空行
    bool paragraphBreakBefore = false;

    bool operator==(const DocumentRow& other) const noexcept = default;
};

struct DocumentSnapshot {
    std::vector<DocumentRow> rows;
    bool mergeParagraphs = false;
    bool preserveRawExact = false;

    bool operator==(const DocumentSnapshot& other) const noexcept = default;
};

struct DocumentTextPos {
    int line = -1;
    uint32_t offset = 0;

    bool isValid() const noexcept { return line >= 0; }
};

struct DocumentEditOutcome {
    bool changed = false;
    DocumentTextPos newAnchor{};
    DocumentTextPos newCaret{};
    int firstAffectedRow = -1;
    int lastAffectedRow = -1;
    bool replacedInPlace = false;
};

struct DocumentZhConvertOutcome {
    bool changed = false;
    bool toTraditional = false;
};

class OcrWorkbenchDocument {
public:
    static constexpr size_t kMaxUndoDepth = 64;

    /// 判断宽字符串是否仅由空白字符组成（含空格、Tab、CR/LF、NBSP U+00A0、全角空格 U+3000）
    static bool isBlankLine(std::wstring_view line) noexcept;

    /// 单行智能去多余空格：
    /// 1) 清理 CJK 之间、CJK 与中文全角标点之间、中文全角标点之间被 OCR 误插的多余空格
    /// 2) 压缩多连续空格 / NBSP / 全角空格为单空格（保护表格行内 \t 列分隔）
    /// 3) 保留英文单词 / 数字之间必要单空格
    /// 4) 保护纯代码/缩进列表的行首缩进，仅修剪行尾空白与非缩进多余前导空白
    static std::wstring smartCollapseSpacesInLine(std::wstring_view line,
                                                  bool preserveStructuredIndent = false);

    /// 纯函数：OCR 文本智能净化（去空行 / 智能去多余空格）
    static std::string cleanOcrText(std::string_view input,
                                    bool stripBlankLines,
                                    bool collapseSpaces);

    /// 纯函数：OCR 文本 ECMAScript 正则查找替换（非法表达式安全返回原文并置 outOk=false）
    static std::string regexReplaceOcrText(std::string_view input,
                                           std::string_view pattern,
                                           std::string_view replacement,
                                           bool& outOk);

    void clear();

    /// 载入新一轮识别结果，冻结不可变原始底稿并初始化文档行与表格溯源
    void load(const std::vector<OcrResult>& ocrLines,
              const std::string& rawText,
              OcrTextSource source,
              std::string defaultLineBreakMode,
              bool initialMergeParagraphs);

    /// 仅更新加载态占位文案（不入撤销栈）
    void setLoadingPlaceholder(const std::string& statusText);

    /// 切换「保留换行 / 智能合并段落」（绝不污染不可变底稿；已编辑时入撤销栈且合并保留行级溯源）
    bool setMergeParagraphs(bool enabled);

    /// 去除空行（过滤空白行并清除段间空行标志；无实际变化返回 false 且不入撤销栈）
    bool stripBlankLines();

    /// 智能去多余空格（逐行智能净化并 100% 保留行级溯源；无实际变化返回 false 且不入撤销栈）
    bool collapseExtraSpaces();

    /// 简繁互转（全文档统一方向，逐行更新并 100% 保留行级溯源；无变化不入撤销栈）
    DocumentZhConvertOutcome convertChineseScript(
        tools3000::core::text::ChineseConvertProfile profile);

    /// 查找正则替换（逐行替换保持溯源，支持替换产生拆行继承溯源；无变化/正则无效不入撤销栈）
    bool regexReplace(std::string_view pattern,
                      std::string_view replacement,
                      bool& outRegexValid);

    /// 在指定选区/光标处插入文本（支持多行拆行继承父行溯源）
    DocumentEditOutcome insertText(DocumentTextPos anchor,
                                   DocumentTextPos caret,
                                   const std::wstring& text);

    /// Backspace 删字/删选区/合并上一行（并行取 sourceOcrLineIds 去重有序并集）
    DocumentEditOutcome deleteBackward(DocumentTextPos anchor, DocumentTextPos caret);

    /// Delete 删字/删选区/合并下一行（并行取 sourceOcrLineIds 去重有序并集）
    DocumentEditOutcome deleteForward(DocumentTextPos anchor, DocumentTextPos caret);

    /// 删除闭区间 [startRow, endRow] 的整行（自动归一化顺序并钳制至合法范围；入撤销栈支持 Ctrl+Z / Ctrl+Y）
    /// 删完后若仍有剩余行，firstAffectedRow / lastAffectedRow 与 newAnchor / newCaret 平滑顺延至下一行（删末行落到新末行）；
    /// 若删光最后一行，安全退回空行集合且返回 firstAffectedRow = -1，绝不越界崩溃。
    DocumentEditOutcome deleteRowRange(int startRow, int endRow);

    /// ROI 局部重识结果按原图坐标有序原位替换重叠行或按 Y 序插入（入撤销栈可一键撤销）
    DocumentEditOutcome applyRoiReRecognize(const cv::Rect& imageRoi,
                                            const std::vector<OcrResult>& roiLines,
                                            const std::string& roiText);

    /// AI 多模态识图全文覆盖（入撤销栈，保留原始底稿，支持一键撤销或还原原文）
    bool replaceWithAiText(const std::string& markdownText);

    /// 事务级撤销 / 重做 / 还原不可变原始底稿
    bool undo();
    bool redo();
    bool restoreOriginal();

    bool canUndo() const noexcept { return !m_undoStack.empty(); }
    bool canRedo() const noexcept { return !m_redoStack.empty(); }
    bool canRestoreOriginal() const noexcept;
    bool isModifiedFromOriginal() const noexcept;

    // 只读查询与双向联动映射
    const std::vector<DocumentRow>& rows() const noexcept { return m_rows; }
    size_t rowCount() const noexcept { return m_rows.size(); }
    bool isMergeParagraphsEnabled() const noexcept { return m_mergeParagraphs; }
    const std::string& defaultLineBreakMode() const noexcept { return m_defaultLineBreakMode; }
    const std::string& textUtf8() const noexcept { return m_cachedUtf8; }
    const std::wstring& textWide() const noexcept { return m_cachedWide; }
    const std::string& originalRawTextUtf8() const noexcept { return m_originalRawText; }
    const std::vector<OcrResult>& originalOcrLines() const noexcept { return m_originalOcrLines; }

    /// 左侧画布 OCR 物理行 ID -> 右侧首个关联 DocumentRow 索引（不存在返回 -1）
    int primaryTextRowForOcrLine(int ocrLineId) const noexcept;
    /// 左侧画布 OCR 物理行 ID -> 右侧全部关联 DocumentRow 索引集合
    std::vector<int> textRowsForOcrLine(int ocrLineId) const;
    /// 右侧 DocumentRow 索引 -> 左侧关联的全部 OCR 物理行 ID 集合
    std::vector<int> ocrLinesForTextRow(int textRow) const;

    /// 是否存在有效表格（含无编辑快速路径与编辑后精准单元格同步）
    bool hasTable() const noexcept { return m_originalTable.isTable; }
    OcrTableGrid buildEffectiveTable() const;

private:
    struct CellProvenance {
        int ocrLineId = -1;
        int tabSubIndex = 0; // 该 OcrResult 按 \t 切分后的子段序号
    };

    DocumentSnapshot captureSnapshot() const;
    void restoreSnapshot(const DocumentSnapshot& snap);
    void pushUndoSnapshot();
    void rebuildRowsFromOriginal(bool merged);
    void syncSerializedCache();
    void indexOriginalTableProvenance();
    bool hasMultiLineStructuredIndentation() const noexcept;

    static std::vector<int> mergeSortedUniqueIds(const std::vector<int>& a,
                                                 const std::vector<int>& b);

    // 不可变原始识别底稿
    std::vector<OcrResult> m_originalOcrLines;
    std::string m_originalRawText;
    std::wstring m_originalRawWide;
    OcrTextSource m_originalSource = OcrTextSource::Notice;
    std::string m_defaultLineBreakMode = OcrEngine::kLineBreakModePreserve;
    bool m_layoutAligned = false;
    std::vector<bool> m_originalExplicitBlankBefore;
    OcrTableGrid m_originalTable;
    std::vector<std::vector<CellProvenance>> m_tableCellProvenance;
    std::vector<DocumentRow> m_baselinePreserveRows;
    std::vector<DocumentRow> m_baselineMergedRows;

    // 活跃文档状态与事务栈
    std::vector<DocumentRow> m_rows;
    bool m_mergeParagraphs = false;
    bool m_preserveRawExact = false;
    std::vector<DocumentSnapshot> m_undoStack;
    std::vector<DocumentSnapshot> m_redoStack;
    std::string m_cachedUtf8;
    std::wstring m_cachedWide;
};

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRWORKBENCHDOCUMENT_H
