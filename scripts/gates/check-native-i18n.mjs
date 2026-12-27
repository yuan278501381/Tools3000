/**
 * check-native-i18n.mjs — C++ 原生界面全语种词典完整度、真值防毒害与裸三元拦截门禁
 *
 * 从 i18n/languages.manifest.json 动态读取全部原生词典清单与 forbidHanScript 规则，
 * 与 scripts/sync-native-zh-cn-catalog.mjs 共享同一套 C++ 词条提取器，强制执行三大门禁：
 *   1. 14 套海外/繁体原生词典 100% 键位覆盖、占位符对齐、零汉字污染与零 Emoji；
 *   2. [门禁 A] 官方简体中文真值词典 resources/locales/native/zh-CN.json 100% 完整度、
 *      严格对齐源码简体中文真值与 0 英文原键毒害防线（根治 GitHub Issue #534）；
 *   3. [门禁 B] 拦截 C++ UI 生产代码中绕过 trW* 的裸中英三元表达式 `? L"中文" : L"English"`
 *      （历史存量采用精确文件级只降不升棘轮，CaptureToolbarCustomizer.cpp 与所有新文件严格 0 容忍）。
 *
 * 支持传入 --existing-only 在新增语种翻译未生成前仅校验磁盘已有词典。
 */

import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import {
  buildCanonicalZhCnCatalog,
  collectRequiredNativePairs,
  walkCppFiles,
} from '../sync-native-zh-cn-catalog.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '../..');
const srcDir = path.join(repoRoot, 'src');
const nativeDir = path.join(repoRoot, 'resources', 'locales', 'native');
const manifestPath = path.join(repoRoot, 'i18n', 'languages.manifest.json');
const existingOnly = process.argv.includes('--existing-only');

if (!fs.existsSync(manifestPath)) {
  console.error(`[ERROR] 缺失语种单一事实源清单: ${manifestPath}`);
  process.exit(1);
}

let manifest;
try {
  manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
} catch (err) {
  console.error(`[ERROR] 语种清单解析失败: ${manifestPath}`, err);
  process.exit(1);
}

const manifestLanguages = Array.isArray(manifest.languages) ? manifest.languages : [];
const TARGET_CATALOGS = manifestLanguages
  .filter((lang) => typeof lang.nativeCatalog === 'string' && lang.nativeCatalog.trim().length > 0)
  .map((lang) => ({
    file: lang.nativeCatalog.trim(),
    code: lang.code,
    forbidHanScript: Boolean(lang.forbidHanScript),
  }));

