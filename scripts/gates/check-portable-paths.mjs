/**
 * check-portable-paths.mjs — Tools3000 全仓便携数据目录防 C 盘泄漏永久静态门禁
 *
 * 强制守护单一事实源数据目录红线（零外部 npm 依赖，纯 ASCII 状态标签，0 Emoji）：
 *   1. 扫描 src/ 下全部 .rs / .cpp / .h 源文件，剥离注释与单元测试块；
 *   2. 严禁除权威 SSOT 路径解析器与明确白名单外，任何代码将
 *      LOCALAPPDATA / APPDATA / CSIDL_LOCAL_APPDATA / CSIDL_APPDATA /
 *      FOLDERID_LocalAppData / FOLDERID_RoamingAppData 直接与 Tools3000 自身数据目录拼接；
 *   3. 第三方系统/应用路径（浏览器书签、Microsoft To Do UWP、WindowsApps/wt.exe、IDE 历史、
 *      第三方云盘同步目录、Windows 任务栏快捷方式刷新等）天然放行，0 误报；
 *   4. 待收尾的历史迁移点位采用单向棘轮上限表（只降不升），任何新增泄漏立即阻断 CI。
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

// ── 1. 权威单一事实源 (SSOT) 路径解析器白名单 ─────────────────────────────────
// 仅这些核心解析模块允许直接访问系统 LOCALAPPDATA / APPDATA 以实现标准安装回退与一次性无损迁移。
const SSOT_PATH_RESOLVER_FILES = new Set([
  'crates/t3k-system/src/paths.rs',
  'crates/t3k-service/src/query/history.rs',
  'src/ui_shared/win32_shell/src/portable_paths.rs',
  'src/cli/src/config.rs',
  'src/cli/src/todo_store/wal.rs',
]);

// ── 2. 明确只读历史探测白名单（仅读不写，绝不向 C 盘创建或落盘） ───────────────
const READONLY_LEGACY_PROBE_CEILINGS = {};

// ── 3. 待主代理统一收尾的既有泄漏单向棘轮（全部归零清扫完毕，永久 0 容忍） ──────
const PENDING_MIGRATION_RATCHET = {};

// 检测直接读取系统 AppData 环境变量或 Win32 已知文件夹 API 的表达式
const APPDATA_ACCESS_RE =
  /(?:env::var(?:_os)?\s*\(\s*"(?:LOCAL)?APPDATA"|GetEnvironmentVariable[AW]?\s*\(\s*L?"(?:LOCAL)?APPDATA"|getEnv(?:Var|Dir)?[AW]?\s*\(\s*L?"(?:LOCAL)?APPDATA"|readEnvVar[AW]?\s*\(\s*L?"(?:LOCAL)?APPDATA"|\bCSIDL_(?:LOCAL_)?APPDATA\b|\bFOLDERID_(?:Local|Roaming)AppData\b)/;

// 精确匹配与 Tools3000 自身数据目录段拼接（排除 Tools3000Backups、Tools3000.lnk 等外部路径名）
const TOOLS3000_DATA_SEG_RE =
  /(?:L?"(?:[^"\r\n]*[\\/])?Tools3000(?:[\\/][^"\r\n]*)?"|L?"Tools3000")/;

const CONTEXT_WINDOW_AFTER_LINES = 8;
const CONTEXT_WINDOW_BEFORE_LINES = 2;

function toRelPosix(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
}

function walkSourceFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (IGNORED_DIRS.has(entry.name)) continue;
      walkSourceFiles(path.join(dir, entry.name), out);
    } else if (
      entry.name.endsWith('.rs') ||
      entry.name.endsWith('.cpp') ||
      entry.name.endsWith('.h')
    ) {
      out.push(path.join(dir, entry.name));
    }
  }
  return out;
}

/**
 * 剥离单行与块注释（严格保留换行符以保持行号 1:1 精确映射，字符串字面量原样保留）
 */
function stripCommentsKeepLines(src) {
  let out = '';
  let i = 0;
  const n = src.length;
  let inLineComment = false;
  let inBlockComment = false;
  let inString = false;
  let quoteChar = '';
  let escaped = false;

  while (i < n) {
    const ch = src[i];
    const next = i + 1 < n ? src[i + 1] : '';

    if (inLineComment) {
      if (ch === '\n') {
        inLineComment = false;
        out += '\n';
      } else {
        out += ' ';
      }
      i += 1;
      continue;
    }

    if (inBlockComment) {
      if (ch === '*' && next === '/') {
        inBlockComment = false;
        out += '  ';
        i += 2;
      } else {
        out += ch === '\n' ? '\n' : ' ';
        i += 1;
      }
      continue;
    }

    if (inString) {
      out += ch;
      if (escaped) {
        escaped = false;
      } else if (ch === '\\') {
        escaped = true;
      } else if (ch === quoteChar) {
        inString = false;
      }
      i += 1;
      continue;
    }

    if (ch === '/' && next === '/') {
      inLineComment = true;
      out += '  ';
      i += 2;
      continue;
    }

    if (ch === '/' && next === '*') {
      inBlockComment = true;
      out += '  ';
      i += 2;
      continue;
    }

    if (ch === '"') {
      inString = true;
      quoteChar = '"';
      escaped = false;
      out += ch;
      i += 1;
      continue;
    }

    out += ch;
    i += 1;
  }
  return out;
}

/**
 * 裁剪 Rust 源码尾部 `#[cfg(test)] mod tests { ... }` 块（保留行号），避免单测用例误报
 */
