-- Tools3000 免登录问题反馈边缘直提与多图分片承载表结构
-- 设计铁律：严格零 IP 列、零硬件标识列、零客户端头列；仅存短期 PoW 防重放、全局限流计数与 90 天过期脱敏截图分片。

CREATE TABLE IF NOT EXISTS feedback_pow_nonces (
  nonce_hash TEXT PRIMARY KEY,
  expires_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_feedback_pow_nonces_expires
  ON feedback_pow_nonces (expires_at);

CREATE TABLE IF NOT EXISTS feedback_rate_buckets (
  bucket_key TEXT PRIMARY KEY,
  count INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS feedback_assets (
  asset_id TEXT PRIMARY KEY,
  mime_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL,
  chunk_count INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_feedback_assets_expires
  ON feedback_assets (expires_at);

CREATE TABLE IF NOT EXISTS feedback_asset_chunks (
  asset_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  data_b64 TEXT NOT NULL,
  PRIMARY KEY (asset_id, seq)
);
