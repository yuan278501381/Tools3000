// ─────────────────────────────────────────────────────────────────────────────
// SystemCommandCatalog.cpp — 进程内超轻量 Windows 极客系统命令 & 系统设置目录与白名单执行器
// ─────────────────────────────────────────────────────────────────────────────

#include "search/SystemCommandCatalog.h"
#include "search/SearchTextMatcher.h"

#include <windows.h>
#include <shellapi.h>

#include <algorithm>
#include <array>
#include <cctype>

namespace tools3000::search {

namespace {

constexpr auto kBuiltinCommands = std::to_array<SystemCommandSpec>({
    // ── 一、经典 Windows 极客系统命令与管理工具 (34 项 + 3 项历史内置系统设置) ────
    {
        "env",
        "search.cmd.env",
        "Edit System Environment Variables",
        "编辑系统环境变量",
        "rundll32.exe sysdm.cpl,EditEnvironmentVariables",
        "env environment variables path sysdm huanjing huanjingbianliang hjbl 环境变量 编辑环境变量 系统环境变量 路径",
        L"rundll32.exe",
        L"sysdm.cpl,EditEnvironmentVariables",
        nullptr,
        "sliders",
        true,
        false,
        false,
    },
    {
        "services",
        "search.cmd.services",
        "Windows Services",
        "Windows 服务管理",
        "services.msc",
        "services services.msc svc fuwu fw 服务 服务管理 系统服务",
        L"services.msc",
        nullptr,
        nullptr,
        "settings",
        true,
        false,
        false,
    },
    {
        "devmgmt",
        "search.cmd.devmgmt",
        "Device Manager",
        "设备管理器",
        "devmgmt.msc",
        "devmgmt devmgmt.msc device manager driver shebei sbglq 设备管理器 设备 驱动",
        L"devmgmt.msc",
        nullptr,
        nullptr,
        "cpu",
        true,
        false,
        false,
    },
    {
        "ncpa",
        "search.cmd.ncpa",
        "Network Connections",
        "网络连接与适配器",
        "ncpa.cpl",
        "ncpa ncpa.cpl network adapter ethernet wifi wangluo wllj 网络连接 网卡 适配器",
        L"ncpa.cpl",
        nullptr,
        nullptr,
        "network",
        true,
        false,
        false,
    },
    {
        "regedit",
        "search.cmd.regedit",
        "Registry Editor",
        "注册表编辑器",
        "regedit.exe",
        "regedit registry editor reg zhucebiao zcb 注册表 注册表编辑器",
        L"regedit.exe",
        nullptr,
        nullptr,
        "wrench",
        true,
        false,
        false,
    },
    {
        "cmd",
        "search.cmd.cmd",
        "Command Prompt",
        "命令提示符",
        "cmd.exe",
        "cmd command prompt console mingling mltsf 命令提示符 命令行",
        L"cmd.exe",
        nullptr,
        nullptr,
        "terminal",
        true,
        false,
        false,
    },
    {
        "wt",
        "search.cmd.wt",
        "Windows Terminal",
        "Windows 终端",
        "wt.exe",
        "wt terminal windows terminal shell zhongduan zd 终端",
        L"wt.exe",
        nullptr,
        L"powershell.exe",
        "terminal",
        true,
        false,
        false,
    },
    {
        "powershell",
        "search.cmd.powershell",
        "Windows PowerShell",
        "Windows PowerShell",
        "powershell.exe",
        "powershell pwsh ps shell 命令行 终端",
        L"powershell.exe",
        nullptr,
        nullptr,
        "terminal",
        true,
        false,
        false,
    },
    {
        "taskmgr",
        "search.cmd.taskmgr",
        "Task Manager",
        "任务管理器",
        "taskmgr.exe",
        "taskmgr task manager process renwu rwglq 任务管理器 进程 性能",
        L"taskmgr.exe",
        nullptr,
        nullptr,
        "activity",
        true,
        false,
        false,
    },
    {
        "resmon",
        "search.cmd.resmon",
        "Resource Monitor",
        "资源监视器",
        "resmon.exe",
        "resmon resource monitor ziyuan zyjsq 资源监视器 句柄 端口",
        L"resmon.exe",
        nullptr,
        nullptr,
        "activity",
        true,
        false,
        false,
    },
    {
        "perfmon",
        "search.cmd.perfmon",
        "Performance Monitor",
        "性能监视器",
        "perfmon.exe",
        "perfmon performance monitor xingneng xnjsq 性能监视器",
        L"perfmon.exe",
        nullptr,
        nullptr,
        "activity",
        true,
        false,
        false,
    },
    {
        "diskmgmt",
        "search.cmd.diskmgmt",
        "Disk Management",
        "磁盘管理",
        "diskmgmt.msc",
        "diskmgmt disk management partition volume cipan cpgl 磁盘管理 分区 卷",
        L"diskmgmt.msc",
        nullptr,
        nullptr,
        "harddrive",
        true,
        false,
        false,
    },
    {
        "compmgmt",
        "search.cmd.compmgmt",
        "Computer Management",
        "计算机管理",
        "compmgmt.msc",
        "compmgmt computer management jisuanji jsjgl 计算机管理",
        L"compmgmt.msc",
        nullptr,
        nullptr,
        "settings",
        true,
        false,
        false,
    },
    {
        "eventvwr",
        "search.cmd.eventvwr",
        "Event Viewer",
        "事件查看器",
        "eventvwr.msc",
        "eventvwr event viewer logs shijian sjckq 事件查看器 系统日志",
        L"eventvwr.msc",
        nullptr,
        nullptr,
        "filetext",
        true,
        false,
        false,
    },
    {
        "gpedit",
        "search.cmd.gpedit",
        "Local Group Policy Editor",
        "本地组策略编辑器",
        "gpedit.msc",
        "gpedit group policy zucelue zcl 组策略 本地组策略",
        L"gpedit.msc",
        nullptr,
        nullptr,
        "shield",
        true,
        false,
        false,
    },
    {
        "secpol",
        "search.cmd.secpol",
        "Local Security Policy",
        "本地安全策略",
        "secpol.msc",
        "secpol security policy anquan aqcl 安全策略 本地安全策略",
        L"secpol.msc",
        nullptr,
        nullptr,
        "shield",
        true,
        false,
        false,
    },
    {
        "mstsc",
        "search.cmd.mstsc",
        "Remote Desktop Connection",
        "远程桌面连接",
        "mstsc.exe",
        "mstsc rdp remote desktop yuancheng yczm 远程桌面",
        L"mstsc.exe",
        nullptr,
        nullptr,
        "monitor",
        true,
        false,
        false,
    },
    {
        "control",
        "search.cmd.control",
        "Control Panel",
        "控制面板",
        "control.exe",
        "control control panel kongzhi kzmb 控制面板",
        L"control.exe",
        nullptr,
        nullptr,
        "settings",
        false,
        false,
        false,
    },
    {
        "appwiz",
        "search.cmd.appwiz",
        "Programs and Features",
        "程序和功能（卸载软件）",
        "appwiz.cpl",
        "appwiz appwiz.cpl programs features uninstall chengxu xiezai cxhgn 程序和功能 卸载软件 卸载程序",
        L"appwiz.cpl",
        nullptr,
        nullptr,
        "wrench",
        false,
        false,
        false,
    },
    {
        "inetcpl",
        "search.cmd.inetcpl",
        "Internet Options & Proxy",
        "Internet 属性与代理",
        "inetcpl.cpl",
        "inetcpl inetcpl.cpl internet options proxy daili wangluoshuxing 代理 互联网选项",
        L"inetcpl.cpl",
        nullptr,
        nullptr,
        "network",
        false,
        false,
        false,
    },
    {
        "firewall",
        "search.cmd.firewall",
        "Windows Defender Firewall",
        "Windows 防火墙高级安全",
        "wf.msc",
        "firewall wf.msc defender fanghuoqiang fhq 防火墙 端口规则",
        L"wf.msc",
        nullptr,
        nullptr,
        "shield",
        true,
        false,
        false,
    },
    {
        "sysdm",
        "search.cmd.sysdm",
        "System Properties",
        "系统属性",
        "sysdm.cpl",
        "sysdm sysdm.cpl system properties computer name xitongshuxing xtsx 系统属性 高级系统设置",
        L"sysdm.cpl",
        nullptr,
        nullptr,
        "settings",
        true,
        false,
        false,
    },
    {
        "msinfo32",
        "search.cmd.msinfo32",
        "System Information",
        "系统信息",
        "msinfo32.exe",
        "msinfo32 system information hardware bios xitongxinxi xtxx 系统信息 硬件信息",
        L"msinfo32.exe",
        nullptr,
        nullptr,
        "cpu",
        false,
        false,
        false,
    },
    {
        "dxdiag",
        "search.cmd.dxdiag",
        "DirectX Diagnostic Tool",
        "DirectX 诊断工具",
        "dxdiag.exe",
        "dxdiag directx diagnostic gpu xianka zhenduan 诊断工具 显卡信息",
        L"dxdiag.exe",
        nullptr,
        nullptr,
        "cpu",
        false,
        false,
        false,
    },
    {
        "winver",
        "search.cmd.winver",
        "About Windows Version",
        "关于 Windows 版本",
        "winver.exe",
        "winver windows version build banben xtbb 系统版本 关于Windows",
        L"winver.exe",
        nullptr,
        nullptr,
        "settings",
        false,
        false,
        false,
    },
    {
        "netplwiz",
        "search.cmd.netplwiz",
        "User Accounts",
        "用户账户管理",
        "netplwiz.exe",
        "netplwiz user accounts login yonghu yhzh 用户账户 自动登录",
        L"netplwiz.exe",
        nullptr,
        nullptr,
        "shield",
        true,
        false,
        false,
    },
    {
        "taskschd",
        "search.cmd.taskschd",
        "Task Scheduler",
        "任务计划程序",
        "taskschd.msc",
        "taskschd task scheduler cron jihua rwjh 任务计划程序 定时任务",
        L"taskschd.msc",
        nullptr,
        nullptr,
        "settings",
        true,
        false,
        false,
    },
    {
        "certmgr",
        "search.cmd.certmgr",
        "Certificate Manager",
        "证书管理器",
        "certmgr.msc",
        "certmgr certificates ssl tls zhengshu zsgl 证书管理 证书管理器",
        L"certmgr.msc",
        nullptr,
        nullptr,
        "shield",
        true,
        false,
        false,
    },
    {
        "cleanmgr",
        "search.cmd.cleanmgr",
        "Disk Cleanup",
        "磁盘清理",
        "cleanmgr.exe",
        "cleanmgr disk cleanup qingli cpql 磁盘清理 垃圾清理",
        L"cleanmgr.exe",
        nullptr,
        nullptr,
        "harddrive",
        true,
        false,
        false,
    },
    {
        "calc",
        "search.cmd.calc",
        "Calculator",
        "计算器",
        "calc.exe",
        "calc calculator jisuanqi jsq 计算器",
        L"calc.exe",
        nullptr,
        nullptr,
        "wrench",
        false,
        false,
        false,
    },
    {
        "notepad",
        "search.cmd.notepad",
        "Notepad",
        "记事本",
        "notepad.exe",
        "notepad editor jishiben jsb 记事本",
        L"notepad.exe",
        nullptr,
        nullptr,
        "filetext",
        true,
        false,
        false,
    },
    {
        "charmap",
        "search.cmd.charmap",
        "Character Map",
        "字符映射表",
        "charmap.exe",
        "charmap character map unicode zifu zfysb 字符映射表",
        L"charmap.exe",
        nullptr,
        nullptr,
        "filetext",
        false,
        false,
        false,
    },
    {
        "hosts",
        "search.cmd.hosts",
        "Edit Windows Hosts File",
        "编辑 Hosts 文件",
        "notepad.exe %SystemRoot%\\System32\\drivers\\etc\\hosts",
        "hosts etc dns yuming 域名映射 hosts文件",
        L"notepad.exe",
        nullptr,
        nullptr,
        "filetext",
        true,
        true,
        false,
    },
    {
        "startup",
        "search.cmd.startup",
        "Startup Apps Settings",
        "开机启动应用设置",
        "ms-settings:startupapps",
        "startup startupapps autostart boot kaiji kaijiziqi ziqi qidong qidongxiang kjx kjzq 开机启动 开机自启 启动应用 启动项 自启动",
        L"ms-settings:startupapps",
        nullptr,
        nullptr,
        "settings",
        false,
        false,
        true,
    },
    {
        "windowsupdate",
        "search.cmd.windowsupdate",
        "Windows Update",
        "Windows 更新设置",
        "ms-settings:windowsupdate",
        "windowsupdate update wu check update gengxin xitonggengxin xtgx xtgxsz 系统更新 Windows更新 检查更新 补丁",
        L"ms-settings:windowsupdate",
        nullptr,
        nullptr,
        "settings",
        false,
        false,
        true,
    },
    {
        "display",
        "search.cmd.display",
        "Display & DPI Settings",
        "显示与缩放设置",
        "ms-settings:display",
        "display monitor screen resolution dpi scale brightness hdr refresh xianshi liangdu fenbianlv suofang shuaxinlv xssz 显示设置 屏幕 亮度 分辨率 缩放 刷新率 多显示器",
        L"ms-settings:display",
        nullptr,
        nullptr,
        "monitor",
        false,
        false,
        true,
    },
    {
        "sound",
        "search.cmd.sound",
        "Classic Sound Control Panel",
        "经典声音设备控制面板",
        "mmsys.cpl",
        "sound audio mmsys speaker mic shengyin yinpin sysz 声音控制面板 音频设备 播放设备 录制设备",
        L"mmsys.cpl",
        nullptr,
        nullptr,
        "sliders",
        false,
        false,
        false,
    },

    // ── 二、Windows 10/11 现代系统设置全目录 (ms-settings: · 85 项新增，含上方 3 项共 88 项) ──

    // [设置主页]
    {
        "settings_home",
        "",
        "Windows Settings Home",
        "Windows 系统设置主页",
        "ms-settings:",
        "settings system settings windows settings home preferences shezhi xitongshezhi xtsz 设置 系统设置 Windows设置 偏好设置",
        L"ms-settings:",
        nullptr,
        nullptr,
        "settings",
        false,
        false,
        true,
    },

    // [系统 System]
    {
        "nightlight",
        "",
        "Night Light Settings",
        "夜间模式与护眼色温",
        "ms-settings:nightlight",
        "nightlight night light blue light warm eye care yejian yejianmoshi huyan languang sewen yjms 夜间模式 护眼模式 蓝光 色温",
        L"ms-settings:nightlight",
        nullptr,
        nullptr,
        "eye",
        false,
        false,
        true,
    },
    {
        "graphics",
        "",
        "Graphics & GPU Performance Settings",
        "图形与显卡性能设置",
        "ms-settings:display-advancedgraphics",
        "graphics gpu hardware acceleration dgpu igpu performance tuxing xianka duxian hexian txsz xksz 图形设置 显卡设置 独显 高性能显卡 硬件加速",
        L"ms-settings:display-advancedgraphics",
        nullptr,
        nullptr,
        "cpu",
        false,
        false,
        true,
    },
    {
        "sound_settings",
        "",
        "Sound & Audio Settings",
        "声音与音频设备设置",
        "ms-settings:sound",
        "sound audio volume speaker headphone microphone output input shengyin yinliang yangshengqi erji maikefeng yinpin ylsz sysz 声音 声音设置 音量 扬声器 耳机 麦克风 音频输出 音频输入",
        L"ms-settings:sound",
        nullptr,
        nullptr,
        "volume",
        false,
        false,
        true,
    },
    {
        "volume_mixer",
        "",
        "Volume Mixer & App Volume",
        "音量合成器与应用音量",
        "ms-settings:apps-volume",
        "volume mixer app volume audio mixer per app sound yinlianghechengqi hechengqi hunyinqi ylhcq 音量合成器 单独音量 应用音量 混音器",
        L"ms-settings:apps-volume",
        nullptr,
        nullptr,
        "volume",
        false,
        false,
        true,
    },
    {
        "notifications",
        "",
        "Notifications & Actions Settings",
        "通知与操作设置",
        "ms-settings:notifications",
        "notifications alerts banners actions toast tongzhi tixing xiaoxi tz 通知 通知设置 消息提醒 横幅 弹窗通知",
        L"ms-settings:notifications",
        nullptr,
        nullptr,
        "bell",
        false,
        false,
        true,
    },
    {
        "focus_assist",
        "",
        "Focus Assist & Do Not Disturb",
        "专注助手与免打扰",
        "ms-settings:quiethours",
        "focus assist quiet hours dnd do not disturb zhuanzhu zhuanzhuzhushou miandarao wurao zzzs mdr 专注助手 免打扰 勿扰模式 专注时段",
        L"ms-settings:quiethours",
        nullptr,
        nullptr,
        "bell",
        false,
        false,
        true,
    },
    {
        "power_sleep",
        "",
        "Power & Sleep Settings",
        "电源与睡眠设置",
        "ms-settings:powersleep",
        "power sleep hibernate screen timeout standby lid dianyuan shuimian xiumian xiping daiji dysm 电源 电源与睡眠 睡眠 休眠 息屏 锁屏时间 待机",
        L"ms-settings:powersleep",
        nullptr,
        nullptr,
        "battery",
        false,
        false,
        true,
    },
    {
        "battery",
        "",
        "Battery & Power Saver",
        "电池与节电模式",
        "ms-settings:batterysaver",
        "battery saver power usage energy charging dianchi dianliang shengdian jiedian xuhang dc jdms 电池 电量 节电模式 省电模式 电池使用情况 续航",
        L"ms-settings:batterysaver",
        nullptr,
        nullptr,
        "battery",
        false,
        false,
        true,
    },
    {
        "storage",
        "",
        "Storage & Storage Sense",
        "存储空间与存储感知",
        "ms-settings:storagesense",
        "storage sense disk space cleanup temp files cunchu cunchukongjian cunchuganzhi cipankongjian cckj ccgz 存储 存储空间 存储感知 磁盘空间 临时文件 清理空间",
        L"ms-settings:storagesense",
        nullptr,
        nullptr,
        "harddrive",
        false,
        false,
        true,
    },
    {
        "multitasking",
        "",
        "Multitasking & Snap Windows",
        "多任务与贴靠窗口",
        "ms-settings:multitasking",
        "multitasking snap windows virtual desktop alt tab duorenwu fenping tiekao xunizhuomian drw tkck 多任务 贴靠窗口 分屏 虚拟桌面 窗口贴靠",
        L"ms-settings:multitasking",
        nullptr,
        nullptr,
        "layout",
        false,
        false,
        true,
    },
    {
        "project_pc",
        "",
        "Projecting to This PC",
        "投影到此电脑",
        "ms-settings:project",
        "project projecting miracast wireless display cast screen touying touping wuxiantouping tydcdn 投影 投影到此电脑 无线投屏 投屏",
        L"ms-settings:project",
        nullptr,
        nullptr,
        "monitor",
        false,
        false,
        true,
    },
    {
        "shared_experiences",
        "",
        "Shared Experiences & Nearby Sharing",
        "共享体验与就近共享",
        "ms-settings:crossdevice",
        "shared experiences nearby sharing cross device gongxiang gongxiangtiyan jiujingongxiang gxty jjgx 共享体验 就近共享 附近共享 跨设备共享",
        L"ms-settings:crossdevice",
        nullptr,
        nullptr,
        "network",
        false,
        false,
        true,
    },
    {
        "clipboard_settings",
        "",
        "Windows Clipboard Settings",
        "系统剪贴板设置",
        "ms-settings:clipboard",
        "clipboard history sync clear clipboard jiantieban jiantiebanlishi jtb jtbsz 剪贴板 剪贴板设置 系统剪贴板 云剪贴板",
        L"ms-settings:clipboard",
        nullptr,
        nullptr,
        "filetext",
        false,
        false,
        true,
    },
    {
        "remote_desktop_settings",
        "",
        "Remote Desktop Settings",
        "远程桌面设置",
        "ms-settings:remotedesktop",
        "remote desktop settings enable rdp yuanchengzhuomian yuanchengshezhi yczmsz 远程桌面设置 开启远程桌面 远程连接设置",
        L"ms-settings:remotedesktop",
        nullptr,
        nullptr,
        "monitor",
        false,
        false,
        true,
    },
    {
        "about_pc",
        "",
        "About This PC & Device Specs",
        "关于本机与系统规格",
        "ms-settings:about",
        "about pc device specs computer name rename pc system info guanyu benji diannaopeizhi guanyubenji gybj 关于本机 系统规格 电脑配置 重命名电脑 硬件规格",
        L"ms-settings:about",
        nullptr,
        nullptr,
        "cpu",
        false,
        false,
        true,
    },
    {
        "recovery",
        "",
        "Recovery & Reset This PC",
        "恢复与重置此电脑",
        "ms-settings:recovery",
        "recovery reset pc advanced startup go back rollback huifu chongzhi gaojiqidong hf czcdn 恢复 重置此电脑 重装系统 高级启动 回退版本",
        L"ms-settings:recovery",
        nullptr,
        nullptr,
        "wrench",
        false,
        false,
        true,
    },
    {
        "activation",
        "",
        "Windows Activation Settings",
        "Windows 激活与许可证",
        "ms-settings:activation",
        "activation license product key windows activation jihuo xukezheng miyao jh 激活 Windows激活 许可证 产品密钥",
        L"ms-settings:activation",
        nullptr,
        nullptr,
        "lock",
        false,
        false,
        true,
    },
    {
        "troubleshoot",
        "",
        "System Troubleshoot",
        "疑难解答与故障排查",
        "ms-settings:troubleshoot",
        "troubleshoot diagnostics repair fix problem yinan yinanjieda guzhang paicha ynjd 疑难解答 故障排查 系统修复",
        L"ms-settings:troubleshoot",
        nullptr,
        nullptr,
        "wrench",
        false,
        false,
        true,
    },

    // [蓝牙和其他设备 Bluetooth & Devices]
    {
        "bluetooth",
        "",
        "Bluetooth & Devices",
        "蓝牙与其他设备",
        "ms-settings:bluetooth",
        "bluetooth devices pair headset wireless peripheral lanya lanyashebei waishe peidui ly lysb 蓝牙 蓝牙设置 蓝牙设备 蓝牙耳机 配对 外设",
        L"ms-settings:bluetooth",
        nullptr,
        nullptr,
        "bluetooth",
        false,
        false,
        true,
    },
    {
        "connected_devices",
        "",
        "Connected Devices",
        "已连接的设备",
        "ms-settings:connecteddevices",
        "connected devices hardware peripherals yilianjie shebei yljdsb 已连接的设备 外接设备 设备列表",
        L"ms-settings:connecteddevices",
        nullptr,
        nullptr,
        "cpu",
        false,
        false,
        true,
    },
    {
        "printers",
        "",
        "Printers & Scanners",
        "打印机和扫描仪",
        "ms-settings:printers",
        "printers scanners print queue fax dayin dayinji saomiaoyi dyj smy 打印 打印机 扫描仪 打印机和扫描仪 打印队列",
        L"ms-settings:printers",
        nullptr,
        nullptr,
        "printer",
        false,
        false,
        true,
    },
    {
        "mouse",
        "",
        "Mouse Settings",
        "鼠标设置",
        "ms-settings:mousetouchpad",
        "mouse pointer cursor speed scroll wheel sensitivity shubiao zhizhen gunlun lingmindu sb sbsz 鼠标 鼠标设置 指针速度 滚轮 鼠标灵敏度 左右键",
        L"ms-settings:mousetouchpad",
        nullptr,
        nullptr,
        "mouse",
        false,
        false,
        true,
    },
    {
        "touchpad",
        "",
        "Touchpad Settings",
        "触摸板设置",
        "ms-settings:devices-touchpad",
        "touchpad trackpad gesture tap scroll chumoban chukongban shoushi cmb ckb 触摸板 触控板 触摸板设置 禁用触摸板 手势",
        L"ms-settings:devices-touchpad",
        nullptr,
        nullptr,
        "mouse",
        false,
        false,
        true,
    },
    {
        "typing",
        "",
        "Typing & Keyboard Settings",
        "键入与键盘输入设置",
        "ms-settings:typing",
        "typing keyboard autocorrect spell check text suggestions touch keyboard jianru jianpan pinxie dazi jr jpsz 键入 键盘设置 拼写检查 文本建议 触摸键盘",
        L"ms-settings:typing",
        nullptr,
        nullptr,
        "keyboard",
        false,
        false,
        true,
    },
    {
        "autoplay",
        "",
        "AutoPlay Settings",
        "自动播放设置",
        "ms-settings:autoplay",
        "autoplay removable drive usb disk media zidongbofang zdbf upan 自动播放 可移动驱动器 U盘插入",
        L"ms-settings:autoplay",
        nullptr,
        nullptr,
        "harddrive",
        false,
        false,
        true,
    },
    {
        "usb_settings",
        "",
        "USB Settings",
        "USB 设备设置",
        "ms-settings:usb",
        "usb port notification battery saver usb4 usbsz USB USB设置 U盘通知 接口设置",
        L"ms-settings:usb",
        nullptr,
        nullptr,
        "cpu",
        false,
        false,
        true,
    },
    {
        "phone_link",
        "",
        "Phone Link & Mobile Devices",
        "手机连接与移动设备",
        "ms-settings:mobile-devices",
        "phone link mobile devices android iphone link to windows shouji shoujilianjie yidongshebei sjlj 手机连接 移动设备 手机互联 跨屏协作",
        L"ms-settings:mobile-devices",
        nullptr,
        nullptr,
        "smartphone",
        false,
        false,
        true,
    },
    {
        "cameras",
        "",
        "Cameras Settings",
        "摄像头管理设置",
        "ms-settings:camera",
        "camera webcam video device shexiangtou xiangji sxt 摄像头 相机设置 视频设备",
        L"ms-settings:camera",
        nullptr,
        nullptr,
        "camera",
        false,
        false,
        true,
    },
    {
        "pen_ink",
        "",
        "Pen & Windows Ink",
        "触控笔和 Windows Ink",
        "ms-settings:pen",
        "pen stylus windows ink handwriting tablet chukongbi shouxiebi shuweiban ckb sxb 触控笔 手写笔 数位板",
        L"ms-settings:pen",
        nullptr,
        nullptr,
        "sliders",
        false,
        false,
        true,
    },

    // [网络和 Internet Network & Internet]
    {
        "network_status",
        "",
        "Network & Internet Status",
        "网络和 Internet 状态",
        "ms-settings:network-status",
        "network internet status connection online offline wangluo wangluozhuangtai lianwang duanwang wl wlzt 网络 网络设置 网络状态 互联网 联网",
        L"ms-settings:network-status",
        nullptr,
        nullptr,
        "network",
        false,
        false,
        true,
    },
    {
        "wifi",
        "",
        "Wi-Fi & Wireless Settings",
        "Wi-Fi 与无线网络",
        "ms-settings:network-wifi",
        "wifi wi-fi wlan wireless network ssid password wuxian wuxianwangluo wxwl 无线网 无线网络 Wi-Fi WiFi 无线设置",
        L"ms-settings:network-wifi",
        nullptr,
        nullptr,
        "wifi",
        false,
        false,
        true,
    },
    {
        "ethernet",
        "",
        "Ethernet & Wired Network",
        "以太网与有线网络",
        "ms-settings:network-ethernet",
        "ethernet lan wired ip dns ipv4 ipv6 yitaiwang youxian wangxian ytw yxwl 以太网 有线网络 网线 IP地址 DNS设置",
        L"ms-settings:network-ethernet",
        nullptr,
        nullptr,
        "network",
        false,
        false,
        true,
    },
    {
        "vpn",
        "",
        "VPN Settings",
        "VPN 虚拟专用网络",
        "ms-settings:network-vpn",
        "vpn virtual private network tunnel xunizhuanyongwang vpnsz VPN VPN设置 虚拟专用网",
        L"ms-settings:network-vpn",
        nullptr,
        nullptr,
        "shield",
        false,
        false,
        true,
    },
    {
        "mobile_hotspot",
        "",
        "Mobile Hotspot Settings",
        "移动热点设置",
        "ms-settings:network-mobilehotspot",
        "mobile hotspot tethering share wifi redian yidongredian gerenredian ydrd rd 移动热点 热点 个人热点 共享网络",
        L"ms-settings:network-mobilehotspot",
        nullptr,
        nullptr,
        "wifi",
        false,
        false,
        true,
    },
    {
        "proxy",
        "",
        "Proxy Server Settings",
        "代理服务器设置",
        "ms-settings:network-proxy",
        "proxy http socks pac auto proxy manual proxy daili dailifuwuqi dlsz dl 代理 代理设置 代理服务器 自动代理 手动代理",
        L"ms-settings:network-proxy",
        nullptr,
        nullptr,
        "globe",
        false,
        false,
        true,
    },
    {
        "airplane_mode",
        "",
        "Airplane Mode",
        "飞行模式设置",
        "ms-settings:network-airplanemode",
        "airplane mode flight mode offline radio feixing feixingmoshi fxms 飞行模式 离线模式",
        L"ms-settings:network-airplanemode",
        nullptr,
        nullptr,
        "wifi",
        false,
        false,
        true,
    },
    {
        "data_usage",
        "",
        "Network Data Usage",
        "网络数据使用量",
        "ms-settings:datausage",
        "data usage bandwidth traffic statistics liuliang shujushiyongliang ll lltj 流量 数据使用量 流量统计 网络流量",
        L"ms-settings:datausage",
        nullptr,
        nullptr,
        "activity",
        false,
        false,
        true,
    },
    {
        "dialup",
        "",
        "Dial-up & Broadband Connections",
        "拨号与宽带连接",
        "ms-settings:network-dialup",
        "dialup dial-up pppoe broadband bohao kuandai bh kd 拨号 宽带连接 PPPoE",
        L"ms-settings:network-dialup",
        nullptr,
        nullptr,
        "network",
        false,
        false,
        true,
    },

    // [个性化 Personalization]
    {
        "personalization",
        "",
        "Personalization Settings",
        "个性化设置",
        "ms-settings:personalization",
        "personalization appearance customize desktop gexinghua waiguan meihua gxh 个性化 个性化设置 桌面外观",
        L"ms-settings:personalization",
        nullptr,
        nullptr,
        "palette",
        false,
        false,
        true,
    },
    {
        "background",
        "",
        "Background & Wallpaper Settings",
        "背景与桌面壁纸",
        "ms-settings:personalization-background",
        "background wallpaper desktop picture slideshow spotlight bizhi beijing zhuomianbizhi bz bj 壁纸 桌面壁纸 背景 桌面背景 幻灯片",
        L"ms-settings:personalization-background",
        nullptr,
        nullptr,
        "palette",
        false,
        false,
        true,
    },
    {
        "colors",
        "",
        "Colors, Dark & Light Mode",
        "颜色与深色/浅色模式",
        "ms-settings:colors",
        "colors dark mode light mode accent color transparency theme yanse shense qianse anhei zhutise ys ssms 颜色 深色模式 浅色模式 暗黑模式 主题色 透明效果",
        L"ms-settings:colors",
        nullptr,
        nullptr,
        "palette",
        false,
        false,
        true,
    },
    {
        "themes",
        "",
        "Themes, Cursors & Desktop Icons",
        "主题与桌面图标设置",
        "ms-settings:themes",
        "themes desktop icons cursor sounds zhuti zhuomiantubiao zt 主题 系统主题 桌面图标 鼠标光标",
        L"ms-settings:themes",
        nullptr,
        nullptr,
        "sparkles",
        false,
        false,
        true,
    },
    {
        "lockscreen",
        "",
        "Lock Screen & Screen Saver",
        "锁屏界面与屏幕保护",
        "ms-settings:lockscreen",
        "lock screen lockscreen screensaver spotlight suoping pingbao suopingjiemian sp pb 锁屏 锁屏界面 锁屏壁纸 屏保 屏幕保护",
        L"ms-settings:lockscreen",
        nullptr,
        nullptr,
        "lock",
        false,
        false,
        true,
    },
    {
        "fonts",
        "",
        "Fonts Management Settings",
        "字体管理设置",
        "ms-settings:fonts",
        "fonts typeface install font ziti zitiguanli zt ztsz 字体 字体设置 安装字体 字体库",
        L"ms-settings:fonts",
        nullptr,
        nullptr,
        "filetext",
        false,
        false,
        true,
    },
    {
        "start_menu",
        "",
        "Start Menu Settings",
        "开始菜单设置",
        "ms-settings:personalization-start",
        "start menu layout pinned apps recommendations kaishi kaishicaidan kscd 开始菜单 开始屏幕",
        L"ms-settings:personalization-start",
        nullptr,
        nullptr,
        "layout",
        false,
        false,
        true,
    },
    {
        "taskbar",
        "",
        "Taskbar Settings",
        "任务栏设置",
        "ms-settings:taskbar",
        "taskbar tray icons auto hide alignment center widgets renwulan tuopan zidongyincang rwl rwlsz 任务栏 任务栏设置 托盘图标 自动隐藏任务栏 任务栏居中",
        L"ms-settings:taskbar",
        nullptr,
        nullptr,
        "layout",
        false,
        false,
        true,
    },
    {
        "dynamic_lighting",
        "",
        "Dynamic Lighting (RGB)",
        "动态光效 (RGB 外设灯效)",
        "ms-settings:personalization-lighting",
        "dynamic lighting rgb led aura dongtaiguangxiao dengxiao guangxiao dgx 动态光效 外设灯效 RGB",
        L"ms-settings:personalization-lighting",
        nullptr,
        nullptr,
        "sparkles",
        false,
        false,
        true,
    },

    // [应用 Apps]
    {
        "installed_apps",
        "",
        "Installed Apps & Uninstall",
        "已安装的应用与卸载",
        "ms-settings:appsfeatures",
        "installed apps features uninstall remove software programs yingyong yianzhuang xiezai xiezaichengxu ruanjian yazy xz 卸载 卸载软件 卸载程序 已安装的应用 应用和功能 应用管理",
        L"ms-settings:appsfeatures",
        nullptr,
        nullptr,
        "sliders",
        false,
        false,
        true,
    },
    {
        "default_apps",
        "",
        "Default Apps & File Associations",
        "默认应用与打开方式",
        "ms-settings:defaultapps",
        "default apps file associations browser open with extension moren morenyingyong dakaifangshi mryy 默认应用 默认浏览器 打开方式 文件关联",
        L"ms-settings:defaultapps",
        nullptr,
        nullptr,
        "sliders",
        false,
        false,
        true,
    },
    {
        "optional_features",
        "",
        "Optional Features",
        "可选功能与系统组件",
        "ms-settings:optionalfeatures",
        "optional features openssh wmic capabilities kexuan kexuangongneng kxgn 可选功能 系统组件 OpenSSH",
        L"ms-settings:optionalfeatures",
        nullptr,
        nullptr,
        "wrench",
        false,
        false,
        true,
    },
    {
        "offline_maps",
        "",
        "Offline Maps Settings",
        "离线地图设置",
        "ms-settings:maps",
        "offline maps download maps lixianditu ditu lxdt 离线地图 地图",
        L"ms-settings:maps",
        nullptr,
        nullptr,
        "globe",
        false,
        false,
        true,
    },
    {
        "video_playback",
        "",
        "Video Playback & HDR Settings",
        "视频播放与 HDR 设置",
        "ms-settings:videoplayback",
        "video playback hdr streaming battery video shipin shipinbofang spbf 视频播放 视频设置 HDR",
        L"ms-settings:videoplayback",
        nullptr,
        nullptr,
        "monitor",
        false,
        false,
        true,
    },

    // [账户 Accounts]
    {
        "your_info",
        "",
        "Your Account Info",
        "账户与用户信息",
        "ms-settings:yourinfo",
        "your info account profile avatar microsoft account zhanghu yonghuxinxi touxiang zh yhxx 账户 用户信息 头像 微软账户",
        L"ms-settings:yourinfo",
        nullptr,
        nullptr,
        "user",
        false,
        false,
        true,
    },
    {
        "signin_options",
        "",
        "Sign-in Options (PIN / Password / Hello)",
        "登录选项 (密码 / PIN / Windows Hello)",
        "ms-settings:signinoptions",
        "signin sign-in password pin windows hello fingerprint face lock denglu dengluxuanxiang mima zhiwen renlian dlxx 登录选项 修改密码 PIN码 指纹 人脸识别 锁屏密码",
        L"ms-settings:signinoptions",
        nullptr,
        nullptr,
        "lock",
        false,
        false,
        true,
    },
    {
        "email_accounts",
        "",
        "Email & Accounts",
        "电子邮件和账户",
        "ms-settings:emailandaccounts",
        "email accounts microsoft mail dianziyoujian youxiang zhanghu dzyx yx 电子邮件和账户 邮箱账户",
        L"ms-settings:emailandaccounts",
        nullptr,
        nullptr,
        "user",
        false,
        false,
        true,
    },
    {
        "work_school",
        "",
        "Access Work or School Account",
        "连接工作或学校账户",
        "ms-settings:workplace",
        "workplace work school azure ad domain organization gongzuo xuexiao zuzhi gzxx 工作或学校账户 企业账户 域账户",
        L"ms-settings:workplace",
        nullptr,
        nullptr,
        "user",
        false,
        false,
        true,
    },
    {
        "family_users",
        "",
        "Family & Other Users",
        "家庭和其他用户",
        "ms-settings:otherusers",
        "family other users add user local account admin jiating qitayonghu xinjianyonghu qtyh 家庭和其他用户 新建用户 本地账户 切换管理员",
        L"ms-settings:otherusers",
        nullptr,
        nullptr,
        "user",
        false,
        false,
        true,
    },
    {
        "windows_backup",
        "",
        "Windows Backup & Sync",
        "Windows 备份与同步",
        "ms-settings:backup",
        "windows backup sync onedrive restore settings beifen tongbu bf tb Windows备份 备份与同步 云同步",
        L"ms-settings:backup",
        nullptr,
        nullptr,
        "harddrive",
        false,
        false,
        true,
    },

    // [时间和语言 Time & Language]
    {
        "date_time",
        "",
        "Date & Time Settings",
        "日期和时间设置",
        "ms-settings:dateandtime",
        "date time timezone clock ntp sync riqi shijian shiqu shizhong rqsj sj 日期和时间 日期 时间 时区 同步时间 时钟",
        L"ms-settings:dateandtime",
        nullptr,
        nullptr,
        "clock",
        false,
        false,
        true,
    },
    {
        "region_language",
        "",
        "Language & Region Settings",
        "语言和区域 / 输入法设置",
        "ms-settings:regionlanguage",
        "language region input method ime keyboard layout locale yuyan quyu shurufa yyqy srf 语言 语言和区域 输入法 键盘布局 显示语言",
        L"ms-settings:regionlanguage",
        nullptr,
        nullptr,
        "globe",
        false,
        false,
        true,
    },
    {
        "region_format",
        "",
        "Region Formatting & Calendar",
        "区域格式与日历",
        "ms-settings:regionformatting",
        "region formatting calendar currency date format country quyugeshi guojia rili qygs 区域格式 国家或地区 日期格式",
        L"ms-settings:regionformatting",
        nullptr,
        nullptr,
        "globe",
        false,
        false,
        true,
    },
    {
        "speech",
        "",
        "Speech Recognition & Voice",
        "语音识别与朗读设置",
        "ms-settings:speech",
        "speech voice tts dictation recognition yuyin yuyinshibie langdu yy 语音 语音设置 语音识别 朗读",
        L"ms-settings:speech",
        nullptr,
        nullptr,
        "volume",
        false,
        false,
        true,
    },

    // [游戏 Gaming]
    {
        "gamebar",
        "",
        "Xbox Game Bar Settings",
        "Xbox Game Bar 游戏栏",
        "ms-settings:gaming-gamebar",
        "gamebar xbox game bar overlay controller youxilan yxl xbox 游戏栏 Xbox游戏栏",
        L"ms-settings:gaming-gamebar",
        nullptr,
        nullptr,
        "gamepad",
        false,
        false,
        true,
    },
    {
        "gamemode",
        "",
        "Game Mode Settings",
        "游戏模式设置",
        "ms-settings:gaming-gamemode",
        "game mode gaming optimize fps performance youxi youximoshi yxms 游戏模式 游戏优化",
        L"ms-settings:gaming-gamemode",
        nullptr,
        nullptr,
        "gamepad",
        false,
        false,
        true,
    },
    {
        "game_captures",
        "",
        "Gaming Captures & Recording",
        "游戏录制与捕获设置",
        "ms-settings:gaming-gamedvr",
        "game captures gamedvr dvr clip recording youxiluzhi buhuo yxlz 游戏录制 游戏捕获 录像",
        L"ms-settings:gaming-gamedvr",
        nullptr,
        nullptr,
        "gamepad",
        false,
        false,
        true,
    },

    // [辅助功能 Accessibility]
    {
        "text_size",
        "",
        "Text Size & Visual Effects",
        "文本大小与视觉效果",
        "ms-settings:easeofaccess-display",
        "accessibility ease of access text size font size visual effects animations fuzhugongneng wenbendaxiao shijuexiaoguo fzgn wbdx 辅助功能 文本大小 字体大小 视觉效果 动画效果",
        L"ms-settings:easeofaccess-display",
        nullptr,
        nullptr,
        "eye",
        false,
        false,
        true,
    },
    {
        "magnifier",
        "",
        "Magnifier Settings",
        "放大镜设置",
        "ms-settings:easeofaccess-magnifier",
        "magnifier zoom screen accessibility fangdajing fdj 放大镜 屏幕放大",
        L"ms-settings:easeofaccess-magnifier",
        nullptr,
        nullptr,
        "eye",
        false,
        false,
        true,
    },
    {
        "color_filters",
        "",
        "Color Filters & Grayscale",
        "颜色滤镜与灰度模式",
        "ms-settings:easeofaccess-colorfilter",
        "color filters grayscale inverted colorblind yanselvjing huidu semang yslj 颜色滤镜 灰度模式 色盲模式 黑白模式",
        L"ms-settings:easeofaccess-colorfilter",
        nullptr,
        nullptr,
        "palette",
        false,
        false,
        true,
    },
    {
        "high_contrast",
        "",
        "Contrast Themes (High Contrast)",
        "高对比度主题",
        "ms-settings:easeofaccess-highcontrast",
        "high contrast themes accessibility gaoduibidu duibidu gdbd 高对比度 对比度主题",
        L"ms-settings:easeofaccess-highcontrast",
        nullptr,
        nullptr,
        "eye",
        false,
        false,
        true,
    },
    {
        "captions",
        "",
        "Closed Captions Settings",
        "辅助字幕设置",
        "ms-settings:easeofaccess-closedcaptioning",
        "captions subtitles live captions closed captioning zimu fuzhuzimu shishizimu zm fzzm 字幕 辅助字幕 实时字幕",
        L"ms-settings:easeofaccess-closedcaptioning",
        nullptr,
        nullptr,
        "filetext",
        false,
        false,
        true,
    },
    {
        "narrator",
        "",
        "Narrator Screen Reader",
        "讲述人与屏幕朗读",
        "ms-settings:easeofaccess-narrator",
        "narrator screen reader accessibility jiangshuren duping jsr 讲述人 屏幕朗读 读屏",
        L"ms-settings:easeofaccess-narrator",
        nullptr,
        nullptr,
        "volume",
        false,
        false,
        true,
    },

    // [隐私和安全性 Privacy & Security]
    {
        "windows_security",
        "",
        "Windows Security Center",
        "Windows 安全中心",
        "ms-settings:windowsdefender",
        "windows security defender antivirus protection center anquan anquanzhongxin shadu aqzx 安全中心 Windows安全中心 杀毒 防护 隐私和安全性",
        L"ms-settings:windowsdefender",
        nullptr,
        nullptr,
        "shield",
        false,
        false,
        true,
    },
    {
        "virus_protection",
        "",
        "Virus & Threat Protection",
        "病毒和威胁防护",
        "windowsdefender://threat",
        "virus threat protection defender scan quarantine exclusions bingdu weixie shadu geliqu bdwx 病毒和威胁防护 杀毒扫描 隔离区 排除项 实时保护",
        L"windowsdefender://threat",
        nullptr,
        L"ms-settings:windowsdefender",
        "shield",
        false,
        false,
        true,
    },
    {
        "firewall_settings",
        "",
        "Firewall & Network Protection",
        "防火墙和网络保护",
        "windowsdefender://network",
        "firewall network protection defender domain private public fanghuoqiang wangluobaohu fhqsz 防火墙和网络保护 网络保护 防火墙设置",
        L"windowsdefender://network",
        nullptr,
        L"ms-settings:windowsdefender",
        "shield",
        false,
        false,
        true,
    },
    {
        "privacy_general",
        "",
        "General Privacy Settings",
        "常规隐私与权限设置",
        "ms-settings:privacy-general",
        "privacy permissions advertising id tracking security yinsi quanxian yssz ys 隐私 隐私设置 权限管理 常规隐私",
        L"ms-settings:privacy-general",
        nullptr,
        nullptr,
        "lock",
        false,
        false,
        true,
    },
    {
        "privacy_camera",
        "",
        "Camera Privacy Permissions",
        "相机与摄像头隐私权限",
        "ms-settings:privacy-webcam",
        "camera webcam privacy permission access xiangjiquanxian shexiangtouquanxian xjqx 相机权限 摄像头权限 相机隐私",
        L"ms-settings:privacy-webcam",
        nullptr,
        nullptr,
        "camera",
        false,
        false,
        true,
    },
    {
        "privacy_microphone",
        "",
        "Microphone Privacy Permissions",
        "麦克风隐私权限",
        "ms-settings:privacy-microphone",
        "microphone mic audio recording privacy permission maikefengquanxian luyinquanxian mkfqx 麦克风权限 录音权限 话筒权限",
        L"ms-settings:privacy-microphone",
        nullptr,
        nullptr,
        "volume",
        false,
        false,
        true,
    },
    {
        "privacy_location",
        "",
        "Location Privacy Permissions",
        "位置与定位隐私权限",
        "ms-settings:privacy-location",
        "location gps privacy permission weizhi dingwei weizhiquanxian wzqx dw 位置权限 定位权限 地理位置",
        L"ms-settings:privacy-location",
        nullptr,
        nullptr,
        "globe",
        false,
        false,
        true,
    },
    {
        "find_my_device",
        "",
        "Find My Device",
        "查找我的设备",
        "ms-settings:findmydevice",
        "find my device track lost laptop chazhaoshebei czwdsb 查找我的设备 防盗追踪",
        L"ms-settings:findmydevice",
        nullptr,
        nullptr,
        "shield",
        false,
        false,
        true,
    },
    {
        "developers",
        "",
        "For Developers Settings",
        "开发者选项与开发者模式",
        "ms-settings:developers",
        "developers developer mode symlink sideload terminal sudo kaifazhe kaifazhemoshi kfz kfzxx 开发者 开发者选项 开发者模式 符号链接 侧载",
        L"ms-settings:developers",
        nullptr,
        nullptr,
        "terminal",
        false,
        false,
        true,
    },
    {
        "device_encryption",
        "",
        "Device Encryption & BitLocker",
        "设备加密与 BitLocker",
        "ms-settings:deviceencryption",
        "device encryption bitlocker drive encrypt security shebeijiami jiami bitlocker sbjm 设备加密 磁盘加密 BitLocker",
        L"ms-settings:deviceencryption",
        nullptr,
        nullptr,
        "lock",
        false,
        false,
        true,
    },

    // [Windows 更新 Windows Update]
    {
        "update_history",
        "",
        "Windows Update History",
        "Windows 更新历史记录",
        "ms-settings:windowsupdate-history",
        "update history kb patches uninstall updates gengxinlishi buding gxls 更新历史记录 补丁记录 卸载更新",
        L"ms-settings:windowsupdate-history",
        nullptr,
        nullptr,
        "clock",
        false,
        false,
        true,
    },
    {
        "update_options",
        "",
        "Windows Update Advanced Options",
        "Windows 更新高级选项",
        "ms-settings:windowsupdate-options",
        "update options pause updates active hours advanced update gengxingaoji zantinggengxin gxgj 更新高级选项 暂停更新 活跃时间",
        L"ms-settings:windowsupdate-options",
        nullptr,
        nullptr,
        "sliders",
        false,
        false,
        true,
    },
    {
        "delivery_optimization",
        "",
        "Delivery Optimization Settings",
        "Windows 传递优化设置",
        "ms-settings:delivery-optimization",
        "delivery optimization p2p bandwidth update download chuandiyouhua cdyh 传递优化 下载带宽限制",
        L"ms-settings:delivery-optimization",
        nullptr,
        nullptr,
        "network",
        false,
        false,
        true,
    },
});

std::string toLowerAscii(std::string_view s) {
    std::string out(s);
    for (char& ch : out) {
        if (ch >= 'A' && ch <= 'Z') {
            ch = static_cast<char>(ch + ('a' - 'A'));
        }
    }
    return out;
}

std::string_view trimView(std::string_view sv) noexcept {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) sv.remove_suffix(1);
    return sv;
}

std::vector<std::string> splitLowerTokens(std::string_view text) {
    std::vector<std::string> tokens;
    size_t i = 0;
    while (i < text.size()) {
        while (i < text.size() && std::isspace(static_cast<unsigned char>(text[i]))) ++i;
        if (i >= text.size()) break;
        const size_t start = i;
        while (i < text.size() && !std::isspace(static_cast<unsigned char>(text[i]))) ++i;
        tokens.push_back(toLowerAscii(text.substr(start, i - start)));
    }
    return tokens;
}

bool launchShellExecute(const wchar_t* verb, const wchar_t* file, const wchar_t* params) noexcept {
    if (!file || file[0] == L'\0') return false;
    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.fMask = SEE_MASK_FLAG_NO_UI;
    sei.lpVerb = verb;
    sei.lpFile = file;
    sei.lpParameters = params;
    sei.nShow = SW_SHOWNORMAL;
    return ShellExecuteExW(&sei) != FALSE;
}

}  // namespace

