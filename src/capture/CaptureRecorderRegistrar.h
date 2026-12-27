#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureRecorderRegistrar.h — Plugin_Capture 录屏与演播室子域显式注册入口
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURERECORDERREGISTRAR_H
#define TOOLS3000_CAPTURE_CAPTURERECORDERREGISTRAR_H

#include "capture/CaptureRegistrarContext.h"

namespace tools3000::capture {

void registerCaptureRecorderModule(CaptureRegistrarContext& ctx);

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURERECORDERREGISTRAR_H
