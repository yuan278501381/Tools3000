#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// WinUtils.h — Windows API 常用操作封装声明
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_WINUTILS_H
#define TOOLS3000_CORE_UTILS_WINUTILS_H

#include "core/utils/Export.h"
#include "common/AtomicFile.h"

#include <windows.h>
#include <string>
#include <string_view>
#include <filesystem>
#include <functional>
#include <optional>
#include <vector>

namespace tools3000::core {

/// 全屏场景智能分类枚举
enum class FullscreenScene {
    None = 0,           ///< 非全屏，且不属于前台活动大型游戏
    Productivity = 1,   ///< 全屏生产力工具 / 系统桌面 / Tools3000 自身界面 (IDE、常规办公等)
    MediaOrBrowser = 2, ///< 全屏影音播放 / 网页全屏视频 / 远程桌面 (PotPlayer、VLC、MPV、Bilibili、Chrome/Edge 视频等)
    Game = 3,           ///< 独占全屏游戏 / 无边框全屏游戏 / 已知电竞游戏 (Dota 2、CS2、LoL、Unity/Unreal/SDL/Steam 游戏等)
    Presentation = 4    ///< 全屏幻灯片/PPT 演示 (PowerPoint / WPS 演示 / LibreOffice Impress)：保留按键回显、聚光灯、截图、录屏与快捷键，仅默认避让鼠标手势
};

/// 全屏智能防打扰策略模式枚举
enum class FullscreenPolicyMode {
    Smart = 0,       ///< 智能场景分流 (推荐)：游戏全静默（卸下 F1 等快捷键 + 停用手势）；看电影/视频全屏保留截图录屏但静默边角与浮层
    StrictAll = 1,   ///< 严格全屏静默：任何全屏（含电影与游戏）一律卸下全局热键并停用手势与截图
    GestureOnly = 2, ///< 仅避让鼠标手势：全屏时仅停用鼠标手势与触发角，始终保留 F1 等全局热键与截图
    Off = 3          ///< 关闭自动避让：全屏时不自动停用任何功能
};

/// 全屏/游戏场景分类结构化诊断快照（全链路可观测排障与回归单测单一事实源，仅保留脱敏进程文件名）
struct FullscreenSceneDiagnostics {
    FullscreenScene scene = FullscreenScene::None;
    bool isFullscreen = false;
    const char* reason = "none"; ///< 规则命中标识（纯 ASCII 静态字面量，如 explicit_game_proc / game_library_path / launcher_or_utility）
    std::string processName;     ///< 仅可执行文件名（已脱敏，不含目录全路径）
    std::string className;       ///< 窗口类名 (UTF-8)
};

class TOOLS3000CORE_API WinUtils {
public:
    using FullscreenScene = tools3000::core::FullscreenScene;
    using FullscreenPolicyMode = tools3000::core::FullscreenPolicyMode;
    using FullscreenSceneDiagnostics = tools3000::core::FullscreenSceneDiagnostics;

    /// 获取当前可执行文件完整路径（动态扩容支持超 MAX_PATH 长路径）
    static std::filesystem::path getExePath();

    /// 获取可执行文件所在目录（安全展开合法用户级目录联接/Scoop current，支持超 MAX_PATH 长路径）
    static std::filesystem::path getExeDirectory();

    /// 安全展开目录路径中的合法用户级目录联接/符号链接（如 Scoop 的 current / persist\data），
    /// 保留系统敏感目录（%SystemRoot%）与提权 SYSTEM 所有者防线；不安全时原样返回交由下游 fail-closed 拦截。
    static std::filesystem::path resolveTrustedDirectoryPath(const std::filesystem::path& rawDir);

    /// 判断是否处于绿色便携模式 (Portable Mode)
    static bool isPortableMode();

    /// 获取标准安装模式默认数据根目录（%LOCALAPPDATA%\Tools3000，不创建目录）
    static std::filesystem::path getDefaultStandardDataDirectory();

    /// 读取 HKCU\Software\Tools3000\DataDir 中配置的自定义数据目录（空或缺失返回 std::nullopt）
    static std::optional<std::filesystem::path> readConfiguredCustomDataDirectory();

    /// 判断当前是否正在使用 HKCU 自定义数据目录（便携模式或离线回退态一律返回 false）
    static bool isUsingCustomDataDirectory();

    /// 判断是否因自定义数据目录离线或不可写而触发了临时回退至默认目录
    static bool isCustomDataDirectoryFallbackActive();

    /// 清除自定义数据目录可达性缓存（供单元测试隔离与迁移后刷新使用）
    static void invalidateCustomDataDirectoryCache() noexcept;

    /// 单元测试专用：隔离覆盖自定义数据目录 HKCU 注册表子键（传空串恢复默认 Software\Tools3000）
    static void setCustomDataDirectoryRegistrySubKeyForTesting(const std::wstring& subKey);

    /// 判定给定顶层目录/文件名（忽略大小写）是否属于 Tools3000 托管数据白名单条目
    static bool isKnownTools3000DataEntry(const std::wstring& lowerName) noexcept;

    /// 获取应用数据根目录（测试隔离变量、便携目录、HKCU 自定义目录、LocalAppData，按此优先级）
    static std::filesystem::path getAppDataDirectory();

    /// 判断给定路径所在物理磁盘是否为机械旋转磁盘 (HDD)，结果按盘符无锁缓存以保证 0 重复 I/O
    static bool isPathOnRotationalDisk(const std::filesystem::path& path) noexcept;

    /// 将当前线程切入 Windows 内核级后台低 CPU / 低磁盘 I/O 优先级模式 (THREAD_MODE_BACKGROUND_BEGIN)
    /// 仅用于非交互急需的后台读盘/预热/缩略图/图标提取线程；严禁在主消息线程或前台粘贴热路径调用
    static bool enterBackgroundIoPriority() noexcept;

    /// 退出当前线程的后台低优先级模式 (THREAD_MODE_BACKGROUND_END)
    static void leaveBackgroundIoPriority() noexcept;

    /// 使用 FILE_FLAG_SEQUENTIAL_SCAN + PrefetchVirtualMemory 将目标文件按顺序预读进操作系统页缓存。
    /// 预读后立即解除映射与关闭句柄：0 进程私有提交内存占用、不锁文件，在机械硬盘 (HDD) 上将随机寻道压缩为单次顺序流读。
    static bool prefetchFileToOsCache(const std::filesystem::path& path,
                                      size_t maxBytes = 32ULL * 1024ULL * 1024ULL) noexcept;

