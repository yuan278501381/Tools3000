/**
 * resource-hygiene.test.mjs — Tools3000 资源卫生门禁、声明式压测注册表与 CAT-TIA 映射防回退测试集
 *
 * 纯后台无头运行，严禁启动任何前台 GUI 进程：
 *   node --test tests/cat-tia/resource-hygiene.test.mjs
 */

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import {
  RATCHET_MAX_VIOLATIONS,
  SUPPORTED_BENCHMARK_ACTIONS,
  runResourceHygieneAudit,
  scanFileH1InprocShell,
  scanFileH2RawThreads,
  scanFileH3ComPtr,
  validateBenchmarkRegistry,
} from '../../scripts/gates/check-resource-hygiene.mjs';
import {
  analyzeImpactAndSafety,
  discoverAllUnits,
} from '../../scripts/cat-tia/discovery.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..', '..');

function makeTempDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), `t3k_hygiene_test_${prefix}_`));
}

function writeFile(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, 'utf8');
}

// ============================================================================
// 1. Rule-H1: 进程内 Shell/Dialog 加载器与平衡括号/白名单/单向棘轮验证
// ============================================================================
test('1. Rule-H1: 多行平衡括号精确识别 SHGFI_USEFILEATTRIBUTES，无该标志则拦截', () => {
  const safeSrc = `
    void queryIconSafe(const wchar_t* ext) {
      SHFILEINFOW sfi{};
      SHGetFileInfoW(
        ext,
        FILE_ATTRIBUTE_NORMAL,
        &sfi,
        sizeof(sfi),
        SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES
      );
    }
  `;
  const safeRes = scanFileH1InprocShell('src/ui/NewPanel.cpp', safeSrc);
  assert.equal(safeRes.hits.length, 0, '带 SHGFI_USEFILEATTRIBUTES 的多行 SHGetFileInfoW 应 0 误报');
  assert.equal(safeRes.exemptCount, 1);

  const unsafeSrc = `
    void queryIconUnsafe(const wchar_t* fullPath) {
      SHFILEINFOW sfi{};
      // 注释里的 SHGFI_USEFILEATTRIBUTES 绝不能欺骗门禁
      const char* fake = "SHGFI_USEFILEATTRIBUTES";
      SHGetFileInfoW(
        fullPath,
        0,
        &sfi,
        sizeof(sfi),
        SHGFI_ICON | SHGFI_LARGEICON
      );
    }
  `;
  const unsafeRes = scanFileH1InprocShell('src/ui/NewPanel.cpp', unsafeSrc);
  assert.equal(unsafeRes.hits.length, 1, '缺失 SHGFI_USEFILEATTRIBUTES 的多行调用必须精准拦截');
  assert.equal(unsafeRes.hits[0].symbol, 'SHGetFileInfoW');
});

test('2. Rule-H1: Worker 文件级/函数级白名单精确隔离，且同文件函数外违规必拦截', () => {
  const workerFileRes = scanFileH1InprocShell(
    'src/core/utils/OutOfProcessFileDialog.cpp',
    'void f() { CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d)); }'
  );
  assert.equal(workerFileRes.fileExempt, true);
  assert.equal(workerFileRes.hits.length, 0);

  const mainCppSrc = `
    int runMultiImageDialogWorkerFromJobFile(const wchar_t* job) {
      if (true) {
        CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d));
      }
      return 0;
    }
    void regularMainFunc() {
      OPENFILENAMEW ofn{};
      GetOpenFileNameW(&ofn);
      GetSaveFileNameW(&ofn);
    }
  `;
  const mainRes = scanFileH1InprocShell('src/main.cpp', mainCppSrc);
  assert.equal(mainRes.exemptCount, 1, 'Worker 隔离函数体内的 CLSID_FileOpenDialog 应豁免');
  assert.equal(mainRes.hits.length, 2, '函数体外的 GetOpenFileNameW / GetSaveFileNameW 必须全部检出');
});

test('3. Rule-H1: 单向棘轮（只允许减少、绝不允许增加；支持总上限与收紧提示）', () => {
  const tmp = makeTempDir('h1_ratchet');
  try {
    // 场景 A: 2 处遗留 <= RATCHET_MAX_VIOLATIONS(3) 且命中白名单 -> 通过并输出 [Ratchet-Tighten]
    writeFile(
      path.join(tmp, 'src', 'ui', 'LegacyDlg.cpp'),
      'void a() { GetOpenFileNameW(&o); }\nvoid b() { GetSaveFileNameW(&o); }\n'
    );
    const passRes = runResourceHygieneAudit(tmp, {
      requireRegistry: false,
      ratchetMaxViolations: 3,
      legacyInprocShellCeilings: { 'src/ui/LegacyDlg.cpp': 2 },
    });
    assert.equal(passRes.passed, true);
    assert.ok(passRes.infos.some((l) => l.includes('[Ratchet-Tighten]')), '低于全局棘轮时应提示可收紧');

    // 场景 B: 新增第 3 处超单文件 ceiling -> 必须阻断
    writeFile(
      path.join(tmp, 'src', 'ui', 'LegacyDlg.cpp'),
      'void a() { GetOpenFileNameW(&o); }\nvoid b() { GetSaveFileNameW(&o); }\nvoid c() { SHCreateItemFromParsingName(p, nullptr, IID_PPV_ARGS(&it)); }\n'
    );
    const overFileRes = runResourceHygieneAudit(tmp, {
      requireRegistry: false,
      ratchetMaxViolations: 5,
      legacyInprocShellCeilings: { 'src/ui/LegacyDlg.cpp': 2 },
    });
    assert.equal(overFileRes.passed, false);
    assert.ok(overFileRes.violations.some((v) => v.includes('[Rule-H1-InprocShellLoader]')));

    // 场景 C: 新文件出现任意 1 处（即使总和未超全局上限）-> 必须 0 容忍阻断
    writeFile(
      path.join(tmp, 'src', 'ui', 'BrandNew.cpp'),
      'void x() { CoCreateInstance(CLSID_FileSaveDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d)); }\n'
    );
    const newFileRes = runResourceHygieneAudit(tmp, {
      requireRegistry: false,
      ratchetMaxViolations: 10,
      legacyInprocShellCeilings: { 'src/ui/LegacyDlg.cpp': 3 },
    });
    assert.equal(newFileRes.passed, false);
    assert.ok(newFileRes.violations.some((v) => v.includes('src/ui/BrandNew.cpp')));

    // 场景 D: 总违规数超过全局 RATCHET_MAX_VIOLATIONS -> 必须阻断
    const overGlobalRes = runResourceHygieneAudit(tmp, {
      requireRegistry: false,
      ratchetMaxViolations: 2,
      legacyInprocShellCeilings: { 'src/ui/LegacyDlg.cpp': 3, 'src/ui/BrandNew.cpp': 1 },
    });
    assert.equal(overGlobalRes.passed, false);
    assert.ok(overGlobalRes.violations.some((v) => v.includes('RATCHET_MAX_VIOLATIONS=2')));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

// ============================================================================
// 2. Rule-H2: 原始线程句柄 API 正反用例
// ============================================================================
test('4. Rule-H2: 零容忍拦截裸丢弃返回值与缺失 CloseHandle 的原始线程调用', () => {
  const droppedSrc = `
    void bad() {
      CreateThread(nullptr, 0, workerProc, nullptr, 0, nullptr);
      (void)_beginthreadex(nullptr, 0, workerProc2, nullptr, 0, nullptr);
    }
  `;
  const rBad = scanFileH2RawThreads('src/core/BadThread.cpp', droppedSrc);
  assert.equal(rBad.hits.length, 2);
  assert.equal(rBad.discarded.length, 2, '丢弃线程句柄返回值必须全部拦截');
  assert.equal(rBad.missingClose.length, 2, '同文件无 CloseHandle/RAII 必须拦截');

  const safePairedSrc = `
    void ok() {
      HANDLE h = CreateThread(nullptr, 0, workerProc, nullptr, 0, nullptr);
      if (h) CloseHandle(h);
    }
  `;
  const rOk = scanFileH2RawThreads('src/core/utils/WinUtilsShell.cpp', safePairedSrc);
  assert.equal(rOk.hits.length, 1);
  assert.equal(rOk.discarded.length, 0);
  assert.equal(rOk.missingClose.length, 0);
});

// ============================================================================
// 3. Rule-H3: ComPtr::GetAddressOf() 三子类精确正反用例
// ============================================================================
test('5. Rule-H3a/b/c: 精准拦截循环覆写、同块重复与新文件无护栏成员 GetAddressOf，零误报合法写法', () => {
  const badSrc = `
    void badCases() {
      ComPtr<ID2D1Bitmap> outerBmp;
      for (int i = 0; i < 4; ++i) {
        rt->CreateBitmap(sz, outerBmp.GetAddressOf());
      }
      ComPtr<ID2D1Brush> dupBr;
      rt->CreateSolidColorBrush(c1, dupBr.GetAddressOf());
      rt->CreateSolidColorBrush(c2, dupBr.GetAddressOf());
      rt->CreateSolidColorBrush(c3, m_unguardedBrush.GetAddressOf());
    }
  `;
  const badRes = scanFileH3ComPtr('src/ui/BadCom.cpp', badSrc);
  assert.equal(badRes.h3aLoop.length, 1, '循环内外部 ComPtr 未 Reset 调用 GetAddressOf 必须拦截 (H3a)');
  assert.equal(badRes.h3bDup.length, 1, '同块重复调用 GetAddressOf 必须拦截 (H3b)');
  assert.equal(badRes.h3cUnguarded.length, 1, '无护栏成员 GetAddressOf 必须检出 (H3c)');

  const goodSrc = `
    void goodCases() {
      ComPtr<ID2D1SolidColorBrush> a, b, c;
      rt->CreateSolidColorBrush(c1, a.GetAddressOf());
      rt->CreateSolidColorBrush(c2, b.GetAddressOf());
      rt->CreateSolidColorBrush(c3, c.GetAddressOf());

      for (int i = 0; i < 4; ++i) {
        ComPtr<ID2D1Bitmap> localBmp;
        rt->CreateBitmap(sz, localBmp.GetAddressOf());
      }

      if (!m_cachedBrush) {
        rt->CreateSolidColorBrush(c1, m_cachedBrush.GetAddressOf());
      }

      m_resetBrush.Reset();
      rt->CreateSolidColorBrush(c2, m_resetBrush.GetAddressOf());

      m_ctxA.surface.Reset();
      m_ctxB.surface.Reset();
      dev->CreateSurface(10, 10, fmt, alpha, m_ctxA.surface.GetAddressOf());
      dev->CreateSurface(10, 10, fmt, alpha, m_ctxB.surface.GetAddressOf());

      rt->CreateSolidColorBrush(c3, m_safeReuse.ReleaseAndGetAddressOf());
    }
  `;
  const goodRes = scanFileH3ComPtr('src/ui/GoodCom.cpp', goodSrc);
  assert.equal(goodRes.h3aLoop.length, 0, '循环内局部 ComPtr 不得误报');
  assert.equal(goodRes.h3bDup.length, 0, '不同成员链与已 Reset 接收者不得误报');
  assert.equal(goodRes.h3cUnguarded.length, 0, '带 if(!m_x)/Reset()/ReleaseAndGetAddressOf() 不得误报');
});

// ============================================================================
// 4. Rule-H4: 声明式基准注册表 Schema 与异常拦截测试
// ============================================================================
test('6. Rule-H4: 校验真实注册表通过，并拦截重复 ID / 非法动作 / 缺失资产 / 断裂继承', () => {
  const realReg = validateBenchmarkRegistry(REPO_ROOT, { requireRegistry: true });
  assert.equal(realReg.checked, true);
  assert.equal(realReg.errors.length, 0, `真实注册表校验不应报错: ${realReg.errors.join('; ')}`);
  assert.ok(realReg.scenarioCount >= 17, `注册表应覆盖至少 17 个场景，实际=${realReg.scenarioCount}`);

  const tmp = makeTempDir('h4_reg');
  try {
    fs.mkdirSync(path.join(tmp, 'tests', 'benchmark', 'memory_bench', 'assets_kit'), { recursive: true });
    writeFile(
      path.join(tmp, 'tests', 'benchmark', 'scenarios_registry.json'),
      JSON.stringify({
        $schemaVersion: 1,
        assetsKitRoot: 'tests/benchmark/memory_bench/assets_kit',
        defaults: {
          leakSlope: {
            warmupIterations: 0,
            measuredIterations: 5,
            maxHandlesPerIter: 2,
            maxEventHandlesPerIter: 1,
            maxGdiPerIter: 0.5,
            maxUserPerIter: 0.5,
          },
        },
        profiles: {
          p1: { label: 'P1', extends: 'non_existent_parent' },
        },
        scenarios: [
          {
            id: 'DUP_ID',
            scenarioName: 'Test 1',
            measureMode: 'Phase',
            profile: 'p1',
            assets: ['missing/file.png'],
            steps: [{ action: 'illegal_magic_action' }],
          },
          {
            id: 'DUP_ID',
            scenarioName: 'Test 2',
            measureMode: 'Phase',
            profile: 'p1',
            steps: [{ action: 'sleep', ms: 100 }],
          },
        ],
      })
    );
    const badReg = validateBenchmarkRegistry(tmp, { requireRegistry: true });
    assert.ok(badReg.errors.some((e) => e.includes('warmupIterations')));
    assert.ok(badReg.errors.some((e) => e.includes('non_existent_parent')));
    assert.ok(badReg.errors.some((e) => e.includes('重复场景 id')));
    assert.ok(badReg.errors.some((e) => e.includes('illegal_magic_action')));
    assert.ok(badReg.errors.some((e) => e.includes('missing/file.png')));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

// ============================================================================
// 5. CAT-TIA 映射覆盖防回退：彻底杜绝 Fail-Closed 未映射缓存雪崩
// ============================================================================
test('7. CAT-TIA 映射校验：全部新文件均被精确纳管且 E2E 自动依赖内核审计脚本', () => {
  const units = discoverAllUnits(REPO_ROOT, { scopes: ['all'] });
  const ids = new Set(units.map((u) => u.id));

  assert.ok(ids.has('gate:resource-hygiene'), '必须自动发现 gate:resource-hygiene');
  assert.ok(ids.has('engine:resource-hygiene'), '必须自动发现 engine:resource-hygiene');

  const newAndEditedFiles = [
    'scripts/gates/check-resource-hygiene.mjs',
    'scripts/gates/Invoke-KernelResourceHygieneAudit.ps1',
    'tests/benchmark/scenarios_registry.json',
    'tests/benchmark/memory_bench/measure_memory.ps1',
    'scripts/benchmark_auto.ps1',
    'tests/cat-tia/resource-hygiene.test.mjs',
  ];

  const impact = analyzeImpactAndSafety(REPO_ROOT, units, newAndEditedFiles);
  assert.equal(
    impact.conservativeFallback,
    false,
    `新文件绝不可触发 CAT-TIA Fail-Closed 全仓缓存雪崩，未映射列表=${JSON.stringify(impact.unmappedCodeChanges)}`
  );
  assert.deepEqual(impact.unmappedCodeChanges, []);
  assert.ok(impact.affectedUnitIds.has('gate:resource-hygiene'));
  assert.ok(impact.affectedUnitIds.has('engine:resource-hygiene'));

  // 确认每一个 E2E 单元均已将 Invoke-KernelResourceHygieneAudit.ps1 纳管进输入指纹
  const e2eUnits = units.filter((u) => u.kind === 'e2e');
  assert.ok(e2eUnits.length > 0, '仓库应发现 E2E 单元');
  const helperAbs = path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1').toLowerCase();
  for (const e2e of e2eUnits) {
    const hasHelper = e2e.inputFiles.some((f) => path.resolve(f).toLowerCase() === helperAbs);
    assert.equal(hasHelper, true, `E2E 单元 ${e2e.id} 缺失 Invoke-KernelResourceHygieneAudit.ps1 依赖映射`);
  }
});

// ============================================================================
// 6. 真实仓库门禁执行 + 无 Emoji 规范 + PowerShell AST 零错 + benchmark_auto -DryRun
// ============================================================================
test('8. 真实仓库 L1 静态门禁、零 Emoji 校验、PowerShell AST 与 benchmark_auto -DryRun 离线自检', () => {
  assert.ok(RATCHET_MAX_VIOLATIONS >= 0 && RATCHET_MAX_VIOLATIONS <= 10);
  assert.ok(SUPPORTED_BENCHMARK_ACTIONS.size >= 10);

  // 6.1 真实仓库运行 check-resource-hygiene.mjs 必须通过
  const realAudit = runResourceHygieneAudit(REPO_ROOT, { requireRegistry: true });
  assert.equal(
    realAudit.passed,
    true,
    `真实仓库 check-resource-hygiene.mjs 应通过，违规=${realAudit.violations.join('\n')}`
  );

  // 6.2 校验所有新增/修改脚本 0 Unicode Emoji
  const emojiRx = /[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}]/u;
  const filesToCheck = [
    'scripts/gates/check-resource-hygiene.mjs',
    'scripts/gates/Invoke-KernelResourceHygieneAudit.ps1',
    'scripts/gates/run-static-gates.mjs',
    'scripts/verify-packaged-smoke.ps1',
    'scripts/benchmark_auto.ps1',
    'tests/benchmark/scenarios_registry.json',
    'tests/cat-tia/resource-hygiene.test.mjs',
  ];
  for (const rel of filesToCheck) {
    const txt = fs.readFileSync(path.join(REPO_ROOT, rel), 'utf8');
    assert.equal(emojiRx.test(txt), false, `文件 ${rel} 严禁包含任何 Unicode Emoji`);
  }

  // 6.3 PowerShell AST 语法零错校验（涵盖全部新增与修改的 .ps1）
  const ps1Files = [
    'scripts/gates/Invoke-KernelResourceHygieneAudit.ps1',
    'scripts/verify-packaged-smoke.ps1',
    'scripts/benchmark_auto.ps1',
    'tests/benchmark/memory_bench/measure_memory.ps1',
  ].map((rel) => path.join(REPO_ROOT, rel));

  const psCheckCmd = `
    $ErrorActionPreference = 'Stop'
    $files = @(${ps1Files.map((f) => `'${f.replace(/'/g, "''")}'`).join(', ')})
    foreach ($sp in $files) {
      $tokens = $null; $errs = $null
      $null = [System.Management.Automation.Language.Parser]::ParseFile($sp, [ref]$tokens, [ref]$errs)
      if ($errs -and $errs.Count -gt 0) {
        throw "PowerShell AST syntax error in $sp : $($errs[0].Message) (line $($errs[0].Extent.StartLineNumber))"
      }
    }
    Write-Host "PS1_AST_OK"
  `;
  const astOut = execFileSync('pwsh.exe', ['-NoProfile', '-Command', psCheckCmd], {
    encoding: 'utf8',
    windowsHide: true,
  });
  assert.match(astOut, /PS1_AST_OK/);

  // 6.4 离线 -DryRun 模式全量结构与动作原语校验（零 GUI 启动）
  const dryRunOut = execFileSync(
    'pwsh.exe',
    [
      '-NoProfile',
      '-ExecutionPolicy',
      'Bypass',
      '-File',
      path.join(REPO_ROOT, 'scripts', 'benchmark_auto.ps1'),
      '-DryRun',
    ],
    {
      cwd: REPO_ROOT,
      encoding: 'utf8',
      windowsHide: true,
    }
  );
  assert.match(dryRunOut, /\[OK\] \[DRY-RUN\]/);

  // 6.5 验证 Invoke-KernelResourceHygieneAudit.ps1 内置 C# P/Invoke 成功编译，并在空隔离域返回合法 JSON（绝不启动 GUI）
  const hygieneProbeCmd = `
    $ErrorActionPreference = 'Stop'
    $allPre = @(Get-Process -Name 'Tools3000*' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
    $a = @('-NoProfile','-ExecutionPolicy','Bypass','-File','${path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1').replace(/'/g, "''")}','-Mode','PostExitOrphanCheck','-Profile','SmokeCold','-BinDirectory','${path.join(REPO_ROOT, '__nonexistent_hygiene_probe__').replace(/'/g, "''")}','-EmitJson')
    if ($allPre.Count -gt 0) { $a += @('-ExcludePids', ($allPre -join ',')) }
    & pwsh.exe @a
  `;
  const hygieneOut = execFileSync('pwsh.exe', ['-NoProfile', '-Command', hygieneProbeCmd], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
    windowsHide: true,
  });
  const hygieneJson = JSON.parse(hygieneOut);
  assert.equal(hygieneJson.passed, true, '空隔离作用域 PostExitOrphanCheck 必须返回 passed=true');
  assert.equal(hygieneJson.mode, 'PostExitOrphanCheck');

  // 6.6 防回退：NtQueryInformationThread(ThreadQuerySetWin32StartAddress) 必须申请 THREAD_QUERY_INFORMATION (0x0040)
  // 否则对第三方输入法 (SogouPY.ime) 已退出线程句柄会返回 STATUS_ACCESS_DENIED，导致 Start=0x0 误报 SELF_ZOMBIE_THREAD
  const auditorSrc = fs.readFileSync(
    path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1'),
    'utf8'
  );
  assert.match(auditorSrc, /THREAD_QUERY_INFORMATION\s*=\s*0x0040/);
  assert.match(auditorSrc, /OpenThread\s*\(\s*THREAD_QUERY_INFORMATION/);
  assert.match(auditorSrc, /DuplicateHandle\s*\([^;]*THREAD_QUERY_INFORMATION/);

  // 6.7 防回退：非 -EmitJson 人类可读输出模式在 StrictMode 下空数组不得抛出 PropertyNotFound(.Count)
  const humanProbeCmd = `
    $ErrorActionPreference = 'Stop'
    $allPre = @(Get-Process -Name 'Tools3000*' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
    $a = @('-NoProfile','-ExecutionPolicy','Bypass','-File','${path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1').replace(/'/g, "''")}','-Mode','PostExitOrphanCheck','-Profile','SmokeCold','-BinDirectory','${path.join(REPO_ROOT, '__nonexistent_hygiene_probe__').replace(/'/g, "''")}')
    if ($allPre.Count -gt 0) { $a += @('-ExcludePids', ($allPre -join ',')) }
    & pwsh.exe @a
  `;
  const humanOut = execFileSync('pwsh.exe', ['-NoProfile', '-Command', humanProbeCmd], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
    windowsHide: true,
  });
  assert.match(humanOut, /\[OK\] \[HYGIENE\/PostExitOrphanCheck\/SmokeCold\]/);

  // 6.8 防回退：验证第三方输入法组件子目录归属 (SogouInput\Components\*) 与退出宽限期防关闭 TOCTOU 语义
  const runtimeLogicCmd = `
    $ErrorActionPreference = 'Stop'
    $src = [System.IO.File]::ReadAllText('${path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1').replace(/'/g, "''")}')
    $m = [regex]::Match($src, 'Add-Type -TypeDefinition @"([\\s\\S]*?)"@ -ErrorAction Stop')
    if (-not $m.Success) { throw 'Failed to locate Tools3000KernelHygiene C# definition' }
    Add-Type -TypeDefinition $m.Groups[1].Value -ErrorAction Stop

    $binDir = 'C:\\Program Files\\Tools3000\\'
    $nowFt = [DateTime]::UtcNow.ToFileTimeUtc()
    $res = [PSCustomObject]@{
      sogouIchat    = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('ichat_bundle64.dll', 'C:\\Program Files (x86)\\SogouInput\\Components\\IChat\\ichat_bundle64.dll', $binDir)
      sogouHelper   = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('isgpet_bundle64.dll', 'C:\\Program Files (x86)\\SogouInput\\Components\\SGHelper\\isgpet_bundle64.dll', $binDir)
      sogouIme      = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('SogouPY.ime', 'C:\\Windows\\System32\\SogouPY.ime', $binDir)
      selfCore      = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('Tools3000Core.dll', 'C:\\Program Files\\Tools3000\\Tools3000Core.dll', $binDir)
      selfUnknown   = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('<unknown>', '', $binDir)
      selfConcRt    = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('concrt140.dll', 'C:\\Windows\\System32\\concrt140.dll', $binDir)
      selfInBinDir  = [Tools3000KernelHygiene]::ClassifyZombieThreadAttribution('ichat_bundle64.dll', 'C:\\Program Files\\Tools3000\\ichat_bundle64.dll', $binDir)
      graceFresh    = [Tools3000KernelHygiene]::IsExitedBeyondGrace($nowFt - ([long]200 * [long]10000), $nowFt, [Tools3000KernelHygiene]::ZombieExitGraceMs)
      graceZero     = [Tools3000KernelHygiene]::IsExitedBeyondGrace([long]0, $nowFt, [Tools3000KernelHygiene]::ZombieExitGraceMs)
      graceStale    = [Tools3000KernelHygiene]::IsExitedBeyondGrace($nowFt - ([long]3000 * [long]10000), $nowFt, [Tools3000KernelHygiene]::ZombieExitGraceMs)
    }
    $res | ConvertTo-Json -Compress
  `;
  const runtimeLogicOut = execFileSync('pwsh.exe', ['-NoProfile', '-Command', runtimeLogicCmd], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
    windowsHide: true,
  });
  const logicJson = JSON.parse(runtimeLogicOut);
  assert.equal(logicJson.sogouIchat, 'third_party_ime', 'SogouInput 组件目录 DLL 应归入 third_party_ime');
  assert.equal(logicJson.sogouHelper, 'third_party_ime', 'SogouInput SGHelper DLL 应归入 third_party_ime');
  assert.equal(logicJson.sogouIme, 'third_party_ime', 'SogouPY.ime 应归入 third_party_ime');
  assert.equal(logicJson.selfCore, 'self', 'Tools3000Core.dll 必须 Fail-Closed 归入 self');
  assert.equal(logicJson.selfUnknown, 'self', '<unknown> 必须 Fail-Closed 归入 self');
  assert.equal(logicJson.selfConcRt, 'self', 'concrt140.dll 必须 Fail-Closed 归入 self');
  assert.equal(logicJson.selfInBinDir, 'self', '位于 binDir 内的任何模块必须 Fail-Closed 归入 self');
  assert.equal(logicJson.graceFresh, false, '退出 200ms 内的瞬态收尾句柄应受关闭竞态宽限期保护');
  assert.equal(logicJson.graceZero, false, '尚未完成内核退出时间落盘(exitTime=0)的瞬态句柄不得误报');
  assert.equal(logicJson.graceStale, true, '退出超过宽限期(3000ms)仍未 CloseHandle 的真实僵尸句柄必须拦截');

  // 6.9 防回退：禁止任何声明式基准场景发送全局 Alt+F4（容易在切焦竞态时误关前台宿主/IDE），必须使用精确窗口 WM_CLOSE
  const regRaw = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, 'tests', 'benchmark', 'scenarios_registry.json'), 'utf8')
  );
  for (const sc of regRaw.scenarios || []) {
    for (const step of [...(sc.setupSteps || []), ...(sc.steps || [])]) {
      assert.notEqual(
        String(step.keys || '').toLowerCase(),
        'alt+f4',
        `场景 ${sc.id} 严禁发送全局 Alt+F4，必须改用 post_app_msg + WM_CLOSE`
      );
    }
  }
});
