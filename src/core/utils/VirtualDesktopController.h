#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// VirtualDesktopController.h — 多代 Windows 虚拟桌面原生 COM 直切、首尾循环与兜底引擎
//
// 核心架构 (驻留 Tools3000Core.dll，单一事实源 SSOT):
//   1. 注册表权威拓扑查询 (VirtualDesktopIDs + CurrentVirtualDesktop)，
//      兼容 Windows 10 (1809+) / Windows 11 (21H2~25H2/Insider 26320+) / Server；
//   2. 多代精确 IID 绑定 COM IVirtualDesktopManagerInternal::SwitchDesktop 零键盘直切：
//      - 0 键盘模拟注入 -> 100% 穿透 Hyper-V (vmconnect.exe) / RDP / VMware 键盘劫持；
//      - 仅调用跨代不变的 vtable Slot 3..9 (GetCount/GetCurrentDesktop/GetDesktops/SwitchDesktop)，
//        彻底免疫 Win11 24H2 Slot 10 偏移风险；
//      - 原生一步原子直达首尾循环 (Loop)，零多步动画抽搐；
//   3. 未来未知 Build 永不失效兜底管线：当所有已知 COM IID 均返回 E_NOINTERFACE 时，
//      自动对远控/虚拟机焦点执行宿主机任务栏焦点让渡后再发分步确定性 Win+Ctrl+Left/Right。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_VIRTUALDESKTOPCONTROLLER_H
#define TOOLS3000_CORE_UTILS_VIRTUALDESKTOPCONTROLLER_H

#include "core/utils/Export.h"
#include <windows.h>
#include <cstdint>
#include <vector>

namespace tools3000::core {

/// 虚拟桌面切换路径规划结果（纯函数计算，支持离线单元测试）
struct VirtualDesktopSwitchPlan {
    bool shouldSwitch = false;
    int targetIndex = -1;
    int keySteps = 0;   ///< 兜底键盘步数：正数=向右(VK_RIGHT)，负数=向左(VK_LEFT)
    bool wrapped = false; ///< 是否触发首尾循环绕回
};

/// 当前系统虚拟桌面拓扑快照
struct VirtualDesktopTopologySnapshot {
    std::vector<GUID> desktopIds;
    int currentIndex = -1;
};

class TOOLS3000CORE_API VirtualDesktopController {
public:
    static VirtualDesktopController& instance();

    /// 纯策略计算：根据当前索引、总数、方向与循环开关决定目标索引及兜底步数
    static VirtualDesktopSwitchPlan computeSwitchPlan(
        int currentIndex,
        int desktopCount,
        bool next,
        bool wrapAround) noexcept;

    /// 从 Windows 注册表读取当前虚拟桌面顺序列表与当前激活索引（纯只读、零副作用）
    static VirtualDesktopTopologySnapshot queryRegistryTopology() noexcept;

    /// 读取 / 更新虚拟桌面首尾循环切换开关（默认开启，持久化于 /gesture/loopVirtualDesktop）
    void setLoopEnabled(bool enabled) noexcept;
    bool isLoopEnabled() const noexcept;
    void reloadLoopFromConfig() noexcept;

    /// 异步执行虚拟桌面切换（优先 COM 直切，未知 Build 自动降级至防 VM 吞键分步键盘管线）
    void switchDesktop(bool next) noexcept;

    /// 同步探测当前系统是否支持原生 COM 虚拟桌面接口（供实机诊断与自测使用，不切换桌面）
    static bool probeComInterfaceAvailable(int* outDesktopCount = nullptr, int* outCurrentIndex = nullptr) noexcept;

private:
    VirtualDesktopController();
    ~VirtualDesktopController();
    VirtualDesktopController(const VirtualDesktopController&) = delete;
    VirtualDesktopController& operator=(const VirtualDesktopController&) = delete;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_VIRTUALDESKTOPCONTROLLER_H
