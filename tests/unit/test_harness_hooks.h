#pragma once

// ─────────────────────────────────────────────────────────────────────────────
// test_harness_hooks.h — 单元测试通用退出清理钩子 (依赖倒置 DIP 接口)
//
// 允许各领域测试套件按需注册进程退出前的单例释放钩子（例如 Capture/OCR），
// 彻底解除通用测试主入口对重型多媒体/AI 模块的静态链接耦合。
// ─────────────────────────────────────────────────────────────────────────────

namespace tools3000::test_harness {

using ShutdownHook = void (*)();

void registerShutdownHook(ShutdownHook hook) noexcept;
void runShutdownHooks() noexcept;

struct ScopedShutdownHookRegistrar {
    explicit ScopedShutdownHookRegistrar(ShutdownHook hook) noexcept {
        registerShutdownHook(hook);
    }
};

} // namespace tools3000::test_harness
