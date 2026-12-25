// ─────────────────────────────────────────────────────────────────────────────
// MessageBridge.cpp — 原生 GPUI 宿主 <-> C++ IPC 桥接层核心分发总线实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/MessageBridge.h"
#include "core/ipc/MessageBridgeInternal.h"
#include "core/ipc/WindowKitController.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/SystemInteractionHandlers.h"
#include "core/logger/Logger.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/TraceId.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/MouseHook.h"
#include "core/utils/WinUtils.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/utils/UiThreadJoin.h"
#include "core/Tools3000Version.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <exception>
#include <memory>
#include <mutex>
#include <shared_mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

namespace {

using json = nlohmann::json;
constexpr size_t MaxBridgeMessageBytes = 1024 * 1024;
constexpr size_t MaxFeedbackBridgeMessageBytes = 36 * 1024 * 1024;

size_t resolveBridgeMessageSizeLimit(std::string_view messageJson) noexcept {
    const std::string_view head = messageJson.substr(0, (messageJson.size() < 512u) ? messageJson.size() : 512u);
    const size_t keyPos = head.find("\"method\"");
    if (keyPos != std::string_view::npos) {
        size_t pos = keyPos + 8;
        while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
        if (pos < head.size() && head[pos] == ':') {
            ++pos;
            while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
            if (pos < head.size() && head[pos] == '"') {
                ++pos;
                const size_t endQuote = head.find('"', pos);
                if (endQuote != std::string_view::npos) {
                    const std::string_view method = head.substr(pos, endQuote - pos);
                    if (method == "feedback.submit" || method == "feedback.preview" ||
                        method == "feedback.pickImageFiles" || method == "feedback.pickMediaFiles" ||
                        method == "feedback.readClipboardImage" ||
                        method == "i18n.exportLanguagePack" || method == "i18n.importLanguagePack") {
                        return MaxFeedbackBridgeMessageBytes;
                    }
                }
            }
        }
    }
    return MaxBridgeMessageBytes;
}

int extractFallbackRequestId(std::string_view messageJson) noexcept {
    const std::string_view head = messageJson.substr(0, (messageJson.size() < 512u) ? messageJson.size() : 512u);
    const size_t keyPos = head.find("\"id\"");
    if (keyPos == std::string_view::npos) return 0;
    size_t pos = keyPos + 4;
    while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
    if (pos >= head.size() || head[pos] != ':') return 0;
    ++pos;
    while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
    long long val = 0;
    bool hasDigit = false;
    while (pos < head.size() && head[pos] >= '0' && head[pos] <= '9') {
        hasDigit = true;
        val = val * 10 + (head[pos] - '0');
        if (val > 2147483647LL) return 0;
        ++pos;
    }
    return hasDigit ? static_cast<int>(val) : 0;
}

std::string bridgeErrorResponse(int id, int code, std::string_view message) {
    return json{{"id", id}, {"error", {{"code", code}, {"message", std::string(message)}}}}
        .dump(-1, ' ', false, json::error_handler_t::replace);
}

std::string bridgeRawSuccessResponse(int id, std::string_view rawResultJson) {
    std::string trimmed = std::string(rawResultJson);
    while (!trimmed.empty() && static_cast<unsigned char>(trimmed.front()) <= 0x20) {
        trimmed.erase(trimmed.begin());
    }
    while (!trimmed.empty() && static_cast<unsigned char>(trimmed.back()) <= 0x20) {
        trimmed.pop_back();
    }
    if (trimmed.empty()) {
        trimmed = "null";
    }
    std::string out;
    out.reserve(24 + trimmed.size());
    out.append("{\"id\":");
    out.append(std::to_string(id));
    out.append(",\"result\":");
    out.append(trimmed);
    out.push_back('}');
    return out;
}

// 零堆分配顶层 JSON-RPC 头部扫描器：在 UI 主线程极速提取顶层整数 "id" 与无转义字符串 "method"，
// 彻底消除异步 IPC 在主线程与工作线程的双重全量 json::parse 开销；任何非常规/转义/畸形文本均安全回退慢路径。
bool tryFastExtractJsonRpcHeader(std::string_view text, int& outId, std::string& outMethod) noexcept {
    auto skipWs = [&](size_t& pos) noexcept {
        while (pos < text.size()) {
            const char c = text[pos];
            if (c != ' ' && c != '\t' && c != '\r' && c != '\n') break;
            ++pos;
        }
    };

    auto skipString = [&](size_t& pos, std::string_view* plainSlice, bool& hadEscape) noexcept -> bool {
        if (pos >= text.size() || text[pos] != '"') return false;
        ++pos;
        const size_t start = pos;
        hadEscape = false;
        while (pos < text.size()) {
            const unsigned char c = static_cast<unsigned char>(text[pos]);
            if (c < 0x20) return false; // JSON 字符串内禁止裸控制字符
            if (c == '\\') {
                hadEscape = true;
                ++pos;
                if (pos >= text.size()) return false;
                const char esc = text[pos];
                if (esc == 'u') {
                    if (pos + 4 >= text.size()) return false;
                    for (size_t k = 1; k <= 4; ++k) {
                        const char hc = text[pos + k];
                        const bool isHex = (hc >= '0' && hc <= '9') ||
                                           (hc >= 'a' && hc <= 'f') ||
                                           (hc >= 'A' && hc <= 'F');
                        if (!isHex) return false;
                    }
                    pos += 5;
                    continue;
                }
                if (esc != '"' && esc != '\\' && esc != '/' && esc != 'b' &&
                    esc != 'f' && esc != 'n' && esc != 'r' && esc != 't') {
                    return false;
                }
                ++pos;
                continue;
            }
            if (c == '"') {
                if (plainSlice) *plainSlice = text.substr(start, pos - start);
                ++pos;
                return true;
            }
            ++pos;
        }
        return false;
    };

    size_t pos = 0;
    skipWs(pos);
    if (pos >= text.size() || text[pos] != '{') return false;
    ++pos;

    int parsedId = 0;
    bool foundMethod = false;
    std::string_view methodView;
    int depth = 1;

    // 顶层键值对循环（depth == 1）
    for (;;) {
        skipWs(pos);
        if (pos >= text.size()) return false;
        if (text[pos] == '}') {
            ++pos;
            --depth;
            break;
        }
        std::string_view keyView;
        bool keyEsc = false;
        if (!skipString(pos, &keyView, keyEsc)) return false;
        skipWs(pos);
        if (pos >= text.size() || text[pos] != ':') return false;
        ++pos;
        skipWs(pos);
        if (pos >= text.size()) return false;

        if (!keyEsc && keyView == "id") {
            bool neg = false;
            if (text[pos] == '-') {
                neg = true;
                ++pos;
            }
            if (pos >= text.size() || text[pos] < '0' || text[pos] > '9') return false;
            long long val = 0;
            while (pos < text.size() && text[pos] >= '0' && text[pos] <= '9') {
                val = val * 10 + (text[pos] - '0');
                if (val > 2147483647LL) return false;
                ++pos;
            }
            // 若紧跟小数点或指数，交给完整解析器处理
            if (pos < text.size() && (text[pos] == '.' || text[pos] == 'e' || text[pos] == 'E')) {
                return false;
            }
            parsedId = static_cast<int>(neg ? -val : val);
        } else if (!keyEsc && keyView == "method") {
            bool valEsc = false;
            std::string_view mSlice;
            if (!skipString(pos, &mSlice, valEsc) || valEsc) return false;
            methodView = mSlice;
            foundMethod = true;
        } else {
            // 跳过任意合法 JSON value（嵌套对象/数组/字符串/字面量/数字）
            const char vc = text[pos];
            if (vc == '"') {
                bool dummyEsc = false;
                if (!skipString(pos, nullptr, dummyEsc)) return false;
            } else if (vc == '{' || vc == '[') {
                std::vector<char> stack;
                stack.reserve(8);
                stack.push_back(vc == '{' ? '}' : ']');
                ++pos;
                while (!stack.empty()) {
                    if (pos >= text.size()) return false;
                    const char nc = text[pos];
                    if (nc == '"') {
                        bool dummyEsc = false;
                        if (!skipString(pos, nullptr, dummyEsc)) return false;
                        continue;
                    }
                    if (nc == '{') {
                        stack.push_back('}');
                    } else if (nc == '[') {
                        stack.push_back(']');
                    } else if (nc == '}' || nc == ']') {
                        if (stack.back() != nc) return false;
                        stack.pop_back();
                    }
                    ++pos;
                }
            } else {
                // 数字、true、false、null
                const size_t litStart = pos;
                while (pos < text.size()) {
                    const char lc = text[pos];
                    if (lc == ',' || lc == '}' || lc == ' ' || lc == '\t' || lc == '\r' || lc == '\n') break;
                    if (lc == '"' || lc == '{' || lc == '[' || lc == ']') return false;
                    ++pos;
                }
                if (pos == litStart) return false;
            }
        }

        skipWs(pos);
        if (pos >= text.size()) return false;
        if (text[pos] == ',') {
            ++pos;
            continue;
        }
        if (text[pos] == '}') {
            ++pos;
            --depth;
            break;
        }
        return false;
    }

    skipWs(pos);
    if (depth != 0 || pos != text.size() || !foundMethod) return false;
    outId = parsedId;
    outMethod.assign(methodView.data(), methodView.size());
    return true;
}

std::atomic<bool> g_hasQuarantinedHandlers{false};

}  // namespace

