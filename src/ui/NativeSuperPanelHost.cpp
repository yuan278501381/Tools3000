// ─────────────────────────────────────────────────────────────────────────────
// NativeSuperPanelHost.cpp — 类 uTools 上下文感知原生超级面板宿主实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/NativeSuperPanelHost.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickRegionMarqueeOverlay.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "clipboard/ClipboardManager.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <shellapi.h>
#include <shlobj.h>
#include <algorithm>
#include <cctype>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <thread>
#include <unordered_set>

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
    // 严禁对跨线程/外部目标窗直接调用无超时 GetWindowTextW（同进程跨线程假死窗会同步发 WM_GETTEXT 永久卡死），
    // 统一使用 SendMessageTimeoutW + SMTO_ABORTIFHUNG 80ms 有界探测
    DWORD_PTR copied = 0;
    const LRESULT ok = SendMessageTimeoutW(
        hwnd,
        WM_GETTEXT,
        static_cast<WPARAM>(std::size(buf)),
        reinterpret_cast<LPARAM>(buf),
        SMTO_ABORTIFHUNG | SMTO_BLOCK,
        80,
        &copied);
    if (ok == 0 || copied == 0) return {};
    const size_t len = (std::min)(static_cast<size_t>(copied), std::size(buf) - 1);
    return tools3000::core::WinUtils::wstringToUtf8(std::wstring(buf, len));
}

bool writeUtf8ToClipboardPublic(const std::string& utf8) noexcept {
    if (utf8.empty()) {
        return false;
    }
    const bool ok = tools3000::core::WinUtils::copyToClipboard(utf8);
    if (!ok) {
        LOG_WARN("NativeSuperPanelHost: failed to write workflow output to clipboard after retries (bytes={})",
                 utf8.size());
    }
    return ok;
}

std::string readCurrentClipboardTextUtf8() noexcept {
    return tools3000::core::WinUtils::getClipboardText();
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
           low == "tools3000_windowkit.exe";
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
    constexpr int kDibClipboardOpenRetries = 12;
    constexpr DWORD kDibClipboardRetryDelayMs = 10;
    bool opened = false;
    for (int attempt = 0; attempt < kDibClipboardOpenRetries; ++attempt) {
        if (OpenClipboard(nullptr)) {
            opened = true;
            break;
        }
        Sleep(kDibClipboardRetryDelayMs);
    }
    if (!opened) return false;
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

tools3000::core::TextTransformResult runVlmOnImagePathViaBridge(const std::string& imagePathUtf8) {
    if (!tools3000::core::MessageBridge::instance().hasHandler("ocr.recognizeVlm")) {
        return {false, {}, "ocr_plugin_disabled", {}};
    }
    const auto resp = tools3000::core::MessageBridge::instance().invokeHandler(
        "ocr.recognizeVlm",
        nlohmann::json{{"imagePath", imagePathUtf8}, {"mode", "general"}});
    const bool ok = resp.is_object() && resp.value("success", false);
    const std::string text = resp.is_object() ? resp.value("text", std::string{}) : std::string{};
    if (!ok || trimWhitespaceSimple(text).empty()) {
        const std::string errCode = resp.is_object() ? resp.value("errorCode", std::string{"vlm_model_required"}) : std::string{"vlm_model_required"};
        return {false, {}, errCode.empty() ? "vlm_model_required" : errCode, {}};
    }
    return {true, text, {}, resp.value("provider", std::string{"vlm"})};
}

tools3000::core::TextTransformResult runQrDecodeOnImagePathViaBridge(const std::string& imagePathUtf8) {
    if (!tools3000::core::MessageBridge::instance().hasHandler("capture.decodeQrImageFile")) {
        return {false, {}, "ocr_plugin_disabled", {}};
    }
    const auto resp = tools3000::core::MessageBridge::instance().invokeHandler(
        "capture.decodeQrImageFile",
        nlohmann::json{{"path", imagePathUtf8}});
    const bool ok = resp.is_object() && resp.value("success", false);
    const std::string text = resp.is_object() ? resp.value("text", std::string{}) : std::string{};
    if (!ok || trimWhitespaceSimple(text).empty()) {
        return {false, {}, "qr_not_found", {}};
    }
    return {true, text, {}, "qr"};
}

std::string saveWorkflowTextOutputToFile(const std::string& utf8Text) {
    std::filesystem::path baseDir;
    const std::string cfgDir = tools3000::core::ConfigManager::instance().get<std::string>(
        "/capture/saveDirectory",
        tools3000::core::ConfigManager::instance().get<std::string>("/capture/savePath", ""));
    if (!cfgDir.empty()) {
        std::error_code ec;
        const auto p = tools3000::core::WinUtils::utf8ToPath(cfgDir);
        if (std::filesystem::is_directory(p, ec) && !ec) {
            baseDir = p;
        }
    }
    if (baseDir.empty()) {
        PWSTR docsPath = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_Documents, 0, nullptr, &docsPath)) && docsPath) {
            baseDir = std::filesystem::path(docsPath) / L"Tools3000";
            CoTaskMemFree(docsPath);
        } else {
            baseDir = tools3000::core::WinUtils::getAppDataDirectory() / L"Exports";
        }
    }
    std::error_code ec;
    std::filesystem::create_directories(baseDir, ec);

    SYSTEMTIME st{};
    GetLocalTime(&st);
    wchar_t nameBuf[96]{};
    swprintf_s(nameBuf, L"Tools3000_Workflow_%04u%02u%02u_%02u%02u%02u_%03u.txt",
               st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds);
    const std::filesystem::path fullPath = baseDir / nameBuf;
    if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(fullPath.wstring(), utf8Text)) {
        return {};
    }
    return tools3000::core::WinUtils::pathToUtf8(fullPath);
}

