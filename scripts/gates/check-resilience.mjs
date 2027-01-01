/**
 * check-resilience.mjs — Tools3000 纯 Rust 防连坐（Blast-Radius Isolation）与防阻塞（Anti-Blocking）静态门禁
 *
 * 强制守护 8 重稳定性与抗阻塞底线（零外部 npm 依赖，纯 ASCII 状态输出，0 Emoji）：
 *   1. [Rule-R1] 底层键鼠钩子热路径零阻塞红线：禁止 SendMessageW / INFINITE 等待 / Sleep / CreateProcess / COM 激活 / trim_working_set
 *   2. [Rule-R2] 全仓跨进程无超时 SendMessageW 与 WaitFor* INFINITE 单向棘轮（只降不升，新文件/钩子/UI 热路径 0 容忍）
 *   3. [Rule-R3] Rust t3k-window-manager / overlay-host 浮点动态 .clamp() 防连坐崩溃红线（严禁未护栏动态界 .clamp，统一走 clamp_finite_f32/f64 或显式守卫）
 *   4. [Rule-R4] Rust 锁内外部回调/跨进程同步 IPC 死锁扫描（Mutex/RwLock 锁守卫作用域内直调 dispatch_sync / send_request / SendMessage）
 *   5. [Rule-R5] 翻译与 IPC UTF-8 防连坐契约守卫（守护 #425：crates/t3k-translate/src/profiles.rs 码点边界安全脱敏与 from_utf8_lossy 绝不回退）
 *   6. [Rule-R6] 严禁在含 COM/Shell 语义的作用域内新增未回收 thread::spawn（无 join / 无有界队列，只降不升）
 *   7. [Rule-R7] 严禁新增裸 ShellExecuteW / ShellExecuteExW / SHOpenFolderAndSelectItems 调用（仅允许受控适配层精确棘轮，只降不升）
 *   8. [Rule-R8] 唯一全局低级输入钩子守卫：全仓仅允许 `crates/t3k-hooks/src/{keyboard_hook,mouse_hook}.rs`、P1 唯一托管入口 `crates/t3k-app/src/runtime_wiring.rs` 及白名单标注的 `ScreenWindowPicker` 有界模态钩子安装 `WH_KEYBOARD_LL` / `WH_MOUSE_LL`
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
const SRC_ROOT = path.join(REPO_ROOT, 'src');
const CRATES_ROOT = path.join(REPO_ROOT, 'crates');

const IGNORED_DIRS = new Set([
  'target',
  'node_modules',
  'build',
  'build-x64',
  'build-arm64',
  '.git',
  'dist',
  'out',
  'third_party',
  'vcpkg_installed',
]);

// ── Rule-R1: 底层键鼠钩子热路径文件清单（零容忍阻塞调用）──────────────────────
const HOOK_HOT_PATH_FILES = [
  'crates/t3k-hooks/src/keyboard_hook.rs',
  'crates/t3k-hooks/src/mouse_hook.rs',
  'crates/t3k-gesture/src/recognizer/mod.rs',
];

// ── Rule-R8: 唯一全局低级输入钩子安装白名单 ──────────────────────────────────
const ALLOWED_LL_HOOK_INSTALL_FILES = new Set([
  'crates/t3k-hooks/src/keyboard_hook.rs',
  'crates/t3k-hooks/src/mouse_hook.rs',
  'crates/t3k-app/src/runtime_wiring.rs',
]);

const HOOK_FORBIDDEN_PATTERNS = [
  { name: 'SendMessageW/A', re: /\bSendMessage[AW]?\s*\(/ },
  { name: 'WaitFor* INFINITE', re: /\bWaitFor(?:Single|Multiple)Objects?\s*\([^;]*\bINFINITE\b/ },
  { name: 'Sleep / thread::sleep', re: /\b(?:Sleep|std::thread::sleep|thread::sleep)\s*\(/ },
  { name: 'CreateProcess', re: /\bCreateProcess(?:WithToken|AsUser)?[AW]?\s*\(/ },
  { name: 'ShellExecute', re: /\bShellExecute(?:Ex)?[AW]?\s*\(/ },
  { name: 'CoCreateInstance', re: /\bCoCreateInstance\s*\(/ },
  { name: 'trim_working_set', re: /\b(?:trim_working_set|trimWorkingSet)\s*\(/ },
];

// ── Rule-R2: 全仓 Rust 外部风险 SendMessageW/A 与 WaitFor* INFINITE 单向棘轮 ────
const SAFE_SELF_CONTROL_MSG_RE =
  /\b(?:BM_|EM_|CB_|LB_|TBM_|TVM_|LVM_|WM_SETFONT|WM_SETICON|WM_GETFONT|WM_GETICON|WM_UPDATEUISTATE|WM_CHANGEUISTATE|WM_SETREDRAW|WM_NCLBUTTONDOWN|WM_SYSCOMMAND|STM_|PBM_|SB_|HDM_|UDM_|TB_|RB_|TTM_|SBM_|WM_APP\b)/;

const LEGACY_SENDMESSAGE_CEILINGS = {};

const LEGACY_WAIT_INFINITE_CEILINGS = {
  'crates/t3k-ipc/src/duplex_host.rs': 2,
  'crates/t3k-overlay-host/src/capture/pin_window_native/wheel_zoom_stage.rs': 1,
  'src/ui_shared/ipc_client/src/pipe_transport.rs': 1,
};

// ── Rule-R6: COM/Shell 语义作用域未回收 thread::spawn 单向棘轮（只降不升）───────
const COM_OR_SHELL_SEMANTICS_RE =
  /\b(?:CoInitialize(?:Ex)?|ShellExecute(?:Ex)?[AW]?|IShell[A-Za-z0-9_]*|SHOpenFolder(?:AndSelectItems)?)\b/;

const LEGACY_DETACHED_COM_SPAWN_CEILINGS = {
  'crates/t3k-window-manager/src/features/workspaces/win_host.rs': 2,
};

// ── Rule-R7: 禁止新增裸 ShellExecuteW / ShellExecuteExW / SHOpenFolderAndSelectItems 单向棘轮 ──
const RAW_SHELLEXECUTE_CALL_RE = /\b(?:ShellExecute(?:Ex)?[AW]|SHOpenFolderAndSelectItems)\s*\(/g;

const LEGACY_RAW_SHELLEXECUTE_CEILINGS = {
  'crates/t3k-app/src/autostart_manager.rs': 1,
  'crates/t3k-app/src/clipboard_win32.rs': 2,
  'crates/t3k-app/src/elevation.rs': 1,
  'crates/t3k-app/src/input_exec.rs': 1,
  'crates/t3k-app/src/rpc_domains/search_shell.rs': 1,
  'crates/t3k-app/src/rpc_domains/update_ops.rs': 1,
  'crates/t3k-dialog/src/file_manager/win32_exec.rs': 1,
  'crates/t3k-media-worker/src/modes/shell_menu.rs': 4,
  'crates/t3k-overlay-host/src/capture/live_window/popovers.rs': 1,
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/file_locksmith.rs': 3,
  'crates/t3k-window-manager/src/core/win_utils/win32_a.rs': 1,
  'src/viewer/src/integration.rs': 3,
  'src/viewer/src/print.rs': 1,
};

function isTestRustRelPath(rel) {
  return (
    /(?:^|\/)tests\//i.test(rel) ||
    /(?:^|\/)tests\.rs$/i.test(rel) ||
    /_tests?\.rs$/i.test(rel)
  );
}

function walkRustFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORED_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkRustFiles(full, out);
    } else if (entry.name.endsWith('.rs')) {
      out.push(full);
    }
  }
  return out;
}

function toRel(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
}

/**
 * 精确词法级剥离 Rust 源码中被 `#[cfg(test)]` 修饰的单个 item，保留行号占位
 */
function stripRustCfgTestItems(src) {
  const n = src.length;
  let i = 0;
  let out = '';

  const skipWsAndComments = (pos) => {
    let p = pos;
    while (p < n) {
      const c = src[p];
      if (c === ' ' || c === '\t' || c === '\r' || c === '\n') { p++; continue; }
      if (c === '/' && src[p + 1] === '/') {
        while (p < n && src[p] !== '\n') p++;
        continue;
      }
      if (c === '/' && src[p + 1] === '*') {
        let depth = 1; p += 2;
        while (p < n && depth > 0) {
          if (src[p] === '/' && src[p + 1] === '*') { depth++; p += 2; continue; }
          if (src[p] === '*' && src[p + 1] === '/') { depth--; p += 2; continue; }
          p++;
        }
        continue;
      }
      break;
    }
    return p;
  };

  const skipStringOrCharOrComment = (pos) => {
    const c = src[pos];
    if (c === '/' && src[pos + 1] === '/') {
      let p = pos + 2;
      while (p < n && src[p] !== '\n') p++;
      return p;
    }
    if (c === '/' && src[pos + 1] === '*') {
      let depth = 1; let p = pos + 2;
      while (p < n && depth > 0) {
        if (src[p] === '/' && src[p + 1] === '*') { depth++; p += 2; continue; }
        if (src[p] === '*' && src[p + 1] === '/') { depth--; p += 2; continue; }
        p++;
      }
      return p;
    }
    if ((c === 'r' || (c === 'b' && src[pos + 1] === 'r')) &&
        (pos === 0 || !/[A-Za-z0-9_]/.test(src[pos - 1]))) {
      let p = c === 'b' ? pos + 2 : pos + 1;
      let hashes = 0;
      while (src[p] === '#') { hashes++; p++; }
      if (src[p] === '"') {
        p++;
        while (p < n) {
          if (src[p] === '"') {
            let h = 0;
            while (h < hashes && src[p + 1 + h] === '#') h++;
            if (h === hashes) return p + 1 + h;
          }
          p++;
        }
        return n;
      }
    }
    if (c === '"') {
      let p = pos + 1;
      while (p < n) {
        if (src[p] === '\\' && p + 1 < n) { p += 2; continue; }
        if (src[p] === '"') return p + 1;
        p++;
      }
      return n;
    }
    if (c === '\'') {
      if (src[pos + 1] === '\\') {
        let p = pos + 2;
        while (p < n && src[p] !== '\'' && src[p] !== '\n') p++;
        if (src[p] === '\'') return p + 1;
      } else if (pos + 2 < n && src[pos + 2] === '\'' && src[pos + 1] !== '\n') {
        return pos + 3;
      }
      return pos + 1;
    }
    return pos;
  };

  const skipBracketGroup = (pos, openCh, closeCh) => {
    let p = pos + 1;
    let depth = 1;
    while (p < n && depth > 0) {
      const next = skipStringOrCharOrComment(p);
      if (next !== p) { p = next; continue; }
      if (src[p] === openCh) depth++;
      else if (src[p] === closeCh) depth--;
      p++;
    }
    return p;
  };

  const preserveNewlines = (start, end) => {
    let nl = '';
    for (let k = start; k < end; k++) {
      if (src[k] === '\n') nl += '\n';
    }
    return nl;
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
          if (ch === '(') { parenDepth++; endPos++; continue; }
          if (ch === ')') { if (parenDepth > 0) parenDepth--; endPos++; continue; }
          if (ch === '[') { bracketDepth++; endPos++; continue; }
          if (ch === ']') { if (bracketDepth > 0) bracketDepth--; endPos++; continue; }
          if (parenDepth === 0 && bracketDepth === 0) {
            if (ch === '{') {
              endPos = skipBracketGroup(endPos, '{', '}');
              finished = true;
              continue;
            }
            if (ch === ';') {
              endPos++;
              finished = true;
              continue;
            }
            if (!isItem && ch === ',') {
              endPos++;
              finished = true;
              continue;
            }
          }
          endPos++;
        }
        out += preserveNewlines(attrStart, endPos);
        i = endPos;
        continue;
      }
    }
    out += src[i++];
  }
  return out;
}

