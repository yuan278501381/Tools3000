#include "capture/core/CaptureBindings.h"
#include "capture/core/CaptureActionShortcutsConfig.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/ShortcutScopeArbiter.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/WinUtils.h"
#include <array>

namespace tools3000::capture::bindings {
namespace {
using enum Scope;
constexpr Command items[] = {
    {Shot,"rect",L"矩形",L"Rectangle","R","/capture/keys/rect"},
    {Shot,"ellipse",L"椭圆",L"Ellipse","O","/capture/keys/ellipse"},
    {Shot,"line",L"直线",L"Line","L","/capture/keys/line"},
    {Shot,"arrow",L"箭头",L"Arrow","Q","/capture/keys/arrow","Alt+A"},
    {Shot,"pen",L"画笔",L"Pen","P","/capture/keys/pen"},
    {Shot,"highlight",L"荧光笔",L"Highlighter","H","/capture/keys/highlight"},
    {Shot,"text",L"文字",L"Text","T","/capture/keys/text"},
    {Shot,"number",L"序号",L"Number","N","/capture/keys/number"},
    {Shot,"magnifier",L"放大镜",L"Magnifier","Z","/capture/keys/magnifier","G"},
    {Shot,"spotlight",L"聚光灯",L"Spotlight","Shift+0","/capture/keys/spotlight"},
    {Shot,"mosaic",L"马赛克",L"Mosaic","M","/capture/keys/mosaic"},
    {Shot,"inpaint",L"智能消除",L"Inpaint","E","/capture/keys/inpaint","I"},
    {Shot,"eraser",L"橡皮擦",L"Eraser","","/capture/keys/eraser"},
    {Shot,"undo",L"撤销",L"Undo","Ctrl+Z","/capture/keys/undo"},
    {Shot,"redo",L"重做",L"Redo","Ctrl+Y","/capture/keys/redo","Ctrl+Shift+Z"},
    {Shot,"ocr",L"提取文字",L"Extract text",CaptureActionShortcutDefaults::kOcr,"/capture/shortcutOcr","Ctrl+Shift+O"},
    {Shot,"translate",L"原位翻译",L"Translate",CaptureActionShortcutDefaults::kTranslate,"/capture/shortcutTranslate"},
    {Shot,"qrcode",L"二维码",L"QR code",CaptureActionShortcutDefaults::kQrCode,"/capture/shortcutQrCode"},
    {Shot,"pin",L"贴图置顶",L"Pin",CaptureActionShortcutDefaults::kPin,"/capture/shortcutPin"},
    {Shot,"collage",L"多区域拼图",L"Collage","","/capture/keys/collage"},
    {Shot,"scroll",L"长截图",L"Scrolling Capture",CaptureActionShortcutDefaults::kScrollCapture,"/capture/shortcutScrollCapture"},
    {Shot,"record",L"区域录屏",L"Record region","","/capture/keys/record"},
    {Shot,"beauty",L"美化外壳",L"Frame","B","/capture/keys/beauty"},
    {Shot,"watermark",L"截图水印",L"Watermark","","/capture/keys/watermark"},
    {Shot,"aspect_ratio",L"选区比例",L"Aspect Ratio","","/capture/keys/aspectRatio"},
    {Shot,"copy",L"复制",L"Copy","Ctrl+C","/capture/keys/copy"},
    {Shot,"save",L"另存为",L"Save as","Ctrl+S","/capture/keys/save"},
    {Shot,"quick",L"快速保存",L"Quick save","Ctrl+Shift+S","/capture/keys/quick"},
    {Shot,"confirm",L"完成",L"Done","Enter","/capture/keys/confirm"},
    {Collage,"join.axis",L"切换拼接方向",L"Change direction","Tab","/capture/keys/joinAxis"},
    {Collage,"join.undo",L"撤销上一区域",L"Undo region","Ctrl+Z","/capture/keys/joinUndo","Backspace"},
    {Collage,"join.save",L"另存为",L"Save as","Ctrl+S","/capture/keys/joinSave"},
    {Collage,"join.quick",L"快速保存",L"Quick save","Ctrl+Shift+S","/capture/keys/joinQuick"},
    {Collage,"join.done",L"完成",L"Done","Enter","/capture/keys/joinDone"},
    {Collage,"join.copy",L"复制",L"Copy","Ctrl+C","/capture/keys/joinCopy"},
    {Scroll,"long.pause",L"暂停自动滚动",L"Pause scrolling","Space","/capture/keys/longPause"},
    {Scroll,"long.undo",L"撤销上一段",L"Undo segment","Ctrl+Z","/capture/keys/longUndo"},
    {Scroll,"long.pin",L"贴图置顶",L"Pin",CaptureActionShortcutDefaults::kPin,"/capture/keys/longPin"},
    {Scroll,"long.save",L"另存为",L"Save as","Ctrl+S","/capture/keys/longSave"},
    {Scroll,"long.copy",L"复制",L"Copy","Ctrl+C","/capture/keys/longCopy"},
    {Scroll,"long.done",L"完成",L"Done","Enter","/capture/keys/longDone"},
    {Record,"Record",L"录制 / 停止",L"Record / stop","Alt+Shift+R","/hotkeys/Record"},
    {Record,"Quick Fullscreen Record",L"全屏录制",L"Fullscreen","","/hotkeys/Quick Fullscreen Record"},
    {Record,"Record Pause",L"暂停 / 继续",L"Pause / resume","Ctrl+Shift+P","/hotkeys/Record Pause"},
    {Record,"Record Snapshot",L"录制时截图",L"Snapshot","Ctrl+Shift+S","/hotkeys/Record Snapshot"},
    {Record,"Mute System Audio",L"系统声音",L"System audio","Ctrl+Alt+Shift+S","/hotkeys/Mute System Audio"},
    {Record,"Mute Microphone",L"麦克风",L"Microphone","Ctrl+Alt+Shift+M","/hotkeys/Mute Microphone"}
};
struct Entry {
    CaptureActionShortcut key, alternate;
};
const auto& snapshot() {
    static thread_local std::array<Entry,std::size(items)> entries;
    static thread_local uint64_t revision = UINT64_MAX;
    auto& config = core::ConfigManager::instance();
    const auto version = config.version();
    if (revision != version) {
        for (size_t i = 0; i < entries.size(); ++i) {
            const auto& cmd = items[i];
            auto& entry = entries[i];
            // Older profiles inherited the screenshot pin shortcut in scroll mode.
            const char* path = cmd.id == "long.pin" && !config.has(cmd.path) ? "/capture/shortcutPin" : cmd.path;
            entry.key = loadConfiguredCaptureActionShortcut(path, cmd.initial);
            entry.alternate = entry.key.canonical == cmd.initial ? parseCaptureActionShortcut(cmd.alias) : CaptureActionShortcut{};
        }
        revision = version;
    }
    return entries;
}
}
std::span<const Command> commands() { return items; }
const Command* command(std::string_view id) {
    for (const auto& cmd : items) if (cmd.id == id) return &cmd;
    return nullptr;
}
const Command* commandByConfigPath(std::string_view configPath) {
    for (const auto& cmd : items) if (cmd.path == configPath) return &cmd;
    return nullptr;
}
const CaptureActionShortcut& get(std::string_view id) {
    static const CaptureActionShortcut empty;
    auto* cmd = command(id);
    return cmd ? snapshot()[cmd-items].key : empty;
}
std::wstring label(std::string_view id, bool zh) {
    auto* cmd = command(id);
    if (cmd && cmd->scope == Record) {
        // Preserve sided modifiers and double-tap definitions from the global editor.
        auto raw = core::ConfigManager::instance().get<std::string>(cmd->path,cmd->initial);
        return {raw.begin(),raw.end()};
    }
    return get(id).toDisplayWString(zh);
}
std::string_view buttonId(const ToolbarButton& button) {
    if (button.command == ToolbarCommand::Confirm) return "confirm";
    if (button.command == ToolbarCommand::StartCollage) return "collage";
    if (button.command == ToolbarCommand::SelectTool && button.tool == MarkupTool::Highlight) return "highlight";
    auto primary = button;
    primary.isSecondary = false;
    return resolveCaptureToolbarCustomId(primary);
}
const Command* match(Scope scope, WPARAM vk, bool ctrl, bool shift, bool alt, bool win) {
    const auto& entries = snapshot();
    const Command* secondary = nullptr;
    for (const auto& cmd : items) {
        if (cmd.scope != scope) continue;
        const auto& entry = entries[&cmd-items];
        if (entry.key.matches(vk,ctrl,shift,alt,win)) return &cmd;
        if (entry.alternate.matches(vk,ctrl,shift,alt,win)) secondary = &cmd;
    }
    return secondary;
}
bool replacesDefault(WPARAM vk, bool ctrl, bool shift, bool alt, bool win) {
    static const auto defaults = [] {
        std::array<Entry,std::size(items)> result;
        for (const auto& cmd : items) result[&cmd-items] =
            {parseCaptureActionShortcut(cmd.initial),parseCaptureActionShortcut(cmd.alias)};
        return result;
    }();
    for (const auto& cmd : items) {
        if (cmd.scope != Shot) continue;
        const auto& entry = defaults[&cmd-items];
        if ((entry.key.matches(vk,ctrl,shift,alt,win) || entry.alternate.matches(vk,ctrl,shift,alt,win))
            && snapshot()[&cmd-items].key.canonical != cmd.initial) return true;
    }
    return false;
}
const Command* conflict(const Command& cmd, const CaptureActionShortcut& key) {
    if (!key.isBound()) return nullptr;
    for (const auto& other : items) {
        if (cmd.scope != other.scope || cmd.id == other.id) continue;
        const auto& entry = snapshot()[&other-items];
        if (entry.key.canonical == key.canonical || entry.alternate.canonical == key.canonical ||
            (key.canonical == cmd.initial && *cmd.alias && entry.key.canonical == cmd.alias)) return &other;
    }
    return nullptr;
}
namespace {
core::ShortcutScope toArbiterScope(Scope s) noexcept {
    switch (s) {
        case Scope::Shot: return core::ShortcutScope::CaptureModal;
        case Scope::Collage: return core::ShortcutScope::CollageModal;
        case Scope::Scroll: return core::ShortcutScope::ScrollModal;
        case Scope::Record: return core::ShortcutScope::RecordingActive;
    }
    return core::ShortcutScope::CaptureModal;
}
}  // namespace

std::wstring validate(const Command& cmd, const CaptureActionShortcut& key, bool zh,
                      bool enforceReservedCanvasKeys) {
    if (const auto* other = conflict(cmd, key)) {
        return std::wstring(zh ? L"已占用 · " : L"Used by ") + other->title(zh);
    }
    if (cmd.scope == Record) {
        return {};
    }
    if (key.isBound()) {
        // 系统硬保留键（任何作用域均禁止）
        if (key.win || (key.alt && (key.vk == VK_F4 || key.vk == VK_TAB))) {
            return zh ? L"此键为系统保留快捷键" : L"Reserved by the operating system";
        }
        // 截屏画布保留交互键（仅在严格模式拦截；支持鼠标按键直通）
        if (enforceReservedCanvasKeys && !key.isMouseButton() &&
            cmd.scope == Shot && (key.vk == VK_OEM_2 || key.vk == VK_OEM_PERIOD ||
            key.vk == VK_OEM_COMMA || key.vk == VK_TAB || key.vk == VK_SPACE ||
            (key.vk >= VK_LEFT && key.vk <= VK_DOWN) || key.vk == VK_DELETE ||
            (!key.ctrl && !key.alt && (key.vk=='C' || key.vk=='K' || key.vk==VK_F2 ||
                key.vk==VK_OEM_4 || key.vk==VK_OEM_6 || key.vk==VK_OEM_PLUS || key.vk==VK_OEM_MINUS)) ||
            key.canonical == "Ctrl+A" || key.canonical == "Shift+B" || key.canonical == "Alt+B" ||
            (!key.ctrl && !key.alt && (key.vk == 'A' || key.vk == 'W' || key.vk == 'S' ||
             key.vk == 'D' || (key.vk >= '1' && key.vk <= '9'))))) {
            return zh ? L"此键用于系统或选区操作" : L"Reserved for system or selection";
        }
        // 严格遵循 ShortcutScopeArbiter 作用域互斥矩阵：
        // 截屏/拼图/长截图模态期间底层已物理隔离普通全局热键（例如 F3 贴图绝不与全局 Pin Paste F3 冲突），
        // 仅拦截真正会并发抢键的作用域（如录屏中常驻的 RecordingActive 热键）。
        const auto candidateScope = toArbiterScope(cmd.scope);
        for (const auto& other : core::HotkeyManager::instance().getAllHotkeys()) {
            if (!core::ShortcutScopeArbiter::shouldCheckAgainstHotkeyManagerEntry(
                    candidateScope, other.scope, other.featureEnabled, other.armed)) {
                continue;
            }
            if (other.def.toString() == key.canonical && key.canonical != cmd.initial) {
                const std::wstring otherName = core::WinUtils::utf8ToWstring(other.name);
                return std::wstring(zh ? L"与录屏热键冲突 · " : L"Conflicts with recording shortcut: ") + otherName;
            }
        }
    }
    return {};
}

std::wstring assign(const Command& cmd, const CaptureActionShortcut& key, bool zh) {
    if (const auto err = validate(cmd, key, zh, /*enforceReservedCanvasKeys=*/true); !err.empty()) {
        return err;
    }
    if (cmd.scope == Record) {
        auto result = core::MessageBridge::instance().invokeHandler("hotkey.rebind",
            {{"name",std::string(cmd.id)},{"hotkey",key.canonical}});
        if (!result.is_object() || !result.value("success",false)) {
            const std::string detail = result.is_object() ? result.value("conflictWith", std::string{}) : std::string{};
            if (!detail.empty()) {
                return std::wstring(zh ? L"热键冲突 · " : L"Conflicts with ") + core::WinUtils::utf8ToWstring(detail);
            }
            return zh ? L"录屏热键被占用或不可用" : L"Recording shortcut unavailable";
        }
        return {};
    }
    if (!core::ConfigManager::instance().set(cmd.path, key.canonical)) {
        return zh ? L"保存失败" : L"Could not save shortcut";
    }
    // 双向通知前端设置页同步刷新截图内快捷键，消除弹窗与设置页状态滞后
    core::MessageBridge::instance().pushEvent("capture:shortcutsChanged", {
        {"id", std::string(cmd.id)},
        {"path", std::string(cmd.path)},
        {"hotkey", key.canonical}
    });
    return {};
}
} // namespace tools3000::capture::bindings
