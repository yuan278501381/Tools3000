-- Tools3000 反馈附件恶意哈希黑名单与 Issue 资产关联追踪表
-- 设计铁律：严格零 IP 列、零设备 ID 列、零 User-Agent 列；仅存附件内容 SHA-256 与公开 Issue 编号关联，用于应急一键清理与恶意样本秒拒。

CREATE TABLE IF NOT EXISTS feedback_blocked_hashes (
  sha256 TEXT PRIMARY KEY,
  reason TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS feedback_issue_assets (
  issue_number INTEGER NOT NULL,
  asset_id TEXT NOT NULL,
  sha256 TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  PRIMARY KEY (issue_number, asset_id)
);

CREATE INDEX IF NOT EXISTS idx_feedback_issue_assets_sha256
  ON feedback_issue_assets (sha256);
