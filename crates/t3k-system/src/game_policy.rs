//! 四重正交游戏运行时探测纯策略单一事实源 (SSOT)。
//!
//! 100% 移植原 C++ `src/core/utils/GameRuntimePolicy.h`：
//! 1. **严防误杀生产力软件**：绝不将 `d3d11.dll`/`d3d12.dll`/`dxgi.dll`/`d2d1.dll`/`opengl32.dll`/`vulkan-1.dll`
//!    等通用图形加速库作为游戏判据，并精确排除 Steam/Epic/WeGame/Battle.net/Riot/OBS/Discord 等启动器与工具；
//! 2. **四重正交信号**：
//!    - 信号 1：高置信度游戏专属运行时 DLL（DirectDraw / DirectInput / XInput / D3DX9..11 / UnityPlayer / Steam / FMOD / PhysX）；
//!    - 信号 2：专属游戏引擎窗口类名（剔除通用 `SDL_app`/`GLFW30`/`LWJGL` 防误伤 scrcpy）；
//!    - 信号 3：显式竞技/经典单机/模拟器进程清单 + 严格游戏本体库子目录判定；
//!    - 信号 4：前台光标被 `ClipCursor` 囚禁在窗口内的纯几何判据。

use serde::{Deserialize, Serialize};

/// 跨平台纯数值矩形原语（像素坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectPx {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }
}

fn extract_base_name(path_or_name: &str) -> &str {
    match path_or_name.rfind(['\\', '/']) {
        Some(pos) => &path_or_name[pos + 1..],
        None => path_or_name,
    }
}

fn find_ignore_case_normalized_path(path: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let norm_path = path.replace('/', "\\").to_lowercase();
    let norm_needle = needle.replace('/', "\\").to_lowercase();
    norm_path.find(&norm_needle)
}

