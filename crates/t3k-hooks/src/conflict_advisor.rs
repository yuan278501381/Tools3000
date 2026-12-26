//! 快捷键外部冲突溯源与智能替代键推荐引擎 (Issue #538)。
//!
//! 工程红线：
//! 1. 进程快照严格仅调用 `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)` 纯内存枚举进程名，
//!    **严禁调用 `OpenProcess`**、零磁盘 I/O；
//! 2. 完整保留主流桌面软件默认全局快捷键指纹库 + 19 条 Windows 系统保留快捷键指纹；
//! 3. 肌肉记忆优先梯度生成最多 3 个即刻可用、通过安全策略与内外部冲突过滤的替代快捷键。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use crate::constants::{
    DEFAULT_MAX_CONFLICT_SUGGESTIONS, VK_DOWN, VK_F1, VK_F2, VK_F3, VK_F5, VK_F9, VK_F10, VK_F24,
    VK_LEFT, VK_OEM_3, VK_RIGHT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP, WIN_MOD_ALT,
    WIN_MOD_CONTROL, WIN_MOD_NONE, WIN_MOD_SHIFT, WIN_MOD_WIN,
};
use crate::policy::{
    HotkeyDef, ModKey, is_mainstream_app_conflict_chord, is_safe_standalone_virtual_key,
    is_valid_hotkey_main_virtual_key, normalize_process_name,
};

const MOD_NONE: u32 = WIN_MOD_NONE;
const MOD_ALT: u32 = WIN_MOD_ALT;
const MOD_CTRL: u32 = WIN_MOD_CONTROL;
const MOD_SHIFT: u32 = WIN_MOD_SHIFT;
const MOD_WIN: u32 = WIN_MOD_WIN;
const MOD_CTRL_ALT: u32 = MOD_CTRL | MOD_ALT;
const MOD_CTRL_SHIFT: u32 = MOD_CTRL | MOD_SHIFT;
const MOD_ALT_SHIFT: u32 = MOD_ALT | MOD_SHIFT;
const MOD_WIN_ALT: u32 = MOD_WIN | MOD_ALT;
const MOD_WIN_SHIFT: u32 = MOD_WIN | MOD_SHIFT;
const MOD_CTRL_WIN: u32 = MOD_CTRL | MOD_WIN;
const MOD_CTRL_ALT_SHIFT: u32 = MOD_CTRL | MOD_ALT | MOD_SHIFT;
const MOD_WIN_CTRL_ALT: u32 = MOD_WIN | MOD_CTRL | MOD_ALT;

/// 单条热键外部冲突综合诊断建议。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyConflictAdvice {
    /// 疑似占用者展示名称（空字符串表示未知）。
    pub suspected_occupant: String,
    /// 最多 `max_count` 个肌肉记忆优先的无冲突替代快捷键。
    pub suggested_alternatives: Vec<String>,
}

/// 第三方软件默认全局快捷键指纹条目。
#[derive(Debug, Clone, Copy)]
pub struct AppFingerprintEntry {
    pub exe_lower: &'static str,
    pub exe_display: &'static str,
    pub app_name_zh: &'static str,
    pub app_name_en: &'static str,
    pub mods: u32,
    pub vk: u32,
    pub double_tap: bool,
}

/// Windows 系统全局保留快捷键指纹条目。
#[derive(Debug, Clone, Copy)]
pub struct SystemReservedFingerprintEntry {
    pub mods: u32,
    pub vk: u32,
    pub label_zh: &'static str,
    pub label_en: &'static str,
}

