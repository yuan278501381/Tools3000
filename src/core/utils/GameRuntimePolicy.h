#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GameRuntimePolicy.h — 游戏运行时特征与经典单机/窗口化游戏识别单一事实源 (SSOT)
//
// 设计原则（零反向依赖、纯离线可单测、严防误伤生产力软件）：
//   1. 绝不将浏览器/IDE/办公/设计软件普遍加载的通用图形加速库
//      （d3d11.dll / d3d12.dll / dxgi.dll / d2d1.dll / opengl32.dll / vulkan-1.dll）
//      单独作为游戏判据，彻底避免 0 误杀；
//   2. 仅基于高置信度「游戏专属运行时 DLL」（DirectDraw / DirectInput / XInput /
//      D3D8 / D3DX9 / Miles Sound / Bink / UnityPlayer / Steam / EOS / GOG / FMOD / PhysX）、
//      「专属游戏引擎窗口类名」（剔除通用的 SDL_app / GLFW30 / LWJGL 防误伤 scrcpy）、
//      「经典策略/RTS/RPG/模拟器进程清单」（含《英雄无敌3》全系）以及
//      「前台光标被 ClipCursor 囚禁在窗口内」四重正交信号综合判定。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_GAME_RUNTIME_POLICY_H
#define TOOLS3000_CORE_GAME_RUNTIME_POLICY_H

#include <windows.h>
#include <string_view>

namespace tools3000::core::game_policy {

inline constexpr wchar_t asciiLowerWide(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch - L'A' + L'a') : ch;
}

inline constexpr bool eqIgnoreCaseAscii(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (asciiLowerWide(a[i]) != asciiLowerWide(b[i])) return false;
    }
    return true;
}

inline constexpr bool startsWithIgnoreCaseAscii(std::wstring_view str, std::wstring_view prefix) noexcept {
    if (str.size() < prefix.size()) return false;
    return eqIgnoreCaseAscii(str.substr(0, prefix.size()), prefix);
}

inline constexpr bool endsWithIgnoreCaseAscii(std::wstring_view str, std::wstring_view suffix) noexcept {
    if (str.size() < suffix.size()) return false;
    return eqIgnoreCaseAscii(str.substr(str.size() - suffix.size()), suffix);
}

inline constexpr std::wstring_view extractBaseName(std::wstring_view pathOrName) noexcept {
    const size_t pos = pathOrName.find_last_of(L"\\/");
    return (pos == std::wstring_view::npos) ? pathOrName : pathOrName.substr(pos + 1);
}

inline constexpr size_t findIgnoreCaseNormalizedPath(std::wstring_view path,
                                                     std::wstring_view needle) noexcept {
    if (needle.empty() || path.size() < needle.size()) {
        return std::wstring_view::npos;
    }
    const size_t limit = path.size() - needle.size();
    for (size_t i = 0; i <= limit; ++i) {
        bool match = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            wchar_t pc = asciiLowerWide(path[i + j]);
            if (pc == L'/') pc = L'\\';
            wchar_t nc = asciiLowerWide(needle[j]);
            if (nc == L'/') nc = L'\\';
            if (pc != nc) {
                match = false;
                break;
            }
        }
        if (match) {
            return i;
        }
    }
    return std::wstring_view::npos;
}

inline constexpr bool containsIgnoreCaseNormalizedPath(std::wstring_view path,
                                                       std::wstring_view needle) noexcept {
    return findIgnoreCaseNormalizedPath(path, needle) != std::wstring_view::npos;
}