    /// 获取日志目录
    static std::filesystem::path getLogDirectory();

    /// 获取配置目录
    static std::filesystem::path getConfigDirectory();

    /// 紧缩当前进程的 UCRT 堆与所有 Win32 堆（将已释放的大块位图/缓冲空闲段归还操作系统）
    static void compactProcessHeaps() noexcept;

    /// 注册主消息循环的冷态防抖回收触发器（0 额外线程开销，由宿主在启动/停机时绑定/解绑）
    static void setQuietIdleTrimTrigger(std::function<void(uint32_t)> trigger);

    /// 请求在静默冷态防抖延迟后执行一次堆紧缩与物理工作集修剪（自动合并高频连续请求）
    static void scheduleQuietIdleTrim(uint32_t delayMs = 3500);

    /// 判定在当前系统盘介质下是否允许执行 SetProcessWorkingSetSize(-1, -1) 物理页驱逐。
    /// 机械硬盘 (HDD) 上仅用户显式手动清理内存 (allowHddEviction=true) 时放行；后台自动修剪仅紧缩堆，绝不刷 pagefile.sys。
    static bool shouldEvictWorkingSetToPagefile(bool isRotationalSystemDrive,
                                                bool allowHddEviction) noexcept;

    /// 进程级工作集修剪。仅允许在真正的冷路径调用（插件停用、长截图管线关闭、全部贴图关闭）。
    /// 支持原子时间戳节流（2000ms 内至多修剪一次）以消除高频快照 I/O 抖动。
    /// force=true 仅绕过 2000ms 节流；allowHddEviction=true 方允许在机械硬盘上执行 pagefile 驱逐。
    /// 级联仅修剪原生 GPUI 渲染宿主子进程，严格排除全盘搜索服务常驻进程。
    static bool trimWorkingSet(bool force = false, bool allowHddEviction = false);

    /// 判定指定进程是否在工作集修剪白名单内（仅 Tools3000_GpuiHost.exe 等原生 UI 宿主子进程，严格排除 Tools3000_Service.exe）
    static bool shouldTrimProcess(std::wstring_view exeName);

    /// 测试辅助：重置工作集修剪节流时间戳
    static void resetTrimThrottleForTesting();

    /// 从 NT 设备路径或常规 Win32 路径中纯内存提取可执行文件名
    /// （如 "\Device\HarddiskVolume3\Games\Test\client.bin" -> "client.bin"）
    static std::wstring extractProcessFileNameFromPath(std::wstring_view rawPath);

    /// 通过免目标进程句柄的 NtQuerySystemInformation(SystemProcessIdInformation) 查询进程完整镜像路径
    /// （适用于内核反作弊/PPL 拦截 OpenProcess 的进程，原生兼容 x64 与 ARM64）
    static std::wstring queryProcessImagePathNoHandle(DWORD pid);

    /// 由 PID 取得进程可执行文件名 (仅文件名, 如 "chrome.exe" / "game.bin")。
    /// 优先走 OpenProcess + QueryFullProcessImageNameW，受反作弊拦截时自动无感回退至
    /// NtQuerySystemInformation(SystemProcessIdInformation) 与 Toolhelp32 快照。
    static std::wstring processNameFromPid(DWORD pid);

    /// 由 PID 取得进程完整可执行文件路径 (如 "C:\\Program Files\\...\\dota2.exe")。
    /// 受反作弊拦截时自动无感回退至免句柄 NtQuerySystemInformation(SystemProcessIdInformation)。
    static std::wstring processPathFromPid(DWORD pid);

    /// 获取前台窗口的进程名
    static std::optional<std::wstring> getForegroundProcessName();

    /// 获取窗口类名
    static std::wstring getWindowClassName(HWND hwnd);

    /// 获取窗口标题
    static std::wstring getWindowTitle(HWND hwnd);

    /// wstring → UTF-8 string
    static std::string wstringToUtf8(const std::wstring& wstr);

    /// UTF-8 string 到 wstring
    static std::wstring utf8ToWstring(const std::string& str);

    /// 跨代码页无损路径序列化 (std::filesystem::path → UTF-8 string，严禁对路径调用 .string())
    static std::string pathToUtf8(const std::filesystem::path& path);

    /// 跨代码页无损路径反序列化 (UTF-8 string → std::filesystem::path，支持简/繁/日/韩/俄/西/葡等全 Unicode 路径)
    static std::filesystem::path utf8ToPath(std::string_view utf8Path);

    /// 原生窗口激活/切换结果枚举
    enum class WindowActivateOutcome {
        NotFound = 0,
        Activated = 1,
        Minimized = 2
    };

    /// 读取指定进程的完整命令行（通过 ntdll!NtQueryInformationProcess(60)，仅需 PROCESS_QUERY_LIMITED_INFORMATION）
    static std::wstring queryProcessCommandLine(DWORD pid);

    /// 从启动参数中自动提取便携版/多 Profile 匹配指纹（如 --user-data-dir=... / --profile-directory=...）
    static std::wstring extractProfileMatchHintFromArgs(const std::wstring& args);

    /// 将指定顶层窗口安全激活并置前（自动解锁前台、还原最小化窗口，不触发 Alt 菜单）
    static bool activateWindowForeground(HWND hwnd);

    /// 按可执行文件名/完整路径 + 可选命令行特征 + 可选标题子串，按 Z-order 查找最佳顶层窗口 (<3ms)
    static HWND findTopLevelWindowByExe(const std::wstring& exeOrPath,
                                        const std::wstring& cmdLineFilter = L"",
                                        const std::wstring& titleFilter = L"");

    /// 按可执行文件名/路径激活已有窗口，或在 toggleIfForeground=true 且已处于前台时最小化切换
    static WindowActivateOutcome activateOrToggleWindowByExe(const std::wstring& exeOrPath,
                                                             bool toggleIfForeground,
                                                             const std::wstring& cmdLineFilter = L"",
                                                             const std::wstring& titleFilter = L"");

    /// 按窗口标题子串（及可选可执行文件名）查找并激活顶层窗口
    static bool focusWindowByTitle(const std::wstring& titleSubstr,
                                   const std::wstring& optionalExeOrPath = L"");

    /// 获取窗口的进程名 (UTF-8)
    static std::string getProcessNameFromWindow(HWND hwnd);

