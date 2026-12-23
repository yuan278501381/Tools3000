#include "ui/TodoReminderService.h"

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <commdlg.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <algorithm>
#include <chrono>
#include <cstdio>
#include <ctime>
#include <cwctype>
#include <fstream>
#include <iomanip>
#include <sstream>
#include <vector>

#include "core/logger/Logger.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"

using Microsoft::WRL::ComPtr;

namespace tools3000::ui {

namespace {

int64_t currentEpochMs() {
    using namespace std::chrono;
    return duration_cast<milliseconds>(system_clock::now().time_since_epoch()).count();
}

std::string jsonStr(const nlohmann::json& obj, const char* key) {
    if (!obj.is_object()) return {};
    auto it = obj.find(key);
    if (it == obj.end() || !it->is_string()) return {};
    return it->get<std::string>();
}

bool jsonBool(const nlohmann::json& obj, const char* key, bool fallback = false) {
    if (!obj.is_object()) return fallback;
    auto it = obj.find(key);
    if (it == obj.end() || !it->is_boolean()) return fallback;
    return it->get<bool>();
}

std::string urlEncodeUtf8(const std::string& input) {
    static constexpr char kHex[] = "0123456789ABCDEF";
    std::string out;
    out.reserve(input.size() * 3 / 2);
    for (unsigned char c : input) {
        const bool safe =
            (c >= 'A' && c <= 'Z') ||
            (c >= 'a' && c <= 'z') ||
            (c >= '0' && c <= '9') ||
            c == '-' || c == '_' || c == '.' || c == '~';
        if (safe) {
            out.push_back(static_cast<char>(c));
        } else {
            out.push_back('%');
            out.push_back(kHex[(c >> 4) & 0x0F]);
            out.push_back(kHex[c & 0x0F]);
        }
    }
    return out;
}

std::wstring sanitizeShortcutFilename(const std::wstring& raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        if (ch < 32 || ch == L'\\' || ch == L'/' || ch == L':' || ch == L'*' ||
            ch == L'?' || ch == L'"' || ch == L'<' || ch == L'>' || ch == L'|') {
            out.push_back(L'_');
        } else {
            out.push_back(ch);
        }
    }
    while (!out.empty() && (out.back() == L' ' || out.back() == L'.')) {
        out.pop_back();
    }
    if (out.size() > 64) {
        out.resize(64);
    }
    if (out.empty()) {
        out = L"List";
    }
    return out;
}

bool saveHbitmapAsPngWic(HBITMAP hBitmap, const std::filesystem::path& outputPath) {
    if (!hBitmap) return false;
    ComPtr<IWICImagingFactory> factory;
    HRESULT hr = CoCreateInstance(
        CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory));
    if (FAILED(hr) || !factory) {
        return false;
    }

    ComPtr<IWICBitmap> wicBitmap;
    hr = factory->CreateBitmapFromHBITMAP(hBitmap, nullptr, WICBitmapIgnoreAlpha, &wicBitmap);
    if (FAILED(hr) || !wicBitmap) {
        return false;
    }

    std::error_code ec;
    std::filesystem::create_directories(outputPath.parent_path(), ec);

    ComPtr<IWICStream> stream;
    hr = factory->CreateStream(&stream);
    if (FAILED(hr) || !stream) return false;
    hr = stream->InitializeFromFilename(outputPath.c_str(), GENERIC_WRITE);
    if (FAILED(hr)) return false;

    ComPtr<IWICBitmapEncoder> encoder;
    hr = factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, &encoder);
    if (FAILED(hr) || !encoder) return false;
    hr = encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache);
    if (FAILED(hr)) return false;

    ComPtr<IWICBitmapFrameEncode> frame;
    hr = encoder->CreateNewFrame(&frame, nullptr);
    if (FAILED(hr) || !frame) return false;
    hr = frame->Initialize(nullptr);
    if (FAILED(hr)) return false;

    UINT w = 0, h = 0;
    wicBitmap->GetSize(&w, &h);
    if (w == 0 || h == 0) return false;
    frame->SetSize(w, h);
    WICPixelFormatGUID pixelFmt = GUID_WICPixelFormat32bppBGRA;
    frame->SetPixelFormat(&pixelFmt);

    hr = frame->WriteSource(wicBitmap.Get(), nullptr);
    if (FAILED(hr)) return false;
    hr = frame->Commit();
    if (FAILED(hr)) return false;
    hr = encoder->Commit();
    return SUCCEEDED(hr);
}

}  // namespace

TodoReminderService& TodoReminderService::instance() {
    static TodoReminderService svc;
    return svc;
}

TodoReminderService::~TodoReminderService() {
    shutdown();
}

std::filesystem::path TodoReminderService::defaultTodoDataDir() {
    const DWORD todoEnvLen = GetEnvironmentVariableW(L"TOOLS3000_TODO_DIR", nullptr, 0);
    if (todoEnvLen > 1) {
        std::vector<wchar_t> todoBuf(todoEnvLen, L'\0');
        const DWORD copied = GetEnvironmentVariableW(
            L"TOOLS3000_TODO_DIR", todoBuf.data(), todoEnvLen);
        if (copied > 0 && copied < todoEnvLen) {
            std::wstring raw(todoBuf.data(), copied);
            while (!raw.empty() && std::iswspace(raw.front())) raw.erase(raw.begin());
            while (!raw.empty() && std::iswspace(raw.back())) raw.pop_back();
            if (!raw.empty()) {
                return std::filesystem::path(raw);
            }
        }
    }
    const auto appDataDir = tools3000::core::WinUtils::getAppDataDirectory();
    if (!appDataDir.empty()) {
        return appDataDir / L"todo";
    }
    return std::filesystem::temp_directory_path() / L"Tools3000" / L"todo";
}

int64_t TodoReminderService::parseReminderEpochMs(const std::string& raw) {
    std::string s = raw;
    while (!s.empty() && std::isspace(static_cast<unsigned char>(s.front()))) s.erase(s.begin());
    while (!s.empty() && std::isspace(static_cast<unsigned char>(s.back()))) s.pop_back();
    if (s.size() < 16) return 0;

    int year = 0, month = 0, day = 0, hour = 0, minute = 0, second = 0;
    char sep = ' ';
    const int parsed = std::sscanf(
        s.c_str(), "%4d-%2d-%2d%c%2d:%2d:%2d",
        &year, &month, &day, &sep, &hour, &minute, &second);
    if (parsed < 6) {
        return 0;
    }
    if (year < 2000 || year > 2100 || month < 1 || month > 12 || day < 1 || day > 31 ||
        hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 || second > 59) {
        return 0;
    }

    std::tm tmVal{};
    tmVal.tm_year = year - 1900;
    tmVal.tm_mon = month - 1;
    tmVal.tm_mday = day;
    tmVal.tm_hour = hour;
    tmVal.tm_min = minute;
    tmVal.tm_sec = second;
    tmVal.tm_isdst = -1;

    // 区分 UTC ('Z')、带时区偏移 ('+08:00'/'-05:00') 与本地墙钟时间
    const char tail = s.back();
    if (tail == 'Z' || tail == 'z') {
        const time_t utcSec = _mkgmtime(&tmVal);
        if (utcSec <= 0) return 0;
        return static_cast<int64_t>(utcSec) * 1000LL;
    }

    // 检查尾部是否有 +HH:MM / -HH:MM 时区后缀（位于时间段第 16 字节之后）
    if (s.size() >= 22) {
        const size_t tzPos = s.find_last_of("+-");
        if (tzPos != std::string::npos && tzPos >= 16) {
            int tzH = 0, tzM = 0;
            if (std::sscanf(s.c_str() + tzPos + 1, "%2d:%2d", &tzH, &tzM) == 2) {
                const time_t utcSec = _mkgmtime(&tmVal);
                if (utcSec <= 0) return 0;
                const int64_t offsetSec = (static_cast<int64_t>(tzH) * 3600LL + static_cast<int64_t>(tzM) * 60LL) *
                                          (s[tzPos] == '-' ? -1LL : 1LL);
                return (static_cast<int64_t>(utcSec) - offsetSec) * 1000LL;
            }
        }
    }

    const time_t localSec = std::mktime(&tmVal);
    if (localSec <= 0) return 0;
    return static_cast<int64_t>(localSec) * 1000LL;
}

std::vector<TodoDueReminder> TodoReminderService::scanDueReminders(
    const std::filesystem::path& dataDir,
    int64_t nowMs,
    int64_t* outNextFutureMs) {
    if (outNextFutureMs) {
        *outNextFutureMs = 0;
    }

    std::unordered_map<std::string, nlohmann::json> tasksById;
    const auto snapshotPath = dataDir / L"todo.db.json";
    if (std::filesystem::is_regular_file(snapshotPath)) {
        std::ifstream in(snapshotPath, std::ios::binary);
        if (in) {
            try {
                nlohmann::json root = nlohmann::json::parse(in, nullptr, false);
                if (root.is_object() && root.contains("tasks") && root["tasks"].is_array()) {
                    for (const auto& t : root["tasks"]) {
                        const std::string id = jsonStr(t, "id");
                        if (!id.empty()) {
                            tasksById[id] = t;
                        }
                    }
                }
            } catch (...) {
            }
        }
    }

    // 重放未压实 WAL 增量事务，确保用户刚刚设定的提醒无需等待压实即可毫秒级生效
    const auto walPath = dataDir / L"todo.wal.jsonl";
    if (std::filesystem::is_regular_file(walPath)) {
        std::ifstream wal(walPath, std::ios::binary);
        std::string line;
        while (std::getline(wal, line)) {
            if (line.empty()) continue;
            nlohmann::json rec = nlohmann::json::parse(line, nullptr, false);
            if (!rec.is_object()) continue;
            const std::string op = jsonStr(rec, "op");
            if (op == "upsert_task" && rec.contains("task") && rec["task"].is_object()) {
                const std::string id = jsonStr(rec["task"], "id");
                if (!id.empty()) {
                    tasksById[id] = rec["task"];
                }
            } else if (op == "delete_task") {
                const std::string id = jsonStr(rec, "task_id");
                if (!id.empty()) {
                    tasksById.erase(id);
                }
            } else if (op == "delete_list_with_tasks" && jsonBool(rec, "delete_tasks", false)) {
                const std::string listId = jsonStr(rec, "list_id");
                if (!listId.empty()) {
                    for (auto it = tasksById.begin(); it != tasksById.end();) {
                        if (jsonStr(it->second, "list_id") == listId) {
                            it = tasksById.erase(it);
                        } else {
                            ++it;
                        }
                    }
                }
            } else if (op == "replace_all" && rec.contains("db") && rec["db"].is_object()) {
                tasksById.clear();
                const auto& dbObj = rec["db"];
                if (dbObj.contains("tasks") && dbObj["tasks"].is_array()) {
                    for (const auto& t : dbObj["tasks"]) {
                        const std::string id = jsonStr(t, "id");
                        if (!id.empty()) {
                            tasksById[id] = t;
                        }
                    }
                }
            }
        }
    }

    std::vector<TodoDueReminder> due;
    int64_t earliestFuture = 0;

    for (const auto& [id, task] : tasksById) {
        if (jsonBool(task, "completed", false)) {
            continue;
        }
        const std::string reminderAt = jsonStr(task, "reminder_at");
        if (reminderAt.empty()) {
            continue;
        }
        const std::string dismissedAt = jsonStr(task, "reminder_dismissed_at");
        if (!dismissedAt.empty() && dismissedAt == reminderAt) {
            continue;
        }
        const int64_t fireMs = parseReminderEpochMs(reminderAt);
        if (fireMs <= 0) {
            continue;
        }
        if (fireMs <= nowMs) {
            TodoDueReminder item;
            item.taskId = id;
            item.listId = jsonStr(task, "list_id");
            item.title = jsonStr(task, "title");
            item.dueDate = jsonStr(task, "due_date");
            item.reminderAt = reminderAt;
            item.assignee = jsonStr(task, "assignee");
            item.fireEpochMs = fireMs;
            due.push_back(std::move(item));
        } else if (earliestFuture == 0 || fireMs < earliestFuture) {
            earliestFuture = fireMs;
        }
    }

    std::sort(due.begin(), due.end(), [](const TodoDueReminder& a, const TodoDueReminder& b) {
        return a.fireEpochMs < b.fireEpochMs;
    });
    if (outNextFutureMs) {
        *outNextFutureMs = earliestFuture;
    }
    return due;
}

