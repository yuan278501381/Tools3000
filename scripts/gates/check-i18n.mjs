/**
 * check-i18n.mjs — Tools3000 纯原生 16 语种单一事实源词典与跨边界契约门禁
 *
 * 唯一词典真源：i18n/locales/*.json（受 i18n/languages.manifest.json 驱动）
 * 校验防线：
 *   1. 全量 16 语种字典与 en.json 100% 同构双向对齐（无缺失、无孤儿）；
 *   2. 所有 forbidHanScript 语种 0 汉字污染，全语种 0 Unicode Emoji；
 *   3. 中文包 (zh.json / zh-TW.json) 0 未翻译英文泄漏；
 *   4. 动态插值占位符 {{param}} 100% 双向对齐；
 *   5. C++ PluginManager 内置模块 ID 在全 16 语种均有 plugins.items.<id>.{name,description}；
 *   6. 根目录 VERSION 存在且符合 SemVer 规范；
 *   7. Rust GPUI / settings_model 显式字典键引用存在性校验 + GPUI `tr_zh*` 100% 词典收录防回退门禁；
 *   8. 翻译锚点残留（ZXQ）与索引占位符（{0}/{1}）完整性防损坏门禁。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
const localesDir = path.join(REPO_ROOT, 'i18n', 'locales');
const manifestPath = path.join(REPO_ROOT, 'i18n', 'languages.manifest.json');
const existingOnly = process.argv.includes('--existing-only');
const baseLocale = 'en.json';
const enPath = path.join(localesDir, baseLocale);

if (!fs.existsSync(manifestPath)) {
  console.error(`[ERROR] [Fatal] 16 语种单一事实源清单不存在: ${manifestPath}`);
  process.exit(1);
}

let manifest;
try {
  manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
} catch (err) {
  console.error(`[ERROR] [Fatal] 语种清单解析失败: ${manifestPath}`, err);
  process.exit(1);
}

const manifestLanguages = Array.isArray(manifest.languages) ? manifest.languages : [];
if (manifestLanguages.length === 0) {
  console.error(`[ERROR] [Fatal] 语种清单 languages 数组为空: ${manifestPath}`);
  process.exit(1);
}

const expectedLocaleFiles = manifestLanguages.map((lang) => `${lang.bundle}.json`);
const expectedLocaleSet = new Set(expectedLocaleFiles);
const forbidHanByFile = new Map(
  manifestLanguages.map((lang) => [`${lang.bundle}.json`, Boolean(lang.forbidHanScript)]),
);

if (!fs.existsSync(enPath)) {
  console.error(`[ERROR] [Fatal] 基准语言文件不存在: ${enPath}`);
  process.exit(1);
}

const enData = JSON.parse(fs.readFileSync(enPath, 'utf8'));

const discoveredLocaleFiles = fs.readdirSync(localesDir).filter((f) => f.endsWith('.json')).sort();
const missingManifestLocales = expectedLocaleFiles.filter((f) => !discoveredLocaleFiles.includes(f));
const unregisteredLocaleFiles = discoveredLocaleFiles.filter((f) => !expectedLocaleSet.has(f));

const localeFiles = expectedLocaleFiles.filter((f) => discoveredLocaleFiles.includes(f));
console.log(
  `[INFO] [Locale Matrix Discovery] 清单声明 ${manifestLanguages.length} 语种，实际存在 ${localeFiles.length} 个语言包: [${localeFiles.join(', ')}]${existingOnly ? ' (--existing-only)' : ''}`,
);

const allLocalesData = new Map();
for (const file of localeFiles) {
  const fullPath = path.join(localesDir, file);
  try {
    allLocalesData.set(file, JSON.parse(fs.readFileSync(fullPath, 'utf8')));
  } catch (err) {
    console.error(`[ERROR] [Invalid JSON] 语言文件解析失败: ${file}`, err);
    process.exit(1);
  }
}

let hasError = false;

if (unregisteredLocaleFiles.length > 0) {
  console.error(
    `[ERROR] [Manifest SSOT Gate] 发现未在 i18n/languages.manifest.json 注册的语言包: [${unregisteredLocaleFiles.join(', ')}]`,
  );
  hasError = true;
}

if (missingManifestLocales.length > 0) {
  if (existingOnly) {
    console.warn(
      `[WARN] [Existing-Only Mode] 跳过尚未生成的 manifest 语言包 (${missingManifestLocales.length} 个): [${missingManifestLocales.join(', ')}]`,
    );
  } else {
    console.error(
      `[ERROR] [Missing Manifest Locale Gate] 缺失 ${manifestLanguages.length} 语种清单要求的语言包 (${missingManifestLocales.length} 个): [${missingManifestLocales.join(', ')}]`,
    );
    hasError = true;
  }
}

const EMOJI_RE = /[\u{1F300}-\u{1FAFF}\u2600-\u27BF]/u;

const ALLOWED_TECH_TOKENS = new Set([
  'windows', 'tools3000', 'tools', 'microsoft', 'chrome', 'edge', 'firefox', 'wechat', 'feishu', 'dingtalk',
  'dpi', 'ocr', 'ntfs', 'mft', 'usn', 'sqlite', 'direct2d', 'directml', 'd3d11', 'gpui', 'slint', 'sta', 'ipc', 'api', 'url', 'uri',
  'ctrl', 'alt', 'shift', 'win', 'enter', 'esc', 'tab', 'backspace', 'delete', 'space', 'capslock', 'home', 'end', 'pgup', 'pgdn',
  'f1', 'f2', 'f3', 'f4', 'f5', 'f6', 'f7', 'f8', 'f9', 'f10', 'f11', 'f12',
  'word', 'excel', 'powerpoint', 'pdf', 'csv', 'tsv', 'json', 'xml', 'yaml', 'txt', 'md', 'html', 'css', 'sql', 'toml', 'ini', 'log',
  'png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'svg', 'ico', 'avif', 'heic', 'psd', 'tga', 'tiff',
  'mp4', 'mkv', 'avi', 'mov', 'wmv', 'flv', 'webm', 'mp3', 'wav', 'flac', 'aac', 'm4a', 'ogg',
  'zip', 'rar', '7z', 'tar', 'gz', 'onnx', 'stl', 'obj', 'gltf', 'glb', 'dxf', 'dwg',
  'cpp', 'c', 'h', 'hpp', 'js', 'ts', 'tsx', 'py', 'rs', 'go', 'java', 'lua', 'cmd', 'bat', 'ps1', 'sh',
  'ssd', 'hdd', 'ram', 'cpu', 'gpu', 'hdr', 'sdr', 'mb', 'gb', 'kb', 'bytes', 'b', 'ms', 'fps', 'px', 'rem', 'hz',
  'mit', 'gpl', 'license', 'github', 'ok', 'id', 'rgb', 'hex', 'rgba', 'hsl', 'cmyk', 'dps', 'wps', 'cad', 'qr',
  'markdown', 'katex', 'mathjax', 'mica', 'acrylic', 'aero', 'snapzones', 'workspaces', 'quicklook', 'picasa', 'everything', 'regex',
  'todo', 'wal', 'bing', 'google', 'baidu', 'yandex', 'duckduckgo', 'deepseek', 'openai', 'deepl', 'ollama', 'winget', 'scoop',
  'uac', 'rdp', 'ime', 'uia', 'com', 'dll', 'exe', 'http', 'https', 'mcp', 'cli', 'rtl', 'ltr', 'sha', 'utf', 'utf8', 'ascii', 'base64',
]);

function isAllowedPureEnglishToken(str) {
  const clean = str.toLowerCase().replace(/[^a-z0-9_]/g, '');
  if (!clean) return true;
  if (ALLOWED_TECH_TOKENS.has(clean)) return true;
  if (/^v\d+(\.\d+)*$/.test(clean)) return true;
  if (/^(ctrl|alt|shift|win)\+[a-z0-9+]+$/.test(clean)) return true;
  return false;
}

function hasJsonPath(obj, keyPath) {
  const parts = keyPath.split('.');
  let curr = obj;
  for (const p of parts) {
    if (!curr || typeof curr !== 'object' || !(p in curr)) return false;
    curr = curr[p];
  }
  return true;
}

function checkLocaleMatrix(targetFile, targetData) {
  const forbidHanScript = forbidHanByFile.get(targetFile) === true;
  const cjkRegex = /[\u4e00-\u9fa5]/;

  function traverse(baseObj, targetObj, prefix = '') {
    for (const key in baseObj) {
      const fullKey = `${prefix}${key}`;
      const baseVal = baseObj[key];
      const targetVal = targetObj ? targetObj[key] : undefined;

      if (typeof baseVal === 'object' && baseVal !== null) {
        if (!targetVal || typeof targetVal !== 'object') {
          console.error(`[ERROR] [Missing Namespace Matrix] ${targetFile} 缺失对象命名空间: ${fullKey}`);
          hasError = true;
        } else {
          traverse(baseVal, targetVal, `${fullKey}.`);
        }
      } else if (targetVal === undefined) {
        console.error(`[ERROR] [Missing Key Matrix] ${targetFile} 缺失翻译键位: ${fullKey}`);
        hasError = true;
      } else if (typeof baseVal === 'string' && typeof targetVal === 'string') {
        if (forbidHanScript && cjkRegex.test(targetVal)) {
          console.error(`[ERROR] [CJK Contamination Gate] ${targetFile} 存在非法汉字字符: [${fullKey}] -> "${targetVal}"`);
          hasError = true;
        }

        if (EMOJI_RE.test(targetVal)) {
          console.error(`[ERROR] [Zero-Emoji Gate] ${targetFile} 含违规 Unicode Emoji: [${fullKey}] -> "${targetVal}"`);
          hasError = true;
        }

        if (/ZXQ\d+XZ/.test(targetVal)) {
          console.error(`[ERROR] [Translation Anchor Leak Gate] ${targetFile} 含残留翻译占位锚点: [${fullKey}] -> "${targetVal}"`);
          hasError = true;
        }

        const enIdxVars = (baseVal.match(/\{\d+\}/g) || []).sort();
        const targetIdxVars = (targetVal.match(/\{\d+\}/g) || []).sort();
        if (enIdxVars.join(',') !== targetIdxVars.join(',')) {
          console.error(`[ERROR] [Indexed Placeholder Gate] ${targetFile} 索引占位符不一致: [${fullKey}]`);
          hasError = true;
        }

        const enVars = (baseVal.match(/\{\{([^}]+)\}\}/g) || []).sort();
        const targetVars = (targetVal.match(/\{\{([^}]+)\}\}/g) || []).sort();
        if (enVars.join(',') !== targetVars.join(',')) {
          console.error(`[ERROR] [Interpolation Parity Matrix] ${targetFile} 变量插值不一致: [${fullKey}]`);
          console.error(`   en.json 基准: "${baseVal}" (变量: [${enVars.join(', ')}])`);
          console.error(`   ${targetFile} 实际: "${targetVal}" (变量: [${targetVars.join(', ')}])`);
          hasError = true;
        }

        if (targetFile.startsWith('zh') && !cjkRegex.test(targetVal)) {
          let stripped = targetVal.replace(/\{\{[^}]+\}\}/g, '').trim();
          stripped = stripped.replace(/[\s\-_.,/\\:;!?'"()[\]{}<>@#$%^&*+=|~`0-9]/g, ' ').trim();
          if (stripped) {
            const words = stripped.split(/\s+/).filter(Boolean);
            const unrecognized = words.filter((w) => !isAllowedPureEnglishToken(w));
            if (unrecognized.length > 0) {
              console.error(`[ERROR] [Translation Leak Matrix] ${targetFile} 疑似遗漏翻译 (纯英文未汉化): [${fullKey}]`);
              console.error(`   当前值: "${targetVal}"`);
              console.error(`   基准值: "${baseVal}"`);
              console.error(`   未识别非专业英文单词: [${unrecognized.join(', ')}]`);
              hasError = true;
            }
          }
        }
      }
    }

    if (targetObj && typeof targetObj === 'object') {
      for (const key in targetObj) {
        if (baseObj[key] === undefined) {
          console.error(`[ERROR] [Orphan Key Matrix] ${targetFile} 包含基准 en.json 中不存在的孤儿键位: ${prefix}${key}`);
          hasError = true;
        }
      }
    }
  }

  traverse(enData, targetData);
}

function checkVersionSingleSourceOfTruth() {
  const rootVersionPath = path.join(REPO_ROOT, 'VERSION');
  if (!fs.existsSync(rootVersionPath)) {
    console.error(`[ERROR] [Version SSOT Gate] 根目录 VERSION 文件不存在: ${rootVersionPath}`);
    hasError = true;
    return;
  }
  const rootVersion = fs.readFileSync(rootVersionPath, 'utf8').trim();
  if (!/^\d+\.\d+\.\d+(-[A-Za-z0-9.]+)?$/.test(rootVersion)) {
    console.error(`[ERROR] [Version SSOT Gate] 根目录 VERSION 格式非法: "${rootVersion}"`);
    hasError = true;
  }
}

function checkBackendContractInternationalization() {
  const pluginMgrPath = path.join(REPO_ROOT, 'src', 'core', 'plugin', 'PluginManager.cpp');
  if (fs.existsSync(pluginMgrPath)) {
    const pmText = fs.readFileSync(pluginMgrPath, 'utf8');
    const pluginIds = new Set();
    const pmRe = /patch\["plugins"\]\["([a-z0-9_]+)"\]\["enabled"\]/g;
    let m;
    while ((m = pmRe.exec(pmText)) !== null) {
      pluginIds.add(m[1]);
    }
    for (const pid of pluginIds) {
      for (const field of ['name', 'description']) {
        const keyPath = `plugins.items.${pid}.${field}`;
        for (const [localeFile, localeData] of allLocalesData.entries()) {
          if (!hasJsonPath(localeData, keyPath)) {
            console.error(`[ERROR] [Backend Plugin i18n Gate] C++ 内置模块 "${pid}" 缺少多语言键 "${keyPath}" (${localeFile})！`);
            hasError = true;
          }
        }
      }
    }
  }
}

function getRustFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === 'target' || entry.name === 'node_modules') continue;
      getRustFiles(full, out);
    } else if (entry.name.endsWith('.rs')) {
      out.push(full);
    }
  }
  return out;
}

function collectAllStringValues(obj, out = new Set()) {
  if (!obj || typeof obj !== 'object') return out;
  for (const v of Object.values(obj)) {
    if (typeof v === 'string') out.add(v);
    else if (v && typeof v === 'object') collectAllStringValues(v, out);
  }
  return out;
}

function unescapeRustLiteral(s) {
  return s.replace(/\\(\\|"|n|r|t|0|u\{([0-9a-fA-F]+)\})/g, (_, seq, hex) => {
    if (hex) return String.fromCodePoint(parseInt(hex, 16));
    if (seq === 'n') return '\n';
    if (seq === 'r') return '\r';
    if (seq === 't') return '\t';
    if (seq === '0') return '\0';
    return seq;
  });
}

function checkRustKeyReferences() {
  const dirs = [
    path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src'),
    path.join(REPO_ROOT, 'src', 'ui_shared', 'settings_model', 'src'),
  ];
  const keyCallRe = /\b(?:i18n::t|i18n::t_fmt|i18n::tr|tr_key|label_key:|desc_key:|subtitle_key:)\s*\(?\s*"([a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_-]+)+)"/g;
  const trZhRe = /\b(?:i18n::)?tr_zh(?:_str|_fmt|_fmt_str)?\s*\(\s*"((?:[^"\\]|\\.)*)"/g;
  const zhData = allLocalesData.get('zh.json');
  const zhValueSet = zhData ? collectAllStringValues(zhData) : new Set();
  const missingTrZh = new Map();

  for (const dir of dirs) {
    for (const file of getRustFiles(dir)) {
      const raw = fs.readFileSync(file, 'utf8');
      const prodOnly = raw.split('#[cfg(test)]')[0];
      let m;
      while ((m = keyCallRe.exec(prodOnly)) !== null) {
        const key = m[1];
        if (!hasJsonPath(enData, key)) {
          console.error(`[ERROR] [Broken Rust i18n Key Gate] ${path.relative(REPO_ROOT, file)} 引用了字典中不存在的键 "${key}"`);
          hasError = true;
        }
      }
      if (zhValueSet.size > 0 && dir.includes('gpui_host')) {
        while ((m = trZhRe.exec(prodOnly)) !== null) {
          const lit = unescapeRustLiteral(m[1]);
          if (!zhValueSet.has(lit) && !missingTrZh.has(lit)) {
            missingTrZh.set(lit, path.relative(REPO_ROOT, file));
          }
        }
      }
    }
  }

  for (const [lit, relFile] of missingTrZh.entries()) {
    console.error(`[ERROR] [GPUI tr_zh Coverage Gate] ${relFile} 中的 tr_zh 文案未收录于 i18n/locales/zh.json: "${lit}"`);
    hasError = true;
  }
}

console.log('[INFO] [i18n Gate] 正在执行 Tools3000 16 语种单一事实源矩阵与跨边界多语言门禁审查...');

for (const [file, data] of allLocalesData.entries()) {
  checkLocaleMatrix(file, data);
}
checkVersionSingleSourceOfTruth();
checkBackendContractInternationalization();
checkRustKeyReferences();

if (hasError) {
  console.error('\n[ERROR] i18n 与版本单一事实源门禁审查失败！');
  process.exit(1);
} else {
  console.log(`[OK] i18n 世界级防护门禁全部通过（已校验 ${allLocalesData.size}/${manifestLanguages.length} 语种${existingOnly ? '，--existing-only 模式' : ''}）！`);
  console.log('   1. 全量 16 语种字典与 en.json 100% 同构双向对齐');
  console.log('   2. 所有 forbidHanScript 语种 0 汉字污染，全语种 0 Unicode Emoji');
  console.log('   3. 中文包 0 未翻译英文泄漏');
  console.log('   4. 动态变量插值 {{param}} 100% 双向对齐');
  console.log('   5. 根目录 VERSION 与 C++ 内置模块多语言契约 100% 完整');
  console.log('   6. Rust/GPUI 静态字典键引用与全部 tr_zh* 文案 100% 收录于单一事实源词典');
  console.log('   7. 全量 16 语种 0 翻译锚点残留、索引占位符 100% 完整对齐');
}