    /// 获取窗口所属进程的完整可执行文件路径 (宽字符)
    static std::wstring getProcessPathFromWindow(HWND hwnd);

    /// Base64 编码
    static std::string base64Encode(const std::vector<uint8_t>& data);

    /// 字符串转小写
    static std::string toLower(std::string str);

    /// 宽字符串转小写
    static std::wstring toLower(std::wstring str);

    /// 批量图标提取请求描述符
    struct FileTypeIconQuery {
        std::wstring extension;
        bool isDirectory = false;
        std::wstring filePath;
    };

    /// 获取文件扩展名或具体文件路径对应的 Windows 原生高清图标（纯 Win32 零 Shell 快路径 + 进程外隔离兜底，主进程 0 Shell 扩展污染）
    static std::string getFileTypeIconBase64(const std::wstring& extension,
                                             bool isDirectory,
                                             const std::wstring& filePath = L"");

    /// 批量提取多个文件/扩展名/shell:AppsFolder 图标（缓存未命中且需 Shell 兜底的项一次性打包单次短命 Worker 完成）
    static std::vector<std::string> batchGetFileTypeIconsBase64(
        const std::vector<FileTypeIconQuery>& queries);

    /// 清空文件类型图标内存缓存（仅供单元测试隔离验证）
    static void clearFileTypeIconCacheForTesting();

    /// 查询当前文件类型图标缓存条目数（仅供单元测试验证静态后缀共享命中率）
    static size_t getFileTypeIconCacheSizeForTesting();

    /// 复制宽文本到剪贴板（支持剪贴板占用重试与异常内存释放保护）
    static bool copyToClipboard(const std::wstring& wtext, HWND owner = nullptr);

    /// 复制 UTF-8 文本到剪贴板
    static bool copyToClipboard(const std::string& text, HWND owner = nullptr);

    /// 读取当前剪贴板中的纯文本 (UTF-8)；若剪贴板为空或非文本格式则返回空字符串
    static std::string getClipboardText();

    /// 复制文件路径到剪贴板 (CF_HDROP)，方便用户直接在资源管理器或聊天软件中 Ctrl+V 粘贴文件
    static bool copyFileToClipboard(const std::wstring& filePath, HWND owner = nullptr);

    /// 复制 GIF 动图到剪贴板 (CF_HDROP + CF_DIB + GIF 复合格式)
    /// 微信/QQ等现代聊天软件 Ctrl+V 粘贴时直接识别为可自动循环播放的动图，其它软件粘贴首帧 DIB
    static bool copyGifToClipboard(const std::wstring& filePath, HWND owner = nullptr);

    /// 在 Windows 资源管理器中打开并定位选中指定文件
    static bool showInExplorer(const std::wstring& filePath);

    /// 启用全局高分屏 (DPI) 感知
    /// 解决高分屏下截屏、鼠标手势坐标以及窗口渲染产生的偏移问题
    static void enableHighDpiSupport();

    /// 获取全部多显示器合并后的真实物理边界
    static RECT getVirtualScreenPhysicalBounds();

    /// 获取指定窗口的物理 DPI 缩放比例 (例如 125% DPI 时返回 1.25；截图 1:1 坐标映射始终使用本函数)
    static float getDpiScale(HWND hwnd = nullptr);

    /// 设置/查询全局界面视觉缩放偏好（SSOT：`/general/uiScale`，"auto" 或 "85".."150"）
    static void setUiScalePreference(const std::string& pref);
    static std::string getUiScalePreference();

    /// 解析指定窗口/显示器上的用户界面缩放乘数（"auto" 时依高分屏分辨率与系统 DPI 自适应，范围 [0.85, 1.50]）
    static float getUserUiScaleMultiplier(HWND hwnd = nullptr);
    static float getUserUiScaleMultiplierForMonitor(HMONITOR monitor);

    /// 获取全栈统一视觉 UI 缩放倍率（= 物理 DPI 缩放 * 用户界面缩放乘数，供全部原生 D2D 工具栏/菜单/HUD 消费）
    static float getUiScale(HWND hwnd = nullptr);
    static float getUiScaleForMonitor(HMONITOR monitor);
    static float getUiScaleForDpi(unsigned dpi, HMONITOR monitor = nullptr);
    static float getUiScaleAtPoint(POINT screenPt);

    /// 零隐私防截策略 (Zero WDA_EXCLUDEFROMCAPTURE)：
    /// 保证 Tools3000 所有 UI 均支持被截图抓取，显式设置 WDA_NONE
    static bool allowWindowCapture(HWND hwnd);

    /// 判断当前会话是否为远程桌面 / 远程协助会话 (RDP / RemoteControl)
    static bool isRemoteDesktopSession();

    /// 判断当前环境是否可安全对录屏/长截图控制栏启用 WDA_EXCLUDEFROMCAPTURE：
    /// 要求非远程桌面会话 (SM_REMOTESESSION == 0，否则控制条在 RDP 画面流中对用户肉眼彻底隐身)
    /// 且系统内核 >= Windows 10 2004 / Server 2022 (Build 19041，防止旧版 Server 2016/2019 退化黑块)
    static bool canSafelyExcludeWindowFromCapture();

    /// 在安全环境下按需应用 WDA_EXCLUDEFROMCAPTURE，若处于 RDP 或旧版 Server 则自动回退 WDA_NONE 保可见
    static bool applyCaptureExclusionIfSafe(HWND hwnd, bool wantExclude);

    /// 向后兼容接口：执行零隐私防截策略，强制设置 WDA_NONE 确保能被截图
    static bool excludeWindowFromCapture(HWND hwnd);

    /// 判断窗口是否为桌面背景窗口 (Progman / WorkerW)
    static bool isDesktopWindow(HWND hwnd);

    /// 判断窗口是否为任务栏窗口 (Shell_TrayWnd / Shell_SecondaryTrayWnd)
    static bool isTaskbarWindow(HWND hwnd);

    /// 判断窗口是否在当前 Windows 虚拟桌面上真实可见：
    /// 联合检测 IsWindowVisible/IsIconic、DWMWA_CLOAKED（含其他虚拟桌面与挂起 UWP 窗口）、
    /// WS_EX_LAYERED 零透明度幽灵窗与 COM IVirtualDesktopManager::IsWindowOnCurrentVirtualDesktop。
    static bool isWindowVisibleOnCurrentDesktop(HWND hwnd);

    /// 判断系统界面语言是否为中文
    static bool isSystemLanguageChinese();

