/**
 * check-rpc-parity.mjs — Tools3000 第 15 重静态门禁：400/400 RPC 全量对账与占位返回拦截
 *
 * 强制守护 3 重不变量（零外部 npm 依赖，纯 ASCII 状态输出，0 Emoji）：
 *   1. 400/400 对账：`crates/` 非测试源码注册的 RPC 路由必须 100% 覆盖 `rpc_baseline_main.json` 全部 400 条生产方法，0 缺失；
 *   2. 0 重复路由冲突：除 `composition.rs` 中 `OcrHostModuleAdapter` 主动去重的 `translate.resolveTargetLang` 外，全仓 0 重复注册；
 *   3. 实装禁占位守卫：严禁 `crates/t3k-app/src/settings_compat_rpc.rs` 出现空数组或假零值占位返回字面量。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
const CRATES_ROOT = path.join(REPO_ROOT, 'crates');
const BASELINE_PATH = path.join(SCRIPT_DIR, 'rpc_baseline_main.json');
const COMPAT_RPC_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'settings_compat_rpc.rs');

const IGNORED_DIRS = new Set(['target', 'node_modules', '.git']);

// `composition.rs` 中 `OcrHostModuleAdapter` 显式按 `router.owner_of(m).is_none()` 过滤去重
const ADAPTER_DEDUP_ALLOWANCE = new Map([
  ['translate.resolveTargetLang', new Set(['crates/t3k-ocr/src/module.rs', 'crates/t3k-translate/src/module.rs'])],
]);

function walkRsFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (IGNORED_DIRS.has(entry.name)) continue;
      walkRsFiles(path.join(dir, entry.name), out);
    } else if (entry.name.endsWith('.rs')) {
      out.push(path.join(dir, entry.name));
    }
  }
  return out;
}

function toRelPosix(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
}

function stripCfgTestTail(src) {
  const idx = src.indexOf('#[cfg(test)]');
  return idx === -1 ? src : src.slice(0, idx);
}

function stripLineComments(src) {
  return src
    .split(/\r?\n/)
    .map((line) => {
      let inStr = false;
      for (let i = 0; i < line.length; i += 1) {
        const ch = line[i];
        if (ch === '"' && (i === 0 || line[i - 1] !== '\\')) {
          inStr = !inStr;
        } else if (!inStr && ch === '/' && line[i + 1] === '/') {
          return line.slice(0, i);
        }
      }
      return line;
    })
    .join('\n');
}

function collectRpcConstants(rsFiles) {
  const consts = new Map();
  const reConst = /(?:pub(?:\([^)]*\))?\s+)?const\s+(RPC_[A-Z0-9_]+)\s*:\s*&str\s*=\s*"([^"]+)"/g;
  for (const file of rsFiles) {
    const raw = fs.readFileSync(file, 'utf8');
    let m;
    while ((m = reConst.exec(raw)) !== null) {
      consts.set(m[1], m[2]);
    }
  }
  return consts;
}

function extractRegisteredRpcs(rsFiles, consts) {
  const owners = new Map(); // method -> Array<relFile>

  const record = (method, rel) => {
    if (!method || !method.includes('.')) return;
    if (method.startsWith('http://') || method.startsWith('https://')) return;
    if (!owners.has(method)) owners.set(method, []);
    owners.get(method).push(rel);
  };

  for (const file of rsFiles) {
    const rel = toRelPosix(file);
    const prod = stripLineComments(stripCfgTestTail(fs.readFileSync(file, 'utf8')));

    // 跳过特征路由器封装层本身（如 t3k-ipc/src/bridge.rs 与 OcrHostModuleAdapter）
    if (rel === 'crates/t3k-ipc/src/bridge.rs' || rel === 'crates/t3k-extension-sdk/src/rpc.rs') {
      continue;
    }

    // 1. router.register_fn(owner, "name" | RPC_CONST, ...)
    const reRegFn = /\.register_fn\s*\(\s*[^,]+,\s*(?:"([a-zA-Z0-9_.]+)"|(RPC_[A-Z0-9_]+))\s*,/g;
    let m;
    while ((m = reRegFn.exec(prod)) !== null) {
      const name = m[1] || consts.get(m[2]);
      record(name, rel);
    }

    // 2. register_host_fn("name" | RPC_CONST, ...)
    const reHostFn = /\.register_host_fn\s*\(\s*(?:"([a-zA-Z0-9_.]+)"|(RPC_[A-Z0-9_]+))\s*,/g;
    while ((m = reHostFn.exec(prod)) !== null) {
      const name = m[1] || consts.get(m[2]);
      record(name, rel);
    }

    // 3. register_domain_get_update(root, "get", "upd", ...)
    const reDomainPair = /register_domain_get_update\s*\(\s*[^,]+,\s*"([a-zA-Z0-9_.]+)"\s*,\s*"([a-zA-Z0-9_.]+)"/g;
    while ((m = reDomainPair.exec(prod)) !== null) {
      record(m[1], rel);
      record(m[2], rel);
    }

    // 4. `for method in [RPC_..., ...]`
    const reForArr = /for\s+[a-zA-Z_][a-zA-Z0-9_]*\s+in\s+\[([^\]]+)\]/g;
    while ((m = reForArr.exec(prod)) !== null) {
      const block = m[1];
      const endPos = m.index + m[0].length;
      const bodyWindow = prod.slice(endPos, endPos + 600);
      if (!/register_(?:host_)?fn\s*\(/.test(bodyWindow)) continue;
      const reStrOrConst = /"([a-zA-Z0-9_]+\.[a-zA-Z0-9_.]+)"|\b(RPC_[A-Z0-9_]+)\b/g;
      let tok;
      while ((tok = reStrOrConst.exec(block)) !== null) {
        const name = tok[1] || consts.get(tok[2]);
        record(name, rel);
      }
    }

    // 5. `for (method, ...) in [("rpc.name", ...), ...]`
    const reForTupleArr = /for\s+\(\s*[a-zA-Z_][a-zA-Z0-9_]*\s*,[^)]+\)\s+in\s+\[([\s\S]*?)\]\s*\{/g;
    while ((m = reForTupleArr.exec(prod)) !== null) {
      const block = m[1];
      const endPos = m.index + m[0].length;
      const bodyWindow = prod.slice(endPos, endPos + 700);
      if (!/register_(?:host_)?fn\s*\(/.test(bodyWindow)) continue;
      const reTupleFirst = /\(\s*"([a-zA-Z0-9_]+\.[a-zA-Z0-9_.]+)"/g;
      let tup;
      while ((tup = reTupleFirst.exec(block)) !== null) {
        record(tup[1], rel);
      }
    }
  }

  return owners;
}

function checkCompatPlaceholders(violations) {
  if (!fs.existsSync(COMPAT_RPC_PATH)) {
    violations.push('缺失 crates/t3k-app/src/settings_compat_rpc.rs');
    return;
  }
  const prod = stripCfgTestTail(fs.readFileSync(COMPAT_RPC_PATH, 'utf8'));
  const forbiddenStubs = [
    { name: 'drives 空数组占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"drives"\s*:\s*\[\s*\]\s*\}\s*\)\s*\)/ },
    { name: 'windows 空数组占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"windows"\s*:\s*\[\s*\]\s*\}\s*\)\s*\)/ },
    { name: 'monitors 空数组占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"monitors"\s*:\s*\[\s*\]\s*\}\s*\)\s*\)/ },
    { name: 'desktops 空数组占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"desktops"\s*:\s*\[\s*\]/ },
    { name: 'days 空数组占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"days"\s*:\s*\[\s*\]\s*\}\s*\)\s*\)/ },
    { name: 'conflicts 空数组占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"conflicts"\s*:\s*\[\s*\]\s*,\s*"totalBindings"\s*:\s*0\s*\}\s*\)\s*\)/ },
    { name: 'stats.getToday 假零值占位', re: /"keyCount"\s*:\s*0\s*,\s*"leftClicks"\s*:\s*0\s*,\s*"rightClicks"\s*:\s*0/ },
    { name: 'stats.getTotal 假零值占位', re: /"totalKeyPresses"\s*:\s*0\s*,\s*"totalClicks"\s*:\s*0/ },
    { name: 'stats.getKeyboardLockStates 假 false 占位', re: /"capsLock"\s*:\s*false\s*,\s*"numLock"\s*:\s*false\s*,\s*"scrollLock"\s*:\s*false/ },
    { name: 'windowManager.getRuntimeStats 假零值占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"managedWindows"\s*:\s*0\s*,\s*"activeProfiles"\s*:\s*0\s*\}\s*\)\s*\)/ },
    { name: 'capture.getInpaintModelStatus 硬编码未安装占位', re: /Ok\s*\(\s*json!\s*\(\s*\{\s*"installed"\s*:\s*false\s*,/ },
  ];
  for (const stub of forbiddenStubs) {
    if (stub.re.test(prod)) {
      violations.push(`[StubPlaceholder] settings_compat_rpc.rs 检测到禁止的占位返回模式: ${stub.name}`);
    }
  }
}

function main() {
  const t0 = Date.now();
  const violations = [];

  if (!fs.existsSync(BASELINE_PATH)) {
    console.error(`[ERROR] 缺失 RPC 基线文件: ${toRelPosix(BASELINE_PATH)}`);
    process.exit(1);
  }
  const baseline = JSON.parse(fs.readFileSync(BASELINE_PATH, 'utf8'));
  const expectedMethods = Array.isArray(baseline.methods) ? baseline.methods : [];
  if (expectedMethods.length !== 400) {
    violations.push(`[BaselineInvalid] rpc_baseline_main.json 方法数应为 400，实际为 ${expectedMethods.length}`);
  }

  const rsFiles = walkRsFiles(CRATES_ROOT);
  const consts = collectRpcConstants(rsFiles);
  const owners = extractRegisteredRpcs(rsFiles, consts);

  // 1. 校验 400/400 基线方法 0 缺失
  const missing = [];
  for (const m of expectedMethods) {
    if (!owners.has(m)) {
      missing.push(m);
    }
  }
  if (missing.length > 0) {
    violations.push(
      `[MissingBaselineRpc] 缺失 ${missing.length}/${expectedMethods.length} 条 main 基线 RPC: ${missing.slice(0, 20).join(', ')}${missing.length > 20 ? ' ...' : ''}`,
    );
  }

  // 2. 校验 0 重复路由冲突
  const duplicates = [];
  for (const [method, files] of owners.entries()) {
    if (files.length <= 1) continue;
    const allow = ADAPTER_DEDUP_ALLOWANCE.get(method);
    const uniqueFiles = new Set(files);
    if (allow && files.length === allow.size && [...uniqueFiles].every((f) => allow.has(f))) {
      continue;
    }
    duplicates.push(`${method} (${files.join(', ')})`);
  }
  if (duplicates.length > 0) {
    violations.push(`[DuplicateRpcRoute] 检测到 ${duplicates.length} 处重复 RPC 注册冲突: ${duplicates.join('; ')}`);
  }

  // 3. 校验 settings_compat_rpc.rs 禁占位
  checkCompatPlaceholders(violations);

  const elapsed = Date.now() - t0;
  if (violations.length > 0) {
    console.error(`[ERROR] RPC 400/400 对账与路由冲突门禁拦截 ${violations.length} 处问题 (${elapsed}ms):`);
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] RPC 400/400 对账门禁通过 (${elapsed}ms): 基线=${expectedMethods.length}/400全覆盖, 现网唯一路由=${owners.size}, 0冲突, 0占位返回`,
  );
}

main();