function maskRustCfgTestBlocks(cleanSrc) {
  const lines = cleanSrc.split('\n');
  let inCfgTest = false;
  let waitingBrace = false;
  let braceDepth = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (!inCfgTest && /^\s*#\[\s*cfg\s*\(\s*test\s*\)\s*\]/.test(line)) {
      waitingBrace = true;
      inCfgTest = true;
      braceDepth = 0;
      lines[i] = '';
      continue;
    }
    if (inCfgTest) {
      for (let k = 0; k < line.length; k += 1) {
        if (line[k] === '{') {
          braceDepth += 1;
          waitingBrace = false;
        } else if (line[k] === '}') {
          braceDepth -= 1;
        }
      }
      lines[i] = '';
      if (!waitingBrace && braceDepth <= 0) {
        inCfgTest = false;
      }
    }
  }
  return lines.join('\n');
}

function scanFileForPortableLeaks(relPath, rawContent) {
  let clean = stripCommentsKeepLines(rawContent);
  if (relPath.endsWith('.rs')) {
    clean = maskRustCfgTestBlocks(clean);
  }
  const lines = clean.split('\n');
  const hits = [];

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    if (!APPDATA_ACCESS_RE.test(line)) {
      continue;
    }

    const start = Math.max(0, idx - CONTEXT_WINDOW_BEFORE_LINES);
    const end = Math.min(lines.length - 1, idx + CONTEXT_WINDOW_AFTER_LINES);
    const windowText = lines.slice(start, end + 1).join('\n');

    if (TOOLS3000_DATA_SEG_RE.test(windowText)) {
      hits.push({
        line: idx + 1,
        snippet: line.trim(),
      });
    }
  }
  return hits;
}

function main() {
  const files = [
    ...walkSourceFiles(path.join(REPO_ROOT, 'crates')),
    ...walkSourceFiles(SRC_ROOT),
  ];
  const violations = [];
  const ratchetNotices = [];
  let scannedFiles = 0;
  let ssotSkipped = 0;
  let readonlyWhitelistedHits = 0;
  let pendingRatchetHits = 0;

  for (const absPath of files) {
    const rel = toRelPosix(absPath);
    scannedFiles += 1;

    if (SSOT_PATH_RESOLVER_FILES.has(rel)) {
      ssotSkipped += 1;
      continue;
    }

    const raw = fs.readFileSync(absPath, 'utf8');
    const hits = scanFileForPortableLeaks(rel, raw);
    if (hits.length === 0) {
      continue;
    }

    if (Object.prototype.hasOwnProperty.call(READONLY_LEGACY_PROBE_CEILINGS, rel)) {
      const cap = READONLY_LEGACY_PROBE_CEILINGS[rel];
      if (hits.length <= cap) {
        readonlyWhitelistedHits += hits.length;
        continue;
      }
      violations.push(
        `[PortablePathGate] ${rel} 只读白名单命中数 (${hits.length}) 超过上限 (${cap}): 行 ${hits.map((h) => h.line).join(', ')}`,
      );
      continue;
    }

    if (Object.prototype.hasOwnProperty.call(PENDING_MIGRATION_RATCHET, rel)) {
      const cap = PENDING_MIGRATION_RATCHET[rel];
      if (hits.length <= cap) {
        pendingRatchetHits += hits.length;
        for (const h of hits) {
          ratchetNotices.push(`${rel}:${h.line}`);
        }
        continue;
      }
      violations.push(
        `[PortablePathGate] ${rel} 待收尾棘轮命中数 (${hits.length}) 超过登记上限 (${cap}): 行 ${hits.map((h) => h.line).join(', ')}`,
      );
      continue;
    }

    for (const h of hits) {
      violations.push(
        `[PortablePathGate] ${rel}:${h.line} 禁止绕过 SSOT 直接将系统 AppData 与 Tools3000 目录拼接（请统一改用 WinUtils::getAppDataDirectory() 或 tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()） -> ${h.snippet}`,
      );
    }
  }

  // 单向棘轮提示：若登记的待迁移文件已修复清零，提示及时删除棘轮条目
  for (const [rel, cap] of Object.entries(PENDING_MIGRATION_RATCHET)) {
    const absPath = path.join(REPO_ROOT, rel);
    if (!fs.existsSync(absPath)) continue;
    const raw = fs.readFileSync(absPath, 'utf8');
    const actual = scanFileForPortableLeaks(rel, raw).length;
    if (actual < cap) {
      console.log(
        `[INFO] 便携路径棘轮可收紧: ${rel} 当前命中 ${actual} 处（原上限 ${cap}），建议更新 PENDING_MIGRATION_RATCHET`,
      );
    }
  }

  if (files.length === 0 || scannedFiles === 0 || ssotSkipped === 0) {
    violations.push(
      `[Fail-Closed] 便携路径门禁扫描异常 (files=${files.length}, scanned=${scannedFiles}, ssot=${ssotSkipped})，禁止空扫描放行`,
    );
  }

  if (violations.length > 0) {
    console.error('[ERROR] 便携数据目录防 C 盘泄漏静态门禁未通过:');
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] 便携路径静态门禁通过 (已扫描 ${scannedFiles} 个源码文件, SSOT 豁免 ${ssotSkipped} 个, 只读探测白名单 ${readonlyWhitelistedHits} 处, 待清零棘轮 ${pendingRatchetHits} 处)`,
  );
  if (ratchetNotices.length > 0) {
    console.log(`[INFO] 待主代理顺手接线清零的历史点位: ${ratchetNotices.join(', ')}`);
  }
}

main();