std::span<const SystemCommandSpec> SystemCommandCatalog::allCommands() noexcept {
    return std::span<const SystemCommandSpec>(kBuiltinCommands.data(), kBuiltinCommands.size());
}

const SystemCommandSpec* SystemCommandCatalog::findById(std::string_view commandId) noexcept {
    if (commandId.empty() || commandId.size() > 64) return nullptr;
    for (const auto& cmd : kBuiltinCommands) {
        const std::string_view idView(cmd.id);
        if (idView.size() != commandId.size()) continue;
        bool equal = true;
        for (size_t i = 0; i < idView.size(); ++i) {
            const char c = (commandId[i] >= 'A' && commandId[i] <= 'Z')
                ? static_cast<char>(commandId[i] + ('a' - 'A'))
                : commandId[i];
            if (idView[i] != c) {
                equal = false;
                break;
            }
        }
        if (equal) return &cmd;
    }
    return nullptr;
}

std::string SystemCommandCatalog::extractCommandIdFromUri(std::string_view uri) noexcept {
    constexpr std::string_view kPrefix = "cmd://";
    if (uri.size() <= kPrefix.size() || uri.size() > 80) return {};
    for (size_t i = 0; i < kPrefix.size(); ++i) {
        const char c = (uri[i] >= 'A' && uri[i] <= 'Z') ? static_cast<char>(uri[i] + ('a' - 'A')) : uri[i];
        if (c != kPrefix[i]) return {};
    }
    const std::string_view rawId = uri.substr(kPrefix.size());
    if (rawId.empty() || rawId.size() > 64) return {};
    std::string clean;
    clean.reserve(rawId.size());
    for (char ch : rawId) {
        const char low = (ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch + ('a' - 'A')) : ch;
        const bool ok = (low >= 'a' && low <= 'z') || (low >= '0' && low <= '9') || low == '_' || low == '-';
        if (!ok) return {};
        clean.push_back(low);
    }
    return clean;
}

