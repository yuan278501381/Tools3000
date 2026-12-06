/**
 * check-native-i18n.js — C++ 原生界面全语种词典完整度、纯净度与占位符防线门禁
 *
 * 从 i18n/languages.manifest.json 动态读取全部原生词典清单与 forbidHanScript 规则，
 * 扫描全库 src/ 中所有 trW / trWCstr / trWCstrFor / trUtf8 / trUtf8Cstr / trUtf8CstrFor / trFmtW / trFmtUtf8
 * 调用与静态双语数组表，强制校验全部非中英原生词典 100% 键位覆盖、占位符对齐、零汉字污染与零 Emoji。
 * 支持传入 --existing-only 在新增语种翻译未生成前仅校验磁盘已有词典。
 */

import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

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
const HAN_RE = /[\u4e00-\u9fa5]/;

function walk(dir, out = []) {
  for (const name of fs.readdirSync(dir)) {
    const full = path.join(dir, name);
    const st = fs.statSync(full);
    if (st.isDirectory()) walk(full, out);
    else if (full.endsWith('.cpp') || full.endsWith('.h')) out.push(full);
  }
  return out;
}

function unescapeCpp(s) {
  let out = '';
  for (let i = 0; i < s.length; i++) {
    if (s[i] === '\\' && i + 1 < s.length) {
      const nxt = s[i + 1];
      if (nxt === 'n') { out += '\n'; i++; }
      else if (nxt === 'r') { out += '\r'; i++; }
      else if (nxt === 't') { out += '\t'; i++; }
      else if (nxt === '"') { out += '"'; i++; }
      else if (nxt === '\\') { out += '\\'; i++; }
      else if (nxt === 'u' && i + 5 < s.length) {
        out += String.fromCharCode(parseInt(s.slice(i + 2, i + 6), 16));
        i += 5;
      } else {
        out += s.slice(i, i + 2);
        i++;
      }
    } else {
      out += s[i];
    }
  }
  return out;
}

function collectRequiredPairs() {
  const pairs = new Map(); // `${zh}\0${en}` -> [zh, en]
  const addPair = (zh, en) => {
    if (!en) return;
    pairs.set(`${zh}\0${en}`, [zh, en]);
  };

  const reW = /tr(?:W|WCstr|WCstrFor|FmtW)\s*\((?:[^,()]+,\s*)?L"((?:[^"\\]|\\.)*)"\s*,\s*L"((?:[^"\\]|\\.)*)"/g;
  const reN = /tr(?:Utf8|Utf8Cstr|Utf8CstrFor|FmtUtf8)\s*\((?:[^,()]+,\s*)?"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"/g;

  for (const file of walk(srcDir)) {
    if (path.basename(file).startsWith('UiI18n.')) continue;
    const txt = fs.readFileSync(file, 'utf8');
    let m;
    while ((m = reW.exec(txt)) !== null) addPair(unescapeCpp(m[1]), unescapeCpp(m[2]));
    while ((m = reN.exec(txt)) !== null) addPair(unescapeCpp(m[1]), unescapeCpp(m[2]));
  }

  const arraySources = [
    ['src/capture/CaptureDropdownMenu.cpp', 'bgNames', 'bgNamesEn'],
    ['src/capture/CaptureDropdownMenu.cpp', 'qNames', 'qNamesEn'],
    ['src/capture/CaptureDropdownMenu.cpp', 'zNamesZh', 'zNamesEn'],
    ['src/capture/CaptureDropdownMenu.cpp', 'stNamesZh', 'stNamesEn'],
    ['src/capture/CaptureInputCommands.cpp', 'ratioNamesZh', 'ratioNamesEn'],
    ['src/capture/CaptureInputKeyboard.cpp', 'bgNamesZh', 'bgNamesEn'],
    ['src/capture/StudioPreviewWindow.cpp', 'kZh', 'kEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'maskZh', 'maskEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'modeZh', 'modeEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'tokActZh', 'tokActEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'tokLblZh', 'tokLblEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'posZh', 'posEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'tabShortZh', 'tabShortEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'lblZh', 'lblEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'aspZh', 'aspEn'],
    ['src/capture/StudioPreviewWindowDrawers.cpp', 'catZh', 'catEn'],
  ];

  for (const [rel, aZh, aEn] of arraySources) {
    const txt = fs.readFileSync(path.join(repoRoot, rel), 'utf8');
    const zhBlocks = [...txt.matchAll(new RegExp(`\\b${aZh}\\s*\\[[^\\]]*\\]\\s*=\\s*\\{([^}]+)\\}`, 'gs'))];
    const enBlocks = [...txt.matchAll(new RegExp(`\\b${aEn}\\s*\\[[^\\]]*\\]\\s*=\\s*\\{([^}]+)\\}`, 'gs'))];
    const count = Math.min(zhBlocks.length, enBlocks.length);
    for (let i = 0; i < count; i++) {
      const zs = [...zhBlocks[i][1].matchAll(/L"((?:[^"\\]|\\.)*)"/g)].map(x => unescapeCpp(x[1]));
      const es = [...enBlocks[i][1].matchAll(/L"((?:[^"\\]|\\.)*)"/g)].map(x => unescapeCpp(x[1]));
      for (let j = 0; j < Math.min(zs.length, es.length); j++) {
        addPair(zs[j], es[j]);
      }
    }
  }

  const sbc = fs.readFileSync(path.join(repoRoot, 'src/capture/StudioBackdropCatalog.cpp'), 'utf8');
  for (const m of sbc.matchAll(/L"((?:[^"\\]|\\.)*)"\s*,\s*L"((?:[^"\\]|\\.)*)"/g)) {
    const z = unescapeCpp(m[1]);
    const e = unescapeCpp(m[2]);
    if (/[\u4e00-\u9fff]/.test(z) && !/[\u4e00-\u9fff]/.test(e)) {
      addPair(z, e);
    }
  }

  const enToZhs = new Map();
  for (const [z, e] of pairs.values()) {
    if (!enToZhs.has(e)) enToZhs.set(e, new Set());
    enToZhs.get(e).add(z);
  }
  const conflicts = new Set([...enToZhs.entries()].filter(([, s]) => s.size > 1).map(([e]) => e));

  const required = new Map();
  for (const [z, e] of pairs.values()) {
    const key = conflicts.has(e) ? `${z}||${e}` : e;
    required.set(key, { zh: z, en: e });
  }
  return required;
}

const required = collectRequiredPairs();
console.log(
  `[INFO] [Native i18n Gate] 扫描到 ${required.size} 个 C++ 原生 UI 词条，正在校验 ${TARGET_CATALOGS.length} 套海外/繁体原生词典 (总计 ${manifestLanguages.length} 语种)${existingOnly ? ' [--existing-only]' : ''}...`,
);

let hasError = false;
let checkedCount = 0;
const skippedCatalogs = [];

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
  `[OK] C++ 原生界面 ${manifestLanguages.length} 语种词典门禁全部通过（已校验 ${checkedCount}/${TARGET_CATALOGS.length} 套海外/繁体词典${existingOnly ? '，--existing-only 模式' : ''}）！`,
);
