#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinWindow — 贴图窗口
//
// 职责:
//   1. 将截图固定在屏幕最前面（Always-on-top）
//   2. 支持拖拽移动、边缘拖拽与滚轮等比缩放、旋转/翻转
//   3. 双击关闭
//   4. 右键菜单：复制/保存/关闭/透明度调节/旋转/翻转
//   5. 多个贴图窗口共存
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINWINDOW_H
#define TOOLS3000_CAPTURE_PINWINDOW_H

#include "capture/PinAutoFitPolicy.h"
#include "capture/PinContextMenuModel.h"
#include "capture/PinFoldThumbnailPolicy.h"
#include "capture/PinGridLayout.h"
#include "capture/PinGroupManager.h"
#include "capture/PinInputController.h"
#include "capture/PinMemoryGovernor.h"
#include "capture/PinOcrTypes.h"
#include "capture/PinSessionStore.h"
#include "capture/PinSnapPolicy.h"
#include "capture/PinZoomPolicy.h"
#include "capture/PinBorderChromeWindow.h"
#include "capture/MarkupEngine.h"
#include "capture/InPlaceTranslateEngine.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/WindowImeGuard.h"
#include "core/utils/WinUtils.h"
#include "ocr/OcrEngine.h"
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <opencv2/core.hpp>
#include <algorithm>
#include <array>
#include <climits>
#include <cmath>
#include <utility>
#include <vector>
#include <memory>
#include <cstdint>
#include <mutex>
#include <atomic>
#include <string>
#include <string_view>

namespace tools3000::capture {

struct CaptureRegion;
class PinZoomStage;
class ScopedHighResTimerPeriod;

class PinWindow : public std::enable_shared_from_this<PinWindow> {
public:
    /// 创建一个新的贴图窗口（可选携带微晶卡片圆角、原始纯文本元数据、1:1 无损底图与独立矢量图元列表）
    static std::shared_ptr<PinWindow> create(const cv::Mat& image, int x, int y,
                                             float cardCornerRadius = 0.0f,
                                             std::wstring sourceText = {},
                                             const cv::Mat& cleanBaseImage = {},
                                             std::vector<MarkupElement> markupElements = {},
                                             bool autoStartLiveOcr = true,
                                             std::vector<PinOcrBlock> precomputedTextBlocks = {},
                                             float initialScale = 1.0f,
                                             bool activateOnShow = true);

    /// 将剪贴板内容（图像 / 文本 / #颜色 / 动画 GIF）智能贴成浮空贴图
    static std::shared_ptr<PinWindow> createFromClipboard();

    /// 从本地多帧 GIF 动图文件创建循环播放的浮空贴图（x/y == INT_MIN 时自动计算智能弹出坐标）
    static std::shared_ptr<PinWindow> createFromGifFile(const std::wstring& gifPath,
                                                        int x = INT_MIN,
                                                        int y = INT_MIN);

    /// 从有界回收栈撤销最近一次关闭的贴图（精准恢复坐标/多屏自愈/缩放/透明度/滤镜/标注/分组/动图状态）
    static std::shared_ptr<PinWindow> undoLastClosed();

    /// 当前回收栈内待恢复贴图数量
    static size_t closedRecycleCount() noexcept;

    /// 连续历史贴图会话调度入口：按时间先后倒序依次贴出历史截图（或当前剪贴板内容）
    /// 支持连续触发快捷键依次贴出倒数第 1 张、倒数第 2 张、倒数第 3 张...直至第 N 张
    static std::shared_ptr<PinWindow> pasteNextHistoryOrClipboard();

    /// 颜色与文本卡片生成工具（供贴图渲染及连续回溯会话调度器复用）
    static bool parseHexColor(const std::wstring& s, cv::Scalar& bgr, std::wstring& label);
    static bool parseColorString(const std::wstring& s, cv::Scalar& bgr, std::wstring& label);
    static cv::Mat renderColorSwatch(const cv::Scalar& bgr, const std::wstring& label, float dpiScaleOverride = 1.0f);
    static cv::Mat renderTextToImage(const std::wstring& text);

    /// 直接从纯文本或色值字符串创建高清悬浮贴图（零剪贴板污染，自动识别色卡与可划选文字卡片）
    static std::shared_ptr<PinWindow> createFromText(const std::wstring& text,
                                                     const RECT* avoidRect = nullptr,
                                                     int cascadeIndex = -1,
                                                     bool activateOnShow = true);

    /// 根据图像大小与来源上下文，智能计算世界级最佳贴图生成坐标
    /// 若剪贴板图像与最近一次截图匹配，则精确贴在原截图坐标；
    /// 若为外部内容或无法匹配，则以光标为中心智能吸附居中，并严格限制在显示器工作区内部（杜绝超出屏幕边缘）
    static POINT calculateSmartSpawnPosition(int imageWidth, int imageHeight, const POINT* fallbackCursor = nullptr, const CaptureRegion* preferredRegion = nullptr, int padX = 0, int padY = 0);

    /// 关闭此贴图窗口
    void close();

    /// 贴图空白处双击动作偏好（默认 Edit 保持现有行为，可选 Fold/Close 适配 Snipaste 肌肉记忆）
    enum class DoubleClickAction : uint8_t {
        Edit = 0,
        Fold = 1,
        Close = 2,
    };

    /// 贴图鼠标中键单击动作偏好（默认 ResetScale 保持 1:1 复原，可选 Close/Fold）
    enum class MiddleClickAction : uint8_t {
        ResetScale = 0,
        Close = 1,
        Fold = 2,
    };

    static constexpr DoubleClickAction parseDoubleClickAction(std::string_view value) noexcept {
        if (value == "fold") return DoubleClickAction::Fold;
        if (value == "close") return DoubleClickAction::Close;
        return DoubleClickAction::Edit;
    }

    static constexpr const char* doubleClickActionToString(DoubleClickAction action) noexcept {
        switch (action) {
            case DoubleClickAction::Fold: return "fold";
            case DoubleClickAction::Close: return "close";
            case DoubleClickAction::Edit:
            default: return "edit";
        }
    }

    static constexpr MiddleClickAction parseMiddleClickAction(std::string_view value) noexcept {
        if (value == "close") return MiddleClickAction::Close;
        if (value == "fold") return MiddleClickAction::Fold;
        return MiddleClickAction::ResetScale;
    }

    static constexpr const char* middleClickActionToString(MiddleClickAction action) noexcept {
        switch (action) {
            case MiddleClickAction::Close: return "close";
            case MiddleClickAction::Fold: return "fold";
            case MiddleClickAction::ResetScale:
            default: return "reset_scale";
        }
    }

    static constexpr PinFoldThumbnailMode parseFoldThumbnailMode(std::string_view value) noexcept {
        return PinFoldThumbnailPolicy::parseMode(value);
    }

    static constexpr const char* foldThumbnailModeToString(PinFoldThumbnailMode mode) noexcept {
        return PinFoldThumbnailPolicy::modeToString(mode);
    }

    static PinFoldThumbnailMode configuredFoldThumbnailMode() noexcept;
    static bool isFoldHoverPeekEnabled() noexcept;

    static constexpr PinZoomAnchorMode parseZoomAnchorMode(std::string_view value) noexcept {
        return PinZoomPolicy::parsePinZoomAnchorMode(value);
    }

    static constexpr const char* zoomAnchorModeToString(PinZoomAnchorMode mode) noexcept {
        return PinZoomPolicy::pinZoomAnchorModeToString(mode);
    }

    static PinZoomAnchorMode configuredZoomAnchorMode() noexcept;

    /// 决策双击空白处后的实际行为（处于折叠态时优先展开，原位改字编辑中绝不误关或折叠）
    static constexpr DoubleClickAction resolveEffectiveDoubleClickAction(
        DoubleClickAction configured,
        bool isFolded,
        bool isEditingTextReplace) noexcept {
        if (isFolded) return DoubleClickAction::Fold;
        if (isEditingTextReplace && configured != DoubleClickAction::Edit) {
            return DoubleClickAction::Edit;
        }
        return configured;
    }

    /// 决策鼠标中键单击后的实际行为（原位改字编辑中绝不误关闭，退回 ResetScale 保护未保存编辑）
    static constexpr MiddleClickAction resolveEffectiveMiddleClickAction(
        MiddleClickAction configured,
        bool isEditingTextReplace) noexcept {
        if (isEditingTextReplace && configured == MiddleClickAction::Close) {
            return MiddleClickAction::ResetScale;
        }
        return configured;
    }

    /// 设置透明度 (0.0~1.0；fineMode=true 时 HUD 展示精细微调标识)
    void setOpacity(float opacity, bool fineMode = false);

    /// 设置缩放比例 (fineMode=true 时 HUD 展示精细微调标识；preserveOrigin=true 时锁定原左上角坐标用于历史/会话精确恢复)
    void setScale(float scale, bool fineMode = false, bool preserveOrigin = false);

