/**
 * check-resource-hygiene.mjs — Tools3000 L1 静态资源卫生与压测契约门禁
 *
 * 严格零外部 npm 依赖、纯 ASCII 状态标签 ([OK]/[INFO]/[WARN]/[ERROR])、0 Unicode Emoji。
 * 与 check-resilience.mjs 保持 MECE 零重叠，专攻四重资源卫生红线：
 *   1. [Rule-H1-InprocShellLoader] 禁止未批准的进程内 Shell 扩展/文件对话框加载器，
 *      防止第三方网盘/杀软 Shell 扩展与 CLR 注入 Tools3000.exe 主进程；
 *      - 精确平衡括号跨行识别 SHGetFileInfo[AW]? 的 SHGFI_USEFILEATTRIBUTES 放行；
 *      - 支持隔离短命 Worker 文件级与函数级（花括号平衡作用域）白名单；
 *      - 单向棘轮（只降不升）：单文件上限表 + 全局 RATCHET_MAX_VIOLATIONS 双守卫。
 *   2. [Rule-H2-RawThreadHandle] 禁止丢弃返回值或无配对关闭的原始线程句柄 API
 *      (CreateThread / _beginthreadex / OpenThread)，杜绝 EXITED_ZOMBIE 线程句柄泄漏。
 *   3. [Rule-H3-ComPtrGetAddressOf] 精确拦截 WRL ComPtr::GetAddressOf() 覆写泄漏隐患：
 *      - H3a (零容忍): 循环体内捕获外部或成员 ComPtr 且未前置 Reset()；
 *      - H3b (零容忍): 同一词法块内对同一接收者表达式重复调用 GetAddressOf() 且中间无 Reset()；
 *      - H3c (单向棘轮): 无护栏成员 m_*.GetAddressOf() / this->*.GetAddressOf()，新文件 0 容忍。
 *   4. [Rule-H4-BenchmarkRegistryIntegrity] 校验 tests/benchmark/scenarios_registry.json 的
 *      Schema、场景 ID 唯一性、动作原语白名单、assets_kit 资产与 SHA-256 清单一致性及竞品基线匹配。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_REPO_ROOT = path.resolve(__dirname, '..', '..');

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

// ============================================================================
// Rule-H1: 进程内 Shell 扩展与对话框加载器单向棘轮（只允许减少，绝不允许增加）
// 已将 4 处裸文件对话框全部迁至 OutOfProcessFileDialog 并收紧棘轮至 4（仅剩 Worker 内部回退保护点位）。
// ============================================================================
export const RATCHET_MAX_VIOLATIONS = 0;

export const WORKER_EXEMPT_FILES = new Set([
  'crates/t3k-media-worker/src/watchdog.rs',
]);

export const WORKER_EXEMPT_FUNCTIONS = Object.freeze({});

export const LEGACY_INPROC_SHELL_CEILINGS = Object.freeze({});

// 独立伴生 Rust 进程（不运行在 Tools3000.exe 主进程内）单独记账，同样执行只降不升棘轮
// 已退役 src/window_kit/src/core/{app_icon.rs, win_utils.rs} 4 处历史豁免，纳入 crates/ 伴生进程精确基线
export const COMPANION_PROCESS_SHELL_CEILINGS = Object.freeze({
  'src/viewer/src/main.rs': 2,
  'src/viewer/src/integration.rs': 3,
  'src/ui_gpui/gpui_host/src/views/search/recycle.rs': 1,
  'crates/t3k-media-worker/src/modes/rich_preview.rs': 1,
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/quicklook_native_preview.rs': 1,
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/file_locksmith.rs': 1,
  'crates/t3k-overlay-host/src/capture/live_window/toolbar_dispatch.rs': 1,
  'crates/t3k-window-manager/src/core/win_utils/win32_b.rs': 2,
});

// ============================================================================
// Rule-H2: 原始线程句柄 API (CreateThread / _beginthreadex / OpenThread) 精确白名单
// ============================================================================
export const LEGACY_RAW_THREAD_CEILINGS = Object.freeze({
  'src/core/utils/WinUtilsShell.cpp': 1,        // ForegroundHandoffWorker (shutdown 配对 CloseHandle)
  'src/core/utils/WinUtilsShellWorkers.h': 1,   // BoundedShellWorker (shutdown 配对 CloseHandle)
});

// ============================================================================
// Rule-H3c: 无护栏成员 m_*.GetAddressOf() 单向棘轮（新文件默认 0 容忍）
// ============================================================================
export const LEGACY_UNGUARDED_MEMBER_GETADDRESSOF_CEILINGS = Object.freeze({
  'src/capture/CaptureRenderer.cpp': 7,
  'src/capture/PinContextMenu.cpp': 5,
  'src/capture/PinFloatingBarWindow.cpp': 1,
  'src/capture/PinFoldPreview.cpp': 1,
  'src/capture/PinWindowLayeredAlpha.cpp': 2,
  'src/capture/RecordingIndicator.cpp': 12,
  'src/capture/StudioPreviewWindow.cpp': 6,
  'src/capture/WgcWindowCaptureBackend.cpp': 1,
  'src/core/mouse/MouseFeedbackOverlayBase.cpp': 5,
  'src/dialog/DialogNavigator.cpp': 1,
  'src/dialog/DialogRibbonOverlay.cpp': 12,
  'src/gesture/GestureTrailOverlay.cpp': 6,
  'src/ui/FileLocksmithWindow.cpp': 2,
  'src/ui/PasteQueueOverlay.cpp': 2,
  'src/ui/QuickTranslatePopupWindow.cpp': 1,
  'src/ui/ScreenAnnotatorOverlay.cpp': 13,
  'src/ui/SpotlightOverlay.cpp': 1,
  'src/ui/ToastOverlay.cpp': 2,
});

// ============================================================================
// Rule-H4: L2 声明式基准注册表受支持的通用动作原语白名单 (SSOT)
// ============================================================================
export const SUPPORTED_BENCHMARK_ACTIONS = new Set([
  'open_asset',
  'open_calibrated_stage',
  'open_calibrated_image',
  'drag_target_rect',
  'scroll_stage_to_bottom',
  'invoke_hotkey',
  'post_app_msg',
  'wait_window',
  'drag_client',
  'drag_screen',
  'right_drag_screen',
  'send_keys',
  'type_text',
  'mouse_wheel',
  'clipboard_inject',
  'sleep',
  'worker_invoke',
]);

export const SUPPORTED_VALIDITY_ASSERTION_KINDS = new Set([
  'pin_or_clipboard_image',
  'clipboard_fullscreen',
  'ocr_window_or_log',
  'scroll_capture_output',
  'recording_output',
]);

const VALID_MEASURE_MODES = new Set(['Idle', 'Phase', 'LeakOnly']);

const H1_CALL_RE =
  /\b((?:CLSID_)?File(?:Open|Save)Dialog\b|(?:GetOpenFileName[AW]?|GetSaveFileName[AW]?|SHCreateItemFromParsingName|SHGetPropertyStoreFromParsingName|SHGetFileInfo[AW]?)(?:\s*::\s*<[^;\n]*?>)?\s*\()/g;

const H1_GETPROCADDRESS_SYMBOL_RE =
  /\bGetProcAddress\s*\([^;\n]*["'](SHGetPropertyStoreFromParsingName|SHGetFileInfo[AW]?|SHCreateItemFromParsingName|GetOpenFileName[AW]?|GetSaveFileName[AW]?)["']/g;

const H2_RAW_THREAD_RE = /\b(CreateThread|_beginthreadex|OpenThread)\s*\(/g;

function escapeRegex(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function walkFiles(dir, exts, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORED_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, exts, out);
    } else if (exts.some((ext) => entry.name.endsWith(ext))) {
      out.push(full);
    }
  }
  return out;
}

/**
 * 去除 C++/Rust 注释与字符串字面量内容，严格保留换行符与字符偏移以便精确定位行号
 */
