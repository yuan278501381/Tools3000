#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostSubsystemWiring.h — 宿主子系统分段装配内部协作接口
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTSUBSYSTEMWIRING_H
#define TOOLS3000_HOST_HOSTSUBSYSTEMWIRING_H

#include "core/events/EventBus.h"

#include <windows.h>

namespace tools3000::host {

void registerBuiltinCommandHandlers();
void wireTrayCallbacks(HWND hwnd);
void setupSearchSubsystem(bool searchEnabledAtLaunch);
void setupQuickLookSubsystem();
void setupTranslateAndPanelHotkeys(
    bool captureEnabledAtLaunch,
    bool gestureEnabledAtLaunch,
    tools3000::core::SubscriptionId& outOpenTranslatorSubId,
    tools3000::core::SubscriptionId& outTranslateSettingsSubId);

void setupSpotlightSubsystem();
void setupScreenAnnotatorSubsystem();
void setupRemoteMasterSubsystem();
void setupClipboardSubsystem();
void installHostInputHooksAndInterceptors(HWND hwnd);
void setupOverlaysAndBackgroundServices(HWND hwnd);

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTSUBSYSTEMWIRING_H
