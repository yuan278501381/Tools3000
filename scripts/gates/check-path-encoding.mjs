/**
 * check-path-encoding.mjs — 全 16 语种跨代码页 Unicode 路径安全与零 C++/Slint 回流静态门禁
 *
 * 扫描全仓 Rust 源码 (crates/ 与 src/)：
 *   1. 强制拦截 Win32 ANSI 窄串文件/动态库 API（LoadLibraryA、CreateFileA、ShellExecuteA 等），
 *      统一要求使用 Unicode *W API 与 std::path::Path / OsStr；
 *   2. 永久守护零 C++/Slint 回流红线：crates/ 与 src/ 中严禁重新引入 .cpp/.h/.slint 文件。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const IGNORED_DIRS = new Set(['target', 'third_party', 'node_modules', '.git', 'build', 'dist']);
const BANNED_LEGACY_EXTS = new Set(['.h', '.hpp', '.hh', '.c', '.cc', '.cpp', '.cxx', '.slint']);
const BANNED_ANSI_WIN_APIS = /\b(?:LoadLibraryA|LoadLibraryExA|CreateFileA|GetFileAttributesA|GetFileAttributesExA|ShellExecuteA|ShellExecuteExA|MoveFileA|MoveFileExA|DeleteFileA|CopyFileA|FindFirstFileA|CreateDirectoryA|SetCurrentDirectoryA|GetModuleFileNameA)\s*\(/;

function walk(dir, rsOut, legacyOut) {
  if (!fs.existsSync(dir)) return;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORED_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(full, rsOut, legacyOut);
    } else {
      const ext = path.extname(entry.name).toLowerCase();
      if (ext === '.rs') rsOut.push(full);
      else if (BANNED_LEGACY_EXTS.has(ext)) legacyOut.push(full);
    }
  }
}

function main() {
  const rsFiles = [];
  const legacyFiles = [];
  walk(path.join(REPO_ROOT, 'crates'), rsFiles, legacyFiles);
  walk(path.join(REPO_ROOT, 'src'), rsFiles, legacyFiles);

  if (rsFiles.length === 0) {
    console.error('[ERROR] [Fail-Closed] 未扫描到任何 .rs 源文件，禁止空扫描放行！');
    process.exit(1);
  }

  const violations = [];
  for (const lf of legacyFiles) {
    const rel = path.relative(REPO_ROOT, lf).replace(/\\/g, '/');
    violations.push(`[ZeroLegacyGate] 禁止重新引入已退役的 C/C++/Slint 源码文件: ${rel}`);
  }

  for (const file of rsFiles) {
    const rel = path.relative(REPO_ROOT, file).replace(/\\/g, '/');
    const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (line.includes('path-encoding-allow')) continue;
      const code = line.replace(/\/\/.*$/, '');
      if (BANNED_ANSI_WIN_APIS.test(code)) {
        violations.push(`${rel}:${i + 1} 禁止调用 ANSI 窄串 Win32 文件/库 API，请改用 Unicode *W 版本`);
      }
    }
  }

  if (violations.length > 0) {
    console.error(`[ERROR] 路径跨代码页编码与纯 Rust 边界门禁拦截 ${violations.length} 处违规:`);
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] 路径跨代码页编码与纯 Rust 边界门禁通过 (扫描 ${rsFiles.length} 个 Rust 文件, 0 ANSI 违规, 0 C++/Slint 残留)`,
  );
}

main();
