#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURESHORTCUTPOLICY_H
#define TOOLS3000_CAPTURE_CAPTURESHORTCUTPOLICY_H

// ─────────────────────────────────────────────────────────────────────────────
// CaptureShortcutPolicy.h — 截图与区域录屏全阶段键盘快捷键单一事实源策略中枢
//
// 职责:
//   1. 彻底消除无选区寻点、拖拽框选、已选区微调、标注创作、富文本编辑 5 大阶段的按键冲突与遮蔽；
//   2. 实现 Shift 纯单按释放 (Tap-Only) 状态机，根治 Shift+组合键 / 长按拖拽误切换放大镜颜色格式；
//   3. 表驱动多态映射标注工具与预设色彩，严格隔离区域录屏模式与无选区模式的截图标注单键。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureState.h"
#include <algorithm>
#include <cctype>
#include <cstdint>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::capture {

namespace CaptureShortcutConstants {
constexpr int kPixelStepFine = 1;
constexpr int kPixelStepFast = 10;
constexpr int kStrokeDeltaDown = -1;
constexpr int kStrokeDeltaUp = 1;
constexpr int kHierarchyDeltaShrink = -1;
constexpr int kHierarchyDeltaExpand = 1;
} // namespace CaptureShortcutConstants

/// 截图界面内可自定义核心动作快捷键默认值（单一事实源）
namespace CaptureActionShortcutDefaults {
inline constexpr const char* kPin           = "Ctrl+T";
inline constexpr const char* kOcr           = "Ctrl+O";
inline constexpr const char* kTranslate     = "Ctrl+Shift+T";
inline constexpr const char* kScrollCapture = "Ctrl+L";
inline constexpr const char* kQrCode        = "Ctrl+Q";
} // namespace CaptureActionShortcutDefaults

/// 截图界面内单个动作快捷键（纯值结构，支持组合键或单键，vk == 0 表示已解绑）
struct CaptureActionShortcut {
    bool ctrl = false;
    bool alt = false;
    bool shift = false;
    bool win = false;
    WPARAM vk = 0;
    std::string canonical;

    bool isBound() const noexcept { return vk != 0; }
    bool isMouseButton() const noexcept {
        return vk == VK_MBUTTON || vk == VK_XBUTTON1 || vk == VK_XBUTTON2;
    }

    bool matches(WPARAM keyVk, bool isCtrl, bool isShift, bool isAlt, bool isWin = false) const noexcept {
        return vk != 0 &&
               vk == keyVk &&
               ctrl == isCtrl &&
               shift == isShift &&
               alt == isAlt &&
               win == isWin;
    }

    std::uint32_t toWin32ModMask() const noexcept {
        std::uint32_t mask = 0;
        if (alt)   mask |= MOD_ALT;
        if (ctrl)  mask |= MOD_CONTROL;
        if (shift) mask |= MOD_SHIFT;
        if (win)   mask |= MOD_WIN;
        return mask;
    }

    std::wstring toWString() const {
        if (!isBound() || canonical.empty()) {
            return {};
        }
        std::wstring out;
        out.reserve(canonical.size());
        for (unsigned char ch : canonical) {
            out.push_back(static_cast<wchar_t>(ch));
        }
        return out;
    }

    /// 面向 UI 的本地化友好键帽显示串（自动将 MouseMiddle / MouseX1 / MouseX2 本地化为可读键帽）
    std::wstring toDisplayWString(bool chinese) const {
        if (!isBound() || canonical.empty()) {
            return {};
        }
        if (!isMouseButton()) {
            return toWString();
        }
        std::wstring out;
        if (ctrl)  out += L"Ctrl+";
        if (alt)   out += L"Alt+";
        if (shift) out += L"Shift+";
        if (win)   out += L"Win+";
        if (vk == VK_MBUTTON) {
            out += chinese ? L"鼠标中键" : L"Mid Click";
        } else if (vk == VK_XBUTTON1) {
            out += chinese ? L"侧键 1" : L"Mouse X1";
        } else if (vk == VK_XBUTTON2) {
            out += chinese ? L"侧键 2" : L"Mouse X2";
        }
        return out;
    }
};