    /// 旋转贴图（90, 180, 270 度）
    void rotate(int angleDeg);

    /// 翻转贴图（horizontal: true 水平翻转, false 垂直翻转）
    void flip(bool horizontal);

    /// 色彩反转 / 负片模式 (快捷键 I)
    void invertColors();
    bool isInverted() const { return m_inverted; }

    /// 切换灰度黑白显示 (快捷键 G)
    void toggleGrayscale();
    bool isGrayscale() const { return m_grayscale; }

    /// 计算当前光标/参考点所在显示器工作区的超大贴图自动适配参数（#493）
    static bool isPinAutoFitOversizedEnabled() noexcept;
    static PinAutoFitResult resolveAutoFitForMonitor(
        int imgW, int imgH, const POINT* refPt, PinSpawnOrigin origin);

    /// 按来源策略自动适配超大贴图并智能计算生成坐标后创建贴图（100% 保持原图无损）
    static std::shared_ptr<PinWindow> createWithAutoFit(
        const cv::Mat& image,
        PinSpawnOrigin origin,
        const POINT* refPt = nullptr,
        const CaptureRegion* preferredRegion = nullptr,
        int padX = 0,
        int padY = 0,
        const RECT* avoidRect = nullptr,
        int cascadeIndex = -1,
        bool activateOnShow = true);

    /// 恢复 1:1 原始物理缩放比例 (快捷键 0 / 鼠标中键)
    void resetScale();

    /// 一键等比缩放并居中适配至当前显示器 85% 工作区（不放大超出原图 1:1，#493）
    void fitToCurrentMonitor();

    /// 折叠 / 展开贴图 (微晶迷你胶囊, 快捷键 M)
    void toggleFold(const POINT* triggerClientPt = nullptr);
    bool isFolded() const { return m_folded; }
    bool hasFoldedMoved() const noexcept { return m_foldedMoved; }

    /// 贴图内直接像素取色（默认 HEX，complementaryFormat=true 输出 rgb(r, g, b)），写入剪贴板并展示 1.6s 微晶色块 Toast
    bool pickColorAtClientPoint(POINT clientPt, bool complementaryFormat = false);
    POINT lastRightClickClientPt() const noexcept { return m_lastRightClickClientPt; }

    /// 贴图内局部二次裁剪状态机（支持 Enter/双击确认、Esc 取消与 Ctrl+Z 单步撤销）
    void startCropMode();
    void cancelCropMode();
    bool commitCrop();
    bool undoLastCrop();
    bool isCropMode() const noexcept { return m_cropMode; }
    bool canUndoLastCrop() const noexcept { return m_hasPreCropUndo; }

    /// 动图 GIF 贴图循环播放控制
    bool isAnimatedGif() const noexcept { return m_gifFrames.size() > 1; }
    bool isGifPlaying() const noexcept { return m_gifPlaying && isAnimatedGif(); }
    void toggleGifPlayback();
    const std::wstring& gifSourcePath() const noexcept { return m_gifSourcePath; }

    /// 原生 OLE 拖出贴图图片文件（拖入微信/QQ/浏览器/资源管理器；动图贴图直接拖出原 GIF）
    bool startDragOutFile();

    /// 贴图自定义备注（保存/拖出优先按备注命名，并通过 EventBus 与剪贴板双向同步）
    const std::string& noteUtf8() const noexcept { return m_noteUtf8; }
    void setNoteUtf8(std::string_view noteUtf8, bool broadcastSync = true);
    void setNoteOrigin(uint64_t clipboardItemId, std::string imageContentHash,
                       std::string_view initialNoteUtf8, bool broadcastSync = false);
    void openNoteEditor();
    static void applySyncedNoteFromClipboard(uint64_t clipboardItemId,
                                             std::string_view imageHash,
                                             std::string_view noteUtf8);

    /// 贴图分组归属 (0 = 未分组, 1..32 = 第 1~32 组)
    int groupId() const noexcept { return m_groupId; }
    void setGroupId(int groupId);
    void toggleAssignGroup(int groupId);
    void showGroupPopupMenu(POINT screenPt);
    void showOcrScriptPopupMenu(POINT screenPt);
    void showTranslateTargetPopupMenu(POINT screenPt);

    /// 重新进入非模态二次标注编辑模式（100% 复用 F1 截屏全量工具栏与样式引擎）
    void editMarkup();

    /// 提取贴图文本 (OCR)
    void extractText();

    /// 单张贴图识字语种覆写（"" 表示跟随全局设置，"auto"/"cjk"/"japan"/"korean"/"cyrillic"/"latin"）
    std::string effectiveOcrScriptMode() const;
    bool hasOcrScriptModeOverride() const noexcept { return !m_ocrScriptModeOverride.empty(); }
    void setOcrScriptModeOverride(const std::string& scriptMode);

    /// 原位无痕翻译贴图（selectedOnly=true 仅翻译当前划选文字；forceRetranslate=true 强制忽略缓存重译）
    void translateInPlace(bool selectedOnly = false, bool forceRetranslate = false);

    /// 读取持久化的贴图翻译目标语种偏好（"auto" 或标准语种码如 "zh-CN" / "en" / "ja"）
    static std::string configuredTranslateTargetLang();

    /// 切换并持久化保存贴图翻译目标语种偏好，同时自动以新目标语种触发/重译当前贴图
    void setTranslateTargetLangPreference(const std::string& targetLangCode);

    /// 0ms 瞬切原图 / 译图对照（非破坏原图）
    void toggleTranslationOverlay();

    /// 复制本次原位翻译的全部译文到剪贴板
    void copyTranslatedText();

    /// 清除过期译图并取消在途翻译请求
    void clearTranslationState();

    /// 直接注入已完成计算的译图与译文段落（供原地无痕浮层 / 独立工作台 0ms 升格为常驻贴图复用，零二次重译）
    void injectPrecomputedTranslation(cv::Mat translatedImage,
                                      std::vector<TranslationParagraph> paragraphs,
                                      std::string targetLang = {},
                                      std::string providerUsed = {},
                                      std::wstring providerShort = {},
                                      std::wstring providerDetail = {},
                                      bool showImmediately = true);

    bool isShowingTranslation() const noexcept {
        return m_showingTranslation && (!m_translatedImage.empty() || !m_translatedVault.empty());
    }
    bool isTranslationInFlight() const noexcept { return m_translationInFlight.load(std::memory_order_acquire); }
    bool hasTranslationResult() const noexcept { return !m_translatedImage.empty() || !m_translatedVault.empty(); }
    const cv::Mat& activeDisplayImage() const noexcept {
        ensureImagesMaterialized();
        return (m_showingTranslation && !m_translatedImage.empty()) ? m_translatedImage : m_sourceImage;
    }

    /// 全选贴图识别出的全部文字块并高亮 (Ctrl+A)
    void selectAllText();

    /// 复制所选文字到剪贴板 (Ctrl+C / 浮动复制微徽章)
    void copySelectedText();

    /// 复制全部文字到剪贴板 (Ctrl+Shift+C)
    void copyAllText();

    /// 将选中或全图表格结构以 CF_HTML + TSV 双格式复制到剪贴板（Excel/WPS/飞书直粘分列）
    void copySelectedOrAllAsTable();

    /// 打开右侧/独立 OCR 对照面板窗口精修编辑文本
    void openOcrComparisonPanel();

    /// 复制指定二维码解码文本到剪贴板
    void copyQrCodeText(size_t qrIndex);

    /// 将当前带全部最新标注的高清贴图写入剪贴板并给出诚实 Toast 反馈
    bool copyPinImageWithFeedback();

    /// 异步预加载/执行贴图 OCR 文本与二维码识别 (silentPreload=true 时静默识别不弹等待遮挡胶囊)
    void ensureOcrExecutedAsync(bool silentPreload = false);

    /// 直接注入已完成识别的页面文字行、二维码热区与精确引擎来源谱系（供截图点击 OCR 原地生贴图零二次识别开销复用）
    void injectRecognizedPage(std::vector<tools3000::ocr::OcrResult> lines,
                              std::vector<tools3000::ocr::OcrQrResult> qrCodes = {},
                              std::vector<tools3000::ocr::OcrEngineSource> engineSources = {},
                              long long elapsedMs = 0);

    /// 获取最近一次识别/翻译的低噪引擎短名（供右键菜单与 Tooltip 展示）
    std::wstring ocrEngineShort() const;
    std::wstring translatedProviderShort() const { return m_translatedProviderShort; }

    /// 清空当前文字选择
    void clearTextSelection();

    /// 切换文字选择模式
    void toggleTextSelectionMode();

    /// 是否处于文字选择模式
    bool isTextSelectionMode() const { return m_textSelectionMode; }

