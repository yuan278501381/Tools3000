// ─────────────────────────────────────────────────────────────────────────────
// NativeSuperPanelHost.cpp — 类 uTools 上下文感知原生超级面板宿主实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/NativeSuperPanelHost.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "clipboard/ClipboardManager.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <shellapi.h>
#include <algorithm>
#include <cctype>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <thread>

namespace tools3000::ui {

namespace {

std::string queryProcessBaseName(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0) return {};
    HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProc) return {};
    wchar_t pathBuf[MAX_PATH * 2] = {};
    DWORD len = static_cast<DWORD>(std::size(pathBuf));
    std::string out;
    if (QueryFullProcessImageNameW(hProc, 0, pathBuf, &len) && len > 0) {
        std::error_code ec;
        const auto name = std::filesystem::path(pathBuf).filename().wstring();
        out = tools3000::core::WinUtils::wstringToUtf8(name);
    }
    CloseHandle(hProc);
    return out;
}

std::string queryWindowTitleUtf8(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t buf[256] = {};
    const int n = GetWindowTextW(hwnd, buf, static_cast<int>(std::size(buf)));
    if (n <= 0) return {};
    return tools3000::core::WinUtils::wstringToUtf8(std::wstring(buf, static_cast<size_t>(n)));
}

void writeUtf8ToClipboardPublic(const std::string& utf8) noexcept {
    const std::wstring wide = tools3000::core::WinUtils::utf8ToWstring(utf8);
    if (!OpenClipboard(nullptr)) return;
    EmptyClipboard();
    const size_t bytes = (wide.size() + 1) * sizeof(wchar_t);
    if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, bytes)) {
        if (void* ptr = GlobalLock(h)) {
            std::memcpy(ptr, wide.c_str(), bytes);
            GlobalUnlock(h);
            if (!SetClipboardData(CF_UNICODETEXT, h)) {
                GlobalFree(h);
            }
        } else {
            GlobalFree(h);
        }
    }
    CloseClipboard();
}

std::string readCurrentClipboardTextUtf8() noexcept {
    if (!OpenClipboard(nullptr)) return {};
    std::wstring wide;
    if (HANDLE h = GetClipboardData(CF_UNICODETEXT)) {
        if (const auto* ptr = static_cast<const wchar_t*>(GlobalLock(h))) {
            wide.assign(ptr);
            GlobalUnlock(h);
        }
    }
    CloseClipboard();
    return tools3000::core::WinUtils::wstringToUtf8(wide);
}

bool hasImageOnClipboardNow() noexcept {
    return IsClipboardFormatAvailable(CF_DIB) != FALSE ||
           IsClipboardFormatAvailable(CF_BITMAP) != FALSE;
}

constexpr const char* kClipboardImageOcrSentinel = "__t3k_clip_image__";

std::string toLowerAsciiSimple(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char ch : s) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

bool isTools3000OwnProcessName(std::string_view procName) noexcept {
    const std::string low = toLowerAsciiSimple(procName);
    return low == "tools3000.exe" || low == "tools3000_gpuihost.exe" ||
           low == "tools3000_uihost.exe" || low == "tools3000_windowkit.exe";
}

bool isImageFilePath(std::string_view path) noexcept {
    const size_t dot = path.find_last_of('.');
    if (dot == std::string_view::npos) return false;
    const std::string ext = toLowerAsciiSimple(path.substr(dot));
    return ext == ".png" || ext == ".jpg" || ext == ".jpeg" || ext == ".webp" ||
           ext == ".bmp" || ext == ".gif" || ext == ".tif" || ext == ".tiff" ||
           ext == ".ico" || ext == ".avif" || ext == ".heic";
}

std::string truncateUtf8Safe(const std::string& input, size_t maxBytes) {
    if (input.size() <= maxBytes) return input;
    size_t len = maxBytes;
    while (len > 0 && (static_cast<unsigned char>(input[len]) & 0xC0) == 0x80) {
        --len;
    }
    return input.substr(0, len);
}

std::string trimWhitespaceSimple(std::string_view s) {
    size_t a = 0;
    while (a < s.size() && std::isspace(static_cast<unsigned char>(s[a]))) ++a;
    size_t b = s.size();
    while (b > a && std::isspace(static_cast<unsigned char>(s[b - 1]))) --b;
    return std::string(s.substr(a, b - a));
}

/// 将剪贴板 CF_DIB 零依赖快速落盘为临时 BMP（供动作流「剪贴板图片 -> 离线 OCR 识字」调用）
bool saveClipboardDibToTempBmp(std::filesystem::path& outPath) noexcept {
    if (!OpenClipboard(nullptr)) return false;
    bool ok = false;
    if (HANDLE hDib = GetClipboardData(CF_DIB)) {
        const SIZE_T dibSize = GlobalSize(hDib);
        if (dibSize >= sizeof(BITMAPINFOHEADER)) {
            if (const auto* dibPtr = static_cast<const uint8_t*>(GlobalLock(hDib))) {
                const auto* bih = reinterpret_cast<const BITMAPINFOHEADER*>(dibPtr);
                DWORD colorTableBytes = 0;
                if (bih->biBitCount <= 8) {
                    const DWORD colors = bih->biClrUsed ? bih->biClrUsed : (1u << bih->biBitCount);
                    colorTableBytes = colors * sizeof(RGBQUAD);
                } else if (bih->biCompression == BI_BITFIELDS && bih->biSize == sizeof(BITMAPINFOHEADER)) {
                    colorTableBytes = 3 * sizeof(DWORD);
                }
                BITMAPFILEHEADER bfh{};
                bfh.bfType = 0x4D42;  // "BM"
                bfh.bfOffBits = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + bih->biSize + colorTableBytes);
                bfh.bfSize = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + dibSize);

                std::error_code ec;
                const auto tmpDir = std::filesystem::temp_directory_path(ec);
                if (!ec) {
                    static std::atomic<uint64_t> seq{0};
                    const std::wstring fname = L"t3k_wf_ocr_" +
                        std::to_wstring(GetCurrentProcessId()) + L"_" +
                        std::to_wstring(GetTickCount64()) + L"_" +
                        std::to_wstring(seq.fetch_add(1, std::memory_order_relaxed)) + L".bmp";
                    outPath = tmpDir / fname;
                    std::ofstream ofs(outPath, std::ios::binary | std::ios::trunc);
                    if (ofs.is_open()) {
                        ofs.write(reinterpret_cast<const char*>(&bfh), sizeof(bfh));
                        ofs.write(reinterpret_cast<const char*>(dibPtr), static_cast<std::streamsize>(dibSize));
                        ofs.flush();
                        ok = ofs.good();
                    }
                }
                GlobalUnlock(hDib);
            }
        }
    }
    CloseClipboard();
    if (!ok && !outPath.empty()) {
        std::error_code ec;
        std::filesystem::remove(outPath, ec);
        outPath.clear();
    }
    return ok;
}

tools3000::core::TextTransformResult runOcrOnImagePathViaBridge(const std::string& imagePathUtf8) {
    if (!tools3000::core::MessageBridge::instance().hasHandler("ocr.recognizeImageFile")) {
        return {false, {}, "ocr_plugin_disabled", {}};
    }
    const auto resp = tools3000::core::MessageBridge::instance().invokeHandler(
        "ocr.recognizeImageFile",
        nlohmann::json{{"path", imagePathUtf8}, {"copyToClipboard", false}});
    const bool ok = resp.is_object() && resp.value("success", false);
    const std::string text = resp.is_object() ? resp.value("text", std::string{}) : std::string{};
    if (!ok || trimWhitespaceSimple(text).empty()) {
        return {false, {}, "ocr_empty", {}};
    }
    return {true, text, {}, "deepocr"};
}

}  // namespace

NativeSuperPanelHost& NativeSuperPanelHost::instance() {
    static NativeSuperPanelHost inst;
    return inst;
}

NativeSuperPanelHost::~NativeSuperPanelHost() {
    destroy();
}

