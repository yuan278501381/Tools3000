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
