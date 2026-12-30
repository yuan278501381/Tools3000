/**
 * engine.test.mjs — Tools3000 CAT-TIA 引擎与工作区单飞互斥锁自动化防回退测试套件
 *
 * 使用 Node.js 原生 node:test 零外部依赖运行: node --test tests/cat-tia/engine.test.mjs
 *
 * 覆盖核心架构不变量与鲁棒性护栏:
 *   1. 版本无关指纹稳定器 (Version-Invariant Normalization) 防版本号雪崩；
 *   2. 真实业务代码/三方依赖变更 100% 触发 Digest 失效；
 *   3. Receipt 凭证原子落盘、损坏 JSON 自愈、TTL 过期淘汰与 LRU 数量上限；
 *   4. MSBuild UTF-16LE CL.read.1.tlog 精确编译器依赖图解析；
 *   5. 面向未来增删功能的零配置自发现 (动态增删 Rust Crate / E2E 脚本 / 静态门禁)；
 *   6. Fail-Closed 守卫：未映射受控源码变更强制保守全失效 (0 假绿灯)；
 *   7. 资源池调度器：desktop-exclusive 严格互斥串行 + cpu-parallel 真并行；
 *   8. WorkspaceLock.ps1 跨进程内核互斥锁 Fail-Fast 与父子令牌合法重入。
 */

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import {
  FileHasher,
  normalizeContentForFingerprint,
} from '../../scripts/cat-tia/fingerprint.mjs';
import { ReceiptCacheStore } from '../../scripts/cat-tia/cache-store.mjs';
import {
  analyzeImpactAndSafety,
  discoverAllUnits,
  discoverE2eUnits,
  discoverRustUnits,
  discoverStaticGateUnits,
  parseTargetTlogInputs,
} from '../../scripts/cat-tia/discovery.mjs';
import {
  runCompatInvariantsAudit,
  scanGpuiShrinkNowrapFile,
  scanLocaleFloatToStringFile,
  scanRawSyncFileProbeFile,
} from '../../scripts/gates/check-compat-invariants.mjs';
import { scheduleWithResourcePools } from '../../scripts/cat-tia/scheduler.mjs';
import { killProcessTree, spawnCapture, groupExecutionEntries } from '../../scripts/cat-tia/engine.mjs';
import { MAX_RECEIPTS_PER_UNIT, RESOURCE_POOL } from '../../scripts/cat-tia/constants.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..', '..');

function makeTempDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), `t3k_cattia_test_${prefix}_`));
}

function writeFile(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, 'utf8');
}

