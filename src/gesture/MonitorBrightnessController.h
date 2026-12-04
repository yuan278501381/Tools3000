#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MonitorBrightnessController — 兼容转发头文件
//
// 实现已下沉至 Tools3000Core.dll (core/display/MonitorBrightnessController.h)，
// 供鼠标手势、触发角与键盘映射跨模块零耦合共享同一底层亮度控制器单例。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_MONITORBRIGHTNESSCONTROLLER_H
#define TOOLS3000_GESTURE_MONITORBRIGHTNESSCONTROLLER_H

#include "core/display/MonitorBrightnessController.h"

namespace tools3000::gesture {

using tools3000::core::kDefaultBrightnessStepPercent;
using tools3000::core::kBrightnessCacheTtlMs;
using tools3000::core::kVcpCodeLuminance;
using tools3000::core::clampBrightnessPercent;
using tools3000::core::stepBrightnessPercent;
using tools3000::core::mapRawRangeToPercent;
using tools3000::core::mapPercentToRawRange;
using tools3000::core::BrightnessAdjustResult;
using tools3000::core::MonitorBrightnessController;

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_MONITORBRIGHTNESSCONTROLLER_H
