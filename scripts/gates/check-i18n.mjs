/**
 * check-i18n.mjs — Tools3000 纯原生 16 语种单一事实源词典与跨边界契约门禁
 *
 * 唯一词典真源：i18n/locales/*.json（受 i18n/languages.manifest.json 驱动）
 * 校验防线：
 *   1. 全量 16 语种字典与 en.json 100% 同构双向对齐（无缺失、无孤儿）；
 *   2. 所有 forbidHanScript 语种 0 汉字污染，全语种 0 Unicode Emoji；
 *   3. 中文包 (zh.json / zh-TW.json) 0 未翻译英文泄漏；
 *   4. 动态插值占位符 {{param}} 100% 双向对齐；
 *   5. crates/t3k-app/src/rpc_domains/system_ops.rs 内置模块 ID (>= 10) 在全 16 语种均有 plugins.items.<id>.{name,description}；
 *   6. 根目录 VERSION 存在且符合 SemVer 规范；
 *   7. Rust GPUI / settings_model 显式字典键引用存在性校验 + GPUI `tr_zh*`（含多行调用）100% 词典收录防回退门禁；
 *   8. 翻译锚点残留（ZXQ）与索引占位符（{0}/{1}）完整性防损坏门禁；
 *   9. Rust 后端数据预设（`crates/t3k-gesture/src/` / `crates/t3k-actions/src/`）100% 16 语种词典收录防漏译门禁；
 *  10. Rust GPUI 视图生产代码裸中文泄漏与预设渲染接线回归门禁；
 *  11. Rust GPUI 热切语言输入框/文本域 Placeholder 同步架构门禁（固定字段 1:1 校验 + 惰性缓存工厂防早退漏刷）。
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

if (allLocalesData.size === 0 || Object.keys(enData).length === 0) {
  console.error('[ERROR] [Fatal] Zero-Scan Fail-Closed: 未加载到任何有效语种词典或 en.json 为空');
  process.exit(1);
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
  const sysOpsPath = path.join(REPO_ROOT, 'crates', 't3k-app', 'src', 'rpc_domains', 'system_ops.rs');
  if (!fs.existsSync(sysOpsPath)) {
    console.error(`[ERROR] [Backend Plugin i18n Gate] Fail-Closed: 缺失真源文件 ${sysOpsPath}`);
    hasError = true;
    return 0;
  }

  const prodSrc = stripRustCfgTestItems(fs.readFileSync(sysOpsPath, 'utf8'));
  const handlerMatch = prodSrc.match(
    /register_host_fn\s*\(\s*"plugins\.setEnabled"[\s\S]*?Ok\s*\(\s*json!\s*\(\s*\{\s*"success"\s*:\s*true/,
  );
  if (!handlerMatch) {
    console.error('[ERROR] [Backend Plugin i18n Gate] Fail-Closed: 未在 system_ops.rs 中找到 plugins.setEnabled 注册逻辑');
    hasError = true;
    return 0;
  }

  const body = handlerMatch[0];
  const pluginIds = new Set();
  for (const m of body.matchAll(/=>\s*"([a-z0-9_]+)"/g)) {
    pluginIds.add(m[1]);
  }
  for (const m of body.matchAll(/^\s*"([a-z0-9_]+)"\s*=>\s*\{/gm)) {
    pluginIds.add(m[1]);
  }
  // todo 拥有独立的顶层 todo.* 多语言命名空间，不归入 plugins.items.*
  pluginIds.delete('todo');

  if (pluginIds.size < 10) {
    console.error(
      `[ERROR] [Backend Plugin i18n Gate] Fail-Closed: system_ops.rs 提取内置插件数量异常 (${pluginIds.size} < 10)`,
    );
    hasError = true;
    return pluginIds.size;
  }

  for (const pid of pluginIds) {
    for (const field of ['name', 'description']) {
      const keyPath = `plugins.items.${pid}.${field}`;
      for (const [localeFile, localeData] of allLocalesData.entries()) {
        if (!hasJsonPath(localeData, keyPath)) {
          console.error(`[ERROR] [Backend Plugin i18n Gate] Rust 内置模块 "${pid}" 缺少多语言键 "${keyPath}" (${localeFile})！`);
          hasError = true;
        }
      }
    }
  }
  return pluginIds.size;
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

function stripCppComments(src) {
  let out = '';
  let i = 0;
  let inStr = false;
  let inBlock = false;
  while (i < src.length) {
    if (inBlock) {
      if (src[i] === '*' && src[i + 1] === '/') { inBlock = false; i += 2; continue; }
      if (src[i] === '\n') out += '\n';
      i++; continue;
    }
    if (inStr) {
      if (src[i] === '\\' && i + 1 < src.length) { out += src[i] + src[i + 1]; i += 2; continue; }
      if (src[i] === '"') inStr = false;
      out += src[i++]; continue;
    }
    if (src[i] === '/' && src[i + 1] === '/') {
      while (i < src.length && src[i] !== '\n') i++;
      continue;
    }
    if (src[i] === '/' && src[i + 1] === '*') { inBlock = true; i += 2; continue; }
    if (src[i] === '"') inStr = true;
    out += src[i++];
  }
  return out;
}

function unescapeCppLiteral(s) {
  return s.replace(/\\(\\|"|n|r|t)/g, (_, seq) => {
    if (seq === 'n') return '\n';
    if (seq === 'r') return '\r';
    if (seq === 't') return '\t';
    return seq;
  });
}

/// 第 9 重门禁：校验 Rust 后端写入配置/下发前端的数据预设（crates/t3k-gesture/src/ 与 crates/t3k-actions/src/）100% 收录于 16 语种词典
function checkBackendDataPresetsInternationalization() {
  const zhData = allLocalesData.get('zh.json');
  if (!zhData) {
    console.error('[ERROR] [Backend Data Preset i18n Gate] Fail-Closed: 缺失 zh.json');
    hasError = true;
    return;
  }
  const zhValueSet = collectAllStringValues(zhData);

  // 1. crates/t3k-gesture/src/default_presets.rs 中全部默认预置手势的中文名与描述
  const gestureDir = path.join(REPO_ROOT, 'crates', 't3k-gesture', 'src');
  const gesturePresetPath = path.join(gestureDir, 'default_presets.rs');
  if (!fs.existsSync(gestureDir) || !fs.existsSync(gesturePresetPath)) {
    console.error(`[ERROR] [Backend Data Preset i18n Gate] Fail-Closed: 缺失手势预设真源 ${gesturePresetPath}`);
    hasError = true;
  } else {
    const prod = stripRustCfgTestItems(fs.readFileSync(gesturePresetPath, 'utf8'));
    const re = /add_(?:keys|builtin|script)_mapping\s*\(\s*&mut\s+\w+\s*,\s*[^,]+,\s*"((?:[^"\\]|\\.)*)"\s*,\s*[^,]+,\s*"((?:[^"\\]|\\.)*)"/g;
    let m;
    let gesturePresetCount = 0;
    while ((m = re.exec(prod)) !== null) {
      for (const rawLit of [m[1], m[2]]) {
        const zhText = unescapeRustLiteral(rawLit);
        if (!/[\u4e00-\u9fff]/.test(zhText)) continue;
        gesturePresetCount++;
        if (!zhValueSet.has(zhText)) {
          console.error(
            `[ERROR] [Backend Data Preset i18n Gate] crates/t3k-gesture/src/default_presets.rs 预设文案未收录于 i18n/locales/zh.json: "${zhText}"`,
          );
          hasError = true;
        }
      }
    }
    if (gesturePresetCount < 50) {
      console.error(
        `[ERROR] [Backend Data Preset i18n Gate] Fail-Closed: t3k-gesture 预设中文条目数量异常 (${gesturePresetCount} < 50)`,
      );
      hasError = true;
    }
  }

  // 2. crates/t3k-actions/src/{pipeline.rs,pipeline_catalog.rs} 中全部内置动作流与超级面板预设中文文案
  const actionsDir = path.join(REPO_ROOT, 'crates', 't3k-actions', 'src');
  const actionFiles = ['pipeline.rs', 'pipeline_catalog.rs'].map((f) => path.join(actionsDir, f));
  if (!fs.existsSync(actionsDir) || actionFiles.some((f) => !fs.existsSync(f))) {
    console.error(`[ERROR] [Backend Data Preset i18n Gate] Fail-Closed: 缺失动作流预设真源 ${actionsDir}`);
    hasError = true;
  } else {
    const allowedFragmentLiterals = new Set(['已选 {} 个文件']);
    let actionPresetCount = 0;
    for (const f of actionFiles) {
      const rel = path.relative(REPO_ROOT, f).replace(/\\/g, '/');
      const lits = scanRustProdHanLiterals(fs.readFileSync(f, 'utf8'));
      for (const x of lits) {
        if (allowedFragmentLiterals.has(x.text)) continue;
        if (/\bt3k_(?:trace|debug|info|warn|error|critical)!\s*\([^;]*$/.test(x.before)) continue;
        actionPresetCount++;
        if (!zhValueSet.has(x.text)) {
          console.error(
            `[ERROR] [Backend Data Preset i18n Gate] ${rel}:${x.line} 预设文案未收录于 i18n/locales/zh.json: ${JSON.stringify(x.text)}`,
          );
          hasError = true;
        }
      }
    }
    if (actionPresetCount < 30) {
      console.error(
        `[ERROR] [Backend Data Preset i18n Gate] Fail-Closed: t3k-actions 预设中文条目数量异常 (${actionPresetCount} < 30)`,
      );
      hasError = true;
    }
  }
}

/// 精确词法级剥离 Rust 源码中被 `#[cfg(test)]` 修饰的单个 item（函数/模块/常量/导入/结构体等），
/// 并以等量换行符占位保持生产代码真实行号；严禁按首个 `#[cfg(test)]` 一刀截断文件尾部，
/// 避免文件前中部出现测试辅助函数时导致后续数千行 UI 生产代码逃逸门禁。
function stripRustCfgTestItems(src) {
  const n = src.length;
  let i = 0;
  let out = '';

  const skipWsAndComments = (pos) => {
    let p = pos;
    while (p < n) {
      const c = src[p];
      if (c === ' ' || c === '\t' || c === '\r' || c === '\n') { p++; continue; }
      if (c === '/' && src[p + 1] === '/') {
        while (p < n && src[p] !== '\n') p++;
        continue;
      }
      if (c === '/' && src[p + 1] === '*') {
        let depth = 1; p += 2;
        while (p < n && depth > 0) {
          if (src[p] === '/' && src[p + 1] === '*') { depth++; p += 2; continue; }
          if (src[p] === '*' && src[p + 1] === '/') { depth--; p += 2; continue; }
          p++;
        }
        continue;
      }
      break;
    }
    return p;
  };

  const skipStringOrCharOrComment = (pos) => {
    const c = src[pos];
    if (c === '/' && src[pos + 1] === '/') {
      let p = pos + 2;
      while (p < n && src[p] !== '\n') p++;
      return p;
    }
    if (c === '/' && src[pos + 1] === '*') {
      let depth = 1; let p = pos + 2;
      while (p < n && depth > 0) {
        if (src[p] === '/' && src[p + 1] === '*') { depth++; p += 2; continue; }
        if (src[p] === '*' && src[p + 1] === '/') { depth--; p += 2; continue; }
        p++;
      }
      return p;
    }
    if ((c === 'r' || (c === 'b' && src[pos + 1] === 'r')) &&
        (pos === 0 || !/[A-Za-z0-9_]/.test(src[pos - 1]))) {
      let p = c === 'b' ? pos + 2 : pos + 1;
      let hashes = 0;
      while (src[p] === '#') { hashes++; p++; }
      if (src[p] === '"') {
        p++;
        while (p < n) {
          if (src[p] === '"') {
            let h = 0;
            while (h < hashes && src[p + 1 + h] === '#') h++;
            if (h === hashes) return p + 1 + h;
          }
          p++;
        }
        return n;
      }
    }
    if (c === '"') {
      let p = pos + 1;
      while (p < n) {
        if (src[p] === '\\' && p + 1 < n) { p += 2; continue; }
        if (src[p] === '"') return p + 1;
        p++;
      }
      return n;
    }
    if (c === '\'') {
      if (src[pos + 1] === '\\') {
        let p = pos + 2;
        while (p < n && src[p] !== '\'' && src[p] !== '\n') p++;
        if (src[p] === '\'') return p + 1;
      } else if (pos + 2 < n && src[pos + 2] === '\'' && src[pos + 1] !== '\n') {
        return pos + 3;
      }
      return pos + 1;
    }
    return pos;
  };

  const skipBracketGroup = (pos, openCh, closeCh) => {
    let p = pos + 1;
    let depth = 1;
    while (p < n && depth > 0) {
      const next = skipStringOrCharOrComment(p);
      if (next !== p) { p = next; continue; }
      if (src[p] === openCh) depth++;
      else if (src[p] === closeCh) depth--;
      p++;
    }
    return p;
  };

  const preserveNewlines = (start, end) => {
    let nl = '';
    for (let k = start; k < end; k++) {
      if (src[k] === '\n') nl += '\n';
    }
    return nl;
  };

  const cfgTestRe = /^#\[\s*cfg\s*\(\s*test\s*\)\s*\]/;

  while (i < n) {
    const next = skipStringOrCharOrComment(i);
    if (next !== i) {
      out += src.slice(i, next);
      i = next;
      continue;
    }
    if (src[i] === '#' && src[i + 1] === '[') {
      const m = cfgTestRe.exec(src.slice(i, Math.min(n, i + 40)));
      if (m) {
        const attrStart = i;
        let p = i + m[0].length;
        // 跳过后续紧邻的其他属性（如 #[allow(...)] / #[derive(...)]）与注释
        while (p < n) {
          p = skipWsAndComments(p);
          if (src[p] === '#' && src[p + 1] === '[') {
            p = skipBracketGroup(p + 1, '[', ']');
            continue;
          }
          break;
        }
        // 识别是否修饰完整 item（fn/mod/impl/struct/enum/trait/use/const/static/type/extern/macro_rules!）
        const headWordMatch = /^[A-Za-z_][A-Za-z0-9_]*/.exec(src.slice(p, Math.min(n, p + 32)));
        const headWord = headWordMatch ? headWordMatch[0] : '';
        const isItem = /^(?:pub|async|unsafe|const|fn|mod|impl|struct|enum|trait|type|use|static|extern|macro_rules)$/.test(headWord);

        let parenDepth = 0;
        let bracketDepth = 0;
        let endPos = p;
        let finished = false;
        while (endPos < n && !finished) {
          const skip = skipStringOrCharOrComment(endPos);
          if (skip !== endPos) { endPos = skip; continue; }
          const ch = src[endPos];
          if (ch === '(') { parenDepth++; endPos++; continue; }
          if (ch === ')') { if (parenDepth > 0) parenDepth--; endPos++; continue; }
          if (ch === '[') { bracketDepth++; endPos++; continue; }
          if (ch === ']') { if (bracketDepth > 0) bracketDepth--; endPos++; continue; }
          if (parenDepth === 0 && bracketDepth === 0) {
            if (ch === '{') {
              endPos = skipBracketGroup(endPos, '{', '}');
              finished = true;
              continue;
            }
            if (ch === ';') {
              endPos++;
              finished = true;
              continue;
            }
            if (!isItem && ch === ',') {
              endPos++;
              finished = true;
              continue;
            }
          }
          endPos++;
        }
        out += preserveNewlines(attrStart, endPos);
        i = endPos;
        continue;
      }
    }
    out += src[i++];
  }
  return out;
}

/// 精确 Rust 生产代码字符串字面量词法扫描器（正确处理注释、字符字面量 '"' / b'"'、原始字符串与任意位置 #[cfg(test)]）
function scanRustProdHanLiterals(src) {
  const body = stripRustCfgTestItems(src);
  const out = [];
  let i = 0;
  let line = 1;
  const n = body.length;

  while (i < n) {
    const ch = body[i];
    if (ch === '\n') { line++; i++; continue; }
    if (ch === '/' && body[i + 1] === '/') {
      while (i < n && body[i] !== '\n') i++;
      continue;
    }
    if (ch === '/' && body[i + 1] === '*') {
      let depth = 1; i += 2;
      while (i < n && depth > 0) {
        if (body[i] === '\n') line++;
        else if (body[i] === '/' && body[i + 1] === '*') { depth++; i += 2; continue; }
        else if (body[i] === '*' && body[i + 1] === '/') { depth--; i += 2; continue; }
        i++;
      }
      continue;
    }
    if (ch === '\'') {
      if (body[i + 1] === '\\') {
        let j = i + 2;
        while (j < n && body[j] !== '\'' && body[j] !== '\n') j++;
        if (body[j] === '\'') { i = j + 1; continue; }
      } else if (i + 2 < n && body[i + 2] === '\'' && body[i + 1] !== '\n') {
        i += 3; continue;
      }
      i++; continue;
    }
    if ((ch === 'r' || (ch === 'b' && body[i + 1] === 'r')) &&
        (i === 0 || !/[A-Za-z0-9_]/.test(body[i - 1]))) {
      let j = ch === 'b' ? i + 2 : i + 1;
      let hashes = 0;
      while (body[j] === '#') { hashes++; j++; }
      if (body[j] === '"') {
        const startIdx = i;
        const startLine = line;
        j++;
        let content = '';
        while (j < n) {
          if (body[j] === '\n') line++;
          if (body[j] === '"') {
            let h = 0;
            while (h < hashes && body[j + 1 + h] === '#') h++;
            if (h === hashes) { j += 1 + h; break; }
          }
          content += body[j++];
        }
        if (/[\u4e00-\u9fff]/.test(content)) {
          const before = body.slice(Math.max(0, startIdx - 160), startIdx).replace(/\s+/g, ' ').trim();
          const after = body.slice(j, Math.min(n, j + 80)).replace(/\s+/g, ' ').trim();
          out.push({ line: startLine, text: content, before, after });
        }
        i = j; continue;
      }
    }
    if (ch === '"') {
      const startIdx = i;
      const startLine = line;
      i++;
      let raw = '';
      while (i < n) {
        if (body[i] === '\n') line++;
        if (body[i] === '\\' && i + 1 < n) {
          raw += body[i] + body[i + 1];
          if (body[i + 1] === '\n') line++;
          i += 2; continue;
        }
        if (body[i] === '"') { i++; break; }
        raw += body[i++];
      }
      if (/[\u4e00-\u9fff]/.test(raw)) {
        const decoded = unescapeRustLiteral(raw);
        const before = body.slice(Math.max(0, startIdx - 160), startIdx).replace(/\s+/g, ' ').trim();
        const after = body.slice(i, Math.min(n, i + 80)).replace(/\s+/g, ' ').trim();
        out.push({ line: startLine, text: decoded, before, after });
      }
      continue;
    }
    i++;
  }
  return out;
}