    /// 当前原图实景选字 (Live Text) 是否已启用
    bool isLiveTextEnabled() const noexcept;

    /// 当前已选中的文字块数量（供状态查询与测试验证）
    size_t selectedTextBlockCount() const;
    std::string selectedTextUtf8() const;
    bool hasDetectedTable() const;
    size_t qrCodeCount() const;
    int hoveredBlockIndex() const noexcept { return m_hoveredBlockIndex; }
    D2D1_RECT_F copyFloatingButtonRect() const noexcept { return m_btnCopyFloatingRect; }
    D2D1_RECT_F copyTableFloatingButtonRect() const noexcept { return m_btnCopyTableFloatingRect; }
    D2D1_RECT_F openPanelFloatingButtonRect() const noexcept { return m_btnOpenPanelFloatingRect; }
    D2D1_RECT_F highlightFloatingButtonRect() const noexcept { return m_btnHighlightFloatingRect; }
    D2D1_RECT_F wavyFloatingButtonRect() const noexcept { return m_btnWavyFloatingRect; }
    D2D1_RECT_F underlineFloatingButtonRect() const noexcept { return m_btnUnderlineFloatingRect; }
    D2D1_RECT_F textReplaceFloatingButtonRect() const noexcept { return m_btnTextReplaceFloatingRect; }
    D2D1_RECT_F textReplaceDragHandleRect() const noexcept { return m_trDragHandleRect; }
    D2D1_RECT_F undoFloatingButtonRect() const noexcept { return m_btnUndoFloatingRect; }
    D2D1_RECT_F colorDotFloatingRect(size_t idx) const noexcept {
        return idx < m_btnColorDotFloatingRects.size() ? m_btnColorDotFloatingRects[idx] : D2D1_RECT_F{};
    }

    /// 对当前选中的实景文字施加或切换（Toggle）荧光笔 / 波浪线 / 直线，保留 OCR 缓存零重跑
    bool annotateSelectedText(TextMarkupMode mode);
    /// 对当前选中的文字开启原位无痕改字实时编辑态（6 维视觉 DNA 自动克隆 + 无损图元）
    bool startInPlaceTextReplace();
    /// 双击已存在的原位改字图元重新进入无损二次编辑
    bool startInPlaceTextReplaceOnElement(size_t elementIdx);
    /// 双击客户端坐标命中已有原位改字图元时自动进入二次编辑
    bool tryStartInPlaceTextReplaceAtClientPoint(int clientX, int clientY);
    /// 提交或取消回滚当前原位改字编辑态
    void commitInPlaceTextReplace(bool keepChanges = true);
    bool isEditingTextReplace() const noexcept { return m_editingTextReplaceIdx >= 0; }
    bool handleTextReplaceChar(wchar_t ch);
    bool handleTextReplaceKeyDown(WPARAM vk, bool ctrl, bool shift, bool alt);
    void setTextMarkupColorIndex(int index);
    int textMarkupColorIndex() const noexcept { return m_textMarkupColorIndex; }
    MarkupColor currentTextMarkupColor() const noexcept;
    bool undoPinMarkup();
    bool redoPinMarkup();
    bool canUndoPinMarkup() const noexcept { return !m_pinUndoStack.empty(); }
    bool canRedoPinMarkup() const noexcept { return !m_pinRedoStack.empty(); }
    bool isOcrReady() const noexcept { return m_ocrReady.load(); }
    bool isOcrInFlight() const noexcept {
        return m_ocrInFlightVersion.load() != 0 || (m_ocrActiveWorkers && m_ocrActiveWorkers->load() > 0);
    }
    uint64_t ocrRunCount() const noexcept { return m_ocrRunCount.load(); }

    /// 注入/预置 OCR 文字块与二维码（供离线单元测试确定性验证 Ctrl+A / 逐字划选 / 旋转保护）
    void setOcrBlocksForTest(std::vector<PinOcrBlock> blocks);
    void setQrCodesForTest(std::vector<tools3000::ocr::OcrQrResult> qrCodes);

    /// 更新贴图图像内容
    void updateImage(const cv::Mat& newImage, bool clearCardMetadata = true);

    /// 在 1:1 原始物理像素空间无损应用二次标注底图与独立矢量列表，保持 m_origWidth/Height 与 m_scale 缩放倍率不变
    void applyEditedMarkup(const cv::Mat& cleanBaseImage,
                           const std::vector<MarkupElement>& elements,
                           const cv::Mat& precomposited = {});

    const cv::Mat& cleanBaseImage() const noexcept {
        ensureImagesMaterialized();
        return m_cleanBaseImage;
    }
    const std::vector<MarkupElement>& markupElements() const noexcept { return m_markupElements; }

    /// 是否为生成式微晶字签/色卡签
    bool isGeneratedCard() const { return m_cardCornerRadius > 0.5f || !m_pinnedSourceText.empty(); }
    float cardCornerRadius() const { return m_cardCornerRadius; }
    const std::wstring& pinnedSourceText() const { return m_pinnedSourceText; }

    /// 获取当前展示图像（若处于冷压缩态则自动透明无损还原）
    const cv::Mat& sourceImage() const {
        ensureImagesMaterialized();
        return m_sourceImage;
    }

    /// ── 贴图冷热分级无损压缩与全局内存预算治理 API ──────────────────────────
    uint64_t pinInstanceId() const noexcept { return m_pinInstanceId; }
    bool isOcrDeferredUntilHover() const noexcept { return m_ocrDeferredUntilHover.load(std::memory_order_acquire); }
    bool isCpuImageColdCompressed() const noexcept;
    uint64_t currentHotCpuImageBytes() const noexcept;
    uint64_t currentCompressedCpuBytes() const noexcept;
    int uploadedBitmapWidth() const noexcept { return m_uploadedBitmapWidth; }
    int uploadedBitmapHeight() const noexcept { return m_uploadedBitmapHeight; }
    bool compressCpuImagesToCold();
    void ensureImagesMaterialized() const noexcept;
    void enterHiddenDormantState();
    static uint64_t totalHotCpuImageBytesAcrossAllPins() noexcept;
    static void enforceGlobalPinMemoryBudget(const PinWindow* protectedPin = nullptr, uint64_t customBudgetBytes = 0);
    static void setHotPixelBudgetForTest(uint64_t budgetBytes) noexcept;
    /// 获取当前缩放比与不透明度
    float scale() const { return m_scale; }
    float opacity() const { return m_opacity; }
    int origWidth() const { return m_origWidth; }
    int origHeight() const { return m_origHeight; }
    HWND hwnd() const { return m_hwnd; }
    bool isFocused() const { return m_focused; }
    bool isDragging() const noexcept { return m_isDragging; }
    int pressedToolbarBtn() const noexcept { return m_pressedToolbarBtn; }
    bool isHoverToolbarVisible() const noexcept;
    D2D1_RECT_F hoverToolbarRect() const noexcept { return m_toolbarRect; }
    D2D1_RECT_F textButtonRect() const noexcept { return m_btnTextRect; }
    D2D1_RECT_F invertButtonRect() const noexcept { return m_btnInvertRect; }
    D2D1_RECT_F cardQuickCopyButtonRect() const noexcept { return m_btnCardQuickCopyRect; }
    D2D1_RECT_F cardSelectTextButtonRect() const noexcept { return m_btnCardSelectTextRect; }
    void forceHoverStateForTest(bool hovering);
    void renderForTest() { render(); }
    bool lastChromeIsDark() const noexcept { return m_lastChromeIsDark; }
    bool lastToolbarIsDark() const noexcept { return m_lastToolbarIsDark; }
    bool lastRenderedPixelGrid() const noexcept { return m_lastRenderedPixelGrid; }
    bool lastRenderedOcrBadge() const noexcept { return m_lastRenderedOcrBadge; }
    PinTranslateBarLayout translateBarLayoutForTest() const noexcept { return m_translateBarLayout; }
    PinTranslateBarButton hoveredTranslateBarButtonForTest() const noexcept { return m_hoverTranslateBarBtn; }
    std::wstring activeHudBadgeText() const;
    std::wstring hudBadgeTextForTest() const {
        if (m_hudBadgeText.empty() || GetTickCount64() >= m_hudBadgeUntilTick) return {};
        return m_hudBadgeText;
    }
    void setOcrInFlightForTest(bool inFlight) noexcept {
        m_ocrInFlightVersion.store(inFlight ? 1ULL : 0ULL, std::memory_order_release);
        if (inFlight) m_ocrReady.store(false, std::memory_order_release);
    }

    /// 激活并获取当前贴图窗口的键盘焦点并置前至贴图池顶部（显式点击/创建/切换时调用）
    void focusWindow();

    /// 仅切换键盘焦点以响应悬停快捷键与滚轮缩放，绝不调用 BringWindowToTop 或改写贴图 Z-Order
    void focusWindowPreserveZOrder();