export function stripCommentsAndStringsKeepLines(src) {
  let out = '';
  let i = 0;
  let inStr = false;
  let inChar = false;
  let inBlock = false;
  const n = src.length;

  while (i < n) {
    if (inBlock) {
      if (src[i] === '*' && src[i + 1] === '/') {
        inBlock = false;
        out += '  ';
        i += 2;
        continue;
      }
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (inStr) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src[i + 1] === '\n' ? ' \n' : '  ';
        i += 2;
        continue;
      }
      if (src[i] === '"') {
        inStr = false;
        out += '"';
        i++;
        continue;
      }
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (inChar) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src[i + 1] === '\n' ? ' \n' : '  ';
        i += 2;
        continue;
      }
      if (src[i] === '\'') {
        inChar = false;
        out += '\'';
        i++;
        continue;
      }
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '/') {
      while (i < n && src[i] !== '\n') {
        out += ' ';
        i++;
      }
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '*') {
      inBlock = true;
      out += '  ';
      i += 2;
      continue;
    }
    if (src[i] === '"') {
      inStr = true;
      out += '"';
      i++;
      continue;
    }
    // Rust 生命周期 ('a / 'static) 并非字符字面量，避免误吞后续代码
    if (src[i] === '\'') {
      const next1 = src[i + 1] || '';
      const next2 = src[i + 2] || '';
      const next3 = src[i + 3] || '';
      const isCharLit =
        (next1 === '\\' && (next3 === '\'' || src[i + 4] === '\'' || src[i + 5] === '\'')) ||
        (next1 !== '' && next1 !== '\n' && next2 === '\'');
      if (isCharLit) {
        inChar = true;
        out += '\'';
        i++;
        continue;
      }
    }
    out += src[i++];
  }
  return out;
}

/**
 * 仅去除 C++/Rust 注释（保留字符串字面量与换行符），用于检测 GetProcAddress("...") 动态符号解析
 */
function stripCommentsOnlyKeepLines(src) {
  let out = '';
  let i = 0;
  let inStr = false;
  let inChar = false;
  let inBlock = false;
  const n = src.length;

  while (i < n) {
    if (inBlock) {
      if (src[i] === '*' && src[i + 1] === '/') {
        inBlock = false;
        out += '  ';
        i += 2;
        continue;
      }
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (inStr) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src.slice(i, i + 2);
        i += 2;
        continue;
      }
      if (src[i] === '"') inStr = false;
      out += src[i++];
      continue;
    }
    if (inChar) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src.slice(i, i + 2);
        i += 2;
        continue;
      }
      if (src[i] === '\'') inChar = false;
      out += src[i++];
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '/') {
      while (i < n && src[i] !== '\n') {
        out += ' ';
        i++;
      }
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '*') {
      inBlock = true;
      out += '  ';
      i += 2;
      continue;
    }
    if (src[i] === '"') {
      inStr = true;
      out += src[i++];
      continue;
    }
    if (src[i] === '\'') {
      const next1 = src[i + 1] || '';
      const next2 = src[i + 2] || '';
      const next3 = src[i + 3] || '';
      const isCharLit =
        (next1 === '\\' && (next3 === '\'' || src[i + 4] === '\'' || src[i + 5] === '\'')) ||
        (next1 !== '' && next1 !== '\n' && next2 === '\'');
      if (isCharLit) {
        inChar = true;
        out += src[i++];
        continue;
      }
    }
    out += src[i++];
  }
  return out;
}

/**
 * 跨行平衡括号提取调用参数体（从 '(' 位置开始）
 */
export function extractBalancedParenArgs(text, openParenIdx) {
  let depth = 0;
  for (let i = openParenIdx; i < text.length; i++) {
    const ch = text[i];
    if (ch === '(') {
      depth++;
    } else if (ch === ')') {
      depth--;
      if (depth === 0) {
        return text.slice(openParenIdx + 1, i);
      }
    }
  }
  return text.slice(openParenIdx + 1);
}

/**
 * 在去注释源码中定位指定函数名对应的花括号体 [start, end] 区间集合
 */
export function findFunctionBodyRanges(cleanSrc, funcNames) {
  const ranges = [];
  if (!Array.isArray(funcNames) || funcNames.length === 0) return ranges;

  for (const fn of funcNames) {
    const rx = new RegExp(`\\b${escapeRegex(fn)}\\s*\\(`, 'g');
    let m;
    while ((m = rx.exec(cleanSrc)) !== null) {
      const openParen = cleanSrc.indexOf('(', m.index);
      if (openParen === -1) continue;
      let pDepth = 0;
      let closeParen = -1;
      for (let i = openParen; i < cleanSrc.length; i++) {
        if (cleanSrc[i] === '(') pDepth++;
        else if (cleanSrc[i] === ')') {
          pDepth--;
          if (pDepth === 0) {
            closeParen = i;
            break;
          }
        }
      }
      if (closeParen === -1) continue;

      // 跳过前置修饰符/尾置返回类型，找到函数体起始 '{'；遇到 ';' 表示仅前向声明
      let bodyStart = -1;
      for (let i = closeParen + 1; i < cleanSrc.length; i++) {
        const ch = cleanSrc[i];
        if (ch === '{') {
          bodyStart = i;
          break;
        }
        if (ch === ';') break;
      }
      if (bodyStart === -1) continue;

      let bDepth = 0;
      let bodyEnd = cleanSrc.length;
      for (let i = bodyStart; i < cleanSrc.length; i++) {
        if (cleanSrc[i] === '{') bDepth++;
        else if (cleanSrc[i] === '}') {
          bDepth--;
          if (bDepth === 0) {
            bodyEnd = i;
            break;
          }
        }
      }
      ranges.push([bodyStart, bodyEnd]);
    }
  }
  return ranges;
}

