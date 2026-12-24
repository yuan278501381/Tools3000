#!/usr/bin/env node
/**
 * engine.mjs — Tools3000 CAT-TIA (Content-Addressed Test + True Compiler-Graph TIA) 主引擎
 *
 * 统一服务开发态、AI 迭代态、deploy.ps1 与 release.ps1：
 *   - 同一业务内容指纹在同一工具链下永远只测一次；
 *   - 支持 smart / affected / release / full-nocache / status / prune / plan 七大模式；
 *   - 内置独立沙箱目录 (TOOLS3000_DATA_ROOT) + 只读 OCR 模型目录联接 + GTest 全量用例数学对账。
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile, execFileSync, spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import {
  CACHE_DIR_NAME,
  RESOURCE_POOL,
  TEST_TIER,
  TIA_GRAPH_SNAPSHOT_NAME,
} from './constants.mjs';
import {
  FileHasher,
  computeEnvironmentFingerprint,
  toPosixRel,
} from './fingerprint.mjs';
import { ReceiptCacheStore } from './cache-store.mjs';
import {
  analyzeImpactAndSafety,
  discoverAllUnits,
  getGitChangedFiles,
} from './discovery.mjs';
import { scheduleWithResourcePools } from './scheduler.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_PROJECT_ROOT = path.resolve(__dirname, '..', '..');

const DEFAULT_SPAWN_TIMEOUT_MS = 240_000;
const RUST_WORKSPACE_TEST_TIMEOUT_MS = 600_000;
const CI_CPP_UNIT_TIMEOUT_MS = 240_000;
let rustWorkspaceSerialChain = Promise.resolve();

function withRustWorkspaceLock(fn) {
  const next = rustWorkspaceSerialChain.then(fn, fn);
  rustWorkspaceSerialChain = next.then(() => {}, () => {});
  return next;
}
const CI_HEARTBEAT_INTERVAL_MS = 15_000;
const EXIT_PIPE_GRACE_MS = 1500;
const GTEST_LIST_TIMEOUT_MS = 30_000;
const TIMEOUT_DIAG_TAIL_LINES = 40;
const STACK_DUMP_WAIT_MS = 4500;

function parseCliArgs(argv) {
  const opts = {
    projectRoot: DEFAULT_PROJECT_ROOT,
    mode: 'smart', // smart | affected | release | full-nocache | status | prune | plan
    scopes: ['all'],
    baseRef: '',
    arch: 'x64',
    config: 'Release',
    exePath: '',
    noCache: false,
    dryRun: false,
    json: false,
    verbose: false,
    pruneAll: false,
    includeNightlyE2e: false,
    failFast: false,
    excludeUnits: [],
  };

  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    switch (a) {
      case '--root': opts.projectRoot = path.resolve(argv[++i]); break;
      case '--mode': opts.mode = String(argv[++i] || 'smart').toLowerCase(); break;
      case '--scope': opts.scopes = String(argv[++i] || 'all').split(',').map((s) => s.trim().toLowerCase()).filter(Boolean); break;
      case '--base': opts.baseRef = String(argv[++i] || ''); break;
      case '--arch': opts.arch = String(argv[++i] || 'x64').toLowerCase(); break;
      case '--config': opts.config = String(argv[++i] || 'Release'); break;
      case '--exe': opts.exePath = String(argv[++i] || ''); break;
      case '--no-cache': opts.noCache = true; break;
      case '--dry-run': opts.dryRun = true; break;
      case '--json': opts.json = true; break;
      case '--verbose': opts.verbose = true; break;
      case '--all': opts.pruneAll = true; break;
      case '--include-nightly-e2e': opts.includeNightlyE2e = true; break;
      case '--fail-fast': opts.failFast = true; break;
      case '--exclude-units':
        opts.excludeUnits = String(argv[++i] || '').split(',').map((s) => s.trim().toLowerCase()).filter(Boolean);
        break;
      default: break;
    }
  }

  if (opts.mode === 'full-nocache') {
    opts.noCache = true;
  }
  return opts;
}

function getGitHeadShort(projectRoot) {
  try {
    return execFileSync('git', ['rev-parse', '--short', 'HEAD'], {
      cwd: projectRoot,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      windowsHide: true,
    }).trim();
  } catch {
    return 'unknown';
  }
}

function resolveCargoPath() {
  const candidates = [
    'cargo',
    path.join(process.env.USERPROFILE || '', '.cargo', 'bin', 'cargo.exe'),
  ];
  for (const c of candidates) {
    try {
      execFileSync(c, ['--version'], { stdio: 'ignore', windowsHide: true });
      return c;
    } catch {}
  }
  return 'cargo';
}

function requestLiveStackDumpAsync(pid, onComplete) {
  if (!pid || process.platform !== 'win32') {
    onComplete();
    return;
  }
  // 必须异步派发触发器，绝不阻塞 Node.js 事件循环，确保子进程向 stderr 管道写出完整
  // 多线程符号化栈回溯（可能 >4KB）时父进程持续抽干管道，彻底杜绝匿名管道满载互锁。
  const psCmd =
    `$req = [System.Threading.EventWaitHandle]::OpenExisting('Local\\Tools3000TestStackDump_${pid}'); ` +
    `$done = $null; try { $done = [System.Threading.EventWaitHandle]::OpenExisting('Local\\Tools3000TestStackDumpDone_${pid}') } catch {}; ` +
    `[void]$req.Set(); if ($done) { [void]$done.WaitOne(${STACK_DUMP_WAIT_MS}) } else { Start-Sleep -Milliseconds 1200 }`;
  let finished = false;
  const doneOnce = () => {
    if (finished) return;
    finished = true;
    onComplete();
  };
  try {
    execFile(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-Command', psCmd],
      { windowsHide: true, timeout: STACK_DUMP_WAIT_MS + 2500 },
      () => doneOnce()
    );
  } catch {
    doneOnce();
  }
}

function killProcessTree(pid) {
  if (!pid) return;
  try {
    if (process.platform === 'win32') {
      execFileSync('taskkill', ['/F', '/T', '/PID', String(pid)], {
        stdio: 'ignore',
        windowsHide: true,
        timeout: 5000,
      });
    } else {
      process.kill(pid, 'SIGKILL');
    }
  } catch {}
}

function extractTailLines(text, maxLines) {
  if (!text) return '';
  const lines = text.trimEnd().split(/\r?\n/);
  return lines.slice(-maxLines).join('\n');
}

function spawnCapture(
  command,
  args,
  {
    cwd,
    env,
    timeoutMs = DEFAULT_SPAWN_TIMEOUT_MS,
    exitGraceMs = EXIT_PIPE_GRACE_MS,
    heartbeatMs = 0,
    onHeartbeat = null,
  } = {}
) {
  return new Promise((resolve) => {
    const startMs = Date.now();
    const child = spawn(command, args, {
      cwd,
      env: { ...process.env, ...(env || {}) },
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
      shell: false,
    });
    let stdout = '';
    let stderr = '';
    let timedOut = false;
    let settled = false;
    let timer = null;
    let exitGraceTimer = null;
    let heartbeatTimer = null;
    let lastActiveTest = '';
    let stdoutLineBuf = '';

    const destroyPipes = () => {
      try { child.stdout?.removeAllListeners('data'); } catch {}
      try { child.stderr?.removeAllListeners('data'); } catch {}
      try { child.stdout?.destroy(); } catch {}
      try { child.stderr?.destroy(); } catch {}
    };

    const finish = (payload) => {
      if (settled) return;
      settled = true;
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
      if (exitGraceTimer) {
        clearTimeout(exitGraceTimer);
        exitGraceTimer = null;
      }
      if (heartbeatTimer) {
        clearInterval(heartbeatTimer);
        heartbeatTimer = null;
      }
      resolve(payload);
    };

    if (heartbeatMs > 0 && typeof onHeartbeat === 'function') {
      heartbeatTimer = setInterval(() => {
        if (settled) return;
        try {
          onHeartbeat(Date.now() - startMs, lastActiveTest);
        } catch {}
      }, heartbeatMs);
    }

    if (timeoutMs > 0) {
      timer = setTimeout(() => {
        if (settled) return;
        timedOut = true;
        // 异步触发活体全线程调用栈抓取，期间事件循环持续抽干 stdout/stderr 管道，完成后再终结进程树
        requestLiveStackDumpAsync(child.pid, () => {
          if (settled) return;
          setTimeout(() => {
            if (settled) return;
            const tail = extractTailLines(stdout, TIMEOUT_DIAG_TAIL_LINES);
            const tailNote = tail ? `\n[DIAG] 超时前 stdout 最后 ${TIMEOUT_DIAG_TAIL_LINES} 行:\n${tail}` : '';
            stderr += `\n[ERROR] [CAT-TIA] 子进程执行超时 (${Math.round(timeoutMs / 1000)}s)，已强制终止进程树 (PID=${child.pid})${tailNote}`;
            killProcessTree(child.pid);
            destroyPipes();
            // 严禁在超时后继续阻塞等待 'close'：若孤儿孙进程在 Windows 上继承了匿名管道写端，
            // 'close' 将永远不会触发，必须立即结算并返回超时码 124。
            finish({
              code: 124,
              stdout,
              stderr,
              durationMs: Date.now() - startMs,
              timedOut: true,
              pipeDetached: true,
            });
          }, 250);
        });
      }, timeoutMs);
    }

    child.stdout.on('data', (chunk) => {
      const text = chunk.toString('utf8');
      stdout += text;
      stdoutLineBuf += text;
      const lines = stdoutLineBuf.split(/\r?\n/);
      stdoutLineBuf = lines.pop() ?? '';
      for (const line of lines) {
        const m = line.match(/\[\s*RUN\s*\]\s+(\S+)/);
        if (m) lastActiveTest = m[1];
      }
    });
    child.stderr.on('data', (chunk) => { stderr += chunk.toString('utf8'); });

    child.on('error', (err) => {
      destroyPipes();
      finish({
        code: 1,
        stdout,
        stderr: `${stderr}\n${err.message}`,
        durationMs: Date.now() - startMs,
        timedOut: false,
        pipeDetached: false,
      });
    });

    child.on('exit', (code, signal) => {
      if (settled) return;
      const exitCode = code ?? (signal ? 128 : 1);
      if (exitGraceMs > 0 && !exitGraceTimer) {
        exitGraceTimer = setTimeout(() => {
          if (settled) return;
          destroyPipes();
          stderr += `\n[WARN] [CAT-TIA] 子进程已退出 (code=${exitCode}) 但 stdout/stderr 管道未在 ${exitGraceMs}ms 内闭合（疑似孙进程继承管道句柄），已主动断开管道并继续。`;
          finish({
            code: timedOut ? 124 : exitCode,
            stdout,
            stderr,
            durationMs: Date.now() - startMs,
            timedOut,
            pipeDetached: true,
          });
        }, exitGraceMs);
      }
    });

    child.on('close', (code) => {
      finish({
        code: timedOut ? 124 : (code ?? 1),
        stdout,
        stderr,
        durationMs: Date.now() - startMs,
        timedOut,
        pipeDetached: false,
      });
    });
  });
}

function parseGtestEnabledList(exePath) {
  const out = execFileSync(exePath, ['--gtest_list_tests'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
    maxBuffer: 16 * 1024 * 1024,
    timeout: GTEST_LIST_TIMEOUT_MS,
  });
  const tests = [];
  let suite = '';
  for (const line of out.split(/\r?\n/)) {
    const sm = line.match(/^(\S+)\.\s*(?:#.*)?$/);
    if (sm) {
      suite = sm[1];
      continue;
    }
    const cm = line.match(/^\s+(\S+)/);
    if (cm && suite) {
      const caseName = cm[1].replace(/#.*$/, '').trim();
      if (!suite.startsWith('DISABLED_') && !caseName.startsWith('DISABLED_')) {
        tests.push(`${suite}.${caseName}`);
      }
    }
  }
  return tests;
}

function createSandboxDir(tag) {
  const dir = path.join(
    os.tmpdir(),
    `tools3000_cattia_${tag.replace(/[^a-zA-Z0-9_-]/g, '_')}_${process.pid}_${crypto.randomBytes(3).toString('hex')}`
  );
  fs.mkdirSync(dir, { recursive: true });
  const hostModels = path.join(process.env.LOCALAPPDATA || '', 'Tools3000', 'models');
  if (hostModels && fs.existsSync(hostModels)) {
    const juncPath = path.join(dir, 'models');
    try {
      fs.symlinkSync(hostModels, juncPath, 'junction');
    } catch {
      // 若无权限创建 junction，忽略并由单测按需降级
    }
  }
  return dir;
}

function cleanupSandboxDir(dir) {
  if (!dir || !fs.existsSync(dir)) return;
  const juncPath = path.join(dir, 'models');
  if (fs.existsSync(juncPath)) {
    try { fs.rmdirSync(juncPath); } catch {}
  }
  try { fs.rmSync(dir, { recursive: true, force: true }); } catch {}
}

/**
 * 执行单个 C++ GTest 领域可执行文件（带独立沙箱 + 全量用例数学防漏对账）
 */
async function executeCppUnit(unit) {
  if (!fs.existsSync(unit.exePath)) {
    return {
      passed: false,
      durationMs: 0,
      passedCount: 0,
      stdout: '',
      stderr: `[ERROR] 找不到已编译的 C++ 测试可执行文件: ${unit.exePath}（请先编译目标 ${unit.targetName}）`,
    };
  }

  let expectedTests;
  try {
    expectedTests = parseGtestEnabledList(unit.exePath);
  } catch (err) {
    return {
      passed: false,
      durationMs: 0,
      passedCount: 0,
      stdout: '',
      stderr: `[ERROR] 列举 GTest 用例失败 (${unit.targetName}): ${err.message}`,
    };
  }

  const sandboxDir = createSandboxDir(unit.domain);
  const isCi = process.env.CI === 'true' || process.env.GITHUB_ACTIONS === 'true';
  const gtestArgs = isCi ? ['--gtest_print_time=1'] : ['--gtest_brief=1'];
  const timeoutMs = isCi ? CI_CPP_UNIT_TIMEOUT_MS : DEFAULT_SPAWN_TIMEOUT_MS;
  try {
    const res = await spawnCapture(unit.exePath, gtestArgs, {
      cwd: path.dirname(unit.exePath),
      env: {
        TOOLS3000_DATA_ROOT: sandboxDir,
        TOOLS3000_TEST_MODE: '1',
      },
      timeoutMs,
      heartbeatMs: isCi ? CI_HEARTBEAT_INTERVAL_MS : 0,
      onHeartbeat: isCi
        ? (elapsedMs, activeTest) => {
            const sec = Math.round(elapsedMs / 1000);
            const cur = activeTest ? ` | active=${activeTest}` : '';
            console.log(`[WAIT]      ${unit.id.padEnd(28)} (elapsed=${sec}s${cur})`);
          }
        : null,
    });

    const ranMatch = res.stdout.match(/\[==========\]\s+(\d+)\s+tests?\s+from\s+\d+\s+test\s+suites?\s+ran/);
    const ranCount = ranMatch ? Number(ranMatch[1]) : 0;

    if (res.code !== 0) {
      return {
        passed: false,
        durationMs: res.durationMs,
        passedCount: ranCount,
        expectedCount: expectedTests.length,
        stdout: res.stdout,
        stderr: res.stderr,
      };
    }

    if (expectedTests.length > 0 && ranCount !== expectedTests.length) {
      return {
        passed: false,
        durationMs: res.durationMs,
        passedCount: ranCount,
        expectedCount: expectedTests.length,
        stdout: res.stdout,
        stderr: `${res.stderr}\n[ERROR] GTest 数学防漏守卫触发 (${unit.targetName}): 实际运行 ${ranCount} != 预期 ${expectedTests.length}`,
      };
    }

    return {
      passed: true,
      durationMs: res.durationMs,
      passedCount: ranCount,
      expectedCount: expectedTests.length,
      stdout: res.stdout,
      stderr: res.stderr,
    };
  } finally {
    cleanupSandboxDir(sandboxDir);
  }
}