CommandQueryParseResult SystemCommandCatalog::parseCommandQuery(std::string_view rawQuery) {
    const std::string_view trimmed = trimView(rawQuery);
    if (const size_t cmdLen = text_match::matchColonPrefixLength(trimmed, "cmd"); cmdLen > 0) {
        return {true, false, std::string(trimView(trimmed.substr(cmdLen)))};
    }
    for (const std::string_view setPrefix : {"settings", "setting", "set"}) {
        if (const size_t setLen = text_match::matchColonPrefixLength(trimmed, setPrefix); setLen > 0) {
            return {true, true, std::string(trimView(trimmed.substr(setLen)))};
        }
    }
    return {false, false, std::string(trimmed)};
}

bool SystemCommandCatalog::shouldMixLauncherInGeneralQuery(std::string_view rawQuery) noexcept {
    const std::string_view trimmed = trimView(rawQuery);
    if (trimmed.size() < 2) return false;
    if (trimmed.find('\\') != std::string_view::npos || trimmed.find('/') != std::string_view::npos) {
        return false;
    }
    if (trimmed.find('*') != std::string_view::npos || trimmed.find('?') != std::string_view::npos) {
        return false;
    }
    if (trimmed.size() >= 2 && std::isalpha(static_cast<unsigned char>(trimmed[0])) && trimmed[1] == ':') {
        return false;
    }

    static constexpr std::array<std::string_view, 50> kDisqualifyingOps = {
        "content:", "c:", "ext:", "path:", "parent:", "p:", "file:", "folder:", "dir:",
        "size:", "dm:", "date:", "modified:", "dc:", "datecreated:", "regex:", "r:",
        "case:", "cs:", "exact:", "wfn:", "wholefilename:", "ww:", "wholeword:",
        "startwith:", "endwith:", "empty:", "len:", "depth:", "parents:",
        "dupe:", "sizedupe:", "namedupe:", "size-dupe:", "name-dupe:",
        "bm:", "app:", "cmd:", "set:", "setting:", "settings:",
        "doc:", "pic:", "img:", "image:", "code:", "video:", "audio:", "archive:", "zip:"
    };
    const std::string low = toLowerAscii(trimmed);
    static constexpr std::array<std::string_view, 10> kZhDisqualifyingOps = {
        "\xE5\x86\x85\xE5\xAE\xB9:", "\xE5\x90\x8E\xE7\xBC\x80:", "\xE5\xA4\xA7\xE5\xB0\x8F:",
        "\xE6\x97\xA5\xE6\x9C\x9F:", "\xE4\xBF\xAE\xE6\x94\xB9\xE6\x97\xA5\xE6\x9C\x9F:",
        "\xE5\x88\x9B\xE5\xBB\xBA\xE6\x97\xA5\xE6\x9C\x9F:", "\xE8\xB7\xAF\xE5\xBE\x84:",
        "\xE6\x96\x87\xE4\xBB\xB6\xE5\xA4\xB9:",
        "\xE9\x87\x8D\xE5\xA4\x8D:", "\xE5\x90\x8C\xE5\xA4\xA7\xE5\xB0\x8F:"
    };
    for (const auto& zop : kZhDisqualifyingOps) {
        if (low.find(zop) != std::string::npos) return false;
    }
    for (const auto& op : kDisqualifyingOps) {
        const size_t pos = low.find(op);
        if (pos != std::string::npos && (pos == 0 || std::isspace(static_cast<unsigned char>(low[pos - 1])))) {
            return false;
        }
    }
    return true;
}

std::vector<SystemCommandMatch> SystemCommandCatalog::searchCommands(
    std::string_view query,
    size_t limit,
    bool allowEmptyQuery,
    bool settingsOnly) {
    std::vector<SystemCommandMatch> hits;
    const std::string_view trimmed = trimView(query);
    if (trimmed.empty() && !allowEmptyQuery) return hits;

    const auto terms = splitLowerTokens(trimmed);
    const std::string fullQueryLower = toLowerAscii(trimmed);
    const size_t cap = limit == 0 ? kBuiltinCommands.size() : (std::min)(limit, kBuiltinCommands.size());

    hits.reserve(kBuiltinCommands.size());
    for (size_t idx = 0; idx < kBuiltinCommands.size(); ++idx) {
        const auto& cmd = kBuiltinCommands[idx];
        if (settingsOnly && !cmd.isSystemSetting) {
            continue;
        }
        if (terms.empty()) {
            hits.push_back({&cmd, 500 - static_cast<int>(idx), false});
            continue;
        }

        const std::string idLower = toLowerAscii(cmd.id);
        const std::string titleEnLower = toLowerAscii(cmd.defaultTitleEn);
        const std::string titleZhLower = toLowerAscii(cmd.defaultTitleZh);
        const std::string hintLower = toLowerAscii(cmd.commandHint);
        const auto aliasTokens = splitLowerTokens(cmd.aliases);

        bool allMatched = true;
        int totalScore = 0;
        bool isExactAlias = false;

        if (terms.size() == 1) {
            const auto& term = terms[0];
            if (term == idLower) {
                isExactAlias = true;
            } else {
                for (const auto& a : aliasTokens) {
                    if (a == term) {
                        isExactAlias = true;
                        break;
                    }
                }
            }
            if (!isExactAlias && (fullQueryLower == titleEnLower || fullQueryLower == titleZhLower)) {
                isExactAlias = true;
            }
        } else if (fullQueryLower == titleEnLower || fullQueryLower == titleZhLower) {
            isExactAlias = true;
        }

        for (const auto& term : terms) {
            int termScore = 0;
            if (idLower == term) {
                termScore = 1000;
            } else {
                for (const auto& alias : aliasTokens) {
                    if (alias == term) {
                        termScore = (std::max)(termScore, 960);
                    } else if (alias.starts_with(term)) {
                        termScore = (std::max)(termScore, 800);
                    } else if (alias.find(term) != std::string::npos) {
                        termScore = (std::max)(termScore, 640);
                    }
                }
            }
            if (idLower.starts_with(term)) {
                termScore = (std::max)(termScore, 860);
            } else if (idLower.find(term) != std::string::npos) {
                termScore = (std::max)(termScore, 700);
            }
            if (titleZhLower == term || titleEnLower == term) {
                termScore = (std::max)(termScore, 950);
            } else if (titleZhLower.starts_with(term) || titleEnLower.starts_with(term)) {
                termScore = (std::max)(termScore, 760);
            } else if (titleZhLower.find(term) != std::string::npos ||
                       titleEnLower.find(term) != std::string::npos ||
                       hintLower.find(term) != std::string::npos) {
                termScore = (std::max)(termScore, 620);
            }

            if (termScore == 0) {
                allMatched = false;
                break;
            }
            totalScore += termScore;
        }

        if (allMatched) {
            if (isExactAlias) totalScore += 120;
            hits.push_back({&cmd, totalScore, isExactAlias});
        }
    }

    std::stable_sort(hits.begin(), hits.end(), [](const SystemCommandMatch& a, const SystemCommandMatch& b) {
        if (a.isExactAlias != b.isExactAlias) return a.isExactAlias > b.isExactAlias;
        if (a.score != b.score) return a.score > b.score;
        return std::string_view(a.spec->id) < std::string_view(b.spec->id);
    });

    if (hits.size() > cap) {
        hits.resize(cap);
    }
    return hits;
}

