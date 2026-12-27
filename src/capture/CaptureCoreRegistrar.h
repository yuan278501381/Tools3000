#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureCoreRegistrar.h — Plugin_Capture 核心域（设置/选区历史/历史记录/AI擦除/主题）显式注册入口
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURECOREREGISTRAR_H
#define TOOLS3000_CAPTURE_CAPTURECOREREGISTRAR_H

#include "capture/CaptureRegistrarContext.h"

namespace tools3000::capture {

void registerCaptureCoreModule(CaptureRegistrarContext& ctx);

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURECOREREGISTRAR_H
