#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EventBus — 进程内事件总线
//
// 设计目标:
//   1. 类型安全的发布/订阅模式，解耦模块间通信
//   2. 支持同步事件分发（直接回调）与异步事件分发（投递到消息队列）
//   3. 订阅 ID 管理，支持安全取消订阅
//   4. 零运行时开销的事件注册（constexpr 事件 ID）
//   5. 线程安全：所有方法可从任意线程调用
//
// 使用示例:
//   // 订阅
//   auto id = EventBus::instance().subscribe<ScreenshotCompletedEvent>(
//       [](const ScreenshotCompletedEvent& e) {
//           LOG_INFO("截图完成: {}x{}", e.width, e.height);
//       });
//
//   // 发布
//   EventBus::instance().publish(ScreenshotCompletedEvent{800, 600, "/path/to/file"});
//
//   // 取消订阅
//   EventBus::instance().unsubscribe(id);
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_EVENTS_EVENTBUS_H
#define TOOLS3000_CORE_EVENTS_EVENTBUS_H

#include "core/utils/Export.h"
#include "core/logger/Logger.h"

#include <windows.h>
#include <algorithm>
#include <any>
#include <atomic>
#include <condition_variable>
#include <filesystem>
#include <functional>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <typeindex>
#include <unordered_map>
#include <vector>

namespace tools3000::core {

/// 订阅 ID，用于取消订阅
using SubscriptionId = uint64_t;

// ─────────────────────────────────────────────────────────────────────────────
// 事件类型定义
// ─────────────────────────────────────────────────────────────────────────────

/// 截图完成事件
struct ScreenshotCompletedEvent {
    int width = 0;
    int height = 0;
    std::string filePath;
    bool copiedToClipboard = false;
};

/// 手势识别完成事件
struct GestureRecognizedEvent {
    std::string gestureCode;   // 方向编码 (如 "L-U-R")
    std::string actionName;    // 匹配到的动作名称
    std::string profileName;   // 使用的 Profile
    bool executed = false;     // 是否成功执行
};

/// 录屏状态变化事件
struct RecordingStateChangedEvent {
    int state = 0;       // 0=Idle, 1=Recording, 2=Paused
    int frameCount = 0;
    int droppedFrameCount = 0;
    double durationSec = 0.0;
    std::string outputPath;
};

/// 配置变化事件
struct ConfigChangedEvent {
    std::string key;
    std::string oldValue;
    std::string newValue;
};

/// 快捷键触发事件
struct HotkeyTriggeredEvent {
    std::string name;     // 快捷键名称
    std::string binding;  // 按键组合文字 (如 "Ctrl+Shift+A")
};

/// 手势暂停状态变化
struct GesturePauseChangedEvent {
    bool paused = false;
};

/// 贴图窗口创建事件
struct PinWindowCreatedEvent {
    int x = 0, y = 0;
    int width = 0, height = 0;
    int totalPinCount = 0;
};

/// 贴图 <-> 剪贴板图片自定义备注零耦合双向同步事件（严守 capture <-> clipboard 零横向 include 红线）
struct ImageNoteSyncEvent {
    std::string origin;          // "pin" | "clipboard"
    uint64_t clipboardItemId = 0;
    std::string imageHash;       // 可选内容哈希，用于在无明确 itemId 时按图像哈希对齐同步
    std::string noteUtf8;        // 归一化后的单行备注（空串表示清除备注）
};

/// 插件加载事件
struct PluginLoadedEvent {
    std::string pluginName;
    std::string version;
    bool success = false;
};

/// 触发截图事件（可选携带手势画框预选物理屏幕区域，默认空保持 100% 源码兼容）
struct ActionTriggerScreenshotEvent {
    std::optional<RECT> initialRegion = std::nullopt;
    std::string initialRegionName;
    double dpiScale = 1.0;
};

/// 触发离线 OCR 截图识字事件
struct ActionTriggerOcrEvent {};

/// 触发无感区域离线 OCR 并自动静默复制到剪贴板事件（携带有效区域时跳过黑幕直抓，无效时优雅降级一步框选 OCR 并复制）
struct ActionTriggerRegionOcrSilentCopyEvent {
    std::optional<RECT> initialRegion = std::nullopt;
    double dpiScale = 1.0;
};

/// 触发框选区域一步原位译图事件
struct ActionTriggerCaptureTranslateEvent {};

/// 跨模块零耦合一键创建待办事件（供截图/贴图/剪贴板/秒搜/超级面板发送至独立 To Do）
struct ActionAddTodoEvent {
    std::string title;
    std::string note;
    std::string sourceApp;
    std::string attachedPath;
    std::string listId = "my_day";
};

/// 触发录屏切换事件
struct ActionToggleRecordingEvent {};

/// 触发手势暂停切换事件
struct ActionToggleGesturePauseEvent {};

/// 触发全局划词与剪贴板翻译浮窗事件（供鼠标手势 / 触发角等低层模块无耦合调用）
struct ActionTriggerQuickTranslateEvent {
    POINT cursorPt{0, 0};
    HWND targetHwnd = nullptr;
};

/// 请求打开主设置窗口并定位至「文本识别与翻译 -> 原位与划词翻译」页签
struct ActionOpenTranslateSettingsEvent {};

/// 取消正在进行的瞬时 UI（手势追踪、轮盘菜单）。Esc 发出，不吞掉按键。
struct CancelTransientUiEvent {};

/// 系统会话状态变更事件 (锁屏、注销、解锁等)
struct SystemSessionChangedEvent {
    uint32_t sessionEvent = 0;
};

/// 系统电源状态变更事件 (休眠挂起、唤醒恢复等)
struct SystemPowerChangedEvent {
    uint32_t powerEvent = 0;
};

/// 鼠标演示与特效启用状态变化事件
struct SpotlightStateChangedEvent {
    bool enabled = true;
};

/// 聚光灯触发快捷键双向同步事件（快捷键总览 <-> 聚光灯设置单一事实源）
struct SpotlightHotkeyChangedEvent {
    std::string triggerHotkey;
};

/// 剪贴板历史模块启用状态变化事件
struct ClipboardStateChangedEvent {
    bool enabled = true;
};

/// 全盘文件搜索插件启停状态变更事件（同步控制 Toggle Search 快捷键激活与总览可见性）
struct SearchStateChangedEvent {
    bool enabled = true;
};

/// Tools3000 内部已完成图片写入系统剪贴板事件（供剪贴板历史引擎零抢锁旁路入库，避免二次 OpenClipboard 竞态）
struct InternalClipboardImageCopiedEvent {
    uint32_t sequenceNumber = 0;
    uint32_t width = 0;
    uint32_t height = 0;
    std::vector<uint8_t> pngBytes;
    std::string sourceApp;
    /// 可选同底图分组键（通常为纯净底图标准化像素 SHA-256），供剪贴板历史记录关联同源迭代版本
    std::string replaceBaseGroupKey;
    /// 当 replaceBaseGroupKey 非空时：true=按同底图原位覆盖旧条，false=仅记下 source_group_key 并按追加策略新增
    bool replaceSameGroup = true;
};

/// 剪贴板图片历史条目被删除或清空事件（core 层零反向依赖；供截图矢量 Sidecar 联动物理销毁）
struct ClipboardImagesDeletedEvent {
    std::vector<std::filesystem::path> imagePaths;
    /// 当源文件将在删除当下被立即物理 GC 时，可选附带删除前预读的原始 PNG 字节，确保异步消费端绝不因文件已被回收而漏删
    std::vector<std::vector<uint8_t>> preloadedPngBytes;
};

/// 剪贴板及粘贴队列快捷键双向同步事件（快捷键总览 <-> 剪贴板设置与悬浮胶囊单一事实源）
struct ClipboardHotkeysChangedEvent {
    std::string hotkey;
    std::string pasteQueuePasteHotkey;
    std::string pasteQueueRecordHotkey;
    std::string pasteQueueAutoFillHotkey;
    bool hasHotkey = false;
    bool hasPasteQueuePasteHotkey = false;
    bool hasPasteQueueRecordHotkey = false;
    bool hasPasteQueueAutoFillHotkey = false;
};

/// 空格快速预览 (QuickLook) 模块启用状态变化事件
struct QuickLookStateChangedEvent {
    bool enabled = true;
};

/// 请求将本地图片文件悬浮贴图（可选自动执行离线 OCR、原位翻译或直达独立 OCR 工作台，跨模块零耦合桥接）
struct ActionPinImageFileEvent {
    std::string path;
    bool autoOcr = false;
    bool autoTranslate = false;
    bool openOcrWorkbench = false;
    uint64_t clipboardItemId = 0;
    std::string initialNoteUtf8;
    std::string imageHash;
    bool preserveCallerFocus = false;
    RECT avoidRect{0, 0, 0, 0};
};

/// 请求将文本或色值悬浮贴图到桌面（不污染系统剪贴板，自动识别色卡与可划选文字卡片，跨模块零耦合桥接）
struct ActionPinTextEvent {
    std::string text;
    uint64_t clipboardItemId = 0;
    std::string initialNoteUtf8;
    std::string imageHash;
    bool preserveCallerFocus = false;
    RECT avoidRect{0, 0, 0, 0};
};

/// 请求唤起 GPUI 原生独立翻译窗口（可选携带初始原文与自动触发翻译）
struct ActionOpenTranslatorEvent {
    std::string text;
    bool autoTranslate = false;
};

/// 翻译与划词触发设置变更事件（通知主进程热同步 SelectionTranslateTrigger 等全局钩子状态）
struct TranslateSettingsChangedEvent {
    bool selectionIconEnabled = false;
    std::string selectionIconBlacklist;
    bool tripleSpaceTranslateEnabled = false;
};

// ─────────────────────────────────────────────────────────────────────────────// 显示全局 Toast 的事件
struct ShowToastEvent {
    std::wstring message;
};

/// 文件对话框作用域快捷键双向同步事件（快捷键总览 <-> 文件对话框增强插件单一事实源）
struct DialogHotkeysChangedEvent {
    std::string quickJumpHotkey;
    std::string inlineSearchHotkey;
    bool hasQuickJump = false;
    bool hasInlineSearch = false;
};

/// 主题模式与强调色变更事件
struct ThemeChangedEvent {
    std::string theme;       // "system" | "light" | "dark"
    std::string accentColor; // "violet" | "cyan" | "amber" | "blue" | "mint" | "coral"
    std::string trayIconTheme = "system"; // "system" | "light" | "dark" | "color"
};

/// 新版本检查与自动下载就绪状态变更事件（驱动托盘图标红点与 Tooltip 实时同步）
struct UpdateStatusChangedEvent {
    bool hasUpdate = false;
    bool readyToInstall = false;
    std::string latestVersion;
    bool badgeVisible = false;
};

/// 鼠标活动事件 (供鼠标聚光灯、水波纹与轨迹等演示特效使用)
struct MouseActivityEvent {
    int button = -1; // 0: LeftDown, 1: RightDown, 2: MiddleDown, -1: Move
    long x = 0;
    long y = 0;
};

// =========================================================================
// EventBus 实现
// ─────────────────────────────────────────────────────────────────────────────

class TOOLS3000CORE_API EventBus {
public:
    static EventBus& instance();

    /// 订阅事件
    /// @tparam TEvent 事件类型
    /// @param handler 事件处理函数
    /// @return 订阅 ID，用于取消订阅
    template <typename TEvent>
    SubscriptionId subscribe(std::function<void(const TEvent&)> handler) {
        SubscriptionId id = m_nextId.fetch_add(1);
        auto subscription = std::make_shared<Subscription>();
        subscription->id = id;
        subscription->handler = [handler = std::move(handler)](const std::any& event) {
            try {
                handler(std::any_cast<const TEvent&>(event));
            } catch (const std::bad_any_cast& e) {
                LOG_ERROR("EventBus: 事件类型转换失败: {}", e.what());
            } catch (const std::exception& e) {
                LOG_ERROR("EventBus: 事件处理器异常: {}", e.what());
            } catch (...) {
                LOG_ERROR("EventBus: 事件处理器未知异常");
            }
        };
        {
            std::lock_guard lock(m_mutex);
            auto typeId = std::type_index(typeid(TEvent));
            m_subscribers[typeId].push_back(std::move(subscription));
            m_idToType.insert_or_assign(id, typeId);
        }

        LOG_TRACE("EventBus: 订阅事件 [{}], subId={}", typeid(TEvent).name(), id);
        return id;
    }

    /// 取消订阅
    void unsubscribe(SubscriptionId id);

    /// 取消订阅并等待正在执行的回调结束。插件卸载前必须使用此接口。
    /// @return true 表示回调已完全排空；false 表示存在超时未退出的外部调用或同线程自退订栈帧
    bool unsubscribeAndWait(SubscriptionId id);

    /// 是否存在超时未能排空的残留订阅回调（存在时宿主卸载插件必须跳过 FreeLibrary 防 UAF）
    bool hasQuarantinedSubscriptions() const noexcept;

