#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureOcrRegistrar.h — Plugin_Capture OCR 识字与翻译子域显式注册入口
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREOCRREGISTRAR_H
#define TOOLS3000_CAPTURE_CAPTUREOCRREGISTRAR_H

#include "capture/CaptureRegistrarContext.h"

namespace tools3000::capture {

void registerCaptureOcrModule(CaptureRegistrarContext& ctx);

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREOCRREGISTRAR_H