void NativeSuperPanelHost::initialize() {
    ensureSubscriptions();
    auto& engine = tools3000::core::ActionPipelineEngine::instance();
    // 依赖倒置注册离线 OCR 文本变换步骤（支持图片文件路径与剪贴板截图，零反向依赖 capture/ocr 模块）
    engine.registerTextStep(
        "ocr",
        [](const std::string& input, const tools3000::core::WorkflowDefinition&) -> tools3000::core::TextTransformResult {
            const std::string trimmed = trimWhitespaceSimple(input);
            if (trimmed == kClipboardImageOcrSentinel) {
                std::filesystem::path tmpBmp;
                if (!saveClipboardDibToTempBmp(tmpBmp)) {
                    return {false, {}, "ocr_requires_image", {}};
                }
                const auto res = runOcrOnImagePathViaBridge(tools3000::core::WinUtils::pathToUtf8(tmpBmp));
                std::error_code ec;
                std::filesystem::remove(tmpBmp, ec);
                return res;
            }
            if (!trimmed.empty() && isImageFilePath(trimmed)) {
                std::error_code ec;
                if (std::filesystem::is_regular_file(tools3000::core::WinUtils::utf8ToWstring(trimmed), ec) && !ec) {
                    return runOcrOnImagePathViaBridge(trimmed);
                }
            }
            return {false, {}, "ocr_requires_image", {}};
        });
    engine.setWorkflowDispatchSink(
        [this](const tools3000::core::WorkflowDefinition& wf,
               const tools3000::core::DetectedContextSnapshot& ctx) -> bool {
            executeWorkflowWithContext(wf, ctx);
            return true;
        });
}

void NativeSuperPanelHost::ensureSubscriptions() {
    if (m_subscribed.exchange(true, std::memory_order_acq_rel)) {
        return;
    }

    auto registerOn = [this](NativeUiHostClient& client) {
        client.registerTargetEventListener("superpanel", [this](const std::string& method, const json& payload) {
            if (method == "shown") {
                m_visible.store(true, std::memory_order_release);
                const intptr_t rawHwnd = payload.value("hwnd", static_cast<intptr_t>(0));
                if (rawHwnd != 0) {
                    m_hwnd.store(reinterpret_cast<HWND>(rawHwnd), std::memory_order_release);
                }
            } else if (method == "hidden") {
                m_visible.store(false, std::memory_order_release);
            } else if (method == "actionInvoked") {
                const std::string actionId = payload.value("actionId", std::string{});
                if (!actionId.empty()) {
                    tools3000::core::DetectedContextSnapshot ctxCopy;
                    {
                        std::lock_guard<std::mutex> lock(m_ctxMutex);
                        ctxCopy = m_lastContext;
                    }
                    tools3000::core::MainThreadDispatcher::instance().post([this, actionId, ctxCopy]() {
                        executeActionId(actionId, ctxCopy);
                    });
                }
            }
        });
    };
    registerOn(NativeUiHostClient::instance());
    registerOn(NativeUiHostClient::gpuiInstance());

    m_themeSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ThemeChangedEvent>(
        [](const tools3000::core::ThemeChangedEvent&) {
            auto& cfg = tools3000::core::ConfigManager::instance();
            const json appearance{
                {"dark", tools3000::core::NativeThemePalette::isEffectiveDarkMode()},
                {"accentColor", cfg.get<std::string>("/general/accentColor", "blue")},
                {"surfaceMaterial", cfg.get<std::string>("/general/surfaceMaterial", "mica")},
                {"languageTag", cfg.get<std::string>("/general/language", "zh")},
                {"fontFamily", cfg.get<std::string>("/general/fontFamily", "bundled")},
            };
            if (NativeUiHostClient::instance().isConnected()) {
                (void)NativeUiHostClient::instance().sendCommand("superpanel", "setAppearance", appearance);
            }
            if (NativeUiHostClient::gpuiInstance().isConnected()) {
                (void)NativeUiHostClient::gpuiInstance().sendCommand("superpanel", "setAppearance", appearance);
            }
        });
}

tools3000::core::DetectedContextSnapshot NativeSuperPanelHost::captureContextSnapshot(
    POINT cursorPt,
    HWND preferredHwnd,
    bool captureSelectionViaCopy) {
    tools3000::core::DetectedContextSnapshot snap;
    snap.cursorX = cursorPt.x;
    snap.cursorY = cursorPt.y;

    HWND fg = (preferredHwnd && IsWindow(preferredHwnd)) ? preferredHwnd : GetForegroundWindow();
    snap.foregroundProcess = queryProcessBaseName(fg);
    snap.foregroundTitle = queryWindowTitleUtf8(fg);

    // 1. 优先探测资源管理器 / 桌面选中文件（0 副作用、零剪贴板触碰）
    if (tools3000::core::QuickLookSelectionRegistry::instance().canHandleForegroundFast()) {
        const auto res = tools3000::core::QuickLookSelectionRegistry::instance().resolveSelectedFileExForForeground();
        if (res.status == tools3000::core::QuickLookResolveStatus::MatchedFile && !res.filePath.empty()) {
            snap.selectedFiles.push_back(tools3000::core::WinUtils::wstringToUtf8(res.filePath));
        }
    }

    // 2. 若未选中文件，快速探测焦点可编辑性并可选无损抓选区文本
    if (snap.selectedFiles.empty()) {
        bool confirmedRo = false;
        snap.isEditableFocus = InPlaceTextReplacer::probeFocusedControlEditable(nullptr, &confirmedRo);
        if (captureSelectionViaCopy) {
            auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
            clipMgr.beginInternalClipboardBypass();
            snap.selectedText = tools3000::core::WinUtils::captureSelectedText();
            clipMgr.endInternalClipboardBypass(GetClipboardSequenceNumber());
        }
    }

    snap.clipboardText = readCurrentClipboardTextUtf8();
    snap.hasClipboardImage = hasImageOnClipboardNow();
    snap.kind = tools3000::core::ActionPipelineEngine::classifyContext(snap);
    return snap;
}

void NativeSuperPanelHost::toggleAtCursor(POINT cursorPt, HWND preferredHwnd) {
    if (isVisible()) {
        // 防过期 m_visible 假死：若真实 HWND 已隐藏或销毁则重置标记继续正常弹出
        HWND h = m_hwnd.load(std::memory_order_acquire);
        if (!h || (IsWindow(h) && IsWindowVisible(h))) {
            hide();
            return;
        }
        m_visible.store(false, std::memory_order_release);
    }
    initialize();

    std::thread([this, cursorPt, preferredHwnd]() {
        try {
            HWND targetFg = (preferredHwnd && IsWindow(preferredHwnd)) ? preferredHwnd : GetForegroundWindow();
            const bool isOwnProcess = isTools3000OwnProcessName(queryProcessBaseName(targetFg));
            // 仅当来源窗为外部应用时才触发无损 Ctrl+C 选区抓取，避免在设置页点击「体验超级面板」向设置窗误发 Ctrl+C
            const auto snap = captureContextSnapshot(cursorPt, targetFg, !isOwnProcess);
            {
                std::lock_guard<std::mutex> lock(m_ctxMutex);
                m_lastContext = snap;
                m_lastForegroundHwnd = isOwnProcess ? nullptr : targetFg;
            }

            auto& client = NativeUiHostClient::activeHostForPolicy();
            if (!client.ensureConnected(4000)) {
                LOG_WARN("NativeSuperPanelHost: native UI host unavailable");
                return;
            }

            auto& cfg = tools3000::core::ConfigManager::instance();
            const std::string lang = cfg.get<std::string>("/general/language", "zh");
            const bool isZh = tools3000::core::isUiLanguageChinese();
            auto payload = tools3000::core::ActionPipelineEngine::instance().buildSuperPanelPayload(snap, isZh);
            payload["dark"] = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
            payload["accentColor"] = cfg.get<std::string>("/general/accentColor", "blue");
            payload["languageTag"] = lang;
            payload["fontFamily"] = cfg.get<std::string>("/general/fontFamily", "bundled");
            payload["anchorX"] = static_cast<int>(cursorPt.x);
            payload["anchorY"] = static_cast<int>(cursorPt.y);

            if (client.sendCommand("superpanel", "show", payload)) {
                m_visible.store(true, std::memory_order_release);
            }
        } catch (const std::exception& ex) {
            LOG_ERROR("NativeSuperPanelHost: failed to show super panel: {}", ex.what());
        } catch (...) {
            LOG_ERROR("NativeSuperPanelHost: unknown error showing super panel");
        }
    }).detach();
}

void NativeSuperPanelHost::hide() {
    m_visible.store(false, std::memory_order_release);
    if (NativeUiHostClient::instance().isConnected()) {
        (void)NativeUiHostClient::instance().sendCommand("superpanel", "hide", json::object());
    }
    if (NativeUiHostClient::gpuiInstance().isConnected()) {
        (void)NativeUiHostClient::gpuiInstance().sendCommand("superpanel", "hide", json::object());
    }
}

void NativeSuperPanelHost::destroy() {
    m_visible.store(false, std::memory_order_release);
    m_hwnd.store(nullptr, std::memory_order_release);
    if (m_subscribed.exchange(false, std::memory_order_acq_rel)) {
        NativeUiHostClient::instance().unregisterTargetEventListener("superpanel");
        NativeUiHostClient::gpuiInstance().unregisterTargetEventListener("superpanel");
        if (m_themeSubId != 0) {
            tools3000::core::EventBus::instance().unsubscribe(m_themeSubId);
            m_themeSubId = 0;
        }
    }
    if (NativeUiHostClient::instance().isConnected()) {
        (void)NativeUiHostClient::instance().sendCommand("superpanel", "destroy", json::object());
    }
    if (NativeUiHostClient::gpuiInstance().isConnected()) {
        (void)NativeUiHostClient::gpuiInstance().sendCommand("superpanel", "destroy", json::object());
    }
}

