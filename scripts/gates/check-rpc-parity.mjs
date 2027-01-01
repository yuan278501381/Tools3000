/**
 * check-rpc-parity.mjs — Tools3000 第 15 重静态门禁：400/400 RPC 全量对账与占位返回拦截
 *
 * 强制守护 5 重不变量（零外部 npm 依赖，纯 ASCII 状态输出，0 Emoji）：
 *   1. 400/400 对账：`crates/` 非测试源码注册的 RPC 路由必须 100% 覆盖 `rpc_baseline_main.json` 全部 400 条生产方法，0 缺失；
 *   2. 0 重复路由冲突：除 `composition.rs` 中 `OcrHostModuleAdapter` 主动去重的 `translate.resolveTargetLang` 外，全仓 0 重复注册；
 *   3. 实装禁占位守卫：严禁 `crates/t3k-app/src/settings_compat_rpc.rs` 出现空数组或假零值占位返回字面量；
 *   4. 复合 RPC 对账 (`[CompositeRpcParity]`): 校验 `capture.pinGroupControl` 前后端动作键与 13 键响应契约、`capture_rpc -> OverlayHost` 动作无漏接、以及 `tray.action` / `window.execAction` / `capture.upsertRegionHistory` 成功态真实透传；
 *   5. 契约同步与持久化守卫 (`[ContractSyncAndPersistenceParity]`): 校验 `ConfigDomainSyncBridge::start` / `PersistedConfigManager::{replace_root,remove}`、`ShellDialog` 统一适配、`hotkey.reconcile -> hotkey.getAll`、`ocr` VLM 密钥 DPAPI 禁明文回传与落盘、禁止 `/clipboard` 整根覆写与 `/quicklook` 主路径收敛，并严格隔离 `#[cfg(test)]` 与独立测试文件。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
const CRATES_ROOT = path.join(REPO_ROOT, 'crates');
const BASELINE_PATH = path.join(SCRIPT_DIR, 'rpc_baseline_main.json');
const COMPAT_RPC_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'settings_compat_rpc.rs');
const CAPTURE_RPC_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'rpc_domains', 'capture_rpc.rs');
const IPC_DISPATCH_PATH = path.join(REPO_ROOT, 'crates', 't3k-overlay-host', 'src', 'ipc_dispatch.rs');
const TRAY_BRIDGE_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'clipboard_ui_bridge', 'mod.rs');
const COMPOSITION_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'composition.rs');
const TRAY_VIEW_PATH = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'tray_view.rs');
const CAPTURE_VIEW_PATH = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_media', 'capture.rs');
const RUNTIME_WIRING_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'runtime_wiring.rs');
const RUNTIME_WIRING_SYNC_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'runtime_wiring_sync.rs');
const PERSISTENCE_PATH = path.join(REPO_ROOT, 'crates', 't3k-config', 'src', 'persistence.rs');
const RPC_DOMAINS_MOD_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'rpc_domains', 'mod.rs');
const HOTKEYS_VIEW_PATH = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_system', 'hotkeys.rs');
const ASYNC_DRAIN_VIEW_PATH = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_view', 'async_drain.rs');
const OCR_RPC_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'rpc_domains', 'ocr_rpc.rs');
const VLM_OCR_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'translate_gateway', 'vlm_ocr.rs');
const CLIPBOARD_BRIDGE_DIR = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'clipboard_ui_bridge');
const COMPLIANCE_GUARD_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'compliance_guard.rs');
const QUICKLOOK_RPC_PATH = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'rpc_domains', 'quicklook_rpc.rs');

const IGNORED_DIRS = new Set(['target', 'node_modules', '.git', 'tests']);

// `composition.rs` 中 `OcrHostModuleAdapter` 显式按 `router.owner_of(m).is_none()` 过滤去重
const ADAPTER_DEDUP_ALLOWANCE = new Map([
  ['translate.resolveTargetLang', new Set(['crates/t3k-ocr/src/module.rs', 'crates/t3k-translate/src/module.rs'])],
]);

function isStandaloneTestRsName(name) {
  return name === 'tests.rs' || name.endsWith('_tests.rs');
}

function walkRsFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (IGNORED_DIRS.has(entry.name)) continue;
      walkRsFiles(path.join(dir, entry.name), out);
    } else if (entry.name.endsWith('.rs') && !isStandaloneTestRsName(entry.name)) {
      out.push(path.join(dir, entry.name));
    }
  }
  return out;
}

function toRelPosix(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
}

function stripCfgTestTail(src) {
  let out = '';
  let i = 0;
  const n = src.length;

  const skipStringOrCharOrComment = (pos) => {
    const c = src[pos];
    if (c === '/' && src[pos + 1] === '/') {
      let p = pos + 2;
      while (p < n && src[p] !== '\n') p += 1;
      return p;
    }
    if (c === '/' && src[pos + 1] === '*') {
      let depth = 1;
      let p = pos + 2;
      while (p < n && depth > 0) {
        if (src[p] === '/' && src[p + 1] === '*') { depth += 1; p += 2; continue; }
        if (src[p] === '*' && src[p + 1] === '/') { depth -= 1; p += 2; continue; }
        p += 1;
      }
      return p;
    }
    if ((c === 'r' || (c === 'b' && src[pos + 1] === 'r')) && (pos === 0 || !/[A-Za-z0-9_]/.test(src[pos - 1]))) {
      let p = c === 'b' ? pos + 2 : pos + 1;
      let hashes = 0;
      while (src[p] === '#') { hashes += 1; p += 1; }
      if (src[p] === '"') {
        p += 1;
        while (p < n) {
          if (src[p] === '"') {
            let h = 0;
            while (h < hashes && src[p + 1 + h] === '#') h += 1;
            if (h === hashes) return p + 1 + h;
          }
          p += 1;
        }
        return n;
      }
    }
    if (c === '"') {
      let p = pos + 1;
      while (p < n) {
        if (src[p] === '\\' && p + 1 < n) { p += 2; continue; }
        if (src[p] === '"') return p + 1;
        p += 1;
      }
      return n;
    }
    if (c === '\'') {
      if (src[pos + 1] === '\\') {
        let p = pos + 2;
        while (p < n && src[p] !== '\'' && src[p] !== '\n') p += 1;
        if (src[p] === '\'') return p + 1;
      } else if (pos + 2 < n && src[pos + 2] === '\'' && src[pos + 1] !== '\n') {
        return pos + 3;
      }
      return pos + 1;
    }
    return pos;
  };

  const skipWsAndComments = (pos) => {
    let p = pos;
    while (p < n) {
      if (/\s/.test(src[p])) { p += 1; continue; }
      if (src[p] === '/' && (src[p + 1] === '/' || src[p + 1] === '*')) {
        p = skipStringOrCharOrComment(p);
        continue;
      }
      break;
    }
    return p;
  };

  const skipBracketGroup = (pos, openCh, closeCh) => {
    let p = pos + 1;
    let depth = 1;
    while (p < n && depth > 0) {
      const next = skipStringOrCharOrComment(p);
      if (next !== p) { p = next; continue; }
      if (src[p] === openCh) depth += 1;
      else if (src[p] === closeCh) depth -= 1;
      p += 1;
    }
    return p;
  };

  const cfgTestRe = /^#\[\s*cfg\s*\(\s*test\s*\)\s*\]/;
  while (i < n) {
    const next = skipStringOrCharOrComment(i);
    if (next !== i) {
      out += src.slice(i, next);
      i = next;
      continue;
    }
    if (src[i] === '#' && src[i + 1] === '[') {
      const m = cfgTestRe.exec(src.slice(i, Math.min(n, i + 40)));
      if (m) {
        const attrStart = i;
        let p = i + m[0].length;
        while (p < n) {
          p = skipWsAndComments(p);
          if (src[p] === '#' && src[p + 1] === '[') {
            p = skipBracketGroup(p + 1, '[', ']');
            continue;
          }
          break;
        }
        const headWordMatch = /^[A-Za-z_][A-Za-z0-9_]*/.exec(src.slice(p, Math.min(n, p + 32)));
        const headWord = headWordMatch ? headWordMatch[0] : '';
        const isItem = /^(?:pub|async|unsafe|const|fn|mod|impl|struct|enum|trait|type|use|static|extern|macro_rules)$/.test(headWord);
        let parenDepth = 0;
        let bracketDepth = 0;
        let endPos = p;
        let finished = false;
        while (endPos < n && !finished) {
          const skip = skipStringOrCharOrComment(endPos);
          if (skip !== endPos) { endPos = skip; continue; }
          const ch = src[endPos];
          if (ch === '(') { parenDepth += 1; endPos += 1; continue; }
          if (ch === ')') { if (parenDepth > 0) parenDepth -= 1; endPos += 1; continue; }
          if (ch === '[') { bracketDepth += 1; endPos += 1; continue; }
          if (ch === ']') { if (bracketDepth > 0) bracketDepth -= 1; endPos += 1; continue; }
          if (parenDepth === 0 && bracketDepth === 0) {
            if (ch === '{') { endPos = skipBracketGroup(endPos, '{', '}'); finished = true; continue; }
            if (ch === ';') { endPos += 1; finished = true; continue; }
            if (!isItem && ch === ',') { endPos += 1; finished = true; continue; }
          }
          endPos += 1;
        }
        for (let k = attrStart; k < endPos; k += 1) {
          if (src[k] === '\n') out += '\n';
        }
        i = endPos;
        continue;
      }
    }
    out += src[i];
    i += 1;
  }
  return out;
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

