/**
 * check-trim-workingset.mjs — Tools3000 物理内存修剪 (trim_working_set / EmptyWorkingSet) 冷路径合规性门禁
 *
 * 架构规范准则:
 * 1. 遵循「冷路径退场修剪，热操作期间绝不修剪」原则。
 * 2. 扫描 crates/ 与 src/ 全部纯 Rust 源码，严禁在 1000Hz 键鼠钩子 (crates/t3k-hooks)、
 *    高频输入回调、渲染/绘制循环及高频浮层显隐热路径中调用 trim_working_set / EmptyWorkingSet。
 * 3. 仅允许在重型任务完成、组件销毁释放、系统休眠挂起或独立窗口退场等生命周期冷路径调用。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const projectRoot = path.resolve(__dirname, '../../');

const IGNORED_DIRS = new Set(['node_modules', 'dist', '.git', 'build', 'build-x64', 'build-arm64', 'target']);

const TRIM_CALL_RE = /\b(?:trim_working_set|EmptyWorkingSet|SetProcessWorkingSetSize(?:Ex)?)\s*\(/;

const FORBIDDEN_HOT_PATH_FILES = [
  /^crates\/t3k-hooks\//,
];

const FORBIDDEN_HOT_FN_PATTERNS = [
  /\bhook/i,
  /\bon_mouse/i,
  /\bon_key/i,
  /\brender(?:_frame)?\b/i,
  /\bpaint\b/i,
  /\bframe_loop\b/i,
  /\bon_tick\b/i,
  /\bon_timer\b/i,
  /\bstep_animation\b/i,
  /\bon_frame\b/i,
  /\bprocess_packet\b/i,
];

function walkRust(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORED_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkRust(full, out);
    } else if (entry.name.endsWith('.rs')) {
      out.push(full);
    }
  }
  return out;
}

const files = [
  ...walkRust(path.join(projectRoot, 'crates')),
  ...walkRust(path.join(projectRoot, 'src')),
];

let errorCount = 0;
let checkedCallSites = 0;

console.log('[INFO] [Memory Hygiene Gate] 正在执行纯 Rust 物理内存修剪冷路径合规性静态扫描...');

for (const file of files) {
  const rel = path.relative(projectRoot, file).replace(/\\/g, '/');
  // 排除内存修剪原语自身定义实现文件
  if (
    rel === 'crates/t3k-system/src/memory.rs' ||
    rel === 'crates/t3k-system/src/power_policy.rs'
  ) {
    continue;
  }

  const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
  let inCfgTest = false;
  let testBraceDepth = 0;
  let waitingTestBrace = false;

  for (let i = 0; i < lines.length; i++) {
    const rawLine = lines[i];
    const trimmed = rawLine.trim();
    if (!inCfgTest && /^#\[\s*cfg\s*\(\s*test\s*\)\s*\]/.test(trimmed)) {
      inCfgTest = true;
      waitingTestBrace = true;
      testBraceDepth = 0;
      continue;
    }
    if (inCfgTest) {
      for (const ch of rawLine) {
        if (ch === '{') {
          testBraceDepth++;
          waitingTestBrace = false;
        } else if (ch === '}') {
          testBraceDepth--;
        }
      }
      if (!waitingTestBrace && testBraceDepth <= 0) {
        inCfgTest = false;
      }
      continue;
    }

    if (trimmed.startsWith('//')) continue;
    const codePart = rawLine.replace(/\/\/.*$/, '');
    if (!TRIM_CALL_RE.test(codePart)) continue;

    checkedCallSites++;
    const lineNo = i + 1;

    if (FORBIDDEN_HOT_PATH_FILES.some((re) => re.test(rel))) {
      console.error(`[ERROR] [HotPath File Violation] ${rel}:${lineNo} 钩子热路径 crate 严禁调用内存修剪: ${trimmed}`);
      errorCount++;
      continue;
    }

    let fnContext = '';
    for (let k = i; k >= Math.max(0, i - 80); k--) {
      const m = lines[k].match(/\bfn\s+([A-Za-z0-9_]+)\s*[<(]/);
      if (m) {
        fnContext = m[1];
        break;
      }
    }

    if (fnContext && FORBIDDEN_HOT_FN_PATTERNS.some((re) => re.test(fnContext))) {
      console.error(
        `[ERROR] [HotPath Fn Violation] ${rel}:${lineNo} 函数 "${fnContext}" 属高频热路径，严禁调用内存修剪: ${trimmed}`,
      );
      errorCount++;
    }
  }
}

if (files.length === 0 || checkedCallSites === 0) {
  console.error(
    `[ERROR] [Fail-Closed] 内存修剪静态门禁扫描数为零 (files=${files.length}, callSites=${checkedCallSites})，禁止空扫描放行！`,
  );
  process.exit(1);
}

if (errorCount > 0) {
  console.error(`\n[ERROR] 内存修剪静态门禁失败，检出 ${errorCount} 处热路径违规调用！`);
  process.exit(1);
}

console.log(
  `[OK] trim_working_set 内存修剪门禁通过 (扫描 ${files.length} 个 Rust 文件，校验 ${checkedCallSites} 处调用点，0 热路径违规)`,
);