    /// 贴图阴影独立开关（#247）：与边框样式彻底解耦，支持全局配置与单张贴图即时切换
    static void setGlobalShowShadow(bool show, bool persistToConfig = true);
    static bool globalShowShadow();
    void setShowShadow(bool show);
    bool showShadow() const;

    /// 贴图边框独立开关与一键「纯净无边框」（#417）：支持全局同步、单张切换与会话持久化
    static void setGlobalShowBorder(bool show, bool persistToConfig = true);
    static void syncGlobalBorderStyle();
    static void syncGlobalVisualsFromConfig(bool syncShadow, bool syncBorder, bool syncBorderStyle);
    static bool defaultShowBorderForNewPin() noexcept;
    void setShowBorder(bool show);
    bool showBorder() const noexcept { return m_showBorder; }
    PinBorderStyle effectiveBorderStyle() const noexcept;
    bool hasForceBorderOverride() const noexcept { return m_forceBorderOverride; }
    bool isBorderlessPureMode() const noexcept;
    bool toggleBorderlessPureMode(bool showFeedback = true);
    void toggleSingleBorderWithFeedback();
    bool shouldHideBorderChromeOnBlur() const noexcept;

    /// 贴图双击动作快捷切换与首次双击进入标注的一次性可发现轻提示（#413）
    static void applyDoubleClickActionPreference(int actionParam);
    static void notifyFirstDoubleClickEditHintIfNeeded(DoubleClickAction configuredAction);

    /// 单张贴图独立置顶开关（#204）：默认置顶，关闭后降入普通桌面窗口层级（电子相框/常驻参考图），
    /// 外置光边、阴影、悬浮工具栏与缩放舞台同步切至普通帯，互不干扰其他置顶贴图。
    void setAlwaysOnTop(bool alwaysOnTop);
    bool isAlwaysOnTop() const noexcept { return m_alwaysOnTop; }

    /// 维护双带隔离 + 单图紧锚 Z-Order 池：[工具栏] > [贴图本体 i] > [贴图光边/阴影 i]，
    /// 分别在置顶帯 (WS_EX_TOPMOST) 与普通帯 (HWND_NOTOPMOST) 内保序互不串带。
    static void syncPinZOrderPool(HWND raisedPinHwnd = nullptr) noexcept;
    static HWND findLowestVisiblePinHwnd() noexcept;

    /// 设置鼠标穿透（点透）。开启后窗口忽略所有鼠标事件，透传到下层窗口。
    void setClickThrough(bool enable);
    bool isClickThrough() const { return m_clickThrough; }

    /// 切换光标所在贴图的鼠标穿透状态。供全局快捷键调用——
    /// 穿透窗口收不到右键，必须靠快捷键切回；且 WS_EX_TRANSPARENT 会被 WindowFromPoint 跳过，
    /// 故此处用窗口矩形包含判断定位光标下的贴图。
    static bool toggleClickThroughUnderCursor();

    /// 退出全部贴图的鼠标穿透状态，确保可靠恢复交互能力
    static void cancelAllClickThrough();

    /// 计算磁性吸附对齐坐标（默认 6 DIP 上限 10 物理像素，支持 /capture/pinEdgeSnapPx，拖拽中按住 Alt 临时禁用吸附）
    static POINT calculateMagneticSnap(HWND currentHwnd, POINT targetPos, int curW, int curH);

    /// 是否存活
    bool isAlive() const { return m_hwnd != nullptr; }

    ~PinWindow();

    // ── 全局管理 ─────────────────────────────────────────────────────────

    /// 关闭所有贴图窗口
    static void closeAll();

    /// 关闭除指定贴图外的所有其他贴图窗口
    static void closeAllExcept(const PinWindow* keepPin);

    /// 隐藏/显示所有贴图（在屏幕贴满时一键看桌面；隐藏后靠快捷键恢复）
    static void toggleHideAll();

    /// 自适应网格平铺输入与输出类型（复用 PinGridLayout.h 单一事实源）
    using PinGridItemInput = tools3000::capture::PinGridItemInput;
    using PinGridCellRect = tools3000::capture::PinGridCellRect;

    /// 默认沿用当前活跃分组过滤器（单组筛选态仅整理该组，全部态整理所有贴图）
    static constexpr int kArrangeUseActiveFilter = -2;

    /// 纯算法：基于工作区尺寸计算最优 (cols, rows) 不重叠网格平铺坐标与等比缩放目标尺寸
    static std::vector<PinGridCellRect> computeAdaptiveGridTileLayout(
        const RECT& workArea,
        const std::vector<PinGridItemInput>& items,
        float dpiScale,
        bool reserveTopGroupBar) {
        return computeAdaptivePinGridTileLayout(workArea, items, dpiScale, reserveTopGroupBar);
    }

    /// 整理贴图：以不重叠自适应网格平铺在所在显示器工作区，尊重单组过滤参数并恢复可见
    static void arrangeAll(int groupFilter = kArrangeUseActiveFilter);

    /// 收集当前可见（并符合当前分组筛选）的所有贴图原图用于拼图工作台合并（最多 24 张）
    static std::vector<cv::Mat> collectVisiblePinImages();
    static void openCollageFromVisiblePins();
    static bool matchesUndoCloseHotkey(WPARAM vk, bool ctrl, bool alt, bool shift);

    /// ── 贴图分组与按组查看全局编排 ───────────────────────────────────────
    static bool isAllHidden() noexcept { return s_allHidden; }
    static int activeGroupFilter() noexcept { return s_activeGroupFilter; }
    static void setActiveGroupFilter(int groupFilter);
    static bool isExplicitGroupCreated(int groupId) noexcept;
    static int nextAvailableGroupId() noexcept;
    static int createAndActivateNewGroup(PinWindow* assignPin = nullptr);
    static int groupAllUngrouped();
    static void arrangeGroup(int groupId);
    static size_t dissolveGroup(int groupId);
    static size_t closeGroup(int groupId);
    static size_t countInGroup(int groupId) noexcept;
    static void ensureExplicitGroupCreated(int groupId) noexcept;
    static void refreshGroupBar();
    static void refreshAllVisualsAndGroupBar();
    static void broadcastGroupStateChanged();

    /// 当前贴图交互偏好单一事实源读取
    static PinHoverToolbarOptions configuredHoverToolbarOptions() noexcept;
    static PinToolbarTriggerMode configuredToolbarTriggerMode() noexcept;
    static bool isDragFirstInteractionMode() noexcept;
    static bool isPinBorderEnabled() noexcept;
    static PinBorderStyle pinBorderStyle() noexcept;

    /// Click 触发模式下贴图外置工具栏粘滞展开态查询与显式收起（供主流程与测试验证）
    bool isClickToolbarPinned() const noexcept { return m_clickToolbarPinned; }
    void dismissClickToolbar(bool triggerRender = true);
    static bool shouldCollapseClickToolbarAfterButton(int btnId) noexcept;

    /// 当前贴图数量
    static size_t count() { return s_instances.size(); }

    /// 获取最近创建的贴图窗口实例（供桥接自省与集成测试调用）
    static std::shared_ptr<PinWindow> latestInstance() {
        return s_instances.empty() ? nullptr : s_instances.back();
    }

    /// 光标驻留接力唤醒入口：当外置浮条释放/交接时若光标正停在另一张贴图表面，立即唤醒其工具栏
    static void notifyCursorRestOnHwnd(HWND targetHwnd);

    /// 模块级后台 OCR 线程停机门禁与安全排空（插件卸载前等待在途识别线程退出，杜绝 FreeLibrary 崩溃）
    static void resetModuleShutdown() noexcept;
    static void beginModuleShutdown() noexcept;
    static bool waitForPendingOcrWorkers(uint32_t timeoutMs = 5000) noexcept;
    static uint32_t globalActiveOcrWorkerCount() noexcept;

    /// 判断源图是否包含真实透明像素（4 通道且存在 alpha < 255；决定是否启用 Per-Pixel Alpha 分层透明渲染）
    static bool imageHasRealTransparency(const cv::Mat& image) noexcept;

    /// 对 UpdateLayeredWindow 预乘 BGRA 缓冲施加可命中透明保底：非穿透态将 alpha==0 写入 (0,0,0,1)，
    /// 视觉 0.39% 不可见全透明，同时确保 Win32 鼠标拖拽/缩放/悬停/右键 100% 命中不点穿
    static void applyTransparentHitTestAlphaFloor(uint32_t* bgraPixels, size_t pixelCount) noexcept;

    /// 查询当前贴图是否处于 Per-Pixel Alpha 透明分层模式
    bool usesPerPixelAlpha() const noexcept { return m_usePerPixelAlpha; }