namespace detail {

inline std::string asciiUpperTrimmed(std::string_view raw) {
    size_t b = 0;
    size_t e = raw.size();
    while (b < e && std::isspace(static_cast<unsigned char>(raw[b]))) ++b;
    while (e > b && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
    std::string out;
    out.reserve(e - b);
    for (size_t i = b; i < e; ++i) {
        out.push_back(static_cast<char>(std::toupper(static_cast<unsigned char>(raw[i]))));
    }
    return out;
}

inline bool parseCaptureMainKeyToken(const std::string& upper, WPARAM& outVk, std::string& outName) {
    if (upper.empty()) return false;
    if (upper.size() == 1) {
        const char c = upper[0];
        if (c >= 'A' && c <= 'Z') {
            outVk = static_cast<WPARAM>(c);
            outName.assign(1, c);
            return true;
        }
        if (c >= '0' && c <= '9') {
            outVk = static_cast<WPARAM>(c);
            outName.assign(1, c);
            return true;
        }
        switch (c) {
            case '`':  outVk = VK_OEM_3;      outName = "`";  return true;
            case '-':  outVk = VK_OEM_MINUS;  outName = "-";  return true;
            case '=':  outVk = VK_OEM_PLUS;   outName = "=";  return true;
            case '[':  outVk = VK_OEM_4;      outName = "[";  return true;
            case ']':  outVk = VK_OEM_6;      outName = "]";  return true;
            case '\\': outVk = VK_OEM_5;      outName = "\\"; return true;
            case ';':  outVk = VK_OEM_1;      outName = ";";  return true;
            case '\'': outVk = VK_OEM_7;      outName = "'";  return true;
            case ',':  outVk = VK_OEM_COMMA;  outName = ",";  return true;
            case '.':  outVk = VK_OEM_PERIOD; outName = ".";  return true;
            case '/':  outVk = VK_OEM_2;      outName = "/";  return true;
            default:   return false;
        }
    }
    // F1 ~ F24
    if (upper[0] == 'F' && upper.size() <= 3) {
        bool allDigits = true;
        int fNum = 0;
        for (size_t i = 1; i < upper.size(); ++i) {
            if (upper[i] < '0' || upper[i] > '9') { allDigits = false; break; }
            fNum = fNum * 10 + (upper[i] - '0');
        }
        if (allDigits && fNum >= 1 && fNum <= 24) {
            outVk = static_cast<WPARAM>(VK_F1 + (fNum - 1));
            outName = "F" + std::to_string(fNum);
            return true;
        }
    }
    // Numpad: Num0..Num9, Num+, Num-, Num*, Num/, Num.
    if (upper.rfind("NUM", 0) == 0 && upper.size() == 4) {
        const char tail = upper[3];
        if (tail >= '0' && tail <= '9') {
            outVk = static_cast<WPARAM>(VK_NUMPAD0 + (tail - '0'));
            outName = std::string("Num") + tail;
            return true;
        }
        if (tail == '+') { outVk = VK_ADD;      outName = "Num+"; return true; }
        if (tail == '-') { outVk = VK_SUBTRACT; outName = "Num-"; return true; }
        if (tail == '*') { outVk = VK_MULTIPLY; outName = "Num*"; return true; }
        if (tail == '/') { outVk = VK_DIVIDE;   outName = "Num/"; return true; }
        if (tail == '.') { outVk = VK_DECIMAL;  outName = "Num."; return true; }
    }

    if (upper == "SPACE")                             { outVk = VK_SPACE;    outName = "Space";       return true; }
    if (upper == "TAB")                               { outVk = VK_TAB;      outName = "Tab";         return true; }
    if (upper == "ENTER" || upper == "RETURN")        { outVk = VK_RETURN;   outName = "Enter";       return true; }
    if (upper == "BACKSPACE" || upper == "BACK")      { outVk = VK_BACK;     outName = "Backspace";   return true; }
    if (upper == "DELETE" || upper == "DEL")          { outVk = VK_DELETE;   outName = "Delete";      return true; }
    if (upper == "INSERT" || upper == "INS")          { outVk = VK_INSERT;   outName = "Insert";      return true; }
    if (upper == "HOME")                              { outVk = VK_HOME;     outName = "Home";        return true; }
    if (upper == "END")                               { outVk = VK_END;      outName = "End";         return true; }
    if (upper == "PAGEUP" || upper == "PGUP")         { outVk = VK_PRIOR;    outName = "PageUp";      return true; }
    if (upper == "PAGEDOWN" || upper == "PGDN")       { outVk = VK_NEXT;     outName = "PageDown";    return true; }
    if (upper == "LEFT")                              { outVk = VK_LEFT;     outName = "Left";        return true; }
    if (upper == "RIGHT")                             { outVk = VK_RIGHT;    outName = "Right";       return true; }
    if (upper == "UP")                                { outVk = VK_UP;       outName = "Up";          return true; }
    if (upper == "DOWN")                              { outVk = VK_DOWN;     outName = "Down";        return true; }
    if (upper == "PRINTSCREEN" || upper == "PRTSC")   { outVk = VK_SNAPSHOT; outName = "PrintScreen"; return true; }
    if (upper == "PAUSE")                             { outVk = VK_PAUSE;    outName = "Pause";       return true; }
    if (upper == "SCROLLLOCK")                        { outVk = VK_SCROLL;   outName = "ScrollLock";  return true; }
    if (upper == "MOUSEMIDDLE" || upper == "MIDDLECLICK" || upper == "MBUTTON" || upper == "MIDCLICK") {
        outVk = VK_MBUTTON;
        outName = "MouseMiddle";
        return true;
    }
    if (upper == "MOUSEX1" || upper == "XBUTTON1" || upper == "MOUSEBACK" || upper == "X1" || upper == "SIDE1") {
        outVk = VK_XBUTTON1;
        outName = "MouseX1";
        return true;
    }
    if (upper == "MOUSEX2" || upper == "XBUTTON2" || upper == "MOUSEFORWARD" || upper == "X2" || upper == "SIDE2") {
        outVk = VK_XBUTTON2;
        outName = "MouseX2";
        return true;
    }
    return false;
}

} // namespace detail

/// 解析截图界面内动作快捷键字符串（空字符串合法表示解绑；禁止裸 Esc 或纯修饰键）
inline CaptureActionShortcut parseCaptureActionShortcut(std::string_view raw, bool* outValid = nullptr) {
    CaptureActionShortcut result{};
    const std::string trimmed = detail::asciiUpperTrimmed(raw);
    if (trimmed.empty()) {
        if (outValid) *outValid = true;
        return result;
    }

    // 拆分 '+' 令牌，兼容尾部的 "Num+"（如 "Ctrl+Num+"）
    std::vector<std::string> tokens;
    size_t pos = 0;
    while (pos < trimmed.size()) {
        const size_t plus = trimmed.find('+', pos);
        if (plus == std::string::npos) {
            tokens.push_back(detail::asciiUpperTrimmed(std::string_view(trimmed).substr(pos)));
            break;
        }
        // 处理 "Num+" 恰好出现在末尾的场景
        const std::string seg = detail::asciiUpperTrimmed(std::string_view(trimmed).substr(pos, plus - pos));
        if (seg == "NUM" && plus + 1 == trimmed.size()) {
            tokens.push_back("NUM+");
            break;
        }
        if (seg == "NUM" && plus + 1 < trimmed.size() && trimmed[plus + 1] == '+') {
            tokens.push_back("NUM+");
            pos = plus + 2;
            continue;
        }
        tokens.push_back(seg);
        pos = plus + 1;
    }

    WPARAM mainVk = 0;
    std::string mainName;
    for (const auto& tok : tokens) {
        if (tok.empty()) {
            if (outValid) *outValid = false;
            return {};
        }
        if (tok == "CTRL" || tok == "CONTROL") { result.ctrl = true; continue; }
        if (tok == "ALT")                      { result.alt = true; continue; }
        if (tok == "SHIFT")                    { result.shift = true; continue; }
        if (tok == "WIN" || tok == "META" || tok == "SUPER") { result.win = true; continue; }
        if (tok == "ESC" || tok == "ESCAPE") {
            if (outValid) *outValid = false;
            return {};
        }
        if (mainVk != 0) {
            // 不允许多个主键
            if (outValid) *outValid = false;
            return {};
        }
        if (!detail::parseCaptureMainKeyToken(tok, mainVk, mainName)) {
            if (outValid) *outValid = false;
            return {};
        }
    }

    if (mainVk == 0) {
        if (outValid) *outValid = false;
        return {};
    }

    result.vk = mainVk;
    std::string canon;
    if (result.ctrl)  canon += "Ctrl+";
    if (result.alt)   canon += "Alt+";
    if (result.shift) canon += "Shift+";
    if (result.win)   canon += "Win+";
    canon += mainName;
    result.canonical = std::move(canon);
    if (outValid) *outValid = true;
    return result;
}

inline std::string normalizeCaptureActionShortcut(std::string_view raw, bool& outValid) {
    const auto parsed = parseCaptureActionShortcut(raw, &outValid);
    return outValid ? parsed.canonical : std::string{};
}

/// 截图界面内 5 大核心动作快捷键配置集合（贴图 / OCR / 原位翻译 / 识别二维码 / 长截图）
struct CaptureActionShortcuts {
    CaptureActionShortcut pin;
    CaptureActionShortcut ocr;
    CaptureActionShortcut translate;
    CaptureActionShortcut scrollCapture;
    CaptureActionShortcut qrCode;

