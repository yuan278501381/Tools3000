#!/usr/bin/env node
/**
 * rollout-helpers.mjs — Tools3000 灰度放量、熔断与零重编全量转正核心纯逻辑模块 (SSOT)
 *
 * 零第三方依赖，供 scripts/rollout.ps1 与自动化单元测试共同复用：
 *   1. SemVer Tag（正式版 vX.Y.Z / 预发布版 vX.Y.Z-(alpha|beta|rc).N）规范化与强校验；
 *   2. 网关管理接口 (/v1/admin/rollout) 请求载荷与参数边界构造（严格对齐 api.tools3000.org 契约）；
 *   3. 不可变 GitHub Release 4 件套完整性核验与 SHA256SUMS.txt 权威哈希提取；
 *   4. 全量转正 PATCH 载荷、双重视角无 Emoji 提交信息及纯文本状态面板渲染。
 */

import fs from 'node:fs';
import { pathToFileURL } from 'node:url';

export const DEFAULT_REPO = 'yuan278501381/Tools3000';
export const DEFAULT_GATEWAY_BASE_URL = 'https://api.tools3000.org';
export const ADMIN_ROLLOUT_PATH = '/v1/admin/rollout';

export const VALID_ACTIONS = Object.freeze([
  'status',
  'set-percent',
  'halt',
  'resume',
  'promote',
  'clear',
  'refresh-beta',
]);

export const VALID_CHANNELS = Object.freeze(['rollout', 'beta']);

const STABLE_TAG_RE = /^v(\d+)\.(\d+)\.(\d+)$/;
const PRERELEASE_TAG_RE = /^v(\d+)\.(\d+)\.(\d+)-(alpha|beta|rc)\.(\d+)$/;
const SHA256_HEX_RE = /^[0-9a-fA-F]{64}$/;

/**
 * 规范化 Release Tag（自动补全前导 v，去除首尾空白）
 */
export function normalizeTag(rawTag) {
  const trimmed = String(rawTag ?? '').trim();
  if (!trimmed) return '';
  if (trimmed.startsWith('V')) {
    return `v${trimmed.slice(1)}`;
  }
  return trimmed.startsWith('v') ? trimmed : `v${trimmed}`;
}

/**
 * 解析 Tools3000 SemVer Tag，非法返回 null
 */
export function parseTag(rawTag) {
  const tag = normalizeTag(rawTag);
  if (!tag) return null;

  let m = STABLE_TAG_RE.exec(tag);
  if (m) {
    const version = `${m[1]}.${m[2]}.${m[3]}`;
    return {
      tag,
      version,
      major: Number(m[1]),
      minor: Number(m[2]),
      patch: Number(m[3]),
      isPreRelease: false,
      preChannel: '',
      preNumber: 0,
    };
  }

  m = PRERELEASE_TAG_RE.exec(tag);
  if (m) {
    const version = `${m[1]}.${m[2]}.${m[3]}-${m[4]}.${m[5]}`;
    return {
      tag,
      version,
      major: Number(m[1]),
      minor: Number(m[2]),
      patch: Number(m[3]),
      isPreRelease: true,
      preChannel: m[4],
      preNumber: Number(m[5]),
    };
  }

  return null;
}

export function isStableTag(rawTag) {
  const parsed = parseTag(rawTag);
  return Boolean(parsed && !parsed.isPreRelease);
}

export function isPreReleaseTag(rawTag) {
  const parsed = parseTag(rawTag);
  return Boolean(parsed && parsed.isPreRelease);
}

/**
 * 校验灰度放量百分比（必须为闭区间 [min, max] 内的整数）
 */
export function validateRolloutPercent(rawValue, { min = 0, max = 100 } = {}) {
  if (rawValue === null || rawValue === undefined || rawValue === '') {
    throw new Error(`缺少必需参数 Percent（期望 ${min}..${max} 之间的整数）`);
  }
  let num;
  if (typeof rawValue === 'number') {
    num = rawValue;
  } else if (typeof rawValue === 'string') {
    const trimmed = rawValue.trim();
    if (!/^-?\d+$/.test(trimmed)) {
      throw new Error(`无效的灰度百分比 '${rawValue}'：必须为 ${min}..${max} 之间的整数`);
    }
    num = Number.parseInt(trimmed, 10);
  } else {
    throw new Error(`无效的灰度百分比类型：期望 ${min}..${max} 之间的整数`);
  }

  if (!Number.isInteger(num) || num < min || num > max) {
    throw new Error(`灰度百分比越界 (${num})：允许范围为 ${min}..${max} 之间的整数`);
  }
  return num;
}

/**
 * 校验并规范化网关基址（去除尾部斜杠，仅允许 http/https）
 */
export function normalizeGatewayBaseUrl(rawUrl) {
  const candidate = String(rawUrl ?? '').trim() || DEFAULT_GATEWAY_BASE_URL;
  let parsed;
  try {
    parsed = new URL(candidate);
  } catch {
    throw new Error(`无效的网关基址 URL: '${candidate}'`);
  }
  if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
    throw new Error(`网关基址仅支持 http/https 协议，当前为: '${parsed.protocol}'`);
  }
  return candidate.replace(/\/+$/, '');
}

/**
 * 校验网关操作通道（rollout | beta）
 */
export function normalizeChannel(rawChannel, fallback = 'rollout') {
  const val = String(rawChannel ?? '').trim().toLowerCase() || fallback;
  if (!VALID_CHANNELS.includes(val)) {
    throw new Error(`无效的通道 '${rawChannel}'：仅支持 ${VALID_CHANNELS.join(' | ')}`);
  }
  return val;
}

/**
 * 根据 rollout.ps1 参数构造严格的 /v1/admin/rollout 请求契约
 */
export function buildRolloutRequest({
  action,
  tag = '',
  percent = null,
  channel = 'rollout',
  reason = '',
} = {}) {
  const act = String(action ?? '').trim().toLowerCase();
  if (!VALID_ACTIONS.includes(act)) {
    throw new Error(`不支持的操作 Action '${action}'：允许值 ${VALID_ACTIONS.join(' | ')}`);
  }

  switch (act) {
    case 'status':
      return {
        method: 'GET',
        path: ADMIN_ROLLOUT_PATH,
        body: null,
      };

    case 'set-percent': {
      const pct = validateRolloutPercent(percent, { min: 0, max: 100 });
      const normalizedTag = normalizeTag(tag);
      if (normalizedTag) {
        if (!isStableTag(normalizedTag)) {
          throw new Error(
            `set-percent 指定目标版本必须为正式 SemVer (vX.Y.Z)，禁止对预发布版执行稳定灰度：'${tag}'`,
          );
        }
        return {
          method: 'POST',
          path: ADMIN_ROLLOUT_PATH,
          body: {
            action: 'set',
            targetTag: normalizedTag,
            percent: pct,
            halted: false,
          },
        };
      }
      return {
        method: 'POST',
        path: ADMIN_ROLLOUT_PATH,
        body: {
          action: 'percent',
          percent: pct,
        },
      };
    }

    case 'halt': {
      const ch = normalizeChannel(channel, 'rollout');
      const trimmedReason = String(reason ?? '').trim();
      return {
        method: 'POST',
        path: ADMIN_ROLLOUT_PATH,
        body: {
          action: 'halt',
          channel: ch,
          reason: trimmedReason,
        },
      };
    }

    case 'resume': {
      const ch = normalizeChannel(channel, 'rollout');
      return {
        method: 'POST',
        path: ADMIN_ROLLOUT_PATH,
        body: {
          action: 'resume',
          channel: ch,
        },
      };
    }

    case 'promote': {
      const normalizedTag = normalizeTag(tag);
      if (!normalizedTag || !isStableTag(normalizedTag)) {
        throw new Error(
          `promote 必须提供正式稳定版 Tag (vX.Y.Z)，当前值：'${tag}'`,
        );
      }
      return {
        method: 'POST',
        path: ADMIN_ROLLOUT_PATH,
        body: {
          action: 'promote',
          targetTag: normalizedTag,
        },
      };
    }

    case 'clear':
      return {
        method: 'POST',
        path: ADMIN_ROLLOUT_PATH,
        body: {
          action: 'clear',
        },
      };

    case 'refresh-beta': {
      const normalizedTag = normalizeTag(tag);
      if (!normalizedTag || !isPreReleaseTag(normalizedTag)) {
        throw new Error(
          `refresh-beta 必须提供预发布版 Tag (vX.Y.Z-(alpha|beta|rc).N)，当前值：'${tag}'`,
        );
      }
      return {
        method: 'POST',
        path: ADMIN_ROLLOUT_PATH,
        body: {
          action: 'refresh-beta',
          targetTag: normalizedTag,
        },
      };
    }

    default:
      throw new Error(`未实现的操作 Action: '${act}'`);
  }
}

/**
 * 计算目标 Tag 对应的官方 4 件套资产标准文件名
 */
export function getExpectedReleaseAssetNames(rawTag, arch = 'x64') {
  const parsed = parseTag(rawTag);
  if (!parsed) {
    throw new Error(`无效的 Release Tag: '${rawTag}'`);
  }
  const normalizedArch = arch === 'arm64' ? 'arm64' : 'x64';
  const setup = normalizedArch === 'arm64'
    ? `Tools3000-${parsed.tag}-Setup-arm64.exe`
    : `Tools3000-${parsed.tag}-Setup.exe`;
  const portable = `Tools3000-${parsed.tag}-win-${normalizedArch}-portable.zip`;
  return {
    tag: parsed.tag,
    version: parsed.version,
    setup,
    portable,
    checksums: 'SHA256SUMS.txt',
    signature: 'SHA256SUMS.txt.sig',
  };
}

/**
 * 核验 GitHub Release 对象是否满足全量转正的不可变 4 件套完整性前置条件
 */
export function validateReleaseForPromotion(releaseObj, expectedTag, arch = 'x64') {
  const normalizedTag = normalizeTag(expectedTag);
  if (!isStableTag(normalizedTag)) {
    throw new Error(`全量转正仅允许正式 SemVer Tag (vX.Y.Z)，当前值：'${expectedTag}'`);
  }
  if (!releaseObj || typeof releaseObj !== 'object') {
    throw new Error(`GitHub Release ${normalizedTag} 数据为空或无效`);
  }
  if (!releaseObj.id) {
    throw new Error(`GitHub Release ${normalizedTag} 缺少 release id`);
  }
  if (releaseObj.tag_name !== normalizedTag) {
    throw new Error(
      `GitHub Release tag_name 不匹配：expected=${normalizedTag}, actual=${releaseObj.tag_name}`,
    );
  }
  if (releaseObj.draft === true) {
    throw new Error(`GitHub Release ${normalizedTag} 仍处于草稿状态 (draft=true)，禁止直接转正`);
  }

  const assets = Array.isArray(releaseObj.assets) ? releaseObj.assets : [];
  const assetByName = new Map();
  for (const asset of assets) {
    if (asset && typeof asset.name === 'string') {
      assetByName.set(asset.name, asset);
    }
  }

  const expected = getExpectedReleaseAssetNames(normalizedTag, arch);
  const requiredEntries = [
    ['setup', expected.setup],
    ['portable', expected.portable],
    ['checksums', expected.checksums],
    ['signature', expected.signature],
  ];

  const missing = [];
  const invalid = [];
  const resolved = {};

  for (const [slot, name] of requiredEntries) {
    const found = assetByName.get(name);
    if (!found) {
      missing.push(name);
      continue;
    }
    if (found.state && found.state !== 'uploaded') {
      invalid.push(`${name}(state=${found.state})`);
      continue;
    }
    if (typeof found.size !== 'number' || found.size <= 0) {
      invalid.push(`${name}(size=${found.size})`);
      continue;
    }
    resolved[slot] = {
      id: found.id,
      name: found.name,
      size: found.size,
      browserDownloadUrl: found.browser_download_url || '',
      apiUrl: found.url || '',
    };
  }

  if (missing.length > 0) {
    throw new Error(
      `GitHub Release ${normalizedTag} 4 件套不完整，缺少必需资产：${missing.join(', ')}`,
    );
  }
  if (invalid.length > 0) {
    throw new Error(
      `GitHub Release ${normalizedTag} 存在未就绪或空资产：${invalid.join(', ')}`,
    );
  }

  return {
    id: releaseObj.id,
    tagName: releaseObj.tag_name,
    version: expected.version,
    htmlUrl: releaseObj.html_url || '',
    prerelease: Boolean(releaseObj.prerelease),
    immutable: Boolean(releaseObj.immutable),
    assets: resolved,
  };
}