/**
 * 剥离 Rust 注释与字符串字面量并严格保留行号（支持嵌套块注释、原始字符串与生命周期符号）
 */
function stripRustCommentsKeepLines(src) {
  let out = '';
  let i = 0;
  const n = src.length;
  const maskKeepNewlines = (s) => s.replace(/[^\n]/g, ' ');
  while (i < n) {
    const c = src[i];
    if (c === '/' && src[i + 1] === '/') {
      while (i < n && src[i] !== '\n') {
        out += ' ';
        i++;
      }
      continue;
    }
    if (c === '/' && src[i + 1] === '*') {
      let depth = 1;
      out += '  ';
      i += 2;
      while (i < n && depth > 0) {
        if (src[i] === '/' && src[i + 1] === '*') {
          depth++;
          out += '  ';
          i += 2;
        } else if (src[i] === '*' && src[i + 1] === '/') {
          depth--;
          out += '  ';
          i += 2;
        } else {
          out += src[i] === '\n' ? '\n' : ' ';
          i++;
        }
      }
      continue;
    }
    if ((c === 'r' || (c === 'b' && src[i + 1] === 'r')) &&
        (i === 0 || !/[A-Za-z0-9_]/.test(src[i - 1]))) {
      let j = c === 'b' ? i + 2 : i + 1;
      let hashes = 0;
      while (j < n && src[j] === '#') { hashes++; j++; }
      if (src[j] === '"') {
        j++;
        while (j < n) {
          if (src[j] === '"') {
            let h = 0;
            while (h < hashes && src[j + 1 + h] === '#') h++;
            if (h === hashes) { j += 1 + h; break; }
          }
          j++;
        }
        out += maskKeepNewlines(src.slice(i, j));
        i = j;
        continue;
      }
    }
    if (c === '"') {
      let j = i + 1;
      while (j < n) {
        if (src[j] === '\\' && j + 1 < n) { j += 2; continue; }
        if (src[j] === '"') { j++; break; }
        j++;
      }
      out += maskKeepNewlines(src.slice(i, j));
      i = j;
      continue;
    }
    if (c === '\'') {
      if (src[i + 1] === '\\') {
        let j = i + 2;
        while (j < n && src[j] !== '\'' && src[j] !== '\n') j++;
        if (src[j] === '\'') {
          out += maskKeepNewlines(src.slice(i, j + 1));
          i = j + 1;
          continue;
        }
      } else if (i + 2 < n && src[i + 2] === '\'' && src[i + 1] !== '\n') {
        out += '   ';
        i += 3;
        continue;
      }
    }
    out += c;
    i++;
  }
  return out;
}

function isSimpleNumericOrConst(expr) {
  const t = expr.trim().replace(/\s+as\s+[a-z0-9_]+$/i, '').trim();
  return (
    /^-?\d+(?:\.\d+)?(?:_?(?:f32|f64|i32|u32|i64|u64|isize|usize))?$/.test(t) ||
    /^[A-Z][A-Z0-9_]*$/.test(t)
  );
}

function scanRustDetachedComSpawns(rel, clean, violations) {
  const lines = clean.split(/\r?\n/);
  let hits = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (!/\b(?:std::thread::spawn|thread::spawn|thread::Builder::new\(\)[^;]*\.spawn)\s*\(/.test(line)) {
      continue;
    }

    // 精确提取 spawn(...) 闭包体范围（最多向下扫描 80 行）
    const windowLines = lines.slice(i, Math.min(lines.length, i + 80));
    const windowText = windowLines.join('\n');
    if (!COM_OR_SHELL_SEMANTICS_RE.test(windowText)) {
      continue;
    }

    const prevLine = i > 0 ? lines[i - 1] : '';
    const assignsHandle =
      /\blet\s+(?:mut\s+)?[A-Za-z_][A-Za-z0-9_]*\s*=/.test(line) ||
      /\blet\s+(?:mut\s+)?[A-Za-z_][A-Za-z0-9_]*\s*=\s*$/.test(prevLine.trim());
    const hasJoinInWindow = /\.join\s*\(/.test(windowText);
    if (!assignsHandle && !hasJoinInWindow) {
      hits += 1;
      const ceil = LEGACY_DETACHED_COM_SPAWN_CEILINGS[rel] ?? 0;
      if (hits > ceil) {
        violations.push(
          `[Rule-R6-NoDetachedComThread] ${rel}:${i + 1} 严禁在含 COM/Shell 语义的作用域内启动未回收 thread::spawn（棘轮上限 ${ceil}，请改用有界工作队列或保存 JoinHandle 并 join）`,
        );
      }
    }
  }
  return hits;
}

function main() {
  const t0 = Date.now();
  const violations = [];

  // ── 1. Rule-R1: 底层钩子热路径零阻塞 ────────────────────────────────────────
  let hookHotPathScanned = 0;
  for (const rel of HOOK_HOT_PATH_FILES) {
    const abs = path.join(REPO_ROOT, rel);
    if (!fs.existsSync(abs)) {
      violations.push(`[Rule-R1-FailClosed] 缺失底层钩子热路径文件: ${rel}`);
      continue;
    }
    hookHotPathScanned += 1;
    const prod = stripRustCfgTestItems(fs.readFileSync(abs, 'utf8'));
    const lines = stripRustCommentsKeepLines(prod).split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      for (const pat of HOOK_FORBIDDEN_PATTERNS) {
        if (pat.re.test(line)) {
          violations.push(
            `[Rule-R1-HookBlocking] ${rel}:${i + 1} 禁止在底层键鼠钩子热路径调用阻塞原语 ${pat.name}: ${line.trim()}`,
          );
        }
      }
    }
  }
  if (hookHotPathScanned === 0) {
    violations.push('[Fail-Closed] Rule-R1 未扫描到任何钩子热路径文件');
  }

  // ── 2. Rule-R2 / R4 / R6 / R7 / R8: 全仓生产 Rust 源码静态扫描 ──────────────
  const allRustFiles = [
    ...walkRustFiles(CRATES_ROOT),
    ...walkRustFiles(SRC_ROOT),
  ].sort();

  const prodRustFiles = [];
  for (const abs of allRustFiles) {
    const rel = toRel(abs);
    if (!isTestRustRelPath(rel)) {
      prodRustFiles.push({ abs, rel });
    }
  }

  if (prodRustFiles.length <= 500) {
    console.error(
      `[ERROR] [Fail-Closed] 防连坐与防阻塞静态门禁 Rust 生产文件扫描数过低: ${prodRustFiles.length} <= 500`,
    );
    process.exit(1);
  }

  let scannedRust = 0;
  let totalSendMsg = 0;
  let totalWaitInf = 0;
  let totalDetachedCom = 0;
  let totalRawShellExec = 0;
  let llHookHitsAllowed = 0;

  const totalSendMsgCeiling = Object.values(LEGACY_SENDMESSAGE_CEILINGS).reduce((a, b) => a + b, 0);
  const totalWaitInfCeiling = Object.values(LEGACY_WAIT_INFINITE_CEILINGS).reduce((a, b) => a + b, 0);
  const totalDetachedComCeiling = Object.values(LEGACY_DETACHED_COM_SPAWN_CEILINGS).reduce((a, b) => a + b, 0);
  const totalRawShellExecCeiling = Object.values(LEGACY_RAW_SHELLEXECUTE_CEILINGS).reduce((a, b) => a + b, 0);

  for (const { abs, rel } of prodRustFiles) {
    scannedRust += 1;
    const raw = fs.readFileSync(abs, 'utf8');
    const prod = stripRustCfgTestItems(raw);
    const clean = stripRustCommentsKeepLines(prod);
    const lines = clean.split(/\r?\n/);

    // ── Rule-R6: 含 COM/Shell 语义作用域未回收 thread::spawn 棘轮 ──────────────
    totalDetachedCom += scanRustDetachedComSpawns(rel, clean, violations);

    // ── Rule-R7: 禁止新增裸 ShellExecuteW/ShellExecuteExW/SHOpenFolderAndSelectItems ──
    if (!rel.startsWith('src/viewer/old/')) {
      let rawShellCount = 0;
      for (let i = 0; i < lines.length; i += 1) {
        const line = lines[i];
        RAW_SHELLEXECUTE_CALL_RE.lastIndex = 0;
        let m;
        while ((m = RAW_SHELLEXECUTE_CALL_RE.exec(line)) !== null) {
          const prefix = line.slice(0, m.index);
          if (/\bfn\s+$/.test(prefix)) continue;
          rawShellCount += 1;
        }
      }
      totalRawShellExec += rawShellCount;
      const rawShellCeil = LEGACY_RAW_SHELLEXECUTE_CEILINGS[rel] ?? 0;
      if (rawShellCount > rawShellCeil) {
        violations.push(
          `[Rule-R7-NoRawShellExecute] ${rel} 检测到 ${rawShellCount} 处裸 ShellExecuteW/ShellExecuteExW/SHOpenFolderAndSelectItems（棘轮上限 ${rawShellCeil}），请收口至受控 Shell 启动器`,
        );
      }
    }

    // ── Rule-R2: 无超时 SendMessageW/A 与 WaitFor* INFINITE 单向棘轮 ─────────
    let sendMsgCount = 0;
    let waitInfCount = 0;
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (/\bSendMessage[AW]?\s*\(/.test(line)) {
        const prefix = line.slice(0, line.search(/\bSendMessage[AW]?\s*\(/));
        if (!/\bfn\s+$/.test(prefix)) {
          const callWindow = lines.slice(i, Math.min(lines.length, i + 5)).join(' ');
          if (!SAFE_SELF_CONTROL_MSG_RE.test(callWindow)) {
            sendMsgCount += 1;
          }
        }
      }
      if (/\bWaitFor(?:Single|Multiple)Objects?\s*\(/.test(line)) {
        const prefix = line.slice(0, line.search(/\bWaitFor(?:Single|Multiple)Objects?\s*\(/));
        if (!/\bfn\s+$/.test(prefix)) {
          const callWindow = lines.slice(i, Math.min(lines.length, i + 5)).join(' ');
          if (/\bINFINITE\b/.test(callWindow)) {
            waitInfCount += 1;
          }
        }
      }
    }

    totalSendMsg += sendMsgCount;
    totalWaitInf += waitInfCount;

    const isHotHookOrUi =
      rel.startsWith('crates/t3k-hooks/') || rel.startsWith('src/ui_gpui/');
    const sendCeil = isHotHookOrUi ? 0 : (LEGACY_SENDMESSAGE_CEILINGS[rel] ?? 0);
    if (sendMsgCount > sendCeil) {
      violations.push(
        `[Rule-R2-SendMessageBlocking] ${rel} 检测到 ${sendMsgCount} 处无超时 SendMessageW/A（棘轮上限 ${sendCeil}），请改用 SendMessageTimeoutW(..., SMTO_ABORTIFHUNG, ...) 或 PostMessageW`,
      );
    }
    const waitCeil = isHotHookOrUi ? 0 : (LEGACY_WAIT_INFINITE_CEILINGS[rel] ?? 0);
    if (waitInfCount > waitCeil) {
      violations.push(
        `[Rule-R2-InfiniteWait] ${rel} 检测到 ${waitInfCount} 处 WaitFor*(..., INFINITE)（棘轮上限 ${waitCeil}），请配置显式有界超时并优雅降级`,
      );
    }

    // ── Rule-R4: Mutex/RwLock 锁内直调跨进程同步 IPC 防 ABBA 死锁 ────────────
    let braceDepth = 0;
    const lockedDepths = new Set();
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (
        /\blet\s+(?:mut\s+)?[A-Za-z_][A-Za-z0-9_]*\s*=\s*[^;]*\.(?:lock|write|read)\s*\(/.test(line) &&
        !/\b(?:drop|clone)\s*\(/.test(line)
      ) {
        lockedDepths.add(braceDepth);
      }
      if (lockedDepths.has(braceDepth)) {
        if (/\b(?:dispatch_sync|send_request|SendMessage[AW]?)\s*\(/.test(line)) {
          violations.push(
            `[Rule-R4-LockInversion] ${rel}:${i + 1} 严禁在互斥锁作用域内同步调用跨进程 IPC / SendMessage（请先释放锁再调用）`,
          );
        }
      }
      for (const ch of line) {
        if (ch === '{') braceDepth += 1;
        else if (ch === '}') {
          lockedDepths.delete(braceDepth);
          braceDepth = Math.max(0, braceDepth - 1);
        }
      }
    }

    // ── Rule-R8: 全仓唯一 WH_KEYBOARD_LL / WH_MOUSE_LL 安装守卫 ───────────────
    for (let i = 0; i < lines.length; i += 1) {
      if (!/\bSetWindowsHookEx[AW]?\s*\(/.test(lines[i])) continue;
      const callWin = lines.slice(i, Math.min(lines.length, i + 6)).join(' ');
      if (!/\b(?:WH_KEYBOARD_LL|WH_MOUSE_LL)\b/.test(callWin)) continue;
      const isWhitelistedModal =
        /\bScreenWindowPicker\b|\bALLOW_BOUNDED_MODAL_PICKER_HOOK\b/.test(prod) &&
        rel.startsWith('crates/t3k-overlay-host/');
      if (ALLOWED_LL_HOOK_INSTALL_FILES.has(rel) || isWhitelistedModal) {
        llHookHitsAllowed += 1;
      } else {
        violations.push(
          `[Rule-R8-SecondLowLevelHook] ${rel}:${i + 1} 严禁私设第二套 WH_KEYBOARD_LL / WH_MOUSE_LL 低级输入钩子（仅允许 t3k-hooks / P1 runtime_wiring / ScreenWindowPicker 有界模态钩子）`,
        );
      }
    }
  }

  if (llHookHitsAllowed === 0) {
    violations.push('[Fail-Closed] Rule-R8 未检出任何低级钩子受控安装点');
  }

  // ── 3. Rule-R3: Rust window-manager / overlay-host 浮点动态 .clamp() 零连坐崩溃红线 ────────────
  const wmDirs = [
    path.join(CRATES_ROOT, 't3k-window-manager', 'src'),
    path.join(CRATES_ROOT, 't3k-overlay-host', 'src', 'window_manager'),
  ];
  const wkRustFiles = wmDirs.flatMap((d) => walkRustFiles(d));
  if (wkRustFiles.length === 0) {
    violations.push('[Fail-Closed] Rule-R3 未扫描到 window_manager Rust 文件');
  }
  for (const abs of wkRustFiles) {
    const rel = toRel(abs);
    if (rel === 'crates/t3k-window-manager/src/core/geometry.rs') continue;
    const prod = stripRustCfgTestItems(fs.readFileSync(abs, 'utf8'));
    const lines = stripRustCommentsKeepLines(prod).split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const cleanLine = lines[i];
      const m = cleanLine.match(/\.clamp\(([^;]+)\)/);
      if (!m) continue;
      const inner = m[1];
      let depth = 0;
      let commaIdx = -1;
      for (let k = 0; k < inner.length; k++) {
        const ch = inner[k];
        if (ch === '(') depth++;
        else if (ch === ')') {
          if (depth === 0) break;
          depth--;
        } else if (ch === ',' && depth === 0) {
          commaIdx = k;
          break;
        }
      }
      if (commaIdx === -1) continue;
      const lo = inner.slice(0, commaIdx).trim();
      let hi = inner.slice(commaIdx + 1);
      let d2 = 0;
      let endIdx = hi.length;
      for (let k = 0; k < hi.length; k++) {
        if (hi[k] === '(') d2++;
        else if (hi[k] === ')') {
          if (d2 === 0) { endIdx = k; break; }
          d2--;
        }
      }
      hi = hi.slice(0, endIdx).trim();
      if (isSimpleNumericOrConst(lo) && isSimpleNumericOrConst(hi)) continue;
      if (/\.max\s*\(/.test(hi) || (i > 0 && /if\s+[^;]*<=/.test(lines[i - 1]))) continue;
      violations.push(
        `[Rule-R3-UnsafeDynamicClamp] ${rel}:${i + 1} 检测到未护栏动态边界 .clamp(${lo}, ${hi})（min > max 将触发 Rust panic 连坐，请改用 clamp_finite_f32 / clamp_finite_f64 / clamp_i32_safe）`,
      );
    }
  }

  // ── 4. Rule-R5: Rust 翻译与配置 UTF-8 防连坐契约守卫 (#425) ──────────────────
  const tpRel = 'crates/t3k-translate/src/profiles.rs';
  const tpPath = path.join(REPO_ROOT, tpRel);
  if (!fs.existsSync(tpPath)) {
    violations.push(`[Fail-Closed] Rule-R5 缺失翻译配置真源文件: ${tpRel}`);
  } else {
    const tpSrc = stripRustCfgTestItems(fs.readFileSync(tpPath, 'utf8'));
    if (!tpSrc.includes('String::from_utf8_lossy')) {
      violations.push(
        `[Rule-R5-Utf8BlastRadius] ${tpRel} 缺失 String::from_utf8_lossy 容错解码（#425 防连坐退化）`,
      );
    }
    const maskIdx = tpSrc.indexOf('pub fn mask_api_key_for_ui');
    if (maskIdx === -1) {
      violations.push(`[Rule-R5-Utf8BlastRadius] ${tpRel} 缺失 mask_api_key_for_ui 脱敏函数`);
    } else {
      const maskSnippet = tpSrc.slice(maskIdx, maskIdx + 800);
      if (!maskSnippet.includes('.chars()') || /\bplain_secret\s*\[/.test(maskSnippet)) {
        violations.push(
          `[Rule-R5-Utf8BlastRadius] ${tpRel}::mask_api_key_for_ui 必须按 Unicode 标量值 .chars() 切片，严禁字节切片引发 panic`,
        );
      }
    }
  }

  const elapsed = Date.now() - t0;
  if (violations.length > 0) {
    console.error(`[ERROR] 防连坐与防阻塞静态门禁拦截 ${violations.length} 处违规 (${elapsed}ms):`);
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] 防连坐与防阻塞静态门禁通过 (${elapsed}ms): hooks=${hookHotPathScanned}文件(0阻塞), r8_ll_hooks=${llHookHitsAllowed}处受控安装(0私设第二钩子), rust=${scannedRust}生产文件(SendMessage棘轮=${totalSendMsg}/${totalSendMsgCeiling}, WaitInf棘轮=${totalWaitInf}/${totalWaitInfCeiling}, 0锁内IPC, detachedComSpawn棘轮=${totalDetachedCom}/${totalDetachedComCeiling}, rawShellExec棘轮=${totalRawShellExec}/${totalRawShellExecCeiling}), window_manager=${wkRustFiles.length}文件(0不安全动态clamp), utf8_isolation=OK`,
  );
}

main();