function readProdRustSource(absPath, violations, label) {
  if (!fs.existsSync(absPath)) {
    violations.push(`[Fail-Closed] 缺失复合 RPC 对账文件: ${toRelPosix(absPath)} (${label})`);
    return '';
  }
  const raw = fs.readFileSync(absPath, 'utf8');
  return stripLineComments(stripCfgTestTail(raw));
}

function extractBalancedBlock(src, openIdx, openCh, closeCh) {
  if (openIdx < 0 || openIdx >= src.length || src[openIdx] !== openCh) return '';
  let depth = 0;
  let inStr = false;
  for (let i = openIdx; i < src.length; i += 1) {
    const ch = src[i];
    if (ch === '"' && (i === 0 || src[i - 1] !== '\\')) {
      inStr = !inStr;
      continue;
    }
    if (inStr) continue;
    if (ch === openCh) depth += 1;
    else if (ch === closeCh) {
      depth -= 1;
      if (depth === 0) return src.slice(openIdx, i + 1);
    }
  }
  return '';
}

function extractRegisterHostFnBody(src, methodName) {
  const re = new RegExp(`register_host_fn\\s*\\(\\s*"${methodName.replace(/\./g, '\\.')}"\\s*,`);
  const m = re.exec(src);
  if (!m) return '';
  const openParen = src.lastIndexOf('(', m.index + 'register_host_fn'.length + 4);
  if (openParen === -1) return '';
  return extractBalancedBlock(src, openParen, '(', ')');
}

