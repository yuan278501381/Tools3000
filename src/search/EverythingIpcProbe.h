#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EverythingIpcProbe.h — 搜索插件侧的 Everything 可用性探测（搜索域内实现）
//
// 为什么单独放在 src/search：架构门禁禁止插件横向依赖服务域头文件（search->service），
// 而主程序在拉起搜索服务前必须先知道“本机 Everything 是否可直接用”。这里只依赖公共协议层
// （src/common/search_protocol/EverythingIpcProtocol.h）与 Win32，不触碰服务侧实现。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_EVERYTHINGIPCPROBE_H
#define TOOLS3000_SEARCH_EVERYTHINGIPCPROBE_H

namespace tools3000::search::everything {

/// 本机 Everything IPC 是否可直接使用（窗口归属必须是 Everything.exe，且数据库已加载）。
bool isIpcReady();

/// SCM 搜索服务是否正在运行/启动中（严格只读，绝不调用 StartService）。
bool scmServiceActive();

/// 尽力停止 SCM 搜索服务（需要 SERVICE_STOP 权限），成功返回 true。
bool tryStopScmService();

/// 启动形态决策：返回 true 表示应跳过 SCM、直接拉起便携搜索进程。
/// - forcePortable：调用方已强制便携模式；
/// - 否则仅当 Everything IPC 可用，且 SCM 服务当前没有运行（或已成功停止）时返回 true，
///   避免与正在运行的 SCM 单例争抢同一份索引职责。
bool preferPortableService(bool forcePortable);

}  // namespace tools3000::search::everything

#endif  // TOOLS3000_SEARCH_EVERYTHINGIPCPROBE_H
