#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureEditorRegistrar.h — Plugin_Capture 截屏覆盖层/长截图/拼图编辑器显式注册入口
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREEDITORREGISTRAR_H
#define TOOLS3000_CAPTURE_CAPTUREEDITORREGISTRAR_H

#include "capture/CaptureRegistrarContext.h"

namespace tools3000::capture {

void registerCaptureEditorModule(CaptureRegistrarContext& ctx);

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREEDITORREGISTRAR_H