void TodoReminderService::start(ReminderCallback callback) {
    if (m_running.exchange(true)) {
        return;
    }
    {
        std::lock_guard lock(m_mutex);
        m_callback = std::move(callback);
        m_firedTaskReminder.clear();
    }
    m_stopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    m_worker = std::thread([this]() { workerLoop(); });
    LOG_INFO("TodoReminderService started with zero-polling directory watcher");
}

void TodoReminderService::shutdown() {
    if (!m_running.exchange(false)) {
        return;
    }
    if (m_stopEvent) {
        SetEvent(static_cast<HANDLE>(m_stopEvent));
    }
    if (m_worker.joinable()) {
        m_worker.join();
    }
    if (m_stopEvent) {
        CloseHandle(static_cast<HANDLE>(m_stopEvent));
        m_stopEvent = nullptr;
    }
    {
        std::lock_guard lock(m_mutex);
        m_callback = nullptr;
    }
    LOG_INFO("TodoReminderService stopped cleanly");
}

void TodoReminderService::workerLoop() {
    const auto dataDir = defaultTodoDataDir();
    std::error_code ec;
    std::filesystem::create_directories(dataDir, ec);

    HANDLE dirHandle = FindFirstChangeNotificationW(
        dataDir.c_str(),
        FALSE,
        FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE);

    HANDLE stopHandle = static_cast<HANDLE>(m_stopEvent);

    while (m_running.load(std::memory_order_acquire)) {
        const int64_t nowMs = currentEpochMs();
        int64_t nextFutureMs = 0;
        auto dueList = scanDueReminders(dataDir, nowMs, &nextFutureMs);

        for (const auto& item : dueList) {
            bool shouldFire = false;
            ReminderCallback cbCopy;
            {
                std::lock_guard lock(m_mutex);
                auto it = m_firedTaskReminder.find(item.taskId);
                if (it == m_firedTaskReminder.end() || it->second != item.reminderAt) {
                    m_firedTaskReminder[item.taskId] = item.reminderAt;
                    shouldFire = true;
                    cbCopy = m_callback;
                }
            }
            if (shouldFire && cbCopy) {
                try {
                    cbCopy(item);
                } catch (...) {
                    LOG_WARN("TodoReminderService callback threw an exception for task {}", item.taskId);
                }
            }
        }

        // 计算精确唤醒时间：无未来提醒时 INFINITE 零轮询休眠，有提醒时精确睡到下一提醒点（上限 30 分钟防休眠时钟漂移）
        DWORD waitMs = INFINITE;
        if (nextFutureMs > 0) {
            const int64_t delta = std::max<int64_t>(250, nextFutureMs - currentEpochMs() + 150);
            constexpr int64_t kMaxSleepMs = 30LL * 60LL * 1000LL;
            waitMs = static_cast<DWORD>(std::min<int64_t>(delta, kMaxSleepMs));
        }

        if (dirHandle != INVALID_HANDLE_VALUE) {
            HANDLE handles[2] = {stopHandle, dirHandle};
            const DWORD res = WaitForMultipleObjects(2, handles, FALSE, waitMs);
            if (res == WAIT_OBJECT_0) {
                break;
            }
            if (res == WAIT_OBJECT_0 + 1) {
                // 短暂合并连续 WAL 写入抖动后再续订目录变更通知
                if (WaitForSingleObject(stopHandle, 180) == WAIT_OBJECT_0) {
                    break;
                }
                if (!FindNextChangeNotification(dirHandle)) {
                    FindCloseChangeNotification(dirHandle);
                    dirHandle = FindFirstChangeNotificationW(
                        dataDir.c_str(),
                        FALSE,
                        FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE);
                }
            }
        } else {
            const DWORD fallbackWait = (waitMs == INFINITE) ? 15000u : waitMs;
            if (WaitForSingleObject(stopHandle, fallbackWait) == WAIT_OBJECT_0) {
                break;
            }
        }
    }

    if (dirHandle != INVALID_HANDLE_VALUE) {
        FindCloseChangeNotification(dirHandle);
    }
}

