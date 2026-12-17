/**
 * check-module-insights-sync.mjs — 全端内置模块与细粒度子功能统计目录单一事实源防遗漏门禁
 *
 * 自动校验：
 *   1. C++ MessageBridge.cpp::isCoreBuiltinPlugin 中的全部核心内置模块均已在
 *      UpdateChecker.cpp::kBuiltinModuleSpecs 中登记；
 *   2. WindowKitController.cpp::buildDefaultSettingsJson().features 与
 *      UpdateChecker.cpp::kWindowManagerSubmoduleSpecs 100% 双向一致；
 *   3. StatsManager.cpp::kWhitelistedFeatureUsageCodes 与
 *      UpdateChecker.cpp::kFeatureUsageInsightSpecs 100% 双向一致；
 *   4. C++ 短码全集与 infra/update-worker/src/index.js::MODULE_CATALOG 100% 双向一致；
 *   5. UpdateChecker.h::kBuiltinModuleCatalogRev 与 Worker::CURRENT_MODULE_CATALOG_REV 严格一致。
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
  for (const m of catalogMatch[1].matchAll(/^\s*([a-z0-9_]+)\s*:\s*\{/gm)) {
    workerCodes.add(m[1]);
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
    `[OK] 内置模块统计目录全端一致门禁通过 (共 ${cppIds.size} 个核心模块 + ${cppWmCodes.size} 个窗口管理子模块 + ${cppFeatureCodes.size} 个子功能月活 = ${cppCodes.size} 项, catalogRev=${cppRevMatch[1]})`
  );
}

main();
