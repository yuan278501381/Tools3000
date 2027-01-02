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
  SUPPORTED_VALIDITY_ASSERTION_KINDS,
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
const PWSH_BIN = process.platform === 'win32' ? 'pwsh.exe' : 'pwsh';
const PWSH_EXEC_POLICY_ARGS = process.platform === 'win32' ? ['-ExecutionPolicy', 'Bypass'] : [];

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
  // 2.1 默认纯 Rust 文件级白名单（crates/t3k-media-worker/src/watchdog.rs）精确放行
  const workerFileRes = scanFileH1InprocShell(
    'crates/t3k-media-worker/src/watchdog.rs',
    'fn run_worker() { let _ = CLSID_FileOpenDialog; }'
  );
  assert.equal(workerFileRes.fileExempt, true);
  assert.equal(workerFileRes.hits.length, 0);

  // 2.2 非白名单 Rust 文件不得享受文件级豁免，违规调用必拦截
  const nonExemptFileRes = scanFileH1InprocShell(
    'crates/t3k-media-worker/src/other.rs',
    'fn run_other() { let _ = CLSID_FileOpenDialog; }'
  );
  assert.equal(nonExemptFileRes.fileExempt, false);
  assert.equal(nonExemptFileRes.hits.length, 1);

  // 2.3 函数级白名单（经 options.workerExemptFunctions 显式注入）仅豁免目标函数体，同文件函数外违规必拦截
  const mixedRustSrc = `
    fn run_isolated_dialog_worker(_job: &str) -> i32 {
      if true {
        let _ = CLSID_FileOpenDialog;
      }
      0
    }
    fn regular_main_func() {
      let mut ofn = 0;
      GetOpenFileNameW(&mut ofn);
      GetSaveFileNameW(&mut ofn);
    }
  `;
  const funcExemptRes = scanFileH1InprocShell('crates/t3k-host/src/dialog_worker.rs', mixedRustSrc, {
    workerExemptFunctions: {
      'crates/t3k-host/src/dialog_worker.rs': ['run_isolated_dialog_worker'],
    },
  });
  assert.equal(funcExemptRes.fileExempt, false);
  assert.equal(funcExemptRes.exemptCount, 1, 'Worker 隔离函数体内的 CLSID_FileOpenDialog 应豁免');
  assert.equal(funcExemptRes.hits.length, 2, '函数体外的 GetOpenFileNameW / GetSaveFileNameW 必须全部检出');

  // 2.4 默认配置下函数级白名单为空（历史 C++ 豁免已彻底清零），全部 3 处均必须检出
  const defaultRes = scanFileH1InprocShell('crates/t3k-host/src/dialog_worker.rs', mixedRustSrc);
  assert.equal(defaultRes.exemptCount, 0, '默认函数级白名单为空，不得隐式豁免未登记函数');
  assert.equal(defaultRes.hits.length, 3, '默认配置下函数内外全部 3 处违规必须全部检出');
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

  const localMeasureMemoryRel = 'tests/benchmark/memory_bench/measure_memory.ps1';
  const hasLocalMeasureMemory = fs.existsSync(path.join(REPO_ROOT, localMeasureMemoryRel));
  const newAndEditedFiles = [
    'scripts/gates/check-resource-hygiene.mjs',
    'scripts/gates/Invoke-KernelResourceHygieneAudit.ps1',
    'tests/benchmark/scenarios_registry.json',
    ...(hasLocalMeasureMemory ? [localMeasureMemoryRel] : []),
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

  // 6.3 PowerShell AST 语法零错校验（涵盖全部新增与修改的 .ps1；gitignored 本地压测脚本仅在存在时校验）
  const localMeasureMemoryRel = 'tests/benchmark/memory_bench/measure_memory.ps1';
  const ps1Files = [
    'scripts/gates/Invoke-KernelResourceHygieneAudit.ps1',
    'scripts/verify-packaged-smoke.ps1',
    'scripts/benchmark_auto.ps1',
    ...(fs.existsSync(path.join(REPO_ROOT, localMeasureMemoryRel)) ? [localMeasureMemoryRel] : []),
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
  const astOut = execFileSync(PWSH_BIN, ['-NoProfile', '-Command', psCheckCmd], {
    encoding: 'utf8',
    windowsHide: true,
  });
  assert.match(astOut, /PS1_AST_OK/);

  // 6.4 离线 -DryRun 模式全量结构与动作原语校验（零 GUI 启动；本地存在 gitignored assets_kit 时执行）
  const assetsKitDir = path.join(REPO_ROOT, 'tests', 'benchmark', 'memory_bench', 'assets_kit');
  if (fs.existsSync(assetsKitDir)) {
    const dryRunOut = execFileSync(
      PWSH_BIN,
      [
        '-NoProfile',
        ...PWSH_EXEC_POLICY_ARGS,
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
  }

  // 6.5 验证 Invoke-KernelResourceHygieneAudit.ps1 内置 C# P/Invoke 成功编译，并在空隔离域返回合法 JSON（绝不启动 GUI）
  const psExecPolicyPrefix = process.platform === 'win32' ? "'-NoProfile','-ExecutionPolicy','Bypass'," : "'-NoProfile',";
  const hygieneProbeCmd = `
    $ErrorActionPreference = 'Stop'
    $allPre = @(Get-Process -Name 'Tools3000*' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
    $a = @(${psExecPolicyPrefix}'-File','${path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1').replace(/'/g, "''")}','-Mode','PostExitOrphanCheck','-Profile','SmokeCold','-BinDirectory','${path.join(REPO_ROOT, '__nonexistent_hygiene_probe__').replace(/'/g, "''")}','-EmitJson')
    if ($allPre.Count -gt 0) { $a += @('-ExcludePids', ($allPre -join ',')) }
    & '${PWSH_BIN}' @a
  `;
  const hygieneOut = execFileSync(PWSH_BIN, ['-NoProfile', '-Command', hygieneProbeCmd], {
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
    $a = @(${psExecPolicyPrefix}'-File','${path.join(REPO_ROOT, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1').replace(/'/g, "''")}','-Mode','PostExitOrphanCheck','-Profile','SmokeCold','-BinDirectory','${path.join(REPO_ROOT, '__nonexistent_hygiene_probe__').replace(/'/g, "''")}')
    if ($allPre.Count -gt 0) { $a += @('-ExcludePids', ($allPre -join ',')) }
    & '${PWSH_BIN}' @a
  `;
  const humanOut = execFileSync(PWSH_BIN, ['-NoProfile', '-Command', humanProbeCmd], {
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
  const runtimeLogicOut = execFileSync(PWSH_BIN, ['-NoProfile', '-Command', runtimeLogicCmd], {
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

// ============================================================================
// 7. Benchmark v2 物理像素校准舞台、真实格式配置与工作负载有效性契约防回退
// ============================================================================
test('9. Benchmark v2 契约：校准舞台锚点、零 1280x720 硬编码、全量 validityAssertions 与 MP4/GIF 真格式隔离', () => {
  for (const act of ['open_calibrated_stage', 'open_calibrated_image', 'drag_target_rect', 'scroll_stage_to_bottom']) {
    assert.ok(SUPPORTED_BENCHMARK_ACTIONS.has(act), `Rule-H4 白名单必须包含校准原语: ${act}`);
  }
  for (const k of ['pin_or_clipboard_image', 'clipboard_fullscreen', 'ocr_window_or_log', 'scroll_capture_output', 'recording_output']) {
    assert.ok(SUPPORTED_VALIDITY_ASSERTION_KINDS.has(k), `Rule-H4 必须登记有效性断言类型: ${k}`);
  }

  // 7.1 校准舞台 HTML（本地存在 assets_kit 时强校验）
  const stageHtmlPath = path.join(
    REPO_ROOT,
    'tests',
    'benchmark',
    'memory_bench',
    'assets_kit',
    '02_capture_scroll_rec',
    'capture_workload_stage.html'
  );
  if (fs.existsSync(stageHtmlPath)) {
    const html = fs.readFileSync(stageHtmlPath, 'utf8');
    assert.ok(html.includes('id="video-stage"'), 'capture_workload_stage.html 必须包含 id="video-stage"');
    assert.ok(html.includes('id="scroll-stage"'), 'capture_workload_stage.html 必须包含 id="scroll-stage"');
    assert.ok(html.includes('T3K_BENCH_STAGE'), 'capture_workload_stage.html 必须上报 T3K_BENCH_STAGE 标题遥测');
    assert.ok(html.includes('devicePixelRatio'), 'capture_workload_stage.html 必须基于 devicePixelRatio 校准物理像素');
    const emojiRx = /[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}]/u;
    assert.equal(emojiRx.test(html), false, 'capture_workload_stage.html 严禁包含 Unicode Emoji');
  }

  // 7.2 注册表结构、零硬编码 1280x720 拖拽、全量 validityAssertions 与真格式 Profile 校验
  const reg = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, 'tests', 'benchmark', 'scenarios_registry.json'), 'utf8')
  );
  const byId = new Map((reg.scenarios || []).map((s) => [s.id, s]));

  const resolveProfileConfig = (profileKey) => {
    const chain = [];
    const seen = new Set();
    let cur = profileKey;
    while (cur) {
      assert.equal(seen.has(cur), false, `Profile 循环继承: ${cur}`);
      seen.add(cur);
      const node = reg.profiles[cur];
      assert.ok(node, `Profile 不存在: ${cur}`);
      chain.unshift(node);
      cur = node.extends;
    }
    const merged = {};
    for (const n of chain) {
      if (n.configPatch && typeof n.configPatch === 'object') {
        for (const [k, v] of Object.entries(n.configPatch)) {
          if (v && typeof v === 'object' && !Array.isArray(v) && merged[k] && typeof merged[k] === 'object') {
            merged[k] = { ...merged[k], ...v };
          } else {
            merged[k] = v;
          }
        }
      }
    }
    return merged;
  };

  // 所有 1080p 场景严禁出现旧版 1280x720 (x1:160,y1:120,x2:1440,y2:840) 或 1400x780 硬编码 drag_client
  for (const sc of reg.scenarios || []) {
    const allSteps = [...(sc.setupSteps || []), ...(sc.steps || [])];
    for (const st of allSteps) {
      const isOld720pDrag =
        st.action === 'drag_client' &&
        st.x1 === 160 &&
        st.y1 === 120 &&
        st.x2 === 1440 &&
        st.y2 === 840;
      assert.equal(
        isOld720pDrag,
        false,
        `场景 ${sc.id} 严禁硬编码 1280x720 拖拽 (160,120)-(1440,840)，必须使用 drag_target_rect`
      );
    }
  }

  // 9 个核心工作负载场景必须全部定义 validityAssertions
  const requiredValidityIds = [
    'UC03',
    'UC04',
    'UC06',
    'UC06_DeepOcr',
    'UC07',
    'UC07_DeepOcr',
    'UC08',
    'UC09a',
    'UC09b',
  ];
  for (const id of requiredValidityIds) {
    const sc = byId.get(id);
    assert.ok(sc, `注册表缺失必需场景: ${id}`);
    assert.ok(
      sc.validityAssertions && typeof sc.validityAssertions === 'object',
      `场景 ${id} 必须定义 validityAssertions 硬门禁`
    );
    assert.ok(
      SUPPORTED_VALIDITY_ASSERTION_KINDS.has(sc.validityAssertions.kind),
      `场景 ${id}.validityAssertions.kind 非法: ${sc.validityAssertions.kind}`
    );
  }

  // UC03 / UC06 / UC06_DeepOcr / UC07 / UC07_DeepOcr 使用无边框 1:1 图像宿主 + drag_target_rect
  for (const id of ['UC03', 'UC06', 'UC06_DeepOcr', 'UC07', 'UC07_DeepOcr']) {
    const sc = byId.get(id);
    const allSteps = [...(sc.setupSteps || []), ...(sc.steps || [])];
    assert.ok(
      allSteps.some((s) => s.action === 'open_calibrated_image'),
      `场景 ${id} 必须使用 open_calibrated_image 无边框 1:1 图像宿主`
    );
    assert.ok(
      allSteps.some((s) => s.action === 'drag_target_rect'),
      `场景 ${id} 必须使用 drag_target_rect 零魔术坐标框选`
    );
  }

  // UC08 必须使用校准滚动舞台 + 触底滚动驱动
  const uc08 = byId.get('UC08');
  assert.ok(
    (uc08.setupSteps || []).some((s) => s.action === 'open_calibrated_stage' && s.mode === 'scroll'),
    'UC08 必须使用 open_calibrated_stage (mode=scroll)'
  );
  assert.ok(
    (uc08.steps || []).some((s) => s.action === 'scroll_stage_to_bottom'),
    'UC08 必须使用 scroll_stage_to_bottom 驱动滚动至 #20 底部'
  );
  assert.ok(uc08.validityAssertions.minHeight >= 4200, 'UC08 长截图最小高度断言必须 >= 4200px');

  // UC09a 必须使用 mp4_h264，UC09b 必须使用 gif
  const uc09a = byId.get('UC09a');
  const uc09b = byId.get('UC09b');
  const cfg09a = resolveProfileConfig(uc09a.profile);
  const cfg09b = resolveProfileConfig(uc09b.profile);
  assert.equal(cfg09a?.recording?.format, 'mp4_h264', 'UC09a Profile 必须显式配置 recording.format = "mp4_h264"');
  assert.equal(cfg09b?.recording?.format, 'gif', 'UC09b Profile 必须显式配置 recording.format = "gif"');
  assert.equal(uc09a.validityAssertions.expectedExtension, '.mp4');
  assert.equal(uc09b.validityAssertions.expectedExtension, '.gif');

  // 7.3 Rule-H4 必须拦截非法 validityAssertions.kind
  const tmp = makeTempDir('h4_validity');
  try {
    writeFile(
      path.join(tmp, 'tests', 'benchmark', 'scenarios_registry.json'),
      JSON.stringify({
        $schemaVersion: 1,
        defaults: {
          leakSlope: {
            warmupIterations: 1,
            measuredIterations: 3,
            maxHandlesPerIter: 2,
            maxEventHandlesPerIter: 1,
            maxGdiPerIter: 0.5,
            maxUserPerIter: 0.5,
          },
        },
        profiles: { p1: { label: 'P1' } },
        scenarios: [
          {
            id: 'BAD_VA',
            scenarioName: 'Bad Validity',
            measureMode: 'Phase',
            profile: 'p1',
            steps: [{ action: 'sleep', ms: 10 }],
            validityAssertions: { kind: 'bogus_kind' },
          },
        ],
      })
    );
    const badVaRes = validateBenchmarkRegistry(tmp, { requireRegistry: true });
    assert.ok(badVaRes.errors.some((e) => e.includes('validityAssertions.kind')));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('10. Benchmark v2 纯函数自检：PNG/GIF/MP4 二进制元数据与舞台标题遥测无头解析校验', () => {
  const tmp = makeTempDir('bench_media_meta');
  try {
    // 1. 构造最小合法 PNG IHDR (1920x1080)
    const pngPath = path.join(tmp, 'sample.png');
    const pngBuf = Buffer.alloc(24);
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(pngBuf, 0);
    pngBuf.writeUInt32BE(13, 8);
    pngBuf.write('IHDR', 12, 'ascii');
    pngBuf.writeUInt32BE(1920, 16);
    pngBuf.writeUInt32BE(1080, 20);
    fs.writeFileSync(pngPath, pngBuf);

    // 2. 构造最小合法 GIF89a (1920x1080)
    const gifPath = path.join(tmp, 'sample.gif');
    const gifBuf = Buffer.alloc(10);
    gifBuf.write('GIF89a', 0, 'ascii');
    gifBuf.writeUInt16LE(1920, 6);
    gifBuf.writeUInt16LE(1080, 8);
    fs.writeFileSync(gifPath, gifBuf);

    // 3. 构造最小合法 MP4 ISO-BMFF (ftyp + moov { mvhd(timescale=1000,dur=15200) + trak { tkhd(1920x1080) } })
    const makeBox = (type, payload) => {
      const b = Buffer.alloc(8 + payload.length);
      b.writeUInt32BE(b.length, 0);
      b.write(type, 4, 'ascii');
      payload.copy(b, 8);
      return b;
    };
    const ftyp = makeBox('ftyp', Buffer.from('isom\x00\x00\x02\x00isommp41', 'binary'));
    const mvhdPay = Buffer.alloc(100);
    mvhdPay.writeUInt32BE(1000, 12); // timescale
    mvhdPay.writeUInt32BE(15200, 16); // duration -> 15.2s
    const mvhd = makeBox('mvhd', mvhdPay);

    const tkhdPay = Buffer.alloc(84);
    tkhdPay.writeUInt32BE(1920 * 65536, 76); // fixed 16.16 width
    tkhdPay.writeUInt32BE(1080 * 65536, 80); // fixed 16.16 height
    const tkhd = makeBox('tkhd', tkhdPay);
    const trak = makeBox('trak', tkhd);
    const moov = makeBox('moov', Buffer.concat([mvhd, trak]));

    const mp4Path = path.join(tmp, 'sample.mp4');
    fs.writeFileSync(mp4Path, Buffer.concat([ftyp, moov]));

    // 4. 构造非法文件验证 fail-closed
    const badPath = path.join(tmp, 'bad.gif');
    fs.writeFileSync(badPath, Buffer.from('NOT_A_GIF_HEADER'));

    const scriptPath = path.join(REPO_ROOT, 'scripts', 'benchmark_auto.ps1');
    const probeCmd = `
      $ErrorActionPreference = 'Stop'
      $src = [System.IO.File]::ReadAllText('${scriptPath.replace(/'/g, "''")}')
      $ast = [System.Management.Automation.Language.Parser]::ParseInput($src, [ref]$null, [ref]$null)
      $want = @('Parse-BenchStageTitle','Read-BigEndianUInt32','Read-BigEndianUInt64','Read-PngDimensions','Read-GifDimensions','Read-Mp4MetadataFromBoxes')
      foreach ($fn in $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $want -contains $n.Name }, $true)) {
        Invoke-Expression $fn.Extent.Text
      }
      $res = [PSCustomObject]@{
        png   = Read-PngDimensions -Path '${pngPath.replace(/'/g, "''")}'
        gif   = Read-GifDimensions -Path '${gifPath.replace(/'/g, "''")}'
        mp4   = Read-Mp4MetadataFromBoxes -Path '${mp4Path.replace(/'/g, "''")}'
        bad   = Read-GifDimensions -Path '${badPath.replace(/'/g, "''")}'
        title = Parse-BenchStageTitle -Title 'T3K_BENCH_STAGE|mode=scroll|dpr=1.500|rect=0,0,1280,1392|scrollY=4800|maxScrollY=4800|atBottom=1|frame=99|token=t9 - Microsoft Edge'
      }
      $res | ConvertTo-Json -Depth 6 -Compress
    `;
    const out = execFileSync(PWSH_BIN, ['-NoProfile', '-Command', probeCmd], {
      encoding: 'utf8',
      windowsHide: true,
    });
    const parsed = JSON.parse(out);
    assert.equal(parsed.png.ok, true);
    assert.equal(parsed.png.width, 1920);
    assert.equal(parsed.png.height, 1080);

    assert.equal(parsed.gif.ok, true);
    assert.equal(parsed.gif.width, 1920);
    assert.equal(parsed.gif.height, 1080);
    assert.equal(parsed.gif.version, 'GIF89a');

    assert.equal(parsed.mp4.ok, true);
    assert.equal(parsed.mp4.width, 1920);
    assert.equal(parsed.mp4.height, 1080);
    assert.ok(Math.abs(parsed.mp4.durationSec - 15.2) < 0.01);

    assert.equal(parsed.bad.ok, false, '非法 GIF 文件头必须返回 ok=false');

    assert.equal(parsed.title.mode, 'scroll');
    assert.equal(parsed.title.rect.Width, 1280);
    assert.equal(parsed.title.rect.Height, 1392);
    assert.equal(parsed.title.atBottom, true);
    assert.equal(parsed.title.token, 't9');
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