namespace todo_host {

nlohmann::json browseAttachmentFiles() {
    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    const bool needCoUninit = SUCCEEDED(comHr);

    static constexpr wchar_t kAllFilter[] =
        L"All Files (*.*)\0*.*\0"
        L"Documents & Images (*.pdf;*.docx;*.xlsx;*.pptx;*.txt;*.md;*.png;*.jpg;*.webp)\0"
        L"*.pdf;*.docx;*.xlsx;*.pptx;*.txt;*.md;*.png;*.jpg;*.webp\0";

    std::vector<wchar_t> buf(65536, L'\0');
    OPENFILENAMEW ofn{};
    ofn.lStructSize = sizeof(ofn);
    ofn.lpstrFilter = kAllFilter;
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buf.data();
    ofn.nMaxFile = static_cast<DWORD>(buf.size());
    ofn.lpstrTitle = tools3000::core::trWCstr(L"选择待办附件文件（可多选）", L"Select Attachment Files");
    ofn.Flags = OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;

    const BOOL accepted = GetOpenFileNameW(&ofn);
    if (needCoUninit) {
        CoUninitialize();
    }

    if (!accepted || buf[0] == L'\0') {
        return {{"success", true}, {"canceled", true}, {"paths", nlohmann::json::array()}};
    }

    std::vector<std::string> paths;
    const wchar_t* p = buf.data();
    const std::wstring first(p);
    p += first.size() + 1;
    if (*p == L'\0') {
        paths.push_back(tools3000::core::WinUtils::wstringToUtf8(first));
    } else {
        const std::filesystem::path dir(first);
        while (*p != L'\0') {
            const std::wstring name(p);
            paths.push_back(tools3000::core::WinUtils::pathToUtf8(dir / name));
            p += name.size() + 1;
        }
    }
    return {{"success", true}, {"canceled", false}, {"paths", paths}};
}

nlohmann::json browseThemeImageFile() {
    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    const bool needCoUninit = SUCCEEDED(comHr);

    static constexpr wchar_t kImageFilter[] =
        L"Images (*.png;*.jpg;*.jpeg;*.webp;*.bmp)\0*.png;*.jpg;*.jpeg;*.webp;*.bmp\0"
        L"All Files (*.*)\0*.*\0";

    std::vector<wchar_t> buf(32768, L'\0');
    OPENFILENAMEW ofn{};
    ofn.lStructSize = sizeof(ofn);
    ofn.lpstrFilter = kImageFilter;
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buf.data();
    ofn.nMaxFile = static_cast<DWORD>(buf.size());
    ofn.lpstrTitle = tools3000::core::trWCstr(L"选择清单主题背景图片", L"Select List Theme Wallpaper");
    ofn.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;

    const BOOL accepted = GetOpenFileNameW(&ofn);
    if (needCoUninit) {
        CoUninitialize();
    }

    if (!accepted || buf[0] == L'\0') {
        return {{"success", true}, {"canceled", true}, {"path", ""}};
    }
    return {
        {"success", true},
        {"canceled", false},
        {"path", tools3000::core::WinUtils::wstringToUtf8(buf.data())},
    };
}

nlohmann::json saveClipboardToTodoAttachment(const std::filesystem::path& attachmentsDir) {
    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    const bool needCoUninit = SUCCEEDED(comHr);

    auto finish = [needCoUninit](nlohmann::json res) {
        if (needCoUninit) CoUninitialize();
        return res;
    };

    if (!OpenClipboard(nullptr)) {
        return finish({{"success", false}, {"error", "clipboard_busy"}});
    }

    // 1. 优先识别从资源管理器 Ctrl+C 复制的本地文件（零复制，直接返回路径引用）
    if (IsClipboardFormatAvailable(CF_HDROP)) {
        std::vector<std::string> files;
        if (HANDLE hDrop = GetClipboardData(CF_HDROP)) {
            HDROP drop = static_cast<HDROP>(hDrop);
            const UINT count = DragQueryFileW(drop, 0xFFFFFFFF, nullptr, 0);
            for (UINT i = 0; i < count; ++i) {
                const UINT len = DragQueryFileW(drop, i, nullptr, 0);
                if (len == 0) continue;
                std::wstring path(len, L'\0');
                if (DragQueryFileW(drop, i, path.data(), len + 1) > 0) {
                    std::error_code ec;
                    if (std::filesystem::is_regular_file(path, ec)) {
                        files.push_back(tools3000::core::WinUtils::wstringToUtf8(path));
                    }
                }
            }
        }
        CloseClipboard();
        if (!files.empty()) {
            return finish({{"success", true}, {"kind", "files"}, {"paths", files}});
        }
        return finish({{"success", false}, {"error", "clipboard_no_regular_files"}});
    }

    // 2. 识别剪贴板截图/位图（托管副本保存至 todo/attachments/clip_<ts>.png 防丢失）
    if (IsClipboardFormatAvailable(CF_BITMAP)) {
        HBITMAP hBmp = static_cast<HBITMAP>(GetClipboardData(CF_BITMAP));
        const auto targetPath = attachmentsDir / (L"clip_" + std::to_wstring(currentEpochMs()) + L".png");
        const bool saved = saveHbitmapAsPngWic(hBmp, targetPath);
        CloseClipboard();
        if (saved) {
            return finish({
                {"success", true},
                {"kind", "image"},
                {"paths", nlohmann::json::array({tools3000::core::WinUtils::pathToUtf8(targetPath)})},
            });
        }
        return finish({{"success", false}, {"error", "clipboard_image_encode_failed"}});
    }

    CloseClipboard();
    return finish({{"success", false}, {"error", "clipboard_has_no_file_or_image"}});
}

nlohmann::json printHtmlDocument(const std::string& htmlUtf8) {
    if (htmlUtf8.empty()) {
        return {{"success", false}, {"error", "empty_html"}};
    }
    const auto tempDir = std::filesystem::temp_directory_path() / L"Tools3000";
    std::error_code ec;
    std::filesystem::create_directories(tempDir, ec);
    const auto outPath = tempDir / (L"todo_print_" + std::to_wstring(currentEpochMs()) + L".html");

    {
        std::ofstream out(outPath, std::ios::binary | std::ios::trunc);
        if (!out) {
            return {{"success", false}, {"error", "write_print_file_failed"}};
        }
        static constexpr unsigned char kBom[3] = {0xEF, 0xBB, 0xBF};
        out.write(reinterpret_cast<const char*>(kBom), 3);
        out.write(htmlUtf8.data(), static_cast<std::streamsize>(htmlUtf8.size()));
    }

    const bool ok = tools3000::core::WinUtils::openFile(outPath.wstring());
    return {
        {"success", ok},
        {"path", tools3000::core::WinUtils::pathToUtf8(outPath)},
    };
}

nlohmann::json openMailtoList(const std::string& subjectUtf8, const std::string& bodyUtf8) {
    const std::string encSubject = urlEncodeUtf8(subjectUtf8);
    const std::string encBody = urlEncodeUtf8(bodyUtf8);
    std::string url = "mailto:?subject=" + encSubject;
    bool truncatedCopied = false;
    if (url.size() + 6 + encBody.size() <= 1850) {
        url += "&body=" + encBody;
    } else {
        tools3000::core::WinUtils::copyToClipboard(bodyUtf8);
        truncatedCopied = true;
    }

    const std::wstring wUrl = tools3000::core::WinUtils::utf8ToWstring(url);
    const bool ok = tools3000::core::WinUtils::openProgram(wUrl);
    return {
        {"success", ok},
        {"truncatedCopied", truncatedCopied},
    };
}

nlohmann::json createListShortcut(
    const std::string& listId,
    const std::string& listName,
    bool createOnDesktop,
    bool revealInExplorer) {
    if (listId.empty()) {
        return {{"success", false}, {"error", "list_id_empty"}};
    }
    const auto exePath = tools3000::core::WinUtils::getExePath();
    if (exePath.empty()) {
        return {{"success", false}, {"error", "exe_path_unavailable"}};
    }

    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    const bool needCoUninit = SUCCEEDED(comHr);
    auto finish = [needCoUninit](nlohmann::json res) {
        if (needCoUninit) CoUninitialize();
        return res;
    };

    wchar_t folderBuf[MAX_PATH]{};
    const int csidl = createOnDesktop ? CSIDL_DESKTOPDIRECTORY : CSIDL_PROGRAMS;
    if (FAILED(SHGetFolderPathW(nullptr, csidl, nullptr, SHGFP_TYPE_CURRENT, folderBuf))) {
        return finish({{"success", false}, {"error", "shell_folder_unavailable"}});
    }

    std::filesystem::path targetDir(folderBuf);
    if (!createOnDesktop) {
        targetDir /= L"Tools3000";
    }
    std::error_code ec;
    std::filesystem::create_directories(targetDir, ec);

    const std::wstring safeName = sanitizeShortcutFilename(
        tools3000::core::WinUtils::utf8ToWstring(listName.empty() ? listId : listName));
    const std::filesystem::path lnkPath = targetDir / (L"Tools3000 待办 - " + safeName + L".lnk");
    const std::wstring args = L"--todo-list=" + tools3000::core::WinUtils::utf8ToWstring(listId);

    ComPtr<IShellLinkW> shellLink;
    HRESULT hr = CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&shellLink));
    if (FAILED(hr) || !shellLink) {
        return finish({{"success", false}, {"error", "shell_link_create_failed"}});
    }

    shellLink->SetPath(exePath.c_str());
    shellLink->SetArguments(args.c_str());
    shellLink->SetWorkingDirectory(exePath.parent_path().c_str());
    shellLink->SetIconLocation(exePath.c_str(), 0);
    const std::wstring desc = L"Tools3000 To Do: " + safeName;
    shellLink->SetDescription(desc.c_str());

    ComPtr<IPersistFile> persistFile;
    hr = shellLink.As(&persistFile);
    if (FAILED(hr) || !persistFile) {
        return finish({{"success", false}, {"error", "persist_file_failed"}});
    }
    hr = persistFile->Save(lnkPath.c_str(), TRUE);
    if (FAILED(hr)) {
        return finish({{"success", false}, {"error", "shortcut_save_failed"}});
    }

    if (revealInExplorer) {
        tools3000::core::WinUtils::openFolderAndSelectItem(lnkPath.wstring());
    }

    return finish({
        {"success", true},
        {"path", tools3000::core::WinUtils::pathToUtf8(lnkPath)},
    });
}

}  // namespace todo_host

}  // namespace tools3000::ui
