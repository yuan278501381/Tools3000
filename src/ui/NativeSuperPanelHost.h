#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// NativeSuperPanelHost.h — 类 uTools 上下文感知原生超级面板宿主代理
//
// 核心能力:
//   1. 毫秒级探测前景上下文：选中文件 (QuickLookSelectionRegistry)、选中文本、
//      剪贴板图片、前景进程名与焦点控件可编辑性；
//   2. 通过共享 GPUI 原生宿主进程 Tools3000_GpuiHost.exe 的 superpanel 模块渲染面板
//      （0 额外进程、0 WebView2、< 10ms 弹出）；
//   3. 统一将用户点击/1-9 触发的动作路由至 ActionPipelineEngine / BuiltinCommandBus /
//      InPlaceTextReplacer / EventBus，实现自由组合与全模块无缝联动。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_NATIVESUPERPANELHOST_H
#define TOOLS3000_UI_NATIVESUPERPANELHOST_H

#include "core/commands/ActionPipelineEngine.h"

#include <windows.h>
#include <atomic>
#include <mutex>
#include <string>

namespace tools3000::ui {

class NativeSuperPanelHost final {
public:
    static NativeSuperPanelHost& instance();

    /// 注册工作流与超级面板执行落点 + 事件订阅
    void initialize();

    /// 采集当前上下文并在光标附近呼出原生超级面板（已显示时再次呼出则平滑收起）
    void toggleAtCursor(POINT cursorPt, HWND preferredHwnd = nullptr);

    /// 立即隐藏超级面板
    void hide();

    /// 退出前优雅销毁
    void destroy();

    /// 刷新轻量透明直框鼠标拖拽触发规则（无绑定规则时自动卸载 MouseHook 槽位，0 额外开销）
    void refreshRegionDragTriggers();

    bool isVisible() const noexcept { return m_visible.load(std::memory_order_acquire); }
    HWND getHwnd() const noexcept { return m_hwnd.load(std::memory_order_acquire); }

    /// 根据动作 ID（builtin.* / preset.* / workflow.*）对给定上下文执行动作
    void executeActionId(const std::string& actionId, const tools3000::core::DetectedContextSnapshot& ctx);

    /// 采集当前实时上下文快照（供超级面板与秒搜上下文胶囊共用）
    static tools3000::core::DetectedContextSnapshot captureContextSnapshot(
        POINT cursorPt,
        HWND preferredHwnd = nullptr,
        bool captureSelectionViaCopy = true);

private:
    NativeSuperPanelHost() = default;
    ~NativeSuperPanelHost();
    NativeSuperPanelHost(const NativeSuperPanelHost&) = delete;
    NativeSuperPanelHost& operator=(const NativeSuperPanelHost&) = delete;

    void ensureSubscriptions();
    void executeWorkflowWithContext(
        const tools3000::core::WorkflowDefinition& wf,
        const tools3000::core::DetectedContextSnapshot& ctx);
    void handleRegionDragCommit(
        const std::string& workflowId,
        const RECT& regionRect,
        const std::string& tempBmpPath);

    std::atomic<bool> m_subscribed{false};
    std::atomic<bool> m_visible{false};
    std::atomic<HWND> m_hwnd{nullptr};
    uint64_t m_themeSubId = 0;
    size_t m_configChangeId = 0;

    mutable std::mutex m_ctxMutex;
    tools3000::core::DetectedContextSnapshot m_lastContext;
    HWND m_lastForegroundHwnd{nullptr};
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_NATIVESUPERPANELHOST_H