function isIndexInRanges(idx, ranges) {
  for (const [s, e] of ranges) {
    if (idx >= s && idx <= e) return true;
  }
  return false;
}

function getLineNumber(text, idx) {
  let line = 1;
  for (let i = 0; i < idx && i < text.length; i++) {
    if (text[i] === '\n') line++;
  }
  return line;
}

/**
 * 精确剥离 Rust 源码中每个 #[cfg(test)] 紧邻修饰的单个 item（mod/fn/const 等），
 * 保留换行符且绝不截断文件后续的生产代码。
 */
function stripRustCfgTestSection(src) {
  let out = src;
  const rx = /#\[cfg\(test\)\]/g;
  let m;
  const ranges = [];
  while ((m = rx.exec(src)) !== null) {
    const start = m.index;
    // 向前扫描至该 item 的 '{' 或 ';'
    let i = rx.lastIndex;
    let openBrace = -1;
    let semi = -1;
    while (i < src.length) {
      if (src[i] === '{') {
        openBrace = i;
        break;
      }
      if (src[i] === ';') {
        semi = i;
        break;
      }
      i++;
    }
    let end = rx.lastIndex;
    if (semi !== -1 && (openBrace === -1 || semi < openBrace)) {
      end = semi + 1;
    } else if (openBrace !== -1) {
      let depth = 0;
      for (let k = openBrace; k < src.length; k++) {
        if (src[k] === '{') depth++;
        else if (src[k] === '}') {
          depth--;
          if (depth === 0) {
            end = k + 1;
            break;
          }
        }
      }
    }
    ranges.push([start, end]);
    rx.lastIndex = end;
  }
  if (ranges.length === 0) return out;
  const chars = [...src];
  for (const [s, e] of ranges) {
    for (let k = s; k < e && k < chars.length; k++) {
      if (chars[k] !== '\n') chars[k] = ' ';
    }
  }
  return chars.join('');
}

/**
 * 扫描单个文件的 Rule-H1 (进程内 Shell 扩展/文件对话框加载器) 命中记录
 */