    /// 判断指定窗口是否处于全屏独占模式（如 3D 游戏、全屏播放等）
    /// 自动排除桌面、任务栏等系统特殊窗口
    static bool isWindowFullscreen(HWND hwnd);

    /// 纯几何策略判定：无标题栏（非 WS_CAPTION）窗口是否处于全屏状态
    /// （用于无边框全屏游戏与常规无边框最大化办公窗的精准区分，支持离线单测）
    static bool evaluateBorderlessFullscreenGeometry(
        const RECT& rcWindow,
        const RECT& rcMonitor,
        const RECT& rcWork,
        bool isZoomed,
        bool d3dExclusive,
        LONG tolerancePx = 4) noexcept;

    /// 判断指定窗口所属进程是否命中全域免打扰进程黑名单（复用 /hotkeys/globalExcludedApps 单一事实源，支持 .exe/.bin 等格式）
    static bool isWindowGloballyExcluded(HWND hwnd);

    /// 判断窗口类名是否为生产力工具类（浏览器、资源管理器、IDE、CEF、Electron、Qt、UWP、Tools3000 UI 等）
    static bool isProductivityToolkitClassName(std::wstring_view cls) noexcept;

    /// 仅对真正的全屏独占（3D 游戏、视频播放器等）免打扰；IDE、浏览器、CEF、Qt、Tools3000 全屏不跳过
    static bool shouldBypassFullscreenInteractions(bool isFullscreen, const wchar_t* cls) noexcept;
    static bool shouldBypassFullscreenInteractions(bool isFullscreen, std::wstring_view cls) noexcept;
    static bool shouldBypassFullscreenInteractions(bool isFullscreen, const std::wstring& cls) noexcept;
    static bool shouldBypassFullscreenInteractions(bool isFullscreen, bool isProductivityClass) noexcept;

    /// 重载：直接传入窗口句柄检测是否应避让全屏独占交互（包含全屏检测与类名白名单）
    static bool shouldBypassFullscreenInteractions(HWND hwnd);

    /// 解析全屏防打扰策略模式字符串 ("smart" | "strict_all" | "gesture_only" | "off")
    static FullscreenPolicyMode parseFullscreenPolicyMode(std::string_view modeStr) noexcept;

    /// 将全屏防打扰策略模式枚举序列化为字符串
    static const char* fullscreenPolicyModeToString(FullscreenPolicyMode mode) noexcept;

    /// 设置当前运行期全局全屏防打扰策略模式（无锁原子更新，供高频热路径零开销读取）
    static void setFullscreenPolicyMode(FullscreenPolicyMode mode) noexcept;

    /// 获取当前运行期全局全屏防打扰策略模式
    static FullscreenPolicyMode getFullscreenPolicyMode() noexcept;

    /// 判定进程名或窗口类名是否属于专用影音播放器 (PotPlayer / VLC / MPV / MPC-HC / Bilibili 等)
    static bool isMediaPlayerProcessOrClass(std::wstring_view processName, std::wstring_view className) noexcept;

    /// 判定进程名或窗口类名是否属于幻灯片/PPT 全屏演示软件 (PowerPoint / WPS 演示 / LibreOffice Impress 等)
    static bool isPresentationProcessOrClass(std::wstring_view processName, std::wstring_view className) noexcept;

    /// 获取内置默认远程桌面与虚拟机客户端进程名白名单（单一事实源）
    static std::vector<std::string> defaultRemoteTargetProcesses();

    /// 获取内置默认远程桌面与虚拟机客户端窗口类名白名单（单一事实源）
    static std::vector<std::string> defaultRemoteTargetClasses();

    /// 判定进程名或窗口类名是否命中内置默认远程桌面/虚拟机客户端列表
    static bool isDefaultRemoteDesktopOrVmProcessOrClass(std::wstring_view processName,
                                                         std::wstring_view className) noexcept;

    /// 判定进程名、窗口类名或可执行路径是否属于已知游戏或游戏引擎宿主 (Dota 2 / CS2 / LoL / Unity / Unreal / SDL / SteamApps 等)
    static bool isKnownGameProcessOrClass(std::wstring_view processName,
                                          std::wstring_view className,
                                          std::wstring_view exePath = L"") noexcept;

    /// 将全屏场景枚举序列化为可读 ASCII 字符串（用于可观测日志与排障）
    static const char* fullscreenSceneToString(FullscreenScene scene) noexcept;

    /// 智能识别全屏窗口所属场景分类（纯函数，支持单元测试无窗口直接验证）
    static FullscreenScene classifyFullscreenScene(bool isFullscreen,
                                                   std::wstring_view processName,
                                                   std::wstring_view className,
                                                   std::wstring_view exePath = L"") noexcept;

    /// 智能识别全屏窗口所属场景并返回结构化命中原因（纯函数，脱敏仅保留文件名，支持离线单测）
    static FullscreenSceneDiagnostics diagnoseFullscreenScene(bool isFullscreen,
                                                              std::wstring_view processName,
                                                              std::wstring_view className,
                                                              std::wstring_view exePath = L"");

    /// 智能识别指定窗口句柄所属场景分类（综合全屏几何检测、进程名、窗口类名、安装路径及已知电竞游戏前台活动态）
    static FullscreenScene classifyWindowScene(HWND hwnd);

    /// 智能识别指定窗口句柄所属场景并返回结构化命中原因（供 [FullscreenHotkey] 可观测日志与排障使用）
    static FullscreenSceneDiagnostics diagnoseWindowScene(HWND hwnd);

    /// 获取最近一次由 classifyWindowScene / diagnoseWindowScene 缓存的轻量诊断快照（零重复 Win32 探测开销）
    static FullscreenSceneDiagnostics getLastWindowSceneDiagnostics(HWND expectedHwnd = nullptr,
                                                                    uint64_t maxAgeMs = 500);

    /// 判定在指定场景与策略模式下是否应当挂起/临时卸载全局热键（如让出 Dota 2 的 F1 选英雄键）
    static bool shouldSuspendHotkeysForScene(FullscreenScene scene, FullscreenPolicyMode mode) noexcept;

    /// 判定在指定场景与策略模式下是否应当停用鼠标手势拦截（防止游戏内右键移动/压枪受阻或播放器右键菜单误触）
    static bool shouldSuspendGesturesForScene(FullscreenScene scene,
                                              FullscreenPolicyMode mode,
                                              std::wstring_view className = L"") noexcept;

