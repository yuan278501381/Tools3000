#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinInlineAnnotator.h — 贴图原地非模态二次标注会话引擎 (Issue #155)
//
// 核心设计原则（对标 Snipaste / PixPin 非模态钉图作画）：
//   1. 零全屏暗幕、零锁死桌面：直接在贴图窗口自身 1:1 原始像素空间作画，鼠标移出贴图可
//      随时浏览/滚动/点击/复制其他任意窗口内容，贴图始终置顶陪伴对照；
//   2. 画图与挪动贴图零冲突：支持「选择/移动」工具、Alt+左键拖拽或中键拖拽随时平移贴图，
//      给背后内容让路；
//   3. 单一事实源无损矢量：所有绘制直接写入 PinWindow 的 m_markupElements 并复用
//      MarkupEngine 与 PinWindow 撤销栈，保留独立可二次移动/删改矢量对象；
//   4. 零 HWND 强依赖：全部几何映射、图元构造、命中/拖拽、文字输入与浮条构建均为纯逻辑，
//      支持 100% 确定性离线单元测试。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PININLINEANNOTATOR_H
#define TOOLS3000_CAPTURE_PININLINEANNOTATOR_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/MarkupEngine.h"
#include "capture/PinFloatingBarWindow.h"

#include <d2d1.h>
#include <dwrite.h>
#include <opencv2/core.hpp>

#include <array>
#include <cstdint>
#include <string>
#include <vector>

namespace tools3000::capture {

/// 原地二次标注工具类型
enum class PinInlineTool : int {
    SelectMove = 0,
    Rectangle = 1,
    Ellipse = 2,
    Arrow = 3,
    Line = 4,
    Pen = 5,
    Highlight = 6,
    Mosaic = 7,
    Text = 8,
    Number = 9,
};

/// 贴图原地标注浮条命令 ID（与 PinWindow 交互按钮 ID 段隔离，起始 300）
namespace PinInlineCmd {
constexpr int kBase = 300;
constexpr int kToolSelectMove = 300;
constexpr int kToolRect = 301;
constexpr int kToolEllipse = 302;
constexpr int kToolArrow = 303;
constexpr int kToolLine = 304;
constexpr int kToolPen = 305;
constexpr int kToolHighlight = 306;
constexpr int kToolMosaic = 307;
constexpr int kToolText = 308;
constexpr int kToolNumber = 309;
constexpr int kColorBase = 320;  // 320..324 (5 常用高辨识颜色)
constexpr int kCycleThickness = 330;
constexpr int kUndo = 331;
constexpr int kRedo = 332;
constexpr int kOpenFullOverlay = 333;
constexpr int kDone = 334;
constexpr int kCancel = 335;
}  // namespace PinInlineCmd

struct PinInlineMouseOutcome {
    bool handled = false;
    bool allowPinWindowDrag = false;  // true = 交由 PinWindow 执行窗口平移拖拽
    bool elementsChanged = false;     // true = m_markupElements 已变更，需重新合成底图
    bool pushUndoBeforeChange = false;
    bool needRedraw = false;
    bool startCapture = false;
    bool releaseCapture = false;
    bool syncIme = false;
    bool finishAndCommit = false;
    bool finishAndCancel = false;
    bool openFullOverlay = false;
};

class PinInlineAnnotator {
public:
    static constexpr size_t kPaletteSize = 5;

    static const std::array<MarkupColor, kPaletteSize>& palette() noexcept;

    bool isActive() const noexcept { return m_active; }
    bool isEditingText() const noexcept { return m_active && m_editingTextIndex >= 0; }
    bool isDrawingOrDragging() const noexcept { return m_active && (m_isDrawing || m_isMovingElement); }
    PinInlineTool currentTool() const noexcept { return m_tool; }
    int selectedElementIndex() const noexcept { return m_selectedIndex; }
    int colorIndex() const noexcept { return m_colorIndex; }
    float strokeThickness() const noexcept { return m_thickness; }

    /// 坐标互转（支持任意缩放倍率下客户端 DIP/物理像素与 1:1 原始图像像素精确互转）
    static cv::Point clientToImage(POINT clientPt, int clientW, int clientH, int imgW, int imgH) noexcept;
    static D2D1_POINT_2F imageToClient(cv::Point imgPt, float clientW, float clientH, int imgW, int imgH) noexcept;
    static D2D1_RECT_F elementClientBounds(
        const MarkupElement& elem, float clientW, float clientH, int imgW, int imgH) noexcept;

