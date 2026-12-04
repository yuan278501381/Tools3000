// ─────────────────────────────────────────────────────────────────────────────
// test_tray_window_stub.cpp — 单元测试用轻量 TrayWindow 桩实现
// 供依赖 ui_objects (TrayIcon / ClipboardManager 等) 的领域测试套件共享，避免拉入完整宿主 UI。
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/TrayWindow.h"

namespace tools3000::ui {

TrayWindow& TrayWindow::instance() {
    static TrayWindow inst;
    static bool initialized = false;
    if (!initialized) {
        inst.m_webViewReady.store(true);
        initialized = true;
    }
    return inst;
}

void TrayWindow::preload(HINSTANCE) { m_webViewReady.store(true); }
bool TrayWindow::canUseWebViewMenu() const noexcept { return isWebViewReady(); }
void TrayWindow::show(HINSTANCE, int, int) { m_visible.store(true); }
void TrayWindow::setContentSize(int, int) {}
void TrayWindow::hide() { m_visible.store(false); }
bool TrayWindow::isVisible() const { return m_visible.load(); }
void TrayWindow::destroy() { m_visible.store(false); }

} // namespace tools3000::ui
