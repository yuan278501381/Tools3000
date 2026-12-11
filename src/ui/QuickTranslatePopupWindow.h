#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickTranslatePopupWindow — 全局划词与剪贴板轻量原生翻译浮窗
//
// 职责:
//   1. 响应全局「划词与剪贴板翻译」快捷键（默认 Alt+X）或鼠标手势内置命令，
//      异步双源捕获：优先抓取当前选区文本，未命中新选区时无缝回退剪贴板文本；
//   2. 100% 复用 core::translate::TranslationService 单一事实源（默认免密钥
//      Bilibili Index-Translate + Edge/Google 双源自动容灾 + BYOK/Ollama/DeepL）；
//   3. 零 WebView2 进程开销、毫秒级光标旁弹出、原生 Direct2D/DirectWrite ClearType
//      渲染、Per-Monitor DPI V2 自适应、深浅主题 + 全局强调色联动；
//   4. 原生交互式语种工具栏：支持独立选择源语种（自动检测 + 10 语种）、一键互译交换、
//      直选 10 种目标语种或切回智能自动双向互译，并持久化记忆用户选择；
//   5. 「简繁互转」模式（Issue #152）：目标语种菜单可切换为本地离线简繁互转（自动方向 /
//      仅转繁 / 仅转简），不调用任何翻译服务，即时预览结果，可一键复制或「替换原文」。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKTRANSLATEPOPUPWINDOW_H
#define TOOLS3000_UI_QUICKTRANSLATEPOPUPWINDOW_H

#include "core/text/ChineseScriptConverter.h"
#include "core/translate/TranslationTypes.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <atomic>
#include <cstdint>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

namespace tools3000::ui {

class QuickTranslatePopupWindow {
public:
    enum class PopupState : uint8_t {
        Hidden = 0,
        Loading = 1,
        Ready = 2,
        Error = 3,
    };

    enum class HitButton : uint8_t {
        None = 0,
        Pin = 1,
        Close = 2,
        Copy = 3,
        Retry = 4,
        SourceLang = 5,
        SwapLang = 6,
        TargetLang = 7,
        ProviderBadge = 8,
        Apply = 9,
    };

    struct LanguagePair {
        std::string sourceLang;  // "auto" 或规范语种代码
        std::string targetLang;  // "auto" 或规范语种代码
    };

    static QuickTranslatePopupWindow& instance();

    bool initialize(HINSTANCE hInstance);
    void shutdown();

    /// 触发一次全局划词/剪贴板快速翻译（异步捕获 + 1ms 立即弹出加载卡片 + 异步翻译）
    void triggerQuickTranslate(POINT cursorPt, HWND foregroundHwnd, const std::string& hotkeyDisplay);

    /// 直接对给定文本执行翻译并展示浮窗（便于重试、快捷切换语种与测试）
    void translateTextAsync(
        const std::string& textUtf8,
        bool fromClipboard,
        POINT anchorPt,
        bool bypassCache = false,
        const std::string& targetLangOverride = {},
        const std::string& sourceLangOverride = {});

    /// 显式切换深浅主题/强调色时同步刷新可见浮窗
    void reloadTheme();

    /// 立即隐藏浮窗并释放 D2D 设备资源
    void hide();

    bool isVisible() const noexcept;
    HWND hwnd() const noexcept { return m_hwnd.load(std::memory_order_acquire); }
    PopupState state() const noexcept { return m_state.load(std::memory_order_acquire); }

    // ── 纯静态策略与布局函数（100% 可离线单元测试） ────────────────────────────

    /// 清理首尾空白并按 UTF-16 安全码点上限截断（不劈裂代理对）
    static std::string sanitizeAndTrimInput(std::string_view rawUtf8, size_t maxCodePoints = 2000);

    /// 计算光标附近多屏工作区安全定位（避让任务栏与屏幕边缘，空间不足自动翻转）
    static RECT computePopupPlacement(POINT anchorPt, int popupW, int popupH, const RECT& workArea) noexcept;