    /// ── 跨重启贴图会话持久化与启动无感恢复（模板化按需实例化，零外部符号泄漏至纯单测 TU） ──
    template <typename StoreT = PinSessionStore>
    static void initializeSessionPersistence(
        bool previousSessionUnclean = false,
        std::function<void(size_t recoveredCount, bool fromCrashRecovery)> onRestoreCompleted = {});

    template <typename StoreT = PinSessionStore>
    static void shutdownSessionPersistence();

    template <typename StoreT = PinSessionStore>
    static PinSessionSnapshot captureSessionSnapshotForStore(StoreT& store);

    template <typename StoreT = PinSessionStore>
    static size_t applyRestoredSessionFromStore(StoreT& store, PinSessionSnapshot&& session);

private:
    PinWindow();
    PinWindow(const PinWindow&) = delete;
    PinWindow& operator=(const PinWindow&) = delete;

    bool initWindow(HINSTANCE hInstance, int x, int y, int w, int h);
    bool createRenderResources(const cv::Mat& image);
    bool ensurePrimaryRenderTarget(UINT targetW, UINT targetH);
    bool ensureLayeredSurface(UINT width, UINT height);
    void releaseLayeredSurface() noexcept;
    bool presentLayeredSurface();
    void resizeRenderTarget(UINT width, UINT height);
    void resetRenderTargets() noexcept;
    bool ensureTextResources(float dpiScale);
    float measureUiTextWidth(const std::wstring& text, float dpiScale);
    SIZE computeFoldCapsuleSize(float dpiScale);
    bool prepareFoldPreviewCache(const POINT* triggerClientPt);
    void prepareFoldPeekCacheFromSource(const cv::Mat& src, bool& hasTransparentPixels);
    bool rebuildFoldPreviewForCurrentMode();
    bool ensureFoldPreviewBitmap();
    void clearFoldPreviewCache() noexcept;
    void onFoldedMouseMove();
    void onFoldHoverPeekTimer();
    void cancelFoldHoverPeek() noexcept;
    void renderFoldedThumbnail(D2D1_SIZE_F size, bool isDark, const D2D1_COLOR_F& textPrimary);
    void applySharpWindowCorners();
    void updateWindowCornerRegion();
    void focusWindowInternal(bool raiseZOrder);
    void render();
    void onExternalFloatingBarHoverEnter();
    void onExternalFloatingBarHoverLeave();
    void onExternalFloatingBarOwnershipLost();
    bool hitTestOcrBlockAtClientPoint(int x, int y) const;
    void applyLayeredOpacity();  // 按 opacity × 穿透提示系数 应用分层透明度
    void handleMouseWheel(WPARAM wParam, LPARAM lParam);
    void handleZoomWheel(int delta, POINT cursorScreenPt, bool hasCursorPt, bool fineMode = false);
    void handleZoomStageMouseInterrupt(UINT msg, WPARAM wParam, POINT screenPt);
    void stopZoomAnimation(bool renderFinalSharpness = false, bool snapToTarget = false);
    void finishZoomAnimationAtScale(double finalScale, bool updateHudBadge);
    void syncUploadedTextureResolutionIfNeeded(int targetW, int targetH);
    void applyScaleAtAnchor(float newScale, POINT anchorScreenPt, float relX, float relY, bool finalFrame);
    PinResizeDrag resizeDragAt(POINT screenPoint) const;
    void updateResizeDrag(POINT clientPoint);
    void endResizeDrag(bool restoreStartScale = false);
    void stepZoomAnimation();
    bool startOrUpdateZoomStage(const RECT& currentPinRect, double initialDt);
    void renderCurrentZoomStageFrame();
    void releaseZoomStage() noexcept;
    void invalidateZoomStageTexture() noexcept;

    static constexpr UINT_PTR kTimerIdZoomAnim = 4;
    static constexpr UINT_PTR kTimerIdZoomStageIdleRelease = 5;
    static constexpr UINT_PTR kTimerIdBusySpinner = 6;
    static constexpr UINT_PTR kTimerIdTranslatePillHide = 7;
    static constexpr UINT_PTR kTimerIdGifAnim = 8;
    static constexpr UINT_PTR kTimerIdColorToast = 9;
    static constexpr UINT_PTR kTimerIdFoldHoverPeek = 10;

    void scheduleNextGifFrameTimer();
    void stopGifAnimTimer() noexcept;
    void advanceGifFrame();
    void applyCurrentGifFrameToDisplay();
    void pushSnapshotToRecycleBin();
    cv::Rect clientCropRectToImageRect() const noexcept;

    static LRESULT CALLBACK pinWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    HWND m_hwnd = nullptr;
    float m_dpiScale = 1.0f;
    float m_opacity = 1.0f;
    float m_scale = 1.0f;
    bool m_zoomAnimating = false;
    bool m_zoomStageActive = false;
    bool m_zoomFineMode = false;
    double m_zoomCurScale = 1.0;
    double m_zoomTargetScale = 1.0;
    double m_zoomCurLeft = 0.0;
    double m_zoomCurTop = 0.0;
    double m_zoomAnchorX = 0.0;
    double m_zoomAnchorY = 0.0;
    double m_zoomAnchorRelX = 0.5;
    double m_zoomAnchorRelY = 0.5;
    PinZoomAnchorMode m_zoomAnchorMode = PinZoomAnchorMode::Cursor;
    int64_t m_zoomLastQpc = 0;
    uint64_t m_displayImageGeneration = 0;
    std::unique_ptr<PinZoomStage> m_zoomStage;
    std::unique_ptr<ScopedHighResTimerPeriod> m_zoomTimerPeriod;
    PinZoomPolicy::PinWheelAccumulator m_wheelAccumulator{};
    PinZoomPolicy::PinZoomAnchorSession m_directZoomAnchor{};
    int m_origWidth = 0;
    int m_origHeight = 0;
    bool m_isDragging = false;
    PinResizeDrag m_resizeDrag{};
    POINT m_dragOffset{};
    int m_pressedToolbarBtn = -1;
    POINT m_pressStartClientPt{};
    bool m_dragThresholdExceeded = false;
    bool m_pendingCtrlDragOut = false;
    bool m_hadSelectionOnLeftPress = false;
    bool m_leftPressMovedBeyondThreshold = false;
    bool m_leftPressStartedOnCanvas = false;
    bool m_dragDidMoveWindow = false;
    bool m_clickToolbarPinned = false;
    POINT m_lastRightClickClientPt{0, 0};

    // 贴图内直接取色微晶色块 Toast 状态 (1.6s 平滑淡出)
    std::wstring m_colorToastText;
    D2D1_COLOR_F m_colorToastSwatch{0.0f, 0.0f, 0.0f, 1.0f};
    uint64_t m_colorToastStartTick = 0;
    uint64_t m_colorToastUntilTick = 0;

    // 贴图内局部二次裁剪状态机与单步撤销快照
    bool m_cropMode = false;
    bool m_cropDragging = false;
    POINT m_cropStartPt{0, 0};
    RECT m_cropClientRect{0, 0, 0, 0};
    bool m_hasPreCropUndo = false;
    cv::Mat m_preCropImage;
    cv::Mat m_preCropCleanBase;
    std::vector<MarkupElement> m_preCropElements;
    RECT m_preCropWindowRect{0, 0, 0, 0};
    float m_preCropScale = 1.0f;

    // 动图 GIF 贴图多帧循环播放状态
    std::vector<cv::Mat> m_gifFrames;
    std::vector<int> m_gifFrameDelaysMs;
    size_t m_gifFrameIndex = 0;
    bool m_gifPlaying = true;
    std::wstring m_gifSourcePath;
    bool m_gifAnimTimerActive = false;
    std::wstring m_gifPauseBadgeText;
    uint64_t m_gifPauseBadgeUntilTick = 0;
    bool m_clickThrough = false;
    bool m_alwaysOnTop = true;
    bool m_showShadow = true;
    bool m_showBorder = true;
    bool m_forceBorderOverride = false;
    bool m_suppressZOrderRaise = false;
    bool m_focused = false;  // 选中态（键盘焦点）：显示高亮边框，可按 Esc 隐藏
    int m_historyBrowseIndex = 0;  // 获焦状态下时光机翻页游标 (0=最新, 1=上一张...)
    bool m_inverted = false;
    bool m_grayscale = false;
    bool m_folded = false;
    bool m_foldedMoved = false;
    int m_groupId = 0;
    RECT m_unfoldedRect{};
    cv::Mat m_colorBackup;
    
