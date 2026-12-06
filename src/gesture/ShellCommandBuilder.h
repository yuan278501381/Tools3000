#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ShellCommandBuilder.h — 手势 CMD / PowerShell 命令行动作纯构造引擎 (SSOT)
//
// 特性 (零进程副作用，100% 离线单元测试覆盖):
//   1. 支持 cmd / powershell / pwsh 三种 Shell 引擎 + 可选 Windows Terminal (wt.exe)；
//   2. 支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}} 占位符安全展开；
//   3. PowerShell 多行/含中文/复杂引号命令自动走 UTF-16LE Base64 -EncodedCommand，
//      彻底杜绝中文乱码、引号嵌套与命令截断。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_SHELLCOMMANDBUILDER_H
#define TOOLS3000_GESTURE_SHELLCOMMANDBUILDER_H

#include <windows.h>

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::gesture {

struct ShellCommandConfig {
    std::string shellType = "powershell";           // "cmd" | "powershell" | "pwsh"
    std::string command;                            // 命令行文本（留空则直接打开终端）
    std::string workingDirMode = "context_window";  // "context_window" | "custom" | "user_home"
    std::string workingDir;                         // 自定义目录或回退目录
    std::string windowStyle = "keep_open";          // "hidden" | "normal" | "keep_open"
    bool runAsAdmin = false;
    bool useWindowsTerminal = false;
};

struct ShellTemplateVars {
    std::string dir;
    std::string file;
    std::string title;
    std::string exe;
    std::string clipboard;
};

struct ShellLaunchPlan {
    std::wstring exePath;
    std::wstring arguments;
    std::wstring workingDir;
    bool hiddenWindow = false;
    bool runAsAdmin = false;
};

inline std::string normalizeShellType(std::string_view raw) {
    if (raw == "cmd" || raw == "powershell" || raw == "pwsh") {
        return std::string(raw);
    }
    return "powershell";
}

inline std::string normalizeShellWorkingDirMode(std::string_view raw) {
    if (raw == "context_window" || raw == "custom" || raw == "user_home") {
        return std::string(raw);
    }
    return "context_window";
}

inline std::string normalizeShellWindowStyle(std::string_view raw) {
    if (raw == "hidden" || raw == "normal" || raw == "keep_open") {
        return std::string(raw);
    }
    return "keep_open";
}

inline std::string sanitizeSingleLineValue(std::string_view value) {
    std::string out;
    out.reserve(value.size());
    for (char ch : value) {
        if (ch == '\r' || ch == '\n' || ch == '\0') {
            out.push_back(' ');
        } else {
            out.push_back(ch);
        }
    }
    return out;
}

/// 替换全部 {{token}} 占位符（单遍扫描，不会二次展开已替换的用户数据内容）
inline std::string expandShellCommandTemplate(
    std::string_view commandTemplate,
    const ShellTemplateVars& vars) {
    std::string out;
    out.reserve(commandTemplate.size() + 64);
    size_t i = 0;
    while (i < commandTemplate.size()) {
        if (i + 3 < commandTemplate.size() &&
            commandTemplate[i] == '{' && commandTemplate[i + 1] == '{') {
            const size_t end = commandTemplate.find("}}", i + 2);
            if (end != std::string_view::npos) {
                const std::string_view token = commandTemplate.substr(i + 2, end - (i + 2));
                if (token == "dir") {
                    out += sanitizeSingleLineValue(vars.dir);
                    i = end + 2;
                    continue;
                }
                if (token == "file") {
                    out += sanitizeSingleLineValue(vars.file);
                    i = end + 2;
                    continue;
                }
                if (token == "title") {
                    out += sanitizeSingleLineValue(vars.title);
                    i = end + 2;
                    continue;
                }
                if (token == "exe") {
                    out += sanitizeSingleLineValue(vars.exe);
                    i = end + 2;
                    continue;
                }
                if (token == "clipboard") {
                    out += sanitizeSingleLineValue(vars.clipboard);
                    i = end + 2;
                    continue;
                }
            }
        }
        out.push_back(commandTemplate[i]);
        ++i;
    }
    return out;
}

inline std::wstring encodePowerShellUtf16Base64(const std::wstring& script) {
    static constexpr wchar_t kB64[] =
        L"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::vector<uint8_t> bytes;
    bytes.reserve(script.size() * 2);
    for (wchar_t ch : script) {
        const uint16_t u = static_cast<uint16_t>(ch);
        bytes.push_back(static_cast<uint8_t>(u & 0xFFu));
        bytes.push_back(static_cast<uint8_t>((u >> 8) & 0xFFu));
    }
    std::wstring out;
    out.reserve(((bytes.size() + 2) / 3) * 4);
    size_t i = 0;
    while (i < bytes.size()) {
        const uint32_t b0 = bytes[i++];
        const bool has1 = i < bytes.size();
        const uint32_t b1 = has1 ? bytes[i++] : 0u;
        const bool has2 = i < bytes.size();
        const uint32_t b2 = has2 ? bytes[i++] : 0u;
        const uint32_t triple = (b0 << 16) | (b1 << 8) | b2;
        out.push_back(kB64[(triple >> 18) & 0x3Fu]);
        out.push_back(kB64[(triple >> 12) & 0x3Fu]);
        out.push_back(has1 ? kB64[(triple >> 6) & 0x3Fu] : L'=');
        out.push_back(has2 ? kB64[triple & 0x3Fu] : L'=');
    }
    return out;
}

inline std::wstring quoteWindowsArgW(const std::wstring& raw) {
    std::wstring out = L"\"";
    size_t backslashes = 0;
    for (wchar_t ch : raw) {
        if (ch == L'\\') {
            ++backslashes;
        } else if (ch == L'"') {
            out.append(backslashes * 2 + 1, L'\\');
            out.push_back(L'"');
            backslashes = 0;
        } else {
            out.append(backslashes, L'\\');
            backslashes = 0;
            out.push_back(ch);
        }
    }
    out.append(backslashes * 2, L'\\');
    out.push_back(L'"');
    return out;
}

/// 纯策略构造最终命令行执行计划（exePath / arguments / workingDir / hiddenWindow / runAsAdmin）
inline ShellLaunchPlan buildShellLaunchPlan(
    const ShellCommandConfig& cfg,
    const std::wstring& expandedCommandW,
    const std::wstring& resolvedWorkingDirW,
    const std::wstring& pwshExePath = {},
    const std::wstring& wtExePath = {}) {
    const std::string shell = normalizeShellType(cfg.shellType);
    const std::string style = normalizeShellWindowStyle(cfg.windowStyle);
    const bool isHidden = (style == "hidden");
    const bool keepOpen = (style == "keep_open");

    std::wstring trimmedCmd = expandedCommandW;
    while (!trimmedCmd.empty() &&
           (trimmedCmd.front() == L' ' || trimmedCmd.front() == L'\t' ||
            trimmedCmd.front() == L'\r' || trimmedCmd.front() == L'\n')) {
        trimmedCmd.erase(trimmedCmd.begin());
    }
    while (!trimmedCmd.empty() &&
           (trimmedCmd.back() == L' ' || trimmedCmd.back() == L'\t' ||
            trimmedCmd.back() == L'\r' || trimmedCmd.back() == L'\n')) {
        trimmedCmd.pop_back();
    }

    ShellLaunchPlan plan{};
    plan.workingDir = resolvedWorkingDirW;
    plan.hiddenWindow = isHidden;
    plan.runAsAdmin = cfg.runAsAdmin;

    if (shell == "cmd") {
        plan.exePath = L"cmd.exe";
        if (trimmedCmd.empty()) {
            plan.arguments = keepOpen ? L"/K" : L"/C";
        } else {
            // 将多行 CMD 脚本以 && 拼接为安全单行
            std::wstring singleLine;
            singleLine.reserve(trimmedCmd.size() + 16);
            bool pendingJoin = false;
            for (wchar_t ch : trimmedCmd) {
                if (ch == L'\r' || ch == L'\n') {
                    pendingJoin = !singleLine.empty();
                    continue;
                }
                if (pendingJoin) {
                    if (ch == L' ' || ch == L'\t') continue;
                    singleLine += L" && ";
                    pendingJoin = false;
                }
                singleLine.push_back(ch);
            }
            plan.arguments = std::wstring(keepOpen ? L"/D /S /K \"" : L"/D /S /C \"") + singleLine + L"\"";
        }
    } else {
        // powershell 或 pwsh（pwsh 未安装自动优雅回退 powershell.exe）
        plan.exePath = (shell == "pwsh" && !pwshExePath.empty()) ? pwshExePath : L"powershell.exe";
        if (trimmedCmd.empty()) {
            plan.arguments = keepOpen ? L"-NoLogo -NoExit" : L"-NoLogo";
        } else {
            const std::wstring encoded = encodePowerShellUtf16Base64(trimmedCmd);
            plan.arguments = std::wstring(L"-NoLogo ") +
                             (keepOpen ? L"-NoExit " : L"") +
                             L"-EncodedCommand " + encoded;
        }
    }

    // 若勾选优先使用 Windows Terminal 且为可见窗口，存在 wt.exe 时自动包裹启动
    // wt.exe 将分号 ';' 视为子命令分隔符，须转义为 "\;" 避免截断 CMD 命令
    if (cfg.useWindowsTerminal && !isHidden && !wtExePath.empty()) {
        std::wstring wtArgs;
        if (!resolvedWorkingDirW.empty()) {
            wtArgs += L"-d " + quoteWindowsArgW(resolvedWorkingDirW) + L" ";
        }
        wtArgs += quoteWindowsArgW(plan.exePath);
        if (!plan.arguments.empty()) {
            wtArgs += L" ";
            for (wchar_t ch : plan.arguments) {
                if (ch == L';') {
                    wtArgs += L"\\;";
                } else {
                    wtArgs.push_back(ch);
                }
            }
        }
        plan.exePath = wtExePath;
        plan.arguments = std::move(wtArgs);
    }

    return plan;
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_SHELLCOMMANDBUILDER_H