    /// 格式化当前引擎名称标签（用于顶栏显示）
    static std::string formatProviderDisplayLabel(
        const tools3000::core::translate::TranslationSettings& settings,
        std::string_view providerUsed = {});

    /// 格式化源/目标语种方向短码（如 "EN -> ZH" / "AUTO -> JA" / "ZH -> ZH-TW"）
    static std::string formatDirectionBadge(std::string_view detectedLang, std::string_view targetLang);

    /// 格式化顶栏语种下拉按钮的可读标签（适配中/英界面与自动检测括注）
    static std::string formatLanguagePillLabel(
        std::string_view langCode,
        bool isChineseUi,
        bool isAutoTarget = false,
        std::string_view detectedLang = {});

    /// 计算点击「互译交换」按钮后的下一组源/目标语种偏好
    static LanguagePair computeSwappedLanguagePair(
        std::string_view currentSourcePref,
        std::string_view currentEffectiveTarget,
        std::string_view lastDistinctTarget,
        std::string_view settingsTargetLang,
        std::string_view settingsSecondaryLang,
        std::string_view uiLanguageCode);

    /// 兼容旧契约：按序轮换快捷目标语种（"" 自动 -> "zh-CN" -> "en" -> "ja" -> ""）
    static std::string nextQuickTargetLanguage(std::string_view currentOverride) noexcept;

    /// 规范化浮窗工作模式配置值："zh_convert"（简繁互转）或 "translate"（默认翻译）
    static std::string normalizeQuickMode(std::string_view raw);

    /// 简繁互转模式下「替换原文」是否可用：须来自划词（非剪贴板）、原窗口仍存在且结果确有变化
    static bool canApplyChineseScriptResult(bool fromClipboard, bool sourceWindowValid, bool resultChanged) noexcept;

private:
    QuickTranslatePopupWindow() = default;
    ~QuickTranslatePopupWindow();
    QuickTranslatePopupWindow(const QuickTranslatePopupWindow&) = delete;
    QuickTranslatePopupWindow& operator=(const QuickTranslatePopupWindow&) = delete;

    static LRESULT CALLBACK windowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    LRESULT handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    void presentLoadingOnUiThread(
        uint64_t requestId,
        const std::string& sourceText,
        bool fromClipboard,
        const std::string& providerLabel,
        const std::string& sourcePref,
        const std::string& targetPref,
        const std::string& effectiveTarget,
        POINT anchorPt);
    void updateLoadingStageOnUiThread(
        uint64_t requestId,
        const std::string& stageTextUtf8,
        const std::string& updatedProviderLabel = {});
    void presentResultOnUiThread(
        uint64_t requestId,
        const std::string& translatedText,
        const std::string& detectedSourceLang,
        const std::string& effectiveTargetLang,
        const std::string& providerLabel,
        const std::string& providerDetail = {});
    void presentErrorOnUiThread(
        uint64_t requestId,
        const std::string& errorMessage,
        const std::string& providerLabel);

    void cancelActiveWorkerLocked();
    void ensureWindowCreated();
    bool createDeviceResources();
    void discardDeviceResources();
    void rebuildTextFormats();
    void rebuildLayoutsAndResize(bool repositionAtAnchor);
    void render();
    float measureBadgeTextWidth(const std::wstring& text) const;
    HitButton hitTestButton(POINT clientPt) const noexcept;
    void copyTranslationToClipboard();
    void triggerRetry();
    void loadQuickLanguagePrefs(std::string& outSource, std::string& outTarget) const;
    void saveQuickLanguagePrefs(std::string_view sourcePref, std::string_view targetPref) const;
    void showSourceLanguageMenu();
    void showTargetLanguageMenu(bool anchorAtSourcePill = false);
    void applyLanguageSelection(const std::string& nextSourcePref, const std::string& nextTargetPref, bool swapTextWithResult = false);
    void swapLanguages();