test('1. 版本无关指纹剥离自身版本号，但真实业务或三方依赖变更必须立即失效', () => {
  const tmp = makeTempDir('fp');
  try {
    const cargoPath = path.join(tmp, 'src', 'viewer', 'Cargo.toml');
    const versionPath = path.join(tmp, 'VERSION');
    const srcPath = path.join(tmp, 'src', 'viewer', 'src', 'main.rs');

    writeFile(versionPath, '1.6.18');
    writeFile(cargoPath, '[package]\nname = "tools3000_picasa_viewer"\nversion = "1.6.18"\n\n[dependencies]\nserde = "1.0"\n');
    writeFile(srcPath, 'fn main() { println!("hello"); }\n');

    const hasher1 = new FileHasher(tmp);
    const d1 = hasher1.computeFilesDigest([versionPath, cargoPath, srcPath]).digest;

    // 仅升级版本号 (1.6.18 -> 1.6.19)，业务与依赖 0 改动 -> Digest 必须 100% 一致
    writeFile(versionPath, '1.6.19');
    writeFile(cargoPath, '[package]\nname = "tools3000_picasa_viewer"\nversion = "1.6.19"\n\n[dependencies]\nserde = "1.0"\n');

    const hasher2 = new FileHasher(tmp);
    const d2 = hasher2.computeFilesDigest([versionPath, cargoPath, srcPath]).digest;
    assert.equal(d2, d1, '纯版本号递增不得引发业务测试指纹失效');

    // versionSensitive=true 时版本号变化必须立刻失效
    const dVs1 = hasher1.computeFilesDigest([versionPath, cargoPath], { versionSensitive: true }).digest;
    writeFile(versionPath, '1.6.20');
    const dVs2 = new FileHasher(tmp).computeFilesDigest([versionPath, cargoPath], { versionSensitive: true }).digest;
    assert.notEqual(dVs2, dVs1, 'versionSensitive 单元必须在 VERSION 变更时立即失效');

    // 第三方依赖版本号变更必须立即失效（绝不能把三方依赖版本误剥离）
    writeFile(cargoPath, '[package]\nname = "tools3000_picasa_viewer"\nversion = "1.6.19"\n\n[dependencies]\nserde = "1.1"\n');
    const d3 = new FileHasher(tmp).computeFilesDigest([versionPath, cargoPath, srcPath]).digest;
    assert.notEqual(d3, d1, '第三方依赖变更必须触发测试指纹失效');

    // 验证根 Workspace Cargo.toml [workspace.package] 版本无关规范化
    const wsA = normalizeContentForFingerprint(
      'Cargo.toml',
      Buffer.from('[workspace]\nmembers = ["src/cli"]\n\n[workspace.package]\nversion = "1.7.11"\nedition = "2021"\n\n[workspace.dependencies]\nserde = "1.0"\n')
    ).toString('utf8');
    const wsB = normalizeContentForFingerprint(
      'Cargo.toml',
      Buffer.from('[workspace]\nmembers = ["src/cli"]\n\n[workspace.package]\nversion = "1.7.12"\nedition = "2021"\n\n[workspace.dependencies]\nserde = "1.0"\n')
    ).toString('utf8');
    const wsC = normalizeContentForFingerprint(
      'Cargo.toml',
      Buffer.from('[workspace]\nmembers = ["src/cli"]\n\n[workspace.package]\nversion = "1.7.12"\nedition = "2021"\n\n[workspace.dependencies]\nserde = "1.1"\n')
    ).toString('utf8');
    assert.equal(wsA, wsB, '根 Cargo.toml [workspace.package] 纯版本号变更不得导致缓存失效');
    assert.notEqual(wsB, wsC, '根 Cargo.toml 第三方依赖变更必须立即导致缓存失效');

    // 验证 Cargo.lock 自有包版本规范化
    const lockA = normalizeContentForFingerprint(
      'Cargo.lock',
      Buffer.from('[[package]]\nname = "tools3000_picasa_viewer"\nversion = "1.6.18"\n[[package]]\nname = "serde"\nversion = "1.0.1"\n')
    ).toString('utf8');
    const lockB = normalizeContentForFingerprint(
      'Cargo.lock',
      Buffer.from('[[package]]\nname = "tools3000_picasa_viewer"\nversion = "1.6.19"\n[[package]]\nname = "serde"\nversion = "1.0.1"\n')
    ).toString('utf8');
    assert.equal(lockA, lockB);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('2. Receipt 仓库原子读写、损坏 JSON 自愈、TTL 过期失效与 LRU 上限裁剪', () => {
  const tmp = makeTempDir('cache');
  try {
    const store = new ReceiptCacheStore(tmp, { ttlMs: 60_000 });
    store.record({
      unitId: 'cpp:search',
      inputDigest: 'digest_abc',
      envKey: 'env_1',
      durationMs: 1234,
      passedCount: 118,
    });

    const hit = store.lookup('cpp:search', 'digest_abc', 'env_1');
    assert.ok(hit && hit.passed === true && hit.passedCount === 118);

    // 环境指纹变化必须 Miss
    assert.equal(store.lookup('cpp:search', 'digest_abc', 'env_2'), null);

    // 模拟断电损坏 JSON -> lookup 返回 null 并自愈清除损坏文件
    const receiptPath = path.join(tmp, '.tools3000-test-cache', 'receipts', 'cpp_search', 'digest_abc.json');
    fs.writeFileSync(receiptPath, '{ broken json', 'utf8');
    assert.equal(store.lookup('cpp:search', 'digest_abc', 'env_1'), null);
    assert.equal(fs.existsSync(receiptPath), false, '损坏的凭证文件应被自动自愈删除');

    // 验证 TTL 过期淘汰
    const expiredStore = new ReceiptCacheStore(tmp, { ttlMs: 10 });
    expiredStore.record({ unitId: 'cpp:dialog', inputDigest: 'd_exp', envKey: 'env_1', durationMs: 50, passedCount: 31 });
    const expFile = path.join(tmp, '.tools3000-test-cache', 'receipts', 'cpp_dialog', 'd_exp.json');
    const obj = JSON.parse(fs.readFileSync(expFile, 'utf8'));
    obj.timestampMs = Date.now() - 10_000;
    fs.writeFileSync(expFile, JSON.stringify(obj), 'utf8');
    assert.equal(expiredStore.lookup('cpp:dialog', 'd_exp', 'env_1'), null);

    // 验证单单元 LRU 上限裁剪
    for (let i = 0; i < MAX_RECEIPTS_PER_UNIT + 5; i++) {
      store.record({ unitId: 'rust:cli', inputDigest: `d_${i}`, envKey: 'env_1', durationMs: 10, passedCount: 13 });
    }
    const remaining = fs.readdirSync(path.join(tmp, '.tools3000-test-cache', 'receipts', 'rust_cli')).filter((f) => f.endsWith('.json'));
    assert.ok(remaining.length <= MAX_RECEIPTS_PER_UNIT, `LRU 裁剪后应不超过 ${MAX_RECEIPTS_PER_UNIT} 条，实际 ${remaining.length}`);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('3. MSBuild UTF-16LE CL.read.1.tlog 解析器精准提取仓库内文件并过滤 SDK/build', () => {
  const tmp = makeTempDir('tlog');
  try {
    const f1 = path.join(tmp, 'src', 'search', 'Foo.cpp');
    const f2 = path.join(tmp, 'src', 'core', 'WinUtils.h');
    writeFile(f1, '// cpp');
    writeFile(f2, '// h');

    const tlogDir = path.join(tmp, 'build', 'Tools3000Tests_Search.dir', 'Release', 'Tools3000Tests_Search.tlog');
    fs.mkdirSync(tlogDir, { recursive: true });
    const tlogText = [
      `^${f1.toUpperCase()}`,
      f2.toUpperCase(),
      'C:\\PROGRAM FILES (X86)\\WINDOWS KITS\\10\\INCLUDE\\WINDOWS.H',
      path.join(tmp, 'build', 'generated', 'Tools3000Version.h').toUpperCase(),
      path.join(tmp, 'vcpkg_installed', 'x64-windows', 'include', 'gtest', 'gtest.h').toUpperCase(),
    ].join('\r\n');
    const utf16Buf = Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(tlogText, 'utf16le')]);
    fs.writeFileSync(path.join(tlogDir, 'CL.read.1.tlog'), utf16Buf);

    const caseMap = new Map([
      [f1.toLowerCase(), f1],
      [f2.toLowerCase(), f2],
    ]);

    const res = parseTargetTlogInputs(tmp, path.join(tmp, 'build'), 'Release', 'Tools3000Tests_Search', caseMap);
    assert.equal(res.hasTlog, true);
    assert.deepEqual(res.files.sort(), [f2, f1].sort());
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('4. 面向未来增删功能的零配置自发现 (Rust Crate + E2E 脚本 + 自定义静态门禁)', () => {
  const tmp = makeTempDir('autodisc');
  try {
    // 初始空仓 -> 新增 1 个 Rust crate、1 个 E2E、1 个静态检查脚本
    writeFile(path.join(tmp, 'src', 'magic_tool', 'Cargo.toml'), '[package]\nname = "tools3000_magic"\nversion = "0.1.0"\n');
    writeFile(path.join(tmp, 'src', 'magic_tool', 'src', 'main.rs'), 'fn main() {}\n');
    writeFile(path.join(tmp, 'scripts', 'gates', 'check-future-rule.mjs'), 'console.log("ok");');
    writeFile(
      path.join(tmp, 'scripts', 'test_magic_e2e.ps1'),
      '# @t3k-e2e-id: magic-feature\n# @t3k-e2e-tier: release\n# @t3k-e2e-paths: src/magic_tool\nWrite-Host "ok"\n'
    );

    const rustUnits = discoverRustUnits(tmp);
    assert.equal(rustUnits.length, 1);
    assert.equal(rustUnits[0].id, 'rust:tools3000_magic');
    assert.equal(rustUnits[0].hasBinMain, true);

    const gateUnits = discoverStaticGateUnits(tmp);
    assert.ok(gateUnits.some((u) => u.id === 'gate:future-rule'), '新增静态门禁脚本必须自动发现');

    const e2eUnits = discoverE2eUnits(tmp, {}, new Map());
    assert.equal(e2eUnits.length, 1);
    assert.equal(e2eUnits[0].id, 'e2e:magic-feature');

    // 验证真实仓库核心静态门禁完全脱离 ui/package.json 独立发现（含 compat-invariants）
    const realGates = discoverStaticGateUnits(REPO_ROOT).map((u) => u.id);
    for (const expectedId of [
      'gate:i18n',
      'gate:native-i18n',
      'gate:logger',
      'gate:trim-workingset',
      'gate:path-encoding',
      'gate:module-insights-sync',
      'gate:compat-invariants',
    ]) {
      assert.ok(realGates.includes(expectedId), `仓库静态门禁缺失: ${expectedId}`);
    }

    // 模拟未来删除该功能 -> 零配置残留、零异常
    fs.rmSync(path.join(tmp, 'src', 'magic_tool'), { recursive: true, force: true });
    fs.unlinkSync(path.join(tmp, 'scripts', 'test_magic_e2e.ps1'));
    fs.unlinkSync(path.join(tmp, 'scripts', 'gates', 'check-future-rule.mjs'));

    assert.equal(discoverRustUnits(tmp).length, 0);
    assert.equal(discoverE2eUnits(tmp, {}, new Map()).length, 0);
    assert.equal(discoverStaticGateUnits(tmp).some((u) => u.id === 'gate:future-rule'), false);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('5. Fail-Closed 守卫：未映射受控源码变更必须强制保守全量失效 (0 假绿灯)', () => {
  const tmp = makeTempDir('failclosed');
  try {
    const knownSrc = path.join(tmp, 'src', 'dialog', 'A.cpp');
    const unmappedSrc = path.join(tmp, 'src', 'brand_new_plugin', 'Engine.cpp');
    writeFile(knownSrc, '// dialog');
    writeFile(unmappedSrc, '// brand new');

    const units = [
      { id: 'cpp:dialog', inputFiles: [knownSrc] },
      { id: 'cpp:search', inputFiles: [path.join(tmp, 'src', 'search', 'S.cpp')] },
    ];

    // 改动已知文件 -> 仅命中 cpp:dialog，绝不误触发全量保守回退
    const precise = analyzeImpactAndSafety(tmp, units, ['src/dialog/A.cpp']);
    assert.equal(precise.conservativeFallback, false);
    assert.deepEqual([...precise.affectedUnitIds], ['cpp:dialog']);

    // 改动纯文档/VERSION -> 0 受影响、0 保守回退
    const docOnly = analyzeImpactAndSafety(tmp, units, ['VERSION', 'docs/RELEASE_NOTES_v1.6.19.md']);
    assert.equal(docOnly.conservativeFallback, false);
    assert.equal(docOnly.affectedUnitIds.size, 0);

    // 新增未映射源码目录 -> 触发 Fail-Closed，强制全部单元失效重跑
    const fallback = analyzeImpactAndSafety(tmp, units, ['src/brand_new_plugin/Engine.cpp']);
    assert.equal(fallback.conservativeFallback, true);
    assert.deepEqual(fallback.unmappedCodeChanges, ['src/brand_new_plugin/Engine.cpp']);
    assert.equal(fallback.affectedUnitIds.size, 2);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('6. 资源池调度器：desktop-exclusive 严格串行且两阶段防 CPU 饥饿隔离', async () => {
  let activeDesktop = 0;
  let maxActiveDesktop = 0;
  const order = [];

  const items = [
    { id: 'd1', resourcePool: RESOURCE_POOL.DESKTOP_EXCLUSIVE },
    { id: 'd2', resourcePool: RESOURCE_POOL.DESKTOP_EXCLUSIVE },
    { id: 'c1', resourcePool: RESOURCE_POOL.CPU_PARALLEL },
    { id: 'c2', resourcePool: RESOURCE_POOL.CPU_PARALLEL },
  ];

  // 默认 isolateDesktopPhase=true：纯 CPU 池先并发完跑，随后 desktop-exclusive 在零争抢环境下串行执行
  const results = await scheduleWithResourcePools(items, async (item) => {
    if (item.resourcePool === RESOURCE_POOL.DESKTOP_EXCLUSIVE) {
      activeDesktop++;
      maxActiveDesktop = Math.max(maxActiveDesktop, activeDesktop);
      order.push(`start:${item.id}`);
      await new Promise((r) => setTimeout(r, 40));
      order.push(`end:${item.id}`);
      activeDesktop--;
    } else {
      order.push(`cpu:${item.id}`);
      await new Promise((r) => setTimeout(r, 20));
    }
    return { id: item.id, passed: true, durationMs: 20 };
  });

  assert.equal(results.every((r) => r.passed), true);
  assert.equal(maxActiveDesktop, 1, 'desktop-exclusive 池内任何时刻并发度不得超过 1');
  const lastCpuIdx = Math.max(order.indexOf('cpu:c1'), order.indexOf('cpu:c2'));
  const firstDesktopIdx = Math.min(order.indexOf('start:d1'), order.indexOf('start:d2'));
  assert.ok(lastCpuIdx < firstDesktopIdx, '默认两阶段隔离应先完成 cpu-parallel 再进入纯净 desktop-exclusive');
});

test('7. WorkspaceLock.ps1 跨进程内核互斥锁 Fail-Fast 与父子令牌合法重入', async () => {
  const tmp = makeTempDir('lock');
  const lockScript = path.join(REPO_ROOT, 'scripts', 'WorkspaceLock.ps1');
  const readyMarker = path.join(tmp, 'locked.ready');
  const stopMarker = path.join(tmp, 'unlock.flag');

  // 1. 启动进程 A 持锁，原子落盘 locked.ready 传递令牌，直到收到 unlock.flag 才释放（零时间/半写入竞态）
  const readyTmp = `${readyMarker}.tmp`;
  const cleanEnv = { ...process.env };
  delete cleanEnv.TOOLS3000_PIPELINE_LOCK_TOKEN;

  const holderCode = `
    . "${lockScript}"
    $h = Enter-WorkspacePipelineLock -ProjectRoot "${tmp}" -OwnerName "holder-A"
    try {
      [System.IO.File]::WriteAllText("${readyTmp}", $h.Token, [System.Text.Encoding]::UTF8)
      [System.IO.File]::Move("${readyTmp}", "${readyMarker}")
      $deadline = [DateTime]::UtcNow.AddSeconds(15)
      while (-not (Test-Path -LiteralPath "${stopMarker}") -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 50
      }
    } finally {
      Exit-WorkspacePipelineLock $h
    }
  `;
  const holder = spawn('pwsh.exe', ['-NoProfile', '-Command', holderCode], {
    stdio: ['ignore', 'pipe', 'pipe'],
    env: cleanEnv,
    windowsHide: true,
  });

  try {
    // 等待进程 A 拿到锁并完成原子落盘
    const deadline = Date.now() + 8000;
    let holderToken = '';
    while (Date.now() < deadline) {
      if (fs.existsSync(readyMarker)) {
        holderToken = fs.readFileSync(readyMarker, 'utf8').replace(/^\uFEFF/, '').trim();
        if (holderToken.length >= 16) break;
      }
      await new Promise((r) => setTimeout(r, 60));
    }
    assert.ok(holderToken.length >= 16, '持有者进程 A 应成功获取工作区锁并原子写出有效令牌');

    // 2. 外部并发进程 B（无令牌）必须 Fail-Fast 拒绝且耗时 < 1.5s
    const contenderCode = `
      . "${lockScript}"
      $h = Enter-WorkspacePipelineLock -ProjectRoot "${tmp}" -OwnerName "contender-B" -WaitTimeoutMs 100
      Exit-WorkspacePipelineLock $h
    `;
    let blocked = false;
    let errMsg = '';
    try {
      execFileSync('pwsh.exe', ['-NoProfile', '-Command', contenderCode], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        env: cleanEnv,
        windowsHide: true,
      });
    } catch (e) {
      blocked = true;
      errMsg = `${e.stdout || ''}\n${e.stderr || ''}`;
    }
    assert.equal(blocked, true, '外部并发进程必须被工作区互斥锁立即阻断');
    assert.match(errMsg, /Fail-Fast|holder-A/, '错误信息应包含持有者诊断信息');

    // 3. 合法子进程 C（携带父进程令牌）必须允许安全重入
    const childCode = `
      . "${lockScript}"
      $h = Enter-WorkspacePipelineLock -ProjectRoot "${tmp}" -OwnerName "child-C"
      if (-not $h.IsReentrant) { throw "expected reentrant lock" }
      Exit-WorkspacePipelineLock $h
      Write-Host "REENTRANT_OK"
    `;
    const childOut = execFileSync('pwsh.exe', ['-NoProfile', '-Command', childCode], {
      encoding: 'utf8',
      env: { ...cleanEnv, TOOLS3000_PIPELINE_LOCK_TOKEN: holderToken },
      windowsHide: true,
    });
    assert.match(childOut, /REENTRANT_OK/);

    // 发出释放信号并等待进程 A 干净释放
    writeFile(stopMarker, 'release');
    await new Promise((resolve) => holder.on('close', resolve));
    assert.equal(fs.existsSync(path.join(tmp, '.tools3000-pipeline.lock.json')), false, '释放锁后应清理锁元文件');
  } finally {
    if (!holder.killed) {
      try { holder.kill(); } catch {}
    }
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('8. 云发版防呆硬门禁：彻底移除本地 -Promote 晋升逻辑且拦截本机直发 Stable 正式版', () => {
  const releaseScript = path.join(REPO_ROOT, 'scripts', 'release.ps1');
  const legacyPromoScript = path.join(REPO_ROOT, 'scripts', 'ReleasePromotion.ps1');
  const helpersScript = path.join(REPO_ROOT, 'scripts', 'ReleaseHelpers.ps1');

  assert.equal(fs.existsSync(legacyPromoScript), false, 'ReleasePromotion.ps1 必须已物理移除');
  assert.equal(fs.existsSync(helpersScript), true, 'ReleaseHelpers.ps1 纯辅助引擎必须存在');

  const releaseSrc = fs.readFileSync(releaseScript, 'utf8');
  assert.doesNotMatch(releaseSrc, /\[switch\]\$Promote\b/, 'release.ps1 严禁保留 -Promote 参数');
  assert.doesNotMatch(releaseSrc, /release_stage_manifest\.json/, 'release.ps1 严禁生成或读取本地晋升凭证');
  assert.match(releaseSrc, /\[switch\]\$CloudRelease\b/, 'release.ps1 必须提供 -CloudRelease 云发版入口');
  assert.match(releaseSrc, /gh workflow run release\.yml/, '-CloudRelease 必须触发 GitHub Actions release.yml');

  // 实测直接调用 scripts/release.ps1（未传 -StageOnly / -LocalOnly / -PreRelease / -CloudRelease）必须在入口立即拦截
  let failedAsExpected = false;
  let errOut = '';
  try {
    execFileSync('pwsh.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', releaseScript], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });
  } catch (err) {
    failedAsExpected = true;
    errOut = `${err.stdout || ''}\n${err.stderr || ''}`;
  }
  assert.equal(failedAsExpected, true, '本机直发 Stable 正式版必须被硬门禁阻断');
  assert.match(errOut, /CloudRelease|release\.yml|SHA256SUMS\.txt\.sig/, '拦截信息应明确指引走云发版流水线');

  // 实测本地 -PreRelease 在未配置 RELEASE_ED25519_PRIVATE_KEY 时必须在入口即被 Fail-Closed 门禁阻断（防发 3 件套残缺测试版）
  let preFailedAsExpected = false;
  let preErrOut = '';
  try {
    execFileSync('pwsh.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', releaseScript, '-PreRelease'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
      env: { ...process.env, RELEASE_ED25519_PRIVATE_KEY: '' },
    });
  } catch (err) {
    preFailedAsExpected = true;
    preErrOut = `${err.stdout || ''}\n${err.stderr || ''}`;
  }
  assert.equal(preFailedAsExpected, true, '缺少 RELEASE_ED25519_PRIVATE_KEY 时本地 -PreRelease 必须被入口门禁阻断');
  assert.match(preErrOut, /RELEASE_ED25519_PRIVATE_KEY|SHA256SUMS\.txt\.sig/, 'Pre-release 拦截信息应明确指出缺失 Ed25519 私钥');
});

test('9. ReleaseHelpers 版本零跳号复用、Release Notes 幂等校验表、Git CA 自适应与脚本语法校验', () => {
  const tmp = makeTempDir('release_helpers');
  const helpersScript = path.join(REPO_ROOT, 'scripts', 'ReleaseHelpers.ps1');
  const releaseScript = path.join(REPO_ROOT, 'scripts', 'release.ps1');
  const dummyCa = path.join(tmp, 'corp_ca.pem');
  const notesFile = path.join(tmp, 'RELEASE_NOTES_v1.6.22.md');
  try {
    writeFile(dummyCa, '-----BEGIN CERTIFICATE-----\nDUMMY\n-----END CERTIFICATE-----\n');
    writeFile(notesFile, '# Tools3000 v1.6.22\n\n## 本次更新\n- 示例特性\n');

    const psCode = `
      $ErrorActionPreference = 'Stop'
      . "${helpersScript}"

      # 1. 常规升档（VERSION == 最新 Tag -> Patch +1）
      $r1 = Resolve-StageTargetVersion -CurrentVersion '1.6.21' -Bump 'Patch' -LatestGitTag 'v1.6.21' -ExplicitBumpProvided $false -CurrentTagAlreadyExists $true
      if ($r1.TargetVersion -ne '1.6.22' -or $r1.ReusedPreBumped) { throw "r1 failed: $($r1 | ConvertTo-Json -Compress)" }

      # 2. 返工重测 Re-Stage（VERSION 已领先最新 Tag 且未建 Tag -> 原地复用 1.6.22 零跳号）
      $r2 = Resolve-StageTargetVersion -CurrentVersion '1.6.22' -Bump 'Patch' -LatestGitTag 'v1.6.21' -ExplicitBumpProvided $false -CurrentTagAlreadyExists $false
      if ($r2.TargetVersion -ne '1.6.22' -or -not $r2.ReusedPreBumped) { throw "r2 failed: $($r2 | ConvertTo-Json -Compress)" }

      # 3. 显式 -Bump Minor 时即便领先也遵循显式参数
      $r3 = Resolve-StageTargetVersion -CurrentVersion '1.6.22' -Bump 'Minor' -LatestGitTag 'v1.6.21' -ExplicitBumpProvided $true -CurrentTagAlreadyExists $false
      if ($r3.TargetVersion -ne '1.7.0') { throw "r3 failed: $($r3 | ConvertTo-Json -Compress)" }

      # 4. Release Notes SHA-256 表格重复写入必须 100% 幂等（仅保留 1 份最新表格）
      $rows1 = @('| \`Tools3000-v1.6.22-Setup.exe\` | \`aaaa\` | [VirusTotal 查验](https://www.virustotal.com/gui/file/aaaa) |')
      $rows2 = @('| \`Tools3000-v1.6.22-Setup.exe\` | \`bbbb\` | [VirusTotal 查验](https://www.virustotal.com/gui/file/bbbb) |')
      $null = Set-ReleaseNotesIntegritySection -NotesFile "${notesFile}" -TargetTag 'v1.6.22' -HashTableRows $rows1
      $null = Set-ReleaseNotesIntegritySection -NotesFile "${notesFile}" -TargetTag 'v1.6.22' -HashTableRows $rows2
      $notesText = [System.IO.File]::ReadAllText("${notesFile}", [System.Text.Encoding]::UTF8)
      $hdrMatches = [regex]::Matches($notesText, '### 文件完整性校验与安全查验')
      if ($hdrMatches.Count -ne 1) { throw "Expected exactly 1 integrity section, got $($hdrMatches.Count)" }
      if ($notesText -match 'aaaa' -or $notesText -notmatch 'bbbb') { throw "Expected latest hash bbbb replacing aaaa" }

      # 5. Git CA 自适应：存在有效 CA 文件返回 openssl 参数，不存在返回空数组
      $gWithCa = @(Get-GitNetworkExtraArgs -CaInfoPath "${dummyCa}")
      if ($gWithCa.Count -ne 2 -or $gWithCa[1] -ne 'http.sslBackend=openssl') { throw "Expected openssl backend" }
      $gNoCa = @(Get-GitNetworkExtraArgs -CaInfoPath '')
      if ($gNoCa.Count -ne 0) { throw "Expected empty args without CA" }

      # 6. PowerShell AST 零语法错误校验 (release.ps1 + ReleaseHelpers.ps1)
      foreach ($sp in @("${helpersScript}", "${releaseScript}")) {
        $tokens = $null; $errs = $null
        $null = [System.Management.Automation.Language.Parser]::ParseFile($sp, [ref]$tokens, [ref]$errs)
        if ($errs -and $errs.Count -gt 0) {
          throw "PowerShell syntax error in $sp : $($errs[0].Message) (line $($errs[0].Extent.StartLineNumber))"
        }
      }

      Write-Host "RELEASE_HELPERS_ALL_OK"
    `;
    const out = execFileSync('pwsh.exe', ['-NoProfile', '-Command', psCode], {
      encoding: 'utf8',
      windowsHide: true,
    });
    assert.match(out, /RELEASE_HELPERS_ALL_OK/);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('spawnCapture 超时保护：子进程阻塞超过 timeoutMs 时应立即结算并返回 124 且输出尾部诊断行', async () => {
  const start = Date.now();
  const res = await spawnCapture(
    process.execPath,
    ['-e', 'console.log("[ RUN      ] MockSuite.SlowCase"); setInterval(() => {}, 1000);'],
    { timeoutMs: 400, exitGraceMs: 200 }
  );
  const elapsed = Date.now() - start;

  assert.equal(res.code, 124);
  assert.equal(res.timedOut, true);
  assert.ok(elapsed < 4000, `超时后应迅速收敛，实际耗时 ${elapsed}ms`);
  assert.match(res.stderr, /子进程执行超时/);
  assert.match(res.stderr, /MockSuite\.SlowCase/);
});

test('spawnCapture 管道继承防死锁：父进程退出但孤儿孙进程仍占用 stdout 句柄时应在宽限期后收敛', async () => {
  const grandchildScript = 'setTimeout(() => {}, 30000);';
  const parentScript = `
    const { spawn } = require('node:child_process');
    const child = spawn(process.execPath, ['-e', ${JSON.stringify(grandchildScript)}], {
      detached: true,
      stdio: ['ignore', 1, 2],
      windowsHide: true,
    });
    console.log('GRANDCHILD_PID=' + child.pid);
    child.unref();
    process.exit(0);
  `;

  let grandchildPid = 0;
  try {
    const start = Date.now();
    const res = await spawnCapture(process.execPath, ['-e', parentScript], {
      timeoutMs: 10_000,
      exitGraceMs: 350,
    });
    const elapsed = Date.now() - start;

    const pidMatch = res.stdout.match(/GRANDCHILD_PID=(\d+)/);
    assert.ok(pidMatch, `应捕获孙进程 PID，实际 stdout=${res.stdout}`);
    grandchildPid = Number(pidMatch[1]);

    assert.equal(res.code, 0);
    assert.equal(res.timedOut, false);
    assert.equal(res.pipeDetached, true);
    assert.ok(elapsed < 4000, `父进程已退出但被孙进程占位管道，应在宽限期后迅速结束，实际耗时 ${elapsed}ms`);
  } finally {
    if (grandchildPid > 0) {
      killProcessTree(grandchildPid);
    }
  }
});

test('spawnCapture 实时心跳追踪：长耗时用例执行中应周期上报最新 [ RUN ] 名称', async () => {
  const heartbeats = [];
  const res = await spawnCapture(
    process.execPath,
    ['-e', 'console.log("[ RUN      ] LiveSuite.LongOp"); setTimeout(() => { console.log("[       OK ] LiveSuite.LongOp (350 ms)"); }, 350);'],
    {
      timeoutMs: 5000,
      heartbeatMs: 120,
      onHeartbeat: (elapsedMs, activeTest) => {
        heartbeats.push({ elapsedMs, activeTest });
      },
    }
  );
  assert.equal(res.code, 0);
  assert.ok(heartbeats.length >= 1, '应至少触发 1 次进度心跳');
  assert.ok(
    heartbeats.some((h) => h.activeTest === 'LiveSuite.LongOp'),
    `心跳应准确追踪到 LiveSuite.LongOp，实际=${JSON.stringify(heartbeats)}`
  );
});

test('Invoke-ParallelNativeTests Job Object 隔离执行器：物理阻断管道继承并原子收割孤儿孙进程', () => {
  const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
  const scriptPath = path.join(repoRoot, 'scripts', 'Invoke-ParallelNativeTests.ps1');
  // 从脚本中仅加载 Invoke-IsolatedJobProcess 定义，验证真实 Windows Job + HANDLE_LIST 隔离能力
  const psDriver = `
    $ErrorActionPreference = 'Stop'
    $src = Get-Content -LiteralPath '${scriptPath.replace(/'/g, "''")}' -Raw
    $startIdx = $src.IndexOf('function Invoke-IsolatedJobProcess')
    $endIdx = $src.IndexOf('# 1. 优先走多领域 CAT-TIA')
    if ($startIdx -lt 0 -or $endIdx -le $startIdx) { throw 'Cannot locate Invoke-IsolatedJobProcess' }
    Invoke-Expression $src.Substring($startIdx, $endIdx - $startIdx)

    $childScript = 'const { spawn } = require("node:child_process"); const gc = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { detached: true, stdio: ["ignore", 1, 2], windowsHide: true }); console.log("GC_PID=" + gc.pid); gc.unref(); process.exit(0);'
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $code = Invoke-IsolatedJobProcess -FilePath '${process.execPath.replace(/'/g, "''")}' -ArgumentList @('-e', $childScript) -WorkingDirectory '${repoRoot.replace(/'/g, "''")}' -TimeoutSeconds 15
    $sw.Stop()
    Write-Host "ISOLATED_EXIT=$code ELAPSED_MS=$([int]$sw.ElapsedMilliseconds)"
  `;
  const out = execFileSync('pwsh.exe', ['-NoProfile', '-Command', psDriver], {
    encoding: 'utf8',
    windowsHide: true,
    timeout: 20_000,
  });
  assert.match(out, /ISOLATED_EXIT=0/, `隔离执行器退出码异常: ${out}`);
  const m = out.match(/GC_PID=(\d+)/);
  assert.ok(m, `未捕获到实时流式输出 GC_PID: ${out}`);
  const gcPid = Number(m[1]);
  // 校验孤儿孙进程已被 Windows Job Object 原子收割（不再存活）
  let stillAlive = false;
  try {
    process.kill(gcPid, 0);
    stillAlive = true;
  } catch {
    stillAlive = false;
  }
  if (stillAlive) {
    killProcessTree(gcPid);
  }
  assert.equal(stillAlive, false, `孤儿孙进程 PID=${gcPid} 必须被 Job Object 自动回收`);
});

test('10. 双仓资产边界静态门禁：精准拦截 docs/images、禁用媒体/模型、散落位图与本地相对图片链接回潮', () => {
  const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
  const gateScript = path.join(repoRoot, 'scripts', 'gates', 'check-asset-boundaries.mjs');
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 't3k-asset-gate-'));

  const runGate = () => {
    try {
      const stdout = execFileSync(process.execPath, [gateScript, '--root', tmpDir], {
        encoding: 'utf8',
        windowsHide: true,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      return { code: 0, output: stdout };
    } catch (err) {
      return {
        code: err.status ?? 1,
        output: `${err.stdout || ''}${err.stderr || ''}`,
      };
    }
  };

  try {
    execFileSync('git', ['init', '-q'], { cwd: tmpDir, windowsHide: true });

    // 1. 干净基线：仅外链 assets.tools3000.org + 白名单 resources 图标 -> 应通过
    fs.writeFileSync(
      path.join(tmpDir, 'README.md'),
      '<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" />\n',
      'utf8'
    );
    fs.mkdirSync(path.join(tmpDir, 'resources'), { recursive: true });
    fs.writeFileSync(path.join(tmpDir, 'resources', 'app.ico'), Buffer.alloc(1024));
    execFileSync('git', ['add', '.'], { cwd: tmpDir, windowsHide: true });
    const cleanRes = runGate();
    assert.equal(cleanRes.code, 0, `干净仓库应通过资产边界门禁，实际=${cleanRes.output}`);

    // 2. 注入 4 类典型违规：docs/images/、禁用 .mp4、根目录散落 .png、README 回潮相对链接
    fs.mkdirSync(path.join(tmpDir, 'docs', 'images'), { recursive: true });
    fs.writeFileSync(path.join(tmpDir, 'docs', 'images', 'demo.png'), Buffer.alloc(256));
    fs.writeFileSync(path.join(tmpDir, 'clip.mp4'), Buffer.alloc(256));
    fs.writeFileSync(path.join(tmpDir, 'stray.png'), Buffer.alloc(256));
    fs.writeFileSync(
      path.join(tmpDir, 'README.md'),
      '<img src="docs/images/demo.png" />\n',
      'utf8'
    );
    execFileSync('git', ['add', '.'], { cwd: tmpDir, windowsHide: true });

    const badRes = runGate();
    assert.notEqual(badRes.code, 0, '注入 4 类资产违规后门禁必须拦截失败');
    assert.match(badRes.output, /docs\/images\/demo\.png/);
    assert.match(badRes.output, /clip\.mp4/);
    assert.match(badRes.output, /stray\.png/);
    assert.match(badRes.output, /README\.md:1/);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('11. 共享会话 E2E 自发现、默认 isolated 兼容、Fail-Closed Harness 依赖绑定与会话分组', () => {
  const tmp = makeTempDir('e2e_session');
  try {
    const harnessPsm1 = path.join(tmp, 'scripts', 'e2e', 'harness', 'T3kE2EHarness.psm1');
    const runnerPs1 = path.join(tmp, 'scripts', 'e2e', 'harness', 'Run-T3kE2ESession.ps1');
    writeFile(harnessPsm1, '# harness v1\n');
    writeFile(runnerPs1, '# runner v1\n');

    // 1. 传统独立脚本（未声明 @t3k-e2e-session）-> 默认必须为 isolated 且不绑定 harness
    writeFile(
      path.join(tmp, 'scripts', 'test_legacy_isolated.ps1'),
      [
        '# @t3k-e2e-id: legacy-lifecycle',
        '# @t3k-e2e-tier: release',
        '# @t3k-e2e-order: 10',
        'Write-Host "ok"',
      ].join('\n')
    );

    // 2. 递归子目录 scripts/e2e/specs/ 中的多领域共享会话 spec
    writeFile(
      path.join(tmp, 'scripts', 'e2e', 'specs', 'pin-a.e2e.ps1'),
      [
        '# @t3k-e2e-id: pin-alpha',
        '# @t3k-e2e-session: capture-studio',
        '# @t3k-e2e-profile: capture-studio',
        '# @t3k-e2e-tier: release',
        '# @t3k-e2e-order: 42',
        'function Invoke-T3kE2ESpec { param($Session) }',
      ].join('\n')
    );
    writeFile(
      path.join(tmp, 'scripts', 'e2e', 'specs', 'nested', 'pin-b.e2e.ps1'),
      [
        '# @t3k-e2e-id: pin-beta',
        '# @t3k-e2e-session: capture-studio',
        '# @t3k-e2e-tier: release',
        '# @t3k-e2e-order: 41',
        'function Invoke-T3kE2ESpec { param($Session) }',
      ].join('\n')
    );
    writeFile(
      path.join(tmp, 'scripts', 'e2e', 'specs', 'input-zoom.e2e.ps1'),
      [
        '# @t3k-e2e-id: input-zoom',
        '# @t3k-e2e-session: input-control',
        '# @t3k-e2e-tier: release',
        '# @t3k-e2e-order: 26',
        'function Invoke-T3kE2ESpec { param($Session) }',
      ].join('\n')
    );

    // 3. 薄包装器（无 @t3k-e2e-id）绝不能被重复发现
    writeFile(
      path.join(tmp, 'scripts', 'test_wrapper_only.ps1'),
      '# thin wrapper without id\nWrite-Host "delegate"\n'
    );

    const units = discoverE2eUnits(tmp, {}, new Map());
    assert.equal(units.length, 4, `应精确发现 4 个 E2E 单元，实际=${units.map((u) => u.id).join(',')}`);

    const legacy = units.find((u) => u.id === 'e2e:legacy-lifecycle');
    const pinAlpha = units.find((u) => u.id === 'e2e:pin-alpha');
    const pinBeta = units.find((u) => u.id === 'e2e:pin-beta');
    const inputZoom = units.find((u) => u.id === 'e2e:input-zoom');

    assert.equal(legacy.e2eSession, 'isolated', '未声明 @t3k-e2e-session 的旧脚本必须默认 isolated');
    assert.equal(legacy.inputFiles.includes(harnessPsm1), false, 'isolated 脚本不应多余绑定共享 harness');

    assert.equal(pinAlpha.e2eSession, 'capture-studio');
    assert.equal(pinBeta.e2eSession, 'capture-studio');
    assert.equal(pinBeta.e2eProfile, 'capture-studio', '省略 @t3k-e2e-profile 时应默认继承 session 名');
    assert.equal(inputZoom.e2eSession, 'input-control');

    // Fail-Closed 校验：所有共享会话 spec 必须自动绑定 T3kE2EHarness.psm1 与 Run-T3kE2ESession.ps1
    for (const sharedUnit of [pinAlpha, pinBeta, inputZoom]) {
      assert.ok(
        sharedUnit.inputFiles.some((f) => path.resolve(f) === path.resolve(harnessPsm1)),
        `${sharedUnit.id} 必须 Fail-Closed 纳管 T3kE2EHarness.psm1`
      );
      assert.ok(
        sharedUnit.inputFiles.some((f) => path.resolve(f) === path.resolve(runnerPs1)),
        `${sharedUnit.id} 必须 Fail-Closed 纳管 Run-T3kE2ESession.ps1`
      );
    }

    // 分组逻辑校验：isolated 独立调度，同 session 归并为单批次且批次内按 order 排序
    const mockEntries = [
      { unit: legacy, digest: 'd1', envKey: 'e1', fileCount: 1 },
      { unit: inputZoom, digest: 'd2', envKey: 'e1', fileCount: 3 },
      { unit: pinAlpha, digest: 'd3', envKey: 'e1', fileCount: 3 },
      { unit: pinBeta, digest: 'd4', envKey: 'e1', fileCount: 3 },
    ];
    const grouped = groupExecutionEntries(mockEntries);
    assert.equal(grouped.length, 3, '1 个 isolated + 2 个不同 session 应分为 3 个调度项');
    assert.equal(grouped[0].type, 'single');
    assert.equal(grouped[0].entry.unit.id, 'e2e:legacy-lifecycle');

    assert.equal(grouped[1].type, 'e2e-session');
    assert.equal(grouped[1].sessionName, 'input-control');
    assert.deepEqual(grouped[1].entries.map((e) => e.unit.id), ['e2e:input-zoom']);

    assert.equal(grouped[2].type, 'e2e-session');
    assert.equal(grouped[2].sessionName, 'capture-studio');
    assert.deepEqual(
      grouped[2].entries.map((e) => e.unit.id),
      ['e2e:pin-beta', 'e2e:pin-alpha'],
      '同一 session 批次内部必须按 @t3k-e2e-order 升序排列'
    );

    // 重复 @t3k-e2e-id 必须显式报错拦截，杜绝静默覆盖
    writeFile(
      path.join(tmp, 'scripts', 'e2e', 'specs', 'dup.e2e.ps1'),
      '# @t3k-e2e-id: pin-alpha\n# @t3k-e2e-session: capture-studio\n'
    );
    assert.throws(
      () => discoverE2eUnits(tmp, {}, new Map()),
      /重复的 @t3k-e2e-id/,
      '重复 @t3k-e2e-id 必须被 Fail-Closed 拦截'
    );
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('12. 兼容红线静态门禁 (check-compat-invariants): 4 重红线正反拦截、只降不升棘轮、CAT-TIA 纳管与真仓绿灯', () => {
  const tmp = makeTempDir('compat_gate');
  try {
    // 1. 构造合规最小仓库骨架 -> 4 重红线应全部绿灯通过
    writeFile(
      path.join(tmp, 'crates', 't3k-capture-grab', 'src', 'dirty_bounds.rs'),
      `
        pub struct ActivePopupOverlayState;
        pub struct CaptureState;
        pub struct CaptureFrameVisualBounds;
        impl ActivePopupOverlayState {
          pub fn for_each_active_popup_rect<F: FnMut(RectF)>(&self, mut emit: F) {
            let _ = &mut emit;
          }
          pub fn for_each_active_overlay_rect<F: FnMut(RectF)>(&self, _dpi_scale: f32, _history_mode: bool, mut emit: F) {
            self.for_each_active_popup_rect(&mut emit);
          }
        }
        pub fn is_point_blocked_by_capture_popup(popups: &ActivePopupOverlayState, _pt: PointF) -> bool {
          let mut b = false;
          popups.for_each_active_popup_rect(|_| { b = true; });
          b
        }
        pub fn collect_dynamic_hud_bounds(popups: &ActivePopupOverlayState) -> CaptureFrameVisualBounds {
          popups.for_each_active_overlay_rect(1.0, false, |_| {});
          CaptureFrameVisualBounds
        }
      `
    );
    writeFile(
      path.join(tmp, 'crates', 't3k-capture-markup', 'src', 'expand_canvas.rs'),
      `
        pub fn collect_modeless_interactive_rects() -> Vec<RectF> {
          Vec::new()
        }
      `
    );
    writeFile(
      path.join(tmp, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_modals', 'whats_new.rs'),
      `
        enum AttributionLayout { InlineTrailing, SubtitleBelow }
        fn choose_attribution_layout(attr: &str, title: &str) -> AttributionLayout {
          if attr.len() > 30 || title.len() > 48 { AttributionLayout::SubtitleBelow } else { AttributionLayout::InlineTrailing }
        }
        fn render() {
          let layout = choose_attribution_layout("a", "b");
          match layout {
            AttributionLayout::SubtitleBelow => { div().w_full(); }
            AttributionLayout::InlineTrailing => { h_dir().flex_wrap().child(div().flex_shrink_0().whitespace_normal()); }
          }
        }
      `
    );
    writeFile(
      path.join(tmp, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'safe_view.rs'),
      `
        fn render_safe() {
          // 合法: 有 truncate 护栏
          let _a = div().flex_shrink_0().max_w(px(120.0)).truncate().whitespace_nowrap();
          // compat-nowrap-safe: 固定短按钮
          let _b = div().flex_shrink_0().whitespace_nowrap();
        }
      `
    );
    writeFile(
      path.join(tmp, 'crates', 't3k-overlays', 'src', 'legacy_probe.rs'),
      `
        // 注释里的 GetFileAttributesW(p) 与字符串 "SHGetFileInfoW(p)" 不得误报
        fn legacy_fn(p: *const u16) {
          let _s = "GetFileAttributesW(fake)";
          unsafe { GetFileAttributesW(p); }
        }
      `
    );
    writeFile(
      path.join(tmp, 'crates', 't3k-overlays', 'src', 'SafePathProbe.h'),
      'inline DWORD probePathSafe(const wchar_t* p) { return GetFileAttributesW(p); }\n'
    );
    writeFile(
      path.join(tmp, 'src', 'core', 'Serializer.cpp'),
      `
        struct Metric { double dpiScale = 1.5; int count = 3; };
        int zoomPercent(float s) { return static_cast<int>(s * 100.0f); }
        std::string safeSerialize(int n, float ratio, const Metric& m) {
          return std::to_string(n) + "|" +
                 std::to_string(static_cast<int>(ratio * 100.0f)) + "|" +
                 std::to_string(std::lround(m.dpiScale)) + "|" +
                 std::to_string(zoomPercent(ratio));
        }
      `
    );

    const okAudit = runCompatInvariantsAudit(tmp, {
      gpuiShrinkNowrapCeilings: {},
      rawSyncFileProbeCeilings: { 'crates/t3k-overlays/src/legacy_probe.rs': 2 },
      localeFloatToStringCeilings: {},
    });
    assert.equal(okAudit.passed, true, `合规骨架必须通过，实际违规=${okAudit.violations.join('\n')}`);
    assert.equal(okAudit.stats.gate3RawProbeTotal, 1, '注释/字符串/SafePathProbe.h 不得误计');
    assert.ok(
      okAudit.infos.some((l) => l.includes('[Ratchet-Tighten]') && l.includes('crates/t3k-overlays/src/legacy_probe.rs')),
      '低于棘轮上限时应输出收紧提示'
    );

    // 2. Gate 1 负用例：绕过 for_each_active_overlay_rect / for_each_active_popup_rect 必须精准拦截
    writeFile(
      path.join(tmp, 'crates', 't3k-capture-grab', 'src', 'dirty_bounds.rs'),
      `
        pub fn for_each_active_popup_rect() {}
        pub fn for_each_active_overlay_rect() {}
        pub fn is_point_blocked_by_capture_popup() -> bool { false }
        pub fn collect_dynamic_hud_bounds() {}
      `
    );
    writeFile(
      path.join(tmp, 'crates', 't3k-capture-markup', 'src', 'expand_canvas.rs'),
      'pub fn helper_only() {}\n'
    );

    // 3. Gate 2 负用例：whats_new.rs #547 回归 + 新 view 文件无护栏挤压必须拦截
    writeFile(
      path.join(tmp, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_modals', 'whats_new.rs'),
      `
        fn render_regressed() {
          let inline_attr_el = div().flex_shrink_0().whitespace_nowrap();
        }
      `
    );
    writeFile(
      path.join(tmp, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'new_crushing_view.rs'),
      `
        fn render_bad() {
          let _el = div().flex_shrink_0().px(px(6.0)).whitespace_nowrap().child(dynamic_credits);
        }
      `
    );

    // 4. Gate 3 负用例：新文件裸调用 GetFileAttributesW / SHGetFileInfoW 必须 0 容忍拦截
    writeFile(
      path.join(tmp, 'crates', 't3k-dialog', 'src', 'new_raw_probe.rs'),
      'unsafe fn f(p: *const u16) { GetFileAttributesW(p); SHGetFileInfoW(p, 0, core::ptr::null_mut(), 0, 0); }\n'
    );

    // 5. Gate 4 负用例：浮点字面量/强转/局部 float/纯浮点成员 std::to_string 必须拦截
    writeFile(
      path.join(tmp, 'src', 'core', 'BadFloatJson.cpp'),
      `
        struct RenderCfg { double dpiScale = 1.25; };
        void bad(float ratio, const RenderCfg& cfg) {
          auto a = std::to_string(1.5);
          auto b = std::to_string(static_cast<double>(42));
          auto c = std::to_string(ratio);
          auto d = std::to_string(cfg.dpiScale);
          auto e = std::to_string(ratio * 100);
          (void)a; (void)b; (void)c; (void)d; (void)e;
        }
      `
    );

    const badAudit = runCompatInvariantsAudit(tmp, {
      gpuiShrinkNowrapCeilings: {},
      rawSyncFileProbeCeilings: { 'crates/t3k-overlays/src/legacy_probe.rs': 1 },
      localeFloatToStringCeilings: {},
    });
    assert.equal(badAudit.passed, false, '4 重负用例必须全部触发拦截');
    const joined = badAudit.violations.join('\n');
    assert.match(joined, /\[Rule-C1-CaptureOverlayDirtySSOT\].*collect_dynamic_hud_bounds/);
    assert.match(joined, /\[Rule-C1-CaptureOverlayDirtySSOT\].*collect_modeless_interactive_rects/);
    assert.match(joined, /\[Rule-C2-GpuiFlexNoCrushTitle\].*choose_attribution_layout/);
    assert.match(joined, /\[Rule-C2-GpuiFlexNoCrushTitle\].*inline_attr_el/);
    assert.match(joined, /\[Rule-C2-GpuiFlexNoCrushTitle\].*new_crushing_view\.rs/);
    assert.match(joined, /\[Rule-C3-RawSyncFileProbe\].*new_raw_probe\.rs/);
    assert.match(joined, /\[Rule-C4-LocaleFloatToString\].*BadFloatJson\.cpp/);

    // 精确校验单文件扫描器命中数（5 处浮点 std::to_string 全部命中）
    const g4Hits = scanLocaleFloatToStringFile(
      'src/core/BadFloatJson.cpp',
      fs.readFileSync(path.join(tmp, 'src', 'core', 'BadFloatJson.cpp'), 'utf8'),
      new Set(['dpiScale'])
    );
    assert.equal(g4Hits.length, 5, `应检出全部 5 处浮点 std::to_string，实际=${JSON.stringify(g4Hits)}`);
    assert.equal(scanRawSyncFileProbeFile('src/dialog/NewRawProbe.cpp', 'void x(){GetFileAttributesW(p);}').length, 1);
    assert.equal(scanGpuiShrinkNowrapFile('src/ui_gpui/gpui_host/src/views/x.rs', 'div().flex_shrink_0().whitespace_nowrap()').length, 1);

    // 6. 真实仓库 4 重兼容门禁必须 100% 绿灯，且 CAT-TIA 精准纳管无 Fail-Closed 雪崩、0 Unicode Emoji
    const realAudit = runCompatInvariantsAudit(REPO_ROOT);
    assert.equal(realAudit.passed, true, `真实仓库兼容红线门禁应通过，违规=${realAudit.violations.join('\n')}`);
    assert.ok(realAudit.stats.gate1Contracts >= 5);
    assert.equal(realAudit.stats.gate4FloatToStringTotal, 0);

    const units = discoverAllUnits(REPO_ROOT, { scopes: ['gates'] });
    const impact = analyzeImpactAndSafety(REPO_ROOT, units, [
      'scripts/gates/check-compat-invariants.mjs',
      'scripts/gates/run-static-gates.mjs',
    ]);
    assert.equal(impact.conservativeFallback, false, '兼容门禁脚本不得触发 Fail-Closed 未映射回退');
    assert.ok(impact.affectedUnitIds.has('gate:compat-invariants'), '修改门禁脚本必须命中 gate:compat-invariants');
    assert.ok(impact.affectedUnitIds.has('engine:cat-tia'), '修改门禁脚本必须联动命中 engine:cat-tia');

    const emojiRx = /[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}]/u;
    const gateSrc = fs.readFileSync(path.join(REPO_ROOT, 'scripts', 'gates', 'check-compat-invariants.mjs'), 'utf8');
    assert.equal(emojiRx.test(gateSrc), false, 'check-compat-invariants.mjs 严禁包含任何 Unicode Emoji');
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