fn contains_ignore_case_normalized_path(path: &str, needle: &str) -> bool {
    find_ignore_case_normalized_path(path, needle).is_some()
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn ends_with_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len() && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

const EXACT_GAME_MODULES: &[&str] = &[
    // 经典老游戏图形/视频/音频引擎（覆盖《英雄无敌3》及 1995~2010 经典单机与 Mod）
    "ddraw.dll",
    "d3d8.dll",
    "d3dim.dll",
    "d3dim700.dll",
    "glide.dll",
    "glide2x.dll",
    "glide3x.dll",
    "mss32.dll",
    "mss64.dll",
    "binkw32.dll",
    "bink2w32.dll",
    "bink2w64.dll",
    "smackw32.dll",
    "_hd3_.dll",
    "hd_cr.dll",
    // 游戏专属输入库（DirectInput / XInput / GameInput）
    "dinput.dll",
    "dinput8.dll",
    "xinput1_3.dll",
    "xinput1_4.dll",
    "xinput9_1_0.dll",
    "gameinput.dll",
    // 主流游戏引擎与发行平台 SDK
    "unityplayer.dll",
    "steam_api.dll",
    "steam_api64.dll",
    "eossdk-win64-shipping.dll",
    "eossdk-win32-shipping.dll",
    "galaxy.dll",
    "galaxy64.dll",
    "fmod.dll",
    "fmodex.dll",
    "fmodex64.dll",
    "fmodstudio.dll",
    "fmodl.dll",
    "fmod64.dll",
    "openal32.dll",
    "soft_oal.dll",
    "physx3_x64.dll",
    "physx3_x86.dll",
    "physx_64.dll",
    "physx_32.dll",
    "physxcommon_64.dll",
    "physxloader.dll",
    "nvphysx64.dll",
    "aksoundengine.dll",
];

/// 信号 1：判定模块名是否属于高置信度「游戏专属运行时 DLL」。
/// 严禁纳入 `d3d11.dll`/`d3d12.dll`/`dxgi.dll`/`d2d1.dll`/`opengl32.dll`/`vulkan-1.dll` 等通用库。
pub fn is_dedicated_game_runtime_module_name(module_path_or_name: &str) -> bool {
    let mod_name = extract_base_name(module_path_or_name);
    if mod_name.is_empty() {
        return false;
    }
    if EXACT_GAME_MODULES
        .iter()
        .any(|&cand| mod_name.eq_ignore_ascii_case(cand))
    {
        return true;
    }
    ends_with_ignore_ascii_case(mod_name, ".dll")
        && (starts_with_ignore_ascii_case(mod_name, "d3dx9_")
            || starts_with_ignore_ascii_case(mod_name, "d3dx10_")
            || starts_with_ignore_ascii_case(mod_name, "d3dx11_"))
}

const DEDICATED_WINDOWED_GAME_CLASSES: &[&str] = &[
    "Valve001",
    "Source2WndClass",
    "UnityWndClass",
    "UnrealWindow",
    "RiotWindowClass",
    "CryENGINE",
    "D3DWindow",
    "Direct3DWindowClass",
    "D3D11_GameWindow",
    "D3D12_GameWindow",
    "grcWindow",
    "CreationEngine",
    "REEngine",
    "AnvilNext",
    "Prism3D",
    "Heroes3",
    "Heroes III",
    "Warcraft III",
    "Red Alert 2",
    "Yuri's Revenge",
];

/// 信号 2：判定窗口类名是否属于「100% 专属游戏窗口类」（排除通用 `SDL_app` / `GLFW30` / `LWJGL`）。
pub fn is_dedicated_windowed_game_class_name(cls: &str) -> bool {
    !cls.is_empty()
        && DEDICATED_WINDOWED_GAME_CLASSES
            .iter()
            .any(|&cand| cls.eq_ignore_ascii_case(cand))
}

const CLASSIC_OR_INDIE_GAME_PROCESSES: &[&str] = &[
    // 《英雄无敌3》原版 / HD Mod / HotA / Era / WoG / VCMI 全系
    "heroes3.exe",
    "heroes3 hd.exe",
    "heroes3_hd.exe",
    "h3hota.exe",
    "h3hota hd.exe",
    "h3hota_hd.exe",
    "h3era.exe",
    "h3era hd.exe",
    "h3era_hd.exe",
    "h3wog.exe",
    "h3sod.exe",
    "h3ab.exe",
    "h3blade.exe",
    "h3complete.exe",
    "vcmi_client.exe",
    // 红警 / 星际 / 魔兽 / 帝国时代 / 文明 / P社四萌 / 暗黑2 / 城市模拟 / 全战
    "ra2.exe",
    "ra2md.exe",
    "yuri.exe",
    "gamemd.exe",
    "ra3.exe",
    "starcraft.exe",
    "broodwar.exe",
    "warcraft iii.exe",
    "frozen throne.exe",
    "empires2.exe",
    "age2_x1.exe",
    "aoe2de_s.exe",
    "aoe3de_s.exe",
    "reliccardinal.exe",
    "civilizationv.exe",
    "civilizationv_dx11.exe",
    "civilizationvi.exe",
    "civilizationvi_dx12.exe",
    "civ7_win64_dx12_finalrelease.exe",
    "civ7_win64_vulkan_finalrelease.exe",
    "stellaris.exe",
    "eu4.exe",
    "hoi4.exe",
    "ck3.exe",
    "victoria3.exe",
    "diablo ii.exe",
    "d2r.exe",
    "simcity 4.exe",
    "cities.exe",
    "cities2.exe",
    "oxygennotincluded.exe",
    "subnautica.exe",
    "dontstarve_steam.exe",
    "projectzomboid64.exe",
    "totalwar.exe",
    "warhammer3.exe",
    "three_kingdoms.exe",
    // 主流主机/街机模拟器
    "retroarch.exe",
    "dolphin.exe",
    "pcsx2-qt.exe",
    "pcsx2.exe",
    "ppssppwindows64.exe",
    "ppssppwindows.exe",
    "rpcs3.exe",
    "ryujinx.exe",
    "yuzu.exe",
    "cemu.exe",
    "citra-qt.exe",
    "melonds.exe",
    "mame.exe",
    "duckstation-qt-x64-releaseltcg.exe",
];

/// 经典策略 / RTS / RPG / 模拟器游戏进程清单。
pub fn is_classic_or_indie_game_process_name(process_path_or_name: &str) -> bool {
    let proc_file = extract_base_name(process_path_or_name);
    !proc_file.is_empty()
        && CLASSIC_OR_INDIE_GAME_PROCESSES
            .iter()
            .any(|&cand| proc_file.eq_ignore_ascii_case(cand))
}

const EXPLICIT_LAUNCHERS_AND_UTILITIES: &[&str] = &[
    // Steam
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamclient.exe",
    "gameoverlayui.exe",
    "steamerrorreporter.exe",
    // Epic Games
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "unrealcefsubp.exe",
    "eosoverlayrenderer-win64-shipping.exe",
    "eosoverlayrenderer-win32-shipping.exe",
    // WeGame / Tencent / TGP 生态客户端与辅助组件
    "wegame.exe",
    "wegame_client.exe",
    "wegame_helper.exe",
    "wegame_browser.exe",
    "wegameui.exe",
    "rail.exe",
    "tgp_daemon.exe",
    "tgp_browser.exe",
    "tgp_gamead.exe",
    "qbclient.exe",
    "crossproxy.exe",
    "tencentdl.exe",
    "tenio_dl.exe",
    "tenio_dl_proxy.exe",
    "tphelper.exe",
    "tcls.exe",
    "zfgamebrowser.exe",
    // Battle.net / Blizzard
    "battle.net.exe",
    "battle.net helper.exe",
    "bnethelper.exe",
    "agent.exe",
    "blizzarderror.exe",
    // GOG Galaxy
    "galaxyclient.exe",
    "galaxyclienthelper.exe",
    "goggalaxy.exe",
    "galaxycommunication.exe",
    // EA / Origin
    "eaapp.exe",
    "eadesktop.exe",
    "eabackgroundservice.exe",
    "eaconnect_microsoft.exe",
    "ealocalhostsvc.exe",
    "origin.exe",
    "originwebhelperservice.exe",
    // Ubisoft
    "upc.exe",
    "ubisoftconnect.exe",
    "uplay.exe",
    "uplaywebcore.exe",
    "ubisoftgamelauncher.exe",
    // Riot / League Client (非游戏对局本体)
    "riotclientservices.exe",
    "riotclientux.exe",
    "riotclientuxrender.exe",
    "riotclientcrashhandler.exe",
    "leagueclient.exe",
    "leagueclientux.exe",
    "leagueclientuxrender.exe",
    // Xbox / Microsoft Gaming
    "xboxpcapp.exe",
    "xboxapp.exe",
    "gamingservices.exe",
    "gamingservicesnet.exe",
    "gamebar.exe",
    "gamebarftserver.exe",
    // HoYoPlay / 通用启动器 / 语音 / 超频 / 壁纸 / 录屏工具
    "hyp.exe",
    "launcher.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "ui32.exe",
    "webwallpaper32.exe",
    "losslessscaling.exe",
    "obs64.exe",
    "obs32.exe",
    "discord.exe",
    "kook.exe",
    "yy.exe",
    "teamspeak3.exe",
    "msi afterburner.exe",
    "rtss.exe",
    "playnite.desktopapp.exe",
    "playnite.fullscreenapp.exe",
];

/// 精确枚举的已知游戏平台启动器、商城、内嵌浏览器、更新器与非游戏辅助工具。
pub fn is_explicit_platform_launcher_or_utility_process_name(process_path_or_name: &str) -> bool {
    let proc_file = extract_base_name(process_path_or_name);
    !proc_file.is_empty()
        && EXPLICIT_LAUNCHERS_AND_UTILITIES
            .iter()
            .any(|&util| proc_file.eq_ignore_ascii_case(util))
}

const EXPLICIT_GAME_PROCESSES: &[&str] = &[
    "dota2.exe",
    "cs2.exe",
    "csgo.exe",
    "hl2.exe",
    "deadlock.exe",
    "project8.exe",
    "league of legends.exe",
    "lol.exe",
    "valorant.exe",
    "valorant-win64-shipping.exe",
    "overwatch.exe",
    "wow.exe",
    "wowclassic.exe",
    "diablo iv.exe",
    "diablo iii64.exe",
    "hearthstone.exe",
    "sc2_x64.exe",
    "sc2.exe",
    "war3.exe",
    "r5apex.exe",
    "tslgame.exe",
    "pubg.exe",
    "narakabladepoint.exe",
    "naraka.exe",
    "crossfire.exe",
    "crossfire_x64.exe",
    "dnf.exe",
    "jx3clientx64.exe",
    "ffxiv_dx11.exe",
    "ffxiv.exe",
    "gw2-64.exe",
    "lostark.exe",
    "client.bin",
    "aion.bin",
    "game.bin",
    "genshinimpact.exe",
    "yuanshen.exe",
    "starrail.exe",
    "zenlesszonezero.exe",
    "bh3.exe",
    "b1-win64-shipping.exe",
    "eldenring.exe",
    "sekiro.exe",
    "darksoulsiii.exe",
    "armoredcore6.exe",
    "cyberpunk2077.exe",
    "witcher3.exe",
    "bg3.exe",
    "bg3_dx11.exe",
    "rdr2.exe",
    "gtav.exe",
    "gta5.exe",
    "playgtav.exe",
    "monsterhunterworld.exe",
    "monsterhunterrise.exe",
    "monsterhunterwilds.exe",
    "re4.exe",
    "re8.exe",
    "streetfighter6.exe",
    "pathofexile_x64.exe",
    "pathofexile.exe",
    "pathofexilesteam.exe",
    "pathofexile2.exe",
    "destiny2.exe",
    "warframe.x64.exe",
    "helldivers2.exe",
    "palworld-win64-shipping.exe",
    "client-win64-shipping.exe",
    "deltaforceclient-win64-shipping.exe",
    "fc24.exe",
    "fc25.exe",
    "nba2k24.exe",
    "nba2k25.exe",
    "forzahorizon5.exe",
    "forzahorizon4.exe",
    "flightsimulator.exe",
    "minecraft.windows.exe",
    "terraria.exe",
    "stardew valley.exe",
    "factorio.exe",
    "rimworldwin64.exe",
    "dontstarve_steam_x64.exe",
    "hollow_knight.exe",
    "hades.exe",
    "hades2.exe",
    "celeste.exe",
    "balatro.exe",
    "slaythespire.exe",
    "deadbydaylight-win64-shipping.exe",
    "rainbowsix.exe",
    "rainbowsix_vulkan.exe",
    "bf2042.exe",
    "bfv.exe",
    "bf1.exe",
    "cod.exe",
    "ModernWarfare.exe",
    "BlackOpsColdWar.exe",
];

/// 显式已知竞技/3D/经典单机游戏本体进程识别（严格排除已知平台/Overlay 非游戏进程）。
pub fn is_explicit_game_process_name(process_path_or_name: &str) -> bool {
    let proc_file = extract_base_name(process_path_or_name);
    if proc_file.is_empty() || is_explicit_platform_launcher_or_utility_process_name(proc_file) {
        return false;
    }
    if EXPLICIT_GAME_PROCESSES
        .iter()
        .any(|&g| proc_file.eq_ignore_ascii_case(g))
    {
        return true;
    }
    if ends_with_ignore_ascii_case(proc_file, "-win64-shipping.exe")
        || ends_with_ignore_ascii_case(proc_file, "-win32-shipping.exe")
    {
        return true;
    }
    is_classic_or_indie_game_process_name(proc_file)
}

const HELPER_SUFFIXES: &[&str] = &[
    "webhelper.exe",
    "cefsubp.exe",
    "cefsubprocess.exe",
    "cefprocess.exe",
    "browser.exe",
    "updater.exe",
    "launcher.exe",
    "crashhandler.exe",
    "crashreporter.exe",
    "bugreporter.exe",
    "uxrender.exe",
    "uxrenderer.exe",
    "downloader.exe",
];

/// 典型启动器 / 内嵌浏览器 / 更新器 / 崩溃上报器后缀模式识别（严格排除已注册游戏本体）。
pub fn is_launcher_or_helper_suffix_process_name(process_path_or_name: &str) -> bool {
    let proc_file = extract_base_name(process_path_or_name);
    if proc_file.is_empty() || is_explicit_game_process_name(proc_file) {
        return false;
    }
    HELPER_SUFFIXES
        .iter()
        .any(|&suffix| ends_with_ignore_ascii_case(proc_file, suffix))
}

/// 综合判定是否为非游戏平台启动器 / 商城 / CEF 辅助进程。
pub fn is_non_game_launcher_or_utility_process_name(
    process_path_or_name: &str,
    include_helper_suffixes: bool,
) -> bool {
    if is_explicit_platform_launcher_or_utility_process_name(process_path_or_name) {
        return true;
    }
    include_helper_suffixes && is_launcher_or_helper_suffix_process_name(process_path_or_name)
}

const LAUNCHER_DIR_MARKERS: &[&str] = &[
    r"\epic games\launcher\",
    r"\epic games\directxredist\",
    r"\epic games\epic online services\",
    r"\riot client\",
    r"\leagueclient\",
    r"\tencent games\wegame\",
    r"\tencent games\tgp\",
    r"\tencent games\launcher\",
    r"\tencent games\cross\",
    r"\tencent games\downloader\",
    r"\tencent games\tenio\",
    r"\tencent games\tcls\",
    r"\tencent games\tp\",
    r"\tencent games\ace\",
    r"\tencent games\anti-cheat\",
    r"\battle.net\cache\",
    r"\steamapps\common\steamworks shared\",
    r"\steamapps\common\wallpaper_engine\",
    r"\tcls\",
];

/// 判定路径是否位于已知平台启动器/商城自身安装目录（严格排除 `\WeGame\rail_apps\` 等真实游戏库）。
pub fn is_non_game_launcher_directory_path(exe_path: &str) -> bool {
    if exe_path.is_empty() {
        return false;
    }
    if LAUNCHER_DIR_MARKERS
        .iter()
        .any(|&m| contains_ignore_case_normalized_path(exe_path, m))
    {
        return true;
    }
    contains_ignore_case_normalized_path(exe_path, r"\wegame\")
        && !contains_ignore_case_normalized_path(exe_path, r"\wegame\rail_apps\")
}

const NON_GAME_SUBPATH_EXCLUSIONS: &[&str] = &[
    r"\redist\",
    r"\_commonredist\",
    r"\vcredist\",
    r"\directx\",
    r"\easyanticheat\",
    r"\battleye\",
    r"\crashreporter\",
];

const STRICT_GAME_LIBRARY_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\wegameapps\",
    r"\wegame\rail_apps\",
    r"\league of legends\game\",
    r"\英雄联盟\game\",
    r"\valorant\live\shootergame\binaries\",
    r"\gog galaxy\games\",
    r"\xboxgames\",
    r"\ea games\",
    r"\origin games\",
    r"\ubisoft game launcher\games\",
    r"\battle.net\games\",
];

/// 判定可执行文件路径是否位于严格的游戏本体库子目录。
pub fn is_game_library_executable_path(exe_path: &str) -> bool {
    if exe_path.is_empty() || is_non_game_launcher_directory_path(exe_path) {
        return false;
    }
    if NON_GAME_SUBPATH_EXCLUSIONS
        .iter()
        .any(|&ex| contains_ignore_case_normalized_path(exe_path, ex))
    {
        return false;
    }

    let norm = exe_path.replace('/', "\\").to_lowercase();
    for &marker in STRICT_GAME_LIBRARY_MARKERS {
        if let Some(pos) = norm.find(marker)
            && (pos + marker.len()) < norm.len()
        {
            return true;
        }
    }

    let epic_marker = r"\epic games\";
    if let Some(pos) = norm.find(epic_marker) {
        let tail = &norm[pos + epic_marker.len()..];
        if let Some(sub_slash) = tail.find('\\')
            && (sub_slash + 1) < tail.len()
        {
            return true;
        }
    }

    let tencent_marker = r"\tencent games\";
    if let Some(pos) = norm.find(tencent_marker) {
        let tail = &norm[pos + tencent_marker.len()..];
        const TENCENT_BIN_SUBDIRS: &[&str] = &[
            r"\bin\",
            r"\binaries\",
            r"\game\",
            r"\win64\",
            r"\win32\",
            r"\x64\",
        ];
        if TENCENT_BIN_SUBDIRS.iter().any(|&sub| tail.contains(sub)) {
            return true;
        }
    }
    false
}

/// 信号 4：纯几何策略判定 `GetClipCursor` 是否呈现「游戏囚禁光标在窗口内」特征。
pub const fn is_cursor_clipped_inside_window(
    clip_rect: RectPx,
    virtual_desktop_rect: RectPx,
    window_rect: RectPx,
    tolerance_px: i32,
) -> bool {
    let clip_w = clip_rect.width();
    let clip_h = clip_rect.height();
    let desk_w = virtual_desktop_rect.width();
    let desk_h = virtual_desktop_rect.height();
    let win_w = window_rect.width();
    let win_h = window_rect.height();

    if clip_w < 320 || clip_h < 240 || desk_w <= 0 || desk_h <= 0 || win_w < 320 || win_h < 240 {
        return false;
    }

    let strictly_smaller_than_desktop = (clip_w <= desk_w - 4)
        || (clip_h <= desk_h - 4)
        || (clip_rect.left >= virtual_desktop_rect.left + 4)
        || (clip_rect.top >= virtual_desktop_rect.top + 4);
    if !strictly_smaller_than_desktop {
        return false;
    }

    clip_rect.left >= window_rect.left - tolerance_px
        && clip_rect.top >= window_rect.top - tolerance_px
        && clip_rect.right <= window_rect.right + tolerance_px
        && clip_rect.bottom <= window_rect.bottom + tolerance_px
}

/// 四重正交游戏探测综合输入。
#[derive(Debug, Clone, Default)]
pub struct GameDetectionInput<'a> {
    pub exe_path: &'a str,
    pub window_class: &'a str,
    pub loaded_modules: &'a [&'a str],
    pub clip_rect: Option<RectPx>,
    pub virtual_desktop_rect: Option<RectPx>,
    pub window_rect: Option<RectPx>,
    pub is_d3d_exclusive_fullscreen: bool,
}

