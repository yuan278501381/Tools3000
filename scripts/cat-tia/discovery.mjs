/**
 * discovery.mjs — Tools3000 纯 Rust 2024 零配置多维自发现与 TIA 依赖图引擎
 *
 * 设计哲学 (Zero-Drift Auto-Discovery + Fail-Closed):
 *   1. Rust Workspace: 自动递归发现 crates/**\/Cargo.toml 与 src/**\/Cargo.toml 全部 46+ Crate，
 *      解析 Cargo path 传递闭包并映射到 7 大终局可执行产物 (Tools3000.exe, Tools3000_GpuiHost.exe,
 *      Tools3000_Overlay.exe, Tools3000_Worker.exe, Tools3000_Service.exe, Tools3000_Picasa_Viewer.exe,
 *      tools3000-cli.exe)，增删 crate 零脚本改动；
 *   2. Static Gates: 自动发现 scripts/gates/check-*.mjs 全部静态门禁（含 check-rpc-parity / check-sbom-licenses），
 *      按各自监听域分片算指纹，未登记的新增静态门禁自动保守全仓纳管；
 *   3. E2E: 自动扫描 scripts/ 与 scripts/e2e/specs/ 下含 `# @t3k-e2e-id:` 声明头的脚本，
 *      按纯 Rust 7 大终局产物与 crate 依赖闭包计算精确输入集合；
 *   4. Fail-Closed 守卫: 检测 Git 变更中未归属任何单元的受控源码，强制触发保守重跑。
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

const RUST_SOURCE_EXTS = new Set(['.rs', '.toml', '.lock', '.svg', '.rc', '.manifest']);

/**
 * 终局 7 大纯 Rust 可执行文件与主入口 Crate 映射表 (SSOT)
 */
export const FINAL_BINARY_CRATES = Object.freeze({
  't3k-app': 'Tools3000.exe',
  'tools3000_gpui_host': 'Tools3000_GpuiHost.exe',
  't3k-overlay-host': 'Tools3000_Overlay.exe',
  't3k-media-worker': 'Tools3000_Worker.exe',
  't3k-service': 'Tools3000_Service.exe',
  'tools3000_picasa_viewer': 'Tools3000_Picasa_Viewer.exe',
  'tools3000_cli': 'tools3000-cli.exe',
});

/**
 * E2E @t3k-e2e-depends 逻辑名/二进制名到纯 Rust Crate 的映射表
 */
const E2E_DEPENDENCY_TO_CRATES = Object.freeze({
  tools3000: ['t3k-app'],
  't3k-app': ['t3k-app'],
  tools3000_gpuihost: ['tools3000_gpui_host'],
  tools3000_gpui_host: ['tools3000_gpui_host'],
  gpui: ['tools3000_gpui_host'],
  ui: ['tools3000_gpui_host'],
  tools3000_overlay: ['t3k-overlay-host'],
  't3k-overlay-host': ['t3k-overlay-host'],
  overlay: ['t3k-overlay-host'],
  tools3000_worker: ['t3k-media-worker'],
  't3k-media-worker': ['t3k-media-worker'],
  worker: ['t3k-media-worker'],
  tools3000_service: ['t3k-service'],
  't3k-service': ['t3k-service'],
  search: ['t3k-search', 't3k-service'],
  tools3000_picasa_viewer: ['tools3000_picasa_viewer'],
  viewer: ['tools3000_picasa_viewer'],
  'tools3000-cli': ['tools3000_cli'],
  tools3000_cli: ['tools3000_cli'],
  't3k-protocol': ['t3k-protocol'],
  't3k-screen-selector': ['t3k-screen-selector'],
  't3k-window-manager': ['t3k-window-manager'],
  'window-manager': ['t3k-window-manager', 't3k-overlay-host'],
  capture: ['t3k-capture-grab', 't3k-capture-markup', 't3k-capture-pin', 't3k-capture-record', 't3k-capture-scroll', 't3k-screen-selector', 't3k-overlay-host'],
  ocr: ['t3k-ocr', 't3k-media-worker'],
  gesture: ['t3k-gesture', 't3k-hooks', 't3k-overlay-host'],
  keycast: ['t3k-keycast', 't3k-hooks', 't3k-overlay-host'],
  dialog: ['t3k-dialog', 't3k-overlay-host'],
  clipboard: ['t3k-clipboard', 't3k-clipboard-ui-core', 'tools3000_clipboard_rs'],
});

/**
 * 构建仓库小写路径 -> 真实路径索引
 */
function buildRepoCaseMap(projectRoot) {
  const caseMap = new Map();
  const rootDirs = ['crates', 'src', 'tests', 'resources', 'scripts', 'i18n', 'packaging'];
  for (const sub of rootDirs) {
    const absSub = path.join(projectRoot, sub);
    if (!fs.existsSync(absSub)) continue;
    for (const f of walkFiles(absSub)) {
      caseMap.set(f.toLowerCase(), f);
    }
  }
  for (const rootFile of ['VERSION', 'Cargo.toml', 'Cargo.lock']) {
    const abs = path.join(projectRoot, rootFile);
    if (fs.existsSync(abs)) caseMap.set(abs.toLowerCase(), abs);
  }
  const rootCargoCfg = path.join(projectRoot, '.cargo', 'config.toml');
  if (fs.existsSync(rootCargoCfg)) caseMap.set(rootCargoCfg.toLowerCase(), rootCargoCfg);
  return caseMap;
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
 * 构建全仓 Rust Workspace Crate 元信息与传递依赖图
 */
function buildRustCrateGraph(projectRoot) {
  const roots = [
    path.join(projectRoot, 'crates'),
    path.join(projectRoot, 'src'),
  ].filter((d) => fs.existsSync(d));

  const cargoTomls = roots
    .flatMap((dir) => walkFiles(dir, { extensions: new Set(['.toml']) }))
    .filter((f) => path.basename(f).toLowerCase() === 'cargo.toml')
    .sort();

  const crateByDir = new Map();
  const crateByName = new Map();

  for (const tomlPath of cargoTomls) {
    const crateDir = path.resolve(path.dirname(tomlPath));
    const rawToml = fs.readFileSync(tomlPath, 'utf8');
    if (!/^\[package\]/m.test(rawToml)) continue;

    const nameMatch = rawToml.match(/^\[package\][^\[]*?^name\s*=\s*"([^"]+)"/ms);
    const crateName = nameMatch ? nameMatch[1] : path.basename(crateDir);
    const directDepDirs = [];
    for (const pm of rawToml.matchAll(/path\s*=\s*"([^"]+)"/g)) {
      const depAbs = path.resolve(crateDir, pm[1]);
      if (fs.existsSync(depAbs)) {
        directDepDirs.push(depAbs);
      }
    }

    const binMatch = rawToml.match(/\[\[bin\]\][^\[]*?^name\s*=\s*"([^"]+)"/ms);
    const hasMainRs = fs.existsSync(path.join(crateDir, 'src', 'main.rs'));
    const hasBinMain = hasMainRs || Boolean(binMatch) || /crate-type\s*=\s*\[[^\]]*"cdylib"/.test(rawToml);
    const finalBinary = FINAL_BINARY_CRATES[crateName] || (binMatch ? `${binMatch[1]}.exe` : null);

    const ownFiles = walkFiles(crateDir, { extensions: RUST_SOURCE_EXTS });
    const buildRsPath = path.join(crateDir, 'build.rs');
    const extraResourceFiles = [];
    if (fs.existsSync(buildRsPath)) {
      const buildRsRaw = fs.readFileSync(buildRsPath, 'utf8');
      if (buildRsRaw.includes('i18n') && buildRsRaw.includes('locales')) {
        const sharedLocalesDir = path.join(projectRoot, 'i18n', 'locales');
        if (fs.existsSync(sharedLocalesDir)) {
          extraResourceFiles.push(...walkFiles(sharedLocalesDir, { extensions: new Set(['.json']) }));
        }
      }
    }

    const meta = {
      crateName,
      crateDir,
      relCrateDir: toPosixRel(projectRoot, crateDir),
      hasBinMain,
      finalBinary,
      directDepDirs,
      ownFiles,
      extraResourceFiles,
    };
    crateByDir.set(crateDir.toLowerCase(), meta);
    crateByName.set(crateName.toLowerCase(), meta);
  }

  // 解析每个 crate 的传递本地 path 依赖闭包
  const collectTransitiveCrates = (startMeta) => {
    const visited = new Set();
    const queue = [startMeta];
    const closureCrates = [];
    while (queue.length > 0) {
      const cur = queue.shift();
      const key = cur.crateDir.toLowerCase();
      if (visited.has(key)) continue;
      visited.add(key);
      closureCrates.push(cur);
      for (const depDir of cur.directDepDirs) {
        const depMeta = crateByDir.get(depDir.toLowerCase());
        if (depMeta && !visited.has(depMeta.crateDir.toLowerCase())) {
          queue.push(depMeta);
        }
      }
    }
    return closureCrates;
  };

  return { crateByDir, crateByName, collectTransitiveCrates };
}

/**
 * 1. 自发现全部纯 Rust Crate（覆盖 crates/** 与 src/** 全量成员及 7 大终局二进制传递闭包）
 */
export function discoverRustUnits(projectRoot) {
  const { crateByName, collectTransitiveCrates } = buildRustCrateGraph(projectRoot);
  if (crateByName.size === 0) return [];

  const workspaceRootInputs = [
    path.join(projectRoot, 'Cargo.toml'),
    path.join(projectRoot, 'Cargo.lock'),
    path.join(projectRoot, 'rust-toolchain.toml'),
    path.join(projectRoot, '.cargo', 'config.toml'),
  ].filter((p) => fs.existsSync(p));

  const units = [];
  for (const meta of crateByName.values()) {
    const closure = collectTransitiveCrates(meta);
    const inputSet = new Set(workspaceRootInputs);
    const workspaceDeps = [];

    for (const c of closure) {
      workspaceDeps.push(c.crateName);
      for (const f of c.ownFiles) inputSet.add(f);
      for (const rf of c.extraResourceFiles) inputSet.add(rf);
    }

    // 对未建 Cargo 索引的直连 path 目录做保底兜底扫描
    for (const depDir of meta.directDepDirs) {
      for (const f of walkFiles(depDir, { extensions: RUST_SOURCE_EXTS })) {
        inputSet.add(f);
      }
    }

    units.push({
      id: `rust:${meta.crateName}`,
      kind: 'rust',
      crateName: meta.crateName,
      crateDir: meta.crateDir,
      relCrateDir: meta.relCrateDir,
      hasBinMain: meta.hasBinMain,
      finalBinary: meta.finalBinary,
      workspaceDeps: workspaceDeps.sort(),
      tier: TEST_TIER.FAST,
      resourcePool: RESOURCE_POOL.CPU_PARALLEL,
      versionSensitive: false,
      inputFiles: [...inputSet],
    });
  }

  units.sort((a, b) => a.id.localeCompare(b.id));
  return units;
}

/**
 * 2. 自发现仓库级静态质量门禁（扫描 scripts/gates/check-*.mjs，按监听域分片缓存）
 */