    /// 启动/结束会话
    void begin(const std::vector<MarkupElement>& currentElements);
    std::vector<MarkupElement> cancelAndRestoreSnapshot();
    void finishCommit(std::vector<MarkupElement>& elements);

    /// 获取下一个自动递增序号（扫描已有元素避免重复）
    static int computeNextNumber(const std::vector<MarkupElement>& elements) noexcept;

    /// 工具栏命令分发
    PinInlineMouseOutcome executeToolbarCommand(
        int cmdId,
        std::vector<MarkupElement>& elements,
        bool& wantUndo,
        bool& wantRedo);

    /// 鼠标与键盘交互（纯数据驱动，无 Win32 HWND 强耦合）
    PinInlineMouseOutcome handleMouseDown(
        POINT clientPt,
        int clientW, int clientH,
        int imgW, int imgH,
        bool altHeld,
        bool shiftHeld,
        std::vector<MarkupElement>& elements);

    PinInlineMouseOutcome handleMouseMove(
        POINT clientPt,
        int clientW, int clientH,
        int imgW, int imgH,
        bool leftDown,
        bool shiftHeld,
        std::vector<MarkupElement>& elements);

    PinInlineMouseOutcome handleMouseUp(
        POINT clientPt,
        int clientW, int clientH,
        int imgW, int imgH,
        std::vector<MarkupElement>& elements);

    PinInlineMouseOutcome handleKeyDown(
        WPARAM vk,
        bool ctrl, bool shift, bool alt,
        std::vector<MarkupElement>& elements,
        bool& wantUndo,
        bool& wantRedo);

    PinInlineMouseOutcome handleChar(
        wchar_t ch,
        std::vector<MarkupElement>& elements);

    /// 构造贴图外置微晶悬浮标注条条目（100% 复用 PinFloatingBarWindow）
    std::vector<PinFloatingBarItem> buildFloatingBarItems(
        bool isZh,
        bool canUndo,
        bool canRedo) const;

    /// 在 PinWindow 的 Direct2D RenderTarget 上渲染实时橡皮筋预览、选中高亮框与文本输入光标
    void renderOverlay(
        ID2D1RenderTarget* rt,
        IDWriteFactory* dwFactory,
        const std::vector<MarkupElement>& elements,
        float clientW, float clientH,
        int imgW, int imgH,
        float dpiScale) const;

    /// 计算当前正在编辑文本元素的客户端包围盒（用于中文 IME 候选窗精准跟随）
    bool getEditingTextClientRect(
        const std::vector<MarkupElement>& elements,
        float clientW, float clientH,
        int imgW, int imgH,
        D2D1_RECT_F& outRect) const noexcept;

    /// 命中测试：按自顶向下顺序找到包含 imgPt 的已有图元
    static int hitTestElement(
        const std::vector<MarkupElement>& elements,
        cv::Point imgPt,
        int imgW, int imgH) noexcept;

    /// 同步撤销/重做后的选中下标合法性
    void clampSelectionAfterExternalChange(size_t elementCount) noexcept;

private:
    bool commitActiveTextIfNeeded(std::vector<MarkupElement>& elements, bool removeIfEmpty);
    MarkupElement makeTemplateElement(MarkupTool tool, cv::Point startImgPt, int imgW, int imgH) const;
    static void constrainLineOrShapeEnd(cv::Point startPt, cv::Point& endPt, bool isShape) noexcept;

    bool m_active = false;
    PinInlineTool m_tool = PinInlineTool::Rectangle;
    int m_colorIndex = 0;       // 0=珊瑚红, 1=曜石橙, 2=明快黄, 3=薄荷绿, 4=科技蓝
    float m_thickness = 4.0f;   // 2 / 4 / 7 循环

    // 进入编辑前的原始快照（Esc 取消时 100% 还原）
    std::vector<MarkupElement> m_initialSnapshot;

    // 正在绘制中的草稿图元（120FPS Direct2D 硬件实时预览，松手后再提交合成）
    bool m_isDrawing = false;
    MarkupElement m_draft{};

    // 正在选中/拖拽平移的已有图元
    int m_selectedIndex = -1;
    bool m_isMovingElement = false;
    bool m_movePushedUndo = false;
    cv::Point m_moveLastImgPt{0, 0};

    // 原地文本输入态
    int m_editingTextIndex = -1;
    bool m_editingTextWasNew = false;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_PININLINEANNOTATOR_H