const EMOJI_RE = /[\u{1F300}-\u{1FAFF}\u2600-\u27BF]/u;
const HAN_RE = /[\u4e00-\u9fff]/;
const ASCII_ALPHA_RE = /[A-Za-z]/;
const NON_ASCII_RE = /[^\x00-\x7F]/;
const LOG_MACRO_RE = /\bLOG_(?:TRACE|DEBUG|INFO|WARN|ERROR|CRITICAL)\s*\(/;

/**
 * 门禁 B 精确文件级只降不升棘轮（历史存量上限；未列文件与已清零文件严格上限为 0）。
 * 任何新代码严禁再使用裸 `isZh ? L"..." : L"..."` 绕过 `core::trW*` / `core::trWCstrFor`。
 */
const BARE_BILINGUAL_TERNARY_RATCHET = Object.freeze({
  'src/capture/CaptureOcrRegistrar.cpp': 2,
  'src/capture/CapturePinRegistrar.cpp': 2,
  'src/capture/core/CaptureBindings.cpp': 7,
  'src/capture/core/CaptureSelectionGeometry.h': 1,
  'src/capture/core/CaptureShortcutPolicy.h': 3,
  'src/capture/core/NumberBadgeFormatter.h': 4,
  'src/capture/editor/CaptureBindingPopup.cpp': 10,
  'src/capture/editor/CaptureRendererSizeHud.cpp': 4,
  'src/capture/editor/CaptureRendererToolbar.cpp': 19,
  'src/capture/editor/CaptureToolbarCustomizer.cpp': 0,
  'src/capture/editor/CaptureToolbarLayout.cpp': 70,
  'src/capture/editor/OcrPresentationCoordinator.h': 1,
  'src/capture/editor/ScreenCapture.cpp': 3,
  'src/capture/editor/TransientResultOverlay.cpp': 23,
  'src/capture/pin/PinWindowTranslate.cpp': 2,
  'src/capture/recorder/RecordingIndicator.cpp': 1,
  'src/capture/recorder/StudioPreviewWindow.cpp': 2,
  'src/core/utils/ScreenWindowPicker.cpp': 2,
  'src/ocr/OcrEngine.cpp': 3,
  'src/ocr/OcrResultWindow.cpp': 21,
  'src/ocr/OcrResultWindowWorkbench.cpp': 14,
  'src/ocr/OcrWorkerClient.cpp': 15,
  'src/ui/InPlaceTextReplacer.cpp': 13,
  'src/ui/QuickTranslatePopupWindow.cpp': 9,
  'src/ui/QuickTranslateZhConvertHelper.cpp': 5,
});

function stripCppCommentsPreserveLines(code) {
  let out = '';
  let i = 0;
  const n = code.length;
  let inStr = false;
  let inChar = false;
  let inLineComment = false;
  let inBlockComment = false;
  while (i < n) {
    const c = code[i];
    const nxt = code[i + 1];
    if (inLineComment) {
      if (c === '\n') {
        inLineComment = false;
        out += '\n';
      }
      i++;
      continue;
    }
    if (inBlockComment) {
      if (c === '*' && nxt === '/') {
        inBlockComment = false;
        i += 2;
        continue;
      }
      if (c === '\n') out += '\n';
      i++;
      continue;
    }
    if (inStr) {
      out += c;
      if (c === '\\' && i + 1 < n) {
        out += nxt;
        i += 2;
        continue;
      }
      if (c === '"') inStr = false;
      i++;
      continue;
    }
    if (inChar) {
      out += c;
      if (c === '\\' && i + 1 < n) {
        out += nxt;
        i += 2;
        continue;
      }
      if (c === "'") inChar = false;
      i++;
      continue;
    }
    if (c === '/' && nxt === '/') {
      inLineComment = true;
      i += 2;
      continue;
    }
    if (c === '/' && nxt === '*') {
      inBlockComment = true;
      i += 2;
      continue;
    }
    if (c === '"') {
      inStr = true;
      out += c;
      i++;
      continue;
    }
    if (c === "'") {
      inChar = true;
      out += c;
      i++;
      continue;
    }
    out += c;
    i++;
  }
  return out;
}

const { required } = collectRequiredNativePairs(repoRoot);
console.log(
  `[INFO] [Native i18n Gate] 扫描到 ${required.size} 个 C++ 原生 UI 词条，正在校验 ${TARGET_CATALOGS.length} 套海外/繁体原生词典 + zh-CN 真值词典 + 裸三元拦截门禁 (总计 ${manifestLanguages.length} 语种)${existingOnly ? ' [--existing-only]' : ''}...`,
);

let hasError = false;
let checkedCount = 0;
const skippedCatalogs = [];

// ─────────────────────────────────────────────────────────────────────────────
// 1. 既有门禁：14 套海外/繁体原生词典完整度、占位符对齐、零 Emoji 与零非法汉字
// ─────────────────────────────────────────────────────────────────────────────
for (const { file, forbidHanScript } of TARGET_CATALOGS) {
  const fullPath = path.join(nativeDir, file);
  if (!fs.existsSync(fullPath)) {
    if (existingOnly) {
      skippedCatalogs.push(file);
      continue;
    }
    console.error(`[ERROR] 缺失原生词典文件: ${fullPath}`);
    hasError = true;
    continue;
  }
  checkedCount++;
  let data;
  try {
    data = JSON.parse(fs.readFileSync(fullPath, 'utf8'));
  } catch (err) {
    console.error(`[ERROR] 原生词典 JSON 解析失败: ${file}`, err);
    hasError = true;
    continue;
  }

  let missing = 0;
  let placeholderMismatch = 0;
  let emojiCount = 0;
  let hanCount = 0;

  for (const [key, { en }] of required.entries()) {
    const val = data[key];
    if (typeof val !== 'string' || !val.trim()) {
      if (missing < 10) console.error(`[ERROR] ${file} 缺失键: ${JSON.stringify(key)}`);
      missing++;
      hasError = true;
      continue;
    }
    if (EMOJI_RE.test(val)) {
      console.error(`[ERROR] ${file} 含违规 Emoji: [${key}] -> ${val}`);
      emojiCount++;
      hasError = true;
    }
    if (forbidHanScript && HAN_RE.test(val)) {
      if (hanCount < 10) console.error(`[ERROR] ${file} 含非法汉字字符: [${key}] -> ${val}`);
      hanCount++;
      hasError = true;
    }
    const enPh = (en.match(/\{\d+\}/g) || []).sort().join(',');
    const valPh = (val.match(/\{\d+\}/g) || []).sort().join(',');
    if (enPh !== valPh) {
      console.error(`[ERROR] ${file} 占位符不匹配: [${key}] en="${en}" val="${val}"`);
      placeholderMismatch++;
      hasError = true;
    }
  }

  if (missing === 0 && placeholderMismatch === 0 && emojiCount === 0 && hanCount === 0) {
    console.log(`[OK] ${file}: ${Object.keys(data).length} 条全量通过校验`);
  } else {
    console.error(
      `[ERROR] ${file}: missing=${missing}, placeholderMismatch=${placeholderMismatch}, emoji=${emojiCount}, han=${hanCount}`,
    );
  }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 新门禁 A：官方简体中文真值词典 zh-CN.json 完整度 + 源码真值一致 + 0 英文原键毒害
// ─────────────────────────────────────────────────────────────────────────────
const zhCnPath = path.join(nativeDir, 'zh-CN.json');
const zhTwPath = path.join(nativeDir, 'zh-TW.json');
if (!fs.existsSync(zhCnPath)) {
  console.error(`[ERROR] [Gate A] 缺失官方简体中文原生真值词典: ${zhCnPath}`);
  console.error('[INFO] 请运行: node scripts/sync-native-zh-cn-catalog.mjs');
  hasError = true;
} else {
  let zhCnData = null;
  let zhTwData = null;
  let expectedZhCn = null;
  try {
    zhCnData = JSON.parse(fs.readFileSync(zhCnPath, 'utf8'));
  } catch (err) {
    console.error(`[ERROR] [Gate A] zh-CN.json JSON 解析失败:`, err);
    hasError = true;
  }
  try {
    if (fs.existsSync(zhTwPath)) {
      zhTwData = JSON.parse(fs.readFileSync(zhTwPath, 'utf8'));
    }
  } catch (err) {
    console.error(`[ERROR] [Gate A] zh-TW.json 参考解析失败:`, err);
    hasError = true;
  }
  try {
    expectedZhCn = buildCanonicalZhCnCatalog(repoRoot).catalog;
  } catch (err) {
    console.error(`[ERROR] [Gate A] 源码 SSOT 推导 zh-CN 失败: ${err.message}`);
    hasError = true;
  }

  if (zhCnData && expectedZhCn) {
    let missingRequired = 0;
    let mismatchRequired = 0;
    let poisonedIdentity = 0;
    let syncDrift = 0;
    let zhCnEmoji = 0;
    let zhCnPlaceholderMismatch = 0;

    // A1. 全部源码活跃词条 100% 存在且严格等于源码简体中文真值 zh
    for (const [key, { zh, en }] of required.entries()) {
      const val = zhCnData[key];
      if (typeof val !== 'string' || !val.trim()) {
        if (missingRequired < 10) {
          console.error(`[ERROR] [Gate A] zh-CN.json 缺失源码词条: ${JSON.stringify(key)}`);
        }
        missingRequired++;
        hasError = true;
        continue;
      }
      if (val !== zh) {
        if (mismatchRequired < 10) {
          console.error(
            `[ERROR] [Gate A] zh-CN.json 偏离源码简体中文真值: [${key}] 实际=${JSON.stringify(val)}, 源码=${JSON.stringify(zh)}`,
          );
        }
        mismatchRequired++;
        hasError = true;
      }
      const enPh = (en.match(/\{\d+\}/g) || []).sort().join(',');
      const valPh = (val.match(/\{\d+\}/g) || []).sort().join(',');
      if (enPh !== valPh) {
        if (zhCnPlaceholderMismatch < 10) {
          console.error(`[ERROR] [Gate A] zh-CN.json 占位符不匹配: [${key}] en="${en}" val="${val}"`);
        }
        zhCnPlaceholderMismatch++;
        hasError = true;
      }
    }

    // A2. 校验与 SSOT 推导真值表及 zh-TW.json 键集 100% 同步、0 英文原键毒害与 0 Emoji
    const expectedKeys = new Set(Object.keys(expectedZhCn));
    const actualKeys = new Set(Object.keys(zhCnData));
    for (const key of expectedKeys) {
      if (!actualKeys.has(key)) {
        if (syncDrift < 10) {
          console.error(`[ERROR] [Gate A] zh-CN.json 缺少同步键: ${JSON.stringify(key)}`);
        }
        syncDrift++;
        hasError = true;
      } else if (zhCnData[key] !== expectedZhCn[key]) {
        if (syncDrift < 10) {
          console.error(
            `[ERROR] [Gate A] zh-CN.json 词条未与 sync 脚本同步: [${key}] 实际=${JSON.stringify(zhCnData[key])}, 期望=${JSON.stringify(expectedZhCn[key])}`,
          );
        }
        syncDrift++;
        hasError = true;
      }
    }
    for (const key of actualKeys) {
      if (!expectedKeys.has(key)) {
        if (syncDrift < 10) {
          console.error(`[ERROR] [Gate A] zh-CN.json 存在孤儿冗余键: ${JSON.stringify(key)}`);
        }
        syncDrift++;
        hasError = true;
      }
      const val = zhCnData[key];
      if (typeof val !== 'string') continue;
      if (EMOJI_RE.test(val)) {
        console.error(`[ERROR] [Gate A] zh-CN.json 含违规 Emoji: [${key}] -> ${val}`);
        zhCnEmoji++;
        hasError = true;
      }
      const sep = key.indexOf('||');
      const keyEn = sep >= 0 ? key.slice(sep + 2) : key;
      const isPureAsciiIdentity =
        (val === key || val === keyEn) && ASCII_ALPHA_RE.test(val) && !NON_ASCII_RE.test(val);
      if (isPureAsciiIdentity) {
        const twVal = zhTwData ? zhTwData[key] : undefined;
        const reqEntry = required.get(key);
        const shouldBeChinese =
          (reqEntry && reqEntry.zh !== reqEntry.en) ||
          (typeof twVal === 'string' && HAN_RE.test(twVal));
        if (shouldBeChinese) {
          if (poisonedIdentity < 10) {
            console.error(
              `[ERROR] [Gate A] zh-CN.json 检测到英文原键毒化条目: [${key}] -> ${JSON.stringify(val)}`,
            );
          }
          poisonedIdentity++;
          hasError = true;
        }
      }
    }

    if (
      missingRequired === 0 &&
      mismatchRequired === 0 &&
      poisonedIdentity === 0 &&
      syncDrift === 0 &&
      zhCnEmoji === 0 &&
      zhCnPlaceholderMismatch === 0
    ) {
      console.log(
        `[OK] [Gate A] zh-CN.json: ${actualKeys.size} 条全量通过真值校验（源码活跃 ${required.size} 条 100% 一致，0 英文原键毒害）`,
      );
    } else {
      console.error(
        `[ERROR] [Gate A] zh-CN.json 校验失败: missing=${missingRequired}, mismatch=${mismatchRequired}, poisonedIdentity=${poisonedIdentity}, syncDrift=${syncDrift}, emoji=${zhCnEmoji}, placeholderMismatch=${zhCnPlaceholderMismatch}`,
      );
      console.error('[INFO] 请运行: node scripts/sync-native-zh-cn-catalog.mjs');
    }
  }
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. 新门禁 B：拦截 C++ UI 生产代码中绕过 trW* 的裸中英三元表达式 `? L"..." : L"..."`
// ─────────────────────────────────────────────────────────────────────────────
const reBareTernaryW = /\?\s*L"((?:[^"\\]|\\.)*)"\s*:\s*L"((?:[^"\\]|\\.)*)"/g;
const bareTernaryHits = new Map(); // relPath -> Array<{ line, zh, en }>
let totalBareTernaries = 0;

for (const file of walkCppFiles(srcDir)) {
  if (path.basename(file).startsWith('UiI18n.')) continue;
  const raw = fs.readFileSync(file, 'utf8');
  const stripped = stripCppCommentsPreserveLines(raw);
  const lines = stripped.split('\n');
  let m;
  reBareTernaryW.lastIndex = 0;
  while ((m = reBareTernaryW.exec(stripped)) !== null) {
    const lhs = m[1];
    const rhs = m[2];
    const isBilingual =
      (HAN_RE.test(lhs) && !HAN_RE.test(rhs) && ASCII_ALPHA_RE.test(rhs)) ||
      (HAN_RE.test(rhs) && !HAN_RE.test(lhs) && ASCII_ALPHA_RE.test(lhs));
    if (!isBilingual) continue;

    const lineNo = stripped.slice(0, m.index).split('\n').length;
    const ctxStart = Math.max(0, lineNo - 3);
    const ctxText = lines.slice(ctxStart, lineNo).join(' ');
    if (LOG_MACRO_RE.test(ctxText)) continue;

    const rel = path.relative(repoRoot, file).replace(/\\/g, '/');
    if (!bareTernaryHits.has(rel)) bareTernaryHits.set(rel, []);
    bareTernaryHits.get(rel).push({ line: lineNo, lhs, rhs });
    totalBareTernaries++;
  }
}

let bareTernaryViolations = 0;
const tightenableFiles = [];

for (const [rel, hits] of [...bareTernaryHits.entries()].sort((a, b) => a[0].localeCompare(b[0]))) {
  const maxAllowed = Object.prototype.hasOwnProperty.call(BARE_BILINGUAL_TERNARY_RATCHET, rel)
    ? BARE_BILINGUAL_TERNARY_RATCHET[rel]
    : 0;
  if (hits.length > maxAllowed) {
    bareTernaryViolations++;
    hasError = true;
    console.error(
      `[ERROR] [Gate B] ${rel} 检测到 ${hits.length} 处绕过 trW* 的裸中英三元表达式（棘轮上限 ${maxAllowed}），请改用 core::trW / core::trWCstrFor:`,
    );
    for (const h of hits.slice(0, 10)) {
      console.error(`        L${h.line}: ? L"${h.lhs}" : L"${h.rhs}"`);
    }
  }
}

for (const [rel, maxAllowed] of Object.entries(BARE_BILINGUAL_TERNARY_RATCHET)) {
  const actual = bareTernaryHits.has(rel) ? bareTernaryHits.get(rel).length : 0;
  if (maxAllowed > 0 && actual < maxAllowed) {
    tightenableFiles.push(`${rel} (${actual}/${maxAllowed})`);
  }
}

if (bareTernaryViolations === 0) {
  console.log(
    `[OK] [Gate B] 裸中英三元拦截门禁通过（当前存量 ${totalBareTernaries} 处均 <= 精确文件级只降不升棘轮，CaptureToolbarCustomizer.cpp = 0，新代码严格 0 容忍）`,
  );
  if (tightenableFiles.length > 0) {
    console.log(`[INFO] [Gate B] 可进一步收紧棘轮的文件: ${tightenableFiles.join(', ')}`);
  }
}

if (skippedCatalogs.length > 0) {
  console.warn(
    `[WARN] [Existing-Only Mode] 跳过尚未生成的原生词典 (${skippedCatalogs.length} 个): [${skippedCatalogs.join(', ')}]`,
  );
}

if (checkedCount === 0) {
  console.error('[ERROR] 未找到任何可校验的原生词典文件！');
  hasError = true;
}

if (hasError) {
  process.exit(1);
}
console.log(
  `[OK] C++ 原生界面 ${manifestLanguages.length} 语种词典与双新防线门禁全部通过（已校验 ${checkedCount}/${TARGET_CATALOGS.length} 套海外/繁体词典 + zh-CN 真值词典 + 裸三元拦截${existingOnly ? '，--existing-only 模式' : ''}）！`,
);