/// 判断模块名是否属于高置信度「游戏专属运行时 DLL」。
/// 注意：严禁纳入 d3d11/d3d12/dxgi/d2d1/opengl32/vulkan-1 等普通桌面硬件加速库。
inline constexpr bool isDedicatedGameRuntimeModuleName(std::wstring_view modulePathOrName) noexcept {
    const std::wstring_view mod = extractBaseName(modulePathOrName);
    if (mod.empty()) return false;

    static constexpr std::wstring_view kExactGameModules[] = {
        // 经典老游戏图形/视频/音频引擎（覆盖《英雄无敌3》及 1995~2010 经典单机与 Mod）
        L"ddraw.dll",
        L"d3d8.dll",
        L"d3dim.dll",
        L"d3dim700.dll",
        L"glide.dll",
        L"glide2x.dll",
        L"glide3x.dll",
        L"mss32.dll",
        L"mss64.dll",
        L"binkw32.dll",
        L"bink2w32.dll",
        L"bink2w64.dll",
        L"smackw32.dll",
        L"_hd3_.dll",
        L"hd_cr.dll",
        // 游戏专属输入库（DirectInput / XInput / GameInput）
        L"dinput.dll",
        L"dinput8.dll",
        L"xinput1_3.dll",
        L"xinput1_4.dll",
        L"xinput9_1_0.dll",
        L"gameinput.dll",
        // 主流游戏引擎与发行平台 SDK
        L"unityplayer.dll",
        L"steam_api.dll",
        L"steam_api64.dll",
        L"eossdk-win64-shipping.dll",
        L"eossdk-win32-shipping.dll",
        L"galaxy.dll",
        L"galaxy64.dll",
        L"fmod.dll",
        L"fmodex.dll",
        L"fmodex64.dll",
        L"fmodstudio.dll",
        L"fmodl.dll",
        L"fmod64.dll",
        L"openal32.dll",
        L"soft_oal.dll",
        L"physx3_x64.dll",
        L"physx3_x86.dll",
        L"physx_64.dll",
        L"physx_32.dll",
        L"physxcommon_64.dll",
        L"physxloader.dll",
        L"nvphysx64.dll",
        L"aksoundengine.dll"
    };

    for (const auto& candidate : kExactGameModules) {
        if (eqIgnoreCaseAscii(mod, candidate)) {
            return true;
        }
    }

    // DirectX 9/10/11 扩展库（d3dx9_43.dll 等，经典 3D/战略游戏强特征）
    if (endsWithIgnoreCaseAscii(mod, L".dll") &&
        (startsWithIgnoreCaseAscii(mod, L"d3dx9_") ||
         startsWithIgnoreCaseAscii(mod, L"d3dx10_") ||
         startsWithIgnoreCaseAscii(mod, L"d3dx11_"))) {
        return true;
    }

    return false;
}

/// 判断窗口类名是否属于「100% 专属游戏窗口类」（可用于窗口化游戏识别）。
/// 刻意排除跨领域的 SDL_app / GLFW30 / LWJGL，防止窗口化误伤 scrcpy、模拟终端或桌面开发工具。
inline constexpr bool isDedicatedWindowedGameClassName(std::wstring_view cls) noexcept {
    if (cls.empty()) return false;
    static constexpr std::wstring_view kDedicatedClasses[] = {
        L"Valve001",
        L"Source2WndClass",
        L"UnityWndClass",
        L"UnrealWindow",
        L"RiotWindowClass",
        L"CryENGINE",
        L"D3DWindow",
        L"Direct3DWindowClass",
        L"D3D11_GameWindow",
        L"D3D12_GameWindow",
        L"grcWindow",
        L"CreationEngine",
        L"REEngine",
        L"AnvilNext",
        L"Prism3D",
        L"Heroes3",
        L"Heroes III",
        L"Warcraft III",
        L"Red Alert 2",
        L"Yuri's Revenge"
    };
    for (const auto& candidate : kDedicatedClasses) {
        if (eqIgnoreCaseAscii(cls, candidate)) {
            return true;
        }
    }
    return false;
}

/// 经典策略 / RTS / RPG / 战棋 / 模拟器游戏进程清单（补齐非 Steam 绿色版、老游戏与右键密集型单机）。
inline constexpr bool isClassicOrIndieGameProcessName(std::wstring_view processPathOrName) noexcept {
    const std::wstring_view procFile = extractBaseName(processPathOrName);
    if (procFile.empty()) return false;

    static constexpr std::wstring_view kClassicGames[] = {
        // 《英雄无敌3》原版 / HD Mod / HotA / Era / WoG / VCMI 全系
        L"heroes3.exe",
        L"heroes3 hd.exe",
        L"heroes3_hd.exe",
        L"h3hota.exe",
        L"h3hota hd.exe",
        L"h3hota_hd.exe",
        L"h3era.exe",
        L"h3era hd.exe",
        L"h3era_hd.exe",
        L"h3wog.exe",
        L"h3sod.exe",
        L"h3ab.exe",
        L"h3blade.exe",
        L"h3complete.exe",
        L"vcmi_client.exe",
        // 红警 / 星际 / 魔兽 / 帝国时代 / 文明 / P社四萌 / 暗黑2 / 城市模拟 / 全战
        L"ra2.exe",
        L"ra2md.exe",
        L"yuri.exe",
        L"gamemd.exe",
        L"ra3.exe",
        L"starcraft.exe",
        L"broodwar.exe",
        L"warcraft iii.exe",
        L"frozen throne.exe",
        L"empires2.exe",
        L"age2_x1.exe",
        L"aoe2de_s.exe",
        L"aoe3de_s.exe",
        L"reliccardinal.exe",
        L"civilizationv.exe",
        L"civilizationv_dx11.exe",
        L"civilizationvi.exe",
        L"civilizationvi_dx12.exe",
        L"civ7_win64_dx12_finalrelease.exe",
        L"civ7_win64_vulkan_finalrelease.exe",
        L"stellaris.exe",
        L"eu4.exe",
        L"hoi4.exe",
        L"ck3.exe",
        L"victoria3.exe",
        L"diablo ii.exe",
        L"d2r.exe",
        L"simcity 4.exe",
        L"cities.exe",
        L"cities2.exe",
        L"oxygennotincluded.exe",
        L"subnautica.exe",
        L"dontstarve_steam.exe",
        L"projectzomboid64.exe",
        L"totalwar.exe",
        L"warhammer3.exe",
        L"three_kingdoms.exe",
        // 主流主机/街机模拟器
        L"retroarch.exe",
        L"dolphin.exe",
        L"pcsx2-qt.exe",
        L"pcsx2.exe",
        L"ppssppwindows64.exe",
        L"ppssppwindows.exe",
        L"rpcs3.exe",
        L"ryujinx.exe",
        L"yuzu.exe",
        L"cemu.exe",
        L"citra-qt.exe",
        L"melonds.exe",
        L"mame.exe",
        L"duckstation-qt-x64-releaseltcg.exe"
    };

    for (const auto& candidate : kClassicGames) {
        if (eqIgnoreCaseAscii(procFile, candidate)) {
            return true;
        }
    }
    return false;
}

/// 精确枚举的已知游戏平台启动器、商城、内嵌浏览器、更新/下载器与非游戏辅助工具进程（SSOT）。
/// 绝不可被误判为真实游戏本体（无论是否位于平台安装目录下或加载手柄/图形辅助 DLL）。
inline constexpr bool isExplicitPlatformLauncherOrUtilityProcessName(std::wstring_view processPathOrName) noexcept {
    const std::wstring_view procFile = extractBaseName(processPathOrName);
    if (procFile.empty()) return false;

    static constexpr std::wstring_view kLaunchersAndUtilities[] = {
        // Steam
        L"steam.exe", L"steamwebhelper.exe", L"steamservice.exe", L"steamclient.exe",
        L"gameoverlayui.exe", L"steamerrorreporter.exe",
        // Epic Games
        L"epicgameslauncher.exe", L"epicwebhelper.exe", L"unrealcefsubp.exe",
        L"eosoverlayrenderer-win64-shipping.exe", L"eosoverlayrenderer-win32-shipping.exe",
        // WeGame / Tencent / TGP 生态客户端与辅助组件
        L"wegame.exe", L"wegame_client.exe", L"wegame_helper.exe", L"wegame_browser.exe",
        L"wegameui.exe", L"rail.exe", L"tgp_daemon.exe", L"tgp_browser.exe",
        L"tgp_gamead.exe", L"qbclient.exe", L"crossproxy.exe", L"tencentdl.exe",
        L"tenio_dl.exe", L"tenio_dl_proxy.exe", L"tphelper.exe", L"tcls.exe",
        L"zfgamebrowser.exe",
        // Battle.net / Blizzard
        L"battle.net.exe", L"battle.net helper.exe", L"bnethelper.exe",
        L"agent.exe", L"blizzarderror.exe",
        // GOG Galaxy
        L"galaxyclient.exe", L"galaxyclienthelper.exe", L"goggalaxy.exe",
        L"galaxycommunication.exe",
        // EA / Origin
        L"eaapp.exe", L"eadesktop.exe", L"eabackgroundservice.exe",
        L"eaconnect_microsoft.exe", L"ealocalhostsvc.exe",
        L"origin.exe", L"originwebhelperservice.exe",
        // Ubisoft
        L"upc.exe", L"ubisoftconnect.exe", L"uplay.exe",
        L"uplaywebcore.exe", L"ubisoftgamelauncher.exe",
        // Riot / League Client (非游戏对局本体)
        L"riotclientservices.exe", L"riotclientux.exe", L"riotclientuxrender.exe",
        L"riotclientcrashhandler.exe",
        L"leagueclient.exe", L"leagueclientux.exe", L"leagueclientuxrender.exe",
        // Xbox / Microsoft Gaming
        L"xboxpcapp.exe", L"xboxapp.exe", L"gamingservices.exe",
        L"gamingservicesnet.exe", L"gamebar.exe", L"gamebarftserver.exe",
        // HoYoPlay / 通用启动器 / 语音 / 超频 / 壁纸 / 录屏工具
        L"hyp.exe", L"launcher.exe",
        L"wallpaper32.exe", L"wallpaper64.exe", L"ui32.exe", L"webwallpaper32.exe",
        L"losslessscaling.exe", L"obs64.exe", L"obs32.exe",
        L"discord.exe", L"kook.exe", L"yy.exe", L"teamspeak3.exe",
        L"msi afterburner.exe", L"rtss.exe",
        L"playnite.desktopapp.exe", L"playnite.fullscreenapp.exe"
    };

    for (const auto& util : kLaunchersAndUtilities) {
        if (eqIgnoreCaseAscii(procFile, util)) {
            return true;
        }
    }
    return false;
}

