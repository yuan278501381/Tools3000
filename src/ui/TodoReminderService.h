#pragma once

#include <atomic>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::ui {

struct TodoDueReminder {
    std::string taskId;
    std::string listId;
    std::string title;
    std::string dueDate;
    std::string reminderAt;
    std::string assignee;
    int64_t fireEpochMs = 0;
};

/// 零轮询后台待办提醒守护服务：
///   - 监听 %LOCALAPPDATA%\Tools3000\todo 目录变更，平时无提醒时完全休眠 (0% CPU / 0 I/O)；
///   - 有待触发提醒时按 (earliestReminderMs - now) 精确休眠到点唤醒，关闭 To Do 窗口照样准点弹出。
class TodoReminderService {
public:
    using ReminderCallback = std::function<void(const TodoDueReminder&)>;

    static TodoReminderService& instance();

    void start(ReminderCallback callback);
    void shutdown();

    /// 纯静态解析入口（便于单元测试与无窗口后台扫描）：
    /// 解析 todo.db.json + todo.wal.jsonl，返回所有 <= nowMs 且未确认的到期提醒，
    /// 并通过 outNextFutureMs 返回下一次最近未来提醒的时间戳（无未来提醒时为 0）。
    static std::vector<TodoDueReminder> scanDueReminders(
        const std::filesystem::path& dataDir,
        int64_t nowMs,
        int64_t* outNextFutureMs = nullptr);

    /// 解析本地 "YYYY-MM-DD HH:MM[:SS]" 或 RFC3339 提醒时间为 Unix 毫秒；失败返回 0。
    static int64_t parseReminderEpochMs(const std::string& raw);

    static std::filesystem::path defaultTodoDataDir();

private:
    TodoReminderService() = default;
    ~TodoReminderService();
    TodoReminderService(const TodoReminderService&) = delete;
    TodoReminderService& operator=(const TodoReminderService&) = delete;

    void workerLoop();

    std::mutex m_mutex;
    ReminderCallback m_callback;
    std::atomic<bool> m_running{false};
    void* m_stopEvent = nullptr;
    std::thread m_worker;
    std::unordered_map<std::string, std::string> m_firedTaskReminder;
};

namespace todo_host {

/// 异步 STA 原生文件多选对话框（返回 UTF-8 路径列表；用户取消时 canceled=true）
nlohmann::json browseAttachmentFiles();

/// 异步 STA 原生单张壁纸图片选择对话框
nlohmann::json browseThemeImageFile();

/// 从系统剪贴板读取复制的文件 (CF_HDROP) 或截图位图 (CF_DIB/CF_BITMAP -> WIC 编码保存 PNG 到托管目录)
nlohmann::json saveClipboardToTodoAttachment(const std::filesystem::path& attachmentsDir);

/// 生成临时 HTML 打印文件并通过系统默认浏览器打开打印预览
nlohmann::json printHtmlDocument(const std::string& htmlUtf8);

/// 通过系统默认邮件客户端打开 mailto:（超长时自动复制到剪贴板避免截断）
nlohmann::json openMailtoList(const std::string& subjectUtf8, const std::string& bodyUtf8);

/// 在「开始菜单\程序\Tools3000」或桌面创建直达指定待办清单的原生 .lnk 快捷方式并高亮定位
nlohmann::json createListShortcut(
    const std::string& listId,
    const std::string& listName,
    bool createOnDesktop,
    bool revealInExplorer);

}  // namespace todo_host

}  // namespace tools3000::ui
