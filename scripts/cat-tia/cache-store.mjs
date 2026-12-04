/**
 * cache-store.mjs — 原子化内容寻址测试通过凭证仓库 (Content-Addressed Test Receipt Store)
 *
 * 鲁棒性特性:
 *   1. 原子落盘 (.tmp.<pid>.<rand> -> rename)，进程强杀/断电绝不产生半截 JSON；
 *   2. 损坏自愈：读取遇到非法 JSON 或过期/不匹配 Schema 自动清除并视为 Miss；
 *   3. TTL 防漂移 + 单单元自动 LRU 裁剪 (最多保留 MAX_RECEIPTS_PER_UNIT 条)，防止磁盘膨胀。
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import {
  CACHE_DIR_NAME,
  CACHE_SCHEMA_VERSION,
  DEFAULT_RECEIPT_TTL_MS,
  ENGINE_VERSION,
  MAX_RECEIPTS_PER_UNIT,
  RECEIPTS_SUBDIR,
} from './constants.mjs';

function sanitizeSegment(str) {
  return String(str).replace(/[^a-zA-Z0-9._-]/g, '_');
}

export class ReceiptCacheStore {
  constructor(projectRoot, { ttlMs = DEFAULT_RECEIPT_TTL_MS } = {}) {
    this.projectRoot = path.resolve(projectRoot);
    this.cacheRoot = path.join(this.projectRoot, CACHE_DIR_NAME);
    this.receiptsRoot = path.join(this.cacheRoot, RECEIPTS_SUBDIR);
    this.ttlMs = ttlMs;
  }

  _unitDir(unitId) {
    return path.join(this.receiptsRoot, sanitizeSegment(unitId));
  }

  _receiptPath(unitId, inputDigest) {
    return path.join(this._unitDir(unitId), `${sanitizeSegment(inputDigest)}.json`);
  }

  /**
   * 查验指定单元是否存在有效通过凭证。
   * 仅当 schemaVersion、engineVersion、unitId、inputDigest、envKey 100% 匹配、
   * passed === true 且未超出 TTL 时返回凭证对象；否则返回 null。
   */
  lookup(unitId, inputDigest, envKey) {
    const filePath = this._receiptPath(unitId, inputDigest);
    if (!fs.existsSync(filePath)) return null;

    let parsed;
    try {
      parsed = JSON.parse(fs.readFileSync(filePath, 'utf8'));
    } catch {
      // 凭证损坏 -> 自愈删除并回退重跑
      try { fs.unlinkSync(filePath); } catch {}
      return null;
    }

    if (
      !parsed ||
      parsed.schemaVersion !== CACHE_SCHEMA_VERSION ||
      parsed.engineVersion !== ENGINE_VERSION ||
      parsed.unitId !== unitId ||
      parsed.inputDigest !== inputDigest ||
      parsed.envKey !== envKey ||
      parsed.passed !== true ||
      typeof parsed.timestampMs !== 'number'
    ) {
      return null;
    }

    const ageMs = Date.now() - parsed.timestampMs;
    if (ageMs < 0 || ageMs > this.ttlMs) {
      return null;
    }

    return {
      ...parsed,
      ageMs,
    };
  }

  /**
   * 原子写入一条通过凭证，并自动按 LRU 裁剪该单元的过期旧条目。
   */
  record({
    unitId,
    inputDigest,
    envKey,
    durationMs = 0,
    passedCount = null,
    fileCount = 0,
    gitHead = '',
    meta = {},
  }) {
    const dir = this._unitDir(unitId);
    fs.mkdirSync(dir, { recursive: true });

    const receipt = {
      schemaVersion: CACHE_SCHEMA_VERSION,
      engineVersion: ENGINE_VERSION,
      unitId,
      inputDigest,
      envKey,
      passed: true,
      passedCount,
      durationMs: Math.round(durationMs),
      fileCount,
      gitHead,
      timestampMs: Date.now(),
      timestampIso: new Date().toISOString(),
      meta,
    };

    const targetPath = this._receiptPath(unitId, inputDigest);
    const tmpPath = `${targetPath}.tmp.${process.pid}.${crypto.randomBytes(3).toString('hex')}`;
    fs.writeFileSync(tmpPath, JSON.stringify(receipt, null, 2), 'utf8');
    fs.renameSync(tmpPath, targetPath);

    this._pruneUnitDir(dir);
    return receipt;
  }

  _pruneUnitDir(dir) {
    try {
      const files = fs.readdirSync(dir)
        .filter((f) => f.endsWith('.json'))
        .map((f) => {
          const full = path.join(dir, f);
          const st = fs.statSync(full);
          return { full, mtimeMs: st.mtimeMs };
        })
        .sort((a, b) => b.mtimeMs - a.mtimeMs);

      for (let i = MAX_RECEIPTS_PER_UNIT; i < files.length; i++) {
        try { fs.unlinkSync(files[i].full); } catch {}
      }
    } catch {
      // 瘦身失败不影响主流程
    }
  }

  /**
   * 清理所有过期或全部凭证
   */
  prune({ all = false } = {}) {
    if (!fs.existsSync(this.receiptsRoot)) {
      return { removedFiles: 0, keptFiles: 0 };
    }
    let removedFiles = 0;
    let keptFiles = 0;
    const now = Date.now();

    for (const unitEntry of fs.readdirSync(this.receiptsRoot, { withFileTypes: true })) {
      if (!unitEntry.isDirectory()) continue;
      const uDir = path.join(this.receiptsRoot, unitEntry.name);
      for (const f of fs.readdirSync(uDir)) {
        const full = path.join(uDir, f);
        if (all) {
          try { fs.unlinkSync(full); removedFiles++; } catch {}
          continue;
        }
        try {
          const parsed = JSON.parse(fs.readFileSync(full, 'utf8'));
          const expired =
            !parsed ||
            parsed.schemaVersion !== CACHE_SCHEMA_VERSION ||
            parsed.engineVersion !== ENGINE_VERSION ||
            typeof parsed.timestampMs !== 'number' ||
            now - parsed.timestampMs > this.ttlMs;
          if (expired) {
            fs.unlinkSync(full);
            removedFiles++;
          } else {
            keptFiles++;
          }
        } catch {
          try { fs.unlinkSync(full); removedFiles++; } catch {}
        }
      }
    }
    return { removedFiles, keptFiles };
  }

  /**
   * 汇总当前缓存健康状态
   */
  inspectStats() {
    if (!fs.existsSync(this.receiptsRoot)) {
      return { unitCount: 0, totalReceipts: 0, validReceipts: 0, expiredReceipts: 0, totalBytes: 0 };
    }
    let unitCount = 0;
    let totalReceipts = 0;
    let validReceipts = 0;
    let expiredReceipts = 0;
    let totalBytes = 0;
    const now = Date.now();

    for (const unitEntry of fs.readdirSync(this.receiptsRoot, { withFileTypes: true })) {
      if (!unitEntry.isDirectory()) continue;
      unitCount++;
      const uDir = path.join(this.receiptsRoot, unitEntry.name);
      for (const f of fs.readdirSync(uDir)) {
        if (!f.endsWith('.json')) continue;
        const full = path.join(uDir, f);
        totalReceipts++;
        try {
          const st = fs.statSync(full);
          totalBytes += st.size;
          const parsed = JSON.parse(fs.readFileSync(full, 'utf8'));
          if (
            parsed &&
            parsed.schemaVersion === CACHE_SCHEMA_VERSION &&
            parsed.engineVersion === ENGINE_VERSION &&
            parsed.passed === true &&
            now - parsed.timestampMs <= this.ttlMs
          ) {
            validReceipts++;
          } else {
            expiredReceipts++;
          }
        } catch {
          expiredReceipts++;
        }
      }
    }
    return { unitCount, totalReceipts, validReceipts, expiredReceipts, totalBytes };
  }
}
