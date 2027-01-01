/**
 * check-logger.mjs — Tools3000 纯 Rust 全链路结构化日志、双语映射与 0 Emoji 静态门禁
 *
 * 强制守护：
 *   1. crates/t3k-logging/src/i18n_catalog.rs 中的 BILINGUAL_LOG_CATALOG：
 *      - 0 重复键；
 *      - 英文映射模板 0 汉字污染；
 *      - 中英文 `{...}` 占位符严格 1:1 对齐；
 *      - 0 原生 Unicode Emoji。
 *   2. crates/ 下全部 Rust 生产源码中的 t3k_{trace,debug,info,warn,error,critical}! 宏：
 *      - 0 空日志调用；
 *      - 0 原生 Unicode Emoji 污染。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const CJK_RE = /[\u4e00-\u9fa5]/;
const EMOJI_RE = /[\u{1F300}-\u{1FAFF}\u2600-\u27BF]/u;
const IGNORED_DIRS = new Set(['target', 'node_modules', '.git', 'dist', 'build', 'deploy_dist']);

let hasError = false;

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

function checkRustBilingualLogCatalog() {
  const catalogPath = path.join(REPO_ROOT, 'crates', 't3k-logging', 'src', 'i18n_catalog.rs');
  if (!fs.existsSync(catalogPath)) {
    console.error(`[ERROR] [Missing Catalog] 未找到纯 Rust 日志双语映射表: ${catalogPath}`);
    hasError = true;
    return 0;
  }

  const content = fs.readFileSync(catalogPath, 'utf8');
  const blockMatch = content.match(/pub\s+const\s+BILINGUAL_LOG_CATALOG[^=]*=\s*&\[([\s\S]*?)\];/);
  if (!blockMatch) {
    console.error('[ERROR] 未在 i18n_catalog.rs 中找到 BILINGUAL_LOG_CATALOG 常量定义');
    hasError = true;
    return 0;
  }

  const pairRe = /\(\s*("(?:\\.|[^"\\])*")\s*,\s*("(?:\\.|[^"\\])*")\s*,?\s*\)/g;
  const seenKeys = new Set();
  let count = 0;
  let m;
  while ((m = pairRe.exec(blockMatch[1])) !== null) {
    count++;
    const zh = JSON.parse(m[1]);
    const en = JSON.parse(m[2]);

    if (seenKeys.has(zh)) {
      console.error(`[ERROR] [Duplicate Log Catalog Key] 重复的日志中文键: "${zh}"`);
      hasError = true;
    }
    seenKeys.add(zh);

    if (CJK_RE.test(en)) {
      console.error(`[ERROR] [CJK in English Log Template] 英文模板包含汉字: "${en}"`);
      hasError = true;
    }
    if (EMOJI_RE.test(zh) || EMOJI_RE.test(en)) {
      console.error(`[ERROR] [Emoji in Log Catalog] 日志模板包含原生 Emoji: "${zh}" / "${en}"`);
      hasError = true;
    }
    const zhPh = (zh.match(/\{[^}]*\}/g) || []).length;
    const enPh = (en.match(/\{[^}]*\}/g) || []).length;
    if (zhPh !== enPh) {
      console.error(
        `[ERROR] [Log Catalog Placeholder Mismatch] 中英文占位符数量不一致 (${zhPh} vs ${enPh}): "${zh}" -> "${en}"`,
      );
      hasError = true;
    }
  }

  if (count === 0) {
    console.error('[ERROR] BILINGUAL_LOG_CATALOG 条目为空');
    hasError = true;
  }
  return count;
}

function checkRustLogCallSites() {
  const rsFiles = walkRustFiles(path.join(REPO_ROOT, 'crates'));
  const logMacroRe = /\bt3k_(?:trace|debug|info|warn|error|critical)!\s*\(([^)]*)\)/g;
  let checkedCalls = 0;

  for (const file of rsFiles) {
    const rel = path.relative(REPO_ROOT, file).replace(/\\/g, '/');
    const content = fs.readFileSync(file, 'utf8');
    let m;
    while ((m = logMacroRe.exec(content)) !== null) {
      checkedCalls++;
      const args = m[1].trim();
      if (!args || args === '""') {
        console.error(`[ERROR] [Empty Log Gate] 发现空日志宏调用: ${rel}`);
        hasError = true;
      }
      if (EMOJI_RE.test(args)) {
        console.error(`[ERROR] [Log Emoji Gate] 日志调用含原生 Emoji: ${rel}`);
        hasError = true;
      }
    }
  }
  if (rsFiles.length === 0 || checkedCalls === 0) {
    console.error(
      `[ERROR] [Fail-Closed] Rust 日志调用点扫描为空 (files=${rsFiles.length}, calls=${checkedCalls})，禁止空扫描放行！`,
    );
    hasError = true;
  }
  return { fileCount: rsFiles.length, checkedCalls };
}

console.log('[INFO] [Observability & Log Gate] 正在执行 Tools3000 纯 Rust 全链路日志规范门禁审查...');
const catalogCount = checkRustBilingualLogCatalog();
const scan = checkRustLogCallSites();

if (hasError) {
  console.error('\n[ERROR] 日志规范门禁审查失败！');
  process.exit(1);
}

console.log(
  `[OK] 纯 Rust 日志规范门禁通过: BILINGUAL_LOG_CATALOG=${catalogCount} 条 (0 汉字污染/0 重复/占位符 1:1 对齐), 扫描 ${scan.fileCount} 个 crate 源文件 (${scan.checkedCalls} 处日志调用, 0 空日志, 0 Emoji)`,
);
