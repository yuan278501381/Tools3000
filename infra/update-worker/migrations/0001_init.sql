-- Tools3000 零隐私聚合计数与边缘 Release 热缓存初始化表结构
-- 设计铁律：无 IP 列、无设备 ID 列、无 User-Agent 列、无单条请求流水表。

CREATE TABLE IF NOT EXISTS stat_counters (
  bucket_key TEXT PRIMARY KEY,
  count INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS release_cache (
  cache_key TEXT PRIMARY KEY,
  payload TEXT NOT NULL,
  etag TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL DEFAULT 0
);