nlohmann::json SystemCommandCatalog::searchCommandsToJson(
    std::string_view query,
    size_t limit,
    bool allowEmptyQuery,
    bool preferChinese,
    bool settingsOnly) {
    const auto matches = searchCommands(query, limit, allowEmptyQuery, settingsOnly);
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& m : matches) {
        const auto& cmd = *m.spec;
        const int matchRank = m.isExactAlias ? 0 : (m.score >= 760 ? 1 : 4);
        arr.push_back({
            {"name", preferChinese ? cmd.defaultTitleZh : cmd.defaultTitleEn},
            {"titleKey", cmd.titleKey},
            {"path", std::string("cmd://") + cmd.id},
            {"commandId", cmd.id},
            {"commandHint", cmd.commandHint},
            {"iconHint", cmd.iconHint},
            {"isDirectory", false},
            {"resultType", "command"},
            {"isSystemSetting", cmd.isSystemSetting},
            {"exactAliasMatch", m.isExactAlias},
            {"launcherScore", m.score},
            {"matchRank", matchRank},
            {"runCount", 0},
            {"frecencyScore", 0.0}
        });
    }
    return arr;
}

bool SystemCommandCatalog::executeWhitelistedCommand(std::string_view commandId, bool asAdmin) noexcept {
    const SystemCommandSpec* spec = findById(commandId);
    if (!spec) return false;

    const wchar_t* verb = (asAdmin && spec->supportsRunAs) ? L"runas" : nullptr;

    if (spec->isHostsEditor) {
        wchar_t sysDir[MAX_PATH]{};
        const UINT len = GetSystemDirectoryW(sysDir, MAX_PATH);
        if (len == 0 || len >= MAX_PATH) return false;
        std::wstring hostsPath(sysDir, len);
        hostsPath += L"\\drivers\\etc\\hosts";
        return launchShellExecute(verb, L"notepad.exe", hostsPath.c_str());
    }

    if (launchShellExecute(verb, spec->execFile, spec->execParams)) {
        return true;
    }
    if (verb != nullptr && launchShellExecute(nullptr, spec->execFile, spec->execParams)) {
        return true;
    }
    if (spec->fallbackExecFile != nullptr) {
        return launchShellExecute(verb, spec->fallbackExecFile, nullptr) ||
               (verb != nullptr && launchShellExecute(nullptr, spec->fallbackExecFile, nullptr));
    }
    return false;
}

std::wstring SystemCommandCatalog::resolveNativeIconPath(std::string_view commandId) {
    const SystemCommandSpec* spec = findById(commandId);
    if (!spec || !spec->execFile) return {};

    std::wstring candidate(spec->execFile);
    if (_wcsnicmp(candidate.c_str(), L"ms-settings:", 12) == 0 ||
        _wcsnicmp(candidate.c_str(), L"windowsdefender:", 16) == 0 ||
        _wcsnicmp(candidate.c_str(), L"shell:", 6) == 0) {
        return {};
    }
    if (spec->isHostsEditor) {
        candidate = L"notepad.exe";
    } else if (commandId == "certmgr") {
        candidate = L"certmgr.dll";
    } else if (_wcsicmp(candidate.c_str(), L"rundll32.exe") == 0 && spec->execParams) {
        // 提取 rundll32 目标模块（如 sysdm.cpl,EditEnvironmentVariables -> sysdm.cpl）以呈现原生图标
        std::wstring_view paramsView(spec->execParams);
        const size_t cut = paramsView.find_first_of(L", \t");
        if (cut != std::wstring_view::npos && cut > 0) {
            candidate.assign(paramsView.substr(0, cut));
        }
    }

    auto tryResolve = [](const std::wstring& fileName) -> std::wstring {
        if (fileName.empty()) return {};
        if (GetFileAttributesW(fileName.c_str()) != INVALID_FILE_ATTRIBUTES) {
            return fileName;
        }
        wchar_t resolved[MAX_PATH * 2]{};
        const DWORD len = SearchPathW(nullptr, fileName.c_str(), nullptr,
                                      static_cast<DWORD>(std::size(resolved)), resolved, nullptr);
        if (len > 0 && len < std::size(resolved)) {
            return std::wstring(resolved, len);
        }
        return {};
    };

    if (std::wstring found = tryResolve(candidate); !found.empty()) {
        return found;
    }
    if (spec->fallbackExecFile) {
        return tryResolve(spec->fallbackExecFile);
    }
    return {};
}

}  // namespace tools3000::search