    // ── 简繁互转模式（离线、不翻译） ──────────────────────────────────────────
    bool loadChineseScriptModePref(tools3000::core::text::ChineseConvertDirection& outDirection) const;
    void saveChineseScriptModePref(bool zhConvertMode, tools3000::core::text::ChineseConvertDirection direction) const;
    void presentChineseScriptResultOnUiThread(
        uint64_t requestId,
        const std::string& rawSourceUtf8,
        bool fromClipboard,
        HWND sourceHwnd,
        POINT anchorPt,
        tools3000::core::text::ChineseConvertDirection direction);
    void enterChineseScriptMode(tools3000::core::text::ChineseConvertDirection direction);
    void runChineseScriptConversion(tools3000::core::text::ChineseConvertDirection direction);
    void leaveChineseScriptModeAndTranslate(const std::string& targetPref);
    bool canApplyChineseScriptResultNow() const noexcept;
    void applyChineseScriptResultToSource();

    HINSTANCE m_hInstance = nullptr;
    std::atomic<HWND> m_hwnd{nullptr};
    HWND m_helperOwnerHwnd = nullptr;
    std::atomic<PopupState> m_state{PopupState::Hidden};
    std::atomic<uint64_t> m_requestSeq{0};
    std::atomic<bool> m_shuttingDown{false};

    // 后台异步捕获与翻译任务管理
    std::mutex m_workerMutex;
    std::shared_ptr<std::atomic<bool>> m_activeCancelFlag;
    std::jthread m_workerThread;

    // UI 展示数据（仅在 UI 线程读写）
    uint64_t m_activeUiRequestId = 0;
    std::string m_sourceTextUtf8;
    std::string m_translatedTextUtf8;
    std::string m_loadingStageTextUtf8;
    std::string m_errorTextUtf8;
    std::string m_providerLabelUtf8;
    std::string m_providerDetailUtf8;
    std::string m_sourceLangPref = "auto";
    std::string m_targetLangPref = "auto";
    std::string m_detectedSourceLang;
    std::string m_effectiveTargetLang = "zh-CN";
    std::string m_lastDistinctTarget;
    bool m_fromClipboard = false;
    bool m_pinned = false;
    bool m_menuOpen = false;
    bool m_copiedFeedbackActive = false;
    int m_loadingFrame = 0;
    POINT m_anchorPt{0, 0};
    float m_dpiScale = 1.0f;
    int m_clientW = 460;
    int m_clientH = 220;
    float m_scrollY = 0.0f;
    float m_maxScrollY = 0.0f;
    HitButton m_hoveredButton = HitButton::None;
    bool m_trackingMouseLeave = false;
    bool m_draggingWindowMove = false;

    // 划词捕获上下文（供简繁互转与「替换原文」使用；仅 UI 线程读写）
    std::string m_capturedRawUtf8;       // 原样选区/剪贴板文本（未裁剪、未截断）
    HWND m_capturedSourceHwnd = nullptr; // 划词时的前台窗口（剪贴板来源时为空）

    // 简繁互转模式状态（仅 UI 线程读写）
    bool m_zhConvertMode = false;
    tools3000::core::text::ChineseConvertDirection m_zhDirection =
        tools3000::core::text::ChineseConvertDirection::Auto;
    std::wstring m_zhFullResultW;        // 完整转换结果（复制与替换使用，不裁剪不截断）
    bool m_zhResultChanged = false;

    // 按钮命中区（DIP）
    D2D1_RECT_F m_headerDragRect{};
    D2D1_RECT_F m_providerRect{};
    D2D1_RECT_F m_sourceLangRect{};
    D2D1_RECT_F m_swapLangRect{};
    D2D1_RECT_F m_targetLangRect{};
    D2D1_RECT_F m_pinBtnRect{};
    D2D1_RECT_F m_closeBtnRect{};
    D2D1_RECT_F m_copyBtnRect{};
    D2D1_RECT_F m_retryBtnRect{};
    D2D1_RECT_F m_applyBtnRect{};
    D2D1_RECT_F m_bodyViewportRect{};
    float m_bodyContentHeight = 0.0f;

    // Direct2D / DirectWrite 资源
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_badgeFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_sourceFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_bodyFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_btnFormat;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> m_sourceLayout;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> m_bodyLayout;
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_QUICKTRANSLATEPOPUPWINDOW_H