    /// 判定在指定场景与策略模式下是否应当跳过截图/录屏/OCR 触发（游戏内静默，但 Smart 模式下看电影全屏允许截图）
    static bool shouldBypassCaptureForScene(FullscreenScene scene, FullscreenPolicyMode mode) noexcept;

    /// 判定在指定场景与策略模式下是否应当抑制屏幕触发角、按键回显与鼠标聚光灯特效（游戏与看电影全屏均免打扰）
    static bool shouldBypassOverlaysForScene(FullscreenScene scene, FullscreenPolicyMode mode) noexcept;

    /// 窗口句柄级便捷判定：当前窗口是否应当挂起全局热键
    static bool shouldSuspendHotkeysForWindow(HWND hwnd, FullscreenPolicyMode mode = getFullscreenPolicyMode());

    /// 判定在指定全屏上下文下是否应当静默窗口管理引擎 (WindowKit / Alt+Tab 速切)：
    /// Smart 模式下仅针对明确识别的已知游戏/游戏引擎静默，绝不把未知无边框全屏办公/工具窗口误判为游戏导致速切失效。
    static bool shouldSuspendWindowKitForContext(bool isFullscreen,
                                                 std::wstring_view processName,
                                                 std::wstring_view className,
                                                 std::wstring_view exePath,
                                                 FullscreenPolicyMode mode) noexcept;

    /// 窗口句柄级便捷判定：当前窗口是否应当静默窗口管理引擎 (WindowKit)
    static bool shouldSuspendWindowKitForWindow(HWND hwnd, FullscreenPolicyMode mode = getFullscreenPolicyMode());

    /// 窗口句柄级便捷判定：当前窗口是否应当停用鼠标手势
    static bool shouldSuspendGesturesForWindow(HWND hwnd, FullscreenPolicyMode mode = getFullscreenPolicyMode());

    /// 窗口句柄级便捷判定：当前窗口是否应当跳过截图/录屏
    static bool shouldBypassCaptureForWindow(HWND hwnd, FullscreenPolicyMode mode = getFullscreenPolicyMode());

    /// 窗口句柄级便捷判定：当前窗口是否应当抑制触发角与屏幕浮层特效
    static bool shouldBypassOverlaysForWindow(HWND hwnd, FullscreenPolicyMode mode = getFullscreenPolicyMode());

    /// 查询句柄对应进程是否拥有管理员提升权限
    static bool queryProcessElevated(HANDLE process);

    /// 查询当前主进程是否拥有管理员提升权限
    static bool isCurrentProcessElevated();

    /// 查询当前主进程是否拥有管理员提升权限（语义别名）
    static bool isProcessElevated();

    /// 离线快速校验目标二进制文件是否具备有效的 Authenticode 数字签名
    static bool hasValidAuthenticodeSignature(const std::filesystem::path& filePath);

    /// 判断 WinVerifyTrust 返回值是否仅因根证书/主题未被系统信任导致（严禁放行篡改、未签名、过期、吊销或显式不信任）
    static bool isUntrustedRootOnlyTrustStatus(long trustStatus);

    /// 独立复核 PE 内嵌 Authenticode 签名与内容摘要：验证 PKCS#7 密码学签名有效，且 PE 真实内容摘要与
    /// SPC_INDIRECT_DATA_CONTENT 中声明的强摘要（SHA-256/384/512）100% 字节级一致
    static bool verifyAuthenticodeFileDigest(const std::filesystem::path& filePath);

    /// 提取 PE 内嵌 Authenticode 叶签名者证书的 64 位小写 SHA-256 指纹（同步验证 PKCS#7 签名与 PE 内容摘要有效，失败返回空串）
    static std::string getAuthenticodeSignerSha256(const std::filesystem::path& filePath);

    /// Authenticode 签名校验结构化诊断结果（用于排障日志与回归断言）
    struct AuthenticodeVerifyDiagnostics {
        bool ok = false;
        long targetStatus = 0;
        long hostStatus = 0;
        std::string targetThumbPrefix;
        std::string hostThumbPrefix;
        std::string reason;
    };

    /// 更新信任策略所需的宿主/目标 Authenticode 分级探测结果（供 UpdateTrustPolicy 单调棘轮裁决）
    struct AuthenticodePolicyInspection {
        int hostTier = 0;          // 0=Unsigned, 1=SelfSigned, 2=PublicCaTrusted
        int targetState = 0;       // 0=NotApplicable, 1=Unsigned, 2=SelfSignedMatchedHost, 3=SelfSignedMismatch, 4=PublicCaTrusted, 5=TamperedOrInvalid
        long targetStatus = 0;
        long hostStatus = 0;
        std::string targetThumbPrefix;
        std::string hostThumbPrefix;
        std::string reason;
    };

    /// 校验目标可执行文件签名并返回结构化诊断结果（含目标/宿主 WinVerifyTrust 状态码、叶证书 SHA-256 前 8 位前缀与判定原因）
    static AuthenticodeVerifyDiagnostics verifyTrustedOrMatchingAuthenticodeSignature(
        const std::filesystem::path& filePath,
        const std::filesystem::path& referenceHostPath = {});

    /// 面向更新信任棘轮的宿主与目标 Authenticode 分级探测（不直接拒绝无签名目标，将分级交给 UpdateTrustPolicy 裁决）
    static AuthenticodePolicyInspection inspectAuthenticodeForUpdatePolicy(
        const std::filesystem::path& filePath,
        const std::filesystem::path& referenceHostPath = {});

    /// 校验目标可执行文件签名：系统受信任 CA 签名直接放行；过渡自签态下仅当 PE 摘要完整无篡改且叶签名者 SHA-256 与运行宿主一致时放行（严禁降级公信签宿主）
    static bool hasTrustedOrMatchingAuthenticodeSignature(
        const std::filesystem::path& filePath,
        const std::filesystem::path& referenceHostPath = {});

    struct WindowProcessQuery {
        bool queryLimitedOk = false;
        bool queryInformationOk = false;
        bool tokenQueryOk = false;
        bool tokenElevated = false;
    };

    /// 探测对本窗口进程的查询权限。勿在 WH_MOUSE_LL 热路径调用。
    static WindowProcessQuery queryWindowProcessAccess(HWND hwnd);

    /// 查询窗口所属进程是否提升权限
    static bool isWindowProcessElevated(HWND hwnd);

    /// 目标完整性更高时，Medium IL 的 WH_MOUSE_LL 收不到事件，PostMessage / SendInput 会被 UIPI 丢掉。
    static bool isWindowHigherIntegrity(HWND hwnd);

    /// Explorer / 桌面空格快速预览焦点就绪快照（纯数据结构，便于离线单测与热路径无阻塞判定解耦）
    struct QuickLookFocusSnapshot {
        bool isExplorer = false;
        bool isDesktop = false;

        bool hasGlobalInfo = false;
        bool globalHasCaret = false;
        bool globalInMenuMode = false;
        bool globalActiveInForegroundTree = true;
        bool globalFocusInForegroundTree = true;
        bool globalFocusInsideShellView = true;
        std::wstring_view globalFocusClass;

        bool hasThreadInfo = false;
        bool threadHasCaret = false;
        bool threadInMenuMode = false;
        bool threadFocusInsideShellView = true;
        std::wstring_view threadFocusClass;

        bool hasVisibleInlineEdit = false;
    };

    /// 统一判定窗口类名是否属于文本输入控件或 IME/TSF 组字候选窗（大小写不敏感，纯内存零系统调用）
    static bool isQuickLookTextInputOrImeClass(std::wstring_view className) noexcept;

    /// 纯策略判定：根据双 GUITHREADINFO 快照与可见行内编辑框状态决定是否允许触发 QuickLook 空格预览
    static bool evaluateExplorerQuickLookReadiness(const QuickLookFocusSnapshot& snapshot) noexcept;

    /// 无阻塞快速扫描指定容器下是否存在可见的行内重命名 Edit/RichEdit 子窗（有界节点上限，0 SendMessage）
    /// requireShellDefViewAncestor 为 true 时仅匹配位于 SHELLDLL_DefView 子树内的编辑框（排除地址栏/搜索框）
    static bool hasVisibleShellViewInlineEdit(HWND containerRoot, bool requireShellDefViewAncestor = true) noexcept;

    /// 快速检测指定顶层窗口是否为处于文件视图（非重命名/编辑/IME 组字/菜单态）的 Explorer 或桌面（纯 Win32 无锁无 COM）
    static bool isExplorerWindowReadyForQuickLook(HWND foregroundWnd) noexcept;

    /// 快速检测前台窗口是否为处于文件视图（非重命名/地址栏编辑框）的 Explorer 或桌面（纯 Win32 无锁无 COM，可用于底层钩子热路径）
    static bool isForegroundExplorerReadyForQuickLook();

    /// 获取当前活动资源管理器（Explorer）或桌面所选中的文件/文件夹完整物理路径（含跨进程 IShellWindows COM 查询，严禁在 WH_KEYBOARD_LL 内同步调用）
    static std::optional<std::wstring> getSelectedExplorerFile();

    /// 判定给定可执行文件名/路径是否属于异步读取或分步写入剪贴板的 IM 客户端（微信/企微/QQ/TIM/钉钉/飞书等）
    static bool isLateClipboardProcessName(std::wstring_view exeFileName) noexcept;

    /// 自动捕获当前选中的文本（释放多余修饰键后发送 Ctrl+C 并校验剪贴板序列号；若未产生新复制则返回空串，绝不泄露原有剪贴板隐私）
    static std::string captureSelectedText();

    /// 判定当前进程是否运行在自动化测试 / CI 环境中（TOOLS3000_TEST_MODE=1 / CI=true / GITHUB_ACTIONS=true）
    static bool isAutomatedTestEnvironment();

    /// 纯策略判定：自动化测试环境下是否应阻断向外部进程或控制台窗口发送全局 Ctrl+C（防止向 CI Runner 控制台注入 CTRL_C_EVENT）
    static bool shouldSuppressGlobalCtrlCForTesting(
        bool isAutomatedTestEnv,
        DWORD foregroundPid,
        DWORD currentPid,
        const wchar_t* foregroundClassName);

    struct SystemDriveInfo {
        char letter = 0;
        std::wstring path;
        std::wstring volumeLabel;
        std::wstring fileSystem;
        std::wstring typeStr; // "fixed", "remote", "removable", "cdrom", "ramdisk", "unknown"
        uint64_t totalBytes = 0;
        uint64_t freeBytes = 0;
        bool isNetworkDrive = false;
        std::wstring remoteUnc; // 映射网络驱动器对应的远程 UNC 共享路径（如 \\server\share）
        bool online = true;     // 网络驱动器当前连接是否在线可达（断连时不阻塞查询）
    };

    /// 枚举当前系统所有驱动器（包括本地磁盘、映射网络驱动器、U盘/移动硬盘等）
    static std::vector<SystemDriveInfo> getSystemDrives();

    /// 纯只读二进制解析 MS-SHLLINK (.lnk) 快捷方式本地目录目标（零 COM、零第三方 Shell 扩展加载、零网络阻塞）。
    /// 仅当目标为无命令行参数的本地有效目录（非网络盘/UNC）时写入 outTargetDir 并返回 true；
    /// 非 .lnk、带参数、指向文件/网络共享或损坏文件一律静默返回 false。
    static bool tryResolveLocalLnkDirectoryTarget(const std::wstring& lnkPath,
                                                  std::wstring& outTargetDir);

    /// 在配置的文件管理器中直接打开目标目录内部（统一经 FileManagerLauncher 策略路由，绝不弹出「没有注册类」）
    static bool openDirectory(const std::wstring& dirPath);

    /// 在配置的文件管理器中打开目标所在父目录并高亮选中目标本身（支持普通文件与非根目录文件夹；盘符根自动降级为直接打开）
    static bool revealItemInFolder(const std::wstring& itemPath);

    /// 在配置的文件管理器中打开目录或定位高亮选中文件（兼容旧契约：目录直接打开，文件定位选中）
    /// 采用纯进程外隔离启动（Tier 0: FileManagerLauncher/令牌降权直启 -> Tier 1: 无 COM 进程外 explorer.exe /select -> Tier 2: 打开父目录）
    static bool openFolderAndSelectItem(const std::wstring& filePath);

    /// 非阻塞启动/打开指定文件、目录、快捷方式或 shell:AppsFolder 应用程序（本地目录自动路由至 openDirectory；高权限下自动通过桌面 Explorer 降权拉起）
    static bool openFile(const std::wstring& filePath);

    /// 非阻塞启动指定可执行程序或快捷方式（可选参数与工作目录；高权限下优先通过桌面 Explorer 降权拉起）
    static bool openProgram(const std::wstring& filePath,
                            const std::wstring& args = L"",
                            const std::wstring& workingDir = L"");

    /// 非阻塞在系统默认浏览器中打开指定 HTTP/HTTPS 网址
    static bool openUrl(const std::wstring& url);

    /// 非阻塞在记事本中打开指定文件
    static bool openWithNotepad(const std::wstring& filePath);

    /// 非阻塞以管理员身份启动程序
    static bool openFileAsAdmin(const std::wstring& filePath);

    /// 非阻塞弹出 Windows 原生文件属性对话框
    static bool showFileProperties(const std::wstring& filePath);

    /// 解析 Shell 打开目标关联的默认可执行程序名（小写，如 "notepad.exe" / "explorer.exe" / "msedge.exe"）
    static std::wstring resolveShellTargetAssociatedExe(const std::wstring& target,
                                                        const std::wstring& args = L"");

    /// 提取 Shell 打开目标对应的窗口标题匹配提示词（如 "D:\\docs\\账号密码.txt" -> "账号密码"）
    static std::wstring extractShellTargetTitleHint(const std::wstring& target,
                                                    const std::wstring& args = L"");

    /// 判断 Windows 系统任务栏是否为深色模式 (用于自适应托盘图标与浮层明暗)
    static bool isSystemTaskbarDark();

    /// 判断 Windows 应用是否为深色模式 (AppsUseLightTheme, 0: Dark, 1: Light)
    static bool isSystemDarkMode();

    /// 同步进程级 Win32 原生弹出菜单 (CreatePopupMenu / TrackPopupMenuEx) 明暗主题
    /// themeMode: "system" / "dark" / "light"；为空时读取 /general/theme 配置
    static void applyNativeMenuTheme(std::string_view themeMode = "");

    /// 获取/初始化进程级 Job Object (带 JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
    static HANDLE getProcessJobObject();

    /// 将派生子进程安全加入到当前进程树的 Job Object 中
    static bool assignProcessToCurrentJob(HANDLE hProcess);

    /// 强制将文件句柄对应的未写缓冲刷入物理存储硬件 (FlushFileBuffers)
    static bool flushFileToPhysicalDisk(HANDLE hFile);

    /// 原子级写入文件 (写临时文件 + 物理硬件落盘 + ReplaceFile/MoveFileEx 原子替换)
    static bool atomicWriteFileWithFlush(const std::wstring& targetPath, const std::string& data);

    /// 创建系统低物理内存状态事件通知句柄
    static HANDLE createLowMemoryNotification();

    /// 创建轻量级不可见辅助宿主窗口，用于隔绝 Overlay 窗口在 Windows 任务栏与通知区域产生图标
    static HWND createOverlayHelperOwner(HINSTANCE hInstance, const wchar_t* name = L"Tools3000_OverlayHelperOwner");

    /// 将窗口样式标准化为绝对不污染任务栏与 Alt+Tab 的零泄漏 Overlay 窗口
    static void applyTaskbarSafeOverlayStyle(HWND hwnd, bool excludeFromCapture = true);

    /// 精准判定当前运行态是否为 Windows 11 及以上版本（统一委托 RuntimeCapabilities，联动 TOOLS3000_SIMULATE_WIN10=1）
    static bool isWindows11OrNewer() noexcept;

    /// 精准判定当前运行态是否为 Windows 11 22H2 及以上版本（Build >= 22621，统一委托 RuntimeCapabilities，支持 DWMWA_SYSTEMBACKDROP_TYPE）
    static bool isWindows1122H2OrNewer() noexcept;

    /// 跨版本应用 DWM 深色标题栏/边框属性（优先属性 20 [Win10 2004+/Win11]，失败自动回退属性 19 [Win10 1809/1903/1909]）
    static void applyImmersiveDarkMode(HWND hwnd, bool dark) noexcept;

    /// 仅在 Windows 11 22H2+ 上安全应用 DWMWA_SYSTEMBACKDROP_TYPE（Mica/Acrylic），在 Windows 10 上自动跳过避免无效 DWM 调用
    static void applyWin11SystemBackdrop(HWND hwnd, DWORD backdropType) noexcept;

    /// 判定圆角渲染是否应回退至 Win32 SetWindowRgn 裁剪：
    /// - 对带 WS_CAPTION 的标准顶层无边框应用窗口，在 Win11 且 DWM 硬件圆角生效时严禁叠加 SetWindowRgn，
    ///   防止触发 DWM 降级绘制 Win7/Win98 旧式标题栏并保留原生高斯阴影；
    /// - 对 Win10/Server/RDP 或无 WS_CAPTION 的自定义大圆角弹出浮层，保留 RGN 裁剪双保险。
    static bool shouldUseRegionFallbackForRoundedCorners(
        DWORD windowStyle,
        bool isWin11,
        bool dwmCompositionEnabled,
        HRESULT dwmCornerHr) noexcept;

    /// 仅当窗口当前实际绑定了自定义区域时才静默清除 RGN（避免冗余重绘与最大化瞬间闪旧式框）
    static void clearWindowRegionIfSet(HWND hwnd, bool redraw = false) noexcept;

    /// 统一拦截全客户区无边框应用窗口的非客户区重绘消息（WM_NCACTIVATE / WM_NCPAINT / WM_DWMCOMPOSITIONCHANGED），
    /// 彻底杜绝最大化、休眠唤醒与前后台切换时系统 GDI 绘制 Win7/Win98 旧式标题栏。
    /// 返回 true 表示已处理且调用方应直接返回 outResult。
    static bool handleFramelessNonClientMessage(
        HWND hwnd,
        UINT msg,
        WPARAM wParam,
        LPARAM lParam,
        LRESULT& outResult) noexcept;

    /// 为任意 Win32 原生宿主窗口赋予跨平台通用圆角 (全兼容 Windows 10/11/Server 2019/2022/2025)
    static void applyUniversalRoundedCorners(HWND hwnd, int width, int height, int radius = 12);

    /// 为指定窗口显式绑定 Application User Model ID (AUMID)
    /// 确保 Windows 10/11 任务栏按键与对应应用组精准归集并展示独立纯净图标
    static bool setWindowAppUserModelId(HWND hwnd, const std::wstring& aumid);

    /// 为指定快捷方式文件 (.lnk) 写入 Application User Model ID (AUMID)
    /// 确保 Windows 10/11 任务栏固定项与开始菜单条目与运行进程精准归集
    static bool setShortcutAppUserModelId(const std::wstring& shortcutPath, const std::wstring& aumid);