    static CaptureActionShortcuts defaults() {
        CaptureActionShortcuts s;
        s.pin           = parseCaptureActionShortcut(CaptureActionShortcutDefaults::kPin);
        s.ocr           = parseCaptureActionShortcut(CaptureActionShortcutDefaults::kOcr);
        s.translate     = parseCaptureActionShortcut(CaptureActionShortcutDefaults::kTranslate);
        s.scrollCapture = parseCaptureActionShortcut(CaptureActionShortcutDefaults::kScrollCapture);
        s.qrCode        = parseCaptureActionShortcut(CaptureActionShortcutDefaults::kQrCode);
        return s;
    }
};

/// 截图与区域录屏键盘动作强类型枚举
enum class CaptureShortcutAction {
    None = 0,
    DelegateToTextEditor,        // 文本原地编辑态下交由 CaptureTextEditor 处理

    // 历史回放穿梭
    ToggleHistoryMode,           // '/' 开关历史截图回放
    StepHistoryPrev,             // ',' 上一张历史截图
    StepHistoryNext,             // '.' 下一张历史截图
    ExitHistoryMode,             // 历史模式下 Esc 退出
    ConsumeInHistoryMode,        // 历史模式下屏蔽无关按键

    // 像素级光标与选区微调
    MoveCursorPixels,            // 无选区 / 拖拽框选中：WASD 或方向键移动鼠标光标 (dx, dy)
    NudgeSelectionOrElement,     // 已选区：WASD 或方向键微调移动选区或选中图元 (dx, dy)
    ResizeSelectionByKey,        // 已选区且无选中图元：Shift+WASD 或 Shift+方向键微调选区尺寸 (dx, dy)

    // 智能窗口探测子/父层级切换 (彻底解耦 W/S，零冲突绑定 Tab / [ / ] / PgUp / PgDn)
    StepWindowHierarchy,         // intDelta: +1 向父窗口扩展，-1 向子控件收缩

    // 像素取色放大镜 (WASD + C/K)
    CycleColorFormat,            // 纯单按并松开 Shift (Tap-Only)：循环切换 8 种颜色格式
    CopyCurrentPixelColor,       // C / K (无选区兼容 I)：复制当前放大镜显示的 colorFormat 色值
    CopyAlternatePixelColor,     // Shift+C / Shift+K (无选区兼容 Shift+I)：快捷复制互补色值 (HEX <-> RGB)

    // 选区几何与工具属性调节
    SelectFullScreen,            // Ctrl+A：一键全屏选区
    LockAspectRatio,             // Shift+1..5：锁定选区宽高比预设 (aspectPreset)
    AdjustCornerRadius,          // '[' / ']'：减小/增大选区或美化外壳圆角 (intDelta: -1 / +1)
    AdjustNumberCounter,         // 序号模式下 '[' / ']'：递减/递增起始序号或当前选中序号 (intDelta: -1 / +1)
    AdjustStrokeWidth,           // '+' / '-'：调节笔触线宽 / 字号 / 马赛克粒度 (intDelta: -1 / +1)

    // 截图标注工具与美化外壳控制 (仅在 Screenshot + hasSelection 下生效)
    ToggleMarkupTool,            // R/O/L/Q(Alt+A)/P/H/T/N/Z/G/M/E/I：切换标注工具 (tool)
    SelectPresetColor,           // 1..7：切换预设标注颜色 (color)
    ToggleBeautyShell,           // B：开关美化外壳
    CycleBeautyShellTheme,       // Shift+B：循环切换 5 种美化外壳质感背景
    CycleBeautyShellPadding,     // Alt+B：循环切换美化外壳留白边距

    // 图元编辑、撤销重做与会话完结动作
    ReEditSelectedText,          // 选中文本图元时按 Enter 或 F2 重新进入编辑
    DeleteSelectedElement,       // Delete / Backspace：删除当前选中标注图元
    UndoMarkup,                  // Ctrl+Z：撤销
    RedoMarkup,                  // Ctrl+Y / Ctrl+Shift+Z：重做
    ClearAllMarkup,              // Ctrl+Shift+Delete / Ctrl+Shift+Back：清空全部标注
    ExtractTextFromSelection,    // 可自定义（默认 Ctrl+O）：识别当前选区文字 (OCR)
    ScanQrCodeSelection,         // 可自定义（默认 Ctrl+Q）：离线识别当前选区二维码 (Issue #135)
    PinSelection,                // 可自定义（默认 Ctrl+T）：贴图置顶
    TranslateSelection,          // 可自定义（默认 Ctrl+Shift+T）：原地贴图并原位翻译
    StartScrollCapture,          // 可自定义（默认 Ctrl+L）：开始长截图
    SaveSelectionAs,             // Ctrl+S：另存为图片文件
    QuickSaveSelection,          // Ctrl+Shift+S：一键快速保存到默认截图目录
    ConfirmOrCommitUi,           // Enter：提交打开的下拉菜单 / 收起滑块，或确认完成并复制
    CopySelectionAndFinish,      // Ctrl+C：完成当前选区/拖拽/探测窗口截图并复制到剪贴板
    HierarchicalEscape,          // Esc：智能退出（局部模态保护 + 零沉没成本一键直退）
};

/// Esc 键执行步骤（与鼠标右键「逐级回退 / 不解冻重选」职责正交）
enum class CaptureEscapeStep {
    ClosePopups,        // 收起展开的下拉菜单 / 滑块 / 子菜单
    ExitTextEdit,       // 结束文本原地编辑（保留已输入内容）
    ExitMarkupEditing,  // 已有标注时：一步取消图元选中并退出标注工具（保住已画标注）
    ExitHistoryMode,    // 历史回溯活画布态：退出历史回溯并还原实时冻结桌面
    CancelOverlay,      // 直接退出截图 / 录屏选区叠加层
};

/// Esc 键路由快照（纯值结构，支持 100% 离线确定性单元测试）
struct CaptureEscapeContext {
    OverlayMode mode = OverlayMode::Screenshot;
    OverlayState overlayState = OverlayState::Selecting;
    bool hasOpenPopup = false;
    bool editingText = false;
    bool hasAnyMarkup = false;
    bool hasActiveElement = false;
    bool isMarkupToolActive = false;
    bool dragging = false;
    bool isLongImageMode = false;
    bool historyMode = false;
};

/// 键盘路由输入快照（纯值结构，零 Win32 句柄耦合，支持 100% 离线确定性单元测试）
struct CaptureKeyContext {
    OverlayMode mode = OverlayMode::Screenshot;
    OverlayState overlayState = OverlayState::Selecting;
    bool dragging = false;
    bool isMarking = false;
    bool isManipulating = false;
    bool historyMode = false;
    bool editingText = false;
    bool hasDetectedHierarchy = false;
    bool isMarkupToolActive = false;
    MarkupTool currentTool = MarkupTool::Rectangle;
    bool hasActiveElement = false;
    MarkupTool activeElementTool = MarkupTool::Rectangle;
    bool isLongImageMode = false;
};

/// 原始线程态 + 实时物理态修饰键输入（用于防粘滞归一化与离线单元测试 #554）
struct CaptureRawModifierState {
    bool ctrlThreadDown = false;
    bool ctrlAsyncDown = false;
    bool shiftThreadDown = false;
    bool shiftAsyncDown = false;
    bool altThreadDown = false;
    bool altAsyncDown = false;
    bool winThreadDown = false;
    bool winAsyncDown = false;
    bool isSysKeyMessage = false;
    bool sysKeyAltContextBit = false;
    bool hasPendingKeyUpInQueue = false;
};

/// 归一化后的有效修饰键与陈旧粘滞检测结果
struct CaptureNormalizedModifiers {
    bool ctrl = false;
    bool shift = false;
    bool alt = false;
    bool win = false;
    bool staleCtrlDetected = false;
    bool staleShiftDetected = false;
    bool staleAltDetected = false;
    bool staleWinDetected = false;

