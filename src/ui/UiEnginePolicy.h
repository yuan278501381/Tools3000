#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// UiEnginePolicy.h — 纯原生 GPUI 宿主进程名常量单一事实源 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_UIENGINEPOLICY_H
#define TOOLS3000_UI_UIENGINEPOLICY_H

namespace tools3000::ui {

inline constexpr const wchar_t* kGpuiHostExeName = L"Tools3000_GpuiHost.exe";
inline constexpr const wchar_t* kTodoHostExeName = L"Tools3000_Todo.exe";

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_UIENGINEPOLICY_H