/// 主流 Windows 桌面软件默认全局快捷键指纹库（按高频冲突辨识度排序）。
pub const APP_FINGERPRINTS: &[AppFingerprintEntry] = &[
    // 即时通讯与协作
    AppFingerprintEntry { exe_lower: "qq.exe", exe_display: "QQ.exe", app_name_zh: "QQ", app_name_en: "QQ", mods: MOD_CTRL_ALT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "qq.exe", exe_display: "QQ.exe", app_name_zh: "QQ", app_name_en: "QQ", mods: MOD_CTRL_ALT, vk: b'Z' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "qq.exe", exe_display: "QQ.exe", app_name_zh: "QQ", app_name_en: "QQ", mods: MOD_CTRL_ALT, vk: b'S' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "qq.exe", exe_display: "QQ.exe", app_name_zh: "QQ", app_name_en: "QQ", mods: MOD_CTRL_ALT, vk: b'O' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "tim.exe", exe_display: "TIM.exe", app_name_zh: "TIM", app_name_en: "TIM", mods: MOD_CTRL_ALT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "tim.exe", exe_display: "TIM.exe", app_name_zh: "TIM", app_name_en: "TIM", mods: MOD_CTRL_ALT, vk: b'Z' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "wechat.exe", exe_display: "WeChat.exe", app_name_zh: "微信", app_name_en: "WeChat", mods: MOD_ALT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "wechat.exe", exe_display: "WeChat.exe", app_name_zh: "微信", app_name_en: "WeChat", mods: MOD_CTRL_ALT, vk: b'W' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "weixin.exe", exe_display: "Weixin.exe", app_name_zh: "微信", app_name_en: "WeChat", mods: MOD_ALT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "weixin.exe", exe_display: "Weixin.exe", app_name_zh: "微信", app_name_en: "WeChat", mods: MOD_CTRL_ALT, vk: b'W' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "wxwork.exe", exe_display: "WXWork.exe", app_name_zh: "企业微信", app_name_en: "WeCom", mods: MOD_ALT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "wxwork.exe", exe_display: "WXWork.exe", app_name_zh: "企业微信", app_name_en: "WeCom", mods: MOD_ALT_SHIFT, vk: b'S' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "dingtalk.exe", exe_display: "DingTalk.exe", app_name_zh: "钉钉", app_name_en: "DingTalk", mods: MOD_CTRL_SHIFT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "feishu.exe", exe_display: "Feishu.exe", app_name_zh: "飞书", app_name_en: "Feishu", mods: MOD_CTRL_SHIFT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "feishu.exe", exe_display: "Feishu.exe", app_name_zh: "飞书", app_name_en: "Feishu", mods: MOD_ALT_SHIFT, vk: b'A' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "lark.exe", exe_display: "Lark.exe", app_name_zh: "Lark", app_name_en: "Lark", mods: MOD_CTRL_SHIFT, vk: b'A' as u32, double_tap: false },
    // 截图 / 贴图 / 录屏工具
    AppFingerprintEntry { exe_lower: "snipaste.exe", exe_display: "Snipaste.exe", app_name_zh: "Snipaste", app_name_en: "Snipaste", mods: MOD_NONE, vk: VK_F1, double_tap: false },
    AppFingerprintEntry { exe_lower: "snipaste.exe", exe_display: "Snipaste.exe", app_name_zh: "Snipaste", app_name_en: "Snipaste", mods: MOD_NONE, vk: VK_F3, double_tap: false },
    AppFingerprintEntry { exe_lower: "snipaste.exe", exe_display: "Snipaste.exe", app_name_zh: "Snipaste", app_name_en: "Snipaste", mods: MOD_SHIFT, vk: VK_F1, double_tap: false },
    AppFingerprintEntry { exe_lower: "snipaste.exe", exe_display: "Snipaste.exe", app_name_zh: "Snipaste", app_name_en: "Snipaste", mods: MOD_CTRL, vk: VK_F1, double_tap: false },
    AppFingerprintEntry { exe_lower: "snipaste.exe", exe_display: "Snipaste.exe", app_name_zh: "Snipaste", app_name_en: "Snipaste", mods: MOD_ALT, vk: VK_F1, double_tap: false },
    AppFingerprintEntry { exe_lower: "pixpin.exe", exe_display: "PixPin.exe", app_name_zh: "PixPin", app_name_en: "PixPin", mods: MOD_CTRL, vk: b'1' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "pixpin.exe", exe_display: "PixPin.exe", app_name_zh: "PixPin", app_name_en: "PixPin", mods: MOD_CTRL, vk: b'2' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "pixpin.exe", exe_display: "PixPin.exe", app_name_zh: "PixPin", app_name_en: "PixPin", mods: MOD_CTRL, vk: b'3' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "pixpin.exe", exe_display: "PixPin.exe", app_name_zh: "PixPin", app_name_en: "PixPin", mods: MOD_CTRL, vk: b'4' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "sharex.exe", exe_display: "ShareX.exe", app_name_zh: "ShareX", app_name_en: "ShareX", mods: MOD_NONE, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "sharex.exe", exe_display: "ShareX.exe", app_name_zh: "ShareX", app_name_en: "ShareX", mods: MOD_CTRL, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "sharex.exe", exe_display: "ShareX.exe", app_name_zh: "ShareX", app_name_en: "ShareX", mods: MOD_ALT, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "sharex.exe", exe_display: "ShareX.exe", app_name_zh: "ShareX", app_name_en: "ShareX", mods: MOD_SHIFT, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "sharex.exe", exe_display: "ShareX.exe", app_name_zh: "ShareX", app_name_en: "ShareX", mods: MOD_CTRL_SHIFT, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "fscapture.exe", exe_display: "FSCapture.exe", app_name_zh: "FastStone Capture", app_name_en: "FastStone Capture", mods: MOD_NONE, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "fscapture.exe", exe_display: "FSCapture.exe", app_name_zh: "FastStone Capture", app_name_en: "FastStone Capture", mods: MOD_CTRL, vk: VK_SNAPSHOT, double_tap: false },
    AppFingerprintEntry { exe_lower: "obs64.exe", exe_display: "obs64.exe", app_name_zh: "OBS Studio", app_name_en: "OBS Studio", mods: MOD_NONE, vk: VK_F9, double_tap: false },
    AppFingerprintEntry { exe_lower: "obs64.exe", exe_display: "obs64.exe", app_name_zh: "OBS Studio", app_name_en: "OBS Studio", mods: MOD_NONE, vk: VK_F10, double_tap: false },
    AppFingerprintEntry { exe_lower: "obs32.exe", exe_display: "obs32.exe", app_name_zh: "OBS Studio", app_name_en: "OBS Studio", mods: MOD_NONE, vk: VK_F9, double_tap: false },
    AppFingerprintEntry { exe_lower: "obs32.exe", exe_display: "obs32.exe", app_name_zh: "OBS Studio", app_name_en: "OBS Studio", mods: MOD_NONE, vk: VK_F10, double_tap: false },
    // 显卡浮层（NVIDIA / AMD）
    AppFingerprintEntry { exe_lower: "nvidia share.exe", exe_display: "NVIDIA Share.exe", app_name_zh: "NVIDIA Overlay", app_name_en: "NVIDIA Overlay", mods: MOD_ALT, vk: b'Z' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia share.exe", exe_display: "NVIDIA Share.exe", app_name_zh: "NVIDIA Overlay", app_name_en: "NVIDIA Overlay", mods: MOD_ALT, vk: VK_F1, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia share.exe", exe_display: "NVIDIA Share.exe", app_name_zh: "NVIDIA Overlay", app_name_en: "NVIDIA Overlay", mods: MOD_ALT, vk: VK_F9, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia share.exe", exe_display: "NVIDIA Share.exe", app_name_zh: "NVIDIA Overlay", app_name_en: "NVIDIA Overlay", mods: MOD_ALT, vk: VK_F10, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia share.exe", exe_display: "NVIDIA Share.exe", app_name_zh: "NVIDIA Overlay", app_name_en: "NVIDIA Overlay", mods: MOD_ALT, vk: b'R' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia overlay.exe", exe_display: "NVIDIA Overlay.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: b'Z' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia overlay.exe", exe_display: "NVIDIA Overlay.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: VK_F1, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia overlay.exe", exe_display: "NVIDIA Overlay.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: VK_F9, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia overlay.exe", exe_display: "NVIDIA Overlay.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: VK_F10, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvidia overlay.exe", exe_display: "NVIDIA Overlay.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: b'R' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvcontainer.exe", exe_display: "nvcontainer.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: b'Z' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvcontainer.exe", exe_display: "nvcontainer.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: VK_F9, double_tap: false },
    AppFingerprintEntry { exe_lower: "nvcontainer.exe", exe_display: "nvcontainer.exe", app_name_zh: "NVIDIA App", app_name_en: "NVIDIA App", mods: MOD_ALT, vk: VK_F10, double_tap: false },
    AppFingerprintEntry { exe_lower: "radeonsoftware.exe", exe_display: "RadeonSoftware.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_ALT, vk: b'R' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "radeonsoftware.exe", exe_display: "RadeonSoftware.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_ALT, vk: b'Z' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "radeonsoftware.exe", exe_display: "RadeonSoftware.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_CTRL_SHIFT, vk: b'O' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "radeonsoftware.exe", exe_display: "RadeonSoftware.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_CTRL_SHIFT, vk: b'E' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "radeonsoftware.exe", exe_display: "RadeonSoftware.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_CTRL_SHIFT, vk: b'S' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "amdrsserv.exe", exe_display: "AMDRSServ.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_ALT, vk: b'R' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "amdrsserv.exe", exe_display: "AMDRSServ.exe", app_name_zh: "AMD Adrenalin", app_name_en: "AMD Adrenalin", mods: MOD_CTRL_SHIFT, vk: b'O' as u32, double_tap: false },
    // 效率启动器与桌面增强工具
    AppFingerprintEntry { exe_lower: "powertoys.exe", exe_display: "PowerToys.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.exe", exe_display: "PowerToys.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_WIN_SHIFT, vk: b'T' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.exe", exe_display: "PowerToys.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_WIN_SHIFT, vk: b'C' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.exe", exe_display: "PowerToys.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_CTRL_WIN, vk: b'T' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.exe", exe_display: "PowerToys.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_WIN_CTRL_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.powerlauncher.exe", exe_display: "PowerToys.PowerLauncher.exe", app_name_zh: "PowerToys Run", app_name_en: "PowerToys Run", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.textextractor.exe", exe_display: "PowerToys.TextExtractor.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_WIN_SHIFT, vk: b'T' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "powertoys.colorpickerui.exe", exe_display: "PowerToys.ColorPickerUI.exe", app_name_zh: "PowerToys", app_name_en: "PowerToys", mods: MOD_WIN_SHIFT, vk: b'C' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "everything.exe", exe_display: "Everything.exe", app_name_zh: "Everything", app_name_en: "Everything", mods: MOD_CTRL_ALT, vk: b'F' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "everything.exe", exe_display: "Everything.exe", app_name_zh: "Everything", app_name_en: "Everything", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "everything64.exe", exe_display: "Everything64.exe", app_name_zh: "Everything", app_name_en: "Everything", mods: MOD_CTRL_ALT, vk: b'F' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "utools.exe", exe_display: "uTools.exe", app_name_zh: "uTools", app_name_en: "uTools", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "listary.exe", exe_display: "Listary.exe", app_name_zh: "Listary", app_name_en: "Listary", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "listary.exe", exe_display: "Listary.exe", app_name_zh: "Listary", app_name_en: "Listary", mods: MOD_CTRL, vk: 0, double_tap: true },
    AppFingerprintEntry { exe_lower: "flow.launcher.exe", exe_display: "Flow.Launcher.exe", app_name_zh: "Flow Launcher", app_name_en: "Flow Launcher", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "wox.exe", exe_display: "Wox.exe", app_name_zh: "Wox", app_name_en: "Wox", mods: MOD_ALT, vk: VK_SPACE, double_tap: false },
    AppFingerprintEntry { exe_lower: "ditto.exe", exe_display: "Ditto.exe", app_name_zh: "Ditto", app_name_en: "Ditto", mods: MOD_CTRL, vk: VK_OEM_3, double_tap: false },
    AppFingerprintEntry { exe_lower: "ditto.exe", exe_display: "Ditto.exe", app_name_zh: "Ditto", app_name_en: "Ditto", mods: MOD_ALT, vk: b'V' as u32, double_tap: false },
    // 开发工具与词典
    AppFingerprintEntry { exe_lower: "code.exe", exe_display: "Code.exe", app_name_zh: "VS Code", app_name_en: "VS Code", mods: MOD_CTRL_SHIFT, vk: b'P' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "cursor.exe", exe_display: "Cursor.exe", app_name_zh: "Cursor", app_name_en: "Cursor", mods: MOD_CTRL_SHIFT, vk: b'P' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "youdaodict.exe", exe_display: "YoudaoDict.exe", app_name_zh: "有道词典", app_name_en: "Youdao Dict", mods: MOD_CTRL_ALT, vk: b'D' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "youdaodict.exe", exe_display: "YoudaoDict.exe", app_name_zh: "有道词典", app_name_en: "Youdao Dict", mods: MOD_CTRL_ALT, vk: b'M' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "eudic.exe", exe_display: "eudic.exe", app_name_zh: "欧路词典", app_name_en: "Eudic", mods: MOD_CTRL_ALT, vk: b'D' as u32, double_tap: false },
    // 音乐播放器全局媒体热键
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: VK_LEFT, double_tap: false },
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: VK_RIGHT, double_tap: false },
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: VK_UP, double_tap: false },
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: VK_DOWN, double_tap: false },
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: b'P' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: b'D' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "cloudmusic.exe", exe_display: "cloudmusic.exe", app_name_zh: "网易云音乐", app_name_en: "NetEase Cloud Music", mods: MOD_CTRL_ALT, vk: b'L' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "qqmusic.exe", exe_display: "QQMusic.exe", app_name_zh: "QQ音乐", app_name_en: "QQ Music", mods: MOD_CTRL_ALT, vk: VK_LEFT, double_tap: false },
    AppFingerprintEntry { exe_lower: "qqmusic.exe", exe_display: "QQMusic.exe", app_name_zh: "QQ音乐", app_name_en: "QQ Music", mods: MOD_CTRL_ALT, vk: VK_RIGHT, double_tap: false },
    AppFingerprintEntry { exe_lower: "qqmusic.exe", exe_display: "QQMusic.exe", app_name_zh: "QQ音乐", app_name_en: "QQ Music", mods: MOD_CTRL_ALT, vk: VK_UP, double_tap: false },
    AppFingerprintEntry { exe_lower: "qqmusic.exe", exe_display: "QQMusic.exe", app_name_zh: "QQ音乐", app_name_en: "QQ Music", mods: MOD_CTRL_ALT, vk: VK_DOWN, double_tap: false },
    AppFingerprintEntry { exe_lower: "qqmusic.exe", exe_display: "QQMusic.exe", app_name_zh: "QQ音乐", app_name_en: "QQ Music", mods: MOD_CTRL_ALT, vk: b'P' as u32, double_tap: false },
    AppFingerprintEntry { exe_lower: "qqmusic.exe", exe_display: "QQMusic.exe", app_name_zh: "QQ音乐", app_name_en: "QQ Music", mods: MOD_CTRL_ALT, vk: VK_F5, double_tap: false },
    AppFingerprintEntry { exe_lower: "kugou.exe", exe_display: "KuGou.exe", app_name_zh: "酷狗音乐", app_name_en: "KuGou Music", mods: MOD_ALT, vk: VK_LEFT, double_tap: false },
    AppFingerprintEntry { exe_lower: "kugou.exe", exe_display: "KuGou.exe", app_name_zh: "酷狗音乐", app_name_en: "KuGou Music", mods: MOD_ALT, vk: VK_RIGHT, double_tap: false },
    AppFingerprintEntry { exe_lower: "kugou.exe", exe_display: "KuGou.exe", app_name_zh: "酷狗音乐", app_name_en: "KuGou Music", mods: MOD_ALT, vk: VK_F5, double_tap: false },
];

