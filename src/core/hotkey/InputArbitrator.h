#pragma once
#ifndef TOOLS3000_CORE_HOTKEY_INPUTARBITRATOR_H
#define TOOLS3000_CORE_HOTKEY_INPUTARBITRATOR_H

// ─────────────────────────────────────────────────────────────────────────────
// InputArbitrator.h — 全局统一输入仲裁总线 (SSOT)
//
// 职责:
//   1. 维护 64-bit 原子上下文位图 InputContextBits，控制侧互斥串行更新并
//      单向无锁镜像至 SharedInputCoherenceBlock::hostFlags；
//   2. 为键盘与鼠标底层钩子提供固定槽位静态优先级订阅表 + RCU 不可变槽位
//      发布/回收（x64/ARM64 seq_cst 全序配对），保证 1000Hz–8000Hz 热路径
//      仅做 1ns 级位运算短路、绝对零锁零堆分配；
//   3. 支持逐槽位异常隔离、停机零锁 fastDetachForOsShutdown 与插件卸载前
//      槽位全量安全排空。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/Export.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/HotkeyManager.h"

#include <windows.h>
#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <vector>

namespace tools3000::core {

/// 键盘底层钩子固定优先级仲裁槽位（严格按优先级从 0 到 9 顺序评估）
enum class KeyboardSlotId : size_t {
    ScrollCaptureNav    = 0, // 长截图方向键/翻页键瞬态钩子
    ActivityNotify      = 1, // Spotlight 键盘活动避让（纯观察，返回 false）
    OverlayNav          = 2, // 无焦点剪贴板悬浮窗导航
    LowLevelKey         = 3, // RemoteMaster -> PasteQueue -> KeyboardRemapper
    ContextPriority     = 4, // 搜索/QuickLook 功能内上下文优先快捷键
    KeyInterceptor      = 5, // QuickLook 空格 / Esc / 方向键切文件
    DirectType          = 6, // 对话框直接打字唤起搜索
    ExplorerDirectType  = 7, // 资源管理器直接打字唤起搜索
    TripleSpaceObserve  = 8, // 三连空格触发 & 隐藏划词浮标（纯观察，返回 false）
    TextExpanderObserve = 9, // 文本扩展观察（命中缩写吞分隔键）
    Count               = 10,
};

/// 鼠标底层钩子固定优先级仲裁槽位（严格按优先级从 0 到 9 顺序评估）
enum class MouseSlotId : size_t {
    ScrollCaptureWheel      = 0, // 长截图滚轮/点击手动接管观察（纯观察，返回 false）
    SelectionTranslateMouse = 1, // 划词双击/拖拽翻译触发（纯观察，返回 false）
    OverlayWheel            = 2, // 无焦点剪贴板悬停滚轮
    HotZone                 = 3, // 屏幕触发角/贴边交互
    RegionDrag              = 4, // 动作流「修饰键+拖拽」直框拦截
    MouseRemap              = 5, // 统一鼠标按键映射
    PreIntercept            = 6, // 光标活动消抖 + 画图快绘 + 电影放大 Ctrl+滚轮
    Gesture                 = 7, // 鼠标手势引擎主拦截
    RawMove                 = 8, // 高频鼠标移动观察回调（纯观察，返回 false）
    MouseActivity           = 9, // 按钮按下活动回调（纯观察，返回 false）
    Count                   = 10,
};

using KeyboardSlotCallback = std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey mods)>;
using MouseSlotCallback = std::function<bool(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data)>;

class TOOLS3000CORE_API InputArbitrator {
public:
    static constexpr size_t kKeyboardSlotCount = static_cast<size_t>(KeyboardSlotId::Count);
    static constexpr size_t kMouseSlotCount = static_cast<size_t>(MouseSlotId::Count);

    static InputArbitrator& instance();

    // ── 64-bit 原子上下文位图读写与单向镜像 ──────────────────────────────────
    uint64_t contextBits() const noexcept;
    bool hasContextBit(uint64_t mask) const noexcept;
    bool hasAllContextBits(uint64_t mask) const noexcept;

    void setContextBit(uint64_t mask, bool enabled);
    void updateContextBits(uint64_t setMask, uint64_t clearMask);

    /// 计算当前应单向镜像至 SharedInputCoherenceBlock::hostFlags 的掩码（仅 bit 0）
    uint32_t deriveSharedHostFlags() const noexcept;

    /// 在外部共享块绑定或初始化后补齐一次当前上下文镜像
    void resyncSharedCoherence();

    /// 注册上下文上升沿键盘瞬态状态复位回调与鼠标全屏切换基准点复位回调（由 core 钩子构造时绑定）
    using TransientResetFn = void(*)() noexcept;
    void setKeyboardTransientResetHook(TransientResetFn keyboardResetFn) noexcept;
    void setMouseStatsResetHook(TransientResetFn mouseStatsResetFn) noexcept;

    // ── 固定槽位默认值与静态配置 ──────────────────────────────────────────────
    static uint64_t defaultKeyboardBypassMask(KeyboardSlotId id) noexcept;
    static uint64_t defaultMouseBypassMask(MouseSlotId id) noexcept;

