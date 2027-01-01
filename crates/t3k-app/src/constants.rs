//! `t3k-app` 全域不可变工程常量（零硬编码魔术字面量，单一事实源）。

/// 当前主宿主构建版本号（与工作区包版本同步）。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 主宿主归属模块标识（供组合根核心 RPC 路由归属审计使用）。
pub const HOST_CORE_OWNER_ID: &str = "host_core";

/// 单实例互斥锁与消息窗口角色名。
pub const HOST_INSTANCE_ROLE: &str = "Main";

/// 生命周期测试隔离实例后缀角色名（`--lifecycle-test-instance`）。
pub const LIFECYCLE_TEST_ROLE_PREFIX: &str = "LifecycleTest";

/// Windows 关机层级：主宿主 `0x280` 严格晚于 UI 子进程 `0x300` 退场。
pub const SHUTDOWN_LEVEL_HOST: u32 = 0x0280;

/// Windows 关机层级：UI 子进程 `0x300` 先行退场。
pub const SHUTDOWN_LEVEL_CHILD_UI: u32 = 0x0300;

/// `<300ms` 极速关机快车道硬超时看门狗默认毫秒数（与 `t3k-system` 对齐）。
pub const FAST_SHUTDOWN_WATCHDOG_MS: u32 = 1_500;

/// 热键 3 轮有界退避自愈定时器 ID（与原 C++ `0x455C` 对齐）。
pub const TIMER_ID_HOTKEY_RECONCILE: usize = 0x455C;

/// 隐藏宿主消息窗自定义激活转发消息号（`WM_APP + 101`）。
pub const WM_TOOLS3000_ACTIVATE: u32 = 0x8000 + 101;

/// 隐藏宿主消息窗优雅退出指令消息号（`WM_APP + 102`）。
pub const WM_TOOLS3000_QUIT: u32 = 0x8000 + 102;

/// 后台 IPC 线程向主消息泵线程安全投递截图/录屏模态热键挂起同步消息号（`WM_APP + 103`）。
pub const WM_TOOLS3000_SYNC_CAPTURE_MODAL: u32 = 0x8000 + 103;

/// 跨线程向主消息泵线程安全同步派发热键 Win32 API (`RegisterHotKey` / `UnregisterHotKey` / 探测) 消息号（`WM_APP + 104`）。
pub const WM_TOOLS3000_HOTKEY_DISPATCH: u32 = 0x8000 + 104;

/// 宿主激活转发动作码（经 `WM_TOOLS3000_ACTIVATE` 的 `wParam` 传递）。
pub const ACTIVATE_ACTION_SHOW_SETTINGS: usize = 1;
pub const ACTIVATE_ACTION_SHOW_SEARCH: usize = 2;
pub const ACTIVATE_ACTION_SHOW_CLIPBOARD: usize = 3;
pub const ACTIVATE_ACTION_SHOW_TODO: usize = 4;
pub const ACTIVATE_ACTION_SHOW_TRANSLATE: usize = 5;

/// `WM_SYSCOMMAND` 系统拦截码（经 `KeyboardPipeline` 防抢焦过滤）。
pub const SC_KEYMENU_CODE: usize = 0xF100;
pub const SC_CONTEXTHELP_CODE: usize = 0xF180;
pub const SYSCOMMAND_MASK: usize = 0xFFF0;

/// 假死探活自愈策略默认阈值（100% 对齐 `HungHostRecoveryPolicy.h`）。
pub const HUNG_HOST_STARTUP_GRACE_MS: u64 = 3_000;
pub const HUNG_HOST_RECOVERY_COOLDOWN_MS: u64 = 15_000;
pub const HUNG_HOST_PROBE_TIMEOUT_MS: u32 = 150;

/// 方案 A+ 隔离域对应子进程可执行文件名（复用 `t3k-protocol` 单一事实源）。
pub const EXE_HOST_CORE: &str = t3k_protocol::constants::HOST_CORE_EXE_NAME;
pub const EXE_GPUI_HOST: &str = t3k_protocol::constants::GPUI_HOST_EXE_NAME;
pub const EXE_OVERLAY_HOST: &str = t3k_protocol::constants::OVERLAY_HOST_EXE_NAME;
pub const EXE_WORKER: &str = t3k_protocol::constants::WORKER_EXE_NAME;
/// 兼容别名：原 WindowKit 已退役并并入 P3 `Tools3000_Overlay.exe` (`EXE_OVERLAY_HOST`)。
pub const EXE_WINDOW_KIT: &str = t3k_protocol::constants::WINDOW_KIT_EXE_NAME;
/// 兼容别名：指向终局 P4 工作进程 `Tools3000_Worker.exe`。
pub const EXE_MEDIA_WORKER: &str = EXE_WORKER;
pub const EXE_SEARCH_SERVICE: &str = t3k_protocol::constants::SEARCH_SERVICE_EXE_NAME;
pub const EXE_VIEWER: &str = t3k_protocol::constants::PICASA_VIEWER_EXE_NAME;

/// 域 1 常驻主宿主严禁静态导入或冷启预载的重型 DLL 关键字前缀（小写匹配）。
///
/// 说明：全仓严守冷启 0 重型图形 / 编解码 / 推理 / 浏览器 DLL 预载红线。
pub const FORBIDDEN_PRELOAD_DLL_PREFIXES: &[&str] = &[
    "d3d11",
    "dxgi",
    "d2d1",
    "dcomp",
    "onnxruntime",
    "avcodec",
    "avformat",
    "avutil",
    "swscale",
    "swresample",
    "opencv",
    "webview2loader",
];

/// 系统 IME 隐形辅助窗类名（假死顶层窗探活时跳过，100% 对齐 `HungHostRecoveryPolicy.h`）。
pub const SYSTEM_AUXILIARY_WINDOW_CLASSES: &[&str] = &[
    "IME",
    "MSCTFIME UI",
    "Default IME",
    "CiceroUIWndFrame",
];

/// 跨进程前台激活权移交的 GPUI 命令白名单。
pub const FOREGROUND_GRANT_HOST_COMMANDS: &[&str] = &[
    "show",
    "toggle",
    "focus",
    "focusSearch",
    "openPage",
    "openTodo",
    "openTranslator",
];

/// 跨进程前台激活权移交的 GPUI 事件白名单。
pub const FOREGROUND_GRANT_HOST_EVENTS: &[&str] = &[
    "window.show",
    "settings.open",
    "search.open",
    "todo.open",
    "translate.open",
];

/// 单实例转发查找消息窗的最长重试等待毫秒数。
pub const SINGLE_INSTANCE_FORWARD_TIMEOUT_MS: u32 = 1_500;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_domain_executable_constants_match_contract() {
        assert_eq!(EXE_HOST_CORE, "Tools3000.exe");
        assert_eq!(EXE_GPUI_HOST, "Tools3000_GpuiHost.exe");
        assert_eq!(EXE_OVERLAY_HOST, "Tools3000_Overlay.exe");
        assert_eq!(EXE_WINDOW_KIT, EXE_OVERLAY_HOST);
        assert_eq!(EXE_WORKER, "Tools3000_Worker.exe");
        assert_eq!(EXE_MEDIA_WORKER, EXE_WORKER);
        assert_eq!(EXE_SEARCH_SERVICE, "Tools3000_Service.exe");
        assert_eq!(EXE_VIEWER, "Tools3000_Picasa_Viewer.exe");
    }
}
