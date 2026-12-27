// ─────────────────────────────────────────────────────────────────────────────
// HostIpcQuickLookSearchRoutes.cpp — 搜索、待办与 QuickLook 快速预览宿主 IPC 路由
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostIpcRouter.h"

#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickLookWindow.h"
#include "ui/TodoReminderService.h"

#include <algorithm>
#include <filesystem>

namespace tools3000::host {

void HostIpcQuickLookSearchRoutes::registerSearchRoutes(std::function<void()> toggleSearchSafe) {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerHostHandler(
        "search.toggle", [toggleSearchSafe = std::move(toggleSearchSafe)](const nlohmann::json&) -> nlohmann::json {
            if (!HostRuntimeState::instance().searchFeatureEnabled.load(std::memory_order_acquire)) {
                return {{"success", false}, {"disabled", true}};
            }
            toggleSearchSafe();
            return {{"success", true}};
        });

    mb.registerHostHandler(
        "search.quickLook",
        [](const nlohmann::json& params) -> nlohmann::json {
            // 搜索窗口内主动按预览快捷键 / 点击预览按钮不与第三方资源管理器 QuickLook 冲突，
            // 绝不被资源管理器全局空格钩子开关 (quickLookEnabled) 连坐拦截，开箱即用。
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) {
                return {{"success", false}, {"error", "missing path"}};
            }
            const bool toggle = jsonBoolOr(params, "toggle", true);
            const std::wstring wpath = tools3000::ui::normalizePreviewFilePath(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            tools3000::core::MainThreadDispatcher::instance().post([wpath, toggle]() {
                auto& ql = tools3000::ui::QuickLookWindow::instance();
                const bool sameFile = _wcsicmp(ql.currentFilePath().c_str(), wpath.c_str()) == 0;
                if (!toggle) {
                    if (ql.isVisible()) {
                        if (!sameFile) {
                            ql.previewFile(wpath);
                        }
                    } else {
                        ql.show(wpath);
                    }
                    return;
                }
                if (ql.isVisible() && sameFile) {
                    ql.hide();
                } else {
                    ql.show(wpath);
                }
            });
            return {{"success", true}};
        });

    mb.registerAsyncHostHandler(
        "search.browseFolder",
        [](const nlohmann::json&) -> nlohmann::json {
            const HWND searchHwnd = findGpuiSearchWindow();
            struct ScopedSearchRestoreGuard {
                HWND targetHwnd = nullptr;
                ~ScopedSearchRestoreGuard() {
                    if (!targetHwnd) return;
                    HWND hwndToRestore = targetHwnd;
                    tools3000::core::MainThreadDispatcher::instance().post([hwndToRestore]() {
                        if (IsWindow(hwndToRestore) && IsWindowVisible(hwndToRestore)) {
                            SetForegroundWindow(hwndToRestore);
                        }
                    });
                }
            } restoreGuard{searchHwnd};

            const bool isZh = tools3000::core::isUiLanguageChinese();
            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::PickFolder;
            req.ownerHwnd = (searchHwnd && IsWindow(searchHwnd)) ? searchHwnd : nullptr;
            req.title = tools3000::core::trWCstrFor(
                isZh, L"选择固定搜索目录", L"Select Folder for Pinned Search");
            const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
            if (!res.accepted || res.selectedPath.empty()) {
                return {{"accepted", false}, {"cancelled", true}};
            }
            std::filesystem::path p = res.selectedPath.lexically_normal();
            std::string pathUtf8 = tools3000::core::WinUtils::pathToUtf8(p);
            while (pathUtf8.size() > 3 && (pathUtf8.back() == '\\' || pathUtf8.back() == '/')) {
                pathUtf8.pop_back();
            }
            return {
                {"accepted", true},
                {"path", pathUtf8},
                {"projectPath", pathUtf8},
            };
        });
}

void HostIpcQuickLookSearchRoutes::registerTodoAndQuickLookRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerAsyncHostHandler("todo.browseAttachmentFiles", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::ui::todo_host::browseAttachmentFiles();
    });
    mb.registerAsyncHostHandler("todo.browseThemeImage", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::ui::todo_host::browseThemeImageFile();
    });
    mb.registerAsyncHostHandler("todo.saveClipboardAttachment", [](const nlohmann::json&) -> nlohmann::json {
        const auto attDir = tools3000::ui::TodoReminderService::defaultTodoDataDir() / L"attachments";
        return tools3000::ui::todo_host::saveClipboardToTodoAttachment(attDir);
    });
    mb.registerHostHandler("todo.openAttachment", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        std::error_code ec;
        if (!std::filesystem::exists(wpath, ec)) {
            return {{"success", false}, {"error", "file_not_found"}};
        }
        tools3000::core::WinUtils::openFile(wpath);
        return {{"success", true}};
    });
    mb.registerHostHandler("todo.revealAttachment", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        std::error_code ec;
        if (!std::filesystem::exists(wpath, ec)) {
            return {{"success", false}, {"error", "file_not_found"}};
        }
        tools3000::core::WinUtils::openFolderAndSelectItem(wpath);
        return {{"success", true}};
    });
    mb.registerAsyncHostHandler("todo.printHtml", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::ui::todo_host::printHtmlDocument(jsonStringOr(params, "html"));
    });
    mb.registerHostHandler("todo.openMailto", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::ui::todo_host::openMailtoList(
            jsonStringOr(params, "subject"),
            jsonStringOr(params, "body"));
    });
    mb.registerAsyncHostHandler("todo.pinListShortcut", [](const nlohmann::json& params) -> nlohmann::json {
        const bool desktop = params.is_object() && params.value("desktop", false);
        const bool reveal = !params.is_object() || params.value("reveal", true);
        return tools3000::ui::todo_host::createListShortcut(
            jsonStringOr(params, "listId"),
            jsonStringOr(params, "listName"),
            desktop,
            reveal);
    });
    mb.registerHostHandler("todo.copyText", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string text = jsonStringOr(params, "text");
        tools3000::core::WinUtils::copyToClipboard(text);
        return {{"success", true}};
    });
    mb.registerAsyncHostHandler("todo.browseImportFile", [](const nlohmann::json&) -> nlohmann::json {
        // 在异步工作线程中以 STA 初始化 COM 并弹出原生打开文件对话框，绝不阻塞主消息泵且不改动进程当前目录
        tools3000::core::FileDialogRequest req{};
        req.mode = tools3000::core::FileDialogMode::OpenFile;
        req.title = tools3000::core::trWCstr(
            L"选择待办导入文件",
            L"Select To Do Import File");
        req.filters = {
            {L"Microsoft To Do / Backup (*.json;*.csv;*.md;*.db;*.sqlite)", L"*.json;*.csv;*.md;*.db;*.sqlite"},
            {L"All Files (*.*)", L"*.*"},
        };
        const auto dlgRes = tools3000::core::OutOfProcessFileDialog::pickOpenFile(req);
        if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
            return {
                {"success", true},
                {"canceled", false},
                {"path", tools3000::core::WinUtils::pathToUtf8(dlgRes.selectedPath)}
            };
        }
        return {{"success", true}, {"canceled", true}, {"path", ""}};
    });
    tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionAddTodoEvent>(
        [](const tools3000::core::ActionAddTodoEvent& ev) {
            if (ev.title.empty()) return;
            const bool ok = quickAddTodoViaBinary(nlohmann::json{
                {"title", ev.title},
                {"note", ev.note},
                {"sourceApp", ev.sourceApp},
                {"attachedPath", ev.attachedPath},
                {"listId", ev.listId.empty() ? "my_day" : ev.listId},
                {"inMyDay", true},
            });
            if (ok) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::UiI18n::trW(L"已添加至 Tools3000 待办「我的一天」",
                                                 L"Added to Tools3000 To Do (My Day)")});
            }
        });

    // 注册 QuickLook 快速预览 IPC 处理器
    mb.registerHostHandler("quicklook.previewFile", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "path_empty"}};
        }
        const std::wstring targetW = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
        tools3000::core::MainThreadDispatcher::instance().post([targetW]() {
            tools3000::ui::QuickLookWindow::instance().show(targetW);
        });
        return {{"success", true}};
    });
    mb.registerHostHandler("clipboard.showWindow", [](const nlohmann::json&) -> nlohmann::json {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/clipboard/enabled", true)) {
            return {{"success", false}, {"error", "clipboard_disabled"}};
        }
        tools3000::core::MainThreadDispatcher::instance().post([]() {
            tools3000::ui::activeClipboardPopupHost().show(GetModuleHandleW(nullptr));
        });
        return {{"success", true}};
    });
    mb.registerHostHandler("quicklook.open", [](const nlohmann::json& params) -> nlohmann::json {
        std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) pathUtf8 = tools3000::core::WinUtils::wstringToUtf8(tools3000::ui::QuickLookWindow::instance().currentFilePath());
        if (!pathUtf8.empty()) {
            tools3000::core::WinUtils::openFile(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::QuickLookWindow::instance().hide();
            });
        }
        return {{"success", true}};
    });
    mb.registerHostHandler("quicklook.showInFolder", [](const nlohmann::json& params) -> nlohmann::json {
        std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) pathUtf8 = tools3000::core::WinUtils::wstringToUtf8(tools3000::ui::QuickLookWindow::instance().currentFilePath());
        if (!pathUtf8.empty()) {
            tools3000::core::WinUtils::openFolderAndSelectItem(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::QuickLookWindow::instance().hide();
            });
        }
        return {{"success", true}};
    });

    // ── GPUI 原生 QuickLook 增强异步 RPC 簇 ──────────────────────────────────
    mb.registerAsyncRawHostHandler(
        "quicklook.inspect",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) {
                return R"({"exists":false,"error":"missing_path"})";
            }
            const size_t maxTextBytes = static_cast<size_t>(
                std::clamp(jsonIntOr(params, "maxTextBytes", 262144), 4096, 2 * 1024 * 1024));
            return tools3000::ui::QuickLookWindow::buildInspectPayloadJson(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), maxTextBytes);
        });

    mb.registerAsyncHostHandler(
        "quicklook.renderPdfPage",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const uint32_t pageIndex = static_cast<uint32_t>(std::max(0, jsonIntOr(params, "pageIndex", 0)));
            const uint32_t targetWidth = static_cast<uint32_t>(
                std::clamp(jsonIntOr(params, "targetWidthPx", 1440), 640, 2400));
            if (pathUtf8.empty()) {
                return {{"ok", false}, {"error", "missing_path"}};
            }
            auto page = tools3000::core::OfficeAndPdfPreview::renderPdfSinglePage(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), pageIndex, targetWidth);
            return {
                {"ok", page.ok},
                {"passwordProtected", page.passwordProtected},
                {"totalPageCount", page.totalPageCount},
                {"pageIndex", page.pageIndex},
                {"pageDataUri", std::move(page.pageDataUri)}
            };
        });

    mb.registerAsyncRawHostHandler(
        "quicklook.probeVideo",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) return R"({"ok":false})";
            return tools3000::ui::QuickLookWindow::probeVideoMediaJson(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
        });

    mb.registerAsyncHostHandler(
        "quicklook.stepSibling",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const int delta = jsonIntOr(params, "delta", 1) < 0 ? -1 : 1;
            const std::wstring baseW = pathUtf8.empty()
                ? tools3000::ui::QuickLookWindow::instance().currentFilePath()
                : tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
            const std::wstring nextW = tools3000::ui::QuickLookWindow::instance().resolveSiblingPathSync(baseW, delta);
            return {
                {"ok", !nextW.empty()},
                {"path", tools3000::core::WinUtils::wstringToUtf8(nextW)}
            };
        });

    mb.registerAsyncHostHandler(
        "quicklook.openWith",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const bool ok = !pathUtf8.empty() &&
                tools3000::ui::QuickLookWindow::openWithDialog(tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            return {{"ok", ok}};
        });

    mb.registerAsyncHostHandler(
        "quicklook.copyImage",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const std::string dataUri = jsonStringOr(params, "dataUri");
            const bool ok = tools3000::ui::QuickLookWindow::copyImageToClipboard(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), dataUri);
            return {{"ok", ok}};
        });

    mb.registerAsyncHostHandler(
        "quicklook.ocrImage",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) return {{"ok", false}, {"error", "missing_path"}};
            auto& bridge = tools3000::core::MessageBridge::instance();
            if (!bridge.hasHandler("ocr.recognizeImageFile")) {
                return {{"ok", false}, {"error", "ocr_plugin_unavailable"}};
            }
            const nlohmann::json rec = bridge.invokeHandler("ocr.recognizeImageFile", {{"path", pathUtf8}});
            const bool ok = rec.is_object() && rec.value("success", false);
            if (ok && bridge.hasHandler("ocr.openResultWindow")) {
                nlohmann::json openReq = rec;
                openReq["imagePath"] = pathUtf8;
                (void)bridge.invokeHandler("ocr.openResultWindow", openReq);
            }
            return {{"ok", ok}, {"result", rec}};
        });

    mb.registerAsyncRawHostHandler(
        "quicklook.extractArchive",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const std::string entryPath = jsonStringOr(params, "entryPath");
            if (pathUtf8.empty()) return R"({"ok":false,"error":"missing_path"})";
            return tools3000::ui::QuickLookWindow::extractArchiveToTempOrFolder(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), entryPath);
        });

    mb.registerHostHandler(
        "quicklook.stateSync",
        [](const nlohmann::json& params) -> nlohmann::json {
            const bool visible = jsonBoolOr(params, "visible", false);
            const bool pinned = jsonBoolOr(params, "pinned", false);
            const bool mediaPlaying = jsonBoolOr(params, "mediaPlaying", false);
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>()
                : static_cast<uint64_t>(std::max<int64_t>(0, params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_integer()
                    ? params["hwnd"].get<int64_t>() : 0));
            const std::string pathUtf8 = jsonStringOr(params, "path");
            tools3000::ui::QuickLookWindow::instance().syncGpuiWindowState(
                visible, pinned, static_cast<uintptr_t>(hwndU64),
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8), mediaPlaying);
            return {{"ok", true}};
        });

    mb.registerHostHandler(
        "quicklook.syncSearchState",
        [](const nlohmann::json& params) -> nlohmann::json {
            const bool visible = jsonBoolOr(params, "visible", false);
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>()
                : static_cast<uint64_t>(std::max<int64_t>(0, params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_integer()
                    ? params["hwnd"].get<int64_t>() : 0));
            tools3000::ui::QuickLookWindow::instance().syncGpuiSearchState(
                visible, static_cast<uintptr_t>(hwndU64));
            return {{"ok", true}};
        });

    mb.registerHostHandler(
        "quicklook.setOfficeViewModeForHwnd",
        [](const nlohmann::json& params) -> nlohmann::json {
            const bool enabled = jsonBoolOr(params, "native", false);
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>() : 0;
            tools3000::core::MainThreadDispatcher::instance().post([enabled, pathUtf8, hwndU64]() {
                tools3000::ui::QuickLookWindow::instance().setOfficeNativeViewModeForHwnd(
                    reinterpret_cast<HWND>(static_cast<uintptr_t>(hwndU64)),
                    enabled,
                    tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
            });
            return {{"ok", true}};
        });

    mb.registerAsyncRawHostHandler(
        "quicklook.renderOfficePdf",
        [](const nlohmann::json& params) -> std::string {
            const std::string pathUtf8 = jsonStringOr(params, "path");
            if (pathUtf8.empty()) return R"({"ok":false,"error":"missing_path"})";
            return tools3000::ui::QuickLookWindow::convertOfficeToPdfJson(
                tools3000::core::WinUtils::utf8ToWstring(pathUtf8));
        });

    mb.registerHostHandler(
        "quicklook.syncNativeHostRect",
        [](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>() : 0;
            const int left = jsonIntOr(params, "left", 0);
            const int top = jsonIntOr(params, "top", 0);
            const int right = jsonIntOr(params, "right", 0);
            const int bottom = jsonIntOr(params, "bottom", 0);
            const bool visible = jsonBoolOr(params, "visible", true);
            tools3000::core::MainThreadDispatcher::instance().post([hwndU64, left, top, right, bottom, visible]() {
                tools3000::ui::QuickLookWindow::instance().syncNativeHostViewportScreenRect(
                    reinterpret_cast<HWND>(static_cast<uintptr_t>(hwndU64)),
                    left, top, right, bottom, visible);
            });
            return {{"ok", true}};
        });

    mb.registerHostHandler(
        "quicklook.videoStart",
        [](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t hwndU64 = (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_unsigned())
                ? params["hwnd"].get<uint64_t>() : 0;
            const std::string pathUtf8 = jsonStringOr(params, "path");
            const RECT rc{
                jsonIntOr(params, "left", 100),
                jsonIntOr(params, "top", 100),
                jsonIntOr(params, "right", 800),
                jsonIntOr(params, "bottom", 500)
            };
            const bool autoPlay = jsonBoolOr(params, "autoPlay", true);
            const uint32_t volumePct = static_cast<uint32_t>(std::clamp(jsonIntOr(params, "volumePct", 80), 0, 100));
            const bool muted = jsonBoolOr(params, "muted", false);
            tools3000::core::MainThreadDispatcher::instance().post([hwndU64, pathUtf8, rc, autoPlay, volumePct, muted]() {
                tools3000::ui::QuickLookWindow::instance().startVideoPlaybackForHwnd(
                    reinterpret_cast<HWND>(static_cast<uintptr_t>(hwndU64)),
                    tools3000::core::WinUtils::utf8ToWstring(pathUtf8),
                    rc, autoPlay, volumePct, muted);
            });
            return {{"ok", true}};
        });

    mb.registerHostHandler(
        "quicklook.videoControl",
        [](const nlohmann::json& params) -> nlohmann::json {
            const std::string action = jsonStringOr(params, "action");
            const uint64_t seekMs = (params.is_object() && params.contains("seekMs") && params["seekMs"].is_number_unsigned())
                ? params["seekMs"].get<uint64_t>()
                : static_cast<uint64_t>(std::max<int64_t>(0, jsonIntOr(params, "seekMs", 0)));
            const uint32_t volumePct = static_cast<uint32_t>(std::clamp(jsonIntOr(params, "volumePct", 80), 0, 100));
            const bool muted = jsonBoolOr(params, "muted", false);
            tools3000::core::MainThreadDispatcher::instance().post([action, seekMs, volumePct, muted]() {
                tools3000::ui::QuickLookWindow::instance().controlVideoPlayback(action, seekMs, volumePct, muted);
            });
            return {{"ok", true}};
        });

    mb.registerRawHostHandler(
        "quicklook.videoState",
        [](const nlohmann::json&) -> std::string {
            return tools3000::ui::QuickLookWindow::instance().getVideoPlaybackStateJson();
        });
}

}  // namespace tools3000::host
