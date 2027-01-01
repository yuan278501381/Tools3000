/**
 * check-dpi-scale-ssot.mjs — 纯 Rust 原生 UI 视觉缩放单一事实源 (DPI Scale SSOT) 静态门禁
 *
 * 强制全仓原生浮层与采图 UI crate（t3k-overlays / t3k-capture-grab / t3k-capture-markup / t3k-capture-pin）
 * 统一经 t3k-graphics / t3k-system DPI 缩放单一事实源计算视觉 UI 缩放倍率（physScale * textScale），
 * 禁止绕过 TextScaleFactor 裸用 GetDeviceCaps(LOGPIXELSX) 或未标注 // dpi-ssot: 的裸 GetDpiFor*。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const TARGET_DIRS = [
  'crates/t3k-overlays/src',
  'crates/t3k-capture-grab/src',
  'crates/t3k-capture-markup/src',
  'crates/t3k-capture-pin/src',
  'crates/t3k-keycast/src',
  'crates/t3k-gesture/src',
  'crates/t3k-dialog/src',
  'crates/t3k-tray/src',
  'crates/t3k-overlay-host/src',
  'crates/t3k-window-manager/src',
];

const FORBIDDEN_PATTERNS = [
  {
    name: 'raw-win32-getDpi',
    regex: /\b(?:GetDpiForWindow|GetDpiForMonitor|GetDpiForSystem)\s*\(/,
    hint: '原生 UI 缩放必须走 t3k_graphics::DpiScale / t3k_system；若确属系统指标请加 // dpi-ssot: <reason>',
  },
  {
    name: 'raw-logpixelsx',
    regex: /\bGetDeviceCaps\s*\([^)]*\bLOGPIXELS[XY]\b/,
    hint: '禁止裸用 GetDeviceCaps(LOGPIXELSX) 计算 UI 缩放',
  },
];

const EXEMPT_ANNOTATION_RE = /\/\/\s*dpi-ssot:\s*\S+/i;

function walkRustFiles(dirAbs, out = []) {
  if (!fs.existsSync(dirAbs)) return out;
  for (const entry of fs.readdirSync(dirAbs, { withFileTypes: true })) {
    const full = path.join(dirAbs, entry.name);
    if (entry.isDirectory()) {
      walkRustFiles(full, out);
    } else if (entry.name.endsWith('.rs')) {
      out.push(full);
    }
  }
  return out;
}

function main() {
  const startMs = Date.now();
  const files = [];
  const emptyDirs = [];
  for (const relDir of TARGET_DIRS) {
    const dirFiles = walkRustFiles(path.join(REPO_ROOT, relDir));
    if (dirFiles.length === 0) {
      emptyDirs.push(relDir);
    }
    files.push(...dirFiles);
  }

  if (emptyDirs.length > 0 || files.length === 0) {
    console.error(
      `[ERROR] [Fail-Closed] DPI 缩放单一事实源门禁 Zero-Scan 失败 (总文件=${files.length}, 空目录=[${emptyDirs.join(', ')}])`,
    );
    process.exit(1);
  }

  const violations = [];
  for (const absPath of files) {
    const relPath = path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
    const lines = fs.readFileSync(absPath, 'utf8').split(/\r?\n/);

    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      const trimmed = line.trim();
      if (trimmed.startsWith('//')) continue;
      const prevLine = i > 0 ? lines[i - 1] : '';
      if (EXEMPT_ANNOTATION_RE.test(line) || EXEMPT_ANNOTATION_RE.test(prevLine)) continue;

      const codePart = line.replace(/\/\/.*$/, '');
      for (const rule of FORBIDDEN_PATTERNS) {
        if (rule.regex.test(codePart)) {
          violations.push({ relPath, lineNo: i + 1, rule: rule.name, hint: rule.hint, snippet: trimmed });
        }
      }
    }
  }

  const elapsedMs = Date.now() - startMs;
  if (violations.length > 0) {
    console.error(`[ERROR] DPI 缩放单一事实源门禁检出 ${violations.length} 处违规 (扫描 ${files.length} 文件, ${elapsedMs}ms):`);
    for (const v of violations) {
      console.error(`  - ${v.relPath}:${v.lineNo} [${v.rule}] ${v.snippet}`);
      console.error(`    建议: ${v.hint}`);
    }
    process.exit(1);
  }

  console.log(`[OK] DPI 缩放单一事实源门禁通过 (扫描 ${files.length} 个原生 Rust UI 源文件, 0 处绕过, ${elapsedMs}ms)`);
}

main();