/// 19 条 Windows 系统全局保留快捷键指纹库（兜底识别，无需特定三方进程）。
pub const SYSTEM_RESERVED_FINGERPRINTS: [SystemReservedFingerprintEntry; 19] = [
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'V' as u32, label_zh: "Windows 系统（剪贴板历史）", label_en: "Windows System (Clipboard History)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN_SHIFT, vk: b'S' as u32, label_zh: "Windows 系统（系统截图工具）", label_en: "Windows System (Snipping Tool)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'E' as u32, label_zh: "Windows 系统（文件资源管理器）", label_en: "Windows System (File Explorer)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'D' as u32, label_zh: "Windows 系统（显示桌面）", label_en: "Windows System (Show Desktop)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'L' as u32, label_zh: "Windows 系统（锁屏）", label_en: "Windows System (Lock Screen)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'S' as u32, label_zh: "Windows 系统（系统搜索）", label_en: "Windows System (Windows Search)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'R' as u32, label_zh: "Windows 系统（运行对话框）", label_en: "Windows System (Run Dialog)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'G' as u32, label_zh: "Windows 系统（Xbox Game Bar）", label_en: "Windows System (Xbox Game Bar)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'A' as u32, label_zh: "Windows 系统（快速设置）", label_en: "Windows System (Quick Settings)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'N' as u32, label_zh: "Windows 系统（通知中心）", label_en: "Windows System (Notification Center)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'I' as u32, label_zh: "Windows 系统（系统设置）", label_en: "Windows System (Windows Settings)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'P' as u32, label_zh: "Windows 系统（投影切换）", label_en: "Windows System (Project)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'K' as u32, label_zh: "Windows 系统（无线投放）", label_en: "Windows System (Cast)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'W' as u32, label_zh: "Windows 系统（小组件）", label_en: "Windows System (Widgets)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'X' as u32, label_zh: "Windows 系统（快捷菜单）", label_en: "Windows System (Quick Link Menu)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: b'H' as u32, label_zh: "Windows 系统（语音输入）", label_en: "Windows System (Voice Typing)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: VK_TAB, label_zh: "Windows 系统（任务视图）", label_en: "Windows System (Task View)" },
    SystemReservedFingerprintEntry { mods: MOD_WIN, vk: VK_SPACE, label_zh: "Windows 系统（切换输入法）", label_en: "Windows System (Switch Input Language)" },
    SystemReservedFingerprintEntry { mods: MOD_NONE, vk: VK_SNAPSHOT, label_zh: "Windows 系统（系统截图工具）", label_en: "Windows System (Snipping Tool)" },
];

/// 纯内存采集当前运行中进程的可执行文件名快照（小写去重）。
///
/// 严守 #538 铁律：仅调用 `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`，
/// 严禁 `OpenProcess` 读取路径或权限探测，零磁盘 I/O。
pub fn snapshot_running_process_names_lower() -> Vec<String> {
    let mut names = Vec::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return names;
    };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_invalid() {
        return names;
    }

    let mut seen = HashSet::new();
    let mut pe = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    unsafe {
        if Process32FirstW(snapshot, &mut pe).is_ok() {
            loop {
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                if end > 0 {
                    let s = String::from_utf16_lossy(&pe.szExeFile[..end]).to_ascii_lowercase();
                    if !s.is_empty() && seen.insert(s.clone()) {
                        names.push(s);
                    }
                }
                if Process32NextW(snapshot, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    names
}

fn format_occupant_display(name: &str, exe_display: &str) -> String {
    if exe_display.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({exe_display})")
    }
}

/// 纯函数：根据目标快捷键定义与当前运行中进程名列表，推断疑似占用软件显示名称。
/// 未命中任何已知指纹时返回空字符串。
pub fn infer_suspected_occupant(
    def: &HotkeyDef,
    running_exe_names_lower: &[String],
    prefer_zh: bool,
) -> String {
    if def.is_empty() {
        return String::new();
    }

    let def_mods = def.modifiers.bits();
    let def_double_tap = def.is_double_tap();

    if !running_exe_names_lower.is_empty() {
        let running_set: HashSet<String> = running_exe_names_lower
            .iter()
            .map(|raw| normalize_process_name(raw))
            .filter(|s| !s.is_empty())
            .collect();

        for fp in APP_FINGERPRINTS {
            if fp.double_tap == def_double_tap
                && fp.mods == def_mods
                && fp.vk == def.virtual_key
                && running_set.contains(fp.exe_lower)
            {
                let label = if prefer_zh {
                    fp.app_name_zh
                } else {
                    fp.app_name_en
                };
                return format_occupant_display(label, fp.exe_display);
            }
        }
    }

    if !def_double_tap {
        for sys in &SYSTEM_RESERVED_FINGERPRINTS {
            if sys.mods == def_mods && sys.vk == def.virtual_key {
                return if prefer_zh {
                    sys.label_zh.to_string()
                } else {
                    sys.label_en.to_string()
                };
            }
        }
    }

    String::new()
}

/// 实机便捷入口：采集进程快照后推断疑似占用软件显示名称。
pub fn infer_suspected_occupant_live(def: &HotkeyDef, prefer_zh: bool) -> String {
    if def.is_empty() {
        return String::new();
    }
    let snapshot = snapshot_running_process_names_lower();
    infer_suspected_occupant(def, &snapshot, prefer_zh)
}

fn is_avoided_recommendation_chord(cand: &HotkeyDef) -> bool {
    if cand.is_double_tap() {
        return false;
    }
    let mods = cand.modifiers.bits();
    if SYSTEM_RESERVED_FINGERPRINTS
        .iter()
        .any(|sys| sys.mods == mods && sys.vk == cand.virtual_key)
    {
        return true;
    }
    if mods == MOD_WIN {
        return true;
    }
    if mods == MOD_WIN_ALT && (cand.virtual_key == b'R' as u32 || cand.virtual_key == b'G' as u32) {
        return true;
    }
    false
}

fn is_internal_used(cand: &HotkeyDef, internal_used: &[HotkeyDef]) -> bool {
    internal_used
        .iter()
        .any(|used| !used.is_empty() && cand.chord_equals_ignore_side(used))
}

/// 智能推荐无冲突替代快捷键（肌肉记忆优先，默认最多 3 个）。
pub fn suggest_conflict_free_alternatives<F>(
    desired: &HotkeyDef,
    internal_used: &[HotkeyDef],
    mut is_externally_occupied: F,
    max_count: usize,
) -> Vec<String>
where
    F: FnMut(&HotkeyDef) -> bool,
{
    let mut results = Vec::new();
    if max_count == 0 || desired.is_empty() {
        return results;
    }
    results.reserve(max_count);

    let mut emitted = HashSet::with_capacity(max_count * 2);

    let mut try_add = |cand: HotkeyDef| -> bool {
        if results.len() >= max_count {
            return true;
        }
        if cand.is_empty() || cand.chord_equals_ignore_side(desired) {
            return false;
        }
        if !cand.is_permitted_by_policy(false) {
            return false;
        }
        if is_avoided_recommendation_chord(&cand) {
            return false;
        }
        if is_internal_used(&cand, internal_used) {
            return false;
        }
        let text = cand.to_display_string();
        if text.is_empty() || emitted.contains(&text) {
            return false;
        }
        if is_externally_occupied(&cand) {
            return false;
        }
        emitted.insert(text.clone());
        results.push(text);
        results.len() >= max_count
    };

    // 1. 双击修饰键冲突：优先推荐其他修饰键双击 + Ctrl+Alt+Space
    if desired.is_double_tap() {
        let double_tap_fallbacks = [
            HotkeyDef::double_tap_mod(ModKey::ALT, 0),
            HotkeyDef::double_tap_mod(ModKey::CTRL, 0),
            HotkeyDef::double_tap_mod(ModKey::SHIFT, 0),
            HotkeyDef::new(ModKey(MOD_CTRL_ALT), VK_SPACE),
        ];
        for cand in double_tap_fallbacks {
            if try_add(cand) {
                return results;
            }
        }
    } else if desired.virtual_key != 0 && is_valid_hotkey_main_virtual_key(desired.virtual_key) {
        let vk = desired.virtual_key;
        let orig_mods = desired.modifiers.bits();
        let is_bare_func = orig_mods == MOD_NONE && is_safe_standalone_virtual_key(vk);
        let is_func = (VK_F1..=VK_F24).contains(&vk) || vk == VK_SNAPSHOT;

        // 2. 保持原主键肌肉记忆优先
        let mut mod_order: Vec<u32> = if is_bare_func {
            vec![
                MOD_ALT,
                MOD_CTRL,
                MOD_SHIFT,
                MOD_CTRL_ALT,
                MOD_ALT_SHIFT,
                MOD_WIN_ALT,
                MOD_CTRL_SHIFT,
                MOD_WIN_SHIFT,
                MOD_CTRL_ALT_SHIFT,
            ]
        } else if vk == VK_SPACE {
            vec![
                MOD_CTRL_ALT,
                MOD_ALT_SHIFT,
                MOD_WIN_ALT,
                MOD_CTRL_SHIFT,
                MOD_WIN_SHIFT,
                MOD_CTRL_WIN,
                MOD_CTRL_ALT_SHIFT,
            ]
        } else {
            let mut order = if is_mainstream_app_conflict_chord(MOD_CTRL_SHIFT, vk, false) {
                vec![
                    MOD_CTRL_ALT,
                    MOD_ALT_SHIFT,
                    MOD_WIN_ALT,
                    MOD_WIN_SHIFT,
                    MOD_CTRL_WIN,
                    MOD_CTRL_ALT_SHIFT,
                    MOD_CTRL_SHIFT,
                ]
            } else {
                vec![
                    MOD_CTRL_ALT,
                    MOD_ALT_SHIFT,
                    MOD_CTRL_SHIFT,
                    MOD_WIN_ALT,
                    MOD_WIN_SHIFT,
                    MOD_CTRL_WIN,
                    MOD_CTRL_ALT_SHIFT,
                ]
            };
            if is_func {
                order.insert(0, MOD_ALT);
                order.insert(1, MOD_CTRL);
            }
            order
        };

        for m in mod_order.drain(..) {
            if try_add(HotkeyDef::new(ModKey(m), vk)) {
                return results;
            }
        }

        // 3. F1..F9 补充同数字键 Alt+N / Ctrl+Alt+N / Alt+Shift+N
        if (VK_F1..=VK_F9).contains(&vk) {
            let digit_vk = b'1' as u32 + (vk - VK_F1);
            for m in [MOD_ALT, MOD_CTRL_ALT, MOD_ALT_SHIFT] {
                if try_add(HotkeyDef::new(ModKey(m), digit_vk)) {
                    return results;
                }
            }
        }
    }

    // 4. 终极兜底池
    const FALLBACK_POOL: [(u32, u32); 12] = [
        (MOD_CTRL_ALT, VK_F1),
        (MOD_CTRL_ALT, VK_F2),
        (MOD_CTRL_ALT, VK_F3),
        (MOD_ALT_SHIFT, VK_F1),
        (MOD_ALT_SHIFT, VK_F2),
        (MOD_ALT_SHIFT, VK_F3),
        (MOD_CTRL_ALT, b'1' as u32),
        (MOD_CTRL_ALT, b'2' as u32),
        (MOD_CTRL_ALT, b'3' as u32),
        (MOD_ALT_SHIFT, b'1' as u32),
        (MOD_ALT_SHIFT, b'2' as u32),
        (MOD_ALT_SHIFT, b'3' as u32),
    ];
    for (m, vk) in FALLBACK_POOL {
        if try_add(HotkeyDef::new(ModKey(m), vk)) {
            return results;
        }
    }

    results
}

/// 综合诊断入口：一次产出疑似占用者 + 最多 `max_count` 个替代键。
pub fn diagnose_external_conflict<F>(
    desired: &HotkeyDef,
    internal_used: &[HotkeyDef],
    running_exe_names_lower: &[String],
    is_externally_occupied: F,
    max_count: usize,
    prefer_zh: bool,
) -> HotkeyConflictAdvice
where
    F: FnMut(&HotkeyDef) -> bool,
{
    if desired.is_empty() {
        return HotkeyConflictAdvice::default();
    }
    HotkeyConflictAdvice {
        suspected_occupant: infer_suspected_occupant(desired, running_exe_names_lower, prefer_zh),
        suggested_alternatives: suggest_conflict_free_alternatives(
            desired,
            internal_used,
            is_externally_occupied,
            max_count,
        ),
    }
}

/// 便捷默认最大推荐数包装。
pub fn diagnose_external_conflict_default<F>(
    desired: &HotkeyDef,
    internal_used: &[HotkeyDef],
    running_exe_names_lower: &[String],
    is_externally_occupied: F,
    prefer_zh: bool,
) -> HotkeyConflictAdvice
where
    F: FnMut(&HotkeyDef) -> bool,
{
    diagnose_external_conflict(
        desired,
        internal_used,
        running_exe_names_lower,
        is_externally_occupied,
        DEFAULT_MAX_CONFLICT_SUGGESTIONS,
        prefer_zh,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_reserved_fingerprints_has_exact_19_entries() {
        assert_eq!(SYSTEM_RESERVED_FINGERPRINTS.len(), 19);
    }

    #[test]
    fn infers_running_app_occupant_and_falls_back_to_system_reserved() {
        let qq_hotkey = HotkeyDef::from_str_def("Ctrl+Alt+A").unwrap();
        let running = vec!["Explorer.exe".to_string(), "QQ.exe".to_string()];
        assert_eq!(
            infer_suspected_occupant(&qq_hotkey, &running, true),
            "QQ (QQ.exe)"
        );

        let win_v = HotkeyDef::from_str_def("Win+V").unwrap();
        assert!(infer_suspected_occupant(&win_v, &[], true).contains("剪贴板历史"));
        assert!(infer_suspected_occupant(&win_v, &[], false).contains("Clipboard History"));
    }

    #[test]
    fn suggests_up_to_three_muscle_memory_alternatives_excluding_conflicts() {
        let f1 = HotkeyDef::from_str_def("F1").unwrap();
        let used = vec![HotkeyDef::from_str_def("Alt+F1").unwrap()];
        let alts = suggest_conflict_free_alternatives(
            &f1,
            &used,
            |cand| cand.to_display_string() == "Ctrl+F1",
            3,
        );
        assert_eq!(alts.len(), 3);
        assert!(!alts.iter().any(|s| s == "F1" || s == "Alt+F1" || s == "Ctrl+F1"));
        // F1 肌肉记忆优先保留 F1 主键
        assert_eq!(alts[0], "Shift+F1");
        assert_eq!(alts[1], "Ctrl+Alt+F1");
        assert_eq!(alts[2], "Alt+Shift+F1");
    }

    #[test]
    fn real_toolhelp_process_snapshot_returns_non_empty_lowercase_unique_names() {
        let names = snapshot_running_process_names_lower();
        assert!(!names.is_empty(), "ToolHelp32 snapshot should capture running processes");
        let unique: HashSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
        assert!(names.iter().all(|n| n == &n.to_ascii_lowercase()));
    }
}
