/**
 * run-static-gates.mjs — 并发执行 Tools3000 仓库级 17 重原生、架构、安全、DPI、兼容红线、设置契约、资源卫生、资产边界、RPC 对账、SBOM 许可与多语言静态质量门禁
 */
import { spawn } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const STATIC_GATE_SCRIPTS = [
  'check-i18n.mjs',
  'check-native-i18n.mjs',
  'check-logger.mjs',
  'check-trim-workingset.mjs',
  'check-path-encoding.mjs',
  'check-module-insights-sync.mjs',
  'check-architecture-boundaries.mjs',
  'check-dpi-scale-ssot.mjs',
  'check-resilience.mjs',
  'check-resource-hygiene.mjs',
  'check-asset-boundaries.mjs',
  'check-portable-paths.mjs',
  'check-settings-contract.mjs',
  'check-compat-invariants.mjs',
  'check-rpc-parity.mjs',
  'check-sbom-licenses.mjs',
  'check-security-hygiene.mjs',
];

function runGateScript(scriptName) {
  return new Promise((resolve) => {
    const startMs = Date.now();
    const scriptPath = path.join(SCRIPT_DIR, scriptName);
    const child = spawn(process.execPath, [scriptPath], {
      cwd: REPO_ROOT,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });

    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (chunk) => {
      stdout += chunk.toString('utf8');
    });
    child.stderr.on('data', (chunk) => {
      stderr += chunk.toString('utf8');
    });

    child.on('error', (err) => {
      resolve({
        scriptName,
        code: 1,
        stdout,
        stderr: `${stderr}\n[ERROR] 无法启动静态门禁脚本 ${scriptName}: ${err.message}`,
        elapsedMs: Date.now() - startMs,
      });
    });

    child.on('close', (code) => {
      resolve({
        scriptName,
        code: code ?? 1,
        stdout,
        stderr,
        elapsedMs: Date.now() - startMs,
      });
    });
  });
}

async function main() {
  const wallStart = Date.now();
  const results = await Promise.all(STATIC_GATE_SCRIPTS.map(runGateScript));

  let failedCount = 0;
  for (const res of results) {
    if (res.stdout) process.stdout.write(res.stdout);
    if (res.stderr) process.stderr.write(res.stderr);
    if (res.code !== 0) {
      failedCount += 1;
      console.error(`[ERROR] 静态门禁未通过: ${res.scriptName} (exit=${res.code}, ${res.elapsedMs}ms)`);
    }
  }

  const wallMs = Date.now() - wallStart;
  if (failedCount > 0) {
    console.error(`[ERROR] 共 ${failedCount}/${STATIC_GATE_SCRIPTS.length} 项静态门禁失败 (${wallMs}ms)`);
    process.exit(1);
  }
  console.log(`[OK] ${STATIC_GATE_SCRIPTS.length} 重并发静态规范门禁全部通过 (${wallMs}ms)`);
}

main();