function extractTopLevelJsonKeys(jsonMacroBody) {
  // jsonMacroBody starts with '{' and ends with '}'
  const keys = [];
  let depth = 0;
  let inStr = false;
  for (let i = 0; i < jsonMacroBody.length; i += 1) {
    const ch = jsonMacroBody[i];
    if (ch === '"' && (i === 0 || jsonMacroBody[i - 1] !== '\\')) {
      if (!inStr && depth === 1) {
        let end = i + 1;
        while (end < jsonMacroBody.length) {
          if (jsonMacroBody[end] === '"' && jsonMacroBody[end - 1] !== '\\') break;
          end += 1;
        }
        const key = jsonMacroBody.slice(i + 1, end);
        let j = end + 1;
        while (j < jsonMacroBody.length && /\s/.test(jsonMacroBody[j])) j += 1;
        if (jsonMacroBody[j] === ':') {
          let vIdx = j + 1;
          while (vIdx < jsonMacroBody.length && /\s/.test(jsonMacroBody[vIdx])) vIdx += 1;
          const strValMatch = jsonMacroBody.slice(vIdx).match(/^"([^"]+)"/);
          keys.push({ key, strVal: strValMatch ? strValMatch[1] : null });
        }
        i = end;
        continue;
      }
      inStr = !inStr;
      continue;
    }
    if (inStr) continue;
    if (ch === '{' || ch === '[' || ch === '(') depth += 1;
    else if (ch === '}' || ch === ']' || ch === ')') depth -= 1;
  }
  return keys;
}

function collectPinGroupCallerKeys(src, keysOut) {
  const reCall = /(?:capture\.pinGroupControl|send_pin_group_control|dispatch_pin_group_control_rpc)/g;
  let m;
  while ((m = reCall.exec(src)) !== null) {
    const win = src.slice(m.index, m.index + 320);
    const jMatch = /json!\s*\(\s*\{/.exec(win);
    if (!jMatch) continue;
    const braceStart = m.index + jMatch.index + jMatch[0].length - 1;
    const objBlock = extractBalancedBlock(src, braceStart, '{', '}');
    if (!objBlock) continue;
    for (const entry of extractTopLevelJsonKeys(objBlock)) {
      if (entry.key === 'action' && entry.strVal) {
        keysOut.add(`action:${entry.strVal}`);
      } else {
        keysOut.add(entry.key);
      }
    }
  }
}

function checkCompositeRpcParity(violations) {
  const compatProd = readProdRustSource(COMPAT_RPC_PATH, violations, 'settings_compat_rpc');
  const captureRpcProd = readProdRustSource(CAPTURE_RPC_PATH, violations, 'capture_rpc');
  const ipcDispatchProd = readProdRustSource(IPC_DISPATCH_PATH, violations, 'ipc_dispatch');
  const trayBridgeProd = readProdRustSource(TRAY_BRIDGE_PATH, violations, 'clipboard_ui_bridge');
  const compositionProd = readProdRustSource(COMPOSITION_PATH, violations, 'composition');
  const trayViewProd = readProdRustSource(TRAY_VIEW_PATH, violations, 'tray_view');
  const captureViewProd = readProdRustSource(CAPTURE_VIEW_PATH, violations, 'settings_media/capture');

  if (
    !compatProd ||
    !captureRpcProd ||
    !ipcDispatchProd ||
    !trayBridgeProd ||
    !compositionProd ||
    !trayViewProd ||
    !captureViewProd
  ) {
    return { checkedPinKeys: 0, checkedOverlayActions: 0 };
  }

  // 4a. 前端 (tray_view.rs / settings_media/capture.rs) + composition.rs 发送的 capture.pinGroupControl 动作键
  const trayKeys = new Set();
  const captureViewKeys = new Set();
  const compKeys = new Set();
  collectPinGroupCallerKeys(trayViewProd, trayKeys);
  collectPinGroupCallerKeys(captureViewProd, captureViewKeys);
  collectPinGroupCallerKeys(compositionProd, compKeys);
  const frontendPinKeys = new Set([...trayKeys, ...captureViewKeys, ...compKeys]);

  if (trayKeys.size < 5 || captureViewKeys.size < 3 || !compKeys.has('action:status')) {
    violations.push(
      `[CompositeRpcParity][Fail-Closed] capture.pinGroupControl 前端动作键扫描异常 (tray=${trayKeys.size}, captureView=${captureViewKeys.size}, comp=${compKeys.size})`,
    );
  }

  const compatPinBody = extractRegisterHostFnBody(compatProd, 'capture.pinGroupControl');
  if (compatPinBody.length < 100) {
    violations.push('[CompositeRpcParity][Fail-Closed] settings_compat_rpc.rs 中未找到 capture.pinGroupControl 处理体');
  }

  // 若 compatPinBody 调用了同文件辅助函数，合并被引用辅助函数体以防误报
  let compatPinScope = compatPinBody;
  for (const fnMatch of compatPinBody.matchAll(/\b([a-z_][a-z0-9_]*)\s*\(/g)) {
    const fnName = fnMatch[1];
    const defRe = new RegExp(`(?:pub(?:\\([^)]*\\))?\\s+)?fn\\s+${fnName}\\b[^{]*\\{`);
    const defM = defRe.exec(compatProd);
    if (defM) {
      const braceIdx = compatProd.indexOf('{', defM.index);
      const helperBody = extractBalancedBlock(compatProd, braceIdx, '{', '}');
      if (helperBody) compatPinScope += '\n' + helperBody;
    }
  }

  const ipcPinMatch = /\("capture"\s*,\s*"pinGroupControl"\)\s*(?:\|\s*\(_\s*,\s*"capture\.pinGroupControl"\)\s*)?=>\s*\{/.exec(ipcDispatchProd);
  const ipcPinBody = ipcPinMatch
    ? extractBalancedBlock(ipcDispatchProd, ipcPinMatch.index + ipcPinMatch[0].length - 1, '{', '}')
    : '';
  if (ipcPinBody.length < 50) {
    violations.push('[CompositeRpcParity][Fail-Closed] ipc_dispatch.rs 中未找到 ("capture", "pinGroupControl") 分发体');
  }

  for (const key of frontendPinKeys) {
    if (key.startsWith('action:')) {
      const actVal = key.slice('action:'.length);
      if (compatPinScope && !new RegExp(`"${actVal}"`).test(compatPinScope)) {
        violations.push(
          `[CompositeRpcParity] settings_compat_rpc.rs capture.pinGroupControl 缺失前端只读动作 action="${actVal}" 处理`,
        );
      }
      if (ipcPinBody && !new RegExp(`"${actVal}"`).test(ipcPinBody)) {
        violations.push(
          `[CompositeRpcParity] ipc_dispatch.rs ("capture", "pinGroupControl") 缺失前端动作 action="${actVal}" 识别处理`,
        );
      }
      continue;
    }
    const keyRe = new RegExp(`"${key}"`);
    if (compatPinScope && !keyRe.test(compatPinScope)) {
      violations.push(
        `[CompositeRpcParity] settings_compat_rpc.rs capture.pinGroupControl 未处理前端请求键 "${key}"`,
      );
    }
    if (ipcPinBody && !keyRe.test(ipcPinBody)) {
      violations.push(
        `[CompositeRpcParity] ipc_dispatch.rs ("capture", "pinGroupControl") 未处理前端请求键 "${key}"`,
      );
    }
  }

  // 4b. settings_compat_rpc.rs capture.pinGroupControl 响应体 13 键完整校验
  if (compatPinScope) {
    const requiredTopKeys = [
      'success',
      'totalCount',
      'ungroupedCount',
      'activeFilter',
      'allHidden',
      'nextAvailableGroupId',
      'maxGroupId',
      'groups',
      'catalog',
      'palettePresets',
    ];
    for (const rk of requiredTopKeys) {
      if (!new RegExp(`"${rk}"\\s*:`).test(compatPinScope)) {
        violations.push(
          `[CompositeRpcParity] settings_compat_rpc.rs capture.pinGroupControl 响应缺失必须字段 "${rk}"`,
        );
      }
    }
    const requiredItemKeys = ['id', 'count', 'shortLabel', 'fullLabel', 'colorHex', 'hasCustomization'];
    for (const ik of requiredItemKeys) {
      if (!new RegExp(`"${ik}"\\s*:`).test(compatPinScope)) {
        violations.push(
          `[CompositeRpcParity] settings_compat_rpc.rs capture.pinGroupControl 分组条目缺失必须字段 "${ik}"`,
        );
      }
    }
  }

  // 4c. capture_rpc.rs 发往 OverlayHost 的全部 ("capture", "<action>") 必须在 ipc_dispatch.rs 显式命中
  const emittedCaptureActions = new Set();
  const reNotifyCapture = /notify_resident\s*\([^;]*?ResidentRole::OverlayHost\s*,\s*"capture"\s*,\s*"([a-zA-Z0-9_]+)"/gs;
  let nm;
  while ((nm = reNotifyCapture.exec(captureRpcProd)) !== null) {
    emittedCaptureActions.add(nm[1]);
  }
  const reLoopCapture = /for\s*\(\s*[^,]+,\s*[^,]+,\s*([a-zA-Z_][a-zA-Z0-9_]*)\s*\)\s*in\s*\[([\s\S]*?)\]\s*\{/g;
  while ((nm = reLoopCapture.exec(captureRpcProd)) !== null) {
    const varName = nm[1];
    const table = nm[2];
    const braceStart = nm.index + nm[0].length - 1;
    const loopBody = extractBalancedBlock(captureRpcProd, braceStart, '{', '}');
    if (!new RegExp(`ResidentRole::OverlayHost\\s*,\\s*"capture"\\s*,\\s*${varName}\\b`).test(loopBody)) continue;
    for (const row of table.matchAll(/\(\s*"[^"]+"\s*,\s*"[^"]+"\s*,\s*"([a-zA-Z0-9_]+)"\s*\)/g)) {
      emittedCaptureActions.add(row[1]);
    }
  }
  const reEnvCapture = /HostEnvelope::cmd\s*\(\s*"capture"\s*,\s*"([a-zA-Z0-9_]+)"/g;
  while ((nm = reEnvCapture.exec(captureRpcProd)) !== null) {
    emittedCaptureActions.add(nm[1]);
  }

  const handledCaptureActions = new Set();
  const reIpcArm = /\(\s*"capture"\s*,\s*([^)]+)\)/g;
  while ((nm = reIpcArm.exec(ipcDispatchProd)) !== null) {
    for (const lit of nm[1].matchAll(/"([a-zA-Z0-9_]+)"/g)) {
      handledCaptureActions.add(lit[1]);
    }
  }

  if (emittedCaptureActions.size < 10 || handledCaptureActions.size < 10) {
    violations.push(
      `[CompositeRpcParity][Fail-Closed] capture->OverlayHost 扫描异常 (emitted=${emittedCaptureActions.size}, handled=${handledCaptureActions.size})`,
    );
  }
  for (const act of emittedCaptureActions) {
    if (!handledCaptureActions.has(act)) {
      violations.push(
        `[CompositeRpcParity] capture_rpc.rs 发往 OverlayHost 的 ("capture", "${act}") 在 ipc_dispatch.rs 中缺失路由（将落入未知丢弃）`,
      );
    }
  }

  // 4d. tray.action / window.execAction 必须显式返回 "success"，且 capture.upsertRegionHistory 禁止在 !resp.ok 分支伪报 "success": true
  const trayFnMatch = /\bfn\s+execute_tray_or_panel_action\b[^{]*\{/.exec(trayBridgeProd);
  const trayFnBody = trayFnMatch
    ? extractBalancedBlock(trayBridgeProd, trayFnMatch.index + trayFnMatch[0].length - 1, '{', '}')
    : '';
  if (!trayFnBody) {
    violations.push('[CompositeRpcParity][Fail-Closed] clipboard_ui_bridge/mod.rs 未找到 execute_tray_or_panel_action');
  } else if (!/"success"\s*:/.test(trayFnBody)) {
    violations.push('[CompositeRpcParity] tray.action (execute_tray_or_panel_action) 返回体必须显式包含 "success" 字段');
  }

  const winExecBody = extractRegisterHostFnBody(compositionProd, 'window.execAction');
  if (!winExecBody) {
    violations.push('[CompositeRpcParity][Fail-Closed] composition.rs 未找到 window.execAction');
  } else if (!/"success"\s*:/.test(winExecBody)) {
    violations.push('[CompositeRpcParity] window.execAction (composition.rs) 返回体必须显式包含 "success" 字段');
  }

  const upsertBody = extractRegisterHostFnBody(captureRpcProd, 'capture.upsertRegionHistory');
  if (!upsertBody) {
    violations.push('[CompositeRpcParity][Fail-Closed] capture_rpc.rs 未找到 capture.upsertRegionHistory');
  } else {
    const elseMatch = /\belse\s*\{/.exec(upsertBody);
    const elseBlock = elseMatch
      ? extractBalancedBlock(upsertBody, elseMatch.index + elseMatch[0].length - 1, '{', '}')
      : '';
    if (elseBlock && /"success"\s*:\s*true\b/.test(elseBlock)) {
      violations.push(
        '[CompositeRpcParity] capture.upsertRegionHistory 在 !resp.ok 分支严禁伪报 "success": true',
      );
    }
  }

  return {
    checkedPinKeys: frontendPinKeys.size,
    checkedOverlayActions: emittedCaptureActions.size,
  };
}

function checkContractSyncAndPersistenceParity(violations) {
  const compositionProd = readProdRustSource(COMPOSITION_PATH, violations, 'composition');
  const wiringProd = readProdRustSource(RUNTIME_WIRING_PATH, violations, 'runtime_wiring');
  const wiringSyncProd = readProdRustSource(RUNTIME_WIRING_SYNC_PATH, violations, 'runtime_wiring_sync');
  const persistenceProd = readProdRustSource(PERSISTENCE_PATH, violations, 'persistence');
  const rpcModProd = readProdRustSource(RPC_DOMAINS_MOD_PATH, violations, 'rpc_domains/mod');
  const hotkeysProd = readProdRustSource(HOTKEYS_VIEW_PATH, violations, 'settings_system/hotkeys');
  const asyncDrainProd = readProdRustSource(ASYNC_DRAIN_VIEW_PATH, violations, 'settings_view/async_drain');
  const ocrRpcProd = readProdRustSource(OCR_RPC_PATH, violations, 'ocr_rpc');
  const vlmOcrProd = readProdRustSource(VLM_OCR_PATH, violations, 'vlm_ocr');
  const complianceProd = readProdRustSource(COMPLIANCE_GUARD_PATH, violations, 'compliance_guard');
  const quicklookRpcProd = readProdRustSource(QUICKLOOK_RPC_PATH, violations, 'quicklook_rpc');

  let checkedInvariants = 0;

  // 5a. ConfigDomainSyncBridge::start 与 PersistedConfigManager::{replace_root, remove}
  checkedInvariants += 1;
  const compositionWiresSync =
    /attach_foundation_sync_bridges\s*\(\s*&domain_sync/.test(compositionProd) ||
    /domain_sync\.start\s*\(/.test(compositionProd);
  if (compositionProd && !compositionWiresSync) {
    violations.push(
      '[ContractSyncAndPersistenceParity] composition.rs 必须接入 ConfigDomainSyncBridge::start / attach_foundation_sync_bridges，严禁退化为未启动空壳',
    );
  }
  if (wiringSyncProd && !/domain_sync\.start\s*\(/.test(wiringSyncProd)) {
    violations.push(
      '[ContractSyncAndPersistenceParity] runtime_wiring_sync.rs 必须实际调用 domain_sync.start(...)',
    );
  }
  if (persistenceProd && (!/\bpub\s+fn\s+replace_root\b/.test(persistenceProd) || !/\bpub\s+fn\s+remove\b/.test(persistenceProd))) {
    violations.push(
      '[ContractSyncAndPersistenceParity] crates/t3k-config/src/persistence.rs 必须暴露 PersistedConfigManager::{replace_root, remove}',
    );
  }
  if (wiringProd && (!/mgr_sync\.replace_root\s*\(/.test(wiringProd) || !/mgr_sync\.remove\s*\(/.test(wiringProd))) {
    violations.push(
      '[ContractSyncAndPersistenceParity] runtime_wiring.rs config_store.on_change 必须对 "*" 调用 replace_root 并对删键调用 remove()',
    );
  }

  // 5b. ShellDialog 统一适配 (normalize_shell_dialog_job_and_result 覆盖 "success" 与 selectedPath/path)
  checkedInvariants += 1;
  const shellNormMatch = /\bfn\s+normalize_shell_dialog_job_and_result\b[^{]*\{/.exec(rpcModProd);
  const shellNormBody = shellNormMatch
    ? extractBalancedBlock(rpcModProd, shellNormMatch.index + shellNormMatch[0].length - 1, '{', '}')
    : '';
  if (!shellNormBody) {
    violations.push(
      '[ContractSyncAndPersistenceParity][Fail-Closed] rpc_domains/mod.rs 缺失 normalize_shell_dialog_job_and_result',
    );
  } else {
    for (const reqKey of ['"success"', '"selectedPath"', '"path"']) {
      if (!shellNormBody.includes(reqKey)) {
        violations.push(
          `[ContractSyncAndPersistenceParity] normalize_shell_dialog_job_and_result 缺失 ${reqKey} 规范化字段`,
        );
      }
    }
    if (!/WorkerMode::ShellDialog[\s\S]{0,600}normalize_shell_dialog_job_and_result/.test(rpcModProd)) {
      violations.push(
        '[ContractSyncAndPersistenceParity] rpc_domains/mod.rs WorkerMode::ShellDialog 分支未统一调用 normalize_shell_dialog_job_and_result',
      );
    }
  }

  // 5c. hotkey.reconcile 前端不直接塞入 _hotkeys，而是经 _hotkey_reconciled 联动 hotkey.getAll
  checkedInvariants += 1;
  if (hotkeysProd) {
    if (/fetch_rpc_into\s*\(\s*"_hotkeys"\s*,\s*"hotkey\.reconcile"/.test(hotkeysProd)) {
      violations.push(
        '[ContractSyncAndPersistenceParity] settings_system/hotkeys.rs 严禁将 hotkey.reconcile 直接写入 "_hotkeys" 槽位',
      );
    }
    if (!/"hotkey\.reconcile"/.test(hotkeysProd) || !/"_hotkey_reconciled"/.test(hotkeysProd)) {
      violations.push(
        '[ContractSyncAndPersistenceParity] settings_system/hotkeys.rs 必须通过 "_hotkey_reconciled" 动作标签派发 hotkey.reconcile',
      );
    }
  }
  if (asyncDrainProd) {
    const recArmMatch = /if\s+tag\s*==\s*"_hotkey_reconciled"\s*\{/.exec(asyncDrainProd);
    const recArmBody = recArmMatch
      ? extractBalancedBlock(asyncDrainProd, recArmMatch.index + recArmMatch[0].length - 1, '{', '}')
      : '';
    if (
      !recArmBody ||
      !/fetch_rpc_into\s*\(\s*"_hotkeys"\s*,\s*"hotkey\.getAll"/.test(recArmBody)
    ) {
      violations.push(
        '[ContractSyncAndPersistenceParity] settings_view/async_drain.rs 处理 "_hotkey_reconciled" 后必须主动刷新 hotkey.getAll',
      );
    }
  }

  // 5d. OCR VLM 密钥 DPAPI 保护：严禁明文写 /ocr/customVlmApiKey 或回传明文秘钥
  checkedInvariants += 1;
  const ocrCrateFiles = walkRsFiles(path.join(CRATES_ROOT, 't3k-ocr', 'src'));
  const ocrTargets = [
    { rel: 'crates/t3k-app/src/rpc_domains/ocr_rpc.rs', prod: ocrRpcProd },
    { rel: 'crates/t3k-app/src/translate_gateway/vlm_ocr.rs', prod: vlmOcrProd },
    { rel: 'crates/t3k-app/src/runtime_wiring_sync.rs', prod: wiringSyncProd },
    ...ocrCrateFiles.map((f) => ({ rel: toRelPosix(f), prod: readProdRustSource(f, violations, f) })),
  ];
  for (const item of ocrTargets) {
    if (!item.prod) continue;
    if (/\.set_value\s*\(\s*"\/ocr\/customVlmApiKey"/.test(item.prod)) {
      violations.push(
        `[ContractSyncAndPersistenceParity] ${item.rel} 禁止明文写入 "/ocr/customVlmApiKey"（必须走 DPAPI customVlmApiKeyEnc）`,
      );
    }
    if (/\.(?:insert|push)\s*\(\s*"customVlmApiKey"(?:\.to_string\(\)|\.into\(\))?\s*,/.test(item.prod)) {
      violations.push(
        `[ContractSyncAndPersistenceParity] ${item.rel} 禁止向响应对象写入明文 "customVlmApiKey"`,
      );
    }
  }
  if (ocrRpcProd) {
    if (
      !/\.remove\s*\(\s*"customVlmApiKey"\s*\)/.test(ocrRpcProd) ||
      !/\.remove\s*\(\s*"customVlmApiKeyEnc"\s*\)/.test(ocrRpcProd) ||
      !/"customVlmApiKeyMasked"/.test(ocrRpcProd) ||
      !/\.set_value\s*\(\s*"\/ocr\/customVlmApiKeyEnc"/.test(ocrRpcProd)
    ) {
      violations.push(
        '[ContractSyncAndPersistenceParity] ocr_rpc.rs 必须剥离 customVlmApiKey/customVlmApiKeyEnc、使用 DPAPI 加密落盘并仅回传 customVlmApiKeyMasked',
      );
    }
  }

  // 5e. 严禁 clipboard_ui_bridge 整根覆写 /clipboard，且 /quickLook 主路径收敛至 /quicklook
  checkedInvariants += 1;
  const clipFiles = walkRsFiles(CLIPBOARD_BRIDGE_DIR);
  if (clipFiles.length === 0) {
    violations.push('[ContractSyncAndPersistenceParity][Fail-Closed] clipboard_ui_bridge 扫描文件为空');
  }
  for (const f of clipFiles) {
    const prod = readProdRustSource(f, violations, toRelPosix(f));
    if (/\.set_value\s*\(\s*"\/clipboard"\s*,/.test(prod)) {
      violations.push(
        `[ContractSyncAndPersistenceParity] ${toRelPosix(f)} 禁止整根覆写 set_value("/clipboard", ...)（会抹除 dlp 与位置子键）`,
      );
    }
  }
  if (complianceProd && /"quicklook\.updateSettings"\s*=>\s*Some\(\s*"\/quickLook"\s*\)/.test(complianceProd)) {
    violations.push(
      '[ContractSyncAndPersistenceParity] compliance_guard.rs quicklook.updateSettings 必须主用小写 "/quicklook"',
    );
  }
  if (quicklookRpcProd && !/patch_domain_object\s*\([^;]*?"\/quicklook"/.test(quicklookRpcProd)) {
    violations.push(
      '[ContractSyncAndPersistenceParity] quicklook_rpc.rs quicklook.updateSettings 必须以 "/quicklook" 作为主持久化路径',
    );
  }

  return { checkedInvariants };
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

  if (rsFiles.length === 0 || consts.size === 0 || owners.size === 0) {
    violations.push(
      `[Fail-Closed] RPC 扫描结果为空 (files=${rsFiles.length}, consts=${consts.size}, owners=${owners.size})，禁止空扫描放行`,
    );
  }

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

  // 4. 校验复合 RPC 全链路契约闭环
  const compositeStats = checkCompositeRpcParity(violations);

  // 5. 校验契约同步、持久化、DPAPI 脱敏与测试隔离不变量
  const parityStats = checkContractSyncAndPersistenceParity(violations);

  const elapsed = Date.now() - t0;
  if (violations.length > 0) {
    console.error(`[ERROR] RPC 400/400 对账与路由冲突门禁拦截 ${violations.length} 处问题 (${elapsed}ms):`);
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] RPC 400/400 对账门禁通过 (${elapsed}ms): 基线=${expectedMethods.length}/400全覆盖, 现网唯一路由=${owners.size}, 复合契约=${compositeStats.checkedPinKeys}pinKeys/${compositeStats.checkedOverlayActions}overlayActions, 契约同步守卫=${parityStats.checkedInvariants}/5, 0冲突, 0占位返回`,
  );
}

main();
