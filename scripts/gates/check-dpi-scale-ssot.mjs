/**
 * check-dpi-scale-ssot.mjs — 原生 UI 视觉缩放单一事实源 (DPI Scale SSOT) 静态门禁
 *
 * 目标：
 *   强制全仓所有原生 UI 窗口与浮层（capture/ui/ocr/keycast/gesture/dialog/tray）
 *   统一使用 WinUtils::getUiScaleForMonitor / getUiScale / getUiScaleForDpi / getUiScaleAtPoint
 *   获取视觉 UI 缩放倍率（physScale * userScale），彻底杜绝绕过 userScale 导致 4K/高分屏
 *   与系统文本缩放下局部 HUD/弹窗发小失调的架构分裂。
 *
 * 合法物理像素坐标换算或 Win32 系统图标指标查询，必须显式写明原因注解：
 *   // dpi-ssot: physical-coord ...
 *   // dpi-ssot: system-icon-metric ...
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const TARGET_DIRS = [
  'src/capture',
  'src/ui',
  'src/ocr',
  'src/keycast',
  'src/gesture',
  'src/dialog',
  'src/tray',
];

const EXEMPT_FILE_PATTERNS = [
  /(?:Style|Policy)\.h$/i,
  /WinUtilsWindowDwm\.cpp$/i,
  /DpiUtils\.h$/i,
];

const FORBIDDEN_PATTERNS = [
  {
    name: 'bare-scaleForDpi',
    regex: /\b(?:core::dpi::|dpi::|ShortcutHintStyle::)?scaleForDpi\s*\(/,
    hint: '改用 tools3000::core::WinUtils::getUiScaleForMonitor / getUiScaleForDpi',
  },
  {
    name: 'bare-scaleForMonitor-or-Window',
    regex: /\b(?:core::dpi::|dpi::)scaleFor(?:Monitor|Window)\s*\(/,
    hint: '改用 tools3000::core::WinUtils::getUiScaleForMonitor / getUiScale',
  },
  {
    name: 'raw-win32-getDpi',
    regex: /\b(?:GetDpiForWindow|GetDpiForMonitor|GetDpiForSystem)\s*\(/,
    hint: '原生 UI 缩放必须走 WinUtils::getUiScale*；若确属系统图标/物理坐标请加 // dpi-ssot: <reason>',
  },
  {
    name: 'raw-logpixelsx',
    regex: /\bGetDeviceCaps\s*\([^)]*\bLOGPIXELS[XY]\b/,
    hint: '禁止裸用 GetDeviceCaps(LOGPIXELSX) 计算 UI 缩放，请改用 WinUtils::getUiScale*',
  },
  {
    name: 'manual-div-96',
    regex: /\bdpi\w*\s*\/\s*96(?:\.0f?)?\b/i,
    hint: '禁止手写 dpi / 96.0f，请改用 WinUtils::getUiScaleForMonitor / getUiScaleForDpi',
  },
];

const EXEMPT_ANNOTATION_RE = /\/\/\s*dpi-ssot:\s*\S+/i;

function walkCppFiles(dirAbs, out = []) {
  if (!fs.existsSync(dirAbs)) return out;
  for (const entry of fs.readdirSync(dirAbs, { withFileTypes: true })) {
    const full = path.join(dirAbs, entry.name);
    if (entry.isDirectory()) {
      walkCppFiles(full, out);
    } else if (/\.(?:cpp|cc|cxx|h|hpp)$/i.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function stripBlockCommentsPreserveLines(src) {
  return src.replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\r\n]/g, ' '));
}

function main() {
  const startMs = Date.now();
  const files = [];
  for (const relDir of TARGET_DIRS) {
    walkCppFiles(path.join(REPO_ROOT, relDir), files);
  }

  const violations = [];
  let scannedCount = 0;

  for (const absPath of files) {
    const relPath = path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
    if (EXEMPT_FILE_PATTERNS.some((re) => re.test(relPath))) {
      continue;
    }
    scannedCount += 1;
    const raw = fs.readFileSync(absPath, 'utf8');
    const cleaned = stripBlockCommentsPreserveLines(raw);
    const lines = cleaned.split(/\r?\n/);

    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      const trimmed = line.trim();
      if (trimmed.startsWith('//')) continue;

      const prevLine = i > 0 ? lines[i - 1] : '';
      if (EXEMPT_ANNOTATION_RE.test(line) || EXEMPT_ANNOTATION_RE.test(prevLine)) {
        continue;
      }

      // 剔除行尾注释后再匹配代码部分，避免注释示例误报
      const codePart = line.replace(/\/\/.*$/, '');
      for (const rule of FORBIDDEN_PATTERNS) {
        if (rule.regex.test(codePart)) {
          violations.push({
            relPath,
            lineNo: i + 1,
            rule: rule.name,
            hint: rule.hint,
            snippet: trimmed,
          });
        }
      }
    }
  }

  const elapsedMs = Date.now() - startMs;
  if (violations.length > 0) {
    console.error(`[ERROR] DPI 缩放单一事实源门禁检出 ${violations.length} 处违规 (扫描 ${scannedCount} 文件, ${elapsedMs}ms):`);
    for (const v of violations) {
      console.error(`  - ${v.relPath}:${v.lineNo} [${v.rule}] ${v.snippet}`);
      console.error(`    建议: ${v.hint}`);
    }
    process.exit(1);
  }

  console.log(`[OK] DPI 缩放单一事实源门禁通过 (扫描 ${scannedCount} 个原生 UI 源码文件, 0 处绕过, ${elapsedMs}ms)`);
}

main();
