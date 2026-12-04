// ─────────────────────────────────────────────────────────────────────────────
// test_remote_suite.cpp — 远程控制主控引擎领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>

#include "core/remote/RemoteMasterEngine.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/events/EventBus.h"

#include <atomic>
#include <chrono>
#include <string>
#include <thread>
#include <vector>

#include "test_remote.inc"
