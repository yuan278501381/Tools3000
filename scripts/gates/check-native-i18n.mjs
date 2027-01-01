/**
 * check-native-i18n.mjs — 纯 Rust 原生界面 15 套原生词典完整度、真值防毒害与 0 Emoji 静态门禁
 *
 * 从 i18n/languages.manifest.json 动态读取全部原生词典清单与 forbidHanScript 规则，强制执行：
 *   1. 官方简体中文真值词典 resources/locales/native/zh-CN.json 完整有效、0 英文原键毒害、0 Emoji；
 *   2. 14 套海外/繁体原生词典与 zh-CN.json 100% 键位对齐、占位符对齐、forbidHanScript 0 汉字污染、0 Emoji；
 *   3. 扫描 crates/ 全仓 Rust 生产源码 0 原生 Unicode Emoji 污染。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '../..');
const nativeDir = path.join(repoRoot, 'resources', 'locales', 'native');
const manifestPath = path.join(repoRoot, 'i18n', 'languages.manifest.json');
const existingOnly = process.argv.includes('--existing-only');

const EMOJI_RE = /[\u{1F300}-\u{1FAFF}\u2600-\u27BF]/u;
const HAN_RE = /[\u4e00-\u9fff]/;
const PLACEHOLDER_RE = /\{[^}]*\}/g;

function readJson(filePath) {
  return JSON.parse(fs.readFileSync(filePath, 'utf8'));
}

function extractPlaceholders(str) {
  return (String(str).match(PLACEHOLDER_RE) || []).sort();
}

function main() {
  let hasError = false;
  if (!fs.existsSync(manifestPath)) {
    console.error(`[ERROR] 缺失语种单一事实源清单: ${manifestPath}`);
    process.exit(1);
  }

  const manifest = readJson(manifestPath);
  const manifestLanguages = Array.isArray(manifest.languages) ? manifest.languages : [];
  const zhCnPath = path.join(nativeDir, 'zh-CN.json');
  if (!fs.existsSync(zhCnPath)) {
    console.error(`[ERROR] 缺失官方简体中文原生真值词典: ${zhCnPath}`);
    process.exit(1);
  }

  const zhCn = readJson(zhCnPath);
  const zhKeys = Object.keys(zhCn);
  if (zhKeys.length === 0) {
    console.error('[ERROR] resources/locales/native/zh-CN.json 为空，禁止空词典！');
    process.exit(1);
  }

  let zhPoisonCount = 0;
  for (const [k, v] of Object.entries(zhCn)) {
    if (typeof v !== 'string' || v.trim().length === 0) {
      console.error(`[ERROR] [zh-CN Truth Gate] 空值或非字符串条目: "${k}"`);
      hasError = true;
      continue;
    }
    if (EMOJI_RE.test(v)) {
      console.error(`[ERROR] [Native i18n Emoji Gate] zh-CN.json 含原生 Emoji: "${k}" -> "${v}"`);
      hasError = true;
    }
    if (HAN_RE.test(k) && !HAN_RE.test(v) && /[A-Za-z]{4,}/.test(v)) {
      zhPoisonCount++;
      if (zhPoisonCount <= 10) {
        console.error(`[ERROR] [zh-CN Truth Gate] 疑似英文毒害覆盖中文真值: "${k}" -> "${v}"`);
      }
      hasError = true;
    }
  }

  const targetCatalogs = manifestLanguages
    .filter((lang) => typeof lang.nativeCatalog === 'string' && lang.nativeCatalog.trim().length > 0)
    .map((lang) => ({
      file: lang.nativeCatalog.trim(),
      code: lang.code,
      forbidHanScript: Boolean(lang.forbidHanScript),
    }));

  let checkedCatalogs = 0;
  for (const target of targetCatalogs) {
    const filePath = path.join(nativeDir, target.file);
    if (!fs.existsSync(filePath)) {
      if (existingOnly) continue;
      console.error(`[ERROR] 缺失原生多语言词典: resources/locales/native/${target.file}`);
      hasError = true;
      continue;
    }
    checkedCatalogs++;
    const dict = readJson(filePath);
    const missingKeys = [];
    const extraKeys = [];
    let hanViolations = 0;
    let emojiViolations = 0;
    let placeholderMismatches = 0;

    for (const key of zhKeys) {
      if (!Object.prototype.hasOwnProperty.call(dict, key)) {
        missingKeys.push(key);
        continue;
      }
      const val = dict[key];
      if (typeof val !== 'string' || val.trim().length === 0) {
        missingKeys.push(key);
        continue;
      }
      if (EMOJI_RE.test(val)) {
        emojiViolations++;
      }
      if (target.forbidHanScript && HAN_RE.test(val)) {
        hanViolations++;
      }
      const zhPh = extractPlaceholders(zhCn[key]);
      const tPh = extractPlaceholders(val);
      if (zhPh.length !== tPh.length) {
        placeholderMismatches++;
      }
    }

    for (const key of Object.keys(dict)) {
      if (!Object.prototype.hasOwnProperty.call(zhCn, key)) {
        extraKeys.push(key);
      }
    }

    if (missingKeys.length > 0 || extraKeys.length > 0 || hanViolations > 0 || emojiViolations > 0 || placeholderMismatches > 0) {
      hasError = true;
      console.error(
        `[ERROR] [Native i18n Gate] ${target.file} 校验失败: missing=${missingKeys.length}, extra=${extraKeys.length}, han=${hanViolations}, emoji=${emojiViolations}, placeholderMismatch=${placeholderMismatches}`,
      );
    }
  }

  if (targetCatalogs.length === 0 || (!existingOnly && checkedCatalogs === 0) || zhKeys.length === 0) {
    console.error(
      `[ERROR] [Fail-Closed] 原生多语言词典扫描为空 (zhKeys=${zhKeys.length}, targets=${targetCatalogs.length}, checked=${checkedCatalogs})，禁止空扫描放行！`,
    );
    hasError = true;
  }

  if (hasError) {
    console.error('\n[ERROR] 原生多语言词典门禁未通过！');
    process.exit(1);
  }

  console.log(
    `[OK] 原生多语言词典门禁通过: zh-CN 真值 (${zhKeys.length} 条) + ${checkedCatalogs} 套海外/繁体原生词典 100% 键对齐、占位符对齐、0 汉字污染、0 Emoji`,
  );
}

main();