/// 显式已知竞技/3D/经典单机游戏本体进程识别（SSOT，严格排除已知平台/Overlay 非游戏进程）。
inline constexpr bool isExplicitGameProcessName(std::wstring_view processPathOrName) noexcept {
    const std::wstring_view procFile = extractBaseName(processPathOrName);
    if (procFile.empty()) return false;

    if (isExplicitPlatformLauncherOrUtilityProcessName(procFile)) {
        return false;
    }

    static constexpr std::wstring_view kExplicitGames[] = {
        L"dota2.exe", L"cs2.exe", L"csgo.exe", L"hl2.exe", L"deadlock.exe", L"project8.exe",
        L"league of legends.exe", L"lol.exe", L"valorant.exe", L"valorant-win64-shipping.exe",
        L"overwatch.exe", L"wow.exe", L"wowclassic.exe", L"diablo iv.exe", L"diablo iii64.exe",
        L"hearthstone.exe", L"sc2_x64.exe", L"sc2.exe", L"war3.exe",
        L"r5apex.exe", L"tslgame.exe", L"pubg.exe", L"narakabladepoint.exe", L"naraka.exe",
        L"crossfire.exe", L"crossfire_x64.exe", L"dnf.exe",
        L"jx3clientx64.exe", L"ffxiv_dx11.exe", L"ffxiv.exe", L"gw2-64.exe", L"lostark.exe",
        L"client.bin", L"aion.bin", L"game.bin",
        L"genshinimpact.exe", L"yuanshen.exe", L"starrail.exe", L"zenlesszonezero.exe", L"bh3.exe",
        L"b1-win64-shipping.exe", L"eldenring.exe", L"sekiro.exe", L"darksoulsiii.exe", L"armoredcore6.exe",
        L"cyberpunk2077.exe", L"witcher3.exe", L"bg3.exe", L"bg3_dx11.exe",
        L"rdr2.exe", L"gtav.exe", L"gta5.exe", L"playgtav.exe",
        L"monsterhunterworld.exe", L"monsterhunterrise.exe", L"monsterhunterwilds.exe",
        L"re4.exe", L"re8.exe", L"streetfighter6.exe",
        L"pathofexile_x64.exe", L"pathofexile.exe", L"pathofexilesteam.exe", L"pathofexile2.exe",
        L"destiny2.exe", L"warframe.x64.exe", L"helldivers2.exe",
        L"palworld-win64-shipping.exe", L"client-win64-shipping.exe", L"deltaforceclient-win64-shipping.exe",
        L"fc24.exe", L"fc25.exe", L"nba2k24.exe", L"nba2k25.exe",
        L"forzahorizon5.exe", L"forzahorizon4.exe", L"flightsimulator.exe",
        L"minecraft.windows.exe", L"terraria.exe", L"stardew valley.exe",
        L"factorio.exe", L"rimworldwin64.exe", L"dontstarve_steam_x64.exe",
        L"hollow_knight.exe", L"hades.exe", L"hades2.exe", L"celeste.exe",
        L"balatro.exe", L"slaythespire.exe", L"deadbydaylight-win64-shipping.exe",
        L"rainbowsix.exe", L"rainbowsix_vulkan.exe", L"bf2042.exe", L"bfv.exe", L"bf1.exe",
        L"cod.exe", L"ModernWarfare.exe", L"BlackOpsColdWar.exe"
    };

    for (const auto& game : kExplicitGames) {
        if (eqIgnoreCaseAscii(procFile, game)) {
            return true;
        }
    }
    if (endsWithIgnoreCaseAscii(procFile, L"-win64-shipping.exe") ||
        endsWithIgnoreCaseAscii(procFile, L"-win32-shipping.exe")) {
        return true;
    }
    return isClassicOrIndieGameProcessName(procFile);
}

/// 典型启动器 / 内嵌浏览器 / 更新器 / 崩溃上报器后缀模式识别（严格排除已注册的真实游戏本体）。
inline constexpr bool isLauncherOrHelperSuffixProcessName(std::wstring_view processPathOrName) noexcept {
    const std::wstring_view procFile = extractBaseName(processPathOrName);
    if (procFile.empty() || isExplicitGameProcessName(procFile)) {
        return false;
    }

    static constexpr std::wstring_view kHelperSuffixes[] = {
        L"webhelper.exe",
        L"cefsubp.exe",
        L"cefsubprocess.exe",
        L"cefprocess.exe",
        L"browser.exe",
        L"updater.exe",
        L"launcher.exe",
        L"crashhandler.exe",
        L"crashreporter.exe",
        L"bugreporter.exe",
        L"uxrender.exe",
        L"uxrenderer.exe",
        L"downloader.exe"
    };

    for (const auto& suffix : kHelperSuffixes) {
        if (endsWithIgnoreCaseAscii(procFile, suffix)) {
            return true;
        }
    }
    return false;
}

/// 判断进程是否属于非游戏平台启动器 / 商城 / CEF 辅助进程（SSOT，支持离线单测）。
/// - includeHelperSuffixes=true（默认，用于常规/窗口化/非 D3D 独占全屏）：同时启用显式清单与辅助进程后缀模式；
/// - includeHelperSuffixes=false（用于内核 QUNS_RUNNING_D3D_FULL_SCREEN 独占全屏兜底）：仅拦精确显式清单。
inline constexpr bool isNonGameLauncherOrUtilityProcessName(std::wstring_view processPathOrName,
                                                            bool includeHelperSuffixes = true) noexcept {
    if (isExplicitPlatformLauncherOrUtilityProcessName(processPathOrName)) {
        return true;
    }
    return includeHelperSuffixes && isLauncherOrHelperSuffixProcessName(processPathOrName);
}

/// 判断路径是否位于已知平台启动器/商城自身安装目录（严格排除真实游戏本体库子目录，如 \WeGame\rail_apps\）。
inline constexpr bool isNonGameLauncherDirectoryPath(std::wstring_view exePath) noexcept {
    if (exePath.empty()) return false;

    static constexpr std::wstring_view kLauncherDirMarkers[] = {
        L"\\epic games\\launcher\\",
        L"\\epic games\\directxredist\\",
        L"\\epic games\\epic online services\\",
        L"\\riot client\\",
        L"\\leagueclient\\",
        L"\\tencent games\\wegame\\",
        L"\\tencent games\\tgp\\",
        L"\\tencent games\\launcher\\",
        L"\\tencent games\\cross\\",
        L"\\tencent games\\downloader\\",
        L"\\tencent games\\tenio\\",
        L"\\tencent games\\tcls\\",
        L"\\tencent games\\tp\\",
        L"\\tencent games\\ace\\",
        L"\\tencent games\\anti-cheat\\",
        L"\\battle.net\\cache\\",
        L"\\steamapps\\common\\steamworks shared\\",
        L"\\steamapps\\common\\wallpaper_engine\\",
        L"\\tcls\\"
    };

    for (const auto& marker : kLauncherDirMarkers) {
        if (containsIgnoreCaseNormalizedPath(exePath, marker)) {
            return true;
        }
    }

    // WeGame 客户端安装目录（如 C:\Program Files (x86)\WeGame\...）属于平台启动器目录，
    // 但其内部游戏本体库子路径 \WeGame\rail_apps\ 与独立游戏库 \WeGameApps\ 不属于启动器目录。
    if (containsIgnoreCaseNormalizedPath(exePath, L"\\wegame\\") &&
        !containsIgnoreCaseNormalizedPath(exePath, L"\\wegame\\rail_apps\\")) {
        return true;
    }

    return false;
}

/// 判断可执行文件路径是否位于严格的游戏本体库子目录（SSOT，支持离线单测）。
/// 严禁宽泛匹配顶层平台父目录（如 \WeGame\、\Riot Games\、\Epic Games\Launcher\、\Tencent Games\WeGame\）。
inline constexpr bool isGameLibraryExecutablePath(std::wstring_view exePath) noexcept {
    if (exePath.empty()) return false;

    if (isNonGameLauncherDirectoryPath(exePath)) {
        return false;
    }

    static constexpr std::wstring_view kNonGameSubpathExclusions[] = {
        L"\\redist\\",
        L"\\_commonredist\\",
        L"\\vcredist\\",
        L"\\directx\\",
        L"\\easyanticheat\\",
        L"\\battleye\\",
        L"\\crashreporter\\"
    };
    for (const auto& excluded : kNonGameSubpathExclusions) {
        if (containsIgnoreCaseNormalizedPath(exePath, excluded)) {
            return false;
        }
    }

    static constexpr std::wstring_view kStrictGameLibraryMarkers[] = {
        L"\\steamapps\\common\\",
        L"\\wegameapps\\",
        L"\\wegame\\rail_apps\\",
        L"\\league of legends\\game\\",
        L"\\英雄联盟\\game\\",
        L"\\valorant\\live\\shootergame\\binaries\\",
        L"\\gog galaxy\\games\\",
        L"\\xboxgames\\",
        L"\\ea games\\",
        L"\\origin games\\",
        L"\\ubisoft game launcher\\games\\",
        L"\\battle.net\\games\\"
    };
    for (const auto& marker : kStrictGameLibraryMarkers) {
        const size_t pos = findIgnoreCaseNormalizedPath(exePath, marker);
        if (pos != std::wstring_view::npos && (pos + marker.size()) < exePath.size()) {
            return true;
        }
    }

    // Epic Games 游戏本体直接安装于 \Epic Games\<GameTitle>\...（上面已严格排除 \Epic Games\Launcher\ 等非游戏子目录，
    // 且要求必须位于至少一层游戏标题子目录内，排除直接放在 \Epic Games\ 根目录的杂项程序）。
    constexpr std::wstring_view kEpicGamesMarker = L"\\epic games\\";
    if (const size_t epicPos = findIgnoreCaseNormalizedPath(exePath, kEpicGamesMarker);
        epicPos != std::wstring_view::npos) {
        const std::wstring_view tail = exePath.substr(epicPos + kEpicGamesMarker.size());
        const size_t subSlash = tail.find_first_of(L"\\/");
        if (subSlash != std::wstring_view::npos && (subSlash + 1) < tail.size()) {
            return true;
        }
    }

    // Tencent Games 直装传统端游（如 \Tencent Games\<GameTitle>\Bin\...）：
    // 上面已严格排除 \Tencent Games\WeGame\ / \TGP\ / \Launcher\ / \TCLS\ 等平台子目录，
    // 此处进一步要求必须包含明确的游戏二进制子目录层级，绝不把顶层父目录通配为游戏。
    constexpr std::wstring_view kTencentGamesMarker = L"\\tencent games\\";
    if (const size_t tencentPos = findIgnoreCaseNormalizedPath(exePath, kTencentGamesMarker);
        tencentPos != std::wstring_view::npos) {
        const std::wstring_view tail = exePath.substr(tencentPos + kTencentGamesMarker.size());
        static constexpr std::wstring_view kTencentGameBinSubdirs[] = {
            L"\\bin\\",
            L"\\binaries\\",
            L"\\game\\",
            L"\\win64\\",
            L"\\win32\\",
            L"\\x64\\"
        };
        for (const auto& sub : kTencentGameBinSubdirs) {
            if (containsIgnoreCaseNormalizedPath(tail, sub)) {
                return true;
            }
        }
    }

    return false;
}