    constexpr bool anyStaleDetected() const noexcept {
        return staleCtrlDetected || staleShiftDetected || staleAltDetected || staleWinDetected;
    }
};

/// 键盘路由输出决策
struct CaptureShortcutDecision {
    CaptureShortcutAction action = CaptureShortcutAction::None;
    int dx = 0;
    int dy = 0;
    int intDelta = 0;
    HitArea resizeHandle = HitArea::RB;
    MarkupTool tool = MarkupTool::Rectangle;
    MarkupColor color = MarkupColor::Red();
    AspectRatioPreset aspectPreset = AspectRatioPreset::Free;
    bool selectAllOnTextEdit = false;
};

class CaptureShortcutPolicy {
public:
    /// 纯策略：结合线程队列态 (GetKeyState) 与实时硬件态 (GetAsyncKeyState) 归一化修饰键 (#554)。
    /// - 硬件实时按下 -> 必为按下；
    /// - 硬件已松开但线程队列内仍有尚未出队的 WM_KEYUP/WM_SYSKEYUP -> 保留极速连按组合键语义；
    /// - 硬件已松开且队列内无待处理 KEYUP -> 判定为跨失焦/钩子丢 KEYUP 导致的线程态粘滞，强制清零并标记自愈。
    static constexpr CaptureNormalizedModifiers resolveLiveModifierKeys(
        const CaptureRawModifierState& raw) noexcept {
        auto resolveOne = [](bool threadDown, bool asyncDown, bool hasPendingUp, bool& outStale) noexcept -> bool {
            if (asyncDown) {
                outStale = false;
                return true;
            }
            if (threadDown && hasPendingUp) {
                outStale = false;
                return true;
            }
            outStale = threadDown;
            return false;
        };

        CaptureNormalizedModifiers out{};
        out.ctrl = resolveOne(raw.ctrlThreadDown, raw.ctrlAsyncDown, raw.hasPendingKeyUpInQueue, out.staleCtrlDetected);
        out.shift = resolveOne(raw.shiftThreadDown, raw.shiftAsyncDown, raw.hasPendingKeyUpInQueue, out.staleShiftDetected);
        out.alt = resolveOne(raw.altThreadDown, raw.altAsyncDown, raw.hasPendingKeyUpInQueue, out.staleAltDetected);
        if (raw.isSysKeyMessage && raw.sysKeyAltContextBit) {
            out.alt = true;
        }
        out.win = resolveOne(raw.winThreadDown, raw.winAsyncDown, raw.hasPendingKeyUpInQueue, out.staleWinDetected);
        return out;
    }

