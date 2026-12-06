#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// IClipboardPopupHost.h — 剪贴板历史原生悬浮面板宿主抽象接口 (DIP / OCP)
//
// 职责:
//   1. 将 main.cpp、热键仲裁、粘贴队列与全局事件总线与具体渲染实现彻底解耦；
//   2. 唯一权威实现为进程内原生 Rust/Slint 引擎 (SlintClipboardWindow -> Tools3000_ClipboardUi.dll)，
//      0 WebView2 子进程、按硬盘/内存/OS 三维画像错峰低优预热与分级回收。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_ICLIPBOARDPOPUPHOST_H
#define TOOLS3000_UI_ICLIPBOARDPOPUPHOST_H

#include <windows.h>
#include <cstdint>
#include <string>

namespace tools3000::ui {

class IClipboardPopupHost {
public:
    virtual ~IClipboardPopupHost() = default;

    virtual void toggle(HINSTANCE hInstance = nullptr) = 0;
    virtual void show(HINSTANCE hInstance = nullptr) = 0;
    virtual void hide() = 0;
    virtual void destroy() = 0;

    virtual bool isVisible() const noexcept = 0;
    virtual bool isForegroundActive() const noexcept = 0;
    virtual bool isFocusActivated() const noexcept = 0;
    virtual void setActiveSelectedImageId(uint64_t id) noexcept = 0;
    virtual uint64_t activeSelectedImageId() const noexcept = 0;
    virtual bool isPinned() const noexcept = 0;
    virtual bool isMaximized() const noexcept = 0;
    virtual void setPinned(bool pinned) = 0;
    virtual void toggleMaximize() = 0;
    virtual void requestInteractiveFocus() = 0;

    virtual HWND getHwnd() const noexcept = 0;
    virtual HWND previousForegroundHwnd() const noexcept = 0;
    virtual HWND resolvePasteTargetHwnd() const noexcept = 0;

    virtual bool captureCurrentBoundsAsFixed() = 0;
    virtual bool toggleFixedPlacement() = 0;
    virtual void resetPlacementToDefault() = 0;
    virtual void applyPlacementSettingsNow() = 0;

    virtual void armPasteKeepOpenGrace() noexcept = 0;
    virtual void markPasteKeepOpenSession() = 0;

    virtual void pushEventJson(const std::string& envelopeJson) = 0;
    virtual void applyThemeChrome() = 0;
};

/// 返回当前生效的剪贴板悬浮面板宿主（原生 Rust/Slint 引擎）
IClipboardPopupHost& activeClipboardPopupHost();

/// 判断剪贴板面板当前是否可见（供 quiet idle 内存修剪与全局 Esc 守卫使用）
bool isAnyClipboardPopupVisible() noexcept;

/// 优雅关闭剪贴板面板宿主实例
void destroyAllClipboardPopupHosts();

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_ICLIPBOARDPOPUPHOST_H