/// 纯几何策略：判断 GetClipCursor 返回的光标裁剪区是否呈现「游戏囚禁鼠标在窗口内」特征。
/// - clipRect 必须严格小于完整虚拟桌面（排除默认未锁定状态）；
/// - clipRect 尺寸 >= 320x240（排除极小滑块/工具条瞬时夹紧）；
/// - clipRect 整体落在 windowRect 内（允许 8px DPI/边框容差）。
inline constexpr bool isCursorClippedInsideWindow(const RECT& clipRect,
                                                  const RECT& virtualDesktopRect,
                                                  const RECT& windowRect,
                                                  LONG tolerancePx = 8) noexcept {
    const LONG clipW = clipRect.right - clipRect.left;
    const LONG clipH = clipRect.bottom - clipRect.top;
    const LONG deskW = virtualDesktopRect.right - virtualDesktopRect.left;
    const LONG deskH = virtualDesktopRect.bottom - virtualDesktopRect.top;
    const LONG winW = windowRect.right - windowRect.left;
    const LONG winH = windowRect.bottom - windowRect.top;

    if (clipW < 320 || clipH < 240 || deskW <= 0 || deskH <= 0 || winW < 320 || winH < 240) {
        return false;
    }

    // 必须严格收缩（至少比整个虚拟桌面窄或矮 4px，避免未锁定时 ClipCursor == 整个桌面）
    const bool strictlySmallerThanDesktop =
        (clipW <= deskW - 4) || (clipH <= deskH - 4) ||
        (clipRect.left >= virtualDesktopRect.left + 4) ||
        (clipRect.top >= virtualDesktopRect.top + 4);
    if (!strictlySmallerThanDesktop) {
        return false;
    }

    return clipRect.left >= windowRect.left - tolerancePx &&
           clipRect.top >= windowRect.top - tolerancePx &&
           clipRect.right <= windowRect.right + tolerancePx &&
           clipRect.bottom <= windowRect.bottom + tolerancePx;
}

} // namespace tools3000::core::game_policy

#endif // TOOLS3000_CORE_GAME_RUNTIME_POLICY_H