    /// Win32 实时修饰键归一化与线程键态自愈：同步修正因失焦/外部钩子丢 KEYUP 导致的 GetKeyState 永久卡死 (#554)
    static CaptureNormalizedModifiers queryAndHealLiveModifiers(
        UINT msg, LPARAM lParam, bool* collageCtrlHeld = nullptr) noexcept {
        CaptureRawModifierState raw{};
        raw.ctrlThreadDown = ((GetKeyState(VK_CONTROL) & 0x8000) != 0);
        raw.ctrlAsyncDown = ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) ||
                            ((GetAsyncKeyState(VK_LCONTROL) & 0x8000) != 0) ||
                            ((GetAsyncKeyState(VK_RCONTROL) & 0x8000) != 0);
        raw.shiftThreadDown = ((GetKeyState(VK_SHIFT) & 0x8000) != 0);
        raw.shiftAsyncDown = ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) ||
                             ((GetAsyncKeyState(VK_LSHIFT) & 0x8000) != 0) ||
                             ((GetAsyncKeyState(VK_RSHIFT) & 0x8000) != 0);
        raw.altThreadDown = ((GetKeyState(VK_MENU) & 0x8000) != 0);
        raw.altAsyncDown = ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) ||
                           ((GetAsyncKeyState(VK_LMENU) & 0x8000) != 0) ||
                           ((GetAsyncKeyState(VK_RMENU) & 0x8000) != 0);
        raw.winThreadDown = ((GetKeyState(VK_LWIN) & 0x8000) != 0) || ((GetKeyState(VK_RWIN) & 0x8000) != 0);
        raw.winAsyncDown = ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) || ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);
        raw.isSysKeyMessage = (msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP);
        raw.sysKeyAltContextBit = ((static_cast<uintptr_t>(lParam) & (static_cast<uintptr_t>(1) << 29)) != 0);

        if ((raw.ctrlThreadDown && !raw.ctrlAsyncDown) ||
            (raw.shiftThreadDown && !raw.shiftAsyncDown) ||
            (raw.altThreadDown && !raw.altAsyncDown) ||
            (raw.winThreadDown && !raw.winAsyncDown)) {
            MSG pendingUp{};
            raw.hasPendingKeyUpInQueue =
                (PeekMessageW(&pendingUp, nullptr, WM_KEYUP, WM_KEYUP, PM_NOREMOVE) != 0) ||
                (PeekMessageW(&pendingUp, nullptr, WM_SYSKEYUP, WM_SYSKEYUP, PM_NOREMOVE) != 0);
        }

        const CaptureNormalizedModifiers res = resolveLiveModifierKeys(raw);
        if (res.anyStaleDetected()) {
            BYTE ks[256]{};
            if (GetKeyboardState(ks)) {
                auto clearKey = [&](int vk) noexcept { ks[vk] &= static_cast<BYTE>(~0x80u); };
                if (res.staleCtrlDetected) { clearKey(VK_CONTROL); clearKey(VK_LCONTROL); clearKey(VK_RCONTROL); }
                if (res.staleShiftDetected) { clearKey(VK_SHIFT); clearKey(VK_LSHIFT); clearKey(VK_RSHIFT); }
                if (res.staleAltDetected) { clearKey(VK_MENU); clearKey(VK_LMENU); clearKey(VK_RMENU); }
                if (res.staleWinDetected) { clearKey(VK_LWIN); clearKey(VK_RWIN); }
                SetKeyboardState(ks);
            }
            if (res.staleCtrlDetected && collageCtrlHeld) {
                *collageCtrlHeld = false;
            }
        }
        return res;
    }

    static constexpr bool isShiftVirtualKey(WPARAM vk) noexcept {
        return vk == VK_SHIFT || vk == VK_LSHIFT || vk == VK_RSHIFT;
    }

    static constexpr bool isArrowKey(WPARAM vk) noexcept {
        return vk == VK_UP || vk == VK_DOWN || vk == VK_LEFT || vk == VK_RIGHT;
    }

    static constexpr bool isWasdKey(WPARAM vk) noexcept {
        return vk == 'W' || vk == 'A' || vk == 'S' || vk == 'D';
    }

    static CaptureKeyContext snapshotFromState(const CaptureState& state) noexcept {
        CaptureKeyContext ctx;
        ctx.mode = state.overlayMode();
        ctx.overlayState = state.state.load();
        ctx.dragging = state.dragging;
        ctx.isMarking = state.isMarking;
        ctx.isManipulating = state.isManipulating;
        ctx.historyMode = state.isHistoryMode();
        ctx.editingText = (state.activeElement != nullptr &&
                           state.activeElement->tool == MarkupTool::Text &&
                           state.activeElement->isEditing);
        ctx.hasDetectedHierarchy = !state.detectedWindowHierarchy.empty();
        ctx.isMarkupToolActive = state.isMarkupToolActive;
        ctx.currentTool = state.currentTool;
        ctx.hasActiveElement = (state.activeElement != nullptr);
        if (state.activeElement != nullptr) {
            ctx.activeElementTool = state.activeElement->tool;
        }
        ctx.isLongImageMode = state.isLongImageMode();
        return ctx;
    }

    /// 更新 Shift 单按轻触候选状态（WM_KEYDOWN / WM_SYSKEYDOWN 时调用）
    /// - 首次纯按下 Shift：标记候选为 true；
    /// - 按住不放产生硬件连发 (isAutoRepeat) 或叠加任何其他键：立即熔断为 false，保障 Shift+组合键与长按约束零误触。
    static void updateShiftTapOnKeyDown(
        bool& shiftTapCandidate, WPARAM vk, bool isAutoRepeat, bool ctrl, bool alt) noexcept {
        if (isShiftVirtualKey(vk)) {
            if (ctrl || alt || isAutoRepeat) {
                shiftTapCandidate = false;
            } else {
                shiftTapCandidate = true;
            }
        } else {
            shiftTapCandidate = false;
        }
    }

    /// 鼠标点击、拖拽或滚轮活动时熔断 Shift 轻触候选（防止 Shift+拖拽正方形选区松开 Shift 时误切颜色格式）
    static void cancelShiftTapCandidate(bool& shiftTapCandidate) noexcept {
        shiftTapCandidate = false;
    }

    /// 解析 WM_KEYUP / WM_SYSKEYUP 事件（专用于纯单按释放 Shift 循环切换颜色格式）
    static CaptureShortcutDecision resolveKeyUp(
        bool& shiftTapCandidate,
        const CaptureKeyContext& ctx,
        WPARAM vk,
        bool ctrl,
        bool alt) noexcept {
        CaptureShortcutDecision out;
        if (!isShiftVirtualKey(vk)) {
            return out;
        }
        const bool wasCandidate = std::exchange(shiftTapCandidate, false);
        if (!wasCandidate || ctrl || alt) {
            return out;
        }
        if (ctx.overlayState == OverlayState::Idle || ctx.historyMode ||
            ctx.editingText || ctx.isMarking || ctx.isManipulating) {
            return out;
        }
        out.action = CaptureShortcutAction::CycleColorFormat;
        return out;
    }

    /// 获取指定颜色格式的人类可读短名称（用于复制提示与放大镜面板展示）
    static const wchar_t* colorFormatShortName(ColorFormatType fmt) noexcept {
        switch (fmt) {
            case ColorFormatType::HEX:    return L"HEX";
            case ColorFormatType::RGB:    return L"RGB";
            case ColorFormatType::RGBA:   return L"RGBA";
            case ColorFormatType::HEX_0x: return L"0xHEX";
            case ColorFormatType::HSL:    return L"HSL";
            case ColorFormatType::HSV:    return L"HSV";
            case ColorFormatType::CMYK:   return L"CMYK";
            case ColorFormatType::DEC:    return L"DEC";
            default:                      return L"HEX";
        }
    }

    /// 计算 Shift+C / Shift+K 快捷互补颜色格式（当前为 HEX 则取 RGB，其余格式一键取 HEX）
    static constexpr ColorFormatType alternateColorFormat(ColorFormatType current) noexcept {
        return (current == ColorFormatType::HEX) ? ColorFormatType::RGB : ColorFormatType::HEX;
    }

    /// 解析 WM_KEYDOWN / WM_SYSKEYDOWN 全阶段无冲突路由决策（支持自定义贴图/OCR/翻译/长截图快捷键）
    static CaptureShortcutDecision resolveKeyDown(
        const CaptureKeyContext& ctx,
        WPARAM vk,
        bool ctrl,
        bool shift,
        bool alt,
        const CaptureActionShortcuts& actionShortcuts = CaptureActionShortcuts::defaults(),
        bool win = false) noexcept {
        using namespace CaptureShortcutConstants;
        CaptureShortcutDecision out;

        if (ctx.overlayState == OverlayState::Idle) {
            return out;
        }

        const bool hasSelection = (ctx.overlayState == OverlayState::Selected ||
                                   ctx.overlayState == OverlayState::Marking);
        const bool isScreenshotMode = (ctx.mode == OverlayMode::Screenshot);

        // 1. 文本原地编辑态最高优先级隔离：仅 Esc 走分级退出，其余按键 100% 交由富文本编辑器处理
        if (ctx.editingText) {
            if (vk == VK_ESCAPE) {
                out.action = CaptureShortcutAction::HierarchicalEscape;
            } else {
                out.action = CaptureShortcutAction::DelegateToTextEditor;
            }
            return out;
        }

        // 2. 历史截图活画布穿梭（'/' 切换，',' 上一张，'.' 下一张；切入后 100% 放行标注/复制/贴图/保存/OCR/翻译全部快捷键）
        if (isScreenshotMode && !ctx.isLongImageMode && !ctx.isMarking && !ctx.isManipulating &&
            !alt && !ctrl && !win && !shift) {
            if (vk == VK_OEM_2) {
                out.action = CaptureShortcutAction::ToggleHistoryMode;
                return out;
            }
            if (vk == VK_OEM_COMMA || vk == VK_OEM_PERIOD) {
                out.action = (vk == VK_OEM_COMMA)
                    ? CaptureShortcutAction::StepHistoryPrev
                    : CaptureShortcutAction::StepHistoryNext;
                return out;
            }
        }

        // 3. Esc 分级退出（全阶段通用，永不被自定义快捷键劫持）
        if (vk == VK_ESCAPE) {
            out.action = CaptureShortcutAction::HierarchicalEscape;
            return out;
        }

        // 4. 截图界面已选区核心功能自定义快捷键优先匹配（贴图 / OCR / 原位翻译 / 长截图）
        //    支持用户自由绑定组合键或单键（清空解绑时自动不拦截），严格隔离录屏模式与无选区态。
        if (hasSelection && isScreenshotMode) {
            if (actionShortcuts.pin.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::PinSelection;
                return out;
            }
            if (actionShortcuts.ocr.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::ExtractTextFromSelection;
                return out;
            }
            if (actionShortcuts.translate.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::TranslateSelection;
                return out;
            }
            if (actionShortcuts.qrCode.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::ScanQrCodeSelection;
                return out;
            }
            if (!ctx.isLongImageMode && actionShortcuts.scrollCapture.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::StartScrollCapture;
                return out;
            }
            // 向后兼容历史别名：当 OCR 保持默认 Ctrl+O 且未与其余动作冲突时，Ctrl+Shift+O 同样触发 OCR
            if (ctrl && shift && !alt && !win && vk == 'O' &&
                actionShortcuts.ocr.canonical == CaptureActionShortcutDefaults::kOcr) {
                out.action = CaptureShortcutAction::ExtractTextFromSelection;
                return out;
            }
        }

        // 4b. 自动探测态（Selecting 且未开始拖拽）直接按带修饰键/功能键的识别二维码快捷键（默认 Ctrl+Q），
        //     自动锁定当前智能探测窗口并立即解码，彻底告别「悬停窗上按 Ctrl+Q 毫无反应」的割裂感。
        if (!hasSelection && isScreenshotMode && ctx.overlayState == OverlayState::Selecting && !ctx.dragging) {
            const bool isModifiedOrFunctionKey = ctrl || alt || win || (vk >= VK_F1 && vk <= VK_F24);
            if (isModifiedOrFunctionKey && actionShortcuts.qrCode.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::ScanQrCodeSelection;
                return out;
            }
        }

        // 5. Alt 组合键专属路由（避免落入无修饰单键误触）
        if (alt) {
            if (!ctrl && !win && hasSelection) {
                if (!ctx.hasActiveElement && isArrowKey(vk)) {
                    const int step = shift ? kPixelStepFast : kPixelStepFine;
                    fillDirectionDelta(vk, step, out.dx, out.dy);
                    out.action = CaptureShortcutAction::ResizeSelectionByKey;
                    out.resizeHandle = (vk == VK_LEFT || vk == VK_RIGHT) ? HitArea::L : HitArea::T;
                    return out;
                }
                if (isScreenshotMode) {
                    if (vk == 'B' && !shift) {
                        out.action = CaptureShortcutAction::CycleBeautyShellPadding;
                        return out;
                    }
                    if (vk == 'A' && !shift) {
                        out.action = CaptureShortcutAction::ToggleMarkupTool;
                        out.tool = MarkupTool::Arrow;
                        return out;
                    }
                }
            }
            return out;
        }

        // 6. Ctrl 组合快捷键优先分发（严防与单键 WASD / C / T / S / Z 等发生遮蔽）
        if (ctrl && !win) {
            if (vk == 'A' && !shift) {
                out.action = CaptureShortcutAction::SelectFullScreen;
                return out;
            }
            if (vk == 'C' && !shift) {
                out.action = CaptureShortcutAction::CopySelectionAndFinish;
                return out;
            }
            if (hasSelection && isScreenshotMode) {
                if (vk == 'S') {
                    out.action = shift
                        ? CaptureShortcutAction::QuickSaveSelection
                        : CaptureShortcutAction::SaveSelectionAs;
                    return out;
                }
                if (vk == 'Z') {
                    out.action = shift
                        ? CaptureShortcutAction::RedoMarkup
                        : CaptureShortcutAction::UndoMarkup;
                    return out;
                }
                if (vk == 'Y' && !shift) {
                    out.action = CaptureShortcutAction::RedoMarkup;
                    return out;
                }
                if (shift && (vk == VK_DELETE || vk == VK_BACK)) {
                    out.action = CaptureShortcutAction::ClearAllMarkup;
                    return out;
                }
            }

            // Ctrl + 方向键（以及无选区下 Ctrl + W/S/D）：10px 快速微调
            if (hasSelection && isArrowKey(vk)) {
                fillDirectionDelta(vk, kPixelStepFast, out.dx, out.dy);
                if (shift && !ctx.hasActiveElement) {
                    out.action = CaptureShortcutAction::ResizeSelectionByKey;
                    out.resizeHandle = (vk == VK_LEFT || vk == VK_RIGHT) ? HitArea::R : HitArea::B;
                } else {
                    out.action = CaptureShortcutAction::NudgeSelectionOrElement;
                }
                return out;
            }
            if (!hasSelection && (isArrowKey(vk) || vk == 'W' || vk == 'S' || vk == 'D')) {
                fillDirectionDelta(vk, kPixelStepFast, out.dx, out.dy);
                out.action = CaptureShortcutAction::MoveCursorPixels;
                return out;
            }
            return out;
        }

        if (win) {
            return out;
        }

        // ── 以下均为 !ctrl && !alt && !win 分支 ─────────────────────────────

        // 6. 无选区 / 拖拽框选阶段：
        //    - WASD 与 方向键 100% 绑定像素级光标移动（Shift 加速 10px），绝不触发窗口层级切换！
        //    - Tab / Shift+Tab / [ / ] / PgUp / PgDn 专司切换智能窗口子/父层级！
        if (!hasSelection) {
            if (isWasdKey(vk) || isArrowKey(vk)) {
                const int step = shift ? kPixelStepFast : kPixelStepFine;
                fillDirectionDelta(vk, step, out.dx, out.dy);
                out.action = CaptureShortcutAction::MoveCursorPixels;
                return out;
            }

            if (!ctx.dragging && ctx.hasDetectedHierarchy) {
                if (vk == VK_TAB) {
                    out.action = CaptureShortcutAction::StepWindowHierarchy;
                    out.intDelta = shift ? kHierarchyDeltaShrink : kHierarchyDeltaExpand;
                    return out;
                }
                if (!shift && (vk == VK_OEM_6 || vk == VK_PRIOR)) { // ']' 或 PageUp：向父窗口扩展
                    out.action = CaptureShortcutAction::StepWindowHierarchy;
                    out.intDelta = kHierarchyDeltaExpand;
                    return out;
                }
                if (!shift && (vk == VK_OEM_4 || vk == VK_NEXT)) {  // '[' 或 PageDown：向子控件收缩
                    out.action = CaptureShortcutAction::StepWindowHierarchy;
                    out.intDelta = kHierarchyDeltaShrink;
                    return out;
                }
            }

            // 像素取色：C / K / I 复制当前放大镜颜色格式，Shift+C / Shift+K / Shift+I 复制互补格式
            if (vk == 'C' || vk == 'K' || vk == 'I') {
                out.action = shift
                    ? CaptureShortcutAction::CopyAlternatePixelColor
                    : CaptureShortcutAction::CopyCurrentPixelColor;
                return out;
            }

            // Shift + 1..5 预设宽高比（拖拽前/拖拽中均可切换）
            if (shift && vk >= '1' && vk <= '5') {
                out.action = CaptureShortcutAction::LockAspectRatio;
                out.aspectPreset = aspectPresetFromDigit(vk);
                return out;
            }

            // Enter 确认智能探测窗口截图
            if (!shift && vk == VK_RETURN) {
                out.action = CaptureShortcutAction::ConfirmOrCommitUi;
                return out;
            }

            // 无修饰单键二维码快捷键在 Selecting 态不与 WASD/C/K/I/Enter 冲突时同样支持一键直扫
            if (isScreenshotMode && ctx.overlayState == OverlayState::Selecting && !ctx.dragging &&
                actionShortcuts.qrCode.matches(vk, ctrl, shift, alt, win)) {
                out.action = CaptureShortcutAction::ScanQrCodeSelection;
                return out;
            }

            return out;
        }

        // ── 以下均为已锁定选区阶段 (hasSelection == true, !ctrl, !alt) ────────

        // 7. 已选区阶段 WASD 与 方向键：
        //    - 无 Shift：1px 微调移动选区（或当前选中图元）；
        //    - 按住 Shift：无选中图元时 1px 微调选区右下尺寸；有选中图元时 10px 快速移动图元。
        if (isWasdKey(vk) || isArrowKey(vk)) {
            if (ctx.hasActiveElement) {
                const int step = shift ? kPixelStepFast : kPixelStepFine;
                fillDirectionDelta(vk, step, out.dx, out.dy);
                out.action = CaptureShortcutAction::NudgeSelectionOrElement;
            } else if (shift) {
                fillDirectionDelta(vk, kPixelStepFine, out.dx, out.dy);
                out.action = CaptureShortcutAction::ResizeSelectionByKey;
                out.resizeHandle = (vk == VK_LEFT || vk == VK_RIGHT || vk == 'A' || vk == 'D')
                    ? HitArea::R
                    : HitArea::B;
            } else {
                fillDirectionDelta(vk, kPixelStepFine, out.dx, out.dy);
                out.action = CaptureShortcutAction::NudgeSelectionOrElement;
            }
            return out;
        }

        // 8. 聚光灯 / 几何图形快捷切换（Shift+0 进入/退出聚光灯；聚光灯激活时 Shift+1 切回几何图形）
        if (shift && isScreenshotMode && !ctx.isMarking) {
            if (vk == '0') {
                out.action = CaptureShortcutAction::ToggleMarkupTool;
                out.tool = MarkupTool::Spotlight;
                return out;
            }
            if (vk == '1' && ctx.isMarkupToolActive && ctx.currentTool == MarkupTool::Spotlight) {
                out.action = CaptureShortcutAction::ToggleMarkupTool;
                out.tool = MarkupTool::Rectangle;
                return out;
            }
        }

        // 8b. Shift + 1..5：锁定并约束当前选区宽高比（非绘制笔触中生效）
        if (shift && vk >= '1' && vk <= '5' && !ctx.isMarking) {
            out.action = CaptureShortcutAction::LockAspectRatio;
            out.aspectPreset = aspectPresetFromDigit(vk);
            return out;
        }

        // 9. Enter / F2：选中文本图元时优先重编辑，否则 Enter 执行菜单提交或完成确认
        if (vk == VK_RETURN || vk == VK_F2) {
            if (isScreenshotMode && ctx.hasActiveElement && ctx.activeElementTool == MarkupTool::Text) {
                out.action = CaptureShortcutAction::ReEditSelectedText;
                out.selectAllOnTextEdit = (vk == VK_F2);
                return out;
            }
            if (vk == VK_RETURN) {
                out.action = CaptureShortcutAction::ConfirmOrCommitUi;
                return out;
            }
            return out;
        }

        // 10. 区域录屏框选模式隔离守卫：屏蔽后续所有截图专属标注工具、画笔色与圆角快捷键
        if (!isScreenshotMode) {
            return out;
        }

        // 11. 删除当前选中图元
        if ((vk == VK_DELETE || vk == VK_BACK) && ctx.hasActiveElement) {
            out.action = CaptureShortcutAction::DeleteSelectedElement;
            return out;
        }

        // 12. 像素取色（已选区态仍支持按 C / K 取色并同步设为当前画笔颜色）
        if (vk == 'C' || vk == 'K') {
            out.action = shift
                ? CaptureShortcutAction::CopyAlternatePixelColor
                : CaptureShortcutAction::CopyCurrentPixelColor;
            return out;
        }

        // 13. 美化外壳导出：B 开关，Shift+B 循环切换 5 种质感主题
        if (vk == 'B') {
            out.action = shift
                ? CaptureShortcutAction::CycleBeautyShellTheme
                : CaptureShortcutAction::ToggleBeautyShell;
            return out;
        }

        // 14. '[' / ']' 上下文智能分发：
        //     - 序号标注激活或选中序号徽章时：递减/递增序号编号（与 HUD 提示 100% 一致）；
        //     - 其余状态：减小/增大选区或美化外壳圆角半径。
        if (!shift && (vk == VK_OEM_4 || vk == VK_OEM_6)) {
            const int delta = (vk == VK_OEM_4) ? -1 : 1;
            const bool inNumberContext =
                (ctx.isMarkupToolActive && ctx.currentTool == MarkupTool::Number) ||
                (ctx.hasActiveElement && ctx.activeElementTool == MarkupTool::Number);
            out.action = inNumberContext
                ? CaptureShortcutAction::AdjustNumberCounter
                : CaptureShortcutAction::AdjustCornerRadius;
            out.intDelta = delta;
            return out;
        }

        // 15. '+' / '-' 无级调节笔触粗细 / 字号 / 马赛克粒度
        if (vk == VK_OEM_PLUS || vk == VK_ADD || vk == VK_OEM_MINUS || vk == VK_SUBTRACT) {
            out.action = CaptureShortcutAction::AdjustStrokeWidth;
            out.intDelta = (vk == VK_OEM_PLUS || vk == VK_ADD) ? kStrokeDeltaUp : kStrokeDeltaDown;
            return out;
        }

        // 16. 单键数字 1..7（无 Shift）：切换二级属性栏 7 种标准预设画笔色
        if (!shift && vk >= '1' && vk <= '7') {
            out.action = CaptureShortcutAction::SelectPresetColor;
            out.color = presetColorFromDigit(vk);
            return out;
        }

        // 17. 表驱动标注工具单键映射（彻底消除 W/A/S/D 冲突与 E 键橡皮擦/椭圆错位）
        if (!shift) {
            struct ToolKeyBinding {
                WPARAM key;
                MarkupTool tool;
            };
            static constexpr ToolKeyBinding kToolBindings[] = {
                {'R', MarkupTool::Rectangle}, // 矩形 (R)
                {'O', MarkupTool::Ellipse},   // 椭圆 (O)
                {'L', MarkupTool::Line},      // 直线 (L)
                {'Q', MarkupTool::Arrow},     // 箭头 (Q / Alt+A，释放 A 给 WASD 左移微调)
                {'P', MarkupTool::Pen},       // 画笔 (P)
                {'H', MarkupTool::Highlight}, // 荧光笔 (H)
                {'T', MarkupTool::Text},      // 文本 (T)
                {'N', MarkupTool::Number},    // 序号 (N)
                {'Z', MarkupTool::Magnifier}, // 局部放大镜 (Z)
                {'G', MarkupTool::Magnifier}, // 局部放大镜兼容键 (G)
                {'M', MarkupTool::Mosaic},    // 马赛克 (M)
                {'E', MarkupTool::Inpaint},   // 智能消除 / 橡皮擦 (E，与工具栏 Tooltip 对齐)
                {'I', MarkupTool::Inpaint},   // 智能消除兼容键 (I)
            };
            for (const auto& binding : kToolBindings) {
                if (binding.key == vk) {
                    out.action = CaptureShortcutAction::ToggleMarkupTool;
                    out.tool = binding.tool;
                    return out;
                }
            }
        }

        return out;
    }

    /// Esc 键智能退出决策（职责正交化）：
    /// - 局部模态优先保护：展开菜单/滑块 -> 收起；文本编辑中 -> 退出编辑；
    /// - 已有标注创作保护：已落笔标注且处于图元选中/画笔工具态 -> 一步退回选区浏览态，保住标注；
    /// - 零沉没成本一键直退：无选区、拖拽中、单击/框选截图或录屏选区、空标注工具态、或已退出工具态的浏览态 -> 1 次 Esc 直接退出。
    /// （若用户需不解冻重新选区，统一由鼠标右键承担，与行业截图肌肉记忆 100% 对齐）
    static constexpr CaptureEscapeStep resolveEscapeStep(const CaptureEscapeContext& ctx) noexcept {
        if (ctx.hasOpenPopup) {
            return CaptureEscapeStep::ClosePopups;
        }
        if (ctx.editingText) {
            return CaptureEscapeStep::ExitTextEdit;
        }
        if (ctx.hasAnyMarkup && (ctx.hasActiveElement || ctx.isMarkupToolActive)) {
            return CaptureEscapeStep::ExitMarkupEditing;
        }
        if (ctx.historyMode) {
            return CaptureEscapeStep::ExitHistoryMode;
        }
        return CaptureEscapeStep::CancelOverlay;
    }

    /// #392 纯策略：截图取色 (C / Shift+C / K / I) 成功后是否自动退出截图覆盖层。
    /// 仅在开启自动退出设置、尚未拉选区（纯取色态）且处于普通截图模式时返回 true；
    /// 已框选标注态按 C 属于同步吸取画笔颜色，必须保持留在画布防误删标注。
    static constexpr bool shouldAutoExitAfterColorCopy(
        bool copyColorAutoExitEnabled,
        bool hasSelection,
        bool isScreenshotMode) noexcept {
        return copyColorAutoExitEnabled && !hasSelection && isScreenshotMode;
    }