std::string joinLinesUtf8(const std::vector<std::string>& items) {
    std::string out;
    for (size_t i = 0; i < items.size(); ++i) {
        if (i > 0) out.push_back('\n');
        out += items[i];
    }
    return out;
}

std::string firstNonEmptyLine(std::string_view text) {
    size_t pos = 0;
    while (pos < text.size()) {
        size_t end = text.find('\n', pos);
        if (end == std::string_view::npos) end = text.size();
        std::string line = trimWhitespaceSimple(text.substr(pos, end - pos));
        if (!line.empty()) return line;
        pos = (end < text.size()) ? (end + 1) : text.size();
    }
    return {};
}

/// 有界等待外部目标窗口恢复为系统前景焦点，消除超级面板收起与原位替换之间的竞态
bool waitForForegroundWindowReady(HWND target, DWORD maxWaitMs = 220, DWORD stepMs = 15) noexcept {
    if (!target || !IsWindow(target)) {
        return false;
    }
    if (GetForegroundWindow() == target) {
        return true;
    }
    SetForegroundWindow(target);
    const ULONGLONG deadline = GetTickCount64() + static_cast<ULONGLONG>(maxWaitMs);
    while (true) {
        if (!IsWindow(target)) {
            return false;
        }
        if (GetForegroundWindow() == target) {
            return true;
        }
        const ULONGLONG now = GetTickCount64();
        if (now >= deadline) {
            break;
        }
        const DWORD remaining = static_cast<DWORD>(deadline - now);
        Sleep(remaining < stepMs ? remaining : stepMs);
    }
    return IsWindow(target) && GetForegroundWindow() == target;
}

nlohmann::json buildRegionWorkflowPayload(
    const tools3000::core::WorkflowDefinition& wf,
    const RECT* rect = nullptr,
    const std::string& tempBmpPath = {},
    bool interactive = false) {
    nlohmann::json payload{
        {"workflowId", wf.id},
        {"steps", wf.steps},
        {"outputAction", wf.outputAction},
        {"targetLang", wf.targetLang},
        {"stepPattern", wf.stepPattern},
        {"stepReplacement", wf.stepReplacement},
        {"luaScript", wf.luaScript},
        {"externalScript", tools3000::core::externalScriptSpecToJson(wf.externalScript)},
        {"externalInterpreterPath", wf.externalInterpreterPath},
        {"category", wf.category},
        {"interactive", interactive},
    };
    if (rect) {
        payload["x"] = static_cast<int>(rect->left);
        payload["y"] = static_cast<int>(rect->top);
        payload["width"] = static_cast<int>(rect->right - rect->left);
        payload["height"] = static_cast<int>(rect->bottom - rect->top);
    }
    if (!tempBmpPath.empty()) {
        payload["tempImagePath"] = tempBmpPath;
    }
    return payload;
}

std::string extractProcessBaseNameSimple(std::string_view raw) {
    std::string s = trimWhitespaceSimple(raw);
    if (s.size() >= 2 && s.front() == '"' && s.back() == '"') {
        s = s.substr(1, s.size() - 2);
    }
    const size_t slash = s.find_last_of("\\/");
    if (slash != std::string::npos) {
        s = s.substr(slash + 1);
    }
    return s;
}

}  // namespace

/// 将前景进程名格式化为人类友好的应用显示名（如 "code.exe" -> "VS Code", "my_tool.exe" -> "My Tool"）
std::string formatFriendlyAppLabel(std::string_view processName) {
    std::string base = extractProcessBaseNameSimple(processName);
    if (base.empty()) {
        return {};
    }
    std::string lower = toLowerAsciiSimple(base);
    if (lower.size() > 4 && lower.compare(lower.size() - 4, 4, ".exe") == 0) {
        base.resize(base.size() - 4);
        lower.resize(lower.size() - 4);
    }
    if (lower.empty()) {
        return {};
    }

    // 常见桌面应用品牌友好显示名映射
    if (lower == "code" || lower == "code - insiders") return "VS Code";
    if (lower == "chrome") return "Chrome";
    if (lower == "msedge") return "Edge";
    if (lower == "firefox") return "Firefox";
    if (lower == "explorer") return "Explorer";
    if (lower == "wechat" || lower == "weixin") return "WeChat";
    if (lower == "qq") return "QQ";
    if (lower == "windowsterminal" || lower == "wt") return "Windows Terminal";
    if (lower == "powershell" || lower == "pwsh") return "PowerShell";
    if (lower == "cmd") return "Command Prompt";
    if (lower == "notepad") return "Notepad";
    if (lower == "notepad++") return "Notepad++";
    if (lower == "obsidian") return "Obsidian";
    if (lower == "figma") return "Figma";
    if (lower == "photoshop") return "Photoshop";
    if (lower == "blender") return "Blender";
    if (lower == "cursor") return "Cursor";
    if (lower == "windsurf") return "Windsurf";
    if (lower == "idea64") return "IntelliJ IDEA";
    if (lower == "pycharm64") return "PyCharm";
    if (lower == "clion64") return "CLion";
    if (lower == "devenv") return "Visual Studio";
    if (lower == "winword") return "Word";
    if (lower == "excel") return "Excel";
    if (lower == "powerpnt") return "PowerPoint";
    if (lower == "wps") return "WPS Office";
    if (lower == "dingtalk") return "DingTalk";
    if (lower == "feishu" || lower == "lark") return "Feishu";
    if (lower == "slack") return "Slack";
    if (lower == "discord") return "Discord";
    if (lower == "notion") return "Notion";
    if (lower == "telegram") return "Telegram";
    if (lower == "spotify") return "Spotify";

    // 未知进程：按 _ / - / 空白分词并首字母大写
    std::string pretty;
    pretty.reserve(base.size());
    bool capNext = true;
    for (unsigned char ch : base) {
        if (ch == '_' || ch == '-' || std::isspace(ch)) {
            if (!pretty.empty() && pretty.back() != ' ') {
                pretty.push_back(' ');
            }
            capNext = true;
            continue;
        }
        if (capNext) {
            pretty.push_back(static_cast<char>(std::toupper(ch)));
            capNext = false;
        } else {
            pretty.push_back(static_cast<char>(ch));
        }
    }
    return trimWhitespaceSimple(pretty);
}

