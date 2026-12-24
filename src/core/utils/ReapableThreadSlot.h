#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ReapableThreadSlot.h — 跨 DLL 安全的单槽短命后台线程托管原语 (SSOT)
//
// 解决的核心系统问题：
//   - C++ std::thread / std::jthread 在线程函数返回后不会释放底层 Windows 线程内核句柄
//     (HANDLE)，必须由非自身线程调用 join() / detach() 才会 CloseHandle。
//   - 长生命周期单例（UpdateChecker / SearchPipeClient / ScreenCapture / PinOcrScheduler 等）
//     持有的一次性短任务线程自然退出后，若直到下次复启或进程关闭才 join()，将在内核对象表中
//     长期残留 EXITED_ZOMBIE 僵尸线程句柄。
//   - 本原语将全部异步回收回调驻留于常驻核心模块 Tools3000Core.dll（绝不向主线程投递任何
//     插件 DLL 代码段闭包，彻底免疫插件卸载竞态）：
//       1) 任务结束后先在工作线程内销毁业务闭包，再投递核心层纯回收回调至主线程立即 join()
//          并 CloseHandle()；
//       2) 若异步回收前发生新任务启动、主动 join() 或宿主析构，调用方原子接管并同步 join()，
//          迟到的回收回调因 generation / weak_ptr 核验自动空操作，零 UAF、零双重 join。
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_REAPABLE_THREAD_SLOT_H
#define TOOLS3000_CORE_UTILS_REAPABLE_THREAD_SLOT_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include "core/utils/Export.h"

#include <cstdint>
#include <functional>
#include <memory>
#include <stop_token>

namespace tools3000::core {

class TOOLS3000CORE_API ReapableThreadSlot {
public:
    using StoppableTask = std::function<void(std::stop_token)>;
    using SimpleTask = std::function<void()>;

    ReapableThreadSlot();
    ~ReapableThreadSlot();

    ReapableThreadSlot(const ReapableThreadSlot&) = delete;
    ReapableThreadSlot& operator=(const ReapableThreadSlot&) = delete;
    ReapableThreadSlot(ReapableThreadSlot&&) noexcept;
    ReapableThreadSlot& operator=(ReapableThreadSlot&&) noexcept;

    /// 启动新一轮后台任务（同步回收旧线程后再启动，避免调用方持非必要业务锁时死锁）
    void start(StoppableTask task, bool requestStopPrevious = false);
    void start(SimpleTask task, bool requestStopPrevious = false);

    /// 非阻塞链式替换启动：将旧线程所有权移交新线程首部 join()，调用方 0ms 零阻塞返回
    void startChained(StoppableTask task, bool requestStopPrevious = false);
    void startChained(SimpleTask task, bool requestStopPrevious = false);

    /// 向当前在途线程发送协作停止请求（非阻塞）
    void requestStop() noexcept;

    /// 同步等待并回收当前线程句柄（自动规避自我 join 死锁）
    void join() noexcept;

    /// 同步等待并回收当前线程，同时泵送非队列同步窗口消息（适合 UI 主线程关闭期调用）
    bool joinWhilePumpingSentMessages(DWORD timeoutMs = 3000) noexcept;

    /// 非阻塞尝试立即回收已自然结束的线程（若已结束则完成 join()+CloseHandle 返回 true）
    bool reapIfFinished() noexcept;

    /// 是否仍持有尚未回收的底层线程句柄（运行中或等待主线程异步回收中）
    bool joinable() const noexcept;

    /// 最近一轮任务是否已完成业务闭包执行
    bool isFinished() const noexcept;

    /// 当前调用线程是否正是本槽位正在执行的线程
    bool isCurrentThread() const noexcept;

    /// 累计已由核心层异步回收归零句柄的次数（用于诊断与防回退单元测试）
    uint64_t autoReapedCount() const noexcept;

private:
    struct State;
    std::shared_ptr<State> m_state;

    static void scheduleCoreReap(std::weak_ptr<State> weakState, uint64_t generation) noexcept;
    void launchInternal(StoppableTask task, bool requestStopPrevious, bool chainPrevious);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_REAPABLE_THREAD_SLOT_H
