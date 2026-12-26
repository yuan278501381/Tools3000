//! 按 `client_sid` 分桶的原子世代查询取消注册表（彻底根治多用户并发 RDP 互杀查询！）。
//!
//! C++ 旧版使用进程唯一全局单例 `sharedEpochTracker()`，导致并发 RDP 用户 B 输入搜索或发送
//! `cancel` 时直接作废用户 A 的在途查询；本模块按规范化 `client_sid` 彻底物理分桶隔离。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::win_utils::normalize_sid_key;

/// 单用户作用域的原子查询世代跟踪器（免疫客户端时钟回拨或伪造超大 `queryId`）。
#[derive(Debug, Default)]
pub struct QueryEpochTracker {
    server_epoch: AtomicU64,
    latest_client_id: AtomicU64,
}

impl QueryEpochTracker {
    pub const fn new() -> Self {
        Self {
            server_epoch: AtomicU64::new(0),
            latest_client_id: AtomicU64::new(0),
        }
    }

    /// 签发一个新的单调自增服务端世代号（`tracked == false` 返回 0，不参与抢占取消）。
    pub fn issue_server_epoch(&self, tracked: bool) -> u64 {
        if !tracked {
            return 0;
        }
        self.server_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// 判断服务端世代号是否已被更新的查询或显式 `cancel_all` 取代。
    pub fn is_server_epoch_stale(&self, epoch: u64) -> bool {
        if epoch == 0 {
            return false;
        }
        epoch < self.server_epoch.load(Ordering::Acquire)
    }

    pub fn latest_server_epoch(&self) -> u64 {
        self.server_epoch.load(Ordering::Acquire)
    }

    /// 兼容观察客户端序号。
    pub fn observe(&self, query_id: u64) -> bool {
        if query_id == 0 {
            return true;
        }
        let mut current = self.latest_client_id.load(Ordering::Acquire);
        while query_id > current {
            match self.latest_client_id.compare_exchange_weak(
                current,
                query_id,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
        query_id == current
    }

    pub fn is_stale(&self, query_id: u64) -> bool {
        if query_id == 0 {
            return false;
        }
        query_id < self.latest_client_id.load(Ordering::Acquire)
    }

    pub fn latest(&self) -> u64 {
        self.latest_client_id.load(Ordering::Acquire)
    }

    /// 仅作废当前用户桶内所有在途查询。
    pub fn cancel_all(&self) {
        self.server_epoch.fetch_add(1, Ordering::AcqRel);
        self.latest_client_id.fetch_add(1, Ordering::AcqRel);
    }

    pub fn reset(&self) {
        self.server_epoch.store(0, Ordering::Release);
        self.latest_client_id.store(0, Ordering::Release);
    }
}

/// 全局按 `client_sid` 分桶的查询代次注册表。
#[derive(Debug, Default)]
pub struct QueryEpochRegistry {
    buckets: RwLock<HashMap<String, Arc<QueryEpochTracker>>>,
}

impl QueryEpochRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn bucket_key(client_sid: &str) -> String {
        let norm = normalize_sid_key(client_sid);
        if norm.is_empty() {
            "__DEFAULT__".to_string()
        } else {
            norm
        }
    }

    /// 获取或创建指定用户 SID 专属的原子世代跟踪器。
    pub fn tracker_for(&self, client_sid: &str) -> Arc<QueryEpochTracker> {
        let key = Self::bucket_key(client_sid);
        if let Some(existing) = self
            .buckets
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return Arc::clone(existing);
        }
        let mut guard = self.buckets.write().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            guard
                .entry(key)
                .or_insert_with(|| Arc::new(QueryEpochTracker::new())),
        )
    }

    /// 仅取消指定用户的在途查询，绝对不影响其他并发 RDP 用户。
    pub fn cancel_for_client(&self, client_sid: &str) {
        self.tracker_for(client_sid).cancel_all();
    }

    /// 服务整体停机时取消全部用户桶的在途查询。
    pub fn cancel_all_clients(&self) {
        let trackers: Vec<Arc<QueryEpochTracker>> = self
            .buckets
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for t in trackers {
            t.cancel_all();
        }
    }

    pub fn bucket_count(&self) -> usize {
        self.buckets.read().unwrap_or_else(|e| e.into_inner()).len()
    }
}