private:
    static constexpr void fillDirectionDelta(WPARAM vk, int step, int& dx, int& dy) noexcept {
        dx = 0;
        dy = 0;
        if (vk == VK_LEFT || vk == 'A')       dx = -step;
        else if (vk == VK_RIGHT || vk == 'D') dx = step;
        else if (vk == VK_UP || vk == 'W')    dy = -step;
        else if (vk == VK_DOWN || vk == 'S')  dy = step;
    }

    static constexpr AspectRatioPreset aspectPresetFromDigit(WPARAM vk) noexcept {
        switch (vk) {
            case '1': return AspectRatioPreset::Free;
            case '2': return AspectRatioPreset::Ratio_16_9;
            case '3': return AspectRatioPreset::Ratio_4_3;
            case '4': return AspectRatioPreset::Ratio_1_1;
            case '5': return AspectRatioPreset::Ratio_Golden;
            default:  return AspectRatioPreset::Free;
        }
    }

    static MarkupColor presetColorFromDigit(WPARAM vk) noexcept {
        switch (vk) {
            case '1': return MarkupColor::Red();
            case '2': return MarkupColor::Orange();
            case '3': return MarkupColor::Yellow();
            case '4': return MarkupColor::Green();
            case '5': return MarkupColor::Blue();
            case '6': return MarkupColor::Black();
            case '7': return MarkupColor::White();
            default:  return MarkupColor::Red();
        }
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURESHORTCUTPOLICY_H
