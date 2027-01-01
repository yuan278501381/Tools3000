/**
 * check-sbom-licenses.mjs — Tools3000 第 16 重静态门禁：依赖许可证合规审计与 CycloneDX SBOM 生成
 *
 * 强制守护 3 重供应链合规不变量（零外部 npm 依赖，纯 ASCII 状态输出，0 Emoji）：
 *   1. 离线读取 `cargo metadata --format-version 1 --offline`（基于 Cargo.lock 完整依赖图），
 *      解析 SPDX 许可证表达式（OR / AND / / / 括号 / WITH 例外），阻断任何未声明、专有或与
 *      GPL-3.0 + Windows System & Runtime Linking Exception 不兼容的第三方依赖；
 *   2. 校验 `third_party/dependency-metadata.json` 全部仓内嵌入三方资产许可文本与校验元数据完整，
 *      以及根仓 `LICENSE` 与 `LICENSE-EXCEPTION.md` 存在；
 *   3. 支持 `--emit-sbom <output_path>` 生成标准 CycloneDX 1.5 JSON SBOM。
 */

import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

/**
 * 与 Tools3000 (GPL-3.0 + Windows System & Runtime Linking Exception) 合法兼容的批准许可白名单。
 * 规范化为大小写不敏感映射，同时保留标准 SPDX 标识符。
 */
export const APPROVED_LICENSES = Object.freeze([
  'MIT',
  'MIT-0',
  'Apache-2.0',
  'Apache-2.0 WITH LLVM-exception',
  'BSD-2-Clause',
  'BSD-3-Clause',
  'BSD-1-Clause',
  'ISC',
  'Unicode-3.0',
  'Unicode-DFS-2016',
  'Zlib',
  'MPL-2.0',
  'CC0-1.0',
  'BSL-1.0',
  'Unlicense',
  '0BSD',
  'GPL-3.0-only',
  'GPL-3.0',
  'GPL-3.0-or-later',
  'LGPL-2.1-or-later',
  'LGPL-3.0-or-later',
  'CDLA-Permissive-2.0',
  'OpenSSL',
  'NCSA',
  'OFL-1.1',
]);

const APPROVED_LOWER_SET = new Set(APPROVED_LICENSES.map((l) => l.toLowerCase()));

/**
 * 显式审计豁免注解表（针对无标准 SPDX 字段或特殊复合许可的已审计依赖）。
 * 格式: `"<crateName>@<version>"` 或 `"<crateName>"` -> `{ approvedLicense, justification }`
 */
export const AUDITED_LICENSE_EXCEPTIONS = Object.freeze({
  'libfuzzer-sys': {
    approvedLicense: '(MIT OR Apache-2.0) AND NCSA',
    justification: 'LLVM/UIUC NCSA 属于 FSF 认证的 GPL 兼容宽松许可，仅用于 fuzz/可选子图',
  },
});

function loadExternalAllowlist(repoRoot) {
  const allowPath = path.join(repoRoot, 'third_party', 'license-allowlist.json');
  if (!fs.existsSync(allowPath)) {
    return { extraApproved: new Set(), packageOverrides: new Map() };
  }
  const parsed = JSON.parse(fs.readFileSync(allowPath, 'utf8'));
  const extraApproved = new Set(
    Array.isArray(parsed.approvedLicenses)
      ? parsed.approvedLicenses.map((x) => String(x).trim().toLowerCase()).filter(Boolean)
      : [],
  );
  const packageOverrides = new Map();
  if (parsed.packageOverrides && typeof parsed.packageOverrides === 'object') {
    for (const [k, v] of Object.entries(parsed.packageOverrides)) {
      packageOverrides.set(k, v);
    }
  }
  return { extraApproved, packageOverrides };
}

/**
 * 将 SPDX 表达式分词为括号、二元逻辑运算符 (OR / AND)、WITH 复合原子或单许可标识符。
 * 注意：部分老 crate 在 Cargo.toml 中使用 `/`（如 `MIT/Apache-2.0`），等价于 SPDX `OR`。
 */
function tokenizeSpdx(expr) {
  const normalized = String(expr || '')
    .replace(/\(/g, ' ( ')
    .replace(/\)/g, ' ) ')
    .replace(/\s*\/\s*/g, ' OR ')
    .trim();
  if (!normalized) return [];
  const rawTokens = normalized.split(/\s+/);
  const tokens = [];
  for (let i = 0; i < rawTokens.length; i += 1) {
    const tok = rawTokens[i];
    if (
      i + 2 < rawTokens.length &&
      rawTokens[i + 1].toUpperCase() === 'WITH' &&
      tok !== '(' &&
      tok !== ')'
    ) {
      tokens.push(`${tok} WITH ${rawTokens[i + 2]}`);
      i += 2;
      continue;
    }
    if (tok === '(' || tok === ')') {
      tokens.push(tok);
    } else if (tok.toUpperCase() === 'OR') {
      tokens.push('OR');
    } else if (tok.toUpperCase() === 'AND') {
      tokens.push('AND');
    } else {
      tokens.push(tok);
    }
  }
  return tokens;
}

/**
 * 递归下降求值 SPDX 许可表达式：
 *   - `A OR B`: 至少一条分支在白名单内即合法；
 *   - `A AND B`: 两条分支均必须在白名单内才合法。
 */
export function evaluateSpdxExpression(expr, extraApproved = new Set()) {
  const tokens = tokenizeSpdx(expr);
  if (tokens.length === 0) {
    return { allowed: false, unmatched: ['<empty>'] };
  }

  let pos = 0;

  function isApprovedAtom(atom) {
    const low = atom.toLowerCase();
    return APPROVED_LOWER_SET.has(low) || extraApproved.has(low);
  }

  function parseOr() {
    let left = parseAnd();
    while (pos < tokens.length && tokens[pos] === 'OR') {
      pos += 1;
      const right = parseAnd();
      const allowed = left.allowed || right.allowed;
      left = {
        allowed,
        unmatched: allowed ? [] : [...left.unmatched, ...right.unmatched],
      };
    }
    return left;
  }

  function parseAnd() {
    let left = parsePrimary();
    while (pos < tokens.length && tokens[pos] === 'AND') {
      pos += 1;
      const right = parsePrimary();
      const allowed = left.allowed && right.allowed;
      const unmatched = [];
      if (!left.allowed) unmatched.push(...left.unmatched);
      if (!right.allowed) unmatched.push(...right.unmatched);
      left = { allowed, unmatched };
    }
    return left;
  }

  function parsePrimary() {
    if (pos >= tokens.length) {
      return { allowed: false, unmatched: ['<unexpected-eof>'] };
    }
    const tok = tokens[pos];
    if (tok === '(') {
      pos += 1;
      const inner = parseOr();
      if (pos < tokens.length && tokens[pos] === ')') {
        pos += 1;
      }
      return inner;
    }
    pos += 1;
    if (isApprovedAtom(tok)) {
      return { allowed: true, unmatched: [] };
    }
    return { allowed: false, unmatched: [tok] };
  }

  const res = parseOr();
  if (pos < tokens.length) {
    return { allowed: false, unmatched: [...res.unmatched, ...tokens.slice(pos)] };
  }
  return res;
}

function resolveCargoBinary() {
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

function loadCargoMetadata(repoRoot) {
  const cargoBin = resolveCargoBinary();
  const baseArgs = ['metadata', '--format-version', '1', '--locked', '--offline'];
  try {
    const raw = execFileSync(cargoBin, baseArgs, {
      cwd: repoRoot,
      encoding: 'utf8',
      maxBuffer: 128 * 1024 * 1024,
      windowsHide: true,
    });
    return JSON.parse(raw);
  } catch {
    // 若仅因未预下载个别目标平台缓存导致 --offline 失败，回退为不带 --offline 的 --locked 读取 Cargo.lock
    const raw = execFileSync(cargoBin, ['metadata', '--format-version', '1', '--locked'], {
      cwd: repoRoot,
      encoding: 'utf8',
      maxBuffer: 128 * 1024 * 1024,
      windowsHide: true,
    });
    return JSON.parse(raw);
  }
}

function validateVendoredAssets(repoRoot, extraApproved, violations) {
  const metaPath = path.join(repoRoot, 'third_party', 'dependency-metadata.json');
  if (!fs.existsSync(metaPath)) {
    violations.push('缺失 third_party/dependency-metadata.json 仓内三方资产许可清单');
    return [];
  }

  let parsed;
  try {
    parsed = JSON.parse(fs.readFileSync(metaPath, 'utf8'));
  } catch (err) {
    violations.push(`third_party/dependency-metadata.json 解析失败: ${err.message}`);
    return [];
  }

  const assets = Array.isArray(parsed.vendoredAssets) ? parsed.vendoredAssets : [];
  const validEntries = [];
  for (const asset of assets) {
    const name = String(asset.name || '<unnamed>');
    const lic = String(asset.license || '').trim();
    const assetRel = String(asset.path || '').trim();
    const licFileRel = String(asset.licenseFile || '').trim();
    const declaredSha = String(asset.sha256 || '').trim().toLowerCase();

    if (!lic) {
      violations.push(`[VendoredLicenseMissing] third_party 资产 '${name}' 缺失 license 字段`);
    } else {
      const check = evaluateSpdxExpression(lic, extraApproved);
      if (!check.allowed) {
        violations.push(
          `[VendoredLicenseBlocked] third_party 资产 '${name}' 许可 '${lic}' 未在批准白名单内`,
        );
      }
    }

    const assetAbsPath = assetRel ? path.join(repoRoot, assetRel) : '';
    const assetExists = Boolean(assetAbsPath && fs.existsSync(assetAbsPath) && fs.statSync(assetAbsPath).isFile());
    if (!assetExists) {
      violations.push(`[VendoredAssetMissing] third_party 资产 '${name}' 路径不存在或非文件: ${assetRel}`);
    }
    if (!licFileRel || !fs.existsSync(path.join(repoRoot, licFileRel))) {
      violations.push(
        `[VendoredLicenseFileMissing] third_party 资产 '${name}' 许可正文缺失: ${licFileRel}`,
      );
    }

    if (!/^[0-9a-f]{64}$/.test(declaredSha)) {
      violations.push(
        `[VendoredSha256MissingOrInvalid] third_party 资产 '${name}' 缺失或格式非法 sha256 字段: '${asset.sha256 || ''}'`,
      );
    } else if (assetExists) {
      const actualSha = crypto.createHash('sha256').update(fs.readFileSync(assetAbsPath)).digest('hex');
      if (actualSha !== declaredSha) {
        violations.push(
          `[VendoredSha256Mismatch] third_party 资产 '${name}' (${assetRel}) 磁盘 SHA-256 校验失败: 声明=${declaredSha}, 实际=${actualSha}`,
        );
      }
    }

    validEntries.push({
      name,
      version: String(asset.version || '0.0.0'),
      license: lic,
      path: assetRel,
      sha256: declaredSha,
      downloadLocation: String(asset.downloadLocation || ''),
    });
  }
  return validEntries;
}

export function generateCycloneDxSbom({
  repoRoot,
  version,
  thirdPartyCrates,
  vendoredAssets,
}) {
  const components = [];
  const seen = new Set();

  for (const pkg of thirdPartyCrates) {
    const key = `cargo:${pkg.name}@${pkg.version}`;
    if (seen.has(key)) continue;
    seen.add(key);

    const comp = {
      type: 'library',
      'bom-ref': `pkg:cargo/${pkg.name}@${pkg.version}`,
      name: pkg.name,
      version: pkg.version,
      purl: `pkg:cargo/${pkg.name}@${pkg.version}`,
      scope: 'required',
    };
    if (pkg.license) {
      comp.licenses = [{ expression: pkg.license }];
    }
    if (pkg.repository) {
      comp.externalReferences = [{ type: 'vcs', url: pkg.repository }];
    }
    components.push(comp);
  }

  for (const asset of vendoredAssets) {
    const comp = {
      type: 'data',
      'bom-ref': `vendored:${asset.name}@${asset.version}`,
      name: asset.name,
      version: asset.version,
    };
    if (asset.license) {
      comp.licenses = [{ expression: asset.license }];
    }
    if (asset.sha256 && /^[0-9a-f]{64}$/i.test(asset.sha256)) {
      comp.hashes = [{ alg: 'SHA-256', content: asset.sha256.toLowerCase() }];
    }
    if (asset.downloadLocation) {
      comp.externalReferences = [{ type: 'distribution', url: asset.downloadLocation }];
    }
    components.push(comp);
  }

  components.sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));

  return {
    bomFormat: 'CycloneDX',
    specVersion: '1.5',
    serialNumber: `urn:uuid:${crypto.randomUUID()}`,
    version: 1,
    metadata: {
      timestamp: new Date().toISOString(),
      tools: {
        components: [
          {
            type: 'application',
            name: 'tools3000-check-sbom-licenses',
            version: '1.0.0',
          },
        ],
      },
      component: {
        type: 'application',
        name: 'Tools3000',
        version,
        licenses: [{ license: { id: 'GPL-3.0-only' } }],
      },
      properties: [
        {
          name: 'tools3000:license-exception',
          value: 'LICENSE-EXCEPTION.md (Windows System & Runtime Linking Exception)',
        },
        {
          name: 'tools3000:repo-root',
          value: path.basename(repoRoot),
        },
      ],
    },
    components,
  };
}

export function runSbomLicenseAudit(repoRoot = DEFAULT_REPO_ROOT, options = {}) {
  const t0 = Date.now();
  const violations = [];
  const warnings = [];

  for (const reqFile of ['LICENSE', 'LICENSE-EXCEPTION.md', 'Cargo.lock', 'VERSION']) {
    if (!fs.existsSync(path.join(repoRoot, reqFile))) {
      violations.push(`[MissingLegalOrLockFile] 缺少核心文件: ${reqFile}`);
    }
  }

  const versionPath = path.join(repoRoot, 'VERSION');
  const appVersion = fs.existsSync(versionPath)
    ? fs.readFileSync(versionPath, 'utf8').trim()
    : '0.0.0';

  const { extraApproved, packageOverrides } = loadExternalAllowlist(repoRoot);
  const vendoredAssets = validateVendoredAssets(repoRoot, extraApproved, violations);

  let metadata;
  try {
    metadata = loadCargoMetadata(repoRoot);
  } catch (err) {
    violations.push(`[CargoMetadataFailed] 无法解析 cargo metadata: ${err.message}`);
    return {
      passed: false,
      elapsedMs: Date.now() - t0,
      workspaceMemberCount: 0,
      thirdPartyCrateCount: 0,
      vendoredAssetCount: vendoredAssets.length,
      sbomComponentCount: 0,
      violations,
      warnings,
      sbom: null,
    };
  }

  const workspaceIds = new Set(Array.isArray(metadata.workspace_members) ? metadata.workspace_members : []);
  const packages = Array.isArray(metadata.packages) ? metadata.packages : [];
  const thirdPartyCrates = [];

  for (const pkg of packages) {
    if (workspaceIds.has(pkg.id) || !pkg.source) {
      continue;
    }

    const nameVer = `${pkg.name}@${pkg.version}`;
    const overrideEntry =
      packageOverrides.get(nameVer) ||
      packageOverrides.get(pkg.name) ||
      AUDITED_LICENSE_EXCEPTIONS[nameVer] ||
      AUDITED_LICENSE_EXCEPTIONS[pkg.name] ||
      null;

    const rawLicense = pkg.license ? String(pkg.license).trim() : '';
    const effectiveLicense = rawLicense || (overrideEntry ? String(overrideEntry.approvedLicense || '').trim() : '');

    if (!effectiveLicense) {
      if (pkg.license_file) {
        violations.push(
          `[UnmappedLicenseFile] 三方依赖 ${nameVer} 仅声明 license_file='${pkg.license_file}' 而无 SPDX license 字段，且未在许可白名单显式注解`,
        );
      } else {
        violations.push(
          `[MissingLicense] 三方依赖 ${nameVer} 未声明任何许可证 (license=null)`,
        );
      }
      continue;
    }

    const evalRes = evaluateSpdxExpression(effectiveLicense, extraApproved);
    if (!evalRes.allowed) {
      if (overrideEntry && overrideEntry.approvedLicense === effectiveLicense) {
        warnings.push(
          `[INFO] [AuditedException] ${nameVer} (${effectiveLicense}): ${overrideEntry.justification || '已人工复核'}`,
        );
      } else {
        violations.push(
          `[IncompatibleLicense] 三方依赖 ${nameVer} 许可证 '${effectiveLicense}' 未通过合规白名单 (未匹配项: ${evalRes.unmatched.join(', ')})`,
        );
        continue;
      }
    }

    thirdPartyCrates.push({
      name: pkg.name,
      version: pkg.version,
      license: effectiveLicense,
      repository: pkg.repository || '',
    });
  }

  if (workspaceIds.size === 0 || thirdPartyCrates.length === 0 || vendoredAssets.length === 0) {
    violations.push(
      `[Fail-Closed] SBOM 与许可门禁扫描结果为空 (workspace=${workspaceIds.size}, thirdParty=${thirdPartyCrates.length}, vendored=${vendoredAssets.length})，禁止空扫描放行`,
    );
  }

  const sbom = generateCycloneDxSbom({
    repoRoot,
    version: appVersion,
    thirdPartyCrates,
    vendoredAssets,
  });

  if (options.emitSbomPath) {
    const outAbs = path.resolve(repoRoot, options.emitSbomPath);
    fs.mkdirSync(path.dirname(outAbs), { recursive: true });
    fs.writeFileSync(outAbs, `${JSON.stringify(sbom, null, 2)}\n`, 'utf8');
  }

  return {
    passed: violations.length === 0,
    elapsedMs: Date.now() - t0,
    workspaceMemberCount: workspaceIds.size,
    thirdPartyCrateCount: thirdPartyCrates.length,
    vendoredAssetCount: vendoredAssets.length,
    sbomComponentCount: sbom.components.length,
    violations,
    warnings,
    sbom,
  };
}

function parseCliArgs(argv) {
  let repoRoot = DEFAULT_REPO_ROOT;
  let emitSbomPath = '';
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--root' && argv[i + 1]) {
      repoRoot = path.resolve(argv[i + 1]);
      i += 1;
    } else if (argv[i] === '--emit-sbom' && argv[i + 1]) {
      emitSbomPath = String(argv[i + 1]);
      i += 1;
    }
  }
  return { repoRoot, emitSbomPath };
}

function main() {
  const { repoRoot, emitSbomPath } = parseCliArgs(process.argv.slice(2));
  const res = runSbomLicenseAudit(repoRoot, { emitSbomPath });

  for (const w of res.warnings) {
    console.log(w);
  }

  if (!res.passed) {
    console.error(`[ERROR] SBOM 与依赖许可证合规门禁拦截 ${res.violations.length} 处违规 (${res.elapsedMs}ms):`);
    for (const v of res.violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  const sbomHint = emitSbomPath ? `, CycloneDX=${emitSbomPath}` : '';
  console.log(
    `[OK] SBOM 与依赖许可证合规门禁通过 (${res.elapsedMs}ms): workspace=${res.workspaceMemberCount}成员, thirdPartyCrates=${res.thirdPartyCrateCount}, vendoredAssets=${res.vendoredAssetCount}, sbomComponents=${res.sbomComponentCount}${sbomHint}`,
  );
}

const isDirectEntry =
  Boolean(process.argv[1]) && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));
if (isDirectEntry) {
  main();
}