namespace tools3000::core {

MessageBridge& MessageBridge::instance() {
    static MessageBridge inst;
    return inst;
}

void MessageBridge::registerHandlerImpl(const std::string& method,
                                        MessageHandler handler,
                                        bool isHostOwned) {
    auto slot = std::make_shared<HandlerSlot>();
    slot->handler = std::move(handler);
    slot->isHostOwned = isHostOwned;
    std::shared_ptr<HandlerSlot> replaced;
    {
        std::unique_lock lock(m_mutex);
        if (auto it = m_handlers.find(method); it != m_handlers.end()) {
            replaced = std::move(it->second);
            it->second = std::move(slot);
        } else {
            m_handlers.emplace(method, std::move(slot));
        }
    }
    if (replaced) retireSlots({std::move(replaced)});
    LOG_TRACE("注册 IPC 处理器: method={}", method);
}

void MessageBridge::registerHandler(const std::string& method, MessageHandler handler) {
    registerHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerAsyncHandler(const std::string& method, MessageHandler handler) {
    markMethodAsync(method);
    registerHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerHostHandler(const std::string& method, MessageHandler handler) {
    registerHandlerImpl(method, std::move(handler), true);
}

void MessageBridge::registerAsyncHostHandler(const std::string& method, MessageHandler handler) {
    markMethodAsync(method);
    registerHandlerImpl(method, std::move(handler), true);
}

void MessageBridge::registerRawHandlerImpl(const std::string& method,
                                           RawMessageHandler handler,
                                           bool isHostOwned) {
    auto slot = std::make_shared<HandlerSlot>();
    slot->rawHandler = std::move(handler);
    slot->isHostOwned = isHostOwned;
    std::shared_ptr<HandlerSlot> replaced;
    {
        std::unique_lock lock(m_mutex);
        if (auto it = m_handlers.find(method); it != m_handlers.end()) {
            replaced = std::move(it->second);
            it->second = std::move(slot);
        } else {
            m_handlers.emplace(method, std::move(slot));
        }
    }
    if (replaced) retireSlots({std::move(replaced)});
    LOG_TRACE("注册 IPC 处理器: method={}", method);
}

void MessageBridge::registerRawHandler(const std::string& method, RawMessageHandler handler) {
    registerRawHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerAsyncRawHandler(const std::string& method, RawMessageHandler handler) {
    markMethodAsync(method);
    registerRawHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerRawHostHandler(const std::string& method, RawMessageHandler handler) {
    registerRawHandlerImpl(method, std::move(handler), true);
}

void MessageBridge::registerAsyncRawHostHandler(const std::string& method, RawMessageHandler handler) {
    markMethodAsync(method);
    registerRawHandlerImpl(method, std::move(handler), true);
}

bool MessageBridge::hasQuarantinedHandlers() const noexcept {
    return g_hasQuarantinedHandlers.load(std::memory_order_acquire);
}

void MessageBridge::retireSlots(std::vector<std::shared_ptr<HandlerSlot>> slots,
                                bool boundedForShutdown) {
    // Intentionally leaked only for pathological handlers that are still
    // executing during process shutdown. Destroying their std::function (or a
    // plugin DLL) while its code is on another thread would be a UAF.
    static auto* quarantinedMutex = new std::mutex();
    static auto* quarantinedSlots = new std::vector<std::shared_ptr<HandlerSlot>>();
    for (const auto& slot : slots) {
        std::unique_lock lock(slot->mutex);
        slot->accepting = false;
        if (boundedForShutdown &&
            !slot->idle.wait_for(lock, std::chrono::seconds(2),
                                 [&slot]() { return slot->activeCalls == 0; })) {
            LOG_CRITICAL("IPC handler 在关闭期限内未返回，已隔离保留以避免卸载 UAF: activeCalls={}",
                         slot->activeCalls);
            g_hasQuarantinedHandlers.store(true, std::memory_order_release);
            lock.unlock();
            std::lock_guard quarantineLock(*quarantinedMutex);
            quarantinedSlots->push_back(slot);
            continue;
        }
        if (!boundedForShutdown) {
            slot->idle.wait(lock, [&slot]() { return slot->activeCalls == 0; });
        }
        slot->handler = nullptr;
        slot->rawHandler = nullptr;
    }
}

void MessageBridge::unregisterHandler(const std::string& method) {
    std::shared_ptr<HandlerSlot> removed;
    {
        std::unique_lock lock(m_mutex);
        if (const auto it = m_handlers.find(method); it != m_handlers.end()) {
            removed = std::move(it->second);
            m_handlers.erase(it);
        }
    }
    if (removed) retireSlots({std::move(removed)}, true);
}

size_t MessageBridge::unregisterHandlersByPrefix(const std::string& prefix) {
    std::vector<std::shared_ptr<HandlerSlot>> removed;
    {
        std::unique_lock lock(m_mutex);
        for (auto it = m_handlers.begin(); it != m_handlers.end();) {
            if (it->first.starts_with(prefix) && !it->second->isHostOwned) {
                removed.push_back(std::move(it->second));
                it = m_handlers.erase(it);
            } else {
                ++it;
            }
        }
    }
    const size_t count = removed.size();
    retireSlots(std::move(removed), true);
    if (count > 0) LOG_DEBUG("注销 IPC 命名空间: prefix={}, count={}", prefix, count);
    return count;
}

std::string MessageBridge::handleMessage(const std::string& messageJson) {
    TraceId::Scope scope;
    int id = 0;
    const size_t maxBytes = resolveBridgeMessageSizeLimit(messageJson);
    if (messageJson.size() > maxBytes) {
        id = extractFallbackRequestId(messageJson);
        LOG_WARN("拒绝过大的 IPC 消息: {} bytes", messageJson.size());
        return bridgeErrorResponse(id, -32600, "Request exceeds size limit");
    }
    try {
        auto request = json::parse(messageJson);
        id = request.value("id", 0);
        std::string method = request.value("method", "");
        json params = (request.contains("params") && !request["params"].is_null()) ? request["params"] : json::object();

        LOG_DEBUG("收到前端消息: id={}, method={}", id, method);

        std::shared_ptr<HandlerSlot> slot;
        {
            std::shared_lock lock(m_mutex);
            auto it = m_handlers.find(method);
            if (it != m_handlers.end()) slot = it->second;
        }
        bool acquired = false;
        bool useRawHandler = false;
        if (slot) {
            std::lock_guard lock(slot->mutex);
            if (slot->accepting && (slot->handler || slot->rawHandler)) {
                ++slot->activeCalls;
                acquired = true;
                useRawHandler = static_cast<bool>(slot->rawHandler);
            }
        }
        if (!acquired) {
            LOG_WARN("未知的 IPC 方法: {}", method);
            json response = {
                {"id", id},
                {"error", {{"code", -32601}, {"message", "Method not found: " + method}}}
            };
            return response.dump();
        }

        const auto start = std::chrono::steady_clock::now();
        if (useRawHandler) {
            std::string rawResult;
            try {
                rawResult = slot->rawHandler(params);
            } catch (...) {
                std::lock_guard lock(slot->mutex);
                if (--slot->activeCalls == 0) slot->idle.notify_all();
                throw;
            }
            {
                std::lock_guard lock(slot->mutex);
                if (--slot->activeCalls == 0) slot->idle.notify_all();
            }
            const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
                std::chrono::steady_clock::now() - start).count();
            LOG_DEBUG("IPC 响应完成: method={}, id={}, 耗时={}us", method, id, elapsedUs);
            return bridgeRawSuccessResponse(id, rawResult);
        }

        json result;
        try {
            result = slot->handler(params);
        } catch (...) {
            std::lock_guard lock(slot->mutex);
            if (--slot->activeCalls == 0) slot->idle.notify_all();
            throw;
        }
        {
            std::lock_guard lock(slot->mutex);
            if (--slot->activeCalls == 0) slot->idle.notify_all();
        }
        const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
            std::chrono::steady_clock::now() - start).count();
        LOG_DEBUG("IPC 响应完成: method={}, id={}, 耗时={}us", method, id, elapsedUs);

        if (result.is_object() && result.size() == 1 && result.contains("__raw_json_result") &&
            result["__raw_json_result"].is_string()) {
            return bridgeRawSuccessResponse(
                id, result["__raw_json_result"].get_ref<const std::string&>());
        }

        json response = {
            {"id", id},
            {"result", result}
        };
        return response.dump(-1, ' ', false, json::error_handler_t::replace);
    } catch (const std::exception& e) {
        LOG_ERROR("IPC 处理器异常: id={}, error={}", id, e.what());
        json response = {
            {"id", id},
            {"error", {{"code", -32603}, {"message", std::string("Internal error: ") + e.what()}}}
        };
        return response.dump(-1, ' ', false, json::error_handler_t::replace);
    } catch (...) {
        LOG_ERROR("IPC 处理器未知异常: id={}", id);
        json response = {
            {"id", id},
            {"error", {{"code", -32603}, {"message", "Internal error: unknown exception"}}}
        };
        return response.dump(-1, ' ', false, json::error_handler_t::replace);
    }
}

// ── 异步方法线程池 ──────────────────────────────────────────────────────────
//
// 队列里只保存原始消息文本和响应回调，处理器是任务真正执行时才从 m_handlers
// 查找的。因此排队中的任务不会持有插件 DLL 内的 std::function，插件卸载不会
// 留下指向已卸载模块的悬空调用。

namespace {

// 8 线程异步池：避免慢速内容搜索与批量扩展属性提取占满槽位而饿死文件 OCR / 图标 / 设置等高频前台 IPC。
constexpr size_t AsyncWorkerCount = 8;

/// 队列上限。搜索场景下堆积几乎都来自连续击键，因此过载时丢弃最旧的一条，
/// 并立刻给它回一个错误响应，避免前端 Promise 悬挂到超时。
constexpr size_t MaxQueuedAsyncJobs = 64;
constexpr auto DefaultAsyncJobTimeout = std::chrono::seconds(30);
// 全文搜索会真实读取并解压大量文档。前端已经为 search.query 保留 30 分钟，
// 后端不能再用普通 IPC 的 30 秒熔断提前返回空结果。
constexpr auto SearchQueryAsyncJobTimeout = std::chrono::minutes(30);
// 弹出模态文件对话框或 UAC 提权确认框的异步方法等待用户交互，不能被 30 秒看门狗熔断。
constexpr auto InteractiveAsyncJobTimeout = std::chrono::minutes(30);

std::chrono::steady_clock::duration asyncJobTimeoutForMethod(std::string_view method) noexcept {
    if (method == "search.query") {
        return SearchQueryAsyncJobTimeout;
    }
    if (method == "config.export" ||
        method == "config.import" ||
        method == "i18n.exportLanguagePack" ||
        method == "i18n.importLanguagePack" ||
        method == "capture.browseDirectory" ||
        method == "backup.browseDirectory" ||
        method == "backup.chooseLocalExportPath" ||
        method == "backup.chooseLocalImportFile" ||
        method == "backup.inspectLocalFile" ||
        method == "backup.exportLocalPackage" ||
        method == "backup.importLocalPackage" ||
        method == "backup.inspectRemoteSnapshot" ||
        method == "backup.backupNow" ||
        method == "backup.restoreSnapshot" ||
        method == "search.browseExcludeDirectory" ||
        method == "search.browseLocalLaunchTarget" ||
        method == "system.browseFileLocksmithTarget" ||
        method == "feedback.pickImageFiles" ||
        method == "feedback.pickMediaFiles" ||
        method == "feedback.submit" ||
        method == "app.exportLogs" ||
        method == "capture.saveHistoryItemAs" ||
        method == "system.pickForegroundWindow" ||
        method == "autoStart.set" ||
        method == "general.updateSettings" ||
        method == "app.restartElevated" ||
        method == "app.restartDemoted" ||
        method == "search.openFileAsAdmin" ||
        method == "system.openFileAsAdmin" ||
        method == "search.openAsAdmin" ||
        method == "system.openAsAdmin") {
        return InteractiveAsyncJobTimeout;
    }
    return DefaultAsyncJobTimeout;
}

std::mutex g_workerPoolMutex;

}  // namespace

struct MessageBridge::WorkerPool {
    struct Completion {
        Completion(int requestId, AsyncResponder callback)
            : id(requestId), responder(std::move(callback)) {}

        int id = 0;
        AsyncResponder responder;
        std::atomic<bool> responded{false};
    };

    struct Job {
        std::string message;
        std::shared_ptr<Completion> completion;
        std::function<void()> internalTask;
        std::chrono::steady_clock::duration timeout = DefaultAsyncJobTimeout;
    };

    struct WorkerState {
        bool active = false;
        bool timedOut = false;
        std::chrono::steady_clock::time_point startedAt{};
        std::chrono::steady_clock::duration timeout = DefaultAsyncJobTimeout;
        std::shared_ptr<Completion> completion;
    };

    std::vector<std::thread> threads;
    std::vector<std::unique_ptr<WorkerState>> workerStates;
    std::thread watchdog;
    std::deque<Job> jobs;
    std::mutex mutex;
    std::condition_variable cv;
    std::condition_variable watchdogCv;
    bool stopping = false;
    bool circuitOpen = false;

    static void respondOnce(const std::shared_ptr<Completion>& completion,
                            std::string response,
                            const char* context) noexcept {
        if (!completion || !completion->responder ||
            completion->responded.exchange(true, std::memory_order_acq_rel)) {
            return;
        }
        try {
            completion->responder(std::move(response));
        } catch (const std::exception& e) {
            LOG_ERROR("异步 IPC 响应回调异常: context={}, error={}", context, e.what());
        } catch (...) {
            LOG_ERROR("异步 IPC 响应回调未知异常: context={}", context);
        }
    }
};

MessageBridge::WorkerPool& MessageBridge::ensureWorkerPool() {
    std::lock_guard guard(g_workerPoolMutex);
    if (m_workerPool) return *m_workerPool;

    auto* pool = new WorkerPool();
    pool->threads.reserve(AsyncWorkerCount);
    pool->workerStates.reserve(AsyncWorkerCount);
    for (size_t i = 0; i < AsyncWorkerCount; ++i) {
        pool->workerStates.push_back(std::make_unique<WorkerPool::WorkerState>());
        auto* workerState = pool->workerStates.back().get();
        pool->threads.emplace_back([pool, workerState]() {
            for (;;) {
                WorkerPool::Job job;
                {
                    std::unique_lock lock(pool->mutex);
                    pool->cv.wait(lock, [pool] { return pool->stopping || !pool->jobs.empty(); });
                    if (pool->jobs.empty()) return;  // stopping 且队列已清空
                    job = std::move(pool->jobs.front());
                    pool->jobs.pop_front();
                    workerState->active = true;
                    workerState->timedOut = false;
                    workerState->startedAt = std::chrono::steady_clock::now();
                    workerState->timeout = job.timeout;
                    workerState->completion = job.completion;
                    pool->watchdogCv.notify_one();
                }
                if (job.internalTask) {
                    try {
                        job.internalTask();
                    } catch (const std::exception& e) {
                        LOG_ERROR("Internal async worker task exception: {}", e.what());
                    } catch (...) {
                        LOG_ERROR("Internal async worker task unknown exception");
                    }
                } else {
                    std::string response = MessageBridge::instance().handleMessage(job.message);
                    WorkerPool::respondOnce(job.completion, std::move(response), "worker");
                }
                {
                    std::lock_guard lock(pool->mutex);
                    workerState->active = false;
                    workerState->timedOut = false;
                    workerState->completion.reset();
                }
                pool->watchdogCv.notify_all();
            }
        });
    }
    pool->watchdog = std::thread([pool]() {
        std::unique_lock lock(pool->mutex);
        auto hasAnyActiveWorker = [pool]() {
            for (const auto& state : pool->workerStates) {
                if (state->active) return true;
            }
            return false;
        };
        while (!pool->stopping) {
            if (!hasAnyActiveWorker() && !pool->circuitOpen) {
                // 空载零唤醒：无在途异步 IPC 任务时深度阻塞，消除每秒空转定时唤醒
                pool->watchdogCv.wait(lock, [&]() {
                    return pool->stopping || pool->circuitOpen || hasAnyActiveWorker();
                });
                if (pool->stopping) break;
            }
            pool->watchdogCv.wait_for(lock, std::chrono::seconds(1),
                                      [pool] { return pool->stopping; });
            if (pool->stopping) break;

            const auto now = std::chrono::steady_clock::now();
            struct TimedOutJob {
                std::shared_ptr<WorkerPool::Completion> completion;
                std::chrono::steady_clock::duration timeout;
            };
            std::vector<TimedOutJob> timedOut;
            size_t stalledWorkers = 0;
            for (const auto& state : pool->workerStates) {
                if (!state->active || now - state->startedAt < state->timeout) continue;
                ++stalledWorkers;
                if (!state->timedOut) {
                    state->timedOut = true;
                    timedOut.push_back({state->completion, state->timeout});
                }
            }

            std::deque<WorkerPool::Job> rejected;
            if (stalledWorkers == pool->workerStates.size()) {
                if (!pool->circuitOpen) {
                    pool->circuitOpen = true;
                    rejected.swap(pool->jobs);
                }
            } else if (pool->circuitOpen) {
                pool->circuitOpen = false;
                LOG_WARN("异步 IPC 熔断器已恢复: availableWorkers={}",
                         pool->workerStates.size() - stalledWorkers);
            }

            lock.unlock();
            for (const auto& job : timedOut) {
                LOG_ERROR("异步 IPC handler 超时: requestId={}, timeoutSeconds={}",
                          job.completion ? job.completion->id : 0,
                          std::chrono::duration_cast<std::chrono::seconds>(job.timeout).count());
                const int id = job.completion ? job.completion->id : 0;
                WorkerPool::respondOnce(
                    job.completion,
                    bridgeErrorResponse(id, -32001, "Async handler timed out"),
                    "watchdog timeout");
            }
            if (!rejected.empty()) {
                LOG_CRITICAL("异步 IPC 所有 worker 均超时，熔断并拒绝排队请求: count={}",
                             rejected.size());
                for (auto& job : rejected) {
                    const int id = job.completion ? job.completion->id : 0;
                    WorkerPool::respondOnce(
                        job.completion,
                        bridgeErrorResponse(id, -32002, "Async bridge circuit is open"),
                        "watchdog circuit breaker");
                }
            }
            lock.lock();
        }
    });
    m_workerPool = pool;
    LOG_DEBUG("异步 IPC 线程池已启动: threads={}", AsyncWorkerCount);
    return *pool;
}

void MessageBridge::shutdownWorkerPool() {
    WorkerPool* pool = nullptr;
    {
        std::lock_guard guard(g_workerPoolMutex);
        pool = m_workerPool;
        m_workerPool = nullptr;
    }
    if (!pool) return;

    std::deque<WorkerPool::Job> abandoned;
    {
        std::lock_guard lock(pool->mutex);
        pool->stopping = true;
        abandoned.swap(pool->jobs);
    }
    pool->cv.notify_all();
    pool->watchdogCv.notify_all();
    if (pool->watchdog.joinable()) pool->watchdog.join();

    // 让仍在排队的请求立刻失败，而不是让前端等到超时。
    for (auto& job : abandoned) {
        const int id = job.completion ? job.completion->id : 0;
        WorkerPool::respondOnce(
            job.completion,
            bridgeErrorResponse(id, -32000, "Bridge is shutting down"),
            "shutdown queue");
    }

    // CRIT-03: 有界排空等待最高 3000ms 让在途工作线程自然完成并 join()；
    // 若在主 UI 线程则泵送已发送跨线程消息与 MainThreadDispatcher 队列防止 AB-BA 死锁，仅当极端超时仍卡死时才降级 detach()。
    constexpr DWORD ShutdownDrainBudgetMs = 3000;
    const bool onUiThread = MainThreadDispatcher::instance().isOwnerThread();
    if (!onUiThread) {
        std::unique_lock lock(pool->mutex);
        pool->watchdogCv.wait_for(
            lock, std::chrono::milliseconds(ShutdownDrainBudgetMs), [pool] {
                return std::none_of(pool->workerStates.begin(), pool->workerStates.end(),
                                    [](const auto& s) { return s->active; });
            });
    }

    const ULONGLONG deadlineTick = GetTickCount64() + ShutdownDrainBudgetMs;
    bool leakedForStalledWorkers = false;
    for (size_t i = 0; i < pool->threads.size(); ++i) {
        auto& thread = pool->threads[i];
        if (!thread.joinable()) continue;

        bool joinedCleanly = false;
        if (onUiThread) {
            MainThreadDispatcher::instance().drain();
            const ULONGLONG nowTick = GetTickCount64();
            const DWORD remainingMs = nowTick < deadlineTick
                ? static_cast<DWORD>(deadlineTick - nowTick)
                : 0;
            if (remainingMs > 0) {
                joinedCleanly = joinWorkerWhilePumpingSentMessages(thread, remainingMs);
            } else {
                HANDLE hThread = static_cast<HANDLE>(thread.native_handle());
                if (!hThread || WaitForSingleObject(hThread, 0) == WAIT_OBJECT_0) {
                    thread.join();
                    joinedCleanly = true;
                } else {
                    thread.detach();
                    joinedCleanly = false;
                }
            }
        } else {
            HANDLE hThread = static_cast<HANDLE>(thread.native_handle());
            const ULONGLONG nowTick = GetTickCount64();
            const DWORD remainingMs = nowTick < deadlineTick
                ? static_cast<DWORD>(deadlineTick - nowTick)
                : 0;
            if (!hThread || WaitForSingleObject(hThread, std::min<DWORD>(remainingMs, 50)) == WAIT_OBJECT_0) {
                thread.join();
                joinedCleanly = true;
            } else {
                thread.detach();
                joinedCleanly = false;
            }
        }

        if (!joinedCleanly) {
            std::shared_ptr<WorkerPool::Completion> activeCompletion;
            {
                std::lock_guard lock(pool->mutex);
                if (pool->workerStates[i]->active) {
                    activeCompletion = pool->workerStates[i]->completion;
                }
            }
            if (activeCompletion) {
                const int id = activeCompletion->id;
                WorkerPool::respondOnce(
                    activeCompletion,
                    bridgeErrorResponse(id, -32000, "Bridge shut down while handler was running"),
                    "shutdown active worker");
            }
            leakedForStalledWorkers = true;
            g_hasQuarantinedHandlers.store(true, std::memory_order_release);
        }
    }

    if (leakedForStalledWorkers) {
        LOG_CRITICAL("异步 IPC 关闭时仍有 handler 卡住；已脱离线程并保留池状态以避免 join 死锁/UAF");
    } else {
        delete pool;
        LOG_DEBUG("异步 IPC 线程池已关闭");
    }
}

void MessageBridge::markMethodAsync(const std::string& method) {
    {
        std::unique_lock lock(m_mutex);
        m_asyncMethods.insert(method);
    }
    ensureWorkerPool();
    LOG_DEBUG("IPC 方法已标记为异步执行: {}", method);
}

void MessageBridge::handleMessageAsync(const std::string& messageJson, AsyncResponder responder) {
    if (!responder) return;

    const size_t maxBytes = resolveBridgeMessageSizeLimit(messageJson);
    if (messageJson.size() > maxBytes) {
        const int rejectedId = extractFallbackRequestId(messageJson);
        LOG_WARN("拒绝过大的异步 IPC 消息: {} bytes", messageJson.size());
        responder(bridgeErrorResponse(rejectedId, -32600, "Request exceeds size limit"));
        return;
    }

    int id = 0;
    bool runAsync = false;
    std::string method;
    if (tryFastExtractJsonRpcHeader(messageJson, id, method)) {
        std::shared_lock lock(m_mutex);
        runAsync = m_asyncMethods.find(method) != m_asyncMethods.end();
    } else {
        try {
            auto request = json::parse(messageJson);
            id = request.value("id", 0);
            method = request.value("method", "");
            std::shared_lock lock(m_mutex);
            runAsync = m_asyncMethods.find(method) != m_asyncMethods.end();
        } catch (...) {
            // 解析失败时交给同步路径，由它统一产出格式正确的错误响应。
            runAsync = false;
        }
    }

    if (!runAsync) {
        responder(handleMessage(messageJson));
        return;
    }

    auto& pool = ensureWorkerPool();
    auto completion = std::make_shared<WorkerPool::Completion>(id, std::move(responder));
    std::shared_ptr<WorkerPool::Completion> rejected;
    std::shared_ptr<WorkerPool::Completion> evicted;
    std::string rejectionMessage;
    {
        std::lock_guard lock(pool.mutex);
        if (pool.stopping) {
            rejected = completion;
            rejectionMessage = "Bridge is shutting down";
        } else if (pool.circuitOpen) {
            rejected = completion;
            rejectionMessage = "Async bridge circuit is open";
        } else {
            if (pool.jobs.size() >= MaxQueuedAsyncJobs) {
                evicted = std::move(pool.jobs.front().completion);
                pool.jobs.pop_front();
            }
            const auto timeout = asyncJobTimeoutForMethod(method);
            pool.jobs.push_back(WorkerPool::Job{messageJson, completion, {}, timeout});
        }
    }
    if (rejected) {
        WorkerPool::respondOnce(
            rejected,
            bridgeErrorResponse(id, pool.stopping ? -32000 : -32002, rejectionMessage),
            "enqueue rejected");
        return;
    }
    pool.cv.notify_one();

    if (evicted) {
        LOG_WARN("异步 IPC 队列过载, 丢弃最旧的待处理请求");
        WorkerPool::respondOnce(
            evicted,
            bridgeErrorResponse(evicted->id, -32000,
                                "Request dropped: bridge queue overloaded"),
            "queue eviction");
    }
}

bool MessageBridge::hasHandler(const std::string& method) const {
    std::shared_lock lock(m_mutex);
    auto it = m_handlers.find(method);
    if (it == m_handlers.end()) return false;
    std::lock_guard slotLock(it->second->mutex);
    return it->second->accepting &&
           (static_cast<bool>(it->second->handler) || static_cast<bool>(it->second->rawHandler));
}

json MessageBridge::invokeHandler(const std::string& method, const json& params) {
    std::shared_ptr<HandlerSlot> slot;
    {
        std::shared_lock lock(m_mutex);
        auto it = m_handlers.find(method);
        if (it != m_handlers.end()) slot = it->second;
    }
    if (!slot) return {{"error", "handler not found"}};
    bool useRawHandler = false;
    {
        std::lock_guard slotLock(slot->mutex);
        if (!slot->accepting || (!slot->handler && !slot->rawHandler)) {
            return {{"error", "handler not accepting"}};
        }
        ++slot->activeCalls;
        useRawHandler = static_cast<bool>(slot->rawHandler);
    }
    json result;
    try {
        if (useRawHandler) {
            const std::string raw = slot->rawHandler(params);
            result = raw.empty() ? json(nullptr) : json::parse(raw);
        } else {
            result = slot->handler(params);
            if (result.is_object() && result.size() == 1 &&
                result.contains("__raw_json_result") &&
                result["__raw_json_result"].is_string()) {
                result = json::parse(result["__raw_json_result"].get_ref<const std::string&>());
            }
        }
    } catch (const std::exception& e) {
        std::lock_guard slotLock(slot->mutex);
        if (--slot->activeCalls == 0) slot->idle.notify_all();
        return {{"error", e.what()}};
    } catch (...) {
        std::lock_guard slotLock(slot->mutex);
        if (--slot->activeCalls == 0) slot->idle.notify_all();
        return {{"error", "unknown error"}};
    }
    {
        std::lock_guard slotLock(slot->mutex);
        if (--slot->activeCalls == 0) slot->idle.notify_all();
    }
    return result;
}

void MessageBridge::registerEventPusher(const std::string& name, EventPusher pusher) {
    std::unique_lock lock(m_mutex);
    if (pusher) {
        m_eventPushers[name] = std::move(pusher);
        LOG_DEBUG("事件推送器已设置");
    } else {
        m_eventPushers.erase(name);
    }
}

void MessageBridge::unregisterEventPusher(const std::string& name) {
    std::unique_lock lock(m_mutex);
    m_eventPushers.erase(name);
}

void MessageBridge::clearHandlers() {
    // Stop async dispatch first: queued jobs look their handler up at execution
    // time, so draining them before clearing m_handlers avoids spurious
    // "method not found" responses during shutdown.
    shutdownWorkerPool();

    // std::function destructors may release objects whose cleanup re-enters the
    // bridge. Move callbacks out while locked, then destroy them without
    // holding m_mutex to avoid shutdown deadlocks.
    std::vector<std::shared_ptr<HandlerSlot>> handlers;
    std::unordered_map<std::string, EventPusher> pushers;
    {
        std::unique_lock lock(m_mutex);
        handlers.reserve(m_handlers.size());
        for (auto& [_, slot] : m_handlers) handlers.push_back(std::move(slot));
        m_handlers.clear();
        m_asyncMethods.clear();
        pushers.swap(m_eventPushers);
    }
    pushers.clear();
    retireSlots(std::move(handlers), true);
    LOG_INFO("IPC 处理器与事件推送器已清空");
}

void MessageBridge::pushEvent(const std::string& eventName, const json& data) {
    std::vector<EventPusher> pushers;
    {
        std::shared_lock lock(m_mutex);
        pushers.reserve(m_eventPushers.size());
        for (const auto& [_, p] : m_eventPushers) {
            if (p) pushers.push_back(p);
        }
    }
    for (const auto& pusher : pushers) {
        try {
            pusher(eventName, data);
        } catch (...) {
        }
    }
    LOG_TRACE("推送事件到前端: event={}", eventName);
}

namespace bridge_detail {

bool isCoreBuiltinPlugin(const std::string& id) {
    return id == "gesture" || id == "capture" || id == "search" ||
           id == "keycast" || id == "dialogenhancer" || id == "dialog_enhancer" ||
           id == "spotlight" || id == "clipboard" || id == "remote_boost" || id == "remote" ||
           id == "text_expander" || id == "textexpander" ||
           id == "picasa_viewer" || id == "picasaviewer" ||
           id == "window_manager" || id == "windowmanager" ||
           id == "keyboard_remapper" || id == "keyboardremapper" ||
           id == "file_locksmith" || id == "filelocksmith" ||
           id == "quick_look" || id == "quicklook" ||
           id == "todo" || id == "todo_list" || id == "todolist";
}

void syncFullscreenRuntimeState() {
    HWND fg = GetForegroundWindow();
    const bool gestureBypassEnabled =
        ConfigManager::instance().get<bool>("/gesture/autoBypassFullscreen", true);
    const bool suspendHotkeys =
        fg && WinUtils::shouldSuspendHotkeysForWindow(fg);
    const bool suspendGestures =
        gestureBypassEnabled && fg && WinUtils::shouldSuspendGesturesForWindow(fg);

    auto& hotkeyMgr = HotkeyManager::instance();
    if (hotkeyMgr.isFullscreenSuspended() != suspendHotkeys) {
        hotkeyMgr.setFullscreenSuspended(suspendHotkeys);
    }

    auto& mouseHook = MouseHook::instance();
    if (mouseHook.isFullscreenSuspended() != suspendGestures) {
        mouseHook.setFullscreenSuspended(suspendGestures);
        if (suspendGestures) {
            EventBus::instance().publish(CancelTransientUiEvent{});
        }
    }
}

}  // namespace bridge_detail

namespace {

void releasePluginResourcesAndTrim() {
    tools3000::core::WinUtils::trimWorkingSet();
}

}  // namespace

using bridge_detail::isCoreBuiltinPlugin;
using bridge_detail::getCachedAutoStart;
using bridge_detail::getPicasaViewerExePath;
using bridge_detail::isSafePicasaViewerBinary;
using bridge_detail::getConfiguredPicasaViewerEnabled;
using bridge_detail::reconcilePicasaViewerEnabledFromRegistry;
using bridge_detail::buildPicasaViewerStatusJson;
using bridge_detail::applyPicasaViewerEnabledState;

void MessageBridge::registerBuiltinHandlers() {
    for (const char* method : {
             "plugins.setEnabled",
             "plugins.getAll",
             "app.restart",
             "app.restartElevated",
             "app.restartDemoted",
             "app.installUpdate",
             "general.getSettings",
             "general.updateSettings",
             "general.getPrivacyPingPreview",
             "autoStart.set",
             "config.export",
             "config.import",
             "config.reset",
             "backup.browseDirectory",
             "backup.getSettings",
             "backup.saveSettings",
             "backup.testConnection",
             "backup.backupNow",
             "backup.listSnapshots",
             "backup.inspectRemoteSnapshot",
             "backup.restoreSnapshot",
             "backup.chooseLocalExportPath",
             "backup.chooseLocalImportFile",
             "backup.inspectLocalFile",
             "backup.exportLocalPackage",
             "backup.importLocalPackage",
             "capture.browseDirectory",
             "window.getOpenWindows",
             "window.startScreenPick",
             "window.cancelScreenPick",
             "system.getProcessIcons",
             "picasaViewer.getStatus",
             "picasaViewer.updateSettings",
             "picasaViewer.associateAll",
             "picasaViewer.unassociateAll",
             "picasaViewer.openFormatConfig",
             "picasaViewer.openDefaultApps",
             "picasaViewer.launchViewer",
             "windowManager.getSettings",
             "windowManager.updateSettings",
             "windowManager.execAction",
             "windowManager.getMonitors",
             "windowManager.getVirtualDesktops",
             "windowManager.captureWorkspace",
             "windowManager.startWorkspaceCapture",
             "windowManager.createWorkspaceShortcut",
             "windowManager.auditBindings",
             "windowManager.cleanStaleBindings",
             "windowManager.previewBorderStyle",
             "windowManager.importPowerToysLayouts",
             "windowManager.getRuntimeStats",
             "windowManager.browseFolder",
             "windowManager.browseExecutable",
             "search.browseFolder",
             "search.browseLocalLaunchTarget",
             "general.getFileManagerConfig",
             "general.updateFileManagerConfig",
             "general.browseFileManagerExe",
             "general.testFileManager",
             "keyboardRemapper.updateSettings",
             "keyboardRemapper.applyPreset",
             "keyboardRemapper.testLaunchProgram",
             "keyboardRemapper.browseProgram",
         }) {
        markMethodAsync(method);
    }

    // 后台异步预热开机自启状态原子缓存：投递至受管 WorkerPool 执行，杜绝裸 detach 线程逃逸生命周期管控
    static std::once_flag s_warmupOnce;
    std::call_once(s_warmupOnce, [this]() {
        auto& pool = ensureWorkerPool();
        bool enqueued = false;
        {
            std::lock_guard lock(pool.mutex);
            if (!pool.stopping) {
                WorkerPool::Job warmupJob;
                warmupJob.internalTask = []() { getCachedAutoStart(true); };
                warmupJob.timeout = DefaultAsyncJobTimeout;
                pool.jobs.push_back(std::move(warmupJob));
                enqueued = true;
            }
        }
        if (enqueued) {
            pool.cv.notify_one();
        }
    });

    registerHandler("plugins.getAll", [](const json&) -> json {
        auto statuses = PluginManager::instance().getPluginStatuses();
        json plugins = json::array();
        std::unordered_set<std::string> existingIds;
        for (const auto& plugin : statuses) {
            existingIds.insert(plugin.id);
            const bool isExt = !isCoreBuiltinPlugin(plugin.id);
            plugins.push_back({
                {"id", plugin.id},
                {"name", plugin.name},
                {"version", plugin.version},
                {"fileName", plugin.fileName},
                {"abiVersion", plugin.abiVersion},
                {"capabilities", plugin.capabilities},
                {"permissions", plugin.permissions},
                {"executionModel", plugin.executionModel},
                {"enabled", plugin.enabled},
                {"active", plugin.active},
                {"restartRequired", plugin.restartRequired},
                {"state", plugin.state},
                {"error", plugin.error},
                {"isExtension", isExt}
            });
        }

        // 内置核心模块：鼠标演示与特效 (spotlight)
        const bool spotlightEnabled = ConfigManager::instance().has("/plugins/spotlight/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/spotlight/enabled", true)
            : ConfigManager::instance().get<bool>("/spotlight/enabled", true);
        plugins.push_back({
            {"id", "spotlight"},
            {"name", "鼠标演示与特效"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"spotlight", "click-ripple", "mouse-trail"}},
            {"permissions", {"low-level-mouse-hook", "direct2d-overlay"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", spotlightEnabled},
            {"active", spotlightEnabled},
            {"restartRequired", false},
            {"state", spotlightEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("spotlight");

        // 内置核心模块：远程协助增强 (remote_boost)
        const auto remoteSettings = tools3000::core::RemoteMasterEngine::instance().getSettings();
        const bool remoteEnabled = ConfigManager::instance().has("/plugins/remote_boost/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/remote_boost/enabled", remoteSettings.enabled)
            : (ConfigManager::instance().has("/plugins/remote/enabled")
                ? ConfigManager::instance().get<bool>("/plugins/remote/enabled", remoteSettings.enabled)
                : remoteSettings.enabled);
        plugins.push_back({
            {"id", "remote_boost"},
            {"name", "远程协助增强"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"remote-tunnel", "hotkey-passthrough", "ime-sanitizer"}},
            {"permissions", {"low-level-keyboard-hook", "window-event-hook", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", remoteEnabled},
            {"active", remoteEnabled},
            {"restartRequired", false},
            {"state", remoteEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("remote_boost");

        // 内置独立模块：Picasa 图片查看器 (Rust 复刻轻量版，默认关闭，开启自动关联全部支持图片格式)
        reconcilePicasaViewerEnabledFromRegistry();
        const auto picasaExePath = getPicasaViewerExePath();
        const bool picasaInstalled = isSafePicasaViewerBinary(picasaExePath);
        const bool picasaEnabled = picasaInstalled && getConfiguredPicasaViewerEnabled();
        plugins.push_back({
            {"id", "picasa_viewer"},
            {"name", "Picasa 图片查看器"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000_Picasa_Viewer.exe"},
            {"abiVersion", 1},
            {"capabilities", {"image-viewer", "file-associations", "slideshow", "high-dpi-d2d"}},
            {"permissions", {"hkcu-file-associations"}},
            {"executionModel", "standalone-rust-process"},
            {"enabled", picasaEnabled},
            {"active", picasaEnabled},
            {"restartRequired", false},
            {"state", !picasaInstalled ? "unavailable" : (picasaEnabled ? "running" : "disabled")},
            {"error", picasaInstalled ? "" : "Tools3000_Picasa_Viewer.exe not found"},
            {"isExtension", false}
        });
        existingIds.insert("picasa_viewer");

        // 内置核心模块：持久化剪贴板历史 (clipboard，Rust 持久化内核 + Win32 事件监听)
        const bool clipboardEnabled = ConfigManager::instance().has("/plugins/clipboard/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/clipboard/enabled", true)
            : ConfigManager::instance().get<bool>("/clipboard/enabled", true);
        plugins.push_back({
            {"id", "clipboard"},
            {"name", "剪贴板历史"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"persistent-history", "instant-search", "image-dedup", "privacy-filter"}},
            {"permissions", {"clipboard-listener", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", clipboardEnabled},
            {"active", clipboardEnabled},
            {"restartRequired", false},
            {"state", clipboardEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("clipboard");

        // 内置一级模块：系统级文本扩展器 (text_expander，默认开启，关闭时零钩子零内存)
        const bool textExpanderEnabled = ConfigManager::instance().has("/plugins/text_expander/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/text_expander/enabled", true)
            : ConfigManager::instance().get<bool>("/textExpander/enabled", true);
        plugins.push_back({
            {"id", "text_expander"},
            {"name", "Text Expander"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"phrase-expansion", "dynamic-macros", "privacy-guard", "zero-idle-when-off"}},
            {"permissions", {"keyboard-hook", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", textExpanderEnabled},
            {"active", textExpanderEnabled},
            {"restartRequired", false},
            {"state", textExpanderEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("text_expander");

        // 内置零常驻模块：文件占用解锁 (file_locksmith，模块启用态独立于资源管理器右键菜单开关，0 后台常驻内存)
        bool locksmithShiftOnly = false;
        const bool locksmithMenuRegistered =
            FileLocksmithEngine::isExplorerContextMenuRegistered(&locksmithShiftOnly);
        const auto& locksmithCfg = ConfigManager::instance();
        const bool locksmithEnabled = locksmithCfg.has("/plugins/file_locksmith/enabled")
            ? locksmithCfg.get<bool>("/plugins/file_locksmith/enabled", false)
            : (locksmithCfg.has("/general/shellMenuLocksmithEnabled")
                ? locksmithCfg.get<bool>("/general/shellMenuLocksmithEnabled", false)
                : locksmithMenuRegistered);
        plugins.push_back({
            {"id", "file_locksmith"},
            {"name", "文件占用解锁"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"context-menu", "lock-inspector", "safe-unlock", "zero-resident"}},
            {"permissions", {"hkcu-context-menu"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", locksmithEnabled},
            {"active", locksmithEnabled},
            {"restartRequired", false},
            {"state", locksmithEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("file_locksmith");

        // 内置核心模块：空格快速预览 (quick_look，默认关闭，关闭后底层钩子 0ms 原生放行空格键，与第三方预览工具零冲突)
        const bool quickLookEnabled = ConfigManager::instance().has("/plugins/quick_look/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/quick_look/enabled", false)
            : ConfigManager::instance().get<bool>("/quicklook/enabled", false);
        plugins.push_back({
            {"id", "quick_look"},
            {"name", "空格快速预览"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"spacebar-preview", "file-preview", "zero-idle-when-off"}},
            {"permissions", {"low-level-keyboard-hook"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", quickLookEnabled},
            {"active", quickLookEnabled},
            {"restartRequired", false},
            {"state", quickLookEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("quick_look");

        // 内置独立模块：纯 Rust 窗口管理套件 (window_manager，出厂默认关闭，0 进程 0 占用)
        // 注意：active 表示模块在本次运行中已启用并激活可进入设置配置；子进程是否按需拉起由
        // windowManager.getSettings().running 单独表达，避免总开关开启但子功能全关时隐藏设置页形成死锁。
        const bool wkInstalled = WindowKitController::instance().isBinaryInstalled();
        const bool wkEnabled = wkInstalled && (ConfigManager::instance().has("/plugins/window_manager/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/window_manager/enabled", false)
            : ConfigManager::instance().get<bool>("/windowManager/enabled", false));
        plugins.push_back({
            {"id", "window_manager"},
            {"name", "窗口管理"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000_WindowKit.exe"},
            {"abiVersion", 1},
            {"capabilities", {"snap-zones", "workspaces", "quick-switch", "always-on-top", "opacity", "alt-drag", "focus-border", "multi-monitor"}},
            {"permissions", {"window-management", "low-level-hooks-on-demand"}},
            {"executionModel", "standalone-rust-process"},
            {"enabled", wkEnabled},
            {"active", wkEnabled},
            {"restartRequired", false},
            {"state", !wkInstalled ? "unavailable" : (wkEnabled ? "running" : "disabled")},
            {"error", wkInstalled ? "" : "Tools3000_WindowKit.exe not found"},
            {"isExtension", false}
        });
        existingIds.insert("window_manager");

        // 内置核心模块：统一键盘映射与分应用改键 (纯 Rust 零分配状态机，默认关闭 <1ns 短路)
        const bool keyboardRemapperEnabled = ConfigManager::instance().has("/plugins/keyboard_remapper/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/keyboard_remapper/enabled", false)
            : ConfigManager::instance().get<bool>("/keyboardRemapper/enabled", false);
        plugins.push_back({
            {"id", "keyboard_remapper"},
            {"name", "键盘映射"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"key-remap", "shortcut-remap", "program-launcher", "caps-leader-layer", "per-app-remap", "zero-idle-when-off"}},
            {"permissions", {"low-level-keyboard-hook", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", keyboardRemapperEnabled},
            {"active", keyboardRemapperEnabled},
            {"restartRequired", false},
            {"state", keyboardRemapperEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("keyboard_remapper");

        // 内置核心模块：待办清单 (todo，纯 Rust WAL 本地事务引擎 + Microsoft To Do 无损导入，默认开启)
        const bool todoEnabled = ConfigManager::instance().has("/plugins/todo/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)
            : ConfigManager::instance().get<bool>("/todo/enabled", true);
        plugins.push_back({
            {"id", "todo"},
            {"name", "待办清单"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000_GpuiHost.exe"},
            {"abiVersion", 1},
            {"capabilities", {"my-day", "smart-lists", "recurrence", "microsoft-todo-import", "local-wal"}},
            {"permissions", {"local-storage", "global-hotkey"}},
            {"executionModel", "standalone-rust-process"},
            {"enabled", todoEnabled},
            {"active", todoEnabled},
            {"restartRequired", false},
            {"state", todoEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("todo");
        return plugins;
    });

    registerHandler("plugins.setEnabled", [](const json& params) -> json {
        if (!params.is_object() || !params.contains("id") || !params["id"].is_string() ||
            !params.contains("enabled") || !params["enabled"].is_boolean()) {
            return {{"success", false}, {"error", "id and enabled are required"}};
        }
        const std::string id = params["id"].get<std::string>();
        const bool enabled = params["enabled"].get<bool>();

        if (id == "spotlight") {
            ConfigManager::instance().set<bool>("/spotlight/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/spotlight/enabled", enabled);
            EventBus::instance().publish(SpotlightStateChangedEvent{enabled});
            MessageBridge::instance().pushEvent("spotlight:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "spotlight"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "clipboard") {
            ConfigManager::instance().set<bool>("/clipboard/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/clipboard/enabled", enabled);
            EventBus::instance().publish(ClipboardStateChangedEvent{enabled});
            MessageBridge::instance().pushEvent("clipboard:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "clipboard"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "quick_look" || id == "quicklook") {
            ConfigManager::instance().set<bool>("/quicklook/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/quick_look/enabled", enabled);
            EventBus::instance().publish(QuickLookStateChangedEvent{enabled});
            MessageBridge::instance().pushEvent("quicklook:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "quick_look"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "text_expander" || id == "textexpander") {
            ConfigManager::instance().set<bool>("/textExpander/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/text_expander/enabled", enabled);
            if (MessageBridge::instance().hasHandler("textExpander.updateSettings")) {
                MessageBridge::instance().invokeHandler("textExpander.updateSettings", {{"enabled", enabled}});
            } else {
                MessageBridge::instance().pushEvent("textExpander:stateChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "text_expander"}, {"enabled", enabled}});
            }
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "window_manager" || id == "windowmanager") {
            std::string error;
            const bool success = WindowKitController::instance().setMasterEnabled(enabled, error);
            if (success) {
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", false},
                {"error", error}
            };
        }

        if (id == "keyboard_remapper" || id == "keyboardremapper") {
            ConfigManager::instance().set<bool>("/keyboardRemapper/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/keyboard_remapper/enabled", enabled);
            if (MessageBridge::instance().hasHandler("keyboardRemapper.updateSettings")) {
                MessageBridge::instance().invokeHandler("keyboardRemapper.updateSettings", {{"enabled", enabled}});
            } else {
                MessageBridge::instance().pushEvent("keyboardRemapper:stateChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "keyboard_remapper"}, {"enabled", enabled}});
            }
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "todo" || id == "todo_list" || id == "todolist") {
            ConfigManager::instance().set<bool>("/todo/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/todo/enabled", enabled);
            MessageBridge::instance().pushEvent("todo:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "todo"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "remote_boost" || id == "remote") {
            auto s = tools3000::core::RemoteMasterEngine::instance().getSettings();
            s.enabled = enabled;
            tools3000::core::RemoteMasterEngine::instance().updateSettings(s);
            ConfigManager::instance().set<bool>("/plugins/remote_boost/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/remote/enabled", enabled);
            MessageBridge::instance().pushEvent("remote:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "remote_boost"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "file_locksmith" || id == "filelocksmith") {
            auto& cfg = ConfigManager::instance();
            bool regShiftOnly = false;
            const bool wasRegistered = FileLocksmithEngine::isExplorerContextMenuRegistered(&regShiftOnly);
            const bool shiftOnly = wasRegistered
                ? regShiftOnly
                : cfg.get<bool>("/general/shellMenuShiftOnly", true);
            cfg.set<bool>("/general/shellMenuLocksmithEnabled", enabled);
            cfg.set<bool>("/plugins/file_locksmith/enabled", enabled);
            const std::wstring verbLabel = tools3000::core::trW(
                L"使用 Tools3000 查看文件占用/解锁",
                L"Inspect File Locks with Tools3000");
            const bool ok = FileLocksmithEngine::syncExplorerContextMenu(
                enabled, shiftOnly, WinUtils::getExePath().wstring(), verbLabel);
            if (ok) {
                MessageBridge::instance().pushEvent("fileLocksmith:stateChanged", {
                    {"enabled", enabled},
                    {"shiftOnly", shiftOnly}
                });
                MessageBridge::instance().pushEvent("plugins:changed", {
                    {"id", "file_locksmith"},
                    {"enabled", enabled}
                });
            }
            return {{"success", ok}, {"restartRequired", false}};
        }

        if (id == "picasa_viewer" || id == "picasaviewer") {
            std::string error;
            const bool success = applyPicasaViewerEnabledState(enabled, error);
            if (success) {
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", false},
                {"error", error},
                {"status", buildPicasaViewerStatusJson()}
            };
        }

        if (id == "dialogenhancer" || id == "dialog_enhancer") {
            const std::string normalizedId = "dialogenhancer";
            ConfigManager::instance().set<bool>("/dialog/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/dialogenhancer/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/dialog_enhancer/enabled", enabled);

            if (MessageBridge::instance().hasHandler("dialog.updateConfig")) {
                MessageBridge::instance().invokeHandler("dialog.updateConfig", {{"enabled", enabled}});
            } else {
                auto& cfg = ConfigManager::instance();
                const bool quickSwitchOn = enabled && cfg.get<bool>("/dialog/quickSwitch", true);
                const bool inlineSearchOn = enabled && cfg.get<bool>("/dialog/inlineSearchEnabled", true);
                HotkeyManager::instance().setHotkeyFeatureEnabled("Dialog Quick Jump", quickSwitchOn);
                HotkeyManager::instance().setHotkeyFeatureEnabled("Dialog Inline Search", inlineSearchOn);
            }

            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                normalizedId, enabled, restartRequired, error);
            if (success) {
                MessageBridge::instance().pushEvent("dialog:configChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", normalizedId}, {"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", normalizedId}, {"enabled", enabled}});
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "keycast") {
            ConfigManager::instance().set<bool>("/keycast/enabled", enabled);
            ConfigManager::instance().set<bool>("/general/keycastEnabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/keycast/enabled", enabled);

            if (MessageBridge::instance().hasHandler("keycast.updateSettings")) {
                MessageBridge::instance().invokeHandler("keycast.updateSettings", {{"enabled", enabled}});
            }
            HotkeyManager::instance().setHotkeyFeatureEnabled("Toggle Keycast", enabled);

            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                id, enabled, restartRequired, error);
            if (success) {
                MessageBridge::instance().pushEvent("keycast:configChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "keycast"}, {"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "keycast"}, {"enabled", enabled}});
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "gesture") {
            ConfigManager::instance().set<bool>("/gesture/enabled", enabled);
            ConfigManager::instance().set<bool>("/gesture/paused", false);
            ConfigManager::instance().set<bool>("/plugins/gesture/enabled", enabled);
            if (MessageBridge::instance().hasHandler("gesture.updateSettings")) {
                MessageBridge::instance().invokeHandler("gesture.updateSettings", {
                    {"enabled", enabled},
                    {"moduleToggle", true}
                });
            }
            // 主功能开关关闭时同步物理卸下并从快捷键一览表隐藏「暂停鼠标手势」；
            // 仅绑定主开关，绝不与「临时暂停手势」挂钩，防止用户按暂停热键后无法再按一次恢复。
            HotkeyManager::instance().setHotkeyFeatureEnabled("Pause Gestures", enabled);
            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                id, enabled, restartRequired, error);
            if (success) {
                MessageBridge::instance().pushEvent("gesture.stateChanged", {{"enabled", enabled}, {"paused", false}, {"active", enabled}});
                MessageBridge::instance().pushEvent("gesture:stateChanged", {{"enabled", enabled}, {"paused", false}, {"active", enabled}});
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "gesture"}, {"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "gesture"}, {"enabled", enabled}});
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "search") {
            ConfigManager::instance().set<bool>("/search/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/search/enabled", enabled);
            HotkeyManager::instance().setHotkeyFeatureEnabled("Toggle Search", enabled);
            HotkeyManager::instance().setHotkeyFeatureEnabled("Search In Current Folder", enabled);
            HotkeyManager::instance().setHotkeyFeatureEnabled("Takeover Win+S Search", enabled);
            EventBus::instance().publish(SearchStateChangedEvent{enabled});
            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                id, enabled, restartRequired, error);
            MessageBridge::instance().pushEvent("search:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "search"}, {"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "search"}, {"enabled", enabled}});
            if (success) {
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "capture") {
            static const std::vector<std::string> kCaptureFeatureHotkeys = {
                "Screenshot",
                "Repeat Last Capture",
                "Delayed Capture",
                "Quick Fullscreen Capture",
                "Quick Window Capture",
                "Quick Pin Capture",
                "Quick Copy Capture",
                "Quick OCR Capture",
                "Quick Translate Capture",
                "Record",
                "Quick Fullscreen Record",
                "Record Pause",
                "Record Snapshot",
                "OCR",
                "Pin Toggle",
                "Pin Paste",
                "Pin Undo Close",
                "Pin Hide All",
                "Pin Arrange",
                "Mute System Audio",
                "Mute Microphone",
                "Translate Selection",
            };
            HotkeyManager::instance().setHotkeysFeatureEnabled(kCaptureFeatureHotkeys, enabled);
        }

        bool restartRequired = false;
        std::string error;
        const bool success = PluginManager::instance().setPluginEnabled(
            id, enabled, restartRequired, error);
        if (success) {
            if (id == "capture") {
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "capture"}, {"enabled", enabled}});
            }
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", id}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
        }
        return {
            {"success", success},
            {"restartRequired", restartRequired},
            {"error", error}
        };
    });


    // 分领域内置 IPC 处理器注册（配置/通用/热键、云备份/语言包、系统/窗口/Picasa、系统交互）
    bridge_detail::registerConfigHandlers(*this);
    bridge_detail::registerBackupHandlers(*this);
    bridge_detail::registerSystemHandlers(*this);
    registerSystemInteractionHandlers(*this);

    LOG_INFO("内置核心 IPC 处理器注册完成（含性能监控、配置管理、系统信息、窗口枚举）");
}

}  // namespace tools3000::core
