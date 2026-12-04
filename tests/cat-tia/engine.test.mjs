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
  discoverE2eUnits,
  discoverFrontendUnits,
  discoverRustUnits,
  parseTargetTlogInputs,
} from '../../scripts/cat-tia/discovery.mjs';
import { scheduleWithResourcePools } from '../../scripts/cat-tia/scheduler.mjs';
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
    const pkgPath = path.join(tmp, 'ui', 'package.json');
    const cargoPath = path.join(tmp, 'src', 'viewer', 'Cargo.toml');
    const versionPath = path.join(tmp, 'VERSION');
    const srcPath = path.join(tmp, 'src', 'viewer', 'src', 'main.rs');

    writeFile(versionPath, '1.6.18');
    writeFile(pkgPath, '{\n  "name": "tools3000-ui",\n  "version": "1.6.18",\n  "dependencies": { "react": "^19.2.6" }\n}\n');
    writeFile(cargoPath, '[package]\nname = "tools3000_picasa_viewer"\nversion = "1.6.18"\n\n[dependencies]\nserde = "1.0"\n');
    writeFile(srcPath, 'fn main() { println!("hello"); }\n');

    const hasher1 = new FileHasher(tmp);
    const d1 = hasher1.computeFilesDigest([versionPath, pkgPath, cargoPath, srcPath]).digest;

    // 仅升级版本号 (1.6.18 -> 1.6.19)，业务与依赖 0 改动 -> Digest 必须 100% 一致
    writeFile(versionPath, '1.6.19');
    writeFile(pkgPath, '{\n  "name": "tools3000-ui",\n  "version": "1.6.19",\n  "dependencies": { "react": "^19.2.6" }\n}\n');
    writeFile(cargoPath, '[package]\nname = "tools3000_picasa_viewer"\nversion = "1.6.19"\n\n[dependencies]\nserde = "1.0"\n');

    const hasher2 = new FileHasher(tmp);
    const d2 = hasher2.computeFilesDigest([versionPath, pkgPath, cargoPath, srcPath]).digest;
    assert.equal(d2, d1, '纯版本号递增不得引发业务测试指纹失效');

    // versionSensitive=true 时版本号变化必须立刻失效
    const dVs1 = hasher1.computeFilesDigest([versionPath, pkgPath], { versionSensitive: true }).digest;
    writeFile(versionPath, '1.6.20');
    const dVs2 = new FileHasher(tmp).computeFilesDigest([versionPath, pkgPath], { versionSensitive: true }).digest;
    assert.notEqual(dVs2, dVs1, 'versionSensitive 单元必须在 VERSION 变更时立即失效');

    // 第三方依赖版本号变更必须立即失效（绝不能把三方依赖版本误剥离）
    writeFile(cargoPath, '[package]\nname = "tools3000_picasa_viewer"\nversion = "1.6.19"\n\n[dependencies]\nserde = "1.1"\n');
    const d3 = new FileHasher(tmp).computeFilesDigest([versionPath, pkgPath, cargoPath, srcPath]).digest;
    assert.notEqual(d3, d1, '第三方依赖变更必须触发测试指纹失效');

    // 验证 Cargo.lock 自有包版本规范化
    const lockA = normalizeContentForFingerprint(
      'src/viewer/Cargo.lock',
      Buffer.from('[[package]]\nname = "tools3000_picasa_viewer"\nversion = "1.6.18"\n[[package]]\nname = "serde"\nversion = "1.0.1"\n')
    ).toString('utf8');
    const lockB = normalizeContentForFingerprint(
      'src/viewer/Cargo.lock',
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
    writeFile(path.join(tmp, 'ui', 'package.json'), '{"name":"ui","version":"1.0.0"}');
    writeFile(path.join(tmp, 'ui', 'src', 'App.tsx'), 'export const App = () => null;');
    writeFile(path.join(tmp, 'ui', 'scripts', 'check-future-rule.mjs'), 'console.log("ok");');
    writeFile(
      path.join(tmp, 'scripts', 'test_magic_e2e.ps1'),
      '# @t3k-e2e-id: magic-feature\n# @t3k-e2e-tier: release\n# @t3k-e2e-paths: src/magic_tool\nWrite-Host "ok"\n'
    );

    const rustUnits = discoverRustUnits(tmp);
    assert.equal(rustUnits.length, 1);
    assert.equal(rustUnits[0].id, 'rust:tools3000_magic');
    assert.equal(rustUnits[0].hasBinMain, true);

    const feUnits = discoverFrontendUnits(tmp);
    assert.ok(feUnits.some((u) => u.id === 'gate:future-rule'), '新增静态门禁脚本必须自动发现');

    const e2eUnits = discoverE2eUnits(tmp, {}, new Map());
    assert.equal(e2eUnits.length, 1);
    assert.equal(e2eUnits[0].id, 'e2e:magic-feature');

    // 模拟未来删除该功能 -> 零配置残留、零异常
    fs.rmSync(path.join(tmp, 'src', 'magic_tool'), { recursive: true, force: true });
    fs.unlinkSync(path.join(tmp, 'scripts', 'test_magic_e2e.ps1'));
    fs.unlinkSync(path.join(tmp, 'ui', 'scripts', 'check-future-rule.mjs'));

    assert.equal(discoverRustUnits(tmp).length, 0);
    assert.equal(discoverE2eUnits(tmp, {}, new Map()).length, 0);
    assert.equal(discoverFrontendUnits(tmp).some((u) => u.id === 'gate:future-rule'), false);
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