/**
 * 解析标准 SHA256SUMS.txt 文本为 { [fileName]: sha256Lower } 映射
 */
export function parseSha256Sums(manifestText) {
  const clean = String(manifestText ?? '').replace(/^\uFEFF/, '');
  const map = Object.create(null);
  let count = 0;

  for (const rawLine of clean.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const match = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line);
    if (!match) {
      throw new Error(`SHA256SUMS.txt 存在无法解析的非法行：'${line}'`);
    }
    const shaLower = match[1].toLowerCase();
    const fileName = match[2].trim();
    if (!fileName) {
      throw new Error(`SHA256SUMS.txt 存在缺少文件名的条目：'${line}'`);
    }
    if (Object.prototype.hasOwnProperty.call(map, fileName) && map[fileName] !== shaLower) {
      throw new Error(`SHA256SUMS.txt 中存在冲突的重复文件名条目：'${fileName}'`);
    }
    map[fileName] = shaLower;
    count += 1;
  }

  if (count === 0) {
    throw new Error('SHA256SUMS.txt 为空，未包含任何校验和条目');
  }
  return map;
}

/**
 * 从权威 SHA256SUMS.txt 提取指定版本的安装包与便携包 SHA-256
 */
export function extractAuthoritativeHashesFromManifest(manifestText, rawTag, arch = 'x64') {
  const expected = getExpectedReleaseAssetNames(rawTag, arch);
  const hashes = parseSha256Sums(manifestText);
  const setupSha = hashes[expected.setup];
  const portableSha = hashes[expected.portable];

  if (!setupSha || !SHA256_HEX_RE.test(setupSha)) {
    throw new Error(`SHA256SUMS.txt 缺少安装包哈希条目：${expected.setup}`);
  }
  if (!portableSha || !SHA256_HEX_RE.test(portableSha)) {
    throw new Error(`SHA256SUMS.txt 缺少便携包哈希条目：${expected.portable}`);
  }

  return {
    tag: expected.tag,
    version: expected.version,
    setupFileName: expected.setup,
    setupSha256: setupSha,
    setupSha256Upper: setupSha.toUpperCase(),
    portableFileName: expected.portable,
    portableSha256: portableSha,
  };
}

/**
 * 构造 GitHub Release 不可变元数据全量转正 PATCH 载荷
 */
export function buildGitHubPromotePatchPayload() {
  return {
    prerelease: false,
    make_latest: 'true',
  };
}

/**
 * 构造零重编转正同步包管理器清单的双视角中文 Git 提交信息（100% 零 Emoji）
 */
export function buildManifestPromoteCommitMessage(rawTag) {
  const normalizedTag = normalizeTag(rawTag);
  if (!isStableTag(normalizedTag)) {
    throw new Error(`无效的正式版 Tag: '${rawTag}'`);
  }
  return [
    `同步 ${normalizedTag} 零重编全量转正 Scoop Bucket 与 Winget 清单`,
    '',
    '[业务角度]',
    `- 将灰度验证通过的 Tools3000 ${normalizedTag} 正式全量转正，并同步更新 Scoop Bucket 与 Winget 官方安装清单`,
    '',
    '[技术角度]',
    '- 直接从已发布的不可变 GitHub Release 权威 SHA256SUMS.txt 提取哈希并经 update-package-manifests.ps1 幂等生成，零重编保证二进制与校验和 100% 一致',
  ].join('\n');
}

/**
 * 将网关 /v1/admin/rollout 响应渲染为无 Emoji 纯文本运维摘要
 */
export function formatRolloutStatusSummary(payload) {
  if (!payload || typeof payload !== 'object') {
    return '[INFO] 网关未返回可解析的灰度状态对象';
  }

  const root = payload.state && typeof payload.state === 'object'
    ? payload.state
    : payload.rollout && typeof payload.rollout === 'object'
      ? payload
      : payload;

  const lines = [];
  lines.push('=== Tools3000 Update Gateway Rollout Status ===');

  const stableTag = payload.stableTag || payload.stable?.tag || root.stableTag || root.latestTag || '';
  if (stableTag) {
    lines.push(`  Stable Baseline : ${stableTag}`);
  }

  const rolloutObj = payload.rollout && typeof payload.rollout === 'object' ? payload.rollout : root;
  const targetTag = rolloutObj.targetTag || rolloutObj.tag || '';
  const percent = rolloutObj.percent;
  const halted = rolloutObj.halted;
  const haltReason = rolloutObj.haltReason || rolloutObj.reason || '';

  if (targetTag) {
    const pctText = typeof percent === 'number' ? `${percent}%` : 'n/a';
    const statusText = halted ? 'HALTED' : 'ACTIVE';
    lines.push(`  Staged Rollout  : ${targetTag} | percent=${pctText} | state=${statusText}`);
    if (haltReason) {
      lines.push(`  Rollout Reason  : ${haltReason}`);
    }
  } else {
    lines.push('  Staged Rollout  : none (100% on stable baseline)');
  }

  const betaObj = payload.beta && typeof payload.beta === 'object' ? payload.beta : null;
  if (betaObj) {
    const betaTag = betaObj.targetTag || betaObj.tag || 'none';
    const betaState = betaObj.halted ? 'HALTED' : 'ACTIVE';
    lines.push(`  Beta Channel    : ${betaTag} | state=${betaState}`);
    if (betaObj.haltReason || betaObj.reason) {
      lines.push(`  Beta Reason     : ${betaObj.haltReason || betaObj.reason}`);
    }
  } else if (payload.betaTag || payload.betaHalted !== undefined) {
    const betaTag = payload.betaTag || 'none';
    const betaState = payload.betaHalted ? 'HALTED' : 'ACTIVE';
    lines.push(`  Beta Channel    : ${betaTag} | state=${betaState}`);
  }

  const updatedAt = payload.updatedAt || root.updatedAt || '';
  if (updatedAt) {
    lines.push(`  Updated At      : ${updatedAt}`);
  }

  if (payload.message) {
    lines.push(`  Gateway Message : ${payload.message}`);
  }

  return lines.join('\n');
}

function parseCliFlags(argv) {
  const flags = {};
  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (token.startsWith('--')) {
      const key = token.slice(2);
      const next = argv[i + 1];
      if (next !== undefined && !next.startsWith('--')) {
        flags[key] = next;
        i += 1;
      } else {
        flags[key] = true;
      }
    }
  }
  return flags;
}

function readStdinUtf8() {
  return fs.readFileSync(0, 'utf8');
}

function runCli(argv) {
  const [cmd, ...rest] = argv;
  const flags = parseCliFlags(rest);

  switch (cmd) {
    case 'build-request': {
      const req = buildRolloutRequest({
        action: flags.action,
        tag: flags.tag || '',
        percent: flags.percent !== undefined ? flags.percent : null,
        channel: flags.channel || 'rollout',
        reason: flags.reason || '',
      });
      const baseUrl = normalizeGatewayBaseUrl(flags['gateway-base-url']);
      process.stdout.write(JSON.stringify({
        ...req,
        baseUrl,
        url: `${baseUrl}${req.path}`,
      }));
      return;
    }

    case 'validate-release': {
      const raw = readStdinUtf8();
      const parsed = JSON.parse(raw);
      const result = validateReleaseForPromotion(parsed, flags.tag, flags.arch || 'x64');
      process.stdout.write(JSON.stringify(result));
      return;
    }

    case 'parse-sha256sums': {
      const raw = readStdinUtf8();
      const result = extractAuthoritativeHashesFromManifest(raw, flags.tag, flags.arch || 'x64');
      process.stdout.write(JSON.stringify(result));
      return;
    }

    case 'promote-commit-msg': {
      process.stdout.write(buildManifestPromoteCommitMessage(flags.tag));
      return;
    }

    case 'format-status': {
      const raw = readStdinUtf8().trim();
      const parsed = raw ? JSON.parse(raw) : null;
      process.stdout.write(`${formatRolloutStatusSummary(parsed)}\n`);
      return;
    }

    default:
      throw new Error(
        `未知子命令 '${cmd || ''}'；支持: build-request | validate-release | parse-sha256sums | promote-commit-msg | format-status`,
      );
  }
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;

if (isEntrypoint) {
  try {
    runCli(process.argv.slice(2));
  } catch (err) {
    console.error(`[ERROR] ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