    /// 发布事件（同步分发给所有订阅者）
    template <typename TEvent>
    void publish(const TEvent& event) {
        std::vector<std::shared_ptr<Subscription>> subscribersCopy;
        {
            std::lock_guard lock(m_mutex);
            auto typeId = std::type_index(typeid(TEvent));
            auto it = m_subscribers.find(typeId);
            if (it == m_subscribers.end()) return;
            subscribersCopy = it->second;  // 副本，避免持锁回调
        }

        if constexpr (!std::is_same_v<TEvent, MouseActivityEvent>) {
            LOG_TRACE("EventBus: 发布事件 [{}], 订阅者数={}", typeid(TEvent).name(), subscribersCopy.size());
        }

        std::any wrappedEvent = event;
        const DWORD currentTid = GetCurrentThreadId();
        for (const auto& sub : subscribersCopy) {
            std::function<void(const std::any&)> fn;
            {
                std::lock_guard lock(sub->stateMutex);
                if (sub->accepting && sub->handler) {
                    ++sub->activeCalls;
                    sub->activeThreadIds.push_back(currentTid);
                    fn = sub->handler;
                }
            }
            if (!fn) continue;

            struct ActiveCallScope {
                Subscription* subscription;
                DWORD threadId;
                ~ActiveCallScope() {
                    std::function<void(const std::any&)> deferredRelease;
                    {
                        std::lock_guard lock(subscription->stateMutex);
                        auto it = std::find(subscription->activeThreadIds.begin(),
                                            subscription->activeThreadIds.end(),
                                            threadId);
                        if (it != subscription->activeThreadIds.end()) {
                            subscription->activeThreadIds.erase(it);
                        }
                        if (--subscription->activeCalls == 0) {
                            if (!subscription->accepting && subscription->clearHandlerOnIdle) {
                                deferredRelease = std::move(subscription->handler);
                                subscription->clearHandlerOnIdle = false;
                            }
                            subscription->idle.notify_all();
                        }
                    }
                }
            } activeGuard{sub.get(), currentTid};

            fn(wrappedEvent);
        }
    }

    /// 获取指定事件类型的订阅者数量
    template <typename TEvent>
    size_t subscriberCount() const {
        std::lock_guard lock(m_mutex);
        auto typeId = std::type_index(typeid(TEvent));
        auto it = m_subscribers.find(typeId);
        return (it != m_subscribers.end()) ? it->second.size() : 0;
    }

    /// 移除所有订阅并等待排空
    /// @return true 表示所有订阅回调均干净排空
    bool clearAll();

private:
    EventBus() = default;
    EventBus(const EventBus&) = delete;
    EventBus& operator=(const EventBus&) = delete;

    struct Subscription {
        SubscriptionId id = 0;
        std::function<void(const std::any&)> handler;
        std::mutex stateMutex;
        std::condition_variable idle;
        std::vector<DWORD> activeThreadIds;
        size_t activeCalls = 0;
        bool accepting = true;
        bool clearHandlerOnIdle = false;
    };

    std::shared_ptr<Subscription> detach(SubscriptionId id);
    bool retire(const std::shared_ptr<Subscription>& subscription, bool wait);

    mutable std::mutex m_mutex;
    std::unordered_map<std::type_index, std::vector<std::shared_ptr<Subscription>>> m_subscribers;
    std::unordered_map<SubscriptionId, std::type_index> m_idToType;
    std::atomic<SubscriptionId> m_nextId{1};
    std::atomic<bool> m_hasQuarantinedSubscriptions{false};
};

// ─────────────────────────────────────────────────────────────────────────────
// RAII 订阅守卫 — 作用域退出时自动取消订阅
// ─────────────────────────────────────────────────────────────────────────────

class ScopedSubscription {
public:
    ScopedSubscription() = default;
    explicit ScopedSubscription(SubscriptionId id) : m_id(id) {}

    ~ScopedSubscription() {
        if (m_id != 0) {
            EventBus::instance().unsubscribeAndWait(m_id);
        }
    }

    // Move only
    ScopedSubscription(ScopedSubscription&& other) noexcept : m_id(other.m_id) { other.m_id = 0; }
    ScopedSubscription& operator=(ScopedSubscription&& other) noexcept {
        if (this != &other) {
            if (m_id != 0) EventBus::instance().unsubscribeAndWait(m_id);
            m_id = other.m_id;
            other.m_id = 0;
        }
        return *this;
    }

    ScopedSubscription(const ScopedSubscription&) = delete;
    ScopedSubscription& operator=(const ScopedSubscription&) = delete;

    SubscriptionId id() const { return m_id; }

private:
    SubscriptionId m_id = 0;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_EVENTS_EVENTBUS_H
