// ─────────────────────────────────────────────────────────────────────────────
// SessionIsolation.h — Windows 多会话并发隔离与单实例互斥体命名引擎
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────
#pragma once

#include "core/utils/Export.h"

#include <windows.h>
#include <string>

namespace tools3000::core {

/// Windows Server / 多管理员并发会话隔离单一事实源
class TOOLS3000CORE_API SessionIsolation final {
public:
    /// 获取当前进程所属的 Windows Terminal Services Session ID
    static DWORD currentSessionId() noexcept;

    /// 构建会话级单实例互斥体名称：
    /// - 正常启动：Local\Tools3000_SingleInstance_Mutex（同会话严格单实例，跨会话独立并行）
    /// - 生命周期门禁：Local\Tools3000_LifecycleTest_<pid>
    static std::wstring buildSingleInstanceMutexName(bool lifecycleTestInstance,
                                                     DWORD processId);
};

}  // namespace tools3000::core
