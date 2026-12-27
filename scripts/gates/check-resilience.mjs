/**
 * check-resilience.mjs — Tools3000 防连坐（Blast-Radius Isolation）与防阻塞（Anti-Blocking）静态门禁
 *
 * 强制守护 7 重稳定性与抗阻塞底线（零外部 npm 依赖，纯 ASCII 状态输出，0 Emoji）：
 *   1. [Rule-R1] 底层键鼠钩子热路径零阻塞红线：禁止 SendMessageW / INFINITE 等待 / Sleep / CreateProcess / COM 激活 / trimWorkingSet
 *   2. [Rule-R2] 全仓跨进程无超时 SendMessageW 与 WaitFor* INFINITE 单向棘轮（只降不升，新文件/未登记文件 0 容忍）
 *   3. [Rule-R3] Rust window_kit 浮点动态 .clamp() 防连坐崩溃红线（严禁未护栏动态界 .clamp，统一走 clamp_finite_f32/f64 或显式守卫）
 *   4. [Rule-R4] C++ 锁内外部回调/跨进程消息 ABBA 死锁扫描（std::lock_guard/unique_lock 同块直调 EventBus::publish / MessageBridge::invokeHandler / SendMessage）
 *   5. [Rule-R5] 翻译与 IPC UTF-8 防连坐契约守卫（守护 #425：error_handler_t::replace 与按码点安全脱敏绝不回退）
 *   6. [Rule-R6] 严禁在含 COM/Shell 语义的线程或函数块中调用 .detach()（0 容忍零豁免，根治游离 STA 线程引发 FAST_FAIL_SET_CONTEXT_DENIED 崩溃）
 *   7. [Rule-R7] 严禁新增裸 ShellExecuteW / ShellExecuteExW / SHOpenFolderAndSelectItems 调用（仅允许隔离子进程 Worker 与既有受控适配层精确棘轮，只降不升）
 *   8. [Rule-R8] 全局低级键鼠钩子 (WH_KEYBOARD_LL / WH_MOUSE_LL) 单一归口守卫（仅允许 KeyboardHook/MouseHook/ScreenWindowPicker/window_kit）
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
const SRC_ROOT = path.join(REPO_ROOT, 'src');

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
  'src/core/hotkey/InputArbitrator.cpp',
  'src/core/hotkey/KeyboardHook.cpp',
  'src/core/hotkey/MouseHook.cpp',
  'src/gesture/MouseHook.cpp',
];

// ── Rule-R8: 全局低级键鼠钩子 (WH_KEYBOARD_LL / WH_MOUSE_LL) 单一归口守卫 ──────
// 仅允许以下 4 个文件存在全局低级钩子安装；其余任何文件一旦出现 WH_KEYBOARD_LL/WH_MOUSE_LL 或未授权全局钩子立即 Fail-Closed 拦截
const ALLOWED_GLOBAL_LL_HOOK_FILES = new Set([
  'src/core/hotkey/KeyboardHook.cpp',
  'src/core/hotkey/MouseHook.cpp',
  'src/core/utils/ScreenWindowPicker.cpp', // 唯一合法的有界会话模态钩子豁免项
  'src/window_kit/src/main.rs', // 独立进程 Tools3000_WindowKit.exe
]);

const ALLOWED_LOCAL_HOOK_IDS = new Set([
  'WH_MSGFILTER',
  'WH_SYSMSGFILTER',
  'WH_CBT',
  'WH_GETMESSAGE',
  'WH_CALLWNDPROC',
  'WH_CALLWNDPROCRET',
  'WH_MOUSE',
  'WH_KEYBOARD',
]);

const HOOK_FORBIDDEN_PATTERNS = [
  { name: 'SendMessageW/A', re: /\bSendMessage[AW]?\s*\(/ },
  { name: 'WaitFor* INFINITE', re: /\bWaitFor(?:Single|Multiple)Objects?\s*\([^;]*\bINFINITE\b/ },
  { name: 'Sleep / sleep_for', re: /\b(?:Sleep|sleep_for|sleep_until)\s*\(/ },
  { name: 'CreateProcess', re: /\bCreateProcess(?:WithToken)?[AW]?\s*\(/ },
  { name: 'ShellExecute', re: /\bShellExecute(?:Ex)?[AW]?\s*\(/ },
  { name: 'CoCreateInstance', re: /\bCoCreateInstance\s*\(/ },
  { name: 'trimWorkingSet', re: /\btrimWorkingSet\s*\(/ },
];

// ── Rule-R2: 全仓 C++ 外部风险 SendMessageW 与 WaitFor* INFINITE 单向棘轮 ──────
// 仅放行既有已评审点位（只降不升）；任何新增无超时跨进程 SendMessageW 或 INFINITE 等待直接阻断 CI
const SAFE_SELF_CONTROL_MSG_RE =
  /\b(?:BM_|EM_|CB_|LB_|TBM_|TVM_|LVM_|WM_SETFONT|WM_SETICON|WM_GETFONT|WM_GETICON|WM_UPDATEUISTATE|WM_CHANGEUISTATE|WM_SETREDRAW|WM_NCLBUTTONDOWN|WM_SYSCOMMAND|STM_|PBM_|SB_|HDM_|UDM_|TB_|RB_|TTM_|SBM_|WM_APP\b)/;

const LEGACY_SENDMESSAGE_CEILINGS = {
  'src/capture/pin/PinGroupBarOverlay.cpp': 1,
  'src/capture/pin/PinNotePopup.cpp': 1,
  'src/capture/pin/PinWindowZoom.cpp': 1,
};

const LEGACY_WAIT_INFINITE_CEILINGS = {
  'src/common/CaptureWorkerCommon.h': 1,
  'src/capture/pin/PinZoomStage.h': 1,
  'src/capture/recorder/StudioTimeline.cpp': 1,
  'src/core/config/ConfigManager.cpp': 1,
  'src/core/ipc/MessageBridgeSystemHandlers.cpp': 1,
  'src/core/ipc/WindowKitController.cpp': 1,
  'src/service/main.cpp': 1,
  'src/ui/NativeUiHostClient.cpp': 1,
};

// ── Rule-R7: 禁止新增裸 ShellExecuteW / ShellExecuteExW / SHOpenFolderAndSelectItems 单向棘轮 ──
// 所有新代码必须通过 WinUtils::openUrl/openFile/openProgram/openDirectory/revealItemInFolder/showFileProperties
// 或 OutOfProcessShellWorker 隔离短命子进程通道执行；此处仅登记隔离 Worker 本体与既有受控适配层的精确上限（只降不升）。
const RAW_SHELLEXECUTE_CALL_RE = /\b(?:ShellExecute(?:Ex)?[AW]|SHOpenFolderAndSelectItems)\s*\(/g;

const LEGACY_RAW_SHELLEXECUTE_CEILINGS = {
  // 隔离短命 Shell Worker 本体与核心受控兜底实现
  'src/core/utils/OutOfProcessShellWorker.cpp': 3,
  'src/core/utils/WinUtilsShell.cpp': 2,
  // 既有受控适配层与提权/脚本边界（只降不升）
  'src/core/ipc/MessageBridgeBackupHandlers.cpp': 1,
  'src/core/ipc/MessageBridgeConfigHandlers.cpp': 1,
  'src/core/ipc/MessageBridgeSystemHandlers.cpp': 4,
  'src/core/lua/LuaEngine.cpp': 1,
  'src/core/update/UpdateChecker.cpp': 2,
  'src/core/utils/FileLocksmithEngine.cpp': 2,
  'src/core/utils/FileManagerLauncher.cpp': 1,
  'src/core/utils/WindowContextResolver.cpp': 2,
  'src/keyboard_remapper/KeyboardRemapper.cpp': 1,
  'src/search/SearchPlugin.cpp': 1,
  'src/search/SystemCommandCatalog.cpp': 1,
  'src/ui/QuickLookWindow.cpp': 1,
  'src/host/ManagedChildRegistry.cpp': 2,
};

// ── Rule-R6: 零容忍禁令 — COM / Shell 语义线程块严禁 .detach()（不允许任何棘轮豁免）──
const COM_OR_SHELL_SEMANTICS_RE =
  /\b(?:CoInitialize(?:Ex)?|ScopedStaComGuard|ShellExecute(?:Ex)?[AW]?|IShellDispatch\d*|IShellWindows|SHOpenFolder(?:AndSelectItems)?|SHParseDisplayName|SHGetFileInfo[AW]?|IContextMenu\d*)\b/;

function scanDetachedComThreads(rel, clean, violations) {
  if (!/\.detach\s*\(\s*\)/.test(clean)) return 0;

  const isShellLaunchModule =
    rel === 'src/core/utils/WinUtilsShell.cpp' ||
    rel === 'src/core/utils/WinUtilsShellWorkers.h';

  const reDetach = /\.detach\s*\(\s*\)/g;
  let m;
  let hits = 0;
  while ((m = reDetach.exec(clean)) !== null) {
    const pos = m.index;
    const lineNo = clean.slice(0, pos).split('\n').length;

    if (isShellLaunchModule) {
      hits++;
      violations.push(
        `[Rule-R6-NoDetachedComThread] ${rel}:${lineNo} Shell 启动核心模块严禁调用 .detach()（请统一收敛至受控有界工作队列）`,
      );
      continue;
    }

    const before = clean.slice(Math.max(0, pos - 8), pos).trim();
    let scopeText = '';
    if (before.endsWith('})')) {
      // 匿名 std::thread([...] { ... }).detach()：精确匹配对应 lambda 花括号体
      const closeBrace = clean.lastIndexOf('}', pos);
      if (closeBrace !== -1) {
        let depth = 0;
        let openBrace = closeBrace;
        for (let k = closeBrace; k >= 0; k--) {
          if (clean[k] === '}') depth++;
          else if (clean[k] === '{') {
            depth--;
            if (depth === 0) {
              openBrace = k;
              break;
            }
          }
        }
        scopeText = clean.slice(openBrace, pos);
      }
    } else {
      // 具名线程变量 <var>.detach()：回溯到所属函数内该 std::thread 构造体及同作用域代码
      const lookbackStart = Math.max(0, pos - 8000);
      const lookback = clean.slice(lookbackStart, pos);
      const stIdx = lookback.lastIndexOf('std::thread');
      if (stIdx !== -1) {
        scopeText = lookback.slice(stIdx);
      } else {
        // 无同窗 std::thread 声明时，退回到最近外层函数块
        let depth = 0;
        let blockStart = lookbackStart;
        for (let k = pos - 1; k >= lookbackStart; k--) {
          if (clean[k] === '}') depth++;
          else if (clean[k] === '{') {
            if (depth === 0) {
              blockStart = k;
              break;
            }
            depth--;
          }
        }
        scopeText = clean.slice(blockStart, pos);
      }
    }

    const comHit = scopeText.match(COM_OR_SHELL_SEMANTICS_RE);
    if (comHit) {
      hits++;
      violations.push(
        `[Rule-R6-NoDetachedComThread] ${rel}:${lineNo} 严禁在含 COM/Shell 语义 (${comHit[0]}) 的线程或函数块中调用 .detach()（零容忍，请改用受控有界工作队列或 WinUtils 隔离启动通道）`,
      );
    }
  }
  return hits;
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

function toRel(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
}

function stripCppCommentsKeepLines(src) {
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
        out += src[i] + src[i + 1];
        i += 2;
        continue;
      }
      if (src[i] === '"') inStr = false;
      out += src[i++];
      continue;
    }
    if (inChar) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src[i] + src[i + 1];
        i += 2;
        continue;
      }
      if (src[i] === '\'') inChar = false;
      out += src[i++];
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '/') {
      while (i < n && src[i] !== '\n') i++;
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '*') {
      inBlock = true;
      out += '  ';
      i += 2;
      continue;
    }
    if (src[i] === '"') inStr = true;
    else if (src[i] === '\'') inChar = true;
    out += src[i++];
  }
  return out;
}

function stripRustCfgTestSection(src) {
  const idx = src.indexOf('#[cfg(test)]');
  return idx === -1 ? src : src.slice(0, idx);
}

function stripCommentsAndStringsKeepLines(src, isRust = false) {
  let out = '';
  let i = 0;
  let inStr = false;
  let inChar = false;
  let inBlock = false;
  let rawHashes = -1;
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
    if (rawHashes >= 0) {
      if (src[i] === '"') {
        let ok = true;
        for (let k = 0; k < rawHashes; k++) {
          if (src[i + 1 + k] !== '#') {
            ok = false;
            break;
          }
        }
        if (ok) {
          out += ' ';
          for (let k = 0; k < rawHashes; k++) out += ' ';
          i += 1 + rawHashes;
          rawHashes = -1;
          continue;
        }
      }
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (inStr) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src[i + 1] === '\n' ? '\n' : '  ';
        i += 2;
        continue;
      }
      if (src[i] === '"') inStr = false;
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (inChar) {
      if (src[i] === '\\' && i + 1 < n) {
        out += src[i + 1] === '\n' ? '\n' : '  ';
        i += 2;
        continue;
      }
      if (src[i] === '\'') inChar = false;
      out += src[i] === '\n' ? '\n' : ' ';
      i++;
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '/') {
      while (i < n && src[i] !== '\n') i++;
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '*') {
      inBlock = true;
      out += '  ';
      i += 2;
      continue;
    }
    if (isRust && (src[i] === 'r' || (src[i] === 'b' && src[i + 1] === 'r')) && (i === 0 || !/[A-Za-z0-9_]/.test(src[i - 1]))) {
      let p = src[i] === 'b' ? i + 2 : i + 1;
      let hashes = 0;
      while (p < n && src[p] === '#') {
        hashes++;
        p++;
      }
      if (src[p] === '"') {
        rawHashes = hashes;
        out += ' '.repeat(p - i + 1);
        i = p + 1;
        continue;
      }
    }
    if (src[i] === '"') {
      inStr = true;
      out += ' ';
      i++;
      continue;
    }
    if (src[i] === '\'') {
      if (isRust && i + 1 < n && /[A-Za-z_]/.test(src[i + 1]) && src[i + 2] !== '\'') {
        out += src[i++];
        continue;
      }
      inChar = true;
      out += ' ';
      i++;
      continue;
    }
    out += src[i++];
  }
  return out;
}

function scanGlobalLowLevelHooks(rel, rawSrc, violations) {
  if (ALLOWED_GLOBAL_LL_HOOK_FILES.has(rel)) return 0;
  const isRust = rel.endsWith('.rs');
  const codeOnly = stripCommentsAndStringsKeepLines(rawSrc, isRust);

  let hits = 0;
  const llHookIdRe = /\b(WH_KEYBOARD_LL|WH_MOUSE_LL)\b/g;
  let m;
  while ((m = llHookIdRe.exec(codeOnly)) !== null) {
    hits++;
    const lineNo = codeOnly.slice(0, m.index).split('\n').length;
    violations.push(
      `[Rule-R8-GlobalHookSingleOwner] ${rel}:${lineNo} 禁止在非归口白名单文件使用 ${m[1]}（所有全局低级输入钩子必须统一经 InputArbitrator 固定槽位接入）`,
    );
  }

  const setHookRe = /\b(SetWindowsHookEx(?:[AW])?)\s*\(/g;
  while ((m = setHookRe.exec(codeOnly)) !== null) {
    const openIdx = m.index + m[0].length - 1;
    let depth = 0;
    let firstArgEnd = -1;
    for (let k = openIdx; k < codeOnly.length; k++) {
      const ch = codeOnly[k];
      if (ch === '(') depth++;
      else if (ch === ')') {
        depth--;
        if (depth === 0) {
          firstArgEnd = k;
          break;
        }
      } else if (ch === ',' && depth === 1) {
        firstArgEnd = k;
        break;
      }
    }
    const firstArg = firstArgEnd > openIdx ? codeOnly.slice(openIdx + 1, firstArgEnd).trim() : '';
    const lineNo = codeOnly.slice(0, m.index).split('\n').length;
    if (!ALLOWED_LOCAL_HOOK_IDS.has(firstArg)) {
      hits++;
      violations.push(
        `[Rule-R8-GlobalHookSingleOwner] ${rel}:${lineNo} 检测到未授权的 ${m[1]}(${firstArg || '...'}) 调用（仅允许 CaptureColorDialog 等局部线程消息钩子或 4 个归口文件）`,
      );
    }
  }
  return hits;
}

function isSimpleNumericOrConst(expr) {
  const t = expr.trim().replace(/\s+as\s+[a-z0-9_]+$/i, '').trim();
  return (
    /^-?\d+(?:\.\d+)?(?:_?(?:f32|f64|i32|u32|i64|u64|isize|usize))?$/.test(t) ||
    /^[A-Z][A-Z0-9_]*$/.test(t)
  );
}

function main() {
  const t0 = Date.now();
  const violations = [];

  // ── 1. Rule-R1: 底层钩子热路径零阻塞 ────────────────────────────────────────
  for (const rel of HOOK_HOT_PATH_FILES) {
    const abs = path.join(REPO_ROOT, rel);
    if (!fs.existsSync(abs)) continue;
    const lines = stripCppCommentsKeepLines(fs.readFileSync(abs, 'utf8')).split(/\r?\n/);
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

  // ── 2. Rule-R2 / Rule-R6 / Rule-R7: C++ 阻塞调用、游离 COM 线程与裸 ShellExecute 单向棘轮 ──
  const cppFiles = walkFiles(SRC_ROOT, ['.cpp', '.h', '.hpp']);
  let scannedCpp = 0;
  let totalSendMsg = 0;
  let totalWaitInf = 0;
  let totalDetachedCom = 0;
  let totalRawShellExec = 0;
  let totalDisallowedGlobalHooks = 0;
  const totalRawShellExecCeiling = Object.values(LEGACY_RAW_SHELLEXECUTE_CEILINGS).reduce((a, b) => a + b, 0);

  for (const abs of cppFiles) {
    scannedCpp++;
    const rel = toRel(abs);
    const raw = fs.readFileSync(abs, 'utf8');
    totalDisallowedGlobalHooks += scanGlobalLowLevelHooks(rel, raw, violations);
    const clean = stripCppCommentsKeepLines(raw);
    const lines = clean.split(/\r?\n/);
    let sendMsgCount = 0;
    let waitInfCount = 0;

    // ── 6. Rule-R6: 零容忍禁止含 COM/Shell 语义的线程/函数块调用 .detach() ──────
    totalDetachedCom += scanDetachedComThreads(rel, clean, violations);

    // ── 7. Rule-R7: 严禁新增裸 ShellExecuteW/ShellExecuteExW/SHOpenFolderAndSelectItems ──
    if (!rel.startsWith('src/viewer/')) {
      const rawShellMatches = clean.match(RAW_SHELLEXECUTE_CALL_RE);
      const rawShellCount = rawShellMatches ? rawShellMatches.length : 0;
      totalRawShellExec += rawShellCount;
      const rawShellCeil = LEGACY_RAW_SHELLEXECUTE_CEILINGS[rel] ?? 0;
      if (rawShellCount > rawShellCeil) {
        violations.push(
          `[Rule-R7-NoRawShellExecute] ${rel} 检测到 ${rawShellCount} 处裸 ShellExecuteW/ShellExecuteExW/SHOpenFolderAndSelectItems（棘轮上限 ${rawShellCeil}），请改用 WinUtils::openUrl/openFile/openProgram/openDirectory/revealItemInFolder/showFileProperties 或 OutOfProcessShellWorker 隔离通道`,
        );
      }
    }

    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (/\bSendMessage[AW]?\s*\(/.test(line) && !SAFE_SELF_CONTROL_MSG_RE.test(line)) {
        sendMsgCount++;
      }
      if (/\bWaitFor(?:Single|Multiple)Objects?\s*\([^;]*\bINFINITE\b/.test(line)) {
        waitInfCount++;
      }
    }

    totalSendMsg += sendMsgCount;
    totalWaitInf += waitInfCount;

    const sendCeil = LEGACY_SENDMESSAGE_CEILINGS[rel] ?? 0;
    if (sendMsgCount > sendCeil) {
      violations.push(
        `[Rule-R2-SendMessageBlocking] ${rel} 检测到 ${sendMsgCount} 处无超时 SendMessageW/A（棘轮上限 ${sendCeil}），请改用 SendMessageTimeoutW(..., SMTO_ABORTIFHUNG, ...) 或 PostMessageW`,
      );
    }
    const waitCeil = LEGACY_WAIT_INFINITE_CEILINGS[rel] ?? 0;
    if (waitInfCount > waitCeil) {
      violations.push(
        `[Rule-R2-InfiniteWait] ${rel} 检测到 ${waitInfCount} 处 WaitFor*(..., INFINITE)（棘轮上限 ${waitCeil}），请配置显式有界超时并优雅降级`,
      );
    }

    // ── 4. Rule-R4: 锁内直调跨进程/总线回调防 ABBA 死锁 ───────────────────────
    // 追踪最小词法块：仅当同一 {} 作用域内先持锁，且后续仍在同一块内直调 EventBus::publish / SendMessage / invokeHandler 时告警
    let braceDepth = 0;
    const lockedDepths = new Set();
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      const opens = (line.match(/\{/g) || []).length;
      const closes = (line.match(/\}/g) || []).length;
      if (/\bstd::(?:lock_guard|unique_lock|scoped_lock)\b/.test(line) && !/\.unlock\s*\(/.test(line)) {
        lockedDepths.add(braceDepth);
      }
      if (lockedDepths.has(braceDepth)) {
        if (/\bEventBus::instance\(\)\.publish\s*\(/.test(line)) {
          violations.push(
            `[Rule-R4-LockInversion] ${rel}:${i + 1} 严禁在互斥锁作用域内同步调用 EventBus::publish（易引发重入/ABBA 死锁，请先释放锁再广播）`,
          );
        }
        if (/\bMessageBridge::instance\(\)\.invokeHandler\s*\(/.test(line)) {
          violations.push(
            `[Rule-R4-LockInversion] ${rel}:${i + 1} 严禁在互斥锁作用域内同步调用 MessageBridge::invokeHandler（请先拷贝快照并释放锁）`,
          );
        }
      }
      braceDepth += opens - closes;
      if (braceDepth < 0) braceDepth = 0;
      for (const d of [...lockedDepths]) {
        if (d > braceDepth || (closes > opens && d === braceDepth)) {
          lockedDepths.delete(d);
        }
      }
    }
  }

  // ── 3. Rule-R3: Rust window_kit 浮点动态 .clamp() 零连坐崩溃红线 ────────────
  const wkDir = path.join(SRC_ROOT, 'window_kit', 'src');
  const wkRustFiles = walkFiles(wkDir, ['.rs']);
  for (const abs of wkRustFiles) {
    const rel = toRel(abs);
    if (rel === 'src/window_kit/src/core/geometry.rs') continue; // geometry.rs 承载 safe clamp 自身实现
    const prod = stripRustCfgTestSection(fs.readFileSync(abs, 'utf8'));
    const lines = prod.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const clean = lines[i].replace(/\/\/.*$/, '');
      const m = clean.match(/\.clamp\(([^;]+)\)/);
      if (!m) continue;
      // 拆出最外层两个参数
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
      // 截到匹配闭合括号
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
      // 允许已显式调用 .max(...) 保证 hi >= lo 或紧邻 `if a <= b` 守卫
      if (/\.max\s*\(/.test(hi) || (i > 0 && /if\s+[^;]*<=/.test(lines[i - 1]))) continue;
      violations.push(
        `[Rule-R3-UnsafeDynamicClamp] ${rel}:${i + 1} 检测到未护栏动态边界 .clamp(${lo}, ${hi})（min > max 将触发 Rust panic 连坐，请改用 clamp_finite_f32 / clamp_finite_f64 / clamp_i32_safe）`,
      );
    }
  }

  // ── 5. Rule-R5: 翻译/配置 UTF-8 防连坐契约守卫 (#425) ───────────────────────
  const tpPath = path.join(SRC_ROOT, 'core', 'translate', 'TranslationProfileStore.cpp');
  if (fs.existsSync(tpPath)) {
    const tpSrc = fs.readFileSync(tpPath, 'utf8');
    if (!tpSrc.includes('error_handler_t::replace')) {
      violations.push(
        '[Rule-R5-Utf8BlastRadius] src/core/translate/TranslationProfileStore.cpp 缺失 nlohmann::json::error_handler_t::replace 容错序列化（#425 防连坐退化）',
      );
    }
    const maskIdx = tpSrc.indexOf('maskApiKeyForUi');
    if (maskIdx !== -1) {
      const maskSnippet = tpSrc.slice(maskIdx, maskIdx + 1600);
      if (/\.substr\s*\(\s*0\s*,\s*4\s*\)/.test(maskSnippet)) {
        violations.push(
          '[Rule-R5-Utf8BlastRadius] maskApiKeyForUi 检测到按字节 substr(0, 4) 截断，可能劈断多字节 UTF-8 字符引发 type_error.316 连坐崩溃',
        );
      }
    }
  }

  // ── 8. Rule-R8 (Rust): 全仓 Rust 源码全局低级钩子单一归口扫描 ─────────────────
  const allRustFiles = walkFiles(SRC_ROOT, ['.rs']);
  for (const abs of allRustFiles) {
    const rel = toRel(abs);
    totalDisallowedGlobalHooks += scanGlobalLowLevelHooks(rel, fs.readFileSync(abs, 'utf8'), violations);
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
    `[OK] 防连坐与防阻塞静态门禁通过 (${elapsed}ms): hooks=${HOOK_HOT_PATH_FILES.length}文件(0阻塞), globalHookOwner=${ALLOWED_GLOBAL_LL_HOOK_FILES.size}白名单/${cppFiles.length + allRustFiles.length}文件(${totalDisallowedGlobalHooks}越权), cpp=${scannedCpp}文件(SendMessage棘轮=${totalSendMsg}/3, WaitInf棘轮=${totalWaitInf}/8, 0锁内回调, detachedCom=${totalDetachedCom}/0, rawShellExec棘轮=${totalRawShellExec}/${totalRawShellExecCeiling}), window_kit=${wkRustFiles.length}文件(0不安全动态clamp), utf8_isolation=OK`,
  );
}

main();
