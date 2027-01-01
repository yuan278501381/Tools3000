/**
 * check-module-insights-sync.mjs — 纯 Rust 内置模块、白名单月活短码与 Update Worker 目录单一事实源门禁
 *
 * 自动校验：
 *   1. crates/t3k-system/src/stats.rs::WHITELISTED_FEATURE_USAGE_CODES 严格按 ASCII 升序排列，
 *      且与 infra/update-worker/src/index.js::MODULE_CATALOG (kind === 'usage') 100% 双向一致；
 *   2. crates/t3k-update/src/constants.rs::BUILTIN_MODULE_CATALOG_REV 与
 *      infra/update-worker/src/index.js::CURRENT_MODULE_CATALOG_REV 严格一致；
 *   3. Worker::MODULE_CATALOG 的 since / coreModule / primaryUsageOf / parent 内部拓扑约束自洽。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

function readUtf8(relPath) {
  return fs.readFileSync(path.join(REPO_ROOT, relPath), 'utf8');
}

function main() {
  const errors = [];

  // 1. 提取 Rust stats.rs 中的 WHITELISTED_FEATURE_USAGE_CODES
  const statsRs = readUtf8('crates/t3k-system/src/stats.rs');
  const statsMatch = statsRs.match(
    /pub\s+const\s+WHITELISTED_FEATURE_USAGE_CODES\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/,
  );
  if (!statsMatch) {
    console.error('[ERROR] 未找到 crates/t3k-system/src/stats.rs::WHITELISTED_FEATURE_USAGE_CODES 定义');
    process.exit(1);
  }
  const rustFeatureCodes = [];
  for (const m of statsMatch[1].matchAll(/"([a-z0-9_]+)"/g)) {
    rustFeatureCodes.push(m[1]);
  }
  const rustFeatureSet = new Set(rustFeatureCodes);
  for (let i = 1; i < rustFeatureCodes.length; i++) {
    if (rustFeatureCodes[i - 1] >= rustFeatureCodes[i]) {
      errors.push(
        `WHITELISTED_FEATURE_USAGE_CODES 未严格 ASCII 升序: "${rustFeatureCodes[i - 1]}" >= "${rustFeatureCodes[i]}"`,
      );
    }
  }

  // 2. 提取 crates/t3k-update/src/constants.rs::BUILTIN_MODULE_CATALOG_REV
  const updateConstRs = readUtf8('crates/t3k-update/src/constants.rs');
  const rustRevMatch = updateConstRs.match(/pub\s+const\s+BUILTIN_MODULE_CATALOG_REV\s*:\s*u32\s*=\s*(\d+)/);

  // 3. 提取 infra/update-worker/src/index.js::MODULE_CATALOG 与 CURRENT_MODULE_CATALOG_REV
  const workerSrc = readUtf8('infra/update-worker/src/index.js');
  const catalogMatch = workerSrc.match(/export\s+const\s+MODULE_CATALOG\s*=\s*Object\.freeze\(\{([\s\S]*?)\}\);/);
  if (!catalogMatch) {
    console.error('[ERROR] 未找到 infra/update-worker/src/index.js::MODULE_CATALOG 定义');
    process.exit(1);
  }
  const workerRevMatch = workerSrc.match(/CURRENT_MODULE_CATALOG_REV\s*=\s*(\d+)/);
  if (!rustRevMatch || !workerRevMatch) {
    errors.push('缺少 BUILTIN_MODULE_CATALOG_REV 或 CURRENT_MODULE_CATALOG_REV 常量定义');
  } else if (rustRevMatch[1] !== workerRevMatch[1]) {
    errors.push(
      `目录修订号不一致: Rust BUILTIN_MODULE_CATALOG_REV=${rustRevMatch[1]} vs Worker CURRENT_MODULE_CATALOG_REV=${workerRevMatch[1]}`,
    );
  }

  const workerEntries = new Map();
  const workerUsageCodes = new Set();
  for (const m of catalogMatch[1].matchAll(/^\s*([a-z0-9_]+)\s*:\s*\{([^\r\n]+)\}/gm)) {
    const code = m[1];
    const body = m[2];
    const sinceM = body.match(/\bsince\s*:\s*(\d+)/);
    const kindM = body.match(/\bkind\s*:\s*'([a-z0-9_]+)'/);
    const parentM = body.match(/\bparent\s*:\s*'([a-z0-9_]+)'/);
    const coreModuleM = body.match(/\bcoreModule\s*:\s*'([a-z0-9_]+)'/);
    const primaryUsageOfM = body.match(/\bprimaryUsageOf\s*:\s*'([a-z0-9_]+)'/);
    const kind = kindM ? kindM[1] : 'module';
    if (kind === 'usage') workerUsageCodes.add(code);
    workerEntries.set(code, {
      since: sinceM ? Number.parseInt(sinceM[1], 10) : 1,
      kind,
      parent: parentM ? parentM[1] : null,
      coreModule: coreModuleM ? coreModuleM[1] : null,
      primaryUsageOf: primaryUsageOfM ? primaryUsageOfM[1] : null,
    });
  }

  // 4. 双向校验 Rust 白名单月活短码 vs Worker usage 项
  for (const code of rustFeatureSet) {
    if (!workerUsageCodes.has(code)) {
      errors.push(`Rust WHITELISTED_FEATURE_USAGE_CODES "${code}" 未在 Worker MODULE_CATALOG (kind='usage') 中登记`);
    }
  }
  for (const code of workerUsageCodes) {
    if (!rustFeatureSet.has(code)) {
      errors.push(`Worker MODULE_CATALOG usage 项 "${code}" 未在 crates/t3k-system/src/stats.rs 中登记`);
    }
  }

  // 5. Worker 内部拓扑自洽校验
  const workerRevNum = workerRevMatch ? Number.parseInt(workerRevMatch[1], 10) : 0;
  const workerCoreModuleCodes = new Set();
  for (const [code, meta] of workerEntries.entries()) {
    if (!meta.parent && meta.kind !== 'usage') {
      workerCoreModuleCodes.add(code);
    }
  }
  const seenPrimaryTargets = new Map();
  for (const [code, meta] of workerEntries.entries()) {
    if (workerRevNum > 0 && meta.since > workerRevNum) {
      errors.push(`Worker MODULE_CATALOG.${code}.since=${meta.since} 大于 CURRENT_MODULE_CATALOG_REV=${workerRevNum}`);
    }
    if (meta.kind === 'usage' && meta.parent) {
      errors.push(`Worker MODULE_CATALOG.${code} 为 usage 项，严禁设置 parent="${meta.parent}"`);
    }
    if (meta.coreModule && !workerCoreModuleCodes.has(meta.coreModule)) {
      errors.push(`Worker MODULE_CATALOG.${code}.coreModule="${meta.coreModule}" 未指向有效核心模块短码`);
    }
    if (meta.primaryUsageOf) {
      if (meta.kind !== 'usage') {
        errors.push(`Worker MODULE_CATALOG.${code}.primaryUsageOf 只能标注在 kind='usage' 项上`);
      }
      if (!workerCoreModuleCodes.has(meta.primaryUsageOf)) {
        errors.push(`Worker MODULE_CATALOG.${code}.primaryUsageOf="${meta.primaryUsageOf}" 未指向有效核心模块短码`);
      }
      if (meta.coreModule && meta.coreModule !== meta.primaryUsageOf) {
        errors.push(`Worker MODULE_CATALOG.${code} coreModule 与 primaryUsageOf 不一致`);
      }
      if (seenPrimaryTargets.has(meta.primaryUsageOf)) {
        errors.push(`核心模块 "${meta.primaryUsageOf}" 存在重复的 primaryUsageOf`);
      } else {
        seenPrimaryTargets.set(meta.primaryUsageOf, code);
      }
    }
  }

  if (rustFeatureSet.size === 0 || workerEntries.size === 0 || workerUsageCodes.size === 0) {
    errors.push(
      `[Fail-Closed] 模块洞察目录解析结果为空 (rust=${rustFeatureSet.size}, worker=${workerEntries.size}, workerUsage=${workerUsageCodes.size})，禁止空扫描放行`,
    );
  }

  if (errors.length > 0) {
    console.error(`[ERROR] 模块洞察目录单一事实源门禁检出 ${errors.length} 处失步:`);
    for (const e of errors) console.error(`  - ${e}`);
    process.exit(1);
  }

  console.log(
    `[OK] 模块洞察目录单一事实源门禁通过: rev=${rustRevMatch[1]}, usage白名单=${rustFeatureSet.size} 项双向对齐, Worker拓扑=${workerEntries.size} 项自洽`,
  );
}

main();
