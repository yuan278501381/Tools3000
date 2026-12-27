#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTUREACTIONSHORTCUTSCONFIG_H
#define TOOLS3000_CAPTURE_CAPTUREACTIONSHORTCUTSCONFIG_H

// ─────────────────────────────────────────────────────────────────────────────
// CaptureActionShortcutsConfig.h — 截图界面核心动作快捷键配置读取单一事实源
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureShortcutPolicy.h"
#include "core/config/ConfigManager.h"

namespace tools3000::capture {

inline CaptureActionShortcut loadConfiguredCaptureActionShortcut(
    const char* configPath,
    const char* defaultShortcut) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    if (!cfg.has(configPath)) {
        return parseCaptureActionShortcut(defaultShortcut);
    }
    const std::string raw = cfg.get<std::string>(configPath, "");
    bool valid = false;
    auto parsed = parseCaptureActionShortcut(raw, &valid);
    if (valid) {
        return parsed;
    }
    return parseCaptureActionShortcut(defaultShortcut);
}

inline CaptureActionShortcuts loadCaptureActionShortcutsFromConfig() {
    CaptureActionShortcuts s;
    s.pin = loadConfiguredCaptureActionShortcut(
        "/capture/shortcutPin", CaptureActionShortcutDefaults::kPin);
    s.ocr = loadConfiguredCaptureActionShortcut(
        "/capture/shortcutOcr", CaptureActionShortcutDefaults::kOcr);
    s.translate = loadConfiguredCaptureActionShortcut(
        "/capture/shortcutTranslate", CaptureActionShortcutDefaults::kTranslate);
    s.scrollCapture = loadConfiguredCaptureActionShortcut(
        "/capture/shortcutScrollCapture", CaptureActionShortcutDefaults::kScrollCapture);
    s.qrCode = loadConfiguredCaptureActionShortcut(
        "/capture/shortcutQrCode", CaptureActionShortcutDefaults::kQrCode);
    return s;
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREACTIONSHORTCUTSCONFIG_H
