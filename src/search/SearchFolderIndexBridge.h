#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SearchFolderIndexBridge.h — Search 插件外部文件夹(UNC/NAS/自定义目录)与卷策略桥接层
//
// 职责：
//   1. 封装 /search/indexedFolders 与 /search/indexExcludeDrives / /search/portableAppDirs 配置读写与归一化；
//   2. 封装 UserFolderIndexWorker 的按需激活（严格遵守 DEMAND_START，绝不越权拉起服务）、热更新与关闭；
//   3. 注册驱动器发现、排除卷与外部文件夹索引状态/同步/CLI 探测 RPC 处理器，降低 SearchPlugin.cpp 圈复杂度。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_SEARCHFOLDERINDEXBRIDGE_H
#define TOOLS3000_SEARCH_SEARCHFOLDERINDEXBRIDGE_H

#include "search/UserFolderIndexWorker.h"

#include <windows.h>
#include <nlohmann/json.hpp>

#include <functional>
#include <optional>
#include <string>
#include <vector>

namespace tools3000::core {
class MessageBridge;
}

namespace tools3000::search {

/// SearchPlugin 注入的最小权限服务管道回调（依赖倒置，零全局变量耦合）
struct FolderIndexBridgeCallbacks {
    std::function<bool()> isShuttingDown;
    std::function<bool()> isServiceOnline;
    std::function<bool()> ensureServiceRunningForExplicitSync;
    std::function<std::optional<std::string>(const std::string& payload, DWORD timeoutMs)> queryOnlineService;
};

/// 读取并清洗 /search/indexedFolders 配置列表
std::vector<IndexedFolderConfig> readIndexedFoldersFromConfig();

/// 读取并清洗 /search/portableAppDirs 便携软件目录配置（自动展开用户环境变量）
std::vector<std::string> readPortableAppDirsFromConfig();

/// 读取全文内容索引自定义扩展名列表（兼容历史键回退）
std::vector<std::string> getCustomContentExtsFromConfig();

/// 读取全文内容索引禁用扩展名列表（单一事实源，兼容历史分类开关回退）
std::vector<std::string> getDisabledContentExtsFromConfig();

/// 读取对话框收藏/最近/固定工作区等高优先目录加权表
std::vector<std::pair<std::string, double>> getDialogPriorityPathsFromConfig();

/// 归一化驱动器盘符与挂载点卷 Token（支持字符串分隔或 JSON 数组输入）
nlohmann::json normalizeDriveLettersJson(const nlohmann::json& raw);

/// 读取并归一化 /search/indexExcludeDrives 配置列表
nlohmann::json readIndexExcludeDrivesFromConfig();

/// 仅向当前已在线的搜索服务推送排除卷列表（绝不拉起未运行服务）
bool pushIndexExcludeDrivesToRunningService(bool onlyIfConfigured, const FolderIndexBridgeCallbacks& cb);

/// 仅向当前已在线的搜索服务推送已启用盘符同步请求（绝不拉起未运行服务）
void syncEnabledDrivesToRunningService(const std::string& updatedEnabledDrives,
                                       const FolderIndexBridgeCallbacks& cb);

/// 仅当搜索服务已在线时激活用户会话网络盘/自定义目录索引器（严格遵守 DEMAND_START）
void activateUserFolderWorkerIfServiceOnline(const FolderIndexBridgeCallbacks& cb);

/// 设置页更新 indexedFolders 后应用配置变更并在服务在线时热激活同步
void applyIndexedFoldersConfigUpdate(const std::vector<IndexedFolderConfig>& updatedFolders,
                                     const FolderIndexBridgeCallbacks& cb);

/// 注册驱动器枚举、索引排除卷、外部文件夹索引状态/同步与外部 CLI 探测 RPC 处理器
void registerSearchFolderIndexHandlers(tools3000::core::MessageBridge& bridge,
                                       FolderIndexBridgeCallbacks callbacks);

}  // namespace tools3000::search

#endif  // TOOLS3000_SEARCH_SEARCHFOLDERINDEXBRIDGE_H