/// 为发送给 GPUI 超级面板的上下文载荷注入当前应用专属动作标注 (appSpecific) 并稳定置顶排序 (#299)
nlohmann::json enrichSuperPanelPayloadForForegroundApp(
    nlohmann::json payload,
    std::string_view foregroundProcess,
    const std::vector<tools3000::core::WorkflowDefinition>& workflows) {
    if (!payload.is_object()) {
        payload = nlohmann::json::object();
    }

    std::string fgBase = extractProcessBaseNameSimple(foregroundProcess);
    if (fgBase.empty() && payload.contains("foregroundProcess") && payload["foregroundProcess"].is_string()) {
        fgBase = extractProcessBaseNameSimple(payload["foregroundProcess"].get<std::string>());
    }
    const std::string fgLower = toLowerAsciiSimple(fgBase);
    payload["foregroundProcess"] = fgLower;
    payload["foregroundAppLabel"] = formatFriendlyAppLabel(fgBase);

    std::unordered_set<std::string> appSpecificIds;
    if (!fgLower.empty()) {
        for (const auto& wf : workflows) {
            if (!wf.enabled || wf.appWhitelist.empty()) continue;
            if (tools3000::core::ActionPipelineEngine::isAppAllowedForWorkflow(wf, fgLower)) {
                appSpecificIds.insert(wf.id);
            }
        }
    }

    size_t appSpecificCount = 0;
    if (payload.contains("actions") && payload["actions"].is_array()) {
        nlohmann::json prioritized = nlohmann::json::array();
        nlohmann::json remaining = nlohmann::json::array();
        for (auto& item : payload["actions"]) {
            if (!item.is_object()) {
                remaining.push_back(std::move(item));
                continue;
            }
            const std::string id = item.value("id", std::string{});
            const bool isAppSpecific = !id.empty() && appSpecificIds.contains(id);
            item["appSpecific"] = isAppSpecific;
            if (isAppSpecific) {
                ++appSpecificCount;
                prioritized.push_back(std::move(item));
            } else {
                remaining.push_back(std::move(item));
            }
        }
        for (auto& item : remaining) {
            prioritized.push_back(std::move(item));
        }
        payload["actions"] = std::move(prioritized);
    }
    payload["appSpecificActionCount"] = appSpecificCount;
    return payload;
}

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

    auto makeImageBridgeStep = [](auto bridgeFn) {
        return [bridgeFn](const std::string& input, const tools3000::core::WorkflowDefinition&) -> tools3000::core::TextTransformResult {
            const std::string firstLine = firstNonEmptyLine(input);
            if (firstLine == kClipboardImageOcrSentinel) {
                std::filesystem::path tmpBmp;
                if (!saveClipboardDibToTempBmp(tmpBmp)) {
                    return {false, {}, "ocr_requires_image", {}};
                }
                const auto res = bridgeFn(tools3000::core::WinUtils::pathToUtf8(tmpBmp));
                std::error_code ec;
                std::filesystem::remove(tmpBmp, ec);
                return res;
            }
            if (!firstLine.empty() && isImageFilePath(firstLine)) {
                std::error_code ec;
                if (std::filesystem::is_regular_file(tools3000::core::WinUtils::utf8ToWstring(firstLine), ec) && !ec) {
                    return bridgeFn(firstLine);
                }
            }
            return {false, {}, "ocr_requires_image", {}};
        };
    };

    // 依赖倒置注册离线 OCR / 多模态 VLM / 二维码识别步骤（零反向依赖 capture/ocr 模块）
    engine.registerTextStep("ocr", makeImageBridgeStep(runOcrOnImagePathViaBridge));
    engine.registerTextStep("ocr_extract", makeImageBridgeStep(runOcrOnImagePathViaBridge));
    engine.registerTextStep("ocr_vlm", makeImageBridgeStep(runVlmOnImagePathViaBridge));
    engine.registerTextStep("qr_decode", makeImageBridgeStep(runQrDecodeOnImagePathViaBridge));

    engine.setWorkflowDispatchSink(
        [this](const tools3000::core::WorkflowDefinition& wf,
               const tools3000::core::DetectedContextSnapshot& ctx) -> bool {
            executeWorkflowWithContext(wf, ctx);
            return true;
        });
    engine.setWorkflowsChangedCallback([this]() {
        refreshRegionDragTriggers();
    });

    RegionDragTriggerController::instance().initialize(
        [this](const std::string& wfId, const RECT& regionRect, const std::string& tempBmpPath) {
            handleRegionDragCommit(wfId, regionRect, tempBmpPath);
        });
}

void NativeSuperPanelHost::refreshRegionDragTriggers() {
    RegionDragTriggerController::instance().reloadFromEngine();
}

void NativeSuperPanelHost::handleRegionDragCommit(
    const std::string& workflowId,
    const RECT& regionRect,
    const std::string& tempBmpPath) {
    std::thread([workflowId, regionRect, tempBmpPath]() {
        auto cleanupTemp = [&]() {
            if (!tempBmpPath.empty()) {
                std::error_code ec;
                std::filesystem::remove(tools3000::core::WinUtils::utf8ToPath(tempBmpPath), ec);
            }
        };

        tools3000::core::WorkflowDefinition wf;
        if (!tools3000::core::ActionPipelineEngine::instance().findWorkflowById(workflowId, wf) || !wf.enabled) {
            cleanupTemp();
            return;
        }
        auto& bridge = tools3000::core::MessageBridge::instance();
        if (!bridge.hasHandler("capture.runRegionWorkflow")) {
            cleanupTemp();
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"请先在「功能模块」中开启「截图、贴图与录屏」后再执行框选动作流",
                    L"Enable Capture & OCR module first to run region capture workflows")});
            return;
        }

        const auto payload = buildRegionWorkflowPayload(wf, &regionRect, tempBmpPath, false);
        const auto resp = bridge.invokeHandler("capture.runRegionWorkflow", payload);
        if (resp.is_object() && resp.value("success", false)) {
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_wf");
        }
    }).detach();
}

void NativeSuperPanelHost::ensureSubscriptions() {
    if (m_subscribed.exchange(true, std::memory_order_acq_rel)) {
        return;
    }

    NativeUiHostClient::gpuiInstance().registerTargetEventListener(
        "superpanel",
        [this](const std::string& method, const json& payload) {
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

    // 升级版编辑器内联试跑 IPC：支持已保存 id 与未保存草稿字段，返回 stderr/exitCode/elapsedMs/failedStep 详细诊断
    tools3000::core::MessageBridge::instance().registerAsyncHostHandler(
        "workflow.dryRun",
        [](const nlohmann::json& params) -> nlohmann::json {
            return tools3000::core::ActionPipelineEngine::instance().dryRunFromJson(params);
        });

    // 超级面板内置项显隐持久化 IPC：接收 { hiddenBuiltinIds: [...] } 并持久化至 /superPanel/hiddenBuiltinIds
    tools3000::core::MessageBridge::instance().registerHostHandler(
        "workflow.setSuperPanelBuiltins",
        [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("hiddenBuiltinIds") || !params["hiddenBuiltinIds"].is_array()) {
                return {{"success", false}, {"error", "invalid_hidden_builtin_ids"}};
            }
            std::vector<std::string> hiddenIds;
            hiddenIds.reserve(params["hiddenBuiltinIds"].size());
            for (const auto& item : params["hiddenBuiltinIds"]) {
                if (item.is_string()) {
                    hiddenIds.push_back(item.get<std::string>());
                }
            }
            auto& engine = tools3000::core::ActionPipelineEngine::instance();
            const bool ok = engine.setSuperPanelHiddenBuiltinIds(hiddenIds);
            const bool isZh = tools3000::core::isUiLanguageChinese();
            return {
                {"success", ok},
                {"hiddenBuiltinIds", engine.getSuperPanelHiddenBuiltinIds()},
                {"superPanelBuiltins", engine.buildSuperPanelBuiltinsJson(isZh)},
            };
        });

    // 供 capture/RegionWorkflowBridge 零反向依赖回调原生划词翻译浮窗
    tools3000::core::MessageBridge::instance().registerHostHandler(
        "superpanel.showQuickTranslate",
        [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) return {{"success", false}};
            const std::string text = params.value("text", std::string{});
            if (trimWhitespaceSimple(text).empty()) return {{"success", false}};
            POINT pt{};
            if (params.contains("x") && params.contains("y")) {
                pt.x = params.value("x", 0);
                pt.y = params.value("y", 0);
            } else {
                GetCursorPos(&pt);
            }
            const std::string targetLang = params.value("targetLang", std::string{});
            const std::string langOverride = (targetLang == "auto") ? std::string{} : targetLang;
            tools3000::core::MainThreadDispatcher::instance().post([text, pt, langOverride]() {
                QuickTranslatePopupWindow::instance().translateTextAsync(text, false, pt, false, langOverride);
            });
            return {{"success", true}};
        });

    // 监听 /workflows/* 配置变更（含 workflow.save / workflow.delete / 外部热加载），自动热刷新直框触发器
    m_configChangeId = tools3000::core::ConfigManager::instance().onChange([this](const std::string& key) {
        if (key == "*" || key.empty() || key.rfind("/workflows", 0) == 0) {
            refreshRegionDragTriggers();
        }
    });

    // 系统深浅色与外观变更由主进程统一的完整 appearance:changed 广播同步至 GPUI 全窗，
    // 不在此处向 superpanel 单独推送缺少解析语种字段的残缺 setAppearance。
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

            auto& client = NativeUiHostClient::gpuiInstance();
            if (!client.ensureConnected(4000)) {
                LOG_WARN("NativeSuperPanelHost: native GPUI host unavailable");
                return;
            }

            auto& cfg = tools3000::core::ConfigManager::instance();
            const std::string lang = cfg.get<std::string>("/general/language", "auto");
            const bool isZh = tools3000::core::isUiLanguageChinese();
            auto& pipeline = tools3000::core::ActionPipelineEngine::instance();
            auto payload = enrichSuperPanelPayloadForForegroundApp(
                pipeline.buildSuperPanelPayload(snap, isZh),
                snap.foregroundProcess,
                pipeline.listAllWorkflows());
            payload["dark"] = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
            payload["accentColor"] = cfg.get<std::string>("/general/accentColor", "blue");
            payload["languageTag"] = lang;
            payload["fontFamily"] = cfg.get<std::string>("/general/fontFamily", "auto");
            payload["anchorX"] = static_cast<int>(cursorPt.x);
            payload["anchorY"] = static_cast<int>(cursorPt.y);

            if (client.sendCommand("superpanel", "show", payload)) {
                m_visible.store(true, std::memory_order_release);
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_wf");
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_superpanel");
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
    if (NativeUiHostClient::gpuiInstance().isConnected()) {
        (void)NativeUiHostClient::gpuiInstance().sendCommand("superpanel", "hide", json::object());
    }
}

void NativeSuperPanelHost::destroy() {
    m_visible.store(false, std::memory_order_release);
    m_hwnd.store(nullptr, std::memory_order_release);
    tools3000::core::ActionPipelineEngine::instance().setWorkflowsChangedCallback(nullptr);
    RegionDragTriggerController::instance().shutdown();
    if (m_subscribed.exchange(false, std::memory_order_acq_rel)) {
        NativeUiHostClient::gpuiInstance().unregisterTargetEventListener("superpanel");
        tools3000::core::MessageBridge::instance().unregisterHandler("superpanel.showQuickTranslate");
        tools3000::core::MessageBridge::instance().unregisterHandler("workflow.dryRun");
        tools3000::core::MessageBridge::instance().unregisterHandler("workflow.setSuperPanelBuiltins");
        if (m_configChangeId != 0) {
            tools3000::core::ConfigManager::instance().removeOnChange(m_configChangeId);
            m_configChangeId = 0;
        }
        if (m_themeSubId != 0) {
            tools3000::core::EventBus::instance().unsubscribe(m_themeSubId);
            m_themeSubId = 0;
        }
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
        auto& bridge = tools3000::core::MessageBridge::instance();
        if (bridge.hasHandler("capture.runRegionWorkflow")) {
            const bool isLegacySimpleOcrPreset =
                (wf.id == "preset.capture_ocr_copy") &&
                wf.steps.size() == 1 && (wf.steps[0] == "ocr" || wf.steps[0] == "ocr_extract") &&
                wf.outputAction == "copy_clipboard";
            if (isLegacySimpleOcrPreset && bridge.hasHandler("capture.triggerOcr")) {
                (void)bridge.invokeHandler("capture.triggerOcr", json{{"presentation", "silent_copy"}});
                return;
            }
            const auto payload = buildRegionWorkflowPayload(wf, nullptr, {}, true);
            (void)bridge.invokeHandler("capture.runRegionWorkflow", payload);
            return;
        }
        const bool wantsTranslate =
            std::find(wf.steps.begin(), wf.steps.end(), "translate") != wf.steps.end() ||
            std::find(wf.steps.begin(), wf.steps.end(), "image_translate") != wf.steps.end();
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
                    if (writeUtf8ToClipboardPublic(res.output)) {
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::UiI18n::trW(
                                L"已在设置页试运行并写入剪贴板（在外部输入框触发时将静默原位替换）",
                                L"Executed on clipboard text and copied (replaces in-place in target editors)")});
                    } else {
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::UiI18n::trW(
                                L"剪贴板被占用，复制失败，请重试",
                                L"Clipboard is busy; copy failed, please retry")});
                    }
                } else {
                    const std::wstring errMsg = InPlaceTextReplacer::formatTransformFailureToastW(
                        res, /*isPureTranslate=*/false, tools3000::core::isUiLanguageChinese());
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{errMsg});
                }
            }).detach();
            return;
        }
        std::thread([wf, pt, savedExternalHwnd]() {
            if (savedExternalHwnd && IsWindow(savedExternalHwnd) && GetForegroundWindow() != savedExternalHwnd) {
                (void)waitForForegroundWindowReady(savedExternalHwnd);
            }
            if (QuickTranslateZhConvertHelper::dispatchPresetIfMatched(wf.id, pt, savedExternalHwnd)) {
                return;
            }
            const bool isPureTranslate =
                wf.id == "preset.translate_replace" ||
                wf.id == "preset.translate_inplace" ||
                (wf.steps.size() == 1 && wf.steps[0] == "translate");
            InPlaceTextReplacer::instance().runTransformAndReplaceAsync(
                [wf](const std::string& selectedUtf8) {
                    return tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, selectedUtf8);
                },
                pt,
                savedExternalHwnd,
                /*fallbackPopupOnReadOnly=*/true,
                isPureTranslate);
        }).detach();
        return;
    }

    const bool hasImageVisionStep = std::any_of(wf.steps.begin(), wf.steps.end(), [](const std::string& s) {
        return s == "ocr" || s == "ocr_extract" || s == "ocr_vlm" || s == "qr_decode";
    });
    std::string rawInput;
    if (wf.inputSource == "clipboard") {
        if (hasImageVisionStep && ctx.hasClipboardImage) {
            rawInput = kClipboardImageOcrSentinel;
        } else {
            rawInput = ctx.clipboardText;
        }
    } else if (wf.inputSource == "selected_files") {
        if (!ctx.selectedFiles.empty()) {
            rawInput = joinLinesUtf8(ctx.selectedFiles);
        } else if (hasImageVisionStep && ctx.hasClipboardImage) {
            rawInput = kClipboardImageOcrSentinel;
        } else {
            rawInput = ctx.clipboardText;
        }
    } else {
        rawInput = ctx.selectedText;
        if (rawInput.empty() && !ctx.selectedFiles.empty()) {
            rawInput = joinLinesUtf8(ctx.selectedFiles);
        }
        if (rawInput.empty() && hasImageVisionStep && ctx.hasClipboardImage) {
            rawInput = kClipboardImageOcrSentinel;
        }
        if (rawInput.empty()) {
            rawInput = ctx.clipboardText;
        }
    }

    if (trimWhitespaceSimple(rawInput).empty()) {
        if (wf.outputAction != "silent") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"当前未检测到选中文本或剪贴板内容，请先选中或复制后再运行",
                    L"No selected text or clipboard content found to run this workflow")});
        }
        return;
    }

    std::thread([wf, rawInput, ctx]() {
        const auto res = tools3000::core::ActionPipelineEngine::instance().runTextSteps(wf, rawInput);
        if (!res.success || trimWhitespaceSimple(res.output).empty()) {
            if (wf.outputAction == "silent") {
                return;
            }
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
            } else if (res.error == "invalid_json") {
                msg = tools3000::core::UiI18n::trW(
                    L"输入内容不是合法的 JSON 格式",
                    L"Input content is not valid JSON");
            } else if (res.error == "invalid_timestamp") {
                msg = tools3000::core::UiI18n::trW(
                    L"无法识别为有效的 Unix 时间戳或日期时间",
                    L"Input is not a valid Unix timestamp or date-time string");
            } else if (res.error == "regex_pattern_empty" || res.error.rfind("regex_error", 0) == 0) {
                msg = tools3000::core::UiI18n::trW(
                    L"正则表达式模式为空或语法无效",
                    L"Regular expression pattern is empty or invalid");
            } else if (res.error == "no_file_paths" || res.error == "file_not_found_or_unreadable") {
                msg = tools3000::core::UiI18n::trW(
                    L"未找到可读取的目标文件，请先选中有效文件",
                    L"Target file not found or unreadable; select a valid file first");
            } else if (res.error == "file_too_large") {
                msg = tools3000::core::UiI18n::trW(
                    L"目标文件超过 256 MB 哈希计算上限",
                    L"Target file exceeds the 256 MB hashing safety limit");
            } else if (res.error == "qr_not_found") {
                msg = tools3000::core::UiI18n::trW(
                    L"未在图像中检测到二维码或条码",
                    L"No QR code or barcode detected in the image");
            } else if (res.error == "vlm_model_required" || res.error == "missing_api_key") {
                msg = tools3000::core::UiI18n::trW(
                    L"请先在翻译或 OCR 设置中配置多模态视觉模型后再使用 AI 识图",
                    L"Configure a vision-capable multimodal model first to use AI VLM OCR");
            } else if (!res.error.empty() || !res.stderrOutput.empty() || res.exitCode != 0) {
                msg = InPlaceTextReplacer::formatTransformFailureToastW(
                    res, /*isPureTranslate=*/false, tools3000::core::isUiLanguageChinese());
            } else {
                msg = tools3000::core::UiI18n::trW(
                    L"动作流执行未产生有效输出",
                    L"Action workflow produced no output");
            }
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
            return;
        }

        if (wf.outputAction == "silent") {
            return;
        }

        if (wf.outputAction == "open_translator") {
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionOpenTranslatorEvent{res.output, true});
            return;
        }

        if (wf.outputAction == "save_file") {
            const std::string savedPath = saveWorkflowTextOutputToFile(res.output);
            if (savedPath.empty()) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::UiI18n::trW(
                        L"动作流输出文本保存失败",
                        L"Failed to save workflow output to file")});
                return;
            }
            const std::wstring fileNameW = tools3000::core::WinUtils::utf8ToPath(savedPath).filename().wstring();
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trFmtW(
                    L"已保存动作流结果至 {0}",
                    L"Saved workflow output to {0}",
                    {fileNameW})});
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
                (void)tools3000::core::WinUtils::openUrl(url);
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
            if (!writeUtf8ToClipboardPublic(res.output)) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::UiI18n::trW(
                        L"剪贴板被占用，复制失败，请重试",
                        L"Clipboard is busy; copy failed, please retry")});
                return;
            }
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
        if (!writeUtf8ToClipboardPublic(res.output)) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::UiI18n::trW(
                    L"剪贴板被占用，复制失败，请重试",
                    L"Clipboard is busy; copy failed, please retry")});
            return;
        }
        const std::wstring msg = tools3000::core::UiI18n::trW(
            L"已执行动作流并复制到剪贴板",
            L"Action workflow completed and copied to clipboard");
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
    }).detach();
}

void NativeSuperPanelHost::executeActionId(
    const std::string& rawActionId,
    const tools3000::core::DetectedContextSnapshot& ctx) {
    using tools3000::core::BuiltinCommand;
    auto& bus = tools3000::core::BuiltinCommandBus::instance();
    const std::string actionId = tools3000::core::ActionPipelineEngine::resolveSuperPanelBuiltinActionId(rawActionId);

    if (actionId.rfind("preset.", 0) == 0 || actionId.rfind("workflow.", 0) == 0) {
        (void)tools3000::core::ActionPipelineEngine::instance().dispatchWorkflow(actionId, ctx);
        return;
    }

    if (actionId == "builtin.open_url") {
        const std::wstring url = tools3000::core::WinUtils::utf8ToWstring(ctx.selectedText);
        if (!url.empty()) {
            (void)tools3000::core::WinUtils::openUrl(url);
        }
    } else if (actionId == "builtin.quick_translate") {
        QuickTranslatePopupWindow::instance().translateTextAsync(
            ctx.selectedText.empty() ? ctx.clipboardText : ctx.selectedText,
            ctx.selectedText.empty(),
            POINT{ctx.cursorX, ctx.cursorY});
    } else if (actionId == "builtin.web_search") {
        const std::wstring url = tools3000::core::buildWebSearchUrl(
            tools3000::core::WinUtils::utf8ToWstring(ctx.selectedText.empty() ? ctx.clipboardText : ctx.selectedText));
        if (!url.empty()) (void)tools3000::core::WinUtils::openUrl(url);
    } else if (actionId == "builtin.base64_encode") {
        const bool copied = writeUtf8ToClipboardPublic(tools3000::core::ActionPipelineEngine::base64Encode(ctx.selectedText));
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            copied
                ? tools3000::core::UiI18n::trW(L"已 Base64 编码并复制", L"Base64 encoded and copied")
                : tools3000::core::UiI18n::trW(L"剪贴板被占用，复制失败，请重试", L"Clipboard is busy; copy failed, please retry")});
    } else if (actionId == "builtin.url_encode") {
        const bool copied = writeUtf8ToClipboardPublic(tools3000::core::urlEncodeUtf8(ctx.selectedText));
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            copied
                ? tools3000::core::UiI18n::trW(L"已 URL 编码并复制", L"URL encoded and copied")
                : tools3000::core::UiI18n::trW(L"剪贴板被占用，复制失败，请重试", L"Clipboard is busy; copy failed, please retry")});
    } else if (actionId == "builtin.copy_file_paths" && !ctx.selectedFiles.empty()) {
        std::string joined;
        for (size_t i = 0; i < ctx.selectedFiles.size(); ++i) {
            if (i > 0) joined += "\r\n";
            joined += ctx.selectedFiles[i];
        }
        const bool copied = writeUtf8ToClipboardPublic(joined);
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            copied
                ? tools3000::core::UiI18n::trW(L"已复制文件路径", L"File path copied")
                : tools3000::core::UiI18n::trW(L"剪贴板被占用，复制失败，请重试", L"Clipboard is busy; copy failed, please retry")});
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
            if (tools3000::core::WinUtils::openProgram(
                    viewerExe.wstring(), arg, viewerExe.parent_path().wstring())) {
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_pv");
            }
        } else {
            tools3000::core::WinUtils::openFile(fileW);
        }
    }
}

}  // namespace tools3000::ui