export function discoverStaticGateUnits(projectRoot) {
  const gatesDir = path.join(projectRoot, 'scripts', 'gates');
  if (!fs.existsSync(gatesDir)) return [];

  const rustSourceFiles = [
    ...walkFiles(path.join(projectRoot, 'crates'), { extensions: RUST_SOURCE_EXTS }),
    ...walkFiles(path.join(projectRoot, 'src'), { extensions: RUST_SOURCE_EXTS }),
  ];
  const cargoRootFiles = [
    path.join(projectRoot, 'Cargo.toml'),
    path.join(projectRoot, 'Cargo.lock'),
    path.join(projectRoot, '.cargo', 'config.toml'),
  ].filter((p) => fs.existsSync(p));
  const localeResourceFiles = walkFiles(path.join(projectRoot, 'resources', 'locales'));
  const i18nFiles = walkFiles(path.join(projectRoot, 'i18n'));

  // 为已知门禁赋予精准最小输入域；
  // 未来新增任何 check-*.{js,mjs} 未登记在此表时，自动保守绑定全仓 Rust 源码 + i18n（Fail-Closed）！
  const gateInputMap = {
    'check-i18n.mjs': () => [...i18nFiles, ...rustSourceFiles],
    'check-native-i18n.mjs': () => [...localeResourceFiles, ...i18nFiles, ...rustSourceFiles],
    'check-logger.mjs': () => [...rustSourceFiles],
    'check-trim-workingset.mjs': () => [...rustSourceFiles],
    'check-dpi-scale-ssot.mjs': () => [...rustSourceFiles],
    'check-path-encoding.mjs': () => [...rustSourceFiles],
    'check-module-insights-sync.mjs': () => [...rustSourceFiles],
    'check-architecture-boundaries.mjs': () => [...cargoRootFiles, ...rustSourceFiles],
    'check-resilience.mjs': () => [...rustSourceFiles],
    'check-compat-invariants.mjs': () => [...rustSourceFiles],
    'check-rpc-parity.mjs': () => [
      ...rustSourceFiles,
      path.join(projectRoot, 'scripts', 'gates', 'rpc_baseline_main.json'),
    ].filter((p) => fs.existsSync(p)),
    'check-sbom-licenses.mjs': () => [
      ...cargoRootFiles,
      ...rustSourceFiles.filter((f) => path.basename(f).toLowerCase() === 'cargo.toml'),
      path.join(projectRoot, 'third_party', 'dependency-metadata.json'),
      path.join(projectRoot, 'LICENSE'),
      path.join(projectRoot, 'LICENSE-EXCEPTION.md'),
    ].filter((p) => fs.existsSync(p)),
    'check-resource-hygiene.mjs': () => [
      ...rustSourceFiles,
      path.join(projectRoot, 'tests', 'benchmark', 'scenarios_registry.json'),
      path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'measure_memory.ps1'),
      path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'results', 'RAW_ENVIRONMENT_AND_VERSIONS.json'),
      path.join(projectRoot, 'tests', 'benchmark', 'memory_bench', 'results', 'benchmark_records.csv'),
      path.join(projectRoot, 'scripts', 'benchmark_auto.ps1'),
    ].filter((p) => fs.existsSync(p)),
    'check-portable-paths.mjs': () => [...rustSourceFiles],
    'check-settings-contract.mjs': () => [
      path.join(projectRoot, 'src', 'ui_shared', 'settings_model', 'src', 'schema.rs'),
      ...walkFiles(path.join(projectRoot, 'src', 'ui_shared', 'settings_model', 'src', 'schema'), { extensions: RUST_SOURCE_EXTS }),
      ...walkFiles(path.join(projectRoot, 'crates', 't3k-config', 'src'), { extensions: RUST_SOURCE_EXTS }),
      path.join(projectRoot, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_domain_sync.rs'),
      ...walkFiles(path.join(projectRoot, 'src', 'ui_gpui', 'gpui_host', 'src', 'views', 'settings_view'), { extensions: RUST_SOURCE_EXTS }),
      ...rustSourceFiles,
    ].filter((p) => fs.existsSync(p)),
    'check-asset-boundaries.mjs': () => [
      path.join(projectRoot, 'README.md'),
      path.join(projectRoot, '.github', 'workflows', 'pages.yml'),
      ...walkFiles(path.join(projectRoot, 'docs')),
      ...walkFiles(path.join(projectRoot, 'resources')),
      ...walkFiles(path.join(projectRoot, 'tests', 'fixtures')),
    ].filter((p) => fs.existsSync(p)),
    'check-security-hygiene.mjs': () => [
      ...rustSourceFiles,
      path.join(projectRoot, '.github', 'secret_scanning.yml'),
      ...walkFiles(path.join(projectRoot, 'scripts')),
      ...walkFiles(path.join(projectRoot, 'tests')),
      ...walkFiles(path.join(projectRoot, 'infra')),
      ...walkFiles(path.join(projectRoot, 'packaging')),
    ].filter((p) => fs.existsSync(p)),
  };

  const gateScripts = fs.readdirSync(gatesDir)
    .filter((f) => /^check-.*\.(js|mjs)$/i.test(f))
    .sort();

  const units = [];
  for (const scriptName of gateScripts) {
    const scriptAbs = path.join(gatesDir, scriptName);
    const resolver = gateInputMap[scriptName];
    const scopedInputs = resolver ? resolver() : [...cargoRootFiles, ...rustSourceFiles, ...i18nFiles];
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
 * 3. 自发现 E2E 脚本（按纯 Rust 7 大终局产物与 Crate 传递依赖闭包绑定输入）
 */
export function discoverE2eUnits(projectRoot) {
  const { crateByName, collectTransitiveCrates } = buildRustCrateGraph(projectRoot);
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
        if (fs.existsSync(hf)) inputSet.add(hf);
      }
    }

    // 根据 @t3k-e2e-depends 自动收集对应 Rust crate 及其传递依赖闭包源码
    for (const dep of meta.depends) {
      const depKey = dep.toLowerCase().replace(/\.exe$/i, '');
      const mappedCrates = E2E_DEPENDENCY_TO_CRATES[depKey] || (crateByName.has(depKey) ? [depKey] : []);
      for (const crateId of mappedCrates) {
        const cMeta = crateByName.get(crateId.toLowerCase());
        if (!cMeta) continue;
        for (const depCrate of collectTransitiveCrates(cMeta)) {
          for (const f of depCrate.ownFiles) inputSet.add(f);
          for (const rf of depCrate.extraResourceFiles) inputSet.add(rf);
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
 */
export function analyzeImpactAndSafety(projectRoot, units, changedRelFiles) {
  const unitRelSets = new Map();

  for (const u of units) {
    const s = new Set();
    for (const f of u.inputFiles) {
      const rel = toPosixRel(projectRoot, f);
      s.add(rel);
    }
    unitRelSets.set(u.id, s);
  }

  const meaningfulChanges = [];
  const unmappedCodeChanges = [];
  const affectedUnitIds = new Set();

  for (const rel of changedRelFiles) {
    if (isVersionOnlyIgnoredPath(rel)) continue;
    if (NON_CODE_DOC_PATTERNS.some((rx) => rx.test(rel))) continue;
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
      const isCodeLike =
        rel.startsWith('crates/') ||
        rel.startsWith('src/') ||
        rel.startsWith('tests/') ||
        rel.startsWith('i18n/') ||
        rel === 'Cargo.toml' ||
        rel === 'Cargo.lock' ||
        rel === '.cargo/config.toml';
      if (isCodeLike) {
        unmappedCodeChanges.push(rel);
      }
    }
  }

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

function collectLocalJsImports(fileAbs) {
  const deps = [];
  let src = '';
  try {
    src = fs.readFileSync(fileAbs, 'utf8');
  } catch {
    return deps;
  }
  const dir = path.dirname(fileAbs);
  for (const m of src.matchAll(/from\s+['"](\.[^'"]+)['"]|import\s*\(\s*['"](\.[^'"]+)['"]\s*\)/g)) {
    const relSpec = m[1] || m[2];
    if (!relSpec) continue;
    const candidate = path.resolve(dir, relSpec);
    if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) {
      deps.push(candidate);
    }
  }
  return deps;
}

/**
 * 4. 自发现全仓 Node 原生测试单元（覆盖 tests/cat-tia/*.test.mjs、infra/update-worker/test/*.test.mjs、scripts/**\/*.test.mjs）
 */
export function discoverNodeTestUnits(projectRoot) {
  const units = [];
  const seenFiles = new Set();

  const catTiaTestDir = path.join(projectRoot, 'tests', 'cat-tia');
  const engineTestFile = path.join(catTiaTestDir, 'engine.test.mjs');
  if (fs.existsSync(engineTestFile)) {
    seenFiles.add(path.resolve(engineTestFile).toLowerCase());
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
    seenFiles.add(path.resolve(hygieneTestFile).toLowerCase());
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

  for (const extraCatTest of walkFiles(catTiaTestDir, { extensions: new Set(['.mjs']) })
    .filter((f) => f.endsWith('.test.mjs'))
    .sort()) {
    const key = path.resolve(extraCatTest).toLowerCase();
    if (seenFiles.has(key)) continue;
    seenFiles.add(key);
    const relNoExt = toPosixRel(projectRoot, extraCatTest).replace(/\.test\.mjs$/, '');
    units.push({
      id: `node-test:${relNoExt}`,
      kind: 'node-test',
      testFileAbs: extraCatTest,
      tier: TEST_TIER.FAST,
      resourcePool: RESOURCE_POOL.CPU_PARALLEL,
      versionSensitive: false,
      inputFiles: [...new Set([extraCatTest, ...collectLocalJsImports(extraCatTest)])],
    });
  }

  // infra/update-worker/test/*.test.mjs
  const workerDir = path.join(projectRoot, 'infra', 'update-worker');
  const workerTestDir = path.join(workerDir, 'test');
  const workerTests = walkFiles(workerTestDir, { extensions: new Set(['.mjs']) })
    .filter((f) => f.endsWith('.test.mjs'))
    .sort();
  if (fs.existsSync(workerTestDir) && workerTests.length === 0) {
    throw new Error('[ERROR] [CAT-TIA] Fail-Closed: infra/update-worker/test 存在但未发现 *.test.mjs');
  }
  const workerAllInputs = walkFiles(workerDir);
  for (const tf of workerTests) {
    const key = path.resolve(tf).toLowerCase();
    if (seenFiles.has(key)) continue;
    seenFiles.add(key);
    const relNoExt = toPosixRel(projectRoot, tf).replace(/\.test\.mjs$/, '');
    units.push({
      id: `node-test:${relNoExt}`,
      kind: 'node-test',
      testFileAbs: tf,
      tier: TEST_TIER.FAST,
      resourcePool: RESOURCE_POOL.CPU_PARALLEL,
      versionSensitive: false,
      inputFiles: [...new Set([tf, ...workerAllInputs])],
    });
  }

  // scripts/**/*.test.mjs
  const scriptsDir = path.join(projectRoot, 'scripts');
  const scriptTests = walkFiles(scriptsDir, { extensions: new Set(['.mjs']) })
    .filter((f) => f.endsWith('.test.mjs'))
    .sort();
  if (fs.existsSync(path.join(scriptsDir, 'github')) && scriptTests.length === 0) {
    throw new Error('[ERROR] [CAT-TIA] Fail-Closed: scripts/ 存在但未发现 *.test.mjs');
  }
  for (const tf of scriptTests) {
    const key = path.resolve(tf).toLowerCase();
    if (seenFiles.has(key)) continue;
    seenFiles.add(key);
    const rel = toPosixRel(projectRoot, tf);
    const relNoExt = rel.replace(/\.test\.mjs$/, '');
    const siblingFiles = walkFiles(path.dirname(tf), { extensions: new Set(['.mjs', '.js']) })
      .filter((f) => !f.endsWith('.test.mjs'));
    const inputs = new Set([tf, ...collectLocalJsImports(tf), ...siblingFiles]);
    const isIssueTriage = rel.endsWith('scripts/github/issue-triage.test.mjs');
    if (isIssueTriage) {
      const versionFile = path.join(projectRoot, 'VERSION');
      if (fs.existsSync(versionFile)) inputs.add(versionFile);
    }
    units.push({
      id: `node-test:${relNoExt}`,
      kind: 'node-test',
      testFileAbs: tf,
      tier: TEST_TIER.FAST,
      resourcePool: RESOURCE_POOL.CPU_PARALLEL,
      versionSensitive: isIssueTriage,
      inputFiles: [...inputs],
    });
  }

  if (
    fs.existsSync(catTiaTestDir) &&
    fs.existsSync(workerTestDir) &&
    fs.existsSync(path.join(scriptsDir, 'github')) &&
    units.length < 12
  ) {
    throw new Error(
      `[ERROR] [CAT-TIA] Fail-Closed: Node 测试自发现数量不足 (${units.length} < 12)`,
    );
  }

  return units;
}

/**
 * 全仓纯 Rust 自发现总入口
 */
export function discoverAllUnits(projectRoot, { scopes = null } = {}) {
  const scopeSet = scopes && scopes.length > 0 ? new Set(scopes) : null;
  const want = (s) => !scopeSet || scopeSet.has('all') || scopeSet.has(s);
  buildRepoCaseMap(projectRoot);

  const units = [];
  if (want('rust')) {
    units.push(...discoverRustUnits(projectRoot));
  }
  if (want('gates')) {
    units.push(...discoverStaticGateUnits(projectRoot));
    units.push(...discoverNodeTestUnits(projectRoot));
  }
  if (want('e2e')) {
    units.push(...discoverE2eUnits(projectRoot));
  }

  return units;
}