async function executeRustUnit(unit, { arch, projectRoot }) {
  const cargoExe = resolveCargoPath();
  const hostArch = process.arch === 'arm64' ? 'arm64' : 'x64';
  const isCrossCompile = arch !== hostArch;
  const target = arch === 'arm64' ? 'aarch64-pc-windows-msvc' : 'x86_64-pc-windows-msvc';
  const rootCargoToml = projectRoot ? path.join(projectRoot, 'Cargo.toml') : '';
  const hasRootWorkspace = Boolean(rootCargoToml) && fs.existsSync(rootCargoToml);

  const runTest = async () => {
    const args = hasRootWorkspace
      ? ['test', '-p', unit.crateName]
      : ['test'];
    if (isCrossCompile) {
      args.push('--target', target);
    }
    const res = await spawnCapture(cargoExe, args, {
      cwd: hasRootWorkspace ? projectRoot : unit.crateDir,
      timeoutMs: RUST_WORKSPACE_TEST_TIMEOUT_MS,
    });

    let passedCount = 0;
    for (const m of res.stdout.matchAll(/test result: ok\.\s+(\d+)\s+passed/g)) {
      passedCount += Number(m[1]);
    }
    return {
      passed: res.code === 0,
      durationMs: res.durationMs,
      passedCount,
      stdout: res.stdout,
      stderr: res.stderr,
    };
  };

  // 统一 Workspace 共享单一 target/ 目录：排队在 spawnCapture 之前串行获取 Cargo 构建锁，
  // 彻底避免并发排队时长被误计入子进程超时，同时复用同一份共享依赖编译缓存。
  return hasRootWorkspace ? withRustWorkspaceLock(runTest) : runTest();
}

async function executeStaticGateUnit(unit, { projectRoot }) {
  const res = await spawnCapture(process.execPath, [unit.scriptAbs], {
    cwd: unit.cwd || projectRoot,
  });
  return {
    passed: res.code === 0,
    durationMs: res.durationMs,
    passedCount: res.code === 0 ? 1 : 0,
    stdout: res.stdout,
    stderr: res.stderr,
  };
}

async function executeNodeTestUnit(unit, { projectRoot }) {
  const res = await spawnCapture(process.execPath, ['--test', unit.testFileAbs], {
    cwd: projectRoot,
  });
  const m = res.stdout.match(/pass\s+(\d+)/);
  const passedCount = m ? Number(m[1]) : (res.code === 0 ? 1 : 0);
  return {
    passed: res.code === 0,
    durationMs: res.durationMs,
    passedCount,
    stdout: res.stdout,
    stderr: res.stderr,
  };
}

function splitArgTokens(template) {
  const tokens = [];
  const rx = /"([^"]*)"|'([^']*)'|(\S+)/g;
  let m;
  while ((m = rx.exec(template)) !== null) {
    tokens.push(m[1] ?? m[2] ?? m[3]);
  }
  return tokens;
}

function capturePreExistingTools3000Pids() {
  if (process.platform !== 'win32') return [];
  try {
    const out = execFileSync(
      'pwsh.exe',
      [
        '-NoProfile',
        '-NonInteractive',
        '-Command',
        "(@(Get-Process -Name 'Tools3000*' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)) -join ','",
      ],
      {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'ignore'],
        windowsHide: true,
        timeout: 5000,
      }
    ).trim();
    if (!out) return [];
    return out
      .split(',')
      .map((s) => Number(s.trim()))
      .filter((n) => Number.isInteger(n) && n > 0);
  } catch {
    return [];
  }
}

function readJsonSafe(filePath) {
  try {
    if (!filePath || !fs.existsSync(filePath)) return null;
    return JSON.parse(fs.readFileSync(filePath, 'utf8'));
  } catch {
    return null;
  }
}

async function stopSidecarGracefully(sidecarChild, stopFlagPath, waitMs = 3500) {
  if (!sidecarChild) return;
  try {
    fs.writeFileSync(stopFlagPath, 'stop', 'utf8');
  } catch {}

  if (sidecarChild.exitCode !== null) return;
  await new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      try {
        killProcessTree(sidecarChild.pid);
      } catch {}
      finish();
    }, waitMs);
    sidecarChild.once('close', finish);
    sidecarChild.once('exit', finish);
  });
}