    // ── 键盘固定槽位注册 / 注销 / 查询 / 热路径派发 ─────────────────────────────
    void setKeyboardSlot(KeyboardSlotId id, KeyboardSlotCallback cb);
    void setKeyboardSlot(KeyboardSlotId id, KeyboardSlotCallback cb, uint64_t bypassContextMask);
    void clearKeyboardSlot(KeyboardSlotId id);
    bool hasKeyboardSlot(KeyboardSlotId id) const noexcept;
    uint64_t keyboardSlotBypassMask(KeyboardSlotId id) const noexcept;
    void clearKeyboardSlots();
    void reclaimRetiredKeyboardSlots();

    /// 热路径零锁零堆分配槽位派发（内置 (ctx & bypassContextMask) != 0 短路与逐槽位 try/catch）
    bool dispatchKeyboardSlot(
        KeyboardSlotId id,
        uint64_t ctx,
        const KBDLLHOOKSTRUCT& data,
        WPARAM wParam,
        ModKey mods) noexcept;

    // ── 鼠标固定槽位注册 / 注销 / 查询 / 热路径派发 ─────────────────────────────
    void setMouseSlot(MouseSlotId id, MouseSlotCallback cb);
    void setMouseSlot(MouseSlotId id, MouseSlotCallback cb, uint64_t bypassContextMask);
    void clearMouseSlot(MouseSlotId id);
    bool hasMouseSlot(MouseSlotId id) const noexcept;
    uint64_t mouseSlotBypassMask(MouseSlotId id) const noexcept;
    void clearMouseSlots();
    void reclaimRetiredMouseSlots();

    /// 热路径零锁零堆分配槽位派发（内置 (ctx & bypassContextMask) != 0 短路与逐槽位 try/catch）
    bool dispatchMouseSlot(
        MouseSlotId id,
        uint64_t ctx,
        int nCode,
        WPARAM wParam,
        const MSLLHOOKSTRUCT& data) noexcept;

    // ── 热路径活跃调用计数 (seq_cst Dekker 全序配对) & OS 关机快车道 ──────────
    void enterKeyboardHookCall() noexcept;
    void leaveKeyboardHookCall() noexcept;
    uint32_t activeKeyboardHookCalls() const noexcept;

    void enterMouseHookCall() noexcept;
    void leaveMouseHookCall() noexcept;
    uint32_t activeMouseHookCalls() const noexcept;

    /// OS 关机快车道专用：100% 零互斥锁、零堆释放，原子置位暂停与系统挂起阻断位
    void fastDetachForOsShutdown() noexcept;

private:
    InputArbitrator();
    ~InputArbitrator();
    InputArbitrator(const InputArbitrator&) = delete;
    InputArbitrator& operator=(const InputArbitrator&) = delete;

    struct KeyboardSlot {
        std::atomic<KeyboardSlotCallback*> ptr{nullptr};
        std::atomic<uint64_t> bypassContextMask{0};
        std::unique_ptr<KeyboardSlotCallback> holder;
        std::vector<std::unique_ptr<KeyboardSlotCallback>> retired;
    };

    struct MouseSlot {
        std::atomic<MouseSlotCallback*> ptr{nullptr};
        std::atomic<uint64_t> bypassContextMask{0};
        std::unique_ptr<MouseSlotCallback> holder;
        std::vector<std::unique_ptr<MouseSlotCallback>> retired;
    };

    void reclaimKeyboardSlotsLocked() noexcept;
    void reclaimMouseSlotsLocked() noexcept;

    std::atomic<uint64_t> m_contextBits{0};
    mutable std::mutex m_contextWriteMutex;
    std::atomic<TransientResetFn> m_keyboardTransientResetFn{nullptr};
    std::atomic<TransientResetFn> m_mouseStatsResetFn{nullptr};

    std::atomic<uint32_t> m_activeKeyboardCalls{0};
    std::atomic<uint32_t> m_activeMouseCalls{0};

    std::array<KeyboardSlot, kKeyboardSlotCount> m_keyboardSlots;
    mutable std::mutex m_keyboardSlotMutex;

    std::array<MouseSlot, kMouseSlotCount> m_mouseSlots;
    mutable std::mutex m_mouseSlotMutex;
};

/// 跨边界 RAII 上下文位守卫（构造置 1，析构清 0；非模板成员实现全部下沉至 .cpp）
class TOOLS3000CORE_API ScopedInputContextBit {
public:
    explicit ScopedInputContextBit(uint64_t mask);
    ~ScopedInputContextBit();

    ScopedInputContextBit(const ScopedInputContextBit&) = delete;
    ScopedInputContextBit& operator=(const ScopedInputContextBit&) = delete;

    void release();

private:
    uint64_t m_mask = 0;
    bool m_active = false;
};

} // namespace tools3000::core

#endif // TOOLS3000_CORE_HOTKEY_INPUTARBITRATOR_H
