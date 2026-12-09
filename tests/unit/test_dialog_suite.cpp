// ─────────────────────────────────────────────────────────────────────────────
// test_dialog_suite.cpp — 文件对话框增强与路径记忆领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <UIAutomation.h>

#include "dialog/PathMemoryManager.h"
#include "dialog/ExplorerTracker.h"
#include "dialog/DialogNavigator.h"
#include "dialog/SystemRecentFolders.h"
#include "core/config/ConfigManager.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <string>
#include <thread>
#include <vector>

#include "test_dialog.inc"
#include "test_dialog_system_recent.inc"