    /// 幂等校验并同步单个快捷方式 (.lnk) 的 AUMID 与自身 TargetPath 图标定位（严禁跨目录污染）
    /// 返回 true 表示实际写入了磁盘变更；若元数据已一致则 0 磁盘写入返回 false
    static bool syncSingleShortcutMetadata(const std::wstring& shortcutPath, const std::wstring& aumid, bool forceRefresh = false);

    /// 全局同步 Tools3000 桌面、开始菜单与任务栏固定快捷方式属性（便携模式自动跳过，常规启动幂等零闪烁）
    static void syncApplicationShortcuts(bool forceRefresh = false);

    /// 应急输入状态自愈与清理：强制释放鼠标捕获、解除光标裁剪并使用 VK_F24 中立脉冲安全释放被卡住的修饰键
    static void emergencyFlushInputState() noexcept;

    /// 构造零剪贴板污染的 Unicode SendInput 键入序列（UTF-16 逐码元 KEYEVENTF_UNICODE，
    /// 统一归一化 CRLF/CR/LF 换行为 VK_RETURN 或 Shift+Enter，全量打标内部输入标签防自回环）
    static std::vector<INPUT> buildUnicodeTypeInputs(std::wstring_view wtext, bool shiftEnterForNewline = false);

    /// 通过 Win32 SendInput + KEYEVENTF_UNICODE 直接向当前焦点窗口键入 UTF-8 文本（零剪贴板污染）
    static bool typeUnicodeText(std::string_view utf8Text, bool shiftEnterForNewline = false);

    /// 清理任意 UTF-8 字节串中的孤立续字节与非法多字节序列（替换为 U+FFFD），确保可安全传入 nlohmann::json::dump()
    static std::string sanitizeUtf8(std::string_view input);

    /// 按字节上限从头部安全截断 UTF-8 字符串，严格对齐码点边界绝不劈断多字节字符，并保证输出为合法 UTF-8
    static std::string truncateUtf8Head(std::string_view input, size_t maxBytes);

    /// 按字节上限从尾部安全保留 UTF-8 字符串，严格对齐码点边界（可选对齐至下一完整行首），保证输出为合法 UTF-8
    static std::string truncateUtf8Tail(std::string_view input, size_t maxBytes, bool alignToLineStart = false);

    /// 记录/查询上一次进程会话是否异常崩溃退出（跨 EXE/插件 DLL 共享单一事实源）
    static void setPreviousSessionEndedUncleanly(bool unclean) noexcept;
    static bool previousSessionEndedUncleanly() noexcept;
};

/// 进程级剪贴板互斥守卫（跨所有 DLL 与线程的唯一事实源）
///
/// Win32 内核在同进程多线程并发调用 OpenClipboard(nullptr) 时不会互相阻塞，双方均会返回 TRUE；
/// 先完成的一方调用 CloseClipboard() 会立刻关闭整个进程的剪贴板并使另一方持有的 GetClipboardData HGLOBAL
/// 失效/释放，引发 0xC0000005 UAF。本守卫为严格叶子锁：持锁期间严禁等待条件变量或获取上层业务锁。
class TOOLS3000CORE_API ProcessClipboardGuard {
public:
    /// 阻塞等待同进程其他线程退出剪贴板临界区（同线程可安全重入）
    ProcessClipboardGuard() noexcept;
    /// 限时尝试获取（timeoutMs == 0 表示纯非阻塞 try_lock，供 UI 线程零卡顿探测）
    explicit ProcessClipboardGuard(int timeoutMs) noexcept;
    ~ProcessClipboardGuard() noexcept;

    ProcessClipboardGuard(const ProcessClipboardGuard&) = delete;
    ProcessClipboardGuard& operator=(const ProcessClipboardGuard&) = delete;
    ProcessClipboardGuard(ProcessClipboardGuard&& other) noexcept;
    ProcessClipboardGuard& operator=(ProcessClipboardGuard&& other) noexcept;

    [[nodiscard]] bool ownsLock() const noexcept;
    explicit operator bool() const noexcept;
    void unlock() noexcept;

private:
    struct DeferredTag {};
    explicit ProcessClipboardGuard(DeferredTag) noexcept;
    friend class ScopedClipboardSession;
    bool m_locked = false;
};

/// 进程级互斥 + Win32 OpenClipboard/CloseClipboard 一体化 RAII 会话
/// 成员析构顺序物理保证 CloseClipboard() 严格先于进程互斥锁释放，且重试退避期间不占用进程内剪贴板锁。
class TOOLS3000CORE_API ScopedClipboardSession {
public:
    ScopedClipboardSession() noexcept;
    ~ScopedClipboardSession() noexcept;

    ScopedClipboardSession(const ScopedClipboardSession&) = delete;
    ScopedClipboardSession& operator=(const ScopedClipboardSession&) = delete;
    ScopedClipboardSession(ScopedClipboardSession&& other) noexcept;
    ScopedClipboardSession& operator=(ScopedClipboardSession&& other) noexcept;

    bool open(HWND ownerHwnd = nullptr,
              int maxAttempts = 1,
              DWORD retryDelayMs = 5,
              int processLockTimeoutMs = -1,
              bool verifyEnumOpen = false) noexcept;

    void close() noexcept;
    [[nodiscard]] bool isOpen() const noexcept;
    explicit operator bool() const noexcept;
    [[nodiscard]] DWORD lastError() const noexcept;

private:
    ProcessClipboardGuard m_procGuard;
    bool m_osOpened = false;
    DWORD m_lastError = 0;
};

/// 栈上 RAII 后台低 I/O 优先级守卫（支持安全嵌套，不导出非模板符号以遵守 DLL 边界规范）
class ScopedBackgroundIoPriority {
public:
    explicit ScopedBackgroundIoPriority(bool enable = true) noexcept
        : m_active(enable && WinUtils::enterBackgroundIoPriority()) {}

    ~ScopedBackgroundIoPriority() noexcept {
        if (m_active) {
            WinUtils::leaveBackgroundIoPriority();
        }
    }

    ScopedBackgroundIoPriority(const ScopedBackgroundIoPriority&) = delete;
    ScopedBackgroundIoPriority& operator=(const ScopedBackgroundIoPriority&) = delete;

    [[nodiscard]] bool isActive() const noexcept { return m_active; }

private:
    bool m_active = false;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_WINUTILS_H