/// 综合游戏运行时判定结论与命中的正交信号来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameMatchReason {
    NotGame,
    ExcludedLauncherOrUtility,
    ExplicitProcessList,
    GameLibraryPath,
    DedicatedWindowClass,
    DedicatedRuntimeModule,
    ClipCursorConfined,
}

/// 四重正交游戏运行时统一裁决函数（先硬排除平台启动器与工具，再按四重正交信号判定）。
pub fn evaluate_game_runtime_policy(input: &GameDetectionInput<'_>) -> GameMatchReason {
    let include_helper_suffixes = !input.is_d3d_exclusive_fullscreen;
    if is_non_game_launcher_or_utility_process_name(input.exe_path, include_helper_suffixes)
        || is_non_game_launcher_directory_path(input.exe_path)
    {
        return GameMatchReason::ExcludedLauncherOrUtility;
    }
    if is_explicit_game_process_name(input.exe_path) {
        return GameMatchReason::ExplicitProcessList;
    }
    if is_game_library_executable_path(input.exe_path) {
        return GameMatchReason::GameLibraryPath;
    }
    if is_dedicated_windowed_game_class_name(input.window_class) {
        return GameMatchReason::DedicatedWindowClass;
    }
    if input
        .loaded_modules
        .iter()
        .any(|&m| is_dedicated_game_runtime_module_name(m))
    {
        return GameMatchReason::DedicatedRuntimeModule;
    }
    if let (Some(clip), Some(desk), Some(win)) = (
        input.clip_rect,
        input.virtual_desktop_rect,
        input.window_rect,
    ) && is_cursor_clipped_inside_window(clip, desk, win, 8)
    {
        return GameMatchReason::ClipCursorConfined;
    }
    GameMatchReason::NotGame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_generic_graphics_dlls_and_platform_launchers() {
        // 绝不误杀浏览器/IDE 普遍加载的通用图形加速库
        for generic_dll in [
            "d3d11.dll",
            "d3d12.dll",
            "dxgi.dll",
            "d2d1.dll",
            "opengl32.dll",
            "vulkan-1.dll",
        ] {
            assert!(
                !is_dedicated_game_runtime_module_name(generic_dll),
                "generic GPU dll must NOT match game runtime: {generic_dll}"
            );
        }

        // 游戏专属 DLL 与 D3DX9 扩展必须命中
        assert!(is_dedicated_game_runtime_module_name(r"C:\Games\UnityPlayer.dll"));
        assert!(is_dedicated_game_runtime_module_name("d3dx9_43.dll"));
        assert!(is_dedicated_game_runtime_module_name("xinput1_4.dll"));
        assert!(is_dedicated_game_runtime_module_name("ddraw.dll"));

        // 平台启动器即便挂载了手柄/渲染库也必须被严格排除
        let steam_eval = evaluate_game_runtime_policy(&GameDetectionInput {
            exe_path: r"C:\Program Files (x86)\Steam\steamwebhelper.exe",
            window_class: "Chrome_WidgetWin_1",
            loaded_modules: &["xinput1_4.dll", "d3d11.dll"],
            ..Default::default()
        });
        assert_eq!(steam_eval, GameMatchReason::ExcludedLauncherOrUtility);

        let wegame_launcher = evaluate_game_runtime_policy(&GameDetectionInput {
            exe_path: r"D:\WeGame\wegame.exe",
            ..Default::default()
        });
        assert_eq!(wegame_launcher, GameMatchReason::ExcludedLauncherOrUtility);

        // WeGame 内部真实游戏库必须命中
        assert!(is_game_library_executable_path(
            r"D:\WeGame\rail_apps\SomeGame\game.exe"
        ));
        assert!(!is_game_library_executable_path(
            r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"
        ));
        assert!(is_game_library_executable_path(
            r"D:\Epic Games\AlanWake2\AlanWake2.exe"
        ));
    }

    #[test]
    fn windowed_class_classic_games_and_clip_cursor_orthogonal_signals() {
        // 排除通用跨领域类名防误伤 scrcpy
        assert!(!is_dedicated_windowed_game_class_name("SDL_app"));
        assert!(!is_dedicated_windowed_game_class_name("GLFW30"));
        assert!(is_dedicated_windowed_game_class_name("UnityWndClass"));

        // 《英雄无敌3》全系与 Unreal Shipping 命中
        assert!(is_explicit_game_process_name(r"D:\H3\h3hota_hd.exe"));
        assert!(is_explicit_game_process_name("MyIndie-Win64-Shipping.exe"));

        // ClipCursor 几何囚禁信号
        let desk = RectPx::new(0, 0, 2560, 1440);
        let win = RectPx::new(100, 100, 1380, 820);
        let confined = RectPx::new(104, 130, 1376, 816);
        assert!(is_cursor_clipped_inside_window(confined, desk, win, 8));
        // 覆盖全桌面代表未锁定，不得误判
        assert!(!is_cursor_clipped_inside_window(desk, desk, desk, 8));
    }
}