export function scanFileH1InprocShell(rel, rawSrc, options = {}) {
  const exemptFiles = options.workerExemptFiles ?? WORKER_EXEMPT_FILES;
  const exemptFuncsMap = options.workerExemptFunctions ?? WORKER_EXEMPT_FUNCTIONS;

  if (exemptFiles.has(rel)) {
    return { hits: [], exemptCount: 0, fileExempt: true };
  }

  const effectiveSrc = rel.endsWith('.rs') ? stripRustCfgTestSection(rawSrc) : rawSrc;
  const clean = stripCommentsAndStringsKeepLines(effectiveSrc);
  const exemptRanges = findFunctionBodyRanges(clean, exemptFuncsMap[rel] || []);

  const hits = [];
  let exemptCount = 0;
  H1_CALL_RE.lastIndex = 0;

  let m;
  while ((m = H1_CALL_RE.exec(clean)) !== null) {
    const token = m[1];
    const idx = m.index;
    const lineStart = clean.lastIndexOf('\n', idx - 1) + 1;
    const linePrefix = clean.slice(lineStart, idx);
    // 跳过 Rust `extern "system" { fn SHGetFileInfoW(...); }` FFI 函数签名声明
    if (/\bfn\s+$/.test(linePrefix)) {
      continue;
    }
    const symbol = token.replace(/(?:\s*::\s*<[^;\n]*?>)?\s*\($/, '');

    if (isIndexInRanges(idx, exemptRanges)) {
      exemptCount++;
      continue;
    }

    if (symbol.startsWith('SHGetFileInfo')) {
      const openIdx = idx + token.lastIndexOf('(');
      const argsText = extractBalancedParenArgs(clean, openIdx);
      if (/\bSHGFI_USEFILEATTRIBUTES\b/.test(argsText)) {
        exemptCount++;
        continue;
      }
    }

  const lineNo = getLineNumber(clean, idx);
    hits.push({ rel, lineNo, symbol });
  }

  const cleanWithStrings = stripCommentsOnlyKeepLines(effectiveSrc);
  H1_GETPROCADDRESS_SYMBOL_RE.lastIndex = 0;
  let gm;
  while ((gm = H1_GETPROCADDRESS_SYMBOL_RE.exec(cleanWithStrings)) !== null) {
    const symbol = gm[1];
    const idx = gm.index;
    if (isIndexInRanges(idx, exemptRanges)) {
      exemptCount++;
      continue;
    }
    const lineNo = getLineNumber(cleanWithStrings, idx);
    if (!hits.some((h) => h.lineNo === lineNo && h.symbol === symbol)) {
      hits.push({ rel, lineNo, symbol });
    }
  }

  return { hits, exemptCount, fileExempt: false };
}

/**
 * 扫描单个文件的 Rule-H2 (原始线程句柄 API) 命中与合规情况
 */
export function scanFileH2RawThreads(rel, rawSrc) {
  const effectiveSrc = rel.endsWith('.rs') ? stripRustCfgTestSection(rawSrc) : rawSrc;
  const clean = stripCommentsAndStringsKeepLines(effectiveSrc);
  const hasCloseOrRaii = /\b(?:CloseHandle|ScopedHandle|UniqueHandle|OwnedHandle|wil::unique_handle)\b/.test(clean);

  const hits = [];
  const discarded = [];
  const missingClose = [];

  H2_RAW_THREAD_RE.lastIndex = 0;
  let m;
  while ((m = H2_RAW_THREAD_RE.exec(clean)) !== null) {
    const symbol = m[1];
    const idx = m.index;
    const lineNo = getLineNumber(clean, idx);
    hits.push({ rel, lineNo, symbol });

    // 向前追溯至语句起点（; / { / }），判断是否丢弃了返回的 HANDLE
    let stmtStart = idx;
    while (stmtStart > 0) {
      const ch = clean[stmtStart - 1];
      if (ch === ';' || ch === '{' || ch === '}') break;
      stmtStart--;
    }
    const prefix = clean.slice(stmtStart, idx).trim();
    const isVoidCast = /^\(\s*void\s*\)$/.test(prefix) || /^static_cast\s*<\s*void\s*>\s*\($/.test(prefix);
    const hasCapture =
      !isVoidCast &&
      (/(?:=|return\b|reset\s*\(|Reset\s*\(|Attach\s*\(|emplace|push_back|\(\s*$|,\s*$)/.test(prefix) ||
        /\b(?:ScopedHandle|UniqueHandle|OwnedHandle|HANDLE|uintptr_t)\b/.test(prefix));

    if (!hasCapture) {
      discarded.push({ rel, lineNo, symbol });
    }
    if (!hasCloseOrRaii) {
      missingClose.push({ rel, lineNo, symbol });
    }
  }

  return { hits, discarded, missingClose };
}

/**
 * 扫描单个 C++ 文件的 Rule-H3 (ComPtr::GetAddressOf 误用三子类)
 */
export function scanFileH3ComPtr(rel, rawSrc) {
  const clean = stripCommentsAndStringsKeepLines(rawSrc);
  const lines = clean.split(/\r?\n/);

  const h3aLoop = [];
  const h3bDup = [];
  const h3cUnguarded = [];

  const stack = [
    {
      isLoop: false,
      isOnceGuard: false,
      declaredVars: new Set(),
      seenGetAddr: new Map(),
      ifNullVars: new Set(),
    },
  ];
  let pendingLoop = false;
  let pendingOnceGuard = false;
  let pendingIfNull = new Set();

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const trimmed = line.trim();
    const lineNo = i + 1;
    const top = stack[stack.length - 1];

    // 1. 记录当前块内声明的 ComPtr 多变量与局部对象
    for (const dm of line.matchAll(/\bComPtr\s*<[^>]+>\s+([^;{}()=]+)/g)) {
      for (const part of dm[1].split(',')) {
        const nm = part.trim().match(/^([A-Za-z_][A-Za-z0-9_]*)/);
        if (nm) top.declaredVars.add(nm[1]);
      }
    }
    const localDeclM = trimmed.match(
      /^(?:const\s+)?(?:[A-Za-z_][A-Za-z0-9_:<>]*\s+)([A-Za-z_][A-Za-z0-9_]*)\s*(?:;|\{|=(?!=))/,
    );
    if (localDeclM && !/^(?:return|case|else|delete|co_return|co_await|goto|throw)$/.test(localDeclM[1])) {
      top.declaredVars.add(localDeclM[1]);
    }

    // 2. 识别 Reset() / reset() / ReleaseAndGetAddressOf() / = nullptr 清除重复状态
    for (const rm of line.matchAll(
      /\b((?:this->)?[A-Za-z_][A-Za-z0-9_]*(?:(?:\.|->)[A-Za-z_][A-Za-z0-9_]*)*)\s*(?:\.\s*(?:Reset|reset|ReleaseAndGetAddressOf)\s*\(|=\s*nullptr\b)/g,
    )) {
      const target = rm[1].replace(/^this->/, '');
      for (const sc of stack) {
        for (const k of [...sc.seenGetAddr.keys()]) {
          if (k === target || k.startsWith(`${target}.`) || k.startsWith(`${target}->`)) {
            sc.seenGetAddr.delete(k);
          }
        }
      }
    }

    // 3. 精确识别循环头（排除 do { ... } while (...) 的尾判断）
    let sameLineLoopBody = false;
    if (/(?:^|[;{}])\s*(?:for|while)\s*\(/.test(line) && !/\}\s*while\s*\(/.test(line)) {
      pendingLoop = true;
      // 处理无大括号的单行循环语句，例如 `for (int i = 0; i < 3; ++i) ext.GetAddressOf();`
      if (!line.includes('{') && /\.GetAddressOf\s*\(/.test(line)) {
        sameLineLoopBody = true;
      }
    } else if (/(?:^|[;{}])\s*do\b/.test(line)) {
      pendingLoop = true;
    }

    // 4. 识别一次性初始化哨兵与空值守卫
    if (/\bif\s*\([^)]*!\s*m_[A-Za-z0-9_]*(?:Initialized|Init|Created)\b/.test(line)) {
      pendingOnceGuard = true;
    }
    for (const im of line.matchAll(
      /\bif\s*\([^)]*(?:!\s*((?:this->)?m_[A-Za-z0-9_]*(?:(?:\.|->)[A-Za-z0-9_]+)*)|((?:this->)?m_[A-Za-z0-9_]*(?:(?:\.|->)[A-Za-z0-9_]+)*)\s*==\s*nullptr|nullptr\s*==\s*((?:this->)?m_[A-Za-z0-9_]*(?:(?:\.|->)[A-Za-z0-9_]+)*))/g,
    )) {
      const v = (im[1] || im[2] || im[3] || '').replace(/^this->/, '');
      if (v) pendingIfNull.add(v);
    }

    // 5. 逐个检查完整接收者链上的 .GetAddressOf()
    for (const gm of line.matchAll(
      /\b((?:this->)?[A-Za-z_][A-Za-z0-9_]*(?:(?:\.|->)[A-Za-z_][A-Za-z0-9_]*)*)\s*\.\s*GetAddressOf\s*\(\s*\)/g,
    )) {
      const rawExpr = gm[1];
      const expr = rawExpr.replace(/^this->/, '');
      const rootIdent = expr.split(/\.|->/)[0];
      const isMember = rawExpr.startsWith('this->') || rootIdent.startsWith('m_');

      let insideLoop = sameLineLoopBody;
      if (!insideLoop) {
        for (let s = stack.length - 1; s >= 0; s--) {
          if (stack[s].declaredVars.has(rootIdent)) break;
          if (stack[s].isLoop) {
            insideLoop = true;
            break;
          }
        }
      }
      const insideOnce = pendingOnceGuard || stack.some((s) => s.isOnceGuard);

      const lookbackSlice = lines.slice(Math.max(0, i - 25), i + 1).join('\n');
      const exprEsc = escapeRegex(expr);
      const rootEsc = escapeRegex(rootIdent);
      const hasRecentReset =
        new RegExp(`\\b${exprEsc}\\s*\\.\\s*(?:Reset|reset)\\s*\\(`).test(lookbackSlice) ||
        new RegExp(`\\b${rootEsc}\\s*\\.\\s*(?:Reset|reset)\\s*\\(`).test(lookbackSlice) ||
        new RegExp(`\\b${exprEsc}\\s*=\\s*nullptr\\b`).test(lookbackSlice);
      const hasBulkReset =
        /\b(?:release|discard|reset|destroy|clear)(?:Device|D2D|D3D|Render|Dx|Com|All)?Resources?\s*\(/i.test(
          lookbackSlice,
        );

      let inIfNull = pendingIfNull.has(expr) || pendingIfNull.has(rootIdent);
      for (const sc of stack) {
        if (sc.ifNullVars.has(expr) || sc.ifNullVars.has(rootIdent)) inIfNull = true;
      }

      if (insideLoop && !insideOnce && !hasRecentReset && !inIfNull) {
        h3aLoop.push({ rel, lineNo, expr });
      }

      if (top.seenGetAddr.has(expr)) {
        h3bDup.push({ rel, lineNo, expr, prevLineNo: top.seenGetAddr.get(expr) });
      } else {
        top.seenGetAddr.set(expr, lineNo);
      }

      if (isMember) {
        const guardWindow = lines.slice(Math.max(0, i - 6), i + 1).join('\n');
        const hasEarlyReturnGuard =
          new RegExp(`\\bif\\s*\\(\\s*${exprEsc}\\s*\\)\\s*return\\b`).test(guardWindow) ||
          new RegExp(`\\bif\\s*\\(\\s*${exprEsc}\\s*!=\\s*nullptr\\s*\\)\\s*return\\b`).test(guardWindow);
        if (!inIfNull && !insideOnce && !hasRecentReset && !hasBulkReset && !hasEarlyReturnGuard) {
          h3cUnguarded.push({ rel, lineNo, expr });
        }
      }
    }

    // 6. 推进大括号词法栈
    for (const ch of line) {
      if (ch === '{') {
        stack.push({
          isLoop: pendingLoop,
          isOnceGuard: pendingOnceGuard,
          declaredVars: new Set(),
          seenGetAddr: new Map(),
          ifNullVars: new Set(pendingIfNull),
        });
        pendingLoop = false;
        pendingOnceGuard = false;
        pendingIfNull.clear();
      } else if (ch === '}') {
        if (stack.length > 1) stack.pop();
      }
    }
    if (trimmed.endsWith(';')) {
      pendingLoop = false;
      pendingOnceGuard = false;
      pendingIfNull.clear();
    }
  }

  return { h3aLoop, h3bDup, h3cUnguarded };
}

/**
 * 解析 CSV 行（支持双引号字段）
 */
function parseCsvLine(line) {
  const cells = [];
  let cur = '';
  let inQuotes = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (inQuotes) {
      if (ch === '"' && line[i + 1] === '"') {
        cur += '"';
        i++;
      } else if (ch === '"') {
        inQuotes = false;
      } else {
        cur += ch;
      }
    } else if (ch === '"') {
      inQuotes = true;
    } else if (ch === ',') {
      cells.push(cur);
      cur = '';
    } else {
      cur += ch;
    }
  }
  cells.push(cur);
  return cells;
}

/**
 * Rule-H4: 校验 tests/benchmark/scenarios_registry.json Schema、资产与竞品基线一致性
 */
export function validateBenchmarkRegistry(repoRoot, options = {}) {
  const relPath = options.registryRelPath || 'tests/benchmark/scenarios_registry.json';
  const absPath = path.join(repoRoot, relPath);
  const errors = [];
  const warnings = [];

  if (!fs.existsSync(absPath)) {
    if (options.requireRegistry) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 缺失声明式压测注册表: ${relPath}`);
    }
    return { checked: false, scenarioCount: 0, errors, warnings };
  }

  let registry;
  try {
    registry = JSON.parse(fs.readFileSync(absPath, 'utf8'));
  } catch (err) {
    errors.push(`[Rule-H4-BenchmarkRegistry] ${relPath} 不是合法 JSON: ${err.message}`);
    return { checked: true, scenarioCount: 0, errors, warnings };
  }

  if (registry.$schemaVersion !== 1) {
    errors.push(`[Rule-H4-BenchmarkRegistry] $schemaVersion 必须为 1，实际为 ${JSON.stringify(registry.$schemaVersion)}`);
  }

  const leakDefaults = registry?.defaults?.leakSlope;
  if (!leakDefaults || typeof leakDefaults !== 'object') {
    errors.push('[Rule-H4-BenchmarkRegistry] 缺失 defaults.leakSlope 配置块');
  } else {
    for (const key of ['warmupIterations', 'measuredIterations', 'maxHandlesPerIter', 'maxEventHandlesPerIter', 'maxGdiPerIter', 'maxUserPerIter']) {
      if (typeof leakDefaults[key] !== 'number' || Number.isNaN(leakDefaults[key]) || leakDefaults[key] < 0) {
        errors.push(`[Rule-H4-BenchmarkRegistry] defaults.leakSlope.${key} 必须为非负数字`);
      }
    }
    if (leakDefaults.warmupIterations < 1) {
      errors.push('[Rule-H4-BenchmarkRegistry] defaults.leakSlope.warmupIterations 必须 >= 1（确保预热后再测 N 轮增量斜率，避免冷态温热缓存误判）');
    }
  }

  // 校验 profiles 与 extends 无环且引用存在
  const profiles = registry.profiles;
  if (!profiles || typeof profiles !== 'object' || Object.keys(profiles).length === 0) {
    errors.push('[Rule-H4-BenchmarkRegistry] profiles 必须为非空对象');
  } else {
    for (const [pKey, pDef] of Object.entries(profiles)) {
      if (!pDef || typeof pDef !== 'object' || typeof pDef.label !== 'string' || !pDef.label.trim()) {
        errors.push(`[Rule-H4-BenchmarkRegistry] profile "${pKey}" 缺失有效 label`);
      }
      const seen = new Set([pKey]);
      let cur = pDef?.extends;
      while (cur) {
        if (!Object.prototype.hasOwnProperty.call(profiles, cur)) {
          errors.push(`[Rule-H4-BenchmarkRegistry] profile "${pKey}" extends 指向不存在的 "${cur}"`);
          break;
        }
        if (seen.has(cur)) {
          errors.push(`[Rule-H4-BenchmarkRegistry] profile "${pKey}" 存在循环 extends 继承`);
          break;
        }
        seen.add(cur);
        cur = profiles[cur]?.extends;
      }
    }
  }

  // 加载 assets_kit 清单与竞品基线 CSV（若本地大素材目录被 .gitignore 排除于干净 CI 环境，
  // 仍强校验 Schema / Profile / ID 唯一 / 动作原语白名单，仅在本地存在目录时核验磁盘素材与 CSV）
  const assetsRootRel = registry.assetsKitRoot || '';
  const assetsRootAbs = assetsRootRel ? path.resolve(repoRoot, assetsRootRel) : '';
  const hasAssetsKitDir = Boolean(assetsRootAbs) && fs.existsSync(assetsRootAbs);
  const manifestRel = registry.assetsManifest || '';
  const manifestAbs = manifestRel ? path.resolve(repoRoot, manifestRel) : '';
  let manifestAssetsSet = null;
  if (manifestRel && fs.existsSync(manifestAbs)) {
    try {
      const mJson = JSON.parse(fs.readFileSync(manifestAbs, 'utf8'));
      if (Array.isArray(mJson.assets_kit_manifest)) {
        manifestAssetsSet = new Set(
          mJson.assets_kit_manifest.map((it) => String(it.rel_path || '').replace(/\\/g, '/')),
        );
      }
    } catch (err) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 无法解析 assetsManifest (${manifestRel}): ${err.message}`);
    }
  } else if (manifestRel && hasAssetsKitDir) {
    errors.push(`[Rule-H4-BenchmarkRegistry] assetsManifest 指向不存在的文件: ${manifestRel}`);
  } else if (manifestRel && !hasAssetsKitDir) {
    warnings.push(`[INFO] [Rule-H4] 未检出本地大素材目录 (${assetsRootRel})，跳过磁盘素材与 CSV 实体核对`);
  }

  const baselineCsvRel = registry.competitorBaselineCsv || '';
  const baselineCsvAbs = baselineCsvRel ? path.resolve(repoRoot, baselineCsvRel) : '';
  let baselineKeys = null;
  if (baselineCsvRel && fs.existsSync(baselineCsvAbs)) {
    const csvLines = fs.readFileSync(baselineCsvAbs, 'utf8').split(/\r?\n/).filter((l) => l.trim());
    if (csvLines.length > 1) {
      const header = parseCsvLine(csvLines[0].replace(/^\uFEFF/, ''));
      const appIdx = header.indexOf('App');
      const scIdx = header.indexOf('Scenario');
      if (appIdx >= 0 && scIdx >= 0) {
        baselineKeys = new Set();
        for (let i = 1; i < csvLines.length; i++) {
          const cols = parseCsvLine(csvLines[i]);
          if (cols[appIdx] && cols[scIdx]) {
            baselineKeys.add(`${cols[appIdx]}::${cols[scIdx]}`);
          }
        }
      }
    }
  } else if (baselineCsvRel && hasAssetsKitDir) {
    errors.push(`[Rule-H4-BenchmarkRegistry] competitorBaselineCsv 指向不存在的文件: ${baselineCsvRel}`);
  }

  // 校验 scenarios 集合
  if (!Array.isArray(registry.scenarios) || registry.scenarios.length === 0) {
    errors.push('[Rule-H4-BenchmarkRegistry] scenarios 必须为非空数组');
    return { checked: true, scenarioCount: 0, errors, warnings };
  }

  const seenIds = new Set();
  const checkAssetRef = (scId, assetRel, fieldLabel) => {
    const norm = String(assetRel || '').replace(/\\/g, '/');
    if (!norm) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${scId} 的 ${fieldLabel} 包含空资产路径`);
      return;
    }
    if (hasAssetsKitDir) {
      const fullAsset = path.resolve(assetsRootAbs, norm);
      if (!fs.existsSync(fullAsset)) {
        errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${scId} 引用了不存在的资产文件: ${assetsRootRel}/${norm}`);
      }
    }
    if (manifestAssetsSet && !manifestAssetsSet.has(norm)) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${scId} 引用的资产 ${norm} 未在 ${manifestRel} 清单中登记 SHA-256`);
    }
  };

  const checkStepList = (scId, list, listName) => {
    if (list === undefined) return;
    if (!Array.isArray(list)) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${scId}.${listName} 必须为数组`);
      return;
    }
    for (let idx = 0; idx < list.length; idx++) {
      const step = list[idx];
      if (!step || typeof step !== 'object' || typeof step.action !== 'string') {
        errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${scId}.${listName}[${idx}] 缺失合法 action`);
        continue;
      }
      if (!SUPPORTED_BENCHMARK_ACTIONS.has(step.action)) {
        errors.push(
          `[Rule-H4-BenchmarkRegistry] 场景 ${scId}.${listName}[${idx}] 使用了未登记动作原语 "${step.action}"（允许集合: ${[...SUPPORTED_BENCHMARK_ACTIONS].join(', ')}）`,
        );
      }
      if (
        (step.action === 'open_asset' ||
          step.action === 'open_calibrated_stage' ||
          step.action === 'open_calibrated_image' ||
          step.action === 'clipboard_inject') &&
        step.asset
      ) {
        checkAssetRef(scId, step.asset, `${listName}[${idx}].asset`);
      }
    }
  };

  for (let i = 0; i < registry.scenarios.length; i++) {
    const sc = registry.scenarios[i];
    if (!sc || typeof sc !== 'object') {
      errors.push(`[Rule-H4-BenchmarkRegistry] scenarios[${i}] 必须为对象`);
      continue;
    }
    const id = String(sc.id || '').trim();
    if (!id) {
      errors.push(`[Rule-H4-BenchmarkRegistry] scenarios[${i}] 缺失 id`);
      continue;
    }
    if (seenIds.has(id)) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 检测到重复场景 id: "${id}"`);
    }
    seenIds.add(id);

    if (typeof sc.scenarioName !== 'string' || !sc.scenarioName.trim()) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${id} 缺失 scenarioName`);
    }
    if (!VALID_MEASURE_MODES.has(sc.measureMode)) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${id} 的 measureMode "${sc.measureMode}" 非法`);
    }
    if (!profiles || !Object.prototype.hasOwnProperty.call(profiles, sc.profile)) {
      errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${id} 引用了不存在的 profile "${sc.profile}"`);
    }

    if (Array.isArray(sc.assets)) {
      for (const a of sc.assets) {
        checkAssetRef(id, a, 'assets');
      }
    }

    checkStepList(id, sc.setupSteps, 'setupSteps');
    checkStepList(id, sc.steps, 'steps');
    checkStepList(id, sc.teardownSteps, 'teardownSteps');

    if (sc.validityAssertions !== undefined) {
      if (!sc.validityAssertions || typeof sc.validityAssertions !== 'object' || Array.isArray(sc.validityAssertions)) {
        errors.push(`[Rule-H4-BenchmarkRegistry] 场景 ${id}.validityAssertions 必须为对象`);
      } else if (!SUPPORTED_VALIDITY_ASSERTION_KINDS.has(sc.validityAssertions.kind)) {
        errors.push(
          `[Rule-H4-BenchmarkRegistry] 场景 ${id}.validityAssertions.kind "${sc.validityAssertions.kind}" 非法（允许集合: ${[...SUPPORTED_VALIDITY_ASSERTION_KINDS].join(', ')}）`,
        );
      }
    }

    if (Array.isArray(sc.competitorMatches) && baselineKeys) {
      for (const cm of sc.competitorMatches) {
        const key = `${cm?.app || ''}::${cm?.scenario || ''}`;
        if (!baselineKeys.has(key)) {
          errors.push(
            `[Rule-H4-BenchmarkRegistry] 场景 ${id} 的竞品基线引用 (${cm?.app} / ${cm?.scenario}) 在 ${baselineCsvRel} 中不存在`,
          );
        }
      }
    }
  }

  return { checked: true, scenarioCount: registry.scenarios.length, errors, warnings };
}

/**
 * 完整执行资源卫生门禁（可编程调用，供 node:test 隔离验证与 CLI 主入口复用）
 */
export function runResourceHygieneAudit(repoRoot, options = {}) {
  const srcRoot = path.join(repoRoot, 'src');
  const cratesRoot = path.join(repoRoot, 'crates');
  const ratchetMaxViolations = options.ratchetMaxViolations ?? RATCHET_MAX_VIOLATIONS;
  const legacyShellCeilings = options.legacyInprocShellCeilings ?? LEGACY_INPROC_SHELL_CEILINGS;
  const companionShellCeilings = options.companionProcessShellCeilings ?? COMPANION_PROCESS_SHELL_CEILINGS;
  const legacyRawThreadCeilings = options.legacyRawThreadCeilings ?? LEGACY_RAW_THREAD_CEILINGS;
  const legacyH3cCeilings = options.legacyH3cCeilings ?? LEGACY_UNGUARDED_MEMBER_GETADDRESSOF_CEILINGS;

  const violations = [];
  const infos = [];

  const allSourceFiles = [
    ...walkFiles(srcRoot, ['.cpp', '.h', '.hpp', '.c', '.rs']),
    ...walkFiles(cratesRoot, ['.cpp', '.h', '.hpp', '.c', '.rs']),
  ].sort();

  if (allSourceFiles.length === 0) {
    violations.push('[Fail-Closed] 资源卫生门禁未扫描到任何源码文件，禁止空扫描放行');
  }

  let mainProcessShellTotal = 0;
  let companionProcessShellTotal = 0;
  let rawThreadTotal = 0;
  let h3aTotal = 0;
  let h3bTotal = 0;
  let h3cTotal = 0;
  let scannedCpp = 0;
  let scannedRust = 0;

  for (const abs of allSourceFiles) {
    const rel = path.relative(repoRoot, abs).replace(/\\/g, '/');
    const isRust = rel.endsWith('.rs');
    if (isRust) scannedRust++;
    else scannedCpp++;

    const rawSrc = fs.readFileSync(abs, 'utf8');

    // ── Rule-H1: 进程内 Shell 扩展加载器 ────────────────────────────────────
    const h1 = scanFileH1InprocShell(rel, rawSrc, options);
    const isCompanion = Object.prototype.hasOwnProperty.call(companionShellCeilings, rel) ||
      rel.startsWith('src/viewer/') ||
      rel.startsWith('src/ui_gpui/') ||
      rel.startsWith('crates/t3k-overlay-host/') ||
      rel.startsWith('crates/t3k-window-manager/') ||
      rel.startsWith('crates/t3k-graphics/') ||
      rel.startsWith('crates/t3k-media-worker/');

    if (isCompanion) {
      companionProcessShellTotal += h1.hits.length;
      const ceil = companionShellCeilings[rel] ?? 0;
      if (h1.hits.length > ceil) {
        const locs = h1.hits.map((h) => `L${h.lineNo}:${h.symbol}`).join(', ');
        violations.push(
          `[Rule-H1-InprocShellLoader] 伴生进程 ${rel} 命中 ${h1.hits.length} 处 Shell 加载器（棘轮上限 ${ceil}）[${locs}]，请保持仅降不升并优先使用 SHGFI_USEFILEATTRIBUTES 或短命隔离 Worker`,
        );
      } else if (ceil > 0 && h1.hits.length < ceil) {
        infos.push(`[INFO] [Ratchet-Tighten] Rule-H1 伴生进程 ${rel} 已降至 ${h1.hits.length}/${ceil}，可收紧棘轮上限`);
      }
    } else {
      mainProcessShellTotal += h1.hits.length;
      const ceil = legacyShellCeilings[rel] ?? 0;
      if (h1.hits.length > ceil) {
        const locs = h1.hits.map((h) => `L${h.lineNo}:${h.symbol}`).join(', ');
        violations.push(
          `[Rule-H1-InprocShellLoader] 主进程模块 ${rel} 命中 ${h1.hits.length} 处进程内 Shell/Dialog 加载器（棘轮上限 ${ceil}）[${locs}]，请改用 OutOfProcessFileDialog / OutOfProcessShellWorker 或附加 SHGFI_USEFILEATTRIBUTES`,
        );
      } else if (ceil > 0 && h1.hits.length < ceil) {
        infos.push(`[INFO] [Ratchet-Tighten] Rule-H1 主进程 ${rel} 已降至 ${h1.hits.length}/${ceil}，可收紧棘轮上限`);
      }
    }

    // ── Rule-H2: 原始线程句柄 API ───────────────────────────────────────────
    const h2 = scanFileH2RawThreads(rel, rawSrc);
    rawThreadTotal += h2.hits.length;
    for (const d of h2.discarded) {
      violations.push(
        `[Rule-H2-RawThreadHandle] ${d.rel}:${d.lineNo} 严禁丢弃 ${d.symbol} 返回的线程句柄（会直接制造永久 EXITED_ZOMBIE 句柄泄漏）`,
      );
    }
    for (const mc of h2.missingClose) {
      violations.push(
        `[Rule-H2-RawThreadHandle] ${mc.rel}:${mc.lineNo} 调用了 ${mc.symbol} 但同文件未检测到 CloseHandle 或 RAII 句柄封装`,
      );
    }
    const h2Ceil = legacyRawThreadCeilings[rel] ?? 0;
    if (h2.hits.length > h2Ceil) {
      const locs = h2.hits.map((h) => `L${h.lineNo}:${h.symbol}`).join(', ');
      violations.push(
        `[Rule-H2-RawThreadHandle] ${rel} 命中 ${h2.hits.length} 处原始线程 API（棘轮上限 ${h2Ceil}）[${locs}]，新增代码请统一改用 std::thread / std::jthread 或有界工作池`,
      );
    }

    // ── Rule-H3: C++ ComPtr::GetAddressOf 误用 ─────────────────────────────
    if (!isRust) {
      const h3 = scanFileH3ComPtr(rel, rawSrc);
      h3aTotal += h3.h3aLoop.length;
      h3bTotal += h3.h3bDup.length;
      h3cTotal += h3.h3cUnguarded.length;

      for (const hit of h3.h3aLoop) {
        violations.push(
          `[Rule-H3a-ComPtrLoopGetAddressOf] ${hit.rel}:${hit.lineNo} 循环体内对外层/成员 ComPtr "${hit.expr}" 调用 GetAddressOf() 且未前置 Reset()，请改用 ${hit.expr}.ReleaseAndGetAddressOf()`,
        );
      }
      for (const hit of h3.h3bDup) {
        violations.push(
          `[Rule-H3b-ComPtrDupGetAddressOf] ${hit.rel}:${hit.lineNo} 同作用域内对 "${hit.expr}" 重复调用 GetAddressOf()（前次位于 L${hit.prevLineNo} 且中间无 Reset()），请改用 ReleaseAndGetAddressOf()`,
        );
      }
      const h3cCeil = legacyH3cCeilings[rel] ?? 0;
      if (h3.h3cUnguarded.length > h3cCeil) {
        const locs = h3.h3cUnguarded.slice(0, 6).map((h) => `L${h.lineNo}:${h.expr}`).join(', ');
        violations.push(
          `[Rule-H3c-ComPtrUnguardedMember] ${rel} 检测到 ${h3.h3cUnguarded.length} 处无护栏成员 GetAddressOf()（棘轮上限 ${h3cCeil}）[${locs}]，请改用 ReleaseAndGetAddressOf() 或前置 Reset() / if (!m_x) 护栏`,
        );
      } else if (h3cCeil > 0 && h3.h3cUnguarded.length < h3cCeil) {
        infos.push(`[INFO] [Ratchet-Tighten] Rule-H3c ${rel} 无护栏成员 GetAddressOf() 已降至 ${h3.h3cUnguarded.length}/${h3cCeil}，可收紧棘轮`);
      }
    }
  }

  // Rule-H1 全局总棘轮校验（只允许减少，绝不允许增加）
  if (mainProcessShellTotal > ratchetMaxViolations) {
    violations.push(
      `[Rule-H1-InprocShellLoader] 主进程 Shell 加载器总计数 ${mainProcessShellTotal} 超过全局单向棘轮上限 RATCHET_MAX_VIOLATIONS=${ratchetMaxViolations}`,
    );
  } else if (mainProcessShellTotal < ratchetMaxViolations) {
    infos.push(
      `[INFO] [Ratchet-Tighten] Rule-H1 主进程遗留点位当前为 ${mainProcessShellTotal}/${ratchetMaxViolations}，可将 RATCHET_MAX_VIOLATIONS 收紧至 ${mainProcessShellTotal}`,
    );
  }

  // ── Rule-H4: 声明式基准注册表完整性校验 ──────────────────────────────────
  const h4 = validateBenchmarkRegistry(repoRoot, {
    requireRegistry: options.requireRegistry ?? true,
    registryRelPath: options.registryRelPath,
  });
  for (const err of h4.errors) {
    violations.push(err);
  }

  return {
    passed: violations.length === 0,
    violations,
    infos,
    stats: {
      scannedCpp,
      scannedRust,
      mainProcessShellTotal,
      ratchetMaxViolations,
      companionProcessShellTotal,
      rawThreadTotal,
      h3aTotal,
      h3bTotal,
      h3cTotal,
      h3cCeilingTotal: Object.values(legacyH3cCeilings).reduce((a, b) => a + b, 0),
      registryChecked: h4.checked,
      registryScenarioCount: h4.scenarioCount,
    },
  };
}

function parseCliArgs(argv) {
  let repoRoot = DEFAULT_REPO_ROOT;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--root' && argv[i + 1]) {
      repoRoot = path.resolve(argv[++i]);
    }
  }
  return { repoRoot };
}

function main() {
  const t0 = Date.now();
  const { repoRoot } = parseCliArgs(process.argv.slice(2));
  const result = runResourceHygieneAudit(repoRoot, { requireRegistry: true });
  const elapsed = Date.now() - t0;

  for (const info of result.infos) {
    console.log(info);
  }

  if (!result.passed) {
    console.error(`[ERROR] 资源卫生静态门禁拦截 ${result.violations.length} 处违规 (${elapsed}ms):`);
    for (const v of result.violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  const s = result.stats;
  if (s.scannedRust === 0) {
    console.error('[ERROR] [Fail-Closed] 资源卫生静态门禁未扫描到任何 Rust 生产/源码文件，禁止空扫描放行！');
    process.exit(1);
  }
  console.log(
    `[OK] 资源卫生静态门禁通过 (${elapsed}ms): cpp=${s.scannedCpp}, rust=${s.scannedRust}, H1主进程棘轮=${s.mainProcessShellTotal}/${s.ratchetMaxViolations} (伴生=${s.companionProcessShellTotal}), H2裸线程=${s.rawThreadTotal}/2, H3_ComPtr(loop=${s.h3aTotal}/0, dup=${s.h3bTotal}/0, member棘轮=${s.h3cTotal}/${s.h3cCeilingTotal}), H4基准注册表=${s.registryScenarioCount}场景`,
  );
}

const isDirectEntry =
  Boolean(process.argv[1]) && path.resolve(process.argv[1]) === path.resolve(__filename);
if (isDirectEntry) {
  main();
}