    // Hover Toolbar & Group Badge
    bool m_isHovering = false;
    bool m_trackingMouseLeave = false;
    float m_hoverAlpha = 0.0f;
    uint64_t m_hoverTime = 0;
    D2D1_RECT_F m_btnGroupBadgeRect = {};
    bool m_hoverGroupBadge = false;
    D2D1_RECT_F m_toolbarRect = {};
    D2D1_RECT_F m_btnFoldRect = {};
    D2D1_RECT_F m_btnRotateRect = {};
    D2D1_RECT_F m_btnInvertRect = {};
    D2D1_RECT_F m_btnEditRect = {};
    D2D1_RECT_F m_btnTextRect = {};
    D2D1_RECT_F m_btnTranslateRect = {};
    D2D1_RECT_F m_btnCopyRect = {};
    D2D1_RECT_F m_btnSaveRect = {};
    D2D1_RECT_F m_btnCloseRect = {};
    bool m_hoverFold = false;
    bool m_hoverRotate = false;
    bool m_hoverInvert = false;
    bool m_hoverEdit = false;
    bool m_hoverText = false;
    bool m_hoverTranslate = false;
    bool m_hoverCopy = false;
    bool m_hoverSave = false;
    bool m_hoverClose = false;
    // 紧凑 F3 文本/色卡贴图专属极简悬停双钮（一键复制原文 / 切入精确选字，移开 0 遮挡）
    D2D1_RECT_F m_btnCardQuickCopyRect = {};
    D2D1_RECT_F m_btnCardSelectTextRect = {};
    bool m_hoverCardQuickCopy = false;
    bool m_hoverCardSelectText = false;

    // 贴图直接划选与文字提取 (Live Text Selection & Copying)
    bool m_textSelectionMode = false;
    std::atomic<uint64_t> m_ocrVersion{1};
    std::atomic<uint64_t> m_ocrInFlightVersion{0};
    std::atomic<uint64_t> m_ocrRunCount{0};
    std::atomic<bool> m_extractTextInFlight{false};
    std::atomic<bool> m_silentOcrPreload{false};
    std::shared_ptr<std::atomic<uint32_t>> m_ocrActiveWorkers = std::make_shared<std::atomic<uint32_t>>(0);
    void invalidateOcrStateAndRefreshIfSelecting();
    void releaseGraphicsResources() noexcept;
    bool selectWordAtClientPoint(int clientX, int clientY);
    std::vector<PinOcrBlock> m_ocrBlocks;
    std::vector<PinQrCodeItem> m_qrCodes;
    bool m_hasTableStructure = false;
    mutable std::mutex m_ocrMutex;
    std::atomic<bool> m_ocrReady{false};
    std::atomic<bool> m_pendingSelectAllOcr{false};
    std::atomic<bool> m_pendingCopyAllOcr{false};
    std::atomic<bool> m_pendingOpenPanelOcr{false};
    std::vector<size_t> m_selectedBlockIndices;
    std::vector<PinBlockCharSpan> m_selectedCharSpans;
    int m_hoveredBlockIndex = -1;
    bool m_isSelectingText = false;
    bool m_isSelectingReplaceText = false;
    bool m_isCharStreamSelecting = false;
    bool m_showCrossRegionRectGuide = false;
    int m_anchorBlockIndex = -1;
    size_t m_anchorCharIndex = 0;
    POINT m_selectStart{};
    POINT m_selectEnd{};
    D2D1_RECT_F m_btnCopyFloatingRect = {};
    D2D1_RECT_F m_btnCopyTableFloatingRect = {};
    D2D1_RECT_F m_btnOpenPanelFloatingRect = {};
    D2D1_RECT_F m_btnHighlightFloatingRect = {};
    D2D1_RECT_F m_btnWavyFloatingRect = {};
    D2D1_RECT_F m_btnUnderlineFloatingRect = {};
    D2D1_RECT_F m_btnTextReplaceFloatingRect = {};
    D2D1_RECT_F m_btnTranslateFloatingRect = {};
    D2D1_RECT_F m_btnTranslateStatusRect = {};
    D2D1_RECT_F m_btnUndoFloatingRect = {};
    std::array<D2D1_RECT_F, 5> m_btnColorDotFloatingRects = {};
    PinTranslateBarLayout m_translateBarLayout{};
    PinTranslateBarButton m_hoverTranslateBarBtn = PinTranslateBarButton::None;
    PinTranslateBarButton m_pressedTranslateBarBtn = PinTranslateBarButton::None;
    bool m_hoverCopyFloating = false;
    bool m_hoverCopyTableFloating = false;
    bool m_hoverOpenPanelFloating = false;
    bool m_hoverHighlightFloating = false;
    bool m_hoverWavyFloating = false;
    bool m_hoverUnderlineFloating = false;
    bool m_hoverTextReplaceFloating = false;
    bool m_hoverTranslateFloating = false;
    bool m_hoverTranslateStatus = false;
    bool m_hoverUndoFloating = false;
    int m_hoveredColorDotIndex = -1;
    int m_textMarkupColorIndex = 0;
    bool m_ocrMarkupPreviewClean = false;

    // 原位无痕改字 (In-Place Text Replace) 实时编辑态与微调浮岛状态
    int m_editingTextReplaceIdx = -1;
    bool m_editingTextReplaceWasNew = false;
    bool m_isDraggingReplacePos = false;
    bool m_hoverReplaceDragHandle = false;
    POINT m_replaceDragStartClientPt{};
    float m_replaceDragOrigOffsetX = 0.0f;
    float m_replaceDragOrigOffsetY = 0.0f;
    D2D1_RECT_F m_trDragHandleRect = {};
    D2D1_RECT_F m_trEditBoxClientRect = {};
    std::vector<MarkupElement> m_editingTextReplaceBackup;
    D2D1_RECT_F m_btnTrFontDecRect = {};
    D2D1_RECT_F m_btnTrFontIncRect = {};
    D2D1_RECT_F m_btnTrWeightRect = {};
    D2D1_RECT_F m_btnTrFamilyRect = {};
    D2D1_RECT_F m_btnTrBgModeRect = {};
    D2D1_RECT_F m_btnTrReflowRect = {};
    D2D1_RECT_F m_btnTrDoneRect = {};
    int m_hoveredTrBtnId = -1;
    void updateImeCompositionAnchor() noexcept;
    void syncImeState(bool force = false) noexcept;
    bool isTextInputActive() const noexcept { return m_editingTextReplaceIdx >= 0; }
    tools3000::core::WindowImeGuard m_imeGuard;
    void clearTextReplaceToolbarRects() noexcept;
    int m_hoveredQrBadgeIndex = -1;
    bool m_lastChromeIsDark = true;
    bool m_lastToolbarIsDark = true;
    bool m_lastRenderedPixelGrid = false;
    bool m_lastRenderedOcrBadge = false;
    std::wstring m_hudBadgeText;
    uint64_t m_hudBadgeUntilTick = 0;
    uint64_t m_translatePillUntilTick = 0;

    std::vector<D2D1_RECT_F> collectTranslatedTextWindowRects(float scaleX, float scaleY) const;

    std::vector<cv::Rect> collectCoalescedSelectedTextRectsLocked() const;
    void recompositeMarkupPreservingOcr();
    void pushPinMarkupUndoState();
    std::deque<std::vector<MarkupElement>> m_pinUndoStack;
    std::deque<std::vector<MarkupElement>> m_pinRedoStack;

    void showTransientHudBadge(std::wstring text, uint32_t durationMs = 800, bool triggerInvalidate = true);
    void showAutoFitHudBadge();
    void setOcrStageText(std::wstring text);
    void setTranslateStageText(std::wstring text);
    void syncBusySpinnerTimer();
    void updateHoverAnimation();
    void clearHoverToolbarRects() noexcept;
    void clearTranslateBarState() noexcept;
    void handleTranslateBarButtonClick(PinTranslateBarButton btn);
    bool isTranslateBarButtonHitWithSlop(PinTranslateBarButton btn, int x, int y, float slopPx) const noexcept;
    int hitTestInteractiveButton(int x, int y) const noexcept;
    bool isInteractiveButtonHitWithSlop(int btnId, int x, int y, float slopPx) const noexcept;
    void executeInteractiveButton(int btnId, int clientX, int clientY, bool shiftHeld);

    uint64_t m_pinInstanceId = 0;
    std::string m_sessionPinId;
    uint32_t m_sessionContentRevision = 1;
    mutable uint64_t m_lastInteractionTick = 0;
    std::atomic<bool> m_ocrDeferredUntilHover{false};
    mutable std::mutex m_imageVaultMutex;
    mutable cv::Mat m_sourceImage;  // 原图副本，供"复制到剪贴板"（支持冷热无损双向迁移）
    mutable cv::Mat m_cleanBaseImage;  // 1:1 原始物理分辨率无损纯净底图（与矢量标注分离存储）
    mutable cv::Mat m_translatedImage; // 非破坏原位翻译译图副本（与 m_sourceImage 独立存放，0ms 瞬切对照）
    mutable PinLosslessImageSlot m_sourceVault;
    mutable PinLosslessImageSlot m_cleanBaseVault;
    mutable PinLosslessImageSlot m_translatedVault;
    mutable bool m_vaultSharesCleanWithSource = false;
    int m_uploadedBitmapWidth = 0;
    int m_uploadedBitmapHeight = 0;
    bool m_showingTranslation = false;
    std::atomic<bool> m_translationInFlight{false};
    std::atomic<uint64_t> m_translationVersion{0};
    std::shared_ptr<std::atomic<bool>> m_translateCancelFlag;
    std::atomic<bool> m_pendingTranslateAfterOcr{false};
    std::atomic<bool> m_pendingTranslateSelectedOnly{false};
    std::string m_translatedTargetLang;
    std::string m_translatedProviderUsed;
    std::wstring m_translatedProviderShort;
    std::wstring m_translatedProviderDetail;
    std::wstring m_ocrEngineShort;
    std::wstring m_ocrEngineDetail;
    bool m_ocrCachedFromWindowsFallback = false;
    std::string m_ocrScriptModeOverride; // 贴图级识字语种覆写（空表示跟随全局配置）
    bool m_cachedOcrEngineIsV6 = false;
    bool m_ocrEngineGenQueried = false;
    mutable std::mutex m_stageTextMutex;
    std::wstring m_ocrStageText;
    std::wstring m_translateStageText;
    float m_busySpinAngle = 0.0f;
    bool m_busySpinnerTimerActive = false;
    std::vector<TranslationParagraph> m_translatedParagraphs;
    uint64_t m_contentFingerprint = 0; // 当前贴图内容 64-bit 指纹（供 F3 贴图防重复套娃去重）
    uint64_t m_sidecarSourceFingerprint = 0; // 若由带水印导出版经 Sidecar 无损还原，记录原导出图指纹以维持 F3 去重
    std::vector<MarkupElement> m_markupElements;  // 1:1 原始像素空间下的独立可二次编辑矢量列表
    float m_cardCornerRadius = 0.0f;       // 微晶字签/色卡签基准像素圆角 (0 = 普通直角截图)
    std::wstring m_pinnedSourceText;       // 微晶字签/色卡签原始纯文本，支持零误差一键复制
    std::string m_noteUtf8;                // 自定义备注（另存/拖出文件名 SSOT + 剪贴板双向同步）
    uint64_t m_sourceClipboardItemId = 0;
    std::string m_imageContentHash;

    // D2D & DirectWrite 缓存
    struct PinBitmapTile {
        int x = 0;
        int y = 0;
        int width = 0;
        int height = 0;
        Microsoft::WRL::ComPtr<ID2D1Bitmap> bitmap;
    };
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1RenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_hwndRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_dcRenderTarget;
    bool m_usePerPixelAlpha = false;
    HDC m_layeredMemDc = nullptr;
    HBITMAP m_layeredDib = nullptr;
    HGDIOBJ m_layeredOldBmp = nullptr;
    void* m_layeredBits = nullptr;
    UINT m_layeredWidth = 0;
    UINT m_layeredHeight = 0;
    bool m_layeredSurfaceReady = false;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_bitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_foldPreviewBitmap;
    cv::Mat m_foldPreviewBgra;
    cv::Mat m_foldPeekBgra;
    bool m_foldPreviewHasAlpha = false;
    bool m_foldPreviewCenteredFit = false;
    bool m_foldPreviewContainFit = false;
    bool m_foldPeekTimerArmed = false;
    PinFoldThumbnailMode m_foldCachedMode = PinFoldThumbnailMode::Smart;
    std::vector<PinBitmapTile> m_bitmapTiles;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_uiLeadTextFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_uiCenterTextFormat;
    float m_cachedTextScale = 0.0f;
    bool m_cachedTextChinese = true;
    int m_cachedTextLangId = -1;

    // 全局实例管理
    static std::vector<std::shared_ptr<PinWindow>> s_instances;
    static bool s_classRegistered;
    static bool s_allHidden;  // toggleHideAll 的隐藏态
    static int s_activeGroupFilter; // -1=全部, 0=仅未分组, 1..32=仅对应组
    static std::array<bool, PinGroupConstants::kMaxGroupId + 1> s_createdGroups;
};

template <typename StoreT>
inline PinSessionSnapshot PinWindow::captureSessionSnapshotForStore(StoreT& store) {
    PinSessionSnapshot snap;
    snap.schemaVersion = StoreT::kSchemaVersion;
    snap.activeGroupFilter = s_activeGroupFilter;
    snap.allHidden = s_allHidden;
    for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
        if (s_createdGroups[static_cast<size_t>(g)]) {
            snap.createdGroups.push_back(g);
        }
    }
    snap.items.reserve(s_instances.size());

    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindow(pin->m_hwnd)) {
            continue;
        }
        if (pin->m_sessionPinId.empty()) {
            pin->m_sessionPinId = StoreT::generatePinId();
        }

        PinSessionItem item;
        item.id = pin->m_sessionPinId;
        if (pin->isAnimatedGif() && !pin->m_gifSourcePath.empty()) {
            item.kind = PinSessionItemKind::Gif;
        } else if (!pin->m_pinnedSourceText.empty()) {
            item.kind = PinSessionItemKind::Text;
        } else {
            item.kind = PinSessionItemKind::Image;
        }

        PinSessionContentKey key{};
        key.contentRevision = pin->m_sessionContentRevision;
        key.displayGeneration = pin->m_displayImageGeneration;
        key.contentFingerprint = pin->m_contentFingerprint;
        key.origWidth = pin->m_origWidth;
        key.origHeight = pin->m_origHeight;
        key.markupCount = pin->m_markupElements.size();
        key.inverted = pin->m_inverted;
        key.grayscale = pin->m_grayscale;
        if (item.kind == PinSessionItemKind::Gif) {
            key.gifSourcePath = pin->m_gifSourcePath;
        }

        if (auto cached = store.lookupCachedPersistedMedia(item.id, key); cached.has_value()) {
            item.mediaFile = cached->first;
            item.contentRevision = cached->second;
            key.contentRevision = cached->second;
        } else {
            if (pin->m_sessionContentRevision == 0) {
                pin->m_sessionContentRevision = 1;
            } else {
                ++pin->m_sessionContentRevision;
            }
            key.contentRevision = pin->m_sessionContentRevision;
            item.contentRevision = pin->m_sessionContentRevision;
            item.mediaFile = StoreT::buildMediaFileName(item.id, item.contentRevision, item.kind);

            if (item.kind == PinSessionItemKind::Gif) {
                item.gifSourcePath = pin->m_gifSourcePath;
                if (!pin->m_gifFrames.empty() && !pin->m_gifFrames[0].empty()) {
                    item.image = pin->m_gifFrames[0].clone();
                }
            } else {
                pin->ensureImagesMaterialized();
                std::lock_guard<std::mutex> vLock(pin->m_imageVaultMutex);
                if (!pin->m_sourceImage.empty()) {
                    item.image = pin->m_sourceImage.clone();
                }
                if (pin->m_grayscale && !pin->m_colorBackup.empty()) {
                    item.rawColorBackup = pin->m_colorBackup.clone();
                }
                item.needsPixelNormalization = (pin->m_inverted || pin->m_grayscale);
            }
        }
        item.hasContentKey = true;
        item.contentKey = std::move(key);

        RECT winRc{};
        if (GetWindowRect(pin->m_hwnd, &winRc)) {
            item.x = static_cast<int>(winRc.left);
            item.y = static_cast<int>(winRc.top);
            item.width = (std::max)(1, static_cast<int>(winRc.right - winRc.left));
            item.height = (std::max)(1, static_cast<int>(winRc.bottom - winRc.top));
        }
        item.origWidth = pin->m_origWidth;
        item.origHeight = pin->m_origHeight;
        item.scale = pin->m_scale;
        item.opacity = pin->m_opacity;
        item.groupId = pin->m_groupId;
        item.collapsed = pin->m_folded;
        if (pin->m_folded &&
            pin->m_unfoldedRect.right > pin->m_unfoldedRect.left &&
            pin->m_unfoldedRect.bottom > pin->m_unfoldedRect.top) {
            item.hasUnfoldedRect = true;
            item.unfoldedRect = pin->m_unfoldedRect;
        }
        item.clickThrough = pin->m_clickThrough;
        item.alwaysOnTop = pin->m_alwaysOnTop;
        item.shadowEnabled = pin->m_showShadow;
        item.borderEnabled = pin->m_showBorder;
        item.inverted = pin->m_inverted;
        item.grayscale = pin->m_grayscale;
        item.gifPlaying = pin->m_gifPlaying;
        item.cardCornerRadius = pin->m_cardCornerRadius;
        item.ocrScriptMode = pin->m_ocrScriptModeOverride;
        item.noteUtf8 = pin->m_noteUtf8;
        item.sourceClipboardItemId = pin->m_sourceClipboardItemId;
        item.imageContentHash = pin->m_imageContentHash;
        if (!pin->m_pinnedSourceText.empty()) {
            item.textContentUtf8 = tools3000::core::WinUtils::wstringToUtf8(pin->m_pinnedSourceText);
        }

        snap.items.push_back(std::move(item));
    }
    return snap;
}

template <typename StoreT>
inline size_t PinWindow::applyRestoredSessionFromStore(StoreT& store, PinSessionSnapshot&& session) {
    if (session.items.empty()) {
        return 0;
    }

    RECT primaryWork{};
    const auto monitorWorkAreas = StoreT::enumerateMonitorWorkAreas(primaryWork);

    for (int gid : session.createdGroups) {
        ensureExplicitGroupCreated(gid);
    }

    const int prevFilter = s_activeGroupFilter;
    s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;

    size_t restoredCount = 0;
    for (auto& item : session.items) {
        std::wstring sourceTextW;
        if (!item.textContentUtf8.empty()) {
            sourceTextW = tools3000::core::WinUtils::utf8ToWstring(item.textContentUtf8);
        }

        cv::Mat displayMat = item.image;
        if (displayMat.empty() && item.kind == PinSessionItemKind::Text && !sourceTextW.empty()) {
            cv::Scalar bgr;
            std::wstring colorLabel;
            if (parseColorString(sourceTextW, bgr, colorLabel)) {
                displayMat = renderColorSwatch(bgr, colorLabel, 1.0f);
            } else {
                displayMat = renderTextToImage(sourceTextW);
            }
        }
        if (displayMat.empty()) {
            continue;
        }

        const float safeScale = std::clamp(item.scale, 0.1f, 5.0f);
        const int targetW = (std::max)(16, static_cast<int>(std::lround(static_cast<double>(displayMat.cols) * safeScale)));
        const int targetH = (std::max)(16, static_cast<int>(std::lround(static_cast<double>(displayMat.rows) * safeScale)));

        const int rawUnfoldedX = (item.collapsed && item.hasUnfoldedRect)
            ? static_cast<int>(item.unfoldedRect.left) : item.x;
        const int rawUnfoldedY = (item.collapsed && item.hasUnfoldedRect)
            ? static_cast<int>(item.unfoldedRect.top) : item.y;
        const RECT clampedUnfolded = StoreT::clampRectToAvailableMonitors(
            RECT{rawUnfoldedX, rawUnfoldedY, rawUnfoldedX + targetW, rawUnfoldedY + targetH},
            monitorWorkAreas, primaryWork);

        auto pin = create(
            displayMat,
            static_cast<int>(clampedUnfolded.left),
            static_cast<int>(clampedUnfolded.top),
            item.cardCornerRadius,
            sourceTextW,
            /*cleanBaseImage=*/{},
            /*markupElements=*/{},
            /*autoStartLiveOcr=*/false,
            /*precomputedTextBlocks=*/{},
            safeScale);
        if (!pin || !pin->m_hwnd || !IsWindow(pin->m_hwnd)) {
            continue;
        }

        pin->m_sessionPinId = item.id.empty() ? StoreT::generatePinId() : item.id;
        pin->m_sessionContentRevision = (item.contentRevision == 0) ? 1u : item.contentRevision;
        pin->m_groupId = PinGroupPalette::normalizeGroupId(item.groupId);
        pin->m_showShadow = item.shadowEnabled;
        if (item.borderEnabled.has_value()) {
            pin->m_showBorder = *item.borderEnabled;
            if (pin->m_showBorder && pinBorderStyle() == PinBorderStyle::None) {
                pin->m_forceBorderOverride = true;
            }
        }
        pin->m_opacity = std::clamp(item.opacity, 0.1f, 1.0f);
        if (!item.ocrScriptMode.empty()) {
            pin->m_ocrScriptModeOverride = item.ocrScriptMode;
        }
        pin->m_noteUtf8 = item.noteUtf8;
        pin->m_sourceClipboardItemId = item.sourceClipboardItemId;
        pin->m_imageContentHash = item.imageContentHash;

        if (item.kind == PinSessionItemKind::Gif && !item.decodedGifFrames.empty()) {
            pin->m_gifFrames = std::move(item.decodedGifFrames);
            pin->m_gifFrameDelaysMs = std::move(item.decodedGifDelaysMs);
            pin->m_gifFrameIndex = 0;
            pin->m_gifPlaying = item.gifPlaying && (pin->m_gifFrames.size() > 1);
            pin->m_gifSourcePath = item.gifSourcePath;
        } else if (sourceTextW.empty() && pin->isLiveTextEnabled()) {
            pin->m_ocrDeferredUntilHover.store(true, std::memory_order_release);
        }

        if (!item.alwaysOnTop) {
            pin->m_alwaysOnTop = false;
            SetWindowPos(pin->m_hwnd, HWND_NOTOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if (item.clickThrough) {
            pin->m_clickThrough = true;
            LONG_PTR ex = GetWindowLongPtrW(pin->m_hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(pin->m_hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT);
        }
        if (item.inverted) {
            pin->invertColors();
        }
        if (item.grayscale) {
            pin->toggleGrayscale();
        }
        if (item.collapsed) {
            pin->toggleFold();
            RECT foldRc{};
            if (GetWindowRect(pin->m_hwnd, &foldRc)) {
                const int fw = (std::max)(16, static_cast<int>(foldRc.right - foldRc.left));
                const int fh = (std::max)(16, static_cast<int>(foldRc.bottom - foldRc.top));
                const RECT clampedFold = StoreT::clampRectToAvailableMonitors(
                    RECT{item.x, item.y, item.x + fw, item.y + fh},
                    monitorWorkAreas, primaryWork);
                SetWindowPos(pin->m_hwnd, nullptr,
                             static_cast<int>(clampedFold.left),
                             static_cast<int>(clampedFold.top),
                             0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            pin->m_unfoldedRect = clampedUnfolded;
        } else if (pin->isGifPlaying()) {
            pin->scheduleNextGifFrameTimer();
        }

        pin->applyLayeredOpacity();
        pin->render();

        if (!item.mediaFile.empty()) {
            PinSessionContentKey key{};
            key.contentRevision = pin->m_sessionContentRevision;
            key.displayGeneration = pin->m_displayImageGeneration;
            key.contentFingerprint = pin->m_contentFingerprint;
            key.origWidth = pin->m_origWidth;
            key.origHeight = pin->m_origHeight;
            key.markupCount = pin->m_markupElements.size();
            key.inverted = pin->m_inverted;
            key.grayscale = pin->m_grayscale;
            if (item.kind == PinSessionItemKind::Gif) {
                key.gifSourcePath = pin->m_gifSourcePath;
            }
            store.recordCachedPersistedMedia(
                pin->m_sessionPinId, key, item.mediaFile, pin->m_sessionContentRevision);
        }

        ++restoredCount;
    }

    s_activeGroupFilter = prevFilter;
    const int desiredFilter = PinGroupPalette::normalizeFilter(session.activeGroupFilter);
    const bool filterHasTargets =
        desiredFilter == PinGroupConstants::kFilterAllGroups ||
        countInGroup(desiredFilter) > 0 ||
        (desiredFilter >= PinGroupConstants::kMinGroupId && isExplicitGroupCreated(desiredFilter));
    if (desiredFilter != PinGroupConstants::kFilterAllGroups && filterHasTargets) {
        setActiveGroupFilter(desiredFilter);
    } else {
        s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
        syncPinZOrderPool();
        refreshGroupBar();
    }

    LOG_INFO("PinWindow: restored {} persisted desktop pin(s) on startup", restoredCount);
    return restoredCount;
}

template <typename StoreT>
inline void PinWindow::initializeSessionPersistence(
    bool previousSessionUnclean,
    std::function<void(size_t recoveredCount, bool fromCrashRecovery)> onRestoreCompleted) {
    auto& store = StoreT::instance();
    PinSessionHooks hooks{};
    hooks.captureSnapshot = [&store]() -> PinSessionSnapshot {
        return PinWindow::captureSessionSnapshotForStore(store);
    };
    hooks.applyRestoredSession = [&store](PinSessionSnapshot&& session) {
        const size_t applied = PinWindow::applyRestoredSessionFromStore(store, std::move(session));
        store.noteAppliedRestoreCount(applied);
    };
    hooks.postToUiThread = [](std::function<void()> task) {
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            dispatcher.post(std::move(task));
        } else if (task) {
            task();
        }
    };
    hooks.onRestoreCompleted = std::move(onRestoreCompleted);
    store.initialize(std::move(hooks));
    (void)store.startAsyncRestoreIfEnabled(previousSessionUnclean);
}

template <typename StoreT>
inline void PinWindow::shutdownSessionPersistence() {
    StoreT::instance().flushSyncAndBeginShutdown();
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_PINWINDOW_H