/// 第 10 重门禁：拦截 GPUI 视图生产代码中的未国际化裸中文泄漏，并校验手势预设多语言渲染接线不被回退
function checkGpuiViewsNoBareChineseLeak() {
  const zhData = allLocalesData.get('zh.json');
  const zhValueSet = zhData ? collectAllStringValues(zhData) : new Set();

  // 1. 架构接线守卫：确保手势列表/摘要始终经 localize_gesture_preset_text 实时本地化
  const ghPath = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_control', 'gesture_helpers.rs');
  const grDir = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_control', 'gesture_rules');
  const grLegacyPath = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_control', 'gesture_rules.rs');
  const grFiles = fs.existsSync(grDir)
    ? getRustFiles(grDir)
    : fs.existsSync(grLegacyPath)
      ? [grLegacyPath]
      : [];
  if (fs.existsSync(ghPath) && !fs.readFileSync(ghPath, 'utf8').includes('localize_gesture_preset_text(raw_name)')) {
    console.error('[ERROR] [GPUI Preset Localization Gate] gesture_helpers.rs 缺失 localize_gesture_preset_text(raw_name) 调用！');
    hasError = true;
  }
  if (grFiles.length === 0) {
    console.error('[ERROR] [GPUI Preset Localization Gate] Fail-Closed: 未找到 gesture_rules/ 目录或 gesture_rules.rs！');
    hasError = true;
  } else if (!grFiles.some((f) => fs.readFileSync(f, 'utf8').includes('localize_gesture_preset_text('))) {
    console.error('[ERROR] [GPUI Preset Localization Gate] gesture_rules/ 缺失 localize_gesture_preset_text(...) 描述本地化调用！');
    hasError = true;
  }

  // 2. 精确白名单（仅限 Win32 内部窗口句柄查找标题、语言自称、搜索中文语法前缀、文化数制与纯演示样本）
  const ALLOWED_BARE_HAN = new Set([
    'Tools3000 设置中心',
    'Tools3000 搜索',
    'Tools3000 超级面板',
    'Tools3000 待办提醒',
    'Tools3000 翻译',
    'Tools3000 托盘菜单',
    '中文',
    '简体中文',
    '繁體中文',
    '日本語',
    '内容:',
    '文档内容:',
    '快捷方式:',
    '重复',
    '同大小',
    '重复:',
    '同大小:',
    '{:.1}万',
    '{m}月',
    '机缘巧合；意外发现美好事物的运气',
    '意外发现珍宝的运气；机缘巧合',
    '机缘凑巧；不期而遇的惊喜',
    '零延迟原生桌面工作流',
    'adj. 短暂的；瞬息的',
    'Modern desktop work-\\nflows   demand instant,\\nzero-friction text\\nprocessing.\\n\\n支持 PDF 断行合并与\\n一键翻译处理。',
    '未命名的组',
  ]);

  const viewsDir = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views');
  const viewFiles = getRustFiles(viewsDir);
  if (viewFiles.length === 0) {
    console.error(`[ERROR] [GPUI Bare Chinese Leak Gate] Fail-Closed: 未扫描到任何 GPUI 视图文件 (${viewsDir})`);
    hasError = true;
    return;
  }
  for (const file of viewFiles) {
    const baseName = path.basename(file);
    if (baseName === 'tests.rs' || baseName.endsWith('_tests.rs')) continue;
    const raw = fs.readFileSync(file, 'utf8');
    const rel = path.relative(REPO_ROOT, file);
    const lits = scanRustProdHanLiterals(raw);
    for (const x of lits) {
      if (ALLOWED_BARE_HAN.has(x.text)) continue;
      // 已被 zh.json 收录且经过 tr_zh / t_or / fmt_bilingual 等查表函数或作为其参数传入
      if (zhValueSet.has(x.text)) continue;
      // 跳过显式双语调用 (t_or / t_or_str / fmt_bilingual / get_or_create_textarea_bilingual) 及双语静态元组 ("id", "中文", "English")
      if (/\b(?:t_or_str|t_or|fmt_bilingual|get_or_create_textarea_bilingual)\s*\([^;]*$/.test(x.before)) continue;
      if (/^\s*,\s*"[^"\u4e00-\u9fff]*"\s*\)/.test(x.after)) continue;
      // 跳过模式匹配字面量（如 if raw_preview == "..."）
      if (/(?:==|!=)\s*$/.test(x.before)) continue;

      console.error(
        `[ERROR] [GPUI Bare Chinese Leak Gate] ${rel}:${x.line} 发现未国际化的裸中文 UI 文案: ${JSON.stringify(x.text)}`,
      );
      hasError = true;
    }
  }
}

function checkRustKeyReferences() {
  const dirs = [
    path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src'),
    path.join(REPO_ROOT, 'src', 'ui_shared', 'settings_model', 'src'),
  ];
  const keyCallRe = /\b(?:i18n::t|i18n::t_fmt|i18n::tr|tr_key|label_key:|desc_key:|subtitle_key:)\s*\(?\s*"([a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_-]+)+)"/g;
  const trZhRe = /\b(?:i18n::)?tr_zh(?:_str|_fmt|_fmt_str)?\s*\(\s*"((?:[^"\\]|\\.)*)"/gs;
  const zhData = allLocalesData.get('zh.json');
  const zhValueSet = zhData ? collectAllStringValues(zhData) : new Set();
  const missingTrZh = new Map();
  let scannedFiles = 0;
  let checkedKeyRefs = 0;
  let checkedTrZh = 0;

  for (const dir of dirs) {
    for (const file of getRustFiles(dir)) {
      scannedFiles++;
      const raw = fs.readFileSync(file, 'utf8');
      const prodOnly = stripRustCfgTestItems(raw);
      let m;
      while ((m = keyCallRe.exec(prodOnly)) !== null) {
        checkedKeyRefs++;
        const key = m[1];
        if (!hasJsonPath(enData, key)) {
          console.error(`[ERROR] [Broken Rust i18n Key Gate] ${path.relative(REPO_ROOT, file)} 引用了字典中不存在的键 "${key}"`);
          hasError = true;
        }
      }
      if (zhValueSet.size > 0 && dir.includes('gpui_host')) {
        while ((m = trZhRe.exec(prodOnly)) !== null) {
          checkedTrZh++;
          const lit = unescapeRustLiteral(m[1]);
          if (!zhValueSet.has(lit) && !missingTrZh.has(lit)) {
            missingTrZh.set(lit, path.relative(REPO_ROOT, file));
          }
        }
      }
    }
  }

  if (scannedFiles === 0 || checkedKeyRefs === 0 || checkedTrZh === 0) {
    console.error(
      `[ERROR] [Rust i18n Key Gate] Fail-Closed: Zero-Scan 异常 (files=${scannedFiles}, keyRefs=${checkedKeyRefs}, trZh=${checkedTrZh})`,
    );
    hasError = true;
  }

  for (const [lit, relFile] of missingTrZh.entries()) {
    console.error(`[ERROR] [GPUI tr_zh Coverage Gate] ${relFile} 中的 tr_zh 文案未收录于 i18n/locales/zh.json: "${lit}"`);
    hasError = true;
  }
}

function checkGpuiHotSwitchPlaceholderSync() {
  const viewsDir = path.join(REPO_ROOT, 'src', 'ui_gpui', 'gpui_host', 'src', 'views');
  const allFiles = getRustFiles(viewsDir);
  if (allFiles.length === 0) {
    console.error(`[ERROR] [GPUI Hot-Switch Placeholder Sync Gate] Fail-Closed: 未扫描到任何 GPUI 视图文件 (${viewsDir})`);
    hasError = true;
    return;
  }
  let checkedInitFields = 0;

  // 按视图所属模块分组（子目录 views/<dir>/ 为一组，顶层文件 views/<file>.rs 各自为一组）
  const moduleGroups = new Map();
  for (const file of allFiles) {
    const relFromViews = path.relative(viewsDir, file).replace(/\\/g, '/');
    const groupKey = relFromViews.includes('/') ? relFromViews.split('/')[0] : relFromViews;
    if (!moduleGroups.has(groupKey)) {
      moduleGroups.set(groupKey, []);
    }
    moduleGroups.get(groupKey).push({
      file,
      rel: path.relative(REPO_ROOT, file).replace(/\\/g, '/'),
      prod: stripRustCfgTestItems(fs.readFileSync(file, 'utf8')),
    });
  }

  // 工厂局部临时变量名（由防线 11B 专门校验缓存命中路径刷新）
  const FACTORY_LOCAL_VARS = new Set(['input', 'area', 'entity', 'st']);
  // 静态无须翻译的格式示例占位符（如 YYYY-MM-DD / HH:MM / URL 示例）
  const isNonLocalizedPlaceholderArg = (arg) => {
    const t = arg.trim();
    if (/^"[A-Za-z0-9:\/.\-?={}_ ]+"$/.test(t)) return true;
    return false;
  };

  for (const [groupKey, entries] of moduleGroups.entries()) {
    const groupCombined = entries.map((e) => e.prod).join('\n');

    for (const { rel, prod } of entries) {
      // ── 防线 11A：固定字段视图 1:1 热切语言 Placeholder 刷新校验（严格限制单条 let 语句内，绝不跨分号错绑） ──
      const initRe = /let\s+(?:mut\s+)?([a-zA-Z_][a-zA-Z0-9_]*)\s*=\s*cx\.new\s*\([^;]{0,280}?(?:InputState|TextareaState)::new\s*\([^;]{0,260}?\.placeholder\s*\(([^;]{1,220}?)\)/g;
      let m;
      while ((m = initRe.exec(prod)) !== null) {
        checkedInitFields++;
        const varName = m[1];
        const phArg = m[2];
        if (FACTORY_LOCAL_VARS.has(varName)) continue;
        if (isNonLocalizedPlaceholderArg(phArg)) continue;
        // 核验该视图模块内是否存在 self.<varName>.update(... set_placeholder(...))
        const updateRe = new RegExp(
          `\\bself\\.${varName}\\s*\\.update\\s*\\([\\s\\S]{0,420}?\\.set_placeholder\\s*\\(`,
        );
        if (!updateRe.test(groupCombined)) {
          const lineNo = prod.slice(0, m.index).split('\n').length;
          console.error(
            `[ERROR] [GPUI Hot-Switch Placeholder Sync Gate] ${rel}:${lineNo} 声明了本地化占位符输入框 \`${varName}\`，但在视图模块 \`${groupKey}\` 中未找到对应的 \`self.${varName}.update(...set_placeholder(...))\` 热切语言刷新接线！`,
          );
          hasError = true;
        }
      }

      // ── 防线 11B：惰性缓存输入工厂早退防漏刷架构校验 ──
      const fnHeaderRe = /\bfn\s+((?:get_or_create|ensure)_[a-zA-Z0-9_]*(?:input|textarea)[a-zA-Z0-9_]*)\s*\([\s\S]{0,380}?->\s*(?:gpui_kit::)?Entity<(?:InputState|TextareaState)>\s*\{/g;
      while ((m = fnHeaderRe.exec(prod)) !== null) {
        const fnName = m[1];
        const bodyStart = m.index + m[0].length;
        // 括号配对提取完整函数体
        let depth = 1;
        let idx = bodyStart;
        while (idx < prod.length && depth > 0) {
          const ch = prod[idx];
          if (ch === '{') depth++;
          else if (ch === '}') depth--;
          idx++;
        }
        const fnBody = prod.slice(bodyStart, idx);
        const usesDynamicMap = /\bself\.(?:text_inputs|textarea_inputs)\.get\s*\(/.test(fnBody);
        const usesLazyMap = /\bself\.lazy_inputs\.get\s*\(/.test(fnBody);
        if (usesDynamicMap) {
          const hasSync =
            /\bsync_cached_(?:input|textarea)_placeholder\s*\(/.test(fnBody) ||
            /\.set_placeholder\s*\(/.test(fnBody);
          if (!hasSync) {
            const lineNo = prod.slice(0, m.index).split('\n').length;
            console.error(
              `[ERROR] [GPUI Hot-Switch Placeholder Sync Gate] ${rel}:${lineNo} 惰性输入工厂 \`${fnName}\` 在缓存命中分支未同步更新 placeholder（热切语言将残留旧语种），请接入 \`sync_cached_input_placeholder\` / \`sync_cached_textarea_placeholder\`！`,
            );
            hasError = true;
          }
        } else if (usesLazyMap) {
          const hasLazyRefresh =
            /\bself\s*\.lazy_inputs\s*\.iter\s*\([\s\S]{0,520}?\.set_placeholder\s*\(/.test(groupCombined);
          if (!hasLazyRefresh) {
            const lineNo = prod.slice(0, m.index).split('\n').length;
            console.error(
              `[ERROR] [GPUI Hot-Switch Placeholder Sync Gate] ${rel}:${lineNo} 惰性输入工厂 \`${fnName}\` 依赖 \`lazy_inputs\`，但模块 \`${groupKey}\` 缺失遍历刷新的 \`set_placeholder\` 逻辑！`,
            );
            hasError = true;
          }
        }
      }
    }
  }
  if (checkedInitFields === 0) {
    console.error('[ERROR] [GPUI Hot-Switch Placeholder Sync Gate] Fail-Closed: 未匹配到任何输入框/文本域占位符初始化声明');
    hasError = true;
  }
}

console.log('[INFO] [i18n Gate] 正在执行 Tools3000 16 语种单一事实源矩阵与跨边界多语言门禁审查...');

for (const [file, data] of allLocalesData.entries()) {
  checkLocaleMatrix(file, data);
}
checkVersionSingleSourceOfTruth();
const pluginCount = checkBackendContractInternationalization();
checkRustKeyReferences();
checkBackendDataPresetsInternationalization();
checkGpuiViewsNoBareChineseLeak();
checkGpuiHotSwitchPlaceholderSync();

if (hasError) {
  console.error('\n[ERROR] i18n 与版本单一事实源门禁审查失败！');
  process.exit(1);
} else {
  console.log(`[OK] i18n 世界级防护门禁全部通过（已校验 ${allLocalesData.size}/${manifestLanguages.length} 语种${existingOnly ? '，--existing-only 模式' : ''}）！`);
  console.log('   1. 全量 16 语种字典与 en.json 100% 同构双向对齐');
  console.log('   2. 所有 forbidHanScript 语种 0 汉字污染，全语种 0 Unicode Emoji');
  console.log('   3. 中文包 0 未翻译英文泄漏');
  console.log('   4. 动态变量插值 {{param}} 100% 双向对齐');
  console.log(`   5. 根目录 VERSION 与 Rust 内置模块 (${pluginCount} 项) 多语言契约 100% 完整`);
  console.log('   6. Rust/GPUI 静态字典键引用与全部 tr_zh*（含多行）文案 100% 收录于单一事实源词典');
  console.log('   7. 全量 16 语种 0 翻译锚点残留、索引占位符 100% 完整对齐');
  console.log('   8. Rust 后端数据预设（t3k-gesture / t3k-actions）100% 收录于 16 语种词典');
  console.log('   9. Rust GPUI 视图生产代码 0 裸中文泄漏，手势预设实时多语言接线 100% 完整');
  console.log('  10. Rust GPUI 全 7 窗热切语言输入框/文本域 Placeholder 同步架构 100% 完整');
}
