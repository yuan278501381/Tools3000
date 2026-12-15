// ─────────────────────────────────────────────────────────────────────────────
// SessionIsolation.cpp — Windows 多会话并发隔离实现
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/SessionIsolation.h"

namespace tools3000::core {
namespace {

constexpr const wchar_t* kSessionSingleInstanceMutex = L"Local\\Tools3000_SingleInstance_Mutex";
constexpr const wchar_t* kLifecycleTestMutexPrefix = L"Local\\Tools3000_LifecycleTest_";

}  // namespace

DWORD SessionIsolation::currentSessionId() noexcept {
    DWORD sessionId = 0;
    if (ProcessIdToSessionId(GetCurrentProcessId(), &sessionId)) {
        return sessionId;
    }
    return 0;
}

std::wstring SessionIsolation::buildSingleInstanceMutexName(
    bool lifecycleTestInstance,
    DWORD processId) {
    if (lifecycleTestInstance) {
        return std::wstring(kLifecycleTestMutexPrefix) + std::to_wstring(processId);
    }
    return std::wstring(kSessionSingleInstanceMutex);
}

}  // namespace tools3000::core