async function executeE2eUnit(unit, { projectRoot, exePath }) {
  const resolvedExe = exePath
    ? path.resolve(projectRoot, exePath)
    : path.join(projectRoot, 'deploy_dist', 'Tools3000.exe');
  const binDir = path.dirname(resolvedExe);

  if (!fs.existsSync(resolvedExe)) {
    return {
      passed: false,
      durationMs: 0,
      passedCount: 0,
      stdout: '',
      stderr: `[ERROR] 找不到待测主程序二进制: ${resolvedExe}（无法执行 E2E ${unit.id}）`,
    };
  }

  const rawArgs = splitArgTokens(unit.argsTemplate).map((tok) =>
    tok.replace(/\{EXE\}/g, resolvedExe).replace(/\{BIN_DIR\}/g, binDir)
  );

  const hygieneHelper = path.join(projectRoot, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1');
  const enableHygiene =
    process.platform === 'win32' &&
    fs.existsSync(hygieneHelper) &&
    process.env.TOOLS3000_DISABLE_E2E_HYGIENE !== '1';

  const preExistingPids = enableHygiene ? capturePreExistingTools3000Pids() : [];
  const hygieneSessionDir = enableHygiene
    ? fs.mkdtempSync(path.join(os.tmpdir(), `t3k_hygiene_${unit.e2eId.replace(/[^a-zA-Z0-9_-]/g, '_')}_`))
    : '';
  const stopFlagPath = hygieneSessionDir ? path.join(hygieneSessionDir, 'stop.flag') : '';
  const sidecarReportPath = hygieneSessionDir ? path.join(hygieneSessionDir, 'sidecar.json') : '';
  const postReportPath = hygieneSessionDir ? path.join(hygieneSessionDir, 'post-exit.json') : '';
  const customReportPath = hygieneSessionDir ? path.join(hygieneSessionDir, 'e2e-inline.json') : '';

  let sidecarChild = null;
  if (enableHygiene && unit.resourcePool === RESOURCE_POOL.DESKTOP_EXCLUSIVE) {
    const sidecarArgs = [
      '-NoProfile',
      '-ExecutionPolicy',
      'Bypass',
      '-File',
      hygieneHelper,
      '-Mode',
      'WatchE2eSidecar',
      '-Profile',
      'E2eActive',
      '-BinDirectory',
      binDir,
      '-StopSignalFile',
      stopFlagPath,
      '-ReportPath',
      sidecarReportPath,
      '-EmitJson',
    ];
    if (preExistingPids.length > 0) {
      sidecarArgs.push('-ExcludePids', preExistingPids.join(','));
    }
    try {
      sidecarChild = spawn('pwsh.exe', sidecarArgs, {
        cwd: projectRoot,
        stdio: ['ignore', 'ignore', 'ignore'],
        windowsHide: true,
      });
    } catch {
      sidecarChild = null;
    }
  }

  let res;
  let extraStdout = '';
  let extraStderr = '';
  let hygieneFailed = false;

  try {
    const childEnv = {
      TOOLS3000_CAT_TIA_MANAGED: '1',
    };
    if (enableHygiene) {
      childEnv.TOOLS3000_HYGIENE_AUDIT_HELPER = hygieneHelper;
      childEnv.TOOLS3000_HYGIENE_REPORT_FILE = customReportPath;
    }

    res = await spawnCapture(
      'pwsh.exe',
      ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', unit.scriptAbs, ...rawArgs],
      {
        cwd: projectRoot,
        env: childEnv,
      }
    );

    if (enableHygiene) {
      await stopSidecarGracefully(sidecarChild, stopFlagPath, 3500);
      sidecarChild = null;

      // 汇总伴生 Sidecar 运行期活体内核资源卫生报告
      const sidecarJson = readJsonSafe(sidecarReportPath);
      if (sidecarJson) {
        for (const w of sidecarJson.warnings || []) {
          extraStdout += `\n${w}`;
        }
        if (sidecarJson.passed === false) {
          hygieneFailed = true;
          extraStderr += `\n[ERROR] [CAT-TIA/Hygiene] E2E (${unit.id}) 运行期内核资源卫生审计拦截 ${(sidecarJson.violations || []).length} 项违规:`;
          for (const v of sidecarJson.violations || []) {
            extraStderr += `\n  - ${v}`;
          }
        }
      }

      // 宽限 500ms 后强制执行退出后孤儿进程清扫断言（遵守 DEMAND_START 服务契约）
      await new Promise((r) => setTimeout(r, 500));
      const postArgs = [
        '-NoProfile',
        '-ExecutionPolicy',
        'Bypass',
        '-File',
        hygieneHelper,
        '-Mode',
        'PostExitOrphanCheck',
        '-Profile',
        'E2eActive',
        '-BinDirectory',
        binDir,
        '-ReportPath',
        postReportPath,
        '-KillOrphans',
        '-EmitJson',
      ];
      if (preExistingPids.length > 0) {
        postArgs.push('-ExcludePids', preExistingPids.join(','));
      }
      const postRes = await spawnCapture('pwsh.exe', postArgs, {
        cwd: projectRoot,
        timeoutMs: 25_000,
      });
      const postJson = readJsonSafe(postReportPath);
      if (postJson) {
        for (const w of postJson.warnings || []) {
          extraStdout += `\n${w}`;
        }
        if (postJson.passed === false) {
          hygieneFailed = true;
          extraStderr += `\n[ERROR] [CAT-TIA/Hygiene] E2E (${unit.id}) 退出后孤儿进程门禁拦截 ${(postJson.violations || []).length} 项违规:`;
          for (const v of postJson.violations || []) {
            extraStderr += `\n  - ${v}`;
          }
        }
      } else if (postRes.code !== 0) {
        // 仅记录告警，避免非预期外部权限限制误炸非孤儿测试
        extraStdout += `\n[WARN] [CAT-TIA/Hygiene] PostExitOrphanCheck 未产出 JSON (code=${postRes.code})`;
      }
    }
  } finally {
    if (sidecarChild && sidecarChild.exitCode === null) {
      try { killProcessTree(sidecarChild.pid); } catch {}
    }
    if (hygieneSessionDir) {
      try { fs.rmSync(hygieneSessionDir, { recursive: true, force: true }); } catch {}
    }
  }

  const finalPassed = res.code === 0 && !hygieneFailed;
  return {
    passed: finalPassed,
    durationMs: res.durationMs,
    passedCount: finalPassed ? 1 : 0,
    stdout: `${res.stdout}${extraStdout}`,
    stderr: `${res.stderr}${extraStderr}`,
  };
}

/**
 * 将待执行的 Cache-Miss 单元列表按 E2E 共享会话规则分组：
 *   - 具备非 isolated 的 e2eSession 且属于 desktop-exclusive 池的 E2E 单元，
 *     按 sessionName 归并为一个 Single Session Batch（批次内按 order / id 排序）；
 *   - 其余所有单元（isolated E2E / C++ / Rust / Gates / Node）保持独立单单元调度。
 */
function groupExecutionEntries(toRunEntries) {
  const scheduledItems = [];
  const sessionBatches = new Map();

  for (const entry of toRunEntries) {
    const u = entry.unit;
    const isSharedE2e =
      u &&
      u.kind === 'e2e' &&
      u.resourcePool === RESOURCE_POOL.DESKTOP_EXCLUSIVE &&
      u.e2eSession &&
      u.e2eSession !== 'isolated';

    if (!isSharedE2e) {
      scheduledItems.push({
        type: 'single',
        entry,
        resourcePool: u.resourcePool,
      });
      continue;
    }

    const sessionName = u.e2eSession;
    let batch = sessionBatches.get(sessionName);
    if (!batch) {
      batch = {
        type: 'e2e-session',
        sessionName,
        configProfile: u.e2eProfile || sessionName,
        entries: [],
        resourcePool: RESOURCE_POOL.DESKTOP_EXCLUSIVE,
      };
      sessionBatches.set(sessionName, batch);
      scheduledItems.push(batch);
    }
    batch.entries.push(entry);
  }

  for (const batch of sessionBatches.values()) {
    batch.entries.sort((a, b) => (a.unit.order ?? 100) - (b.unit.order ?? 100) || a.unit.id.localeCompare(b.unit.id));
  }

  return scheduledItems;
}

/**
 * 执行同领域共享会话 E2E 批次：单宿主 + 单 Hygiene Sidecar + 单 PostExitOrphanCheck，
 * 并解析单 Spec 级 JSON 报告供 CAT-TIA 独立记录每个 Spec 的通过凭证。
 */
async function executeE2eSessionBatch(batchItem, { projectRoot, exePath }) {
  const { sessionName, configProfile, entries } = batchItem;
  const resolvedExe = exePath
    ? path.resolve(projectRoot, exePath)
    : path.join(projectRoot, 'deploy_dist', 'Tools3000.exe');
  const binDir = path.dirname(resolvedExe);
  const runnerPath = path.join(projectRoot, 'scripts', 'e2e', 'harness', 'Run-T3kE2ESession.ps1');

  const failAll = (errMsg) => ({
    passed: false,
    sessionName,
    totalDurationMs: 0,
    hostRestarts: 0,
    hygieneFailed: false,
    perEntryResults: entries.map((entry) => ({
      entry,
      passed: false,
      durationMs: 0,
      passedCount: 0,
      stdout: '',
      stderr: errMsg,
    })),
  });

  if (!fs.existsSync(resolvedExe)) {
    return failAll(`[ERROR] 找不到待测主程序二进制: ${resolvedExe}（无法执行 E2E 会话 ${sessionName}）`);
  }
  if (!fs.existsSync(runnerPath)) {
    return failAll(`[ERROR] 找不到共享会话执行器: ${runnerPath}`);
  }

  const hygieneHelper = path.join(projectRoot, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1');
  const enableHygiene =
    process.platform === 'win32' &&
    fs.existsSync(hygieneHelper) &&
    process.env.TOOLS3000_DISABLE_E2E_HYGIENE !== '1';

  const preExistingPids = enableHygiene ? capturePreExistingTools3000Pids() : [];
  const safeSessionTag = sessionName.replace(/[^a-zA-Z0-9_-]/g, '_');
  const sessionTmpDir = fs.mkdtempSync(path.join(os.tmpdir(), `t3k_e2e_session_${safeSessionTag}_`));
  const specListPath = path.join(sessionTmpDir, 'specs.json');
  const resultJsonPath = path.join(sessionTmpDir, 'session-result.json');
  const stopFlagPath = path.join(sessionTmpDir, 'stop.flag');
  const sidecarReportPath = path.join(sessionTmpDir, 'sidecar.json');
  const postReportPath = path.join(sessionTmpDir, 'post-exit.json');
  const customReportPath = path.join(sessionTmpDir, 'e2e-inline.json');

  fs.writeFileSync(
    specListPath,
    JSON.stringify(entries.map((e) => e.unit.scriptAbs), null, 2),
    'utf8'
  );

  let sidecarChild = null;
  if (enableHygiene) {
    const sidecarArgs = [
      '-NoProfile',
      '-ExecutionPolicy',
      'Bypass',
      '-File',
      hygieneHelper,
      '-Mode',
      'WatchE2eSidecar',
      '-Profile',
      'E2eActive',
      '-BinDirectory',
      binDir,
      '-StopSignalFile',
      stopFlagPath,
      '-ReportPath',
      sidecarReportPath,
      '-EmitJson',
    ];
    if (preExistingPids.length > 0) {
      sidecarArgs.push('-ExcludePids', preExistingPids.join(','));
    }
    try {
      sidecarChild = spawn('pwsh.exe', sidecarArgs, {
        cwd: projectRoot,
        stdio: ['ignore', 'ignore', 'ignore'],
        windowsHide: true,
      });
    } catch {
      sidecarChild = null;
    }
  }

  let res;
  let reportJson = null;
  let hygieneStdout = '';
  let hygieneStderr = '';
  let hygieneFailed = false;

  try {
    const childEnv = {
      TOOLS3000_CAT_TIA_MANAGED: '1',
    };
    if (enableHygiene) {
      childEnv.TOOLS3000_HYGIENE_AUDIT_HELPER = hygieneHelper;
      childEnv.TOOLS3000_HYGIENE_REPORT_FILE = customReportPath;
    }

    const sessionTimeoutMs = Math.max(DEFAULT_SPAWN_TIMEOUT_MS, entries.length * 120_000);
    res = await spawnCapture(
      'pwsh.exe',
      [
        '-NoProfile',
        '-ExecutionPolicy',
        'Bypass',
        '-File',
        runnerPath,
        '-SessionName',
        sessionName,
        '-ConfigProfile',
        configProfile,
        '-ExePath',
        resolvedExe,
        '-SpecListFile',
        specListPath,
        '-ResultJsonPath',
        resultJsonPath,
      ],
      {
        cwd: projectRoot,
        env: childEnv,
        timeoutMs: sessionTimeoutMs,
      }
    );

    reportJson = readJsonSafe(resultJsonPath);

    if (enableHygiene) {
      await stopSidecarGracefully(sidecarChild, stopFlagPath, 3500);
      sidecarChild = null;

      const sidecarJson = readJsonSafe(sidecarReportPath);
      if (sidecarJson) {
        for (const w of sidecarJson.warnings || []) {
          hygieneStdout += `\n${w}`;
        }
        if (sidecarJson.passed === false) {
          hygieneFailed = true;
          hygieneStderr += `\n[ERROR] [CAT-TIA/Hygiene] E2E 会话 (${sessionName}) 运行期内核资源卫生审计拦截 ${(sidecarJson.violations || []).length} 项违规:`;
          for (const v of sidecarJson.violations || []) {
            hygieneStderr += `\n  - ${v}`;
          }
        }
      }

      await new Promise((r) => setTimeout(r, 500));
      const postArgs = [
        '-NoProfile',
        '-ExecutionPolicy',
        'Bypass',
        '-File',
        hygieneHelper,
        '-Mode',
        'PostExitOrphanCheck',
        '-Profile',
        'E2eActive',
        '-BinDirectory',
        binDir,
        '-ReportPath',
        postReportPath,
        '-KillOrphans',
        '-EmitJson',
      ];
      if (preExistingPids.length > 0) {
        postArgs.push('-ExcludePids', preExistingPids.join(','));
      }
      const postRes = await spawnCapture('pwsh.exe', postArgs, {
        cwd: projectRoot,
        timeoutMs: 25_000,
      });
      const postJson = readJsonSafe(postReportPath);
      if (postJson) {
        for (const w of postJson.warnings || []) {
          hygieneStdout += `\n${w}`;
        }
        if (postJson.passed === false) {
          hygieneFailed = true;
          hygieneStderr += `\n[ERROR] [CAT-TIA/Hygiene] E2E 会话 (${sessionName}) 退出后孤儿进程门禁拦截 ${(postJson.violations || []).length} 项违规:`;
          for (const v of postJson.violations || []) {
            hygieneStderr += `\n  - ${v}`;
          }
        }
      } else if (postRes.code !== 0) {
        hygieneStdout += `\n[WARN] [CAT-TIA/Hygiene] PostExitOrphanCheck 未产出 JSON (code=${postRes.code})`;
      }
    }
  } finally {
    if (sidecarChild && sidecarChild.exitCode === null) {
      try { killProcessTree(sidecarChild.pid); } catch {}
    }
    try { fs.rmSync(sessionTmpDir, { recursive: true, force: true }); } catch {}
  }

  const rawResults = Array.isArray(reportJson?.results) ? reportJson.results : [];
  const byId = new Map();
  const byPath = new Map();
  for (const r of rawResults) {
    if (r?.id) byId.set(String(r.id), r);
    if (r?.scriptPath) byPath.set(path.resolve(String(r.scriptPath)).toLowerCase(), r);
  }

  const perEntryResults = entries.map((entry) => {
    const matched =
      byId.get(entry.unit.e2eId) ||
      byPath.get(path.resolve(entry.unit.scriptAbs).toLowerCase()) ||
      null;

    if (!matched) {
      return {
        entry,
        passed: false,
        durationMs: 0,
        passedCount: 0,
        stdout: `${res?.stdout || ''}${hygieneStdout}`,
        stderr:
          `${res?.stderr || ''}\n[ERROR] [CAT-TIA] 会话报告未包含 Spec "${entry.unit.id}" (runnerExit=${res?.code ?? 'unknown'})${hygieneStderr}`,
      };
    }

    const specPassed = Boolean(matched.passed) && !hygieneFailed;
    return {
      entry,
      passed: specPassed,
      durationMs: Number(matched.durationMs) || 0,
      passedCount: specPassed ? (Number(matched.passedCount) || 1) : 0,
      stdout: `${matched.stdout || ''}${hygieneStdout}`,
      stderr: `${matched.stderr || ''}${hygieneStderr}`,
    };
  });

  const allPassed =
    !hygieneFailed &&
    res?.code === 0 &&
    perEntryResults.every((r) => r.passed);

  return {
    passed: allPassed,
    sessionName,
    totalDurationMs: Number(reportJson?.totalDurationMs) || res?.durationMs || 0,
    hostRestarts: Number(reportJson?.hostRestarts) || 0,
    hygieneFailed,
    perEntryResults,
  };
}

function formatAge(ageMs) {
  const sec = Math.round(ageMs / 1000);
  if (sec < 60) return `${sec}s 前`;
  const min = Math.round(sec / 60);
  if (min < 60) return `${min}m 前`;
  const hr = Math.round(min / 60);
  if (hr < 24) return `${hr}h 前`;
  return `${Math.round(hr / 24)}d 前`;
}

function saveTiaGraphSnapshot(projectRoot, snapshot) {
  try {
    const dir = path.join(projectRoot, CACHE_DIR_NAME);
    fs.mkdirSync(dir, { recursive: true });
    const target = path.join(dir, TIA_GRAPH_SNAPSHOT_NAME);
    const tmp = `${target}.tmp.${process.pid}`;
    fs.writeFileSync(tmp, JSON.stringify(snapshot, null, 2), 'utf8');
    fs.renameSync(tmp, target);
  } catch {
    // 快照写入失败不影响主流程
  }
}

async function main() {
  const opts = parseCliArgs(process.argv.slice(2));
  const wallStart = Date.now();
  const store = new ReceiptCacheStore(opts.projectRoot);

  if (opts.mode === 'status') {
    const stats = store.inspectStats();
    const envFp = computeEnvironmentFingerprint({ arch: opts.arch, config: opts.config, projectRoot: opts.projectRoot });
    const units = discoverAllUnits(opts.projectRoot, { arch: opts.arch, config: opts.config, scopes: opts.scopes });
    const out = {
      cacheStats: stats,
      environment: envFp,
      discoveredUnits: units.map((u) => ({
        id: u.id,
        kind: u.kind,
        tier: u.tier,
        resourcePool: u.resourcePool,
        e2eSession: u.e2eSession || null,
        inputFileCount: u.inputFiles.length,
        tlogMode: u.tlogMode || null,
      })),
    };
    if (opts.json) {
      console.log(JSON.stringify(out, null, 2));
    } else {
      console.log(`[INFO] [CAT-TIA] 缓存目录: ${store.cacheRoot}`);
      console.log(`[INFO] [CAT-TIA] 有效凭证: ${stats.validReceipts}/${stats.totalReceipts} (覆盖 ${stats.unitCount} 个单元, ${(stats.totalBytes / 1024).toFixed(1)} KB)`);
      console.log(`[INFO] [CAT-TIA] 环境指纹: ${envFp.baseEnvKey} (Arch=${opts.arch}, Config=${opts.config}, OcrModels=${envFp.ocrModelsFingerprint})`);
      console.log(`[INFO] [CAT-TIA] 自发现测试单元 (${units.length} 个):`);
      for (const u of units) {
        const extra = u.tlogMode
          ? ` [${u.tlogMode}]`
          : (u.e2eSession ? ` [session=${u.e2eSession}]` : '');
        console.log(`  - ${u.id.padEnd(28)} kind=${u.kind.padEnd(11)} pool=${u.resourcePool.padEnd(17)} files=${u.inputFiles.length}${extra}`);
      }
    }
    return;
  }

  if (opts.mode === 'prune') {
    const res = store.prune({ all: opts.pruneAll });
    console.log(`[OK] [CAT-TIA] 缓存清理完成: 删除 ${res.removedFiles} 条，保留 ${res.keptFiles} 条 (all=${opts.pruneAll})`);
    return;
  }

  const hasher = new FileHasher(opts.projectRoot);
  const envFp = computeEnvironmentFingerprint({
    arch: opts.arch,
    config: opts.config,
    projectRoot: opts.projectRoot,
  });
  const gitHead = getGitHeadShort(opts.projectRoot);

  // 1. 零配置全仓自发现（Fail-Closed 覆盖检查基于全仓完整图，避免窄 scope 产生假阳性未映射告警）
  const wantAllScopes = !opts.scopes || opts.scopes.length === 0 || opts.scopes.includes('all');
  const allRepoUnits = discoverAllUnits(opts.projectRoot, {
    arch: opts.arch,
    config: opts.config,
    scopes: ['all'],
  });
  let units = wantAllScopes
    ? allRepoUnits
    : discoverAllUnits(opts.projectRoot, {
        arch: opts.arch,
        config: opts.config,
        scopes: opts.scopes,
      });

  // 默认过滤掉仅用于 nightly/manual 的 E2E
  if (!opts.includeNightlyE2e) {
    units = units.filter((u) => u.kind !== 'e2e' || u.e2eTier === 'release');
  }
  if (opts.excludeUnits.length > 0) {
    const excluded = new Set(opts.excludeUnits);
    units = units.filter((u) => !excluded.has(String(u.id || '').toLowerCase()));
  }

  // 2. 分析 Git 变更集与 TIA 影响面 + Fail-Closed 守卫（基于全仓完整映射评估未覆盖文件）
  const baseRef = opts.baseRef || (opts.mode === 'affected' ? 'origin/main' : '');
  const changedFiles = getGitChangedFiles(opts.projectRoot, { baseRef });
  const impact = analyzeImpactAndSafety(opts.projectRoot, allRepoUnits, changedFiles);

  if (impact.conservativeFallback && !opts.json) {
    console.log(`[WARN] [CAT-TIA] Fail-Closed 守卫触发：检测到 ${impact.unmappedCodeChanges.length} 个未映射受控源码变更，自动退化为全量保守校验:`);
    for (const f of impact.unmappedCodeChanges.slice(0, 10)) {
      console.log(`  - ${f}`);
    }
  }

  // 3. 按模式筛选候选执行集合
  let selectedUnits = units;

  if (opts.mode === 'smart') {
    // L0 极速编码微循环：默认不跑重型 E2E 与重型 OCR（除非显式 --scope e2e 或直接改动了 OCR 代码）
    const explicitE2e = opts.scopes.includes('e2e');
    selectedUnits = units.filter((u) => {
      if (u.kind === 'e2e' && !explicitE2e) return false;
      if (impact.meaningfulChanges.length === 0) return false;
      return impact.affectedUnitIds.has(u.id);
    });
  } else if (opts.mode === 'affected') {
    // L1 提交前门禁：执行所有受变更影响的单元（含对应 E2E）
    selectedUnits = units.filter((u) => impact.affectedUnitIds.has(u.id));
  } else {
    // release / full-nocache / plan：逻辑全覆盖全部单元（release 允许命中同指纹 Receipt）
    selectedUnits = units;
  }

  // 4. 为每个待评估单元计算内容寻址 Digest 并判定 CACHE HIT / MISS
  // 若 Fail-Closed 守卫检测到未映射受控源码变更，将其内容哈希并入 extraTokens，
  // 确保首次发现未映射源码时强制缓存失效（数学级 0 假绿灯），全量通过后可合法复用新凭证。
  const unmappedTokens = impact.unmappedCodeChanges.length > 0
    ? impact.unmappedCodeChanges
        .slice()
        .sort()
        .map((rel) => {
          const abs = path.join(opts.projectRoot, rel);
          return `unmapped:${rel}=${hasher.hashFile(abs, { versionSensitive: true })}`;
        })
    : [];

  const planEntries = [];
  for (const u of selectedUnits) {
    const unitEnvKey = u.usesOcrModels
      ? `${envFp.baseEnvKey}:ocr=${envFp.ocrModelsFingerprint}`
      : envFp.baseEnvKey;

    const extraTokens = [
      `unit=${u.id}`,
      `kind=${u.kind}`,
      `arch=${opts.arch}`,
      `config=${opts.config}`,
      `env=${unitEnvKey}`,
    ];
    if (u.kind === 'e2e') {
      extraTokens.push(`args=${u.argsTemplate}`);
      if (u.e2eSession && u.e2eSession !== 'isolated') {
        extraTokens.push(`session=${u.e2eSession}`);
        extraTokens.push(`profile=${u.e2eProfile || u.e2eSession}`);
      }
    }
    if (unmappedTokens.length > 0) {
      extraTokens.push(...unmappedTokens);
    }

    const { digest, fileCount } = hasher.computeFilesDigest(u.inputFiles, {
      versionSensitive: u.versionSensitive,
      extraTokens,
    });

    const receipt = !opts.noCache
      ? store.lookup(u.id, digest, unitEnvKey)
      : null;

    planEntries.push({
      unit: u,
      digest,
      fileCount,
      envKey: unitEnvKey,
      receipt,
      action: receipt ? 'cache-hit' : 'run',
    });
  }

  hasher.saveIndex();

  saveTiaGraphSnapshot(opts.projectRoot, {
    generatedAt: new Date().toISOString(),
    mode: opts.mode,
    arch: opts.arch,
    config: opts.config,
    changedFiles: impact.meaningfulChanges,
    unmappedCodeChanges: impact.unmappedCodeChanges,
    conservativeFallback: impact.conservativeFallback,
    units: planEntries.map((p) => ({
      id: p.unit.id,
      action: p.action,
      digest: p.digest.slice(0, 12),
      fileCount: p.fileCount,
      tlogMode: p.unit.tlogMode || null,
    })),
  });

  const hits = planEntries.filter((e) => e.action === 'cache-hit');
  const toRun = planEntries.filter((e) => e.action === 'run');

  if (opts.dryRun || opts.mode === 'plan') {
    const planSummary = {
      mode: opts.mode,
      arch: opts.arch,
      config: opts.config,
      meaningfulChanges: impact.meaningfulChanges,
      unmappedCodeChanges: impact.unmappedCodeChanges,
      conservativeFallback: impact.conservativeFallback,
      totalSelected: planEntries.length,
      cacheHits: hits.length,
      toRun: toRun.length,
      entries: planEntries.map((e) => ({
        id: e.unit.id,
        kind: e.unit.kind,
        action: e.action,
        resourcePool: e.unit.resourcePool,
        e2eSession: e.unit.e2eSession || null,
        digest: e.digest.slice(0, 12),
        fileCount: e.fileCount,
        tlogMode: e.unit.tlogMode || null,
        cachedPassedCount: e.receipt?.passedCount ?? null,
        cachedAgeMs: e.receipt?.ageMs ?? null,
      })),
    };
    if (opts.json) {
      console.log(JSON.stringify(planSummary, null, 2));
    } else {
      console.log(`[INFO] [CAT-TIA Plan] mode=${opts.mode} | scope=${opts.scopes.join(',')} | selected=${planEntries.length} | cacheHit=${hits.length} | toRun=${toRun.length}`);
      if (impact.meaningfulChanges.length > 0) {
        console.log(`[INFO] [CAT-TIA] 检测到 ${impact.meaningfulChanges.length} 个业务变更文件 (conservativeFallback=${impact.conservativeFallback})`);
      }
      for (const e of planEntries) {
        const sessionTag = e.unit.e2eSession ? `, session=${e.unit.e2eSession}` : '';
        if (e.action === 'cache-hit') {
          const cnt = e.receipt.passedCount !== null ? `passed=${e.receipt.passedCount}, ` : '';
          console.log(`  [CACHE HIT] ${e.unit.id.padEnd(28)} (${cnt}verified ${formatAge(e.receipt.ageMs)}${sessionTag}, digest=${e.digest.slice(0, 10)})`);
        } else {
          console.log(`  [RUN]       ${e.unit.id.padEnd(28)} (pool=${e.unit.resourcePool}${sessionTag}, files=${e.fileCount}, digest=${e.digest.slice(0, 10)})`);
        }
      }
    }
    return;
  }

  if (!opts.json) {
    console.log(`[INFO] [CAT-TIA] mode=${opts.mode} | scope=${opts.scopes.join(',')} | arch=${opts.arch} | total=${planEntries.length} | cacheHit=${hits.length} | toRun=${toRun.length}`);
    for (const e of hits) {
      const cnt = e.receipt.passedCount !== null ? `passed=${e.receipt.passedCount}, ` : '';
      const savedSec = ((e.receipt.durationMs || 0) / 1000).toFixed(2);
      console.log(`[CACHE HIT] ${e.unit.id.padEnd(28)} (${cnt}saved ~${savedSec}s, verified ${formatAge(e.receipt.ageMs)}, digest=${e.digest.slice(0, 10)})`);
    }
  }

  if (toRun.length === 0) {
    const elapsedSec = ((Date.now() - wallStart) / 1000).toFixed(2);
    const totalSavedMs = hits.reduce((acc, e) => acc + (e.receipt.durationMs || 0), 0);
    if (opts.json) {
      console.log(JSON.stringify({
        passed: true,
        mode: opts.mode,
        totalSelected: planEntries.length,
        cacheHits: hits.length,
        executed: 0,
        savedMs: totalSavedMs,
        wallMs: Date.now() - wallStart,
      }, null, 2));
    } else {
      console.log(`[OK] [CAT-TIA] 全部 ${planEntries.length} 个验证单元 0ms 缓存命中/无需重跑 (耗时 ${elapsedSec}s, 累计节省 ~${(totalSavedMs / 1000).toFixed(1)}s)`);
    }
    return;
  }

  // 5. 资源池隔离并发执行所有 Cache Miss 单元（同领域非 isolated E2E 自动归并共享会话）
  const scheduleItems = groupExecutionEntries(toRun);
  const scheduled = await scheduleWithResourcePools(
    scheduleItems,
    async (item) => {
      if (item.type === 'e2e-session') {
        const specIds = item.entries.map((e) => e.unit.e2eId).join(', ');
        if (!opts.json) {
          console.log(
            `[START]     ${(`session:${item.sessionName}`).padEnd(28)} (pool=${item.resourcePool}, specs=${item.entries.length}: ${specIds})`
          );
        }
        const batchRes = await executeE2eSessionBatch(item, {
          projectRoot: opts.projectRoot,
          exePath: opts.exePath,
        });

        for (const r of batchRes.perEntryResults) {
          const u = r.entry.unit;
          if (r.passed) {
            store.record({
              unitId: u.id,
              inputDigest: r.entry.digest,
              envKey: r.entry.envKey,
              durationMs: r.durationMs,
              passedCount: r.passedCount ?? null,
              fileCount: r.entry.fileCount,
              gitHead,
              meta: {
                kind: u.kind,
                e2eSession: item.sessionName,
              },
            });
          }
          if (!opts.json) {
            const sec = (r.durationMs / 1000).toFixed(2);
            const cntText = r.passedCount !== null && r.passedCount !== undefined ? ` | passed=${r.passedCount}` : '';
            if (r.passed) {
              console.log(
                `[PASS]      ${u.id.padEnd(28)} (${sec}s${cntText}, session=${item.sessionName}, digest=${r.entry.digest.slice(0, 10)})`
              );
              if (opts.verbose && r.stdout?.trim()) {
                process.stdout.write(r.stdout.trimEnd() + '\n');
              }
            } else {
              console.error(`[FAIL]      ${u.id.padEnd(28)} (${sec}s${cntText}, session=${item.sessionName})`);
              if (r.stdout?.trim()) process.stdout.write(r.stdout.trimEnd() + '\n');
              if (r.stderr?.trim()) process.stderr.write(r.stderr.trimEnd() + '\n');
            }
          }
        }

        if (!opts.json) {
          const totalSec = (batchRes.totalDurationMs / 1000).toFixed(2);
          const okCnt = batchRes.perEntryResults.filter((x) => x.passed).length;
          console.log(
            `[INFO]      ${(`session:${item.sessionName}`).padEnd(28)} (${okCnt}/${batchRes.perEntryResults.length} passed, total=${totalSec}s, restarts=${batchRes.hostRestarts})`
          );
        }
        return {
          type: 'e2e-session',
          passed: batchRes.passed,
          perEntryResults: batchRes.perEntryResults,
        };
      }

      const entry = item.entry;
      const u = entry.unit;
      if (!opts.json) {
        console.log(`[START]     ${u.id.padEnd(28)} (pool=${u.resourcePool})`);
      }
      let result;
      if (u.kind === 'cpp') {
        result = await executeCppUnit(u);
      } else if (u.kind === 'rust') {
        result = await executeRustUnit(u, { arch: opts.arch, projectRoot: opts.projectRoot });
      } else if (u.kind === 'static-gate') {
        result = await executeStaticGateUnit(u, { projectRoot: opts.projectRoot });
      } else if (u.kind === 'node-test') {
        result = await executeNodeTestUnit(u, { projectRoot: opts.projectRoot });
      } else if (u.kind === 'e2e') {
        result = await executeE2eUnit(u, { projectRoot: opts.projectRoot, exePath: opts.exePath });
      } else {
        result = { passed: false, durationMs: 0, stdout: '', stderr: `[ERROR] 未知测试单元类型: ${u.kind}` };
      }

      if (result.passed) {
        store.record({
          unitId: u.id,
          inputDigest: entry.digest,
          envKey: entry.envKey,
          durationMs: result.durationMs,
          passedCount: result.passedCount ?? null,
          fileCount: entry.fileCount,
          gitHead,
          meta: {
            kind: u.kind,
            tlogMode: u.tlogMode || null,
          },
        });
      }

      if (!opts.json) {
        const sec = (result.durationMs / 1000).toFixed(2);
        const cntText = result.passedCount !== null && result.passedCount !== undefined ? ` | passed=${result.passedCount}` : '';
        if (result.passed) {
          console.log(`[PASS]      ${u.id.padEnd(28)} (${sec}s${cntText}, digest=${entry.digest.slice(0, 10)})`);
          if (opts.verbose && result.stdout?.trim()) {
            process.stdout.write(result.stdout.trimEnd() + '\n');
          }
        } else {
          console.error(`[FAIL]      ${u.id.padEnd(28)} (${sec}s${cntText})`);
          if (result.stdout?.trim()) process.stdout.write(result.stdout.trimEnd() + '\n');
          if (result.stderr?.trim()) process.stderr.write(result.stderr.trimEnd() + '\n');
        }
      }

      return { entry, ...result };
    },
    { failFast: opts.failFast }
  );

  // 6. 汇总结果与防漏统计（将共享会话批次展平为单单元结果，保持计数 100% 精确对账）
  const flatResults = [];
  for (const r of scheduled) {
    if (r?.type === 'e2e-session' && Array.isArray(r.perEntryResults)) {
      flatResults.push(...r.perEntryResults);
    } else if (r?.item?.type === 'e2e-session' && Array.isArray(r.item.entries)) {
      for (const e of r.item.entries) {
        flatResults.push({ entry: e, passed: false, durationMs: 0, passedCount: 0 });
      }
    } else if (r?.item?.type === 'single' && r.item.entry) {
      flatResults.push({ entry: r.item.entry, passed: false, durationMs: 0, passedCount: 0 });
    } else {
      flatResults.push(r);
    }
  }
  const failed = flatResults.filter((r) => !r || !r.passed);
  const totalWallMs = Date.now() - wallStart;
  const totalSavedMs = hits.reduce((acc, e) => acc + (e.receipt.durationMs || 0), 0);

  let cppVerifiedTests = 0;
  for (const e of hits) {
    if (e.unit.kind === 'cpp' && typeof e.receipt.passedCount === 'number') {
      cppVerifiedTests += e.receipt.passedCount;
    }
  }
  for (const r of flatResults) {
    if (r?.entry?.unit?.kind === 'cpp' && r.passed && typeof r.passedCount === 'number') {
      cppVerifiedTests += r.passedCount;
    }
  }

  const summary = {
    passed: failed.length === 0,
    mode: opts.mode,
    scopes: opts.scopes,
    arch: opts.arch,
    config: opts.config,
    totalSelected: planEntries.length,
    cacheHits: hits.length,
    executed: toRun.length,
    failedCount: failed.length,
    failedUnits: failed.map((f) => f?.entry?.unit?.id || 'unknown'),
    cppVerifiedTests,
    savedMs: totalSavedMs,
    wallMs: totalWallMs,
  };

  if (opts.json) {
    console.log(JSON.stringify(summary, null, 2));
  } else if (failed.length === 0) {
    const cppInfo = cppVerifiedTests > 0 ? ` | C++总校验用例=${cppVerifiedTests}` : '';
    console.log(
      `[OK] [CAT-TIA] 验证全部通过 (${planEntries.length} 单元: ${hits.length} 缓存命中 + ${toRun.length} 实时执行${cppInfo} | 墙钟 ${(totalWallMs / 1000).toFixed(2)}s, 节省 ~${(totalSavedMs / 1000).toFixed(1)}s)`
    );
  } else {
    console.error(`[ERROR] [CAT-TIA] 共 ${failed.length}/${toRun.length} 个验证单元失败: ${summary.failedUnits.join(', ')}`);
  }

  process.exit(failed.length === 0 ? 0 : 1);
}

export { killProcessTree, spawnCapture, groupExecutionEntries };

const isDirectEntry = Boolean(process.argv[1]) &&
  path.resolve(process.argv[1]) === path.resolve(__filename);

if (isDirectEntry) {
  main().catch((err) => {
    console.error(`[ERROR] [CAT-TIA] 引擎异常中止: ${err?.stack || err}`);
    process.exit(1);
  });
}
