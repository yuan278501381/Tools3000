/**
 * discovery.mjs — 面向未来增删功能的零配置多语言自发现与编译期 TIA 依赖图引擎
 *
 * 设计哲学 (Zero-Drift Auto-Discovery + Fail-Closed):
 *   1. C++: 读取 CMake 自动生成的 build/tools3000_test_registry.json + CMake File API
 *      (codemodel-v2) + MSVC MSBuild 真实的 CL.read.1.tlog / link.read.1.tlog，
 *      自动获得编译器精确级文件依赖图；.tlog 不存在时自动安全回退到目录保守闭包；
 *   2. Rust: 自动递归发现 src/**\/Cargo.toml 所有 crate（含本地 path 依赖传递），
 *      增删 crate 零脚本改动；
 *   3. Static Gates: 自动发现 scripts/gates/check-*.mjs 所有静态门禁，按各自监听域分片算指纹，
 *      未登记的新增静态门禁自动保守全仓纳管；
 *   4. E2E: 自动扫描 scripts/ 中含 `# @t3k-e2e-id:` 声明头的脚本，随脚本增删自动纳管；
 *   5. Fail-Closed 守卫: 检测 Git 变更中未归属任何单元的受控源码，强制触发保守重跑。
 */

import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import {
  GLOBAL_CPP_ROOT_FILES,
  IGNORED_DIR_NAMES,
  NON_CODE_DOC_PATTERNS,
  RESOURCE_POOL,
  TEST_TIER,
} from './constants.mjs';
import { isVersionOnlyIgnoredPath, toPosixRel, walkFiles } from './fingerprint.mjs';

const CPP_SOURCE_EXTS = new Set(['.cpp', '.cc', '.cxx', '.c', '.h', '.hpp', '.hxx', '.inc', '.inl', '.in', '.rc']);
const RUST_SOURCE_EXTS = new Set(['.rs', '.toml', '.lock', '.slint', '.svg']);

/**
 * 智能解码 MSBuild .tlog（Windows 下通常为 UTF-16LE 带 BOM，也兼容 UTF-8）
 */
export function readTextSmartEncoding(filePath) {
  const buf = fs.readFileSync(filePath);
  if (buf.length >= 2 && buf[0] === 0xff && buf[1] === 0xfe) {
    return buf.subarray(2).toString('utf16le');
  }
  if (buf.length >= 2 && buf[0] === 0xfe && buf[1] === 0xff) {
    // UTF-16BE -> swap bytes
    const swapped = Buffer.allocUnsafe(buf.length - 2);
    for (let i = 2; i + 1 < buf.length; i += 2) {
      swapped[i - 2] = buf[i + 1];
      swapped[i - 1] = buf[i];
    }
    return swapped.toString('utf16le');
  }
  if (buf.length >= 3 && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf) {
    return buf.subarray(3).toString('utf8');
  }
  return buf.toString('utf8');
}

/**
 * 构建仓库小写路径 -> 真实路径索引，将 MSBuild .tlog 中的全大写路径还原为精确磁盘路径
 */
function buildRepoCaseMap(projectRoot) {
  const caseMap = new Map();
  const rootDirs = ['src', 'tests', 'resources', 'scripts', 'i18n', 'packaging'];
  for (const sub of rootDirs) {
    const absSub = path.join(projectRoot, sub);
    if (!fs.existsSync(absSub)) continue;
    for (const f of walkFiles(absSub)) {
      caseMap.set(f.toLowerCase(), f);
    }
  }
  for (const rootFile of ['CMakeLists.txt', 'vcpkg.json', 'VERSION', 'Cargo.toml', 'Cargo.lock']) {
    const abs = path.join(projectRoot, rootFile);
    if (fs.existsSync(abs)) caseMap.set(abs.toLowerCase(), abs);
  }
  const rootCargoCfg = path.join(projectRoot, '.cargo', 'config.toml');
  if (fs.existsSync(rootCargoCfg)) caseMap.set(rootCargoCfg.toLowerCase(), rootCargoCfg);
  return caseMap;
}

/**
 * 解析指定 CMake Target 目录下 MSBuild 产出的真实 .tlog 读取文件依赖集合
 * @returns {{ files: string[], hasTlog: boolean }}
 */
export function parseTargetTlogInputs(projectRoot, buildDir, config, targetName, caseMap) {
  const tlogDir = path.join(buildDir, `${targetName}.dir`, config, `${targetName}.tlog`);
  if (!fs.existsSync(tlogDir)) {
    return { files: [], hasTlog: false };
  }

  let tlogFiles;
  try {
    tlogFiles = fs.readdirSync(tlogDir).filter((f) =>
      /^(cl|link|lib)\.read\.\d+\.tlog$/i.test(f)
    );
  } catch {
    return { files: [], hasTlog: false };
  }

  if (tlogFiles.length === 0) {
    return { files: [], hasTlog: false };
  }

  const rootLower = path.resolve(projectRoot).toLowerCase().replace(/[\\/]+$/, '') + path.sep;
  const buildLower = path.resolve(buildDir).toLowerCase().replace(/[\\/]+$/, '') + path.sep;
  const vcpkgLower = path.resolve(projectRoot, 'vcpkg_installed').toLowerCase() + path.sep;
  const found = new Set();

  for (const tf of tlogFiles) {
    let text;
    try {
      text = readTextSmartEncoding(path.join(tlogDir, tf));
    } catch {
      continue;
    }
    const lines = text.split(/\r?\n/);
    for (let rawLine of lines) {
      rawLine = rawLine.trim();
      if (!rawLine || rawLine.startsWith('#')) continue;
      if (rawLine.startsWith('^')) {
        // ^ 行可能包含以 | 分隔的多个编译输入文件
        const parts = rawLine.slice(1).split('|');
        for (const p of parts) {
          const norm = p.trim().replace(/\//g, path.sep);
          const lower = norm.toLowerCase();
          if (lower.startsWith(rootLower) && !lower.startsWith(buildLower) && !lower.startsWith(vcpkgLower)) {
            const canonical = caseMap.get(lower);
            if (canonical) found.add(canonical);
          }
        }
        continue;
      }
      const norm = rawLine.replace(/\//g, path.sep);
      const lower = norm.toLowerCase();
      if (lower.startsWith(rootLower) && !lower.startsWith(buildLower) && !lower.startsWith(vcpkgLower)) {
        const canonical = caseMap.get(lower);
        if (canonical) found.add(canonical);
      }
    }
  }

  return { files: [...found], hasTlog: found.size > 0 };
}

/**
 * 读取 CMake File API (codemodel-v2) 提取真实 Target 依赖拓扑图（若可用）
 */
export function readCmakeFileApiGraph(buildDir) {
  const replyDir = path.join(buildDir, '.cmake', 'api', 'v1', 'reply');
  if (!fs.existsSync(replyDir)) return null;

  try {
    const indices = fs.readdirSync(replyDir)
      .filter((f) => f.startsWith('index-') && f.endsWith('.json'))
      .sort()
      .reverse();
    if (indices.length === 0) return null;

    const indexJson = JSON.parse(fs.readFileSync(path.join(replyDir, indices[0]), 'utf8'));
    const codemodelRef = indexJson?.objects?.find((o) => o.kind === 'codemodel');
    if (!codemodelRef?.jsonFile) return null;

    const codemodel = JSON.parse(fs.readFileSync(path.join(replyDir, codemodelRef.jsonFile), 'utf8'));
    const cfg = codemodel?.configurations?.find((c) => c.name === 'Release') || codemodel?.configurations?.[0];
    if (!cfg || !Array.isArray(cfg.targets)) return null;

    const idToName = new Map();
    const targetInfos = new Map();

    for (const tRef of cfg.targets) {
      const tPath = path.join(replyDir, tRef.jsonFile);
      if (!fs.existsSync(tPath)) continue;
      const tJson = JSON.parse(fs.readFileSync(tPath, 'utf8'));
      idToName.set(tJson.id, tJson.name);
      targetInfos.set(tJson.name, tJson);
    }

    const graph = new Map();
    for (const [name, tJson] of targetInfos.entries()) {
      const deps = [];
      for (const d of tJson.dependencies || []) {
        const depName = idToName.get(d.id);
        if (depName) deps.push(depName);
      }
      const sources = (tJson.sources || []).map((s) => s.path).filter(Boolean);
      graph.set(name, { name, type: tJson.type, deps, sources });
    }
    return graph;
  } catch {
    return null;
  }
}

/**
 * 确保 CMake File API query 哨兵存在，下次 cmake configure 将自动生成 codemodel-v2
 */
export function ensureCmakeFileApiQuery(buildDir) {
  try {
    const queryDir = path.join(buildDir, '.cmake', 'api', 'v1', 'query', 'client-tools3000');
    fs.mkdirSync(queryDir, { recursive: true });
    const qFile = path.join(queryDir, 'codemodel-v2');
    if (!fs.existsSync(qFile)) {
      fs.writeFileSync(qFile, '', 'utf8');
    }
  } catch {
    // 忽略只读构建目录异常
  }
}

function collectTransitiveDeps(targetName, depMap, visited = new Set()) {
  if (visited.has(targetName)) return visited;
  visited.add(targetName);
  const direct = depMap.get(targetName) || [];
  for (const d of direct) {
    collectTransitiveDeps(d, depMap, visited);
  }
  return visited;
}

function expandDirList(projectRoot, relEntries, extensions = null) {
  const out = [];
  for (const rel of relEntries || []) {
    if (!rel) continue;
    const abs = path.resolve(projectRoot, rel);
    if (!fs.existsSync(abs)) continue;
    const st = fs.statSync(abs);
    if (st.isFile()) {
      out.push(abs);
    } else if (st.isDirectory()) {
      out.push(...walkFiles(abs, { extensions }));
    }
  }
  return out;
}

/**
 * 1. 自发现原生 C++ 领域单元测试套件
 */
export function discoverCppUnits(projectRoot, { arch = 'x64', config = 'Release' } = {}, caseMap) {
  const buildDirName = arch === 'x64' ? 'build' : `build-${arch}`;
  const buildDir = path.join(projectRoot, buildDirName);
  ensureCmakeFileApiQuery(buildDir);

  const registryPath = path.join(buildDir, 'tools3000_test_registry.json');
  const fileApiGraph = readCmakeFileApiGraph(buildDir);

  // 构建目标依赖邻接表（CMake File API 优先，并结合 registry 声明）
  const depMap = new Map();
  if (fileApiGraph) {
    for (const [tName, info] of fileApiGraph.entries()) {
      depMap.set(tName, info.deps);
    }
  }

  const rootFiles = GLOBAL_CPP_ROOT_FILES
    .map((r) => path.join(projectRoot, r))
    .filter((p) => fs.existsSync(p));

  const units = [];

  if (fs.existsSync(registryPath)) {
    let registry;
    try {
      registry = JSON.parse(fs.readFileSync(registryPath, 'utf8'));
    } catch {
      registry = null;
    }

    if (registry && Array.isArray(registry.suites) && registry.suites.length > 0) {
      for (const s of registry.suites) {
        const targetName = s.target;
        const binDir = path.join(buildDir, 'bin', config);
        const exeCandidates = [
          path.join(binDir, `${targetName}.exe`),
          path.join(buildDir, 'bin', `${targetName}.exe`),
        ];
        const exePath = exeCandidates.find((p) => fs.existsSync(p)) || exeCandidates[0];

        // 合并 CMake 声明依赖与 File API 传递依赖
        const declaredDeps = Array.isArray(s.cmakeDeps) ? s.cmakeDeps : [];
        const mergedDeps = new Set([...(depMap.get(targetName) || []), ...declaredDeps]);
        depMap.set(targetName, [...mergedDeps]);
        const allTargets = collectTransitiveDeps(targetName, depMap);

        // 1) 优先采集编译器真实 .tlog 读取集合（100% 精确头文件与源码级真值）
        const tlogInputs = new Set();
        let tlogHitTargets = 0;
        for (const t of allTargets) {
          const parsed = parseTargetTlogInputs(projectRoot, buildDir, config, t, caseMap);
          if (parsed.hasTlog) {
            tlogHitTargets++;
            for (const f of parsed.files) tlogInputs.add(f);
          }
        }

        // 2) 并入 CMake 声明的 ownedDirs / testSources / fixtureDirs（确保新增尚未重编的新文件立即可感知！）
        const declaredInputs = expandDirList(projectRoot, [
          ...(s.ownedDirs || []),
          ...(s.testSources || []),
          ...(s.fixtureDirs || []),
          'tests/unit/test_harness_main.cpp',
          'tests/unit/test_harness_hooks.h',
          'tests/unit/test_uia_helpers.h',
        ], CPP_SOURCE_EXTS);

        // 若未命中任何 .tlog（例如首次冷编前），自动启用保守回退（纳入 fallbackDirs + src/core + src/common）
        let tlogMode = 'compiler-tlog';
        const conservativeExtras = [];
        if (tlogHitTargets === 0) {
          tlogMode = 'conservative-dir-fallback';
          conservativeExtras.push(
            ...expandDirList(projectRoot, [
              ...(s.fallbackDirs || []),
              'src/core',
              'src/common',
              'resources/locales',
            ])
          );
        }

        // 若依赖 Rust 静态库，自动纳入对应 Rust 源码
        if (allTargets.has('tools3000_content_rs_target') || declaredDeps.includes('service_objects')) {
          conservativeExtras.push(...expandDirList(projectRoot, ['src/service/rust_content'], RUST_SOURCE_EXTS));
        }
        if (allTargets.has('tools3000_clipboard_rs_target') || declaredDeps.includes('ui_objects')) {
          conservativeExtras.push(...expandDirList(projectRoot, ['src/clipboard/rust_clipboard'], RUST_SOURCE_EXTS));
        }
        if (allTargets.has('tools3000_kbd_remap_rs_target') || declaredDeps.includes('ui_objects')) {
          conservativeExtras.push(...expandDirList(projectRoot, ['src/keyboard_remapper/rust_engine'], RUST_SOURCE_EXTS));
        }

        const inputFiles = [...new Set([...rootFiles, ...tlogInputs, ...declaredInputs, ...conservativeExtras])];

        const pool = s.resourcePool || (
          s.tier === TEST_TIER.HEAVY
            ? RESOURCE_POOL.OCR_HEAVY
            : s.desktopExclusive
              ? RESOURCE_POOL.DESKTOP_EXCLUSIVE
              : RESOURCE_POOL.CPU_PARALLEL
        );

        units.push({
          id: `cpp:${s.domain}`,
          kind: 'cpp',
          domain: s.domain,
          targetName,
          exePath,
          tier: s.tier || TEST_TIER.STANDARD,
          resourcePool: pool,
          desktopExclusive: Boolean(s.desktopExclusive),
          usesOcrModels: Boolean(s.usesOcrModels || s.tier === TEST_TIER.HEAVY),
          versionSensitive: Boolean(s.versionSensitive),
          tlogMode,
          cmakeTargets: [...allTargets],
          inputFiles,
        });
      }
      return units;
    }
  }

  // 向后兼容回退：如果尚未重新配置 CMake，平滑发现传统单体 Tools3000Tests.exe
  const legacyExeCandidates = [
    path.join(buildDir, 'bin', config, 'Tools3000Tests.exe'),
    path.join(buildDir, 'bin', 'Tools3000Tests.exe'),
  ];
  const legacyExe = legacyExeCandidates.find((p) => fs.existsSync(p));
  if (legacyExe) {
    const allCpp = [
      ...rootFiles,
      ...walkFiles(path.join(projectRoot, 'src'), { extensions: CPP_SOURCE_EXTS }),
      ...walkFiles(path.join(projectRoot, 'tests', 'unit'), { extensions: CPP_SOURCE_EXTS }),
    ];
    units.push({
      id: 'cpp:monolith-legacy',
      kind: 'cpp',
      domain: 'monolith-legacy',
      targetName: 'Tools3000Tests',
      exePath: legacyExe,
      tier: TEST_TIER.HEAVY,
      resourcePool: RESOURCE_POOL.DESKTOP_EXCLUSIVE,
      desktopExclusive: true,
      usesOcrModels: true,
      versionSensitive: false,
      tlogMode: 'legacy-monolith',
      cmakeTargets: ['Tools3000Tests'],
      inputFiles: allCpp,
    });
  }

  return units;
}

/**
 * 2. 自发现全部 Rust Crate（递归扫描 src/**\/Cargo.toml，0 硬编码）
 */
export function discoverRustUnits(projectRoot) {
  const srcDir = path.join(projectRoot, 'src');
  if (!fs.existsSync(srcDir)) return [];

  const workspaceRootInputs = [
    path.join(projectRoot, 'Cargo.toml'),
    path.join(projectRoot, 'Cargo.lock'),
    path.join(projectRoot, '.cargo', 'config.toml'),
  ].filter((p) => fs.existsSync(p));

  const cargoTomls = walkFiles(srcDir, { extensions: new Set(['.toml']) })
    .filter((f) => path.basename(f).toLowerCase() === 'cargo.toml')
    .sort();

  const units = [];
  for (const tomlPath of cargoTomls) {
    const crateDir = path.dirname(tomlPath);
    const relCrateDir = toPosixRel(projectRoot, crateDir);
    const rawToml = fs.readFileSync(tomlPath, 'utf8');
    // 跳过纯虚拟 [workspace] 清单，只纳管真实带 [package] 的成员 crate
    if (!/^\[package\]/m.test(rawToml)) continue;
    const nameMatch = rawToml.match(/^\[package\][^\[]*?^name\s*=\s*"([^"]+)"/ms);
    const crateName = nameMatch ? nameMatch[1] : path.basename(crateDir);

    // 自动探测本地 path 依赖（防止跨 crate 依赖变更漏测）
    const extraPathInputs = [];
    for (const pm of rawToml.matchAll(/path\s*=\s*"([^"]+)"/g)) {
      const depAbs = path.resolve(crateDir, pm[1]);
      if (fs.existsSync(depAbs)) {
        extraPathInputs.push(...walkFiles(depAbs, { extensions: RUST_SOURCE_EXTS }));
      }
    }

    // 若 build.rs 编译期读取共享多语言字典 (i18n/locales)，将其纳入输入集合
    const buildRsPath = path.join(crateDir, 'build.rs');
    if (fs.existsSync(buildRsPath)) {
      const buildRsRaw = fs.readFileSync(buildRsPath, 'utf8');
      if (buildRsRaw.includes('i18n') && buildRsRaw.includes('locales')) {
        const sharedLocalesDir = path.join(projectRoot, 'i18n', 'locales');
        if (fs.existsSync(sharedLocalesDir)) {
          extraPathInputs.push(...walkFiles(sharedLocalesDir, { extensions: new Set(['.json']) }));
        }
      }
    }

    const ownFiles = walkFiles(crateDir, { extensions: RUST_SOURCE_EXTS });
    const inputFiles = [...new Set([...workspaceRootInputs, ...ownFiles, ...extraPathInputs])];

    // 判断是否为需要产出独立可执行文件或动态库的产物 crate
    const hasBinMain =
      fs.existsSync(path.join(crateDir, 'src', 'main.rs')) ||
      /\[\[bin\]\]/.test(rawToml) ||
      /crate-type\s*=\s*\[[^\]]*"cdylib"/.test(rawToml);

    units.push({
      id: `rust:${crateName}`,
      kind: 'rust',
      crateName,
      crateDir,
      relCrateDir,
      hasBinMain,
      tier: TEST_TIER.FAST,
      resourcePool: RESOURCE_POOL.CPU_PARALLEL,
      versionSensitive: false,
      inputFiles,
    });
  }
  return units;
}

/**
 * 3. 自发现仓库级静态质量门禁（扫描 scripts/gates/check-*.mjs，按监听域分片缓存）
 */
export function discoverStaticGateUnits(projectRoot) {
  const gatesDir = path.join(projectRoot, 'scripts', 'gates');
  if (!fs.existsSync(gatesDir)) return [];

  const cppSourceFiles = walkFiles(path.join(projectRoot, 'src'), { extensions: CPP_SOURCE_EXTS });
  const rustSourceFiles = walkFiles(path.join(projectRoot, 'src'), { extensions: RUST_SOURCE_EXTS });
  const localeResourceFiles = walkFiles(path.join(projectRoot, 'resources', 'locales'));
  const i18nFiles = walkFiles(path.join(projectRoot, 'i18n'));

  // 为已知门禁赋予精准最小输入域；
  // 未来新增任何 check-*.{js,mjs} 未登记在此表时，自动保守绑定 src + i18n（Fail-Closed）！
  const gateInputMap = {
    'check-i18n.mjs': () => [...i18nFiles, ...rustSourceFiles],
    'check-native-i18n.mjs': () => [
      ...cppSourceFiles,
      ...localeResourceFiles,
      ...walkFiles(path.join(projectRoot, 'src', 'core', 'i18n')),
      ...i18nFiles,
    ],
    'check-logger.mjs': () => [...cppSourceFiles, ...rustSourceFiles],
    'check-trim-workingset.mjs': () => [...cppSourceFiles],
    'check-dpi-scale-ssot.mjs': () => [...cppSourceFiles],
    'check-path-encoding.mjs': () => [...cppSourceFiles, ...rustSourceFiles],
    'check-module-insights-sync.mjs': () => [...cppSourceFiles, ...rustSourceFiles],
    'check-resilience.mjs': () => [...cppSourceFiles, ...rustSourceFiles],
    'check-compat-invariants.mjs': () => [...cppSourceFiles, ...rustSourceFiles],
    'check-resource-hygiene.mjs': () => [
      ...cppSourceFiles,
      ...rustSourceFiles,
      path.join(projectRoot, 'tests', 'benchmark', 'scenarios_registry.json'),
      path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'measure_memory.ps1'),
      path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'results', 'RAW_ENVIRONMENT_AND_VERSIONS.json'),
      path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'results', 'benchmark_records.csv'),
      path.join(projectRoot, 'scripts', 'benchmark_auto.ps1'),
    ].filter((p) => fs.existsSync(p)),
    'check-portable-paths.mjs': () => [...cppSourceFiles, ...rustSourceFiles],
    'check-settings-contract.mjs': () => [
      path.join(projectRoot, 'src', 'ui_shared', 'settings_model', 'src', 'schema.rs'),
      path.join(projectRoot, 'src', 'core', 'config', 'ConfigDomainSyncBridge.cpp'),
      path.join(projectRoot, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_domain_sync.rs'),
      ...walkFiles(path.join(projectRoot, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_view'), { extensions: RUST_SOURCE_EXTS }),
      ...cppSourceFiles,
      ...rustSourceFiles,
    ].filter((p) => fs.existsSync(p)),
    'check-asset-boundaries.mjs': () => [
      path.join(projectRoot, 'README.md'),
      path.join(projectRoot, '.github', 'workflows', 'pages.yml'),
      ...walkFiles(path.join(projectRoot, 'docs')),
      ...walkFiles(path.join(projectRoot, 'resources')),
      ...walkFiles(path.join(projectRoot, 'tests', 'fixtures')),
    ].filter((p) => fs.existsSync(p)),
  };

  const gateScripts = fs.readdirSync(gatesDir)
    .filter((f) => /^check-.*\.(js|mjs)$/i.test(f))
    .sort();

  const units = [];
  for (const scriptName of gateScripts) {
    const scriptAbs = path.join(gatesDir, scriptName);
    const resolver = gateInputMap[scriptName];
    const scopedInputs = resolver ? resolver() : [...cppSourceFiles, ...rustSourceFiles, ...i18nFiles];
    const gateId = scriptName.replace(/^check-/, '').replace(/\.(js|mjs)$/i, '');
    units.push({
      id: `gate:${gateId}`,
      kind: 'static-gate',
      scriptName,
      scriptAbs,
      cwd: projectRoot,
      tier: TEST_TIER.FAST,
      resourcePool: RESOURCE_POOL.CPU_PARALLEL,
      versionSensitive: false,
      inputFiles: [...new Set([scriptAbs, ...scopedInputs])],
    });
  }

  return units;
}

/**
 * 解析 E2E PowerShell 脚本头部声明元数据 (# @t3k-e2e-*)
 */
export function parseE2eHeaderMetadata(scriptPath) {
  let content;
  try {
    content = fs.readFileSync(scriptPath, 'utf8');
  } catch {
    return null;
  }
  const headLines = content.split(/\r?\n/).slice(0, 50);
  const meta = {};
  for (const line of headLines) {
    const m = line.match(/^\s*#\s*@t3k-e2e-([a-z0-9-]+)\s*:\s*(.+?)\s*$/i);
    if (m) {
      meta[m[1].toLowerCase()] = m[2].trim();
    }
  }
  if (!meta.id) return null;
  const session = (meta.session || 'isolated').toLowerCase();
  const configProfile = (meta.profile || meta.session || 'default').toLowerCase();
  return {
    id: meta.id,
    session,
    configProfile,
    tier: meta.tier || 'release',
    order: Number.isFinite(Number(meta.order)) ? Number(meta.order) : 100,
    depends: meta.depends ? meta.depends.split(',').map((s) => s.trim()).filter(Boolean) : [],
    paths: meta.paths ? meta.paths.split(',').map((s) => s.trim()).filter(Boolean) : [],
    desktop: (meta.desktop || 'exclusive').toLowerCase(),
    argsTemplate: meta.args || '-ExePath {EXE}',
    description: meta.desc || meta.id,
  };
}

/**
 * 4. 自发现 E2E 脚本（扫描 scripts/、scripts/e2e/ 以及递归扫描 scripts/e2e/specs/ 下含 `# @t3k-e2e-id:` 的脚本）
 */
export function discoverE2eUnits(projectRoot, { arch = 'x64', config = 'Release' } = {}, caseMap) {
  const buildDirName = arch === 'x64' ? 'build' : `build-${arch}`;
  const buildDir = path.join(projectRoot, buildDirName);
  const fileApiGraph = readCmakeFileApiGraph(buildDir);

  const depMap = new Map();
  if (fileApiGraph) {
    for (const [tName, info] of fileApiGraph.entries()) {
      depMap.set(tName, info.deps);
    }
  }

  const candidateDirs = [
    path.join(projectRoot, 'scripts'),
    path.join(projectRoot, 'scripts', 'e2e'),
  ];
  const ps1Set = new Set();
  for (const dir of candidateDirs) {
    if (!fs.existsSync(dir)) continue;
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      if (entry.isFile() && entry.name.toLowerCase().endsWith('.ps1')) {
        ps1Set.add(path.resolve(dir, entry.name));
      }
    }
  }

  const specsDir = path.join(projectRoot, 'scripts', 'e2e', 'specs');
  if (fs.existsSync(specsDir)) {
    for (const f of walkFiles(specsDir, { extensions: new Set(['.ps1']) })) {
      ps1Set.add(path.resolve(f));
    }
  }

  const ps1Files = [...ps1Set].sort();

  const rootFiles = GLOBAL_CPP_ROOT_FILES
    .map((r) => path.join(projectRoot, r))
    .filter((p) => fs.existsSync(p));
  const hygieneAuditHelper = path.join(projectRoot, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1');
  const sharedHarnessFiles = [
    path.join(projectRoot, 'scripts', 'e2e', 'harness', 'T3kE2EHarness.psm1'),
    path.join(projectRoot, 'scripts', 'e2e', 'harness', 'Run-T3kE2ESession.ps1'),
  ];

  const units = [];
  const seenE2eIds = new Map();
  for (const scriptAbs of ps1Files) {
    const meta = parseE2eHeaderMetadata(scriptAbs);
    if (!meta) continue;

    const existingOwner = seenE2eIds.get(meta.id);
    if (existingOwner) {
      throw new Error(
        `[ERROR] [CAT-TIA] 检测到重复的 @t3k-e2e-id "${meta.id}": ` +
        `${toPosixRel(projectRoot, existingOwner)} 与 ${toPosixRel(projectRoot, scriptAbs)}`
      );
    }
    seenE2eIds.set(meta.id, scriptAbs);

    const inputSet = new Set([scriptAbs, ...rootFiles]);
    if (fs.existsSync(hygieneAuditHelper)) {
      inputSet.add(hygieneAuditHelper);
    }
    if (meta.session !== 'isolated') {
      for (const hf of sharedHarnessFiles) {
        inputSet.add(hf);
      }
    }

    // 根据 @t3k-e2e-depends 自动收集目标 .tlog 与对应源码
    for (const dep of meta.depends) {
      if (dep.toLowerCase() === 'ui' || dep.toLowerCase() === 'gpui') {
        for (const f of expandDirList(projectRoot, ['src/ui_gpui', 'src/ui_shared', 'i18n'])) {
          inputSet.add(f);
        }
        continue;
      }
      const transitive = collectTransitiveDeps(dep, depMap);
      let anyTlog = false;
      for (const t of transitive) {
        const parsed = parseTargetTlogInputs(projectRoot, buildDir, config, t, caseMap);
        if (parsed.hasTlog) {
          anyTlog = true;
          for (const f of parsed.files) inputSet.add(f);
        }
      }
      if (!anyTlog) {
        // 安全回退：映射到对应逻辑目录
        const dirGuess = {
          Tools3000: ['src/main.cpp', 'src/host', 'src/ui', 'src/tray', 'src/core', 'src/clipboard', 'src/keyboard_remapper', 'src/text_expander'],
          Tools3000_GpuiHost: ['src/ui_gpui', 'src/ui_shared', 'i18n'],
          Tools3000Core: ['src/core', 'src/common'],
          Tools3000_Service: ['src/service'],
          Plugin_Capture: ['src/capture', 'src/ocr'],
          Plugin_Gesture: ['src/gesture'],
          Plugin_Keycast: ['src/keycast'],
          Plugin_Search: ['src/search'],
          Plugin_DialogEnhancer: ['src/dialog'],
        }[dep];
        if (dirGuess) {
          for (const f of expandDirList(projectRoot, dirGuess)) inputSet.add(f);
        }
      }
    }

    // 合并 @t3k-e2e-paths 显式路径（支持通配目录前缀）
    for (const p of meta.paths) {
      const cleaned = p.replace(/\/\*\*$/, '').replace(/\/\*$/, '');
      for (const f of expandDirList(projectRoot, [cleaned])) {
        inputSet.add(f);
      }
    }

    units.push({
      id: `e2e:${meta.id}`,
      kind: 'e2e',
      e2eId: meta.id,
      e2eSession: meta.session,
      e2eProfile: meta.configProfile,
      scriptAbs,
      description: meta.description,
      e2eTier: meta.tier,
      order: meta.order,
      argsTemplate: meta.argsTemplate,
      tier: TEST_TIER.E2E,
      resourcePool: meta.desktop === 'parallel' ? RESOURCE_POOL.CPU_PARALLEL : RESOURCE_POOL.DESKTOP_EXCLUSIVE,
      versionSensitive: false,
      inputFiles: [...inputSet],
    });
  }

  units.sort((a, b) => a.order - b.order || a.id.localeCompare(b.id));
  return units;
}

/**
 * 获取当前 Git 变更文件列表（相对于 baseRef + 工作区已暂存/未暂存/未跟踪文件）
 */
export function getGitChangedFiles(projectRoot, { baseRef = '' } = {}) {
  const changed = new Set();
  const runGit = (args) => {
    try {
      return execFileSync('git', args, {
        cwd: projectRoot,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'ignore'],
        windowsHide: true,
      });
    } catch {
      return '';
    }
  };

  if (baseRef) {
    const diffOut = runGit(['diff', '--name-only', `${baseRef}...HEAD`]);
    for (const line of diffOut.split(/\r?\n/)) {
      if (line.trim()) changed.add(line.trim().replace(/\\/g, '/'));
    }
  }

  // 工作区改动（已暂存 + 未暂存 + 新增未跟踪）
  const statusOut = runGit(['status', '--porcelain', '--untracked-files=all']);
  for (const line of statusOut.split(/\r?\n/)) {
    if (!line || line.length < 4) continue;
    let rel = line.slice(3).trim();
    const arrow = rel.indexOf(' -> ');
    if (arrow !== -1) rel = rel.slice(arrow + 4).trim();
    rel = rel.replace(/^"|"$/g, '').replace(/\\/g, '/');
    if (rel) changed.add(rel);
  }

  return [...changed].sort();
}

/**
 * Fail-Closed 守卫：检查变更文件是否 100% 被已发现单元的输入图覆盖。
 * 若存在未映射的受控源码/构建脚本改动（如未来新增了全新目录但尚未建测试），
 * 返回 unmapped 列表，由引擎自动触发保守重跑并给出明确提示。
 */
export function analyzeImpactAndSafety(projectRoot, units, changedRelFiles) {
  const coveredRels = new Set();
  const unitRelSets = new Map();

  for (const u of units) {
    const s = new Set();
    for (const f of u.inputFiles) {
      const rel = toPosixRel(projectRoot, f);
      s.add(rel);
      coveredRels.add(rel);
    }
    unitRelSets.set(u.id, s);
  }

  const meaningfulChanges = [];
  const unmappedCodeChanges = [];
  const affectedUnitIds = new Set();

  for (const rel of changedRelFiles) {
    if (isVersionOnlyIgnoredPath(rel)) continue;
    if (NON_CODE_DOC_PATTERNS.some((rx) => rx.test(rel))) continue;
    // 忽略纯构建产物目录
    const firstSeg = rel.split('/')[0];
    if (IGNORED_DIR_NAMES.has(firstSeg)) continue;

    meaningfulChanges.push(rel);

    let matchedAny = false;
    for (const u of units) {
      if (unitRelSets.get(u.id).has(rel)) {
        affectedUnitIds.add(u.id);
        matchedAny = true;
      }
    }

    if (!matchedAny) {
      const absChanged = path.join(projectRoot, rel);
      if (!fs.existsSync(absChanged)) {
        const parentDir = path.posix.dirname(rel);
        const canMatchSiblingDir = parentDir && parentDir !== '.' && parentDir.includes('/');
        const prefix = canMatchSiblingDir ? `${parentDir}/` : '';
        for (const u of units) {
          const uSet = unitRelSets.get(u.id);
          const matchedByCrate = Boolean(
            u.relCrateDir && (rel === u.relCrateDir || rel.startsWith(`${u.relCrateDir}/`))
          );
          let matchedBySibling = false;
          if (!matchedByCrate && prefix) {
            for (const fRel of uSet) {
              if (fRel.startsWith(prefix)) {
                matchedBySibling = true;
                break;
              }
            }
          }
          if (matchedByCrate || matchedBySibling) {
            affectedUnitIds.add(u.id);
            matchedAny = true;
          }
        }
      }
    }

    if (!matchedAny) {
      // 检查是否属于受控源码/构建路径（src/、tests/、i18n/、CMakeLists.txt、vcpkg.json、根 Cargo.toml/Cargo.lock/.cargo/config.toml）
      const isCodeLike =
        rel.startsWith('src/') ||
        rel.startsWith('tests/') ||
        rel.startsWith('i18n/') ||
        rel === 'CMakeLists.txt' ||
        rel === 'vcpkg.json' ||
        rel === 'Cargo.toml' ||
        rel === 'Cargo.lock' ||
        rel === '.cargo/config.toml';
      if (isCodeLike) {
        unmappedCodeChanges.push(rel);
      }
    }
  }

  // Fail-Closed：一旦出现未映射源码改动，强制标记所有单元受影响（宁多跑，绝不漏测！）
  const conservativeFallback = unmappedCodeChanges.length > 0;
  if (conservativeFallback) {
    for (const u of units) affectedUnitIds.add(u.id);
  }

  return {
    meaningfulChanges,
    unmappedCodeChanges,
    conservativeFallback,
    affectedUnitIds,
  };
}

/**
 * 全仓自发现总入口
 */
export function discoverAllUnits(projectRoot, { arch = 'x64', config = 'Release', scopes = null } = {}) {
  const scopeSet = scopes && scopes.length > 0 ? new Set(scopes) : null;
  const want = (s) => !scopeSet || scopeSet.has('all') || scopeSet.has(s);
  const caseMap = buildRepoCaseMap(projectRoot);

  const units = [];
  if (want('cpp')) {
    units.push(...discoverCppUnits(projectRoot, { arch, config }, caseMap));
  }
  if (want('rust')) {
    units.push(...discoverRustUnits(projectRoot));
  }
  if (want('gates')) {
    units.push(...discoverStaticGateUnits(projectRoot));
  }
  if (want('gates')) {
    const catTiaTestDir = path.join(projectRoot, 'tests', 'cat-tia');
    const engineTestFile = path.join(catTiaTestDir, 'engine.test.mjs');
    if (fs.existsSync(engineTestFile)) {
      const engineInputs = [
        ...walkFiles(path.join(projectRoot, 'scripts', 'cat-tia')),
        ...walkFiles(catTiaTestDir),
        path.join(projectRoot, 'scripts', 'WorkspaceLock.ps1'),
        path.join(projectRoot, 'scripts', 'ReleaseHelpers.ps1'),
        path.join(projectRoot, 'scripts', 'release.ps1'),
        path.join(projectRoot, 'scripts', 'test.ps1'),
        path.join(projectRoot, 'scripts', 'gates', 'check-compat-invariants.mjs'),
        path.join(projectRoot, 'scripts', 'gates', 'run-static-gates.mjs'),
      ].filter((p) => fs.existsSync(p));
      units.push({
        id: 'engine:cat-tia',
        kind: 'node-test',
        testFileAbs: engineTestFile,
        tier: TEST_TIER.FAST,
        resourcePool: RESOURCE_POOL.CPU_PARALLEL,
        versionSensitive: false,
        inputFiles: [...new Set(engineInputs)],
      });
    }

    const hygieneTestFile = path.join(catTiaTestDir, 'resource-hygiene.test.mjs');
    if (fs.existsSync(hygieneTestFile)) {
      const hygieneInputs = [
        hygieneTestFile,
        path.join(projectRoot, 'scripts', 'gates', 'check-resource-hygiene.mjs'),
        path.join(projectRoot, 'scripts', 'gates', 'Invoke-KernelResourceHygieneAudit.ps1'),
        path.join(projectRoot, 'scripts', 'gates', 'run-static-gates.mjs'),
        path.join(projectRoot, 'scripts', 'benchmark_auto.ps1'),
        path.join(projectRoot, 'scripts', 'verify-packaged-smoke.ps1'),
        path.join(projectRoot, 'tests', 'benchmark', 'scenarios_registry.json'),
        path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'measure_memory.ps1'),
        path.join(projectRoot, 'scripts', 'cat-tia', 'discovery.mjs'),
        path.join(projectRoot, 'scripts', 'cat-tia', 'engine.mjs'),
      ].filter((p) => fs.existsSync(p));
      units.push({
        id: 'engine:resource-hygiene',
        kind: 'node-test',
        testFileAbs: hygieneTestFile,
        tier: TEST_TIER.FAST,
        resourcePool: RESOURCE_POOL.CPU_PARALLEL,
        versionSensitive: false,
        inputFiles: [...new Set(hygieneInputs)],
      });
    }
  }
  if (want('e2e')) {
    units.push(...discoverE2eUnits(projectRoot, { arch, config }, caseMap));
  }

  return units;
}
