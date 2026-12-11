#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ChineseScriptSelectionConverter — 全局选区「简繁互转」原地替换（Issue #152）
//
// 职责:
//   1. 响应全局快捷键「简繁互转选区」（默认 Alt+Shift+X）：抓取前台窗口当前选区 ->
//      本地离线简繁互转（按内容自动判定方向）-> 无痕剪贴板粘贴直接替换原选区；
//      全程不联网、不调用任何翻译服务；
//   2. 粘贴前快照用户剪贴板全部格式，写入临时文本时附带 Windows 隐私排除标记与
//      Nonce 指纹，粘贴完成后仅在剪贴板仍为本次内容时无损还原，且全程旁路
//      Tools3000 剪贴板历史，不留痕迹；
//   3. 为 Alt+X 浮窗「简繁互转」模式的「替换原文」按钮提供同一无痕粘贴通道。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CHINESESCRIPTSELECTIONCONVERTER_H
#define TOOLS3000_UI_CHINESESCRIPTSELECTIONCONVERTER_H

#include "core/text/ChineseScriptConverter.h"

#include <windows.h>

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

namespace tools3000::ui {

class ChineseScriptSelectionConverter {
public:
    /// 一次原地转换的用户可见结局
    enum class Outcome : uint8_t {
        NoSelection = 0,  // 未抓取到选区文本
        Unchanged = 1,    // 选区中没有需要转换的字符
        Converted = 2,    // 已转换并替换原选区
        Failed = 3,       // 系统映射失败，原文未改动
    };

    static ChineseScriptSelectionConverter& instance();

    /// 热键入口（主线程调用，立即返回）：后台抓取选区并原地替换为简繁互转结果
    void triggerInPlaceConvert(HWND foregroundHwnd, const std::string& hotkeyDisplay);

    /// 浮窗「替换原文」入口（主线程调用，调用前须已请求把 targetHwnd 切回前台）：
    /// 后台等待目标窗口回到前台后无痕粘贴 text 替换其当前选区；切回失败时改为复制到剪贴板并提示
    void replaceSelectionInWindowAsync(HWND targetHwnd, std::wstring text, std::wstring expectedSelection = {});

    /// 宿主退出时等待后台任务结束
    void shutdown();

    bool isBusy() const noexcept { return m_busy.load(std::memory_order_acquire); }

    // ── 纯静态策略函数（可离线单元测试） ──────────────────────────────────────

    /// 由抓取与转换结果判定结局
    static Outcome classifyOutcome(
        bool selectionCaptured,
        const tools3000::core::text::ChineseScriptConversion& conversion) noexcept;

    /// 生成结局提示文案（跟随当前界面语言）
    static std::wstring formatOutcomeToast(
        Outcome outcome,
        tools3000::core::text::ChineseScript targetScript,
        std::string_view hotkeyDisplay);

    /// 发送 Ctrl+V 后保留转换结果在剪贴板上的时长（毫秒），过后才还原用户原剪贴板。
    /// 微信等 IM 客户端异步读取剪贴板，还原过早会让它粘贴回原文（表现为「替换无效」），因此放宽到 1 秒。
    static DWORD pasteHoldMsForProcess(std::wstring_view exeFileName) noexcept;

    /// 浮窗「替换原文」前的选区校验：重新抓取到的选区是否仍是划词时的原选区（统一换行、忽略尾部空白；原选区为空视为不匹配）。
    /// 微信等输入框在浮窗夺焦后会清除选区，此时 Ctrl+V 只会在光标处插入、原文残留，必须改为复制结果。
    static bool selectionStillMatches(std::wstring_view expected, std::wstring_view recaptured);

private:
    ChineseScriptSelectionConverter() = default;
    ~ChineseScriptSelectionConverter();
    ChineseScriptSelectionConverter(const ChineseScriptSelectionConverter&) = delete;
    ChineseScriptSelectionConverter& operator=(const ChineseScriptSelectionConverter&) = delete;

    /// 抢占忙碌标记并启动后台任务；已有任务在跑时返回 false（丢弃本次触发）
    template <typename Fn>
    bool startWorker(Fn&& fn);

    void runInPlaceConvert(HWND foregroundHwnd, const std::string& hotkeyDisplay);
    void runReplaceSelection(HWND targetHwnd, const std::wstring& text, const std::wstring& expectedSelection);

    std::mutex m_workerMutex;
    std::jthread m_worker;
    std::atomic<bool> m_busy{false};
    std::atomic<bool> m_shuttingDown{false};
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CHINESESCRIPTSELECTIONCONVERTER_H
