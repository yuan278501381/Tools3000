#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostCliAndSingleInstance.h — 宿主命令行解析、单实例互斥交接与多图选择器隔离启动
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTCLIANDSINGLEINSTANCE_H
#define TOOLS3000_HOST_HOSTCLIANDSINGLEINSTANCE_H

#include <windows.h>

#include <cstddef>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::host {

struct ParsedCommandLine {
    std::vector<std::wstring> args;

    static const ParsedCommandLine& instance();
    static std::vector<std::wstring> parseArgsFromCommandLine(const wchar_t* cmdLine);
};

bool parseWindowPosFromArgs(const std::vector<std::wstring>& args, int& x, int& y, int& w, int& h);
bool hasCommandLineFlagInArgs(const std::vector<std::wstring>& args, std::wstring_view flag);
std::optional<std::filesystem::path> commandLinePathValueInArgs(
    const std::vector<std::wstring>& args, std::wstring_view prefix);
std::optional<std::wstring> commandLineStringValueInArgs(
    const std::vector<std::wstring>& args, std::wstring_view prefix);
std::optional<std::wstring> extractCliNamedArgInArgs(
    const std::vector<std::wstring>& args, std::wstring_view flagName);

bool parseWindowPos(int& x, int& y, int& w, int& h);
bool hasCommandLineFlag(std::wstring_view flag);
std::optional<std::filesystem::path> commandLinePathValue(std::wstring_view prefix);
std::optional<std::wstring> commandLineStringValue(std::wstring_view prefix);
std::optional<std::wstring> extractCliNamedArg(std::wstring_view flagName);
std::optional<std::wstring> extractLaunchWorkspaceArg();

HANDLE createSingleInstanceMutex();
void releaseSingleInstanceMutex();
bool checkSingleInstance();

struct MultiImagePickOutcome {
    bool accepted = false;
    bool cancelled = false;
    std::vector<std::filesystem::path> paths;
};

MultiImagePickOutcome pickFeedbackImageFilesOutOfProcess(size_t maxCount);

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTCLIANDSINGLEINSTANCE_H
