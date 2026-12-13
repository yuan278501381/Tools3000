#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// UiEnginePolicy.h — 跨 UI 引擎可切换策略单一事实源 (WebView2 / Slint / GPUI)
//
// 架构准则:
//   - 业务后端 (ActionPipeline / Search / Todo / WindowKit / Clipboard / IPC)
//     100% 引擎无关，由单一策略解析活跃界面引擎；
//   - 优先级：环境变量 TOOLS3000_UI_ENGINE > 配置 /general/uiEngine > 编译默认 WebView2；
//   - 各引擎独立进程与命名管道完全物理隔离，可随时切换且互不干扰。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_UIENGINEPOLICY_H
#define TOOLS3000_UI_UIENGINEPOLICY_H

#include "core/config/ConfigManager.h"

#include <windows.h>
#include <algorithm>
#include <cctype>
#include <string>

namespace tools3000::ui {

enum class UiEngineKind {
    WebView2 = 0,
    Slint = 1,
    Gpui = 2
};

inline constexpr const char* kUiEngineConfigKey = "/general/uiEngine";
inline constexpr const wchar_t* kSlintHostExeName = L"Tools3000_UiHost.exe";
inline constexpr const wchar_t* kGpuiHostExeName = L"Tools3000_GpuiHost.exe";
inline constexpr const wchar_t* kTodoHostExeName = L"Tools3000_Todo.exe";

inline std::string toLowerAsciiTrimmed(std::string s) {
    auto isSpace = [](unsigned char c) { return std::isspace(c) != 0; };
    s.erase(s.begin(), std::find_if(s.begin(), s.end(), [&](char c) { return !isSpace(static_cast<unsigned char>(c)); }));
    s.erase(std::find_if(s.rbegin(), s.rend(), [&](char c) { return !isSpace(static_cast<unsigned char>(c)); }).base(), s.end());
    std::transform(s.begin(), s.end(), s.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    return s;
}

inline const char* uiEngineToString(UiEngineKind kind) noexcept {
    switch (kind) {
        case UiEngineKind::Slint: return "slint";
        case UiEngineKind::Gpui: return "gpui";
        case UiEngineKind::WebView2:
        default: return "webview2";
    }
}

inline bool parseUiEngineString(const std::string& raw, UiEngineKind& out) noexcept {
    const std::string lower = toLowerAsciiTrimmed(raw);
    if (lower == "webview2" || lower == "web" || lower == "legacy") {
        out = UiEngineKind::WebView2;
        return true;
    }
    if (lower == "slint") {
        out = UiEngineKind::Slint;
        return true;
    }
    if (lower == "gpui" || lower == "gpui-kit" || lower == "gpui_kit") {
        out = UiEngineKind::Gpui;
        return true;
    }
    return false;
}

inline std::string readUiEngineEnvOverride() {
    wchar_t buf[64]{};
    const DWORD n = GetEnvironmentVariableW(L"TOOLS3000_UI_ENGINE", buf, static_cast<DWORD>(std::size(buf)));
    if (n == 0 || n >= std::size(buf)) {
        return {};
    }
    std::string out;
    out.reserve(n);
    for (DWORD i = 0; i < n; ++i) {
        if (buf[i] < 128) {
            out.push_back(static_cast<char>(buf[i]));
        }
    }
    return toLowerAsciiTrimmed(std::move(out));
}

inline UiEngineKind resolveConfiguredUiEngine(bool gpuiBinaryAvailable, bool slintBinaryAvailable) {
    UiEngineKind parsed = UiEngineKind::WebView2;
    const std::string envRaw = readUiEngineEnvOverride();
    if (!envRaw.empty() && parseUiEngineString(envRaw, parsed)) {
        return parsed;
    }

    const std::string cfgRaw = toLowerAsciiTrimmed(
        tools3000::core::ConfigManager::instance().get<std::string>(kUiEngineConfigKey, "auto"));
    if (cfgRaw != "auto" && !cfgRaw.empty() && parseUiEngineString(cfgRaw, parsed)) {
        return parsed;
    }

    // auto 模式（exp/ui-gpui 分支）：存在 Tools3000_GpuiHost.exe 时优先路由至 GPUI 0.3.0；
    // 用户随时可通过 /general/uiEngine="webview2" 或 TOOLS3000_UI_ENGINE=webview2 零干扰切回原版 WebView2。
    (void)slintBinaryAvailable;
    if (gpuiBinaryAvailable) {
        return UiEngineKind::Gpui;
    }
    return UiEngineKind::WebView2;
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_UIENGINEPOLICY_H