void NativeSuperPanelHost::executeWorkflowWithContext(
    const tools3000::core::WorkflowDefinition& wf,
    const tools3000::core::DetectedContextSnapshot& ctx) {
    if (wf.inputSource == "region_capture") {
        auto& bus = tools3000::core::EventBus::instance();
        const bool wantsTranslate = std::find(wf.steps.begin(), wf.steps.end(), "translate") != wf.steps.end();
        const bool hasSub = wantsTranslate
            ? (bus.subscriberCount<tools3000::core::ActionTriggerCaptureTranslateEvent>() > 0)
            : (bus.subscriberCount<tools3000::core::ActionTriggerOcrEvent>() > 0);
        if (!hasSub) {
            bus.publish(tools3000::core::ShowToastEvent{tools3000::core::UiI18n::trW(
                L"请先在「功能模块」中开启「截图、贴图与录屏」后再执行框选动作流",
                L"Enable Capture & OCR module first to run region capture workflows")});
            return;
        }
        if (wantsTranslate) {
            tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::CaptureRegionTranslate);
        } else {
            const bool forceSilentCopy =
                (wf.id == "preset.capture_ocr_copy") || (wf.outputAction == "copy_clipboard");
            auto& bridge = tools3000::core::MessageBridge::instance();
            if (forceSilentCopy && bridge.hasHandler("capture.triggerOcr")) {
                (void)bridge.invokeHandler("capture.triggerOcr", json{{"presentation", "silent_copy"}});
            } else {
                tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::CaptureRegionOcr);
            }
        }
        return;
    }

    const bool fromOwnUi = isTools3000OwnProcessName(ctx.foregroundProcess);
    HWND savedExternalHwnd = nullptr;
    {
        std::lock_guard<std::mutex> lock(m_ctxMutex);
        if (m_lastForegroundHwnd && IsWindow(m_lastForegroundHwnd)) {
            savedExternalHwnd = m_lastForegroundHwnd;
        }
    }

    // 直接图片贴图快捷通道（选中图片文件或剪贴板图片 -> 输出桌面贴图且无文字变换步骤）
    if (wf.outputAction == "pin_clipboard") {
        if (wf.inputSource == "selected_files" && !ctx.selectedFiles.empty() && isImageFilePath(ctx.selectedFiles[0])) {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionPinImageFileEvent{ctx.selectedFiles[0], false, false});
            return;
        }
        const bool hasTextSteps = !wf.steps.empty() &&
            std::any_of(wf.steps.begin(), wf.steps.end(), [](const std::string& s) { return !s.empty(); });
        if ((wf.inputSource == "clipboard" || wf.inputSource == "smart_auto") &&
            ctx.hasClipboardImage && !hasTextSteps) {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::PasteAsPin);
            });
            return;
        }
    }

    if (wf.outputAction == "replace_inplace") {
        const POINT pt{ctx.cursorX, ctx.cursorY};
        if (fromOwnUi && trimWhitespaceSimple(ctx.selectedText).empty()) {
            // 在设置页点击「运行」测试原位替换动作流时，若剪贴板有文本则降级直接展示译文/净化结果，避免误向设置窗发 Ctrl+C
            const std::string clipTrimmed = trimWhitespaceSimple(ctx.clipboardText);
            if (clipTrimmed.empty()) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::UiI18n::trW(
                        L"请在目标输入框选中文本后按原位翻译快捷键（或先复制文字后再试运行）",
                        L"Select text in a target editor and press the hotkey, or copy text first to test")});
                return;
            }
            const bool wantsTranslate = std::find(wf.steps.begin(), wf.steps.end(), "translate") != wf.steps.end();
            if (wantsTranslate) {
                tools3000::core::MainThreadDispatcher::instance().post([clipTrimmed, pt]() {
                    QuickTranslatePopupWindow::instance().translateTextAsync(clipTrimmed, false, pt);
                });
                return;
            }
            std::thread([wf, clipTrimmed]() {
                const auto res = tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, clipTrimmed);
                if (res.success && !res.output.empty()) {
                    writeUtf8ToClipboardPublic(res.output);
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        tools3000::core::UiI18n::trW(
                            L"已在设置页试运行并写入剪贴板（在外部输入框触发时将静默原位替换）",
                            L"Executed on clipboard text and copied (replaces in-place in target editors)")});
                }
            }).detach();
            return;
        }
        std::thread([wf, pt, savedExternalHwnd]() {
            if (savedExternalHwnd && IsWindow(savedExternalHwnd) && GetForegroundWindow() != savedExternalHwnd) {
                SetForegroundWindow(savedExternalHwnd);
                Sleep(50);
            }
            InPlaceTextReplacer::instance().runTransformAndReplaceAsync(
                [wf](const std::string& selectedUtf8) {
                    return tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, selectedUtf8);
                },
                pt,
                savedExternalHwnd,
                /*fallbackPopupOnReadOnly=*/true);
        }).detach();
        return;
    }

    const bool hasOcrStep = std::find(wf.steps.begin(), wf.steps.end(), "ocr") != wf.steps.end();
    std::string rawInput;
    if (wf.inputSource == "clipboard") {
        if (hasOcrStep && ctx.hasClipboardImage) {
            rawInput = kClipboardImageOcrSentinel;
        } else {
            rawInput = ctx.clipboardText;
        }
    } else if (wf.inputSource == "selected_files") {
        if (!ctx.selectedFiles.empty()) {
            rawInput = ctx.selectedFiles[0];
        } else if (hasOcrStep && ctx.hasClipboardImage) {
            rawInput = kClipboardImageOcrSentinel;
        } else {
            rawInput = ctx.clipboardText;
        }
    } else {
        rawInput = ctx.selectedText;
        if (rawInput.empty() && !ctx.selectedFiles.empty()) {
            rawInput = ctx.selectedFiles[0];
        }
        if (rawInput.empty() && hasOcrStep && ctx.hasClipboardImage) {
            rawInput = kClipboardImageOcrSentinel;
        }
        if (rawInput.empty()) {
            rawInput = ctx.clipboardText;
        }
    }

    if (trimWhitespaceSimple(rawInput).empty()) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::UiI18n::trW(
                L"当前未检测到选中文本或剪贴板内容，请先选中或复制后再运行",
                L"No selected text or clipboard content found to run this workflow")});
        return;
    }

    std::thread([wf, rawInput, ctx]() {
        const auto res = tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, rawInput);
        if (!res.success || trimWhitespaceSimple(res.output).empty()) {
            std::wstring msg;
            if (res.error == "ocr_requires_image") {
                msg = tools3000::core::UiI18n::trW(
                    L"离线 OCR 识字需要框选截屏、图片文件或剪贴板图片作为输入",
                    L"Offline OCR step requires region capture, an image file, or a clipboard image");
            } else if (res.error == "ocr_plugin_disabled") {
                msg = tools3000::core::UiI18n::trW(
                    L"请先在「功能模块」中开启「截图、贴图与录屏」以使用离线 OCR",
                    L"Enable Capture & OCR module first to use offline OCR");
            } else if (res.error == "no_urls_found") {
                msg = tools3000::core::UiI18n::trW(
                    L"未在输入文本中检测到可提取的网页链接",
                    L"No URLs detected in the input text");
            } else if (res.error == "invalid_base64") {
                msg = tools3000::core::UiI18n::trW(
                    L"输入内容不是有效的 Base64 编码",
                    L"Input is not valid Base64 data");
            } else {
                msg = tools3000::core::UiI18n::trW(
                    L"动作流执行未产生有效输出",
                    L"Action workflow produced no output");
            }
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
            return;
        }

        if (wf.outputAction == "send_to_todo") {
            tools3000::core::ActionAddTodoEvent ev;
            const bool truncated = res.output.size() > 120;
            ev.title = truncated ? truncateUtf8Safe(res.output, 120) : res.output;
            ev.note = truncated ? res.output : "";
            ev.sourceApp = ctx.foregroundProcess;
            if (!ctx.selectedFiles.empty()) {
                ev.attachedPath = ctx.selectedFiles[0];
                if (ev.title == ctx.selectedFiles[0]) {
                    std::error_code ec;
                    ev.title = tools3000::core::WinUtils::pathToUtf8(
                        std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(ctx.selectedFiles[0])).filename());
                }
            }
            tools3000::core::EventBus::instance().publish(ev);
            return;
        }

        if (wf.outputAction == "web_search") {
            const std::wstring url = tools3000::core::buildWebSearchUrl(
                tools3000::core::WinUtils::utf8ToWstring(res.output));
            if (!url.empty()) {
                ShellExecuteW(nullptr, L"open", url.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
            }
            return;
        }

        if (wf.outputAction == "popup_translate") {
            const POINT pt{ctx.cursorX, ctx.cursorY};
            tools3000::core::MainThreadDispatcher::instance().post([text = res.output, pt]() {
                QuickTranslatePopupWindow::instance().translateTextAsync(text, false, pt);
            });
            return;
        }

        if (wf.outputAction == "pin_clipboard") {
            writeUtf8ToClipboardPublic(res.output);
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::PasteAsPin);
            });
            return;
        }

        if (wf.outputAction == "toast") {
            std::string preview = truncateUtf8Safe(trimWhitespaceSimple(res.output), 160);
            if (res.output.size() > preview.size()) {
                preview += "...";
            }
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ShowToastEvent{tools3000::core::WinUtils::utf8ToWstring(preview)});
            return;
        }

        // copy_clipboard 默认输出
        writeUtf8ToClipboardPublic(res.output);
        const std::wstring msg = tools3000::core::UiI18n::trW(
            L"已执行动作流并复制到剪贴板",
            L"Action workflow completed and copied to clipboard");
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
    }).detach();
}

void NativeSuperPanelHost::executeActionId(
    const std::string& actionId,
    const tools3000::core::DetectedContextSnapshot& ctx) {
    using tools3000::core::BuiltinCommand;
    auto& bus = tools3000::core::BuiltinCommandBus::instance();

    if (actionId.rfind("preset.", 0) == 0 || actionId.rfind("workflow.", 0) == 0) {
        (void)tools3000::core::ActionPipelineEngine::instance().dispatchWorkflow(actionId, ctx);
        return;
    }

    if (actionId == "builtin.open_url") {
        const std::wstring url = tools3000::core::WinUtils::utf8ToWstring(ctx.selectedText);
        if (!url.empty()) {
            ShellExecuteW(nullptr, L"open", url.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        }
    } else if (actionId == "builtin.quick_translate") {
        QuickTranslatePopupWindow::instance().translateTextAsync(
            ctx.selectedText.empty() ? ctx.clipboardText : ctx.selectedText,
            ctx.selectedText.empty(),
            POINT{ctx.cursorX, ctx.cursorY});
    } else if (actionId == "builtin.web_search") {
        const std::wstring url = tools3000::core::buildWebSearchUrl(
            tools3000::core::WinUtils::utf8ToWstring(ctx.selectedText.empty() ? ctx.clipboardText : ctx.selectedText));
        if (!url.empty()) ShellExecuteW(nullptr, L"open", url.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
    } else if (actionId == "builtin.base64_encode") {
        writeUtf8ToClipboardPublic(tools3000::core::ActionPipelineEngine::base64Encode(ctx.selectedText));
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::UiI18n::trW(L"已 Base64 编码并复制", L"Base64 encoded and copied")});
    } else if (actionId == "builtin.url_encode") {
        writeUtf8ToClipboardPublic(tools3000::core::urlEncodeUtf8(ctx.selectedText));
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::UiI18n::trW(L"已 URL 编码并复制", L"URL encoded and copied")});
    } else if (actionId == "builtin.copy_file_paths" && !ctx.selectedFiles.empty()) {
        std::string joined;
        for (size_t i = 0; i < ctx.selectedFiles.size(); ++i) {
            if (i > 0) joined += "\r\n";
            joined += ctx.selectedFiles[i];
        }
        writeUtf8ToClipboardPublic(joined);
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::UiI18n::trW(L"已复制文件路径", L"File path copied")});
    } else if (actionId == "builtin.pin_image_file" && !ctx.selectedFiles.empty()) {
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ActionPinImageFileEvent{ctx.selectedFiles[0], false, false});
    } else if (actionId == "builtin.paste_as_pin") {
        bus.execute(BuiltinCommand::PasteAsPin);
    } else if (actionId == "builtin.screenshot") {
        bus.execute(BuiltinCommand::TakeScreenshot);
    } else if (actionId == "builtin.toggle_search") {
        bus.execute(BuiltinCommand::ToggleSearch);
    } else if (actionId == "builtin.window_quick_switch") {
        bus.execute(BuiltinCommand::WindowKitQuickSwitch);
    } else if (actionId == "builtin.open_todo") {
        bus.execute(BuiltinCommand::OpenTodo);
    } else if (actionId == "builtin.clipboard_history") {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/clipboard/enabled", true)) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"请先在「功能模块」中开启历史剪贴板",
                    L"Enable Clipboard History in Modules first")});
            return;
        }
        if (tools3000::core::MessageBridge::instance().hasHandler("clipboard.showWindow")) {
            (void)tools3000::core::MessageBridge::instance().invokeHandler("clipboard.showWindow", json::object());
        }
    } else if (actionId == "builtin.quicklook" && !ctx.selectedFiles.empty()) {
        if (tools3000::core::MessageBridge::instance().hasHandler("quicklook.previewFile")) {
            (void)tools3000::core::MessageBridge::instance().invokeHandler(
                "quicklook.previewFile", json{{"path", ctx.selectedFiles[0]}});
        }
    } else if (actionId == "builtin.file_locksmith" && !ctx.selectedFiles.empty()) {
        const std::wstring targetW = tools3000::core::WinUtils::utf8ToWstring(ctx.selectedFiles[0]);
        if (!tools3000::core::FileLocksmithEngine::launchUnlockWindowProcess(targetW)) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"启动文件占用解锁窗口失败",
                    L"Failed to launch File Locksmith window")});
        }
    } else if (actionId == "builtin.picasa_viewer" && !ctx.selectedFiles.empty()) {
        const std::wstring fileW = tools3000::core::WinUtils::utf8ToWstring(ctx.selectedFiles[0]);
        const auto viewerExe = tools3000::core::WinUtils::getExeDirectory() / L"Tools3000_Picasa_Viewer.exe";
        std::error_code ec;
        if (std::filesystem::is_regular_file(viewerExe, ec) && !ec) {
            const std::wstring arg = L"\"" + fileW + L"\"";
            ShellExecuteW(nullptr, L"open", viewerExe.c_str(), arg.c_str(), viewerExe.parent_path().c_str(), SW_SHOWNORMAL);
        } else {
            tools3000::core::WinUtils::openFile(fileW);
        }
    }
}

}  // namespace tools3000::ui
