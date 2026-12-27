#pragma once
#include "capture/core/CaptureShortcutPolicy.h"
#include <functional>
#include <span>

namespace tools3000::capture::bindings {
enum class Scope { Shot, Collage, Scroll, Record };
struct Command {
    Scope scope;
    std::string_view id;
    const wchar_t* zh;
    const wchar_t* en;
    const char* initial;
    const char* path;
    const char* alias = "";
    const wchar_t* title(bool chinese) const { return chinese ? zh : en; }
};
std::span<const Command> commands();
const Command* command(std::string_view id);
const Command* commandByConfigPath(std::string_view configPath);
const CaptureActionShortcut& get(std::string_view id);
std::wstring label(std::string_view id, bool zh);
inline std::wstring saveDescription(bool zh) {
    auto key = label("save",zh);
    if (!key.empty()) key += zh ? L"，" : L", ";
    return zh ? L"另存为 (" + key + L"右键快速保存)" : L"Save As (" + key + L"Right-click Quick Save)";
}
std::string_view buttonId(const ToolbarButton& button);
const Command* match(Scope scope, WPARAM vk, bool ctrl, bool shift, bool alt, bool win);
bool replacesDefault(WPARAM vk, bool ctrl, bool shift, bool alt, bool win);
const Command* conflict(const Command& cmd, const CaptureActionShortcut& key);
/// 统一仲裁校验（不落盘）：同时供截屏弹窗与设置页 capture.updateSettings 复用，保证 100% 单一事实源
std::wstring validate(const Command& cmd, const CaptureActionShortcut& key, bool zh,
                      bool enforceReservedCanvasKeys = true);
std::wstring assign(const Command& cmd, const CaptureActionShortcut& key, bool zh);
void open(HWND owner, Scope scope, RECT anchor, std::function<void()> closed = {});
bool editing();
} // namespace tools3000::capture::bindings
