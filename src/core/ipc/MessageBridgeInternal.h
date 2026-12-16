#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MessageBridgeInternal.h — MessageBridge 编译单元私有内部共享声明
// 仅限 src/core/ipc/MessageBridge*.cpp 内部包含，严禁对外暴露或导出 DLL 符号。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_IPC_MESSAGEBRIDGEINTERNAL_H
#define TOOLS3000_CORE_IPC_MESSAGEBRIDGEINTERNAL_H

#include "core/ipc/MessageBridge.h"

#include <filesystem>
#include <optional>
#include <string>

namespace tools3000::core::bridge_detail {

// ── 共享路径/外观/运行时内部辅助 ────────────────────────────────────────────

/// 调用隔离文件对话框选择配置/目录路径（定义于 MessageBridgeConfigHandlers.cpp）
std::optional<std::filesystem::path> choosePath(bool save, bool folder = false);

/// 大小写不敏感校验候选路径是否严格位于指定目录子树下（定义于 MessageBridgeConfigHandlers.cpp）
bool isPathWithin(const std::filesystem::path& candidate,
                  const std::filesystem::path& directory);

/// 向前端与 WindowKit 广播外观/语言变更事件（定义于 MessageBridgeConfigHandlers.cpp）
void broadcastAppearanceChangedEvent(bool notifyWindowKit = true);

/// 同步当前前台全屏态对应的热键与手势静默开关（定义于 MessageBridge.cpp）
void syncFullscreenRuntimeState();

/// 判断插件 ID 是否为核心内置模块（定义于 MessageBridge.cpp，供 check-module-insights-sync 校验）
bool isCoreBuiltinPlugin(const std::string& id);

// ── 开机自启动系统辅助（定义于 MessageBridgeSystemHandlers.cpp） ───────────

/// 读取（或强制刷新）开机自启状态原子缓存
bool getCachedAutoStart(bool forceRefresh = false);

/// 启用或停用开机自启（优先 Task Scheduler COM，降级 HKCU Run）
bool setAutoStart(bool enabled);

// ── Picasa 看图器状态桥接辅助（定义于 MessageBridgeSystemHandlers.cpp） ─────

std::filesystem::path getPicasaViewerExePath();
bool isSafePicasaViewerBinary(const std::filesystem::path& exePath) noexcept;
bool getConfiguredPicasaViewerEnabled();
bool reconcilePicasaViewerEnabledFromRegistry();
json buildPicasaViewerStatusJson();
bool applyPicasaViewerEnabledState(bool enabled, std::string& error);

// ── 分领域 IPC 处理器注册入口 ──────────────────────────────────────────────

/// 注册配置、通用设置、主题、热键、统计、性能、QuickLook、更新与托盘快照处理器
void registerConfigHandlers(MessageBridge& bridge);

/// 注册云备份与快照恢复 (backup.*) 及自定义语言包导入导出 (i18n.*) 处理器
void registerBackupHandlers(MessageBridge& bridge);

/// 注册系统信息、打开窗口枚举/屏幕拾取、进程图标与 Picasa 看图器处理器
void registerSystemHandlers(MessageBridge& bridge);

}  // namespace tools3000::core::bridge_detail

#endif  // TOOLS3000_CORE_IPC_MESSAGEBRIDGEINTERNAL_H
