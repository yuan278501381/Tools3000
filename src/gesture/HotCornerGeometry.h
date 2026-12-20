#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotCornerGeometry.h — 8 热区几何命中、滞回锁定、多屏共享边界屏蔽与三态路由纯策略
//
// 职责：
//   1. 纯函数判定物理点在指定显示器上的 4 角落 / 4 贴边命中（含滞回锁定带防微抖失灵）
//   2. 精准屏蔽多显示器拼接处的共享内角与共享内边（横向/纵向/错位多屏全覆盖）
//   3. 计算无焦点微光承接条 / 角落微方框物理包围盒 RECT（绝不创建全屏窗、避让 Focus Assist）
//   4. 多显示器三态路由（Disabled -> Custom -> Shared）解析有效热区动作槽位
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_HOTCORNER_GEOMETRY_H
#define TOOLS3000_GESTURE_HOTCORNER_GEOMETRY_H

#include "gesture/HotCornerTypes.h"

#include <algorithm>
#include <cmath>
#include <string_view>
#include <unordered_map>
#include <vector>

namespace tools3000::gesture {

struct HotZoneGeometryParams {
    int entryTolerancePx = 2;             ///< 首次贴边/贴角进入容差（物理像素，紧贴物理最外缘）
    double cornerActiveBoxDip = 16.0;     ///< 角落激活后维持交互的微方框逻辑尺寸（DIP）
    double edgeActiveBandDip = 8.0;       ///< 贴边激活后维持交互的微光细条逻辑容错带（DIP）
    double edgeCornerExcludeRatio = 0.14; ///< 贴边两端角落避让比例（避开关闭按钮/开始菜单/托盘）
    double edgeCornerExcludeMinDip = 48.0;
    double edgeCornerExcludeMaxDip = 140.0;
    double cornerIndicatorDip = 14.0;     ///< 角落微光小方框尺寸（DIP）
    double edgeIndicatorThickDip = 6.0;   ///< 贴边微光细条厚度（DIP）
    double edgeIndicatorRatio = 0.34;     ///< 贴边微光细条占边长比例
    double edgeIndicatorMinDip = 120.0;
    double edgeIndicatorMaxDip = 300.0;
};

inline int scaleHotZoneDip(double dip, double dpiScale) noexcept {
    const double safeScale = (dpiScale > 0.25 && dpiScale < 8.0) ? dpiScale : 1.0;
    return (std::max)(1, static_cast<int>(std::lround(dip * safeScale)));
}

inline bool rectContainsPoint(const RECT& rc, POINT pt) noexcept {
    return pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
}

/// 在给定显示器列表查找光标所在物理显示器（优先精确命中，回退最近显示器）
inline const MonitorRectInfo* findMonitorForPoint(
    const std::vector<MonitorRectInfo>& monitors, POINT pt) noexcept {
    for (const auto& m : monitors) {
        if (rectContainsPoint(m.rcMonitor, pt)) {
            return &m;
        }
    }
    return nullptr;
}

/// 计算单块显示器上某热区的有效激活判定带（进入态紧贴物理外沿，锁定态带微米级防抖滞回带）
inline RECT computeZoneHitRect(const MonitorRectInfo& mon,
                               HotZone zone,
                               bool alreadyActive,
                               const HotZoneGeometryParams& params = {}) noexcept {
    const int left = mon.rcMonitor.left;
    const int top = mon.rcMonitor.top;
    const int right = mon.rcMonitor.right;
    const int bottom = mon.rcMonitor.bottom;
    const int w = right - left;
    const int h = bottom - top;
    if (w <= 8 || h <= 8 || zone == HotZone::None) {
        return {0, 0, 0, 0};
    }

    const int tol = (std::max)(1, params.entryTolerancePx);
    const int cornerBand = alreadyActive
        ? (std::max)(tol + 1, scaleHotZoneDip(params.cornerActiveBoxDip, mon.dpiScale))
        : (tol + 1);
    const int edgeBand = alreadyActive
        ? (std::max)(tol + 1, scaleHotZoneDip(params.edgeActiveBandDip, mon.dpiScale))
        : (tol + 1);

    const int minExcl = scaleHotZoneDip(params.edgeCornerExcludeMinDip, mon.dpiScale);
    const int maxExcl = scaleHotZoneDip(params.edgeCornerExcludeMaxDip, mon.dpiScale);
    const int exclX = (std::min)(w / 3, std::clamp(static_cast<int>(std::lround(w * params.edgeCornerExcludeRatio)), minExcl, maxExcl));
    const int exclY = (std::min)(h / 3, std::clamp(static_cast<int>(std::lround(h * params.edgeCornerExcludeRatio)), minExcl, maxExcl));

    switch (zone) {
        case HotZone::TopLeft:
            return {left, top, left + cornerBand, top + cornerBand};
        case HotZone::TopRight:
            return {right - cornerBand, top, right, top + cornerBand};
        case HotZone::BottomLeft:
            return {left, bottom - cornerBand, left + cornerBand, bottom};
        case HotZone::BottomRight:
            return {right - cornerBand, bottom - cornerBand, right, bottom};
        case HotZone::TopEdge:
            return {left + exclX, top, right - exclX, top + edgeBand};
        case HotZone::BottomEdge:
            return {left + exclX, bottom - edgeBand, right - exclX, bottom};
        case HotZone::LeftEdge:
            return {left, top + exclY, left + edgeBand, bottom - exclY};
        case HotZone::RightEdge:
            return {right - edgeBand, top + exclY, right, bottom - exclY};
        default:
            return {0, 0, 0, 0};
    }
}

/// 判定光标在单块显示器上的命中热区（支持滞回锁定，角落优先级高于贴边）
inline HotZone detectHotZoneInMonitor(POINT pt,
                                      const MonitorRectInfo& mon,
                                      HotZone currentActiveZone = HotZone::None,
                                      const HotZoneGeometryParams& params = {}) noexcept {
    if (!rectContainsPoint(mon.rcMonitor, pt)) {
        return HotZone::None;
    }

    // 1. 若当前已锁定某热区且光标仍在滞回带内（同时排除刚划入更强角点的情形），保持锁定不抖动
    if (currentActiveZone != HotZone::None) {
        const RECT activeRc = computeZoneHitRect(mon, currentActiveZone, true, params);
        if (rectContainsPoint(activeRc, pt)) {
            if (isEdgeZone(currentActiveZone)) {
                for (HotZone corner : {HotZone::TopLeft, HotZone::TopRight, HotZone::BottomLeft, HotZone::BottomRight}) {
                    if (rectContainsPoint(computeZoneHitRect(mon, corner, false, params), pt)) {
                        return corner;
                    }
                }
            }
            return currentActiveZone;
        }
    }

    // 2. 新进入检测：4 个角落优先于 4 条贴边
    for (HotZone zone : kAllHotZones) {
        if (rectContainsPoint(computeZoneHitRect(mon, zone, false, params), pt)) {
            return zone;
        }
    }
    return HotZone::None;
}

/// 检测指定热区点是否位于多显示器拼接共享边界上（共享内角 + 共享内边全覆盖）
inline bool isSharedMonitorBoundary(POINT pt,
                                    HotZone zone,
                                    const MonitorRectInfo& currentMon,
                                    const std::vector<MonitorRectInfo>& allMonitors) noexcept {
    if (zone == HotZone::None || allMonitors.size() <= 1) {
        return false;
    }

    constexpr int kProbeOffset = 4;
    POINT probes[3]{};
    size_t probeCount = 0;

    switch (zone) {
        case HotZone::TopLeft:
            probes[0] = {currentMon.rcMonitor.left - kProbeOffset, currentMon.rcMonitor.top + 1};
            probes[1] = {currentMon.rcMonitor.left + 1, currentMon.rcMonitor.top - kProbeOffset};
            probes[2] = {currentMon.rcMonitor.left - kProbeOffset, currentMon.rcMonitor.top - kProbeOffset};
            probeCount = 3;
            break;
        case HotZone::TopRight:
            probes[0] = {currentMon.rcMonitor.right + kProbeOffset - 1, currentMon.rcMonitor.top + 1};
            probes[1] = {currentMon.rcMonitor.right - 2, currentMon.rcMonitor.top - kProbeOffset};
            probes[2] = {currentMon.rcMonitor.right + kProbeOffset - 1, currentMon.rcMonitor.top - kProbeOffset};
            probeCount = 3;
            break;
        case HotZone::BottomLeft:
            probes[0] = {currentMon.rcMonitor.left - kProbeOffset, currentMon.rcMonitor.bottom - 2};
            probes[1] = {currentMon.rcMonitor.left + 1, currentMon.rcMonitor.bottom + kProbeOffset - 1};
            probes[2] = {currentMon.rcMonitor.left - kProbeOffset, currentMon.rcMonitor.bottom + kProbeOffset - 1};
            probeCount = 3;
            break;
        case HotZone::BottomRight:
            probes[0] = {currentMon.rcMonitor.right + kProbeOffset - 1, currentMon.rcMonitor.bottom - 2};
            probes[1] = {currentMon.rcMonitor.right - 2, currentMon.rcMonitor.bottom + kProbeOffset - 1};
            probes[2] = {currentMon.rcMonitor.right + kProbeOffset - 1, currentMon.rcMonitor.bottom + kProbeOffset - 1};
            probeCount = 3;
            break;
        case HotZone::TopEdge:
            probes[0] = {pt.x, currentMon.rcMonitor.top - kProbeOffset};
            probeCount = 1;
            break;
        case HotZone::BottomEdge:
            probes[0] = {pt.x, currentMon.rcMonitor.bottom + kProbeOffset - 1};
            probeCount = 1;
            break;
        case HotZone::LeftEdge:
            probes[0] = {currentMon.rcMonitor.left - kProbeOffset, pt.y};
            probeCount = 1;
            break;
        case HotZone::RightEdge:
            probes[0] = {currentMon.rcMonitor.right + kProbeOffset - 1, pt.y};
            probeCount = 1;
            break;
        default:
            return false;
    }

    for (size_t i = 0; i < probeCount; ++i) {
        for (const auto& other : allMonitors) {
            if (other.id == currentMon.id &&
                other.rcMonitor.left == currentMon.rcMonitor.left &&
                other.rcMonitor.top == currentMon.rcMonitor.top) {
                continue;
            }
            if (rectContainsPoint(other.rcMonitor, probes[i])) {
                return true;
            }
        }
    }
    return false;
}

/// 计算无焦点微光承接条 / 角落微方框的物理屏幕矩形（始终为极小局部包围盒，绝不触发 Focus Assist）
inline RECT computeZoneIndicatorRect(const MonitorRectInfo& mon,
                                     HotZone zone,
                                     const HotZoneGeometryParams& params = {}) noexcept {
    const int left = mon.rcMonitor.left;
    const int top = mon.rcMonitor.top;
    const int right = mon.rcMonitor.right;
    const int bottom = mon.rcMonitor.bottom;
    const int w = right - left;
    const int h = bottom - top;
    if (w <= 16 || h <= 16 || zone == HotZone::None) {
        return {0, 0, 0, 0};
    }

    const int cornerSize = scaleHotZoneDip(params.cornerIndicatorDip, mon.dpiScale);
    const int thick = scaleHotZoneDip(params.edgeIndicatorThickDip, mon.dpiScale);
    const int minLen = scaleHotZoneDip(params.edgeIndicatorMinDip, mon.dpiScale);
    const int maxLen = scaleHotZoneDip(params.edgeIndicatorMaxDip, mon.dpiScale);
    const int hLen = (std::min)(w / 2, std::clamp(static_cast<int>(std::lround(w * params.edgeIndicatorRatio)), minLen, maxLen));
    const int vLen = (std::min)(h / 2, std::clamp(static_cast<int>(std::lround(h * params.edgeIndicatorRatio)), minLen, maxLen));

    switch (zone) {
        case HotZone::TopLeft:
            return {left, top, left + cornerSize, top + cornerSize};
        case HotZone::TopRight:
            return {right - cornerSize, top, right, top + cornerSize};
        case HotZone::BottomLeft:
            return {left, bottom - cornerSize, left + cornerSize, bottom};
        case HotZone::BottomRight:
            return {right - cornerSize, bottom - cornerSize, right, bottom};
        case HotZone::TopEdge: {
            const int cx = left + w / 2;
            return {cx - hLen / 2, top, cx + hLen / 2, top + thick};
        }
        case HotZone::BottomEdge: {
            const int cx = left + w / 2;
            return {cx - hLen / 2, bottom - thick, cx + hLen / 2, bottom};
        }
        case HotZone::LeftEdge: {
            const int cy = top + h / 2;
            return {left, cy - vLen / 2, left + thick, cy + vLen / 2};
        }
        case HotZone::RightEdge: {
            const int cy = top + h / 2;
            return {right - thick, cy - vLen / 2, right, cy + vLen / 2};
        }
        default:
            return {0, 0, 0, 0};
    }
}

/// 三态路由解析：给定显示器 ID，返回该显示器实际生效的 8 热区方案指针（nullptr 表示此屏禁用）
inline const HotZoneProfile* resolveEffectiveProfile(
    const HotZoneProfile& sharedProfile,
    const std::unordered_map<std::string, MonitorHotZoneOverride>& monitorOverrides,
    std::string_view monitorId) noexcept {
    if (!monitorId.empty()) {
        const auto it = monitorOverrides.find(std::string(monitorId));
        if (it != monitorOverrides.end()) {
            if (it->second.mode == MonitorScopeMode::Disabled) {
                return nullptr;
            }
            if (it->second.mode == MonitorScopeMode::Custom) {
                return &it->second.profile;
            }
        }
    }
    return &sharedProfile;
}

/// 三态路由解析单个热区 × 模态的最终生效动作
inline HotCornerConfig resolveEffectiveSlot(
    const HotZoneProfile& sharedProfile,
    const std::unordered_map<std::string, MonitorHotZoneOverride>& monitorOverrides,
    std::string_view monitorId,
    HotZone zone,
    HotZoneTrigger trigger) {
    if (zone == HotZone::None) {
        return {};
    }
    const HotZoneProfile* prof = resolveEffectiveProfile(sharedProfile, monitorOverrides, monitorId);
    if (!prof) {
        return {};
    }
    return prof->get(zone, trigger);
}

/// 判断给定显示器上某热区是否配置了任意动作（用于决定是否浮出无焦点微光承接条）
inline bool hasEffectiveZoneAction(
    const HotZoneProfile& sharedProfile,
    const std::unordered_map<std::string, MonitorHotZoneOverride>& monitorOverrides,
    std::string_view monitorId,
    HotZone zone) noexcept {
    if (zone == HotZone::None) {
        return false;
    }
    const HotZoneProfile* prof = resolveEffectiveProfile(sharedProfile, monitorOverrides, monitorId);
    return prof != nullptr && prof->zone(zone).hasAnyAction();
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_HOTCORNER_GEOMETRY_H
