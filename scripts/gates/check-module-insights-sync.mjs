/**
 * check-module-insights-sync.mjs — 全端内置模块、子功能与 Slot 4 偏好统计目录单一事实源防遗漏门禁
 *
 * 自动校验：
 *   1. C++ MessageBridge.cpp::isCoreBuiltinPlugin 中的全部核心内置模块均已在
 *      UpdateChecker.cpp::kBuiltinModuleSpecs 中登记；
 *   2. WindowKitController.cpp::buildDefaultSettingsJson().features 与
 *      UpdateChecker.cpp::kWindowManagerSubmoduleSpecs 100% 双向一致；
 *   3. StatsManager.cpp::kWhitelistedFeatureUsageCodes 与
 *      UpdateChecker.cpp::kFeatureUsageInsightSpecs 100% 双向一致；
 *   4. C++ 短码全集与 infra/update-worker/src/index.js::MODULE_CATALOG 100% 双向一致；
 *   5. UpdateChecker.h::kBuiltinModuleCatalogRev 与 Worker::CURRENT_MODULE_CATALOG_REV 严格一致；
 *   6. Worker::MODULE_CATALOG 的 coreModule / primaryUsageOf / since 内部拓扑约束自洽；
 *   7. PrefInsightPolicy.h 与 Worker Slot 4 (/v1/pref) 参数键及 ALLOWED_PREF_* 白名单 100% 对齐。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const ALIAS_TO_CANONICAL = new Map([
  ['dialog_enhancer', 'dialogenhancer'],
  ['remote', 'remote_boost'],
  ['textexpander', 'text_expander'],
  ['picasaviewer', 'picasa_viewer'],
  ['windowmanager', 'window_manager'],
  ['keyboardremapper', 'keyboard_remapper'],
  ['filelocksmith', 'file_locksmith'],
  ['quicklook', 'quick_look'],
  ['todo_list', 'todo'],
  ['todolist', 'todo'],
]);

function readUtf8(relPath) {
  return fs.readFileSync(path.join(REPO_ROOT, relPath), 'utf8');
}

function extractBraceBlock(source, signatureRegex) {
  const m = signatureRegex.exec(source);
  if (!m) {
    return null;
  }
  // 从函数名起始处跳过配对的 (...) 参数列表，再定位首个函数体 '{'（兼容 now = new Date() 等嵌套括号默认参数）
  const parenStart = source.indexOf('(', m.index);
  if (parenStart === -1) {
    return null;
  }
  let parenDepth = 0;
  let afterParen = -1;
  for (let i = parenStart; i < source.length; i++) {
    const ch = source[i];
    if (ch === '(') {
      parenDepth++;
    } else if (ch === ')') {
      parenDepth--;
      if (parenDepth === 0) {
        afterParen = i + 1;
        break;
      }
    }
  }
  if (afterParen === -1) {
    return null;
  }
  const openIdx = source.indexOf('{', afterParen);
  if (openIdx === -1) {
    return null;
  }
  let depth = 0;
  for (let i = openIdx; i < source.length; i++) {
    const ch = source[i];
    if (ch === '{') {
      depth++;
    } else if (ch === '}') {
      depth--;
      if (depth === 0) {
        return source.slice(openIdx + 1, i);
      }
    }
  }
  return null;
}

function extractWorkerStringSet(workerSrc, constName) {
  const rx = new RegExp(`export\\s+const\\s+${constName}\\s*=\\s*new\\s+Set\\(\\[([\\s\\S]*?)\\]\\);`);
  const m = workerSrc.match(rx);
  if (!m) {
    return null;
  }
  const values = new Set();
  for (const item of m[1].matchAll(/'([a-z0-9_-]+)'/g)) {
    values.add(item[1]);
  }
  return values;
}

function main() {
  const errors = [];

  // 1. Extract canonical builtin IDs from MessageBridge.cpp::isCoreBuiltinPlugin
  const bridgeSrc = readUtf8('src/core/ipc/MessageBridge.cpp');
  const bridgeMatch = bridgeSrc.match(/bool\s+isCoreBuiltinPlugin\s*\([^)]*\)\s*\{([\s\S]*?)\}/);
  if (!bridgeMatch) {
    console.error('[ERROR] 未找到 MessageBridge.cpp::isCoreBuiltinPlugin 定义');
    process.exit(1);
  }
  const bridgeIds = new Set();
  for (const m of bridgeMatch[1].matchAll(/id\s*==\s*"([a-z0-9_]+)"/g)) {
    const raw = m[1];
    bridgeIds.add(ALIAS_TO_CANONICAL.get(raw) || raw);
  }

  // 2. Extract {builtinId, shortcode} from UpdateChecker.cpp::kBuiltinModuleSpecs
  //    and {featureKey, shortcode} from UpdateChecker.cpp::kWindowManagerSubmoduleSpecs
  const updaterCpp = readUtf8('src/core/update/UpdateChecker.cpp');
  const specsMatch = updaterCpp.match(/kBuiltinModuleSpecs\s*=\s*\{\{([\s\S]*?)\}\};/);
  if (!specsMatch) {
    console.error('[ERROR] 未找到 UpdateChecker.cpp::kBuiltinModuleSpecs 定义');
    process.exit(1);
  }
  const cppIds = new Set();
  const cppCodes = new Set();
  for (const m of specsMatch[1].matchAll(/\{\s*"([a-z0-9_]+)"\s*,\s*"([a-z0-9_]+)"\s*\}/g)) {
    cppIds.add(m[1]);
    cppCodes.add(m[2]);
  }

  const wmSpecsMatch = updaterCpp.match(/kWindowManagerSubmoduleSpecs\s*=\s*\{\{([\s\S]*?)\}\};/);
  if (!wmSpecsMatch) {
    console.error('[ERROR] 未找到 UpdateChecker.cpp::kWindowManagerSubmoduleSpecs 定义');
    process.exit(1);
  }
  const cppWmKeys = new Set();
  const cppWmCodes = new Set();
  for (const m of wmSpecsMatch[1].matchAll(/\{\s*"([a-zA-Z0-9_]+)"\s*,\s*"([a-z0-9_]+)"\s*\}/g)) {
    cppWmKeys.add(m[1]);
    cppWmCodes.add(m[2]);
    cppCodes.add(m[2]);
  }

  // 2.2 Extract feature-usage shortcodes from UpdateChecker.cpp::kFeatureUsageInsightSpecs
  //     and StatsManager.cpp::kWhitelistedFeatureUsageCodes
  const featSpecsMatch = updaterCpp.match(/kFeatureUsageInsightSpecs\s*=\s*\{\{([\s\S]*?)\}\};/);
  if (!featSpecsMatch) {
    console.error('[ERROR] 未找到 UpdateChecker.cpp::kFeatureUsageInsightSpecs 定义');
    process.exit(1);
  }
  const cppFeatureCodes = new Set();
  for (const m of featSpecsMatch[1].matchAll(/\{\s*"([a-z0-9_]+)"\s*\}/g)) {
    cppFeatureCodes.add(m[1]);
    cppCodes.add(m[1]);
  }

  const statsCpp = readUtf8('src/core/stats/StatsManager.cpp');
  const statsFeatMatch = statsCpp.match(/kWhitelistedFeatureUsageCodes\s*=\s*\{([\s\S]*?)\};/);
  if (!statsFeatMatch) {
    console.error('[ERROR] 未找到 StatsManager.cpp::kWhitelistedFeatureUsageCodes 定义');
    process.exit(1);
  }
  const statsFeatureCodes = new Set();
  for (const m of statsFeatMatch[1].matchAll(/"([a-z0-9_]+)"/g)) {
    statsFeatureCodes.add(m[1]);
  }

  // 2.5 Extract WindowKit feature keys from WindowKitController.cpp::buildDefaultSettingsJson
  const wkSrc = readUtf8('src/core/ipc/WindowKitController.cpp');
  const wkFeatMatch = wkSrc.match(/buildDefaultSettingsJson\s*\([^)]*\)\s*\{[\s\S]*?\{"features",\s*\{([\s\S]*?)\}\}/);
  if (!wkFeatMatch) {
    console.error('[ERROR] 未找到 WindowKitController.cpp::buildDefaultSettingsJson 中的 features 清单');
    process.exit(1);
  }
  const wkFeatureKeys = new Set();
  for (const m of wkFeatMatch[1].matchAll(/\{\s*"([a-zA-Z0-9_]+)"\s*,/g)) {
    wkFeatureKeys.add(m[1]);
  }

  // 3. Extract catalog keys & rev from infra/update-worker/src/index.js
  const workerSrc = readUtf8('infra/update-worker/src/index.js');
  const catalogMatch = workerSrc.match(/export\s+const\s+MODULE_CATALOG\s*=\s*Object\.freeze\(\{([\s\S]*?)\}\);/);
  if (!catalogMatch) {
    console.error('[ERROR] 未找到 infra/update-worker/src/index.js::MODULE_CATALOG 定义');
    process.exit(1);
  }
  const workerCodes = new Set();
  const workerEntries = new Map();
  for (const m of catalogMatch[1].matchAll(/^\s*([a-z0-9_]+)\s*:\s*\{([^\r\n]+)\}/gm)) {
    const code = m[1];
    const body = m[2];
    workerCodes.add(code);
    const sinceM = body.match(/\bsince\s*:\s*(\d+)/);
    const kindM = body.match(/\bkind\s*:\s*'([a-z0-9_]+)'/);
    const parentM = body.match(/\bparent\s*:\s*'([a-z0-9_]+)'/);
    const coreModuleM = body.match(/\bcoreModule\s*:\s*'([a-z0-9_]+)'/);
    const primaryUsageOfM = body.match(/\bprimaryUsageOf\s*:\s*'([a-z0-9_]+)'/);
    workerEntries.set(code, {
      since: sinceM ? Number.parseInt(sinceM[1], 10) : 1,
      kind: kindM ? kindM[1] : 'module',
      parent: parentM ? parentM[1] : null,
      coreModule: coreModuleM ? coreModuleM[1] : null,
      primaryUsageOf: primaryUsageOfM ? primaryUsageOfM[1] : null,
    });
  }

  // 4. Compare kBuiltinModuleCatalogRev vs CURRENT_MODULE_CATALOG_REV
  const updaterH = readUtf8('src/core/update/UpdateChecker.h');
  const cppRevMatch = updaterH.match(/kBuiltinModuleCatalogRev\s*=\s*(\d+)/)
    || updaterH.match(/BuiltinModuleCatalogRev\s*=\s*(\d+)/);
  const workerRevMatch = workerSrc.match(/CURRENT_MODULE_CATALOG_REV\s*=\s*(\d+)/);
  if (!cppRevMatch || !workerRevMatch) {
    errors.push('缺少 kBuiltinModuleCatalogRev 或 CURRENT_MODULE_CATALOG_REV 常量定义');
  } else if (cppRevMatch[1] !== workerRevMatch[1]) {
    errors.push(`目录修订号不一致: C++ kBuiltinModuleCatalogRev=${cppRevMatch[1]} vs Worker CURRENT_MODULE_CATALOG_REV=${workerRevMatch[1]}`);
  }

  // 4.5 Verify Worker MODULE_CATALOG internal topology (since / coreModule / primaryUsageOf / parent)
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
      errors.push(`Worker MODULE_CATALOG.${code} 为 usage 项，严禁设置 parent="${meta.parent}"（应使用 coreModule 字段防止混入窗口子模块）`);
    }
    if (meta.coreModule && !workerCoreModuleCodes.has(meta.coreModule)) {
      errors.push(`Worker MODULE_CATALOG.${code}.coreModule="${meta.coreModule}" 未指向有效核心模块短码`);
    }
    if (meta.primaryUsageOf) {
      if (meta.kind !== 'usage') {
        errors.push(`Worker MODULE_CATALOG.${code}.primaryUsageOf="${meta.primaryUsageOf}" 只能标注在 kind='usage' 项上`);
      }
      if (!workerCoreModuleCodes.has(meta.primaryUsageOf)) {
        errors.push(`Worker MODULE_CATALOG.${code}.primaryUsageOf="${meta.primaryUsageOf}" 未指向有效核心模块短码`);
      }
      if (meta.coreModule && meta.coreModule !== meta.primaryUsageOf) {
        errors.push(`Worker MODULE_CATALOG.${code} 的 coreModule="${meta.coreModule}" 与 primaryUsageOf="${meta.primaryUsageOf}" 不一致`);
      }
      if (seenPrimaryTargets.has(meta.primaryUsageOf)) {
        errors.push(`核心模块 "${meta.primaryUsageOf}" 存在重复的 primaryUsageOf: "${seenPrimaryTargets.get(meta.primaryUsageOf)}" 与 "${code}"`);
      } else {
        seenPrimaryTargets.set(meta.primaryUsageOf, code);
      }
    }
  }

  // 5. Verify Slot 4 (/v1/pref) parameter keys & ALLOWED_PREF_* whitelists between PrefInsightPolicy.h and Worker
  const prefPolicyH = readUtf8('src/core/update/PrefInsightPolicy.h');
  const buildPrefBody = extractBraceBlock(prefPolicyH, /\bbuildPrefInsightPath\s*\(/);
  const extractPrefBody = extractBraceBlock(workerSrc, /export\s+function\s+extractPrefIncrements\s*\(/);
  if (!buildPrefBody) {
    errors.push('未找到 src/core/update/PrefInsightPolicy.h::buildPrefInsightPath 定义');
  } else if (!extractPrefBody) {
    errors.push('未找到 infra/update-worker/src/index.js::extractPrefIncrements 定义');
  } else {
    const cppPrefParams = new Set();
    for (const m of buildPrefBody.matchAll(/[?&]([a-z0-9_]+)=/g)) {
      cppPrefParams.add(m[1]);
    }
    const workerPrefParams = new Set();
    for (const m of extractPrefBody.matchAll(/searchParams\.get\(\s*'([a-z0-9_]+)'\s*\)/g)) {
      workerPrefParams.add(m[1]);
    }
    for (const key of cppPrefParams) {
      if (!workerPrefParams.has(key)) {
        errors.push(`C++ PrefInsightPolicy.h::buildPrefInsightPath 发送的 Slot 4 参数 "${key}" 未在 Worker extractPrefIncrements 中白名单接收`);
      }
    }
    for (const key of workerPrefParams) {
      if (!cppPrefParams.has(key)) {
        errors.push(`Worker extractPrefIncrements 期望的 Slot 4 参数 "${key}" 未在 C++ PrefInsightPolicy.h::buildPrefInsightPath 中构造发送`);
      }
    }
  }

  // 5.2 Compare kAllowedPrefTop20Regions + "other" <-> Worker ALLOWED_PREF_REGION
  const cppRegionsMatch = prefPolicyH.match(/kAllowedPrefTop20Regions\s*=\s*\{([\s\S]*?)\};/);
  const workerRegions = extractWorkerStringSet(workerSrc, 'ALLOWED_PREF_REGION');
  if (!cppRegionsMatch || !workerRegions) {
    errors.push('缺少 PrefInsightPolicy.h::kAllowedPrefTop20Regions 或 Worker ALLOWED_PREF_REGION 定义');
  } else {
    const cppRegions = new Set(['other']);
    for (const m of cppRegionsMatch[1].matchAll(/"([a-z0-9_-]+)"/g)) {
      cppRegions.add(m[1]);
    }
    for (const rg of cppRegions) {
      if (!workerRegions.has(rg)) {
        errors.push(`C++ kAllowedPrefTop20Regions 中的区域 "${rg}" 未在 Worker ALLOWED_PREF_REGION 中登记`);
      }
    }
    for (const rg of workerRegions) {
      if (!cppRegions.has(rg)) {
        errors.push(`Worker ALLOWED_PREF_REGION 中的区域 "${rg}" 未在 C++ kAllowedPrefTop20Regions 中登记`);
      }
    }
  }

  // 5.3 Verify every Worker ALLOWED_PREF_* enum value exists in PrefInsightPolicy.h
  const prefHeaderLiterals = new Set();
  for (const m of prefPolicyH.matchAll(/"([a-z0-9_-]+)"/g)) {
    prefHeaderLiterals.add(m[1]);
  }
  const workerPrefWhitelistNames = [
    'ALLOWED_PREF_SEARCH_HOME',
    'ALLOWED_PREF_CAPTURE_POST',
    'ALLOWED_PREF_CAPTURE_GRAN',
    'ALLOWED_PREF_WIN_S',
    'ALLOWED_PREF_TRANSLATE_MODE',
    'ALLOWED_PREF_SEARCH_MEM',
    'ALLOWED_PREF_SURFACE_MATERIAL',
  ];
  let prefWhitelistCount = 0;
  for (const constName of workerPrefWhitelistNames) {
    const values = extractWorkerStringSet(workerSrc, constName);
    if (!values || values.size === 0) {
      errors.push(`未找到 Worker 槽 4 白名单定义: ${constName}`);
      continue;
    }
    prefWhitelistCount++;
    for (const val of values) {
      if (!prefHeaderLiterals.has(val)) {
        errors.push(`Worker ${constName} 中的枚举值 "${val}" 未在 src/core/update/PrefInsightPolicy.h 中声明`);
      }
    }
  }

  // Check bridgeIds <-> cppIds
  for (const id of bridgeIds) {
    if (!cppIds.has(id)) {
      errors.push(`新增内置模块 "${id}" 尚未登记到 src/core/update/UpdateChecker.cpp::kBuiltinModuleSpecs`);
    }
  }
  for (const id of cppIds) {
    if (!bridgeIds.has(id)) {
      errors.push(`kBuiltinModuleSpecs 中的 "${id}" 未在 MessageBridge.cpp::isCoreBuiltinPlugin 中声明`);
    }
  }

  // Check wkFeatureKeys <-> cppWmKeys
  for (const fk of wkFeatureKeys) {
    if (!cppWmKeys.has(fk)) {
      errors.push(`新增窗口管理子功能 "${fk}" 尚未登记到 UpdateChecker.cpp::kWindowManagerSubmoduleSpecs`);
    }
  }
  for (const fk of cppWmKeys) {
    if (!wkFeatureKeys.has(fk)) {
      errors.push(`kWindowManagerSubmoduleSpecs 中的 "${fk}" 未在 WindowKitController.cpp::buildDefaultSettingsJson().features 中声明`);
    }
  }

  // Check statsFeatureCodes <-> cppFeatureCodes
  for (const fc of statsFeatureCodes) {
    if (!cppFeatureCodes.has(fc)) {
      errors.push(`StatsManager 子功能短码 "${fc}" 尚未登记到 UpdateChecker.cpp::kFeatureUsageInsightSpecs`);
    }
  }
  for (const fc of cppFeatureCodes) {
    if (!statsFeatureCodes.has(fc)) {
      errors.push(`kFeatureUsageInsightSpecs 中的 "${fc}" 未在 StatsManager.cpp::kWhitelistedFeatureUsageCodes 中声明`);
    }
  }

  // Check cppCodes <-> workerCodes
  for (const code of cppCodes) {
    if (!workerCodes.has(code)) {
      errors.push(`C++ 模块短码 "${code}" 尚未登记到 infra/update-worker/src/index.js::MODULE_CATALOG`);
    }
  }
  for (const code of workerCodes) {
    if (!cppCodes.has(code)) {
      errors.push(`Worker MODULE_CATALOG 中的短码 "${code}" 在 C++ 模块目录中不存在`);
    }
  }

  if (errors.length > 0) {
    console.error('[ERROR] 内置模块脱钩统计目录三端一致性门禁未通过:');
    for (const err of errors) {
      console.error(`  - ${err}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] 内置模块与偏好统计目录全端一致门禁通过 (共 ${cppIds.size} 个核心模块 + ${cppWmCodes.size} 个窗口管理子模块 + ${cppFeatureCodes.size} 个子功能月活 = ${cppCodes.size} 项, catalogRev=${cppRevMatch[1]}, Slot4 白名单=${prefWhitelistCount + 1} 维)`
  );
}

main();
