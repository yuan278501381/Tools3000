// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 Staged Rollout & Beta Channel Policy Engine
// High-cohesion policy state, SemVer prerelease validation, mirror enrichment,
// Edge Cache invalidation, and /v1/admin/rollout handlers.
//
// Copyright (c) 2026 Yy1 (yuan278501381). GPL-3.0 License.
//
// Zero-PII Contract:
// - Never reads or stores IP addresses, cookies, User-Agent, or client identity.
// - Rollout bucket selection runs 100% locally on the client; the gateway only
//   broadcasts public rollout percentages and release metadata.
// ─────────────────────────────────────────────────────────────────────────────

export const DEFAULT_OWNER = 'yuan278501381';
export const DEFAULT_REPO = 'Tools3000';
export const DEFAULT_CACHE_TTL_SEC = 300;
export const POLICY_EDGE_CACHE_TTL_SEC = 5;
export const ROLLOUT_POLICY_SCHEMA_VERSION = 1;
export const MAX_PLAUSIBLE_MAJOR_VERSION = 20;
export const MAX_RELEASE_BODY_CHARS = 8192;
export const MAX_HALT_REASON_CHARS = 240;

export const RELEASE_CACHE_KEY = 'latest_release_v1';
export const BETA_RELEASE_CACHE_KEY = 'beta_release_v1';
export const ROLLOUT_POLICY_CACHE_KEY = 'rollout_policy_v1';
export const PUBLIC_STATS_CACHE_URL = 'https://api.tools3000.org/__internal/public-stats-v3';

// Cloudflare 官方加速下载域名白名单（严禁透传任意未授权第三方镜像源）
export const ALLOWED_R2_PUBLIC_ORIGINS = new Set(['https://dl.tools3000.org']);

export const MAX_SEMVER_INPUT_CHARS = 32;

// 严格 SemVer 白名单：支持正式版 X.Y.Z 与预发布版 X.Y.Z-(alpha|beta|rc).N（禁止前导零与超长段）
export const SEMVER_RE = /^(?:0|[1-9]\d?)\.(?:0|[1-9]\d{0,2})\.(?:0|[1-9]\d{0,2})(?:-(?:alpha|beta|rc)\.(?:0|[1-9]\d{0,2}))?$/;
export const PRERELEASE_SUFFIX_RE = /-(?:alpha|beta|rc)\.(?:0|[1-9]\d{0,2})$/i;

export const ALLOWED_UPDATE_CHANNELS = new Set(['stable', 'beta']);
export const ALLOWED_UPDATE_CAPS = new Set(['rollout1']);
export const ALLOWED_POLICY_CHANNELS = new Set(['rollout', 'beta']);
export const ALLOWED_ROLLOUT_ADMIN_ACTIONS = new Set([
  'set',
  'percent',
  'halt',
  'resume',
  'promote',
  'clear',
  'refresh-beta',
]);

const BETA_POLICY_RECORD_KIND = 'beta_policy_v1';
const ROLLOUT_POLICY_RECORD_KIND = 'rollout_policy_v1';

/**
 * 校验并标准化可信的 R2 / 边缘下载加速公开源（仅放行白名单官方域 https://dl.tools3000.org）。
 */
export function resolveTrustedR2PublicOrigin(rawOrEnv) {
  const raw = typeof rawOrEnv === 'string'
    ? rawOrEnv
    : (rawOrEnv && typeof rawOrEnv === 'object' ? rawOrEnv.R2_PUBLIC_ORIGIN : '');
  const normalized = String(raw || '').trim().replace(/\/+$/, '').toLowerCase();
  if (!normalized || !ALLOWED_R2_PUBLIC_ORIGINS.has(normalized)) {
    return '';
  }
  return normalized;
}

/**
 * 校验 Release 路径段是否安全（杜绝路径穿越与异常控制字符）。
 */
export function isSafeReleasePathSegment(seg) {
  if (typeof seg !== 'string') return false;
  const trimmed = seg.trim();
  if (!trimmed || trimmed.length > 160) return false;
  if (trimmed.includes('..') || trimmed.includes('/') || trimmed.includes('\\')) return false;
  for (let i = 0; i < trimmed.length; i++) {
    const code = trimmed.charCodeAt(i);
    if (code <= 0x20 || code === 0x7f || trimmed[i] === '?' || trimmed[i] === '#') {
      return false;
    }
  }
  return true;
}

/**
 * 校验并标准化可信 SemVer 版本号（含正式版与 alpha/beta/rc 预发布版，拦截爬虫脏包与离谱主版本）。
 */
export function parsePlausibleSemVer(raw) {
  if (typeof raw !== 'string') return '';
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > MAX_SEMVER_INPUT_CHARS) {
    return '';
  }
  const cleaned = trimmed.replace(/^v/i, '').toLowerCase();
  if (!SEMVER_RE.test(cleaned)) {
    return '';
  }
  const majorNum = Number.parseInt(cleaned.split('.')[0], 10);
  if (!Number.isFinite(majorNum) || majorNum < 0 || majorNum > MAX_PLAUSIBLE_MAJOR_VERSION) {
    return '';
  }
  return cleaned;
}

/**
 * 判断版本号或 tag 字符串是否属于预发布版本（alpha / beta / rc）。
 */
export function isPreReleaseSemVer(raw) {
  const ver = parsePlausibleSemVer(raw);
  if (ver) {
    return PRERELEASE_SUFFIX_RE.test(ver);
  }
  const text = String(raw || '').trim();
  return /-(?:alpha|beta|rc)\.\d+/i.test(text);
}

/**
 * 标准化 Release Tag（统一返回前导小写 v 的规范 tag，例如 v1.8.0 或 v1.8.0-beta.1）。
 */
export function normalizeReleaseTag(raw) {
  const ver = parsePlausibleSemVer(raw);
  return ver ? `v${ver}` : '';
}

/**
 * 校验 Release 下载/详情 URL 是否严格归属本仓库官方 GitHub Releases 或官方白名单加速镜像。
 * 100% 兼容正式版与预发布版 tag（如 v1.8.0-beta.1）。
 */
export function isTrustedReleaseUrl(rawUrl, owner = DEFAULT_OWNER, repo = DEFAULT_REPO) {
  if (typeof rawUrl !== 'string') return false;
  const trimmed = rawUrl.trim();
  if (!trimmed) return false;
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch {
    return false;
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password) {
    return false;
  }
  const rawPathname = parsed.pathname;
  if (rawPathname.includes('..') || rawPathname.includes('\\')) {
    return false;
  }

  const host = parsed.hostname.toLowerCase();
  const ownerLower = String(owner || DEFAULT_OWNER).toLowerCase();
  const repoLower = String(repo || DEFAULT_REPO).toLowerCase();

  if (host === 'github.com') {
    const parts = rawPathname.split('/').filter(Boolean);
    if (parts.length < 4) return false;
    if (parts[0].toLowerCase() !== ownerLower || parts[1].toLowerCase() !== repoLower || parts[2].toLowerCase() !== 'releases') {
      return false;
    }
    const sub = parts[3].toLowerCase();
    if (sub === 'tag' && parts.length === 5) {
      return isSafeReleasePathSegment(parts[4]) && Boolean(parsePlausibleSemVer(parts[4]));
    }
    if (sub === 'download' && parts.length === 6) {
      return isSafeReleasePathSegment(parts[4]) && Boolean(parsePlausibleSemVer(parts[4])) && isSafeReleasePathSegment(parts[5]);
    }
    return false;
  }

  const origin = parsed.origin.toLowerCase();
  if (ALLOWED_R2_PUBLIC_ORIGINS.has(origin)) {
    const parts = rawPathname.split('/').filter(Boolean);
    if (parts.length !== 3 || parts[0].toLowerCase() !== 'releases') {
      return false;
    }
    return isSafeReleasePathSegment(parts[1]) && Boolean(parsePlausibleSemVer(parts[1])) && isSafeReleasePathSegment(parts[2]);
  }

  return false;
}

/**
 * Strictly sanitize GitHub Release JSON: keep only trusted fields & official download URLs.
 * Preserves prerelease flag and attaches mirror_download_url / mirror_origin when trusted.
 */
export function sanitizeReleasePayload(raw, owner = DEFAULT_OWNER, repo = DEFAULT_REPO, r2PublicOrigin = '') {
  if (!raw || typeof raw !== 'object') return null;
  const tagName = typeof raw.tag_name === 'string' ? raw.tag_name.trim() : '';
  if (!tagName || !isSafeReleasePathSegment(tagName)) return null;

  const expectedDownloadPrefix = `https://github.com/${owner}/${repo}/releases/download/`.toLowerCase();
  const expectedHtmlPrefix = `https://github.com/${owner}/${repo}/releases`.toLowerCase();
  const trustedMirrorOrigin = resolveTrustedR2PublicOrigin(r2PublicOrigin);
  const canBuildMirrorUrls = Boolean(trustedMirrorOrigin) && isSafeReleasePathSegment(tagName);

  let htmlUrl = typeof raw.html_url === 'string' ? raw.html_url.trim() : '';
  if (!htmlUrl.toLowerCase().startsWith(expectedHtmlPrefix)) {
    htmlUrl = `https://github.com/${owner}/${repo}/releases/tag/${encodeURIComponent(tagName)}`;
  }

  const bodyRaw = typeof raw.body === 'string' ? raw.body : '';
  const body = bodyRaw.length > MAX_RELEASE_BODY_CHARS
    ? bodyRaw.slice(0, MAX_RELEASE_BODY_CHARS)
    : bodyRaw;

  const assets = [];
  if (Array.isArray(raw.assets)) {
    for (const a of raw.assets) {
      if (!a || typeof a !== 'object') continue;
      const name = typeof a.name === 'string' ? a.name.trim() : '';
      const dlUrl = typeof a.browser_download_url === 'string' ? a.browser_download_url.trim() : '';
      const size = Number.isFinite(a.size) && a.size >= 0 ? Math.floor(a.size) : 0;
      if (!isSafeReleasePathSegment(name)) {
        continue;
      }
      if (!dlUrl.toLowerCase().startsWith(expectedDownloadPrefix)) {
        continue;
      }
      const assetObj = { name, size, browser_download_url: dlUrl };
      if (canBuildMirrorUrls) {
        assetObj.mirror_download_url = `${trustedMirrorOrigin}/releases/${tagName}/${name}`;
      }
      assets.push(assetObj);
    }
  }

  const prerelease = typeof raw.prerelease === 'boolean'
    ? raw.prerelease
    : isPreReleaseSemVer(tagName);

  const sanitized = {
    tag_name: tagName,
    name: typeof raw.name === 'string' ? raw.name.trim() : tagName,
    html_url: htmlUrl,
    body,
    published_at: typeof raw.published_at === 'string' ? raw.published_at : '',
    prerelease,
    assets,
    gateway: 'tools3000-api',
  };
  if (typeof raw.cached_at === 'string' && raw.cached_at) {
    sanitized.cached_at = raw.cached_at;
  }
  if (canBuildMirrorUrls) {
    sanitized.mirror_origin = trustedMirrorOrigin;
  }
  return sanitized;
}

/**
 * 对任意 Release 对象执行净化与官方加速镜像 URL 增强（始终附带 gateway: "tools3000-api"）。
 */
export function enrichReleaseAssetsWithMirror(releaseObj, owner = DEFAULT_OWNER, repo = DEFAULT_REPO, r2PublicOrigin = '') {
  return sanitizeReleasePayload(releaseObj, owner, repo, r2PublicOrigin);
}

/**
 * 校验 Release 资产完整性：必须同时包含 SHA256SUMS.txt、SHA256SUMS.txt.sig 以及至少一个有效安装包/便携包。
 */
export function validateReleaseAssetsComplete(releaseObj) {
  const assets = Array.isArray(releaseObj?.assets) ? releaseObj.assets : [];
  const names = new Set(assets.map((a) => (a && typeof a.name === 'string' ? a.name.trim() : '')).filter(Boolean));
  const missing = [];
  if (!names.has('SHA256SUMS.txt')) {
    missing.push('SHA256SUMS.txt');
  }
  if (!names.has('SHA256SUMS.txt.sig')) {
    missing.push('SHA256SUMS.txt.sig');
  }
  const hasPackage = [...names].some((name) => /\.(?:exe|zip)$/i.test(name));
  if (!hasPackage) {
    missing.push('package(.exe|.zip)');
  }
  return {
    ok: missing.length === 0,
    missing,
  };
}

/**
 * Parse release tag from GitHub /releases/latest 302 Location header (immune to API 403 rate limits).
 */
export function parseTagFromReleaseRedirect(location) {
  if (typeof location !== 'string' || !location) return '';
  const m = location.match(/\/releases\/tag\/([^/?#]+)/i);
  if (!m) return '';
  const tag = decodeURIComponent(m[1]).trim();
  const ver = parsePlausibleSemVer(tag);
  return ver ? `v${ver}` : '';
}

/**
 * Build trusted official release payload from a release tag + SHA256SUMS.txt manifest (zero GitHub API quota cost).
 * Supports both stable tags (v1.8.0) and prerelease tags (v1.8.0-beta.1).
 */
export function buildReleasePayloadFromChecksums(
  tagName,
  sha256SumsText,
  owner = DEFAULT_OWNER,
  repo = DEFAULT_REPO,
  r2PublicOrigin = ''
) {
  const ver = parsePlausibleSemVer(tagName);
  if (!ver) return null;
  const tag = `v${ver}`;
  const baseDownload = `https://github.com/${owner}/${repo}/releases/download/${tag}`;
  const seen = new Set();
  const assets = [];

  if (typeof sha256SumsText === 'string' && sha256SumsText.trim()) {
    for (const rawLine of sha256SumsText.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line) continue;
      const m = line.match(/^[0-9a-fA-F]{64}\s+\*?(.+)$/);
      if (!m) continue;
      const name = m[1].trim();
      if (!isSafeReleasePathSegment(name)) continue;
      if (seen.has(name)) continue;
      seen.add(name);
      assets.push({
        name,
        size: 0,
        browser_download_url: `${baseDownload}/${name}`,
      });
    }
  }

  const standardFallbackNames = [
    `Tools3000-${tag}-Setup.exe`,
    `Tools3000-${tag}-win-x64-portable.zip`,
    'SHA256SUMS.txt',
    'SHA256SUMS.txt.sig',
  ];
  for (const name of standardFallbackNames) {
    if (!seen.has(name)) {
      seen.add(name);
      assets.push({
        name,
        size: 0,
        browser_download_url: `${baseDownload}/${name}`,
      });
    }
  }

  return sanitizeReleasePayload({
    tag_name: tag,
    name: `Tools3000 ${tag}`,
    html_url: `https://github.com/${owner}/${repo}/releases/tag/${tag}`,
    body: '',
    published_at: '',
    prerelease: isPreReleaseSemVer(ver),
    assets,
  }, owner, repo, r2PublicOrigin);
}

/**
 * 解析 GET /v1/latest 的通道与能力模式：
 * - 旧客户端（未传 cap=rollout1 且未传 ch=beta）严格走 legacy，绝不暴露灰度或 Beta 策略；
 * - 新客户端（携带 cap=rollout1 或 ch=beta）返回带 t3k_policy 的双轨响应，按通道独立缓存。
 */
export function parseLatestRequestMode(searchParams) {
  const rawCh = (searchParams && typeof searchParams.get === 'function'
    ? (searchParams.get('ch') || '')
    : '').trim().toLowerCase();
  const rawCap = (searchParams && typeof searchParams.get === 'function'
    ? (searchParams.get('cap') || '')
    : '').trim().toLowerCase();

  const channel = ALLOWED_UPDATE_CHANNELS.has(rawCh) ? rawCh : 'stable';
  const hasRolloutCap = ALLOWED_UPDATE_CAPS.has(rawCap);
  const wantsPolicy = hasRolloutCap || channel === 'beta';
  const variant = !wantsPolicy
    ? 'legacy'
    : (channel === 'beta' ? 'policy-beta' : 'policy-stable');

  return {
    channel,
    hasRolloutCap,
    wantsPolicy,
    variant,
  };
}

/**
 * 构造按变体 (legacy / policy-stable / policy-beta) 与镜像开关严格隔离的内部 Edge Cache URL。
 */
export function getReleaseEdgeCacheUrl(owner, repo, variant = 'legacy', hasMirror = false) {
  const base = `https://api.tools3000.org/__internal/release-cache/${owner}/${repo}`;
  const mirrorSuffix = hasMirror ? '/r2' : '';
  if (variant === 'policy-stable' || variant === 'policy-beta') {
    return `${base}/${variant}${mirrorSuffix}`;
  }
  return `${base}${mirrorSuffix}`;
}

/**
 * 返回需要同步清除的全部 Release Edge Cache URL（覆盖 legacy、policy-stable、policy-beta 与 r2 组合）。
 */
export function getAllReleaseEdgeCacheUrls(owner = DEFAULT_OWNER, repo = DEFAULT_REPO) {
  return [
    getReleaseEdgeCacheUrl(owner, repo, 'legacy', false),
    getReleaseEdgeCacheUrl(owner, repo, 'legacy', true),
    getReleaseEdgeCacheUrl(owner, repo, 'policy-stable', false),
    getReleaseEdgeCacheUrl(owner, repo, 'policy-stable', true),
    getReleaseEdgeCacheUrl(owner, repo, 'policy-beta', false),
    getReleaseEdgeCacheUrl(owner, repo, 'policy-beta', true),
  ];
}

/**
 * 原子清除全部 Release 边缘缓存键（可选同步清除 /v1/public-stats 缓存），确保熔断与晋升秒级生效。
 */
export async function purgeAllReleaseEdgeCaches(edgeCache, owner = DEFAULT_OWNER, repo = DEFAULT_REPO, options = {}) {
  if (!edgeCache || typeof edgeCache.delete !== 'function') return [];
  const { includePublicStats = false } = options || {};
  const targets = [...getAllReleaseEdgeCacheUrls(owner, repo)];
  if (includePublicStats) {
    targets.push(PUBLIC_STATS_CACHE_URL);
  }
  await Promise.all(
    targets.map((targetUrl) => edgeCache.delete(new Request(targetUrl)).catch(() => false))
  );
  return targets;
}

export function sanitizeHaltReason(raw) {
  if (typeof raw !== 'string') return '';
  return raw
    .replace(/\p{Extended_Pictographic}/gu, '')
    .replace(/[\r\n\t]+/g, ' ')
    .trim()
    .slice(0, MAX_HALT_REASON_CHARS);
}

/**
 * 严格解析 D1 中的 rollout_policy_v1 记录；自动过滤结构不匹配的旧/占位数据并动态注入镜像 URL。
 */
export function parseRolloutPolicyRow(row, owner = DEFAULT_OWNER, repo = DEFAULT_REPO, r2PublicOrigin = '') {
  if (!row || typeof row.payload !== 'string' || !row.payload.trim()) return null;
  let parsed;
  try {
    parsed = JSON.parse(row.payload);
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return null;

  const targetTag = normalizeReleaseTag(parsed.targetTag);
  const percent = Number(parsed.percent);
  if (!targetTag || !Number.isInteger(percent) || percent < 0 || percent > 100) {
    return null;
  }
  if (!parsed.release || typeof parsed.release !== 'object') {
    return null;
  }
  const enrichedRelease = enrichReleaseAssetsWithMirror(parsed.release, owner, repo, r2PublicOrigin);
  if (!enrichedRelease) return null;

  const updatedAtUnix = Number.isFinite(Number(parsed.updatedAtUnix))
    ? Math.floor(Number(parsed.updatedAtUnix))
    : Math.floor(Number(row.updated_at || 0));

  return {
    targetTag,
    percent,
    halted: parsed.halted === true,
    haltReason: sanitizeHaltReason(parsed.haltReason || ''),
    updatedAtUnix,
    release: enrichedRelease,
  };
}

/**
 * 严格解析 D1 中的 beta_release_v1 记录（区分活跃预发布、负缓存空哨兵与非法/异构记录）。
 */
export function parseBetaPolicyRow(row, owner = DEFAULT_OWNER, repo = DEFAULT_REPO, r2PublicOrigin = '') {
  if (!row || typeof row.payload !== 'string' || !row.payload.trim()) {
    return { valid: false, isSentinel: false, record: null, updatedAt: 0 };
  }
  let parsed;
  try {
    parsed = JSON.parse(row.payload);
  } catch {
    return { valid: false, isSentinel: false, record: null, updatedAt: 0 };
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return { valid: false, isSentinel: false, record: null, updatedAt: 0 };
  }
  const hasBetaShape = parsed._kind === BETA_POLICY_RECORD_KIND || Object.prototype.hasOwnProperty.call(parsed, 'targetTag');
  if (!hasBetaShape) {
    return { valid: false, isSentinel: false, record: null, updatedAt: 0 };
  }

  const rowUpdatedAt = Math.floor(Number(row.updated_at || 0));
  const updatedAtUnix = Number.isFinite(Number(parsed.updatedAtUnix))
    ? Math.floor(Number(parsed.updatedAtUnix))
    : rowUpdatedAt;

  // 负缓存空哨兵：GitHub 当前暂无非 draft 预发布版
  if (!parsed.targetTag || !parsed.release) {
    return {
      valid: true,
      isSentinel: true,
      record: null,
      updatedAt: rowUpdatedAt || updatedAtUnix,
    };
  }

  const targetTag = normalizeReleaseTag(parsed.targetTag);
  if (!targetTag) {
    return { valid: false, isSentinel: false, record: null, updatedAt: rowUpdatedAt };
  }
  const enrichedRelease = enrichReleaseAssetsWithMirror(
    { ...parsed.release, prerelease: true },
    owner,
    repo,
    r2PublicOrigin
  );
  if (!enrichedRelease) {
    return { valid: false, isSentinel: false, record: null, updatedAt: rowUpdatedAt };
  }

  return {
    valid: true,
    isSentinel: false,
    updatedAt: rowUpdatedAt || updatedAtUnix,
    record: {
      targetTag,
      halted: parsed.halted === true,
      haltReason: sanitizeHaltReason(parsed.haltReason || ''),
      updatedAtUnix,
      release: enrichedRelease,
    },
  };
}

function serializeRolloutRecord(record) {
  return JSON.stringify({
    _kind: ROLLOUT_POLICY_RECORD_KIND,
    targetTag: record.targetTag,
    percent: record.percent,
    halted: record.halted === true,
    haltReason: sanitizeHaltReason(record.haltReason || ''),
    updatedAtUnix: record.updatedAtUnix,
    release: record.release,
  });
}

function serializeBetaRecord(record, nowSec) {
  if (!record) {
    return JSON.stringify({
      _kind: BETA_POLICY_RECORD_KIND,
      targetTag: '',
      halted: false,
      haltReason: '',
      updatedAtUnix: nowSec,
      release: null,
    });
  }
  return JSON.stringify({
    _kind: BETA_POLICY_RECORD_KIND,
    targetTag: record.targetTag,
    halted: record.halted === true,
    haltReason: sanitizeHaltReason(record.haltReason || ''),
    updatedAtUnix: record.updatedAtUnix,
    release: record.release,
  });
}

export function summarizeRolloutPolicy(rollout) {
  if (!rollout) return null;
  return {
    targetTag: rollout.targetTag,
    percent: rollout.percent,
    halted: rollout.halted === true,
    haltReason: rollout.haltReason || '',
    updatedAtUnix: rollout.updatedAtUnix,
    assetCount: Array.isArray(rollout.release?.assets) ? rollout.release.assets.length : 0,
  };
}

export function summarizeBetaPolicy(beta) {
  if (!beta) return null;
  return {
    targetTag: beta.targetTag,
    halted: beta.halted === true,
    haltReason: beta.haltReason || '',
    updatedAtUnix: beta.updatedAtUnix,
    assetCount: Array.isArray(beta.release?.assets) ? beta.release.assets.length : 0,
  };
}

/**
 * 组装面向新版客户端（cap=rollout1 或 ch=beta）的完整响应体：
 * 顶层保持与 latest_release_v1 100% 一致的稳定版 Release 字段，额外附加 t3k_policy 对象。
 */
export function composeLatestPolicyResponse(
  stableReleaseObj,
  { channel = 'stable', rollout = null, beta = null } = {},
  owner = DEFAULT_OWNER,
  repo = DEFAULT_REPO,
  r2PublicOrigin = ''
) {
  const enrichedStable = enrichReleaseAssetsWithMirror(stableReleaseObj, owner, repo, r2PublicOrigin);
  if (!enrichedStable) return null;

  const normalizedChannel = channel === 'beta' ? 'beta' : 'stable';
  const enrichedRollout = rollout && rollout.release
    ? {
        targetTag: rollout.targetTag,
        percent: rollout.percent,
        halted: rollout.halted === true,
        haltReason: rollout.haltReason || '',
        updatedAtUnix: rollout.updatedAtUnix,
        release: enrichReleaseAssetsWithMirror(rollout.release, owner, repo, r2PublicOrigin),
      }
    : null;
  const enrichedBeta = beta && beta.release
    ? {
        targetTag: beta.targetTag,
        halted: beta.halted === true,
        haltReason: beta.haltReason || '',
        updatedAtUnix: beta.updatedAtUnix,
        release: enrichReleaseAssetsWithMirror(
          { ...beta.release, prerelease: true },
          owner,
          repo,
          r2PublicOrigin
        ),
      }
    : null;

  return {
    ...enrichedStable,
    t3k_policy: {
      schema: ROLLOUT_POLICY_SCHEMA_VERSION,
      channel: normalizedChannel,
      stableTag: enrichedStable.tag_name,
      rollout: enrichedRollout && enrichedRollout.release ? enrichedRollout : null,
      beta: enrichedBeta && enrichedBeta.release ? enrichedBeta : null,
    },
  };
}

/**
 * 判定免登录反馈是否来自预发布/Beta 客户端，命中时在 GitHub Issue 自动附加 'beta' 标签。
 */
export function shouldTagFeedbackAsBeta(rawBodyObj) {
  if (!rawBodyObj || typeof rawBodyObj !== 'object' || Array.isArray(rawBodyObj)) {
    return false;
  }
  const envObj = (rawBodyObj.environment && typeof rawBodyObj.environment === 'object' && !Array.isArray(rawBodyObj.environment))
    ? rawBodyObj.environment
    : null;
  if (!envObj) {
    return false;
  }
  if (envObj.isPreRelease === true) {
    return true;
  }
  if (typeof envObj.updateChannel === 'string' && envObj.updateChannel.trim().toLowerCase() === 'beta') {
    return true;
  }
  if (typeof envObj.appVersion === 'string' && /-(?:alpha|beta|rc)\.\d+/i.test(envObj.appVersion.trim())) {
    return true;
  }
  return false;
}

// ─────────────────────────────────────────────────────────────────────────────
// D1 Cache Table Helpers & GitHub Upstream Fetching
// ─────────────────────────────────────────────────────────────────────────────

export async function readCacheRowFromD1(db, cacheKey) {
  if (!db) return null;
  try {
    return await db
      .prepare('SELECT payload, etag, updated_at FROM release_cache WHERE cache_key = ?1')
      .bind(cacheKey)
      .first();
  } catch {
    return null;
  }
}

export async function upsertCacheRowInD1(db, cacheKey, payloadText, etag, updatedAt) {
  if (!db) return;
  await db
    .prepare(
      'INSERT INTO release_cache (cache_key, payload, etag, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(cache_key) DO UPDATE SET payload = excluded.payload, etag = excluded.etag, updated_at = excluded.updated_at'
    )
    .bind(cacheKey, payloadText, etag || '', updatedAt)
    .run();
}

export async function deleteCacheRowInD1(db, cacheKey) {
  if (!db) return;
  await db
    .prepare('DELETE FROM release_cache WHERE cache_key = ?1')
    .bind(cacheKey)
    .run();
}

export async function readPolicyStateFromD1(db, owner = DEFAULT_OWNER, repo = DEFAULT_REPO, r2PublicOrigin = '') {
  if (!db) {
    return { stableTag: '', rollout: null, beta: null, betaState: { valid: false, isSentinel: false, record: null, updatedAt: 0 } };
  }
  const [stableRow, rolloutRow, betaRow] = await Promise.all([
    readCacheRowFromD1(db, RELEASE_CACHE_KEY),
    readCacheRowFromD1(db, ROLLOUT_POLICY_CACHE_KEY),
    readCacheRowFromD1(db, BETA_RELEASE_CACHE_KEY),
  ]);

  let stableTag = '';
  if (stableRow && typeof stableRow.payload === 'string') {
    try {
      const parsed = JSON.parse(stableRow.payload);
      stableTag = normalizeReleaseTag(parsed && parsed.tag_name);
    } catch {
      stableTag = '';
    }
  }

  const rollout = parseRolloutPolicyRow(rolloutRow, owner, repo, r2PublicOrigin);
  const betaState = parseBetaPolicyRow(betaRow, owner, repo, r2PublicOrigin);
  return {
    stableTag,
    rollout,
    beta: betaState.record,
    betaState,
  };
}

function buildGitHubHeaders(env) {
  const headers = {
    'Accept': 'application/vnd.github+json',
    'X-GitHub-Api-Version': '2022-11-28',
    'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)',
  };
  if (env && env.GITHUB_TOKEN) {
    headers['Authorization'] = `Bearer ${env.GITHUB_TOKEN}`;
  }
  return headers;
}

/**
 * 从 GitHub 按精确 Tag 拉取真实 Release 并校验非 draft。
 */
export async function fetchGitHubReleaseByTag(tag, env, fetchImpl = fetch) {
  const normalizedTag = normalizeReleaseTag(tag);
  if (!normalizedTag) {
    return { ok: false, status: 400, error: 'invalid_target_tag' };
  }
  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
  const url = `https://api.github.com/repos/${owner}/${repo}/releases/tags/${encodeURIComponent(normalizedTag)}`;

  let resp;
  try {
    resp = await fetchImpl(url, { headers: buildGitHubHeaders(env) });
  } catch {
    return { ok: false, status: 502, error: 'upstream_unavailable' };
  }

  if (resp.status === 404) {
    return { ok: false, status: 404, error: 'release_not_found' };
  }
  if (!resp.ok) {
    return { ok: false, status: 502, error: 'upstream_unavailable', upstreamStatus: resp.status };
  }

  let raw;
  try {
    raw = await resp.json();
  } catch {
    return { ok: false, status: 502, error: 'upstream_invalid_json' };
  }

  if (!raw || typeof raw !== 'object') {
    return { ok: false, status: 502, error: 'upstream_invalid_json' };
  }
  if (raw.draft === true) {
    return { ok: false, status: 400, error: 'release_is_draft' };
  }

  const sanitized = sanitizeReleasePayload(raw, owner, repo, r2PublicOrigin);
  if (!sanitized) {
    return { ok: false, status: 400, error: 'invalid_release_payload' };
  }
  return {
    ok: true,
    raw,
    release: sanitized,
    etag: resp.headers.get('etag') || '',
  };
}

/**
 * 从 GitHub /repos/{owner}/{repo}/releases?per_page=15 拉取最新非 draft 的预发布版 Release。
 */
export async function fetchLatestBetaReleaseFromGitHub(env, fetchImpl = fetch) {
  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
  const url = `https://api.github.com/repos/${owner}/${repo}/releases?per_page=15`;

  let resp;
  try {
    resp = await fetchImpl(url, { headers: buildGitHubHeaders(env) });
  } catch {
    return { ok: false, error: 'upstream_unavailable', release: null };
  }

  if (!resp.ok) {
    return { ok: false, error: 'upstream_unavailable', status: resp.status, release: null };
  }

  let list;
  try {
    list = await resp.json();
  } catch {
    return { ok: false, error: 'upstream_invalid_json', release: null };
  }
  if (!Array.isArray(list)) {
    return { ok: false, error: 'upstream_invalid_json', release: null };
  }

  for (const item of list) {
    if (!item || typeof item !== 'object') continue;
    if (item.draft === true || item.prerelease !== true) continue;
    const tag = normalizeReleaseTag(item.tag_name);
    if (!tag) continue;
    const sanitized = sanitizeReleasePayload({ ...item, prerelease: true }, owner, repo, r2PublicOrigin);
    if (!sanitized) continue;
    return {
      ok: true,
      release: sanitized,
      etag: resp.headers.get('etag') || '',
    };
  }

  return { ok: true, release: null, etag: resp.headers.get('etag') || '' };
}

/**
 * 按需刷新并写入 D1 beta_release_v1：
 * - 若新拉取的预发布版与现有 targetTag 一致，严格保留既有 halted / haltReason 熔断状态，防止 TTL 到期自动解封；
 * - 若发布了更新的预发布版，自动启用并清零旧熔断原因；
 * - 若当前无预发布版，写入负缓存空哨兵保护 GitHub API 配额。
 */
export async function refreshBetaReleaseInD1(env, options = {}) {
  const {
    targetTag = '',
    fetchImpl = fetch,
    existingBetaState = null,
    nowSec = Math.floor(Date.now() / 1000),
    requireCompleteAssets = false,
  } = options || {};
  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);

  let prevState = existingBetaState;
  if (!prevState && env && env.STATS_DB) {
    const row = await readCacheRowFromD1(env.STATS_DB, BETA_RELEASE_CACHE_KEY);
    prevState = parseBetaPolicyRow(row, owner, repo, r2PublicOrigin);
  }
  const prevRecord = prevState?.record || null;

  let fetched;
  if (targetTag) {
    fetched = await fetchGitHubReleaseByTag(targetTag, env, fetchImpl);
    if (!fetched.ok) {
      return { ok: false, status: fetched.status || 502, error: fetched.error };
    }
    if (fetched.raw?.prerelease !== true && !isPreReleaseSemVer(fetched.release.tag_name)) {
      return { ok: false, status: 400, error: 'target_not_prerelease' };
    }
    if (requireCompleteAssets) {
      const check = validateReleaseAssetsComplete(fetched.release);
      if (!check.ok) {
        return { ok: false, status: 400, error: 'incomplete_release_assets', missing: check.missing };
      }
    }
  } else {
    fetched = await fetchLatestBetaReleaseFromGitHub(env, fetchImpl);
    if (!fetched.ok) {
      return { ok: false, status: 502, error: fetched.error };
    }
  }

  let nextRecord = null;
  if (fetched.release) {
    const normalizedTag = normalizeReleaseTag(fetched.release.tag_name) || fetched.release.tag_name;
    const sameTag = Boolean(prevRecord && prevRecord.targetTag === normalizedTag);
    const enrichedRelease = enrichReleaseAssetsWithMirror(
      { ...fetched.release, prerelease: true, cached_at: new Date(nowSec * 1000).toISOString() },
      owner,
      repo,
      r2PublicOrigin
    );
    nextRecord = {
      targetTag: normalizedTag,
      halted: sameTag ? prevRecord.halted : false,
      haltReason: sameTag ? prevRecord.haltReason : '',
      updatedAtUnix: nowSec,
      release: enrichedRelease,
    };
  }

  if (env && env.STATS_DB) {
    await upsertCacheRowInD1(
      env.STATS_DB,
      BETA_RELEASE_CACHE_KEY,
      serializeBetaRecord(nextRecord, nowSec),
      fetched.etag || '',
      nowSec
    );
  }

  return { ok: true, record: nextRecord };
}

/**
 * 解析 beta_release_v1（优先命中 D1 未过期缓存；缺失或过期时按需安全拉取 GitHub 并回写 D1，失败容灾回退陈旧缓存）。
 */
export async function resolveBetaPolicyWithCache(env, ctx, options = {}) {
  const {
    ttlSec = DEFAULT_CACHE_TTL_SEC,
    fetchImpl = fetch,
    nowSec = Math.floor(Date.now() / 1000),
    existingBetaState = null,
  } = options || {};
  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);

  let betaState = existingBetaState;
  if (!betaState && env && env.STATS_DB) {
    const row = await readCacheRowFromD1(env.STATS_DB, BETA_RELEASE_CACHE_KEY);
    betaState = parseBetaPolicyRow(row, owner, repo, r2PublicOrigin);
  }

  if (betaState && betaState.valid) {
    const age = nowSec - Number(betaState.updatedAt || 0);
    if (age >= 0 && age < ttlSec) {
      return betaState.record;
    }
  }

  // 缓存缺失或已过期 -> 安全按需拉取 GitHub 最新非 draft 预发布版
  try {
    const refreshed = await refreshBetaReleaseInD1(env, {
      fetchImpl,
      existingBetaState: betaState,
      nowSec,
      requireCompleteAssets: false,
    });
    if (refreshed.ok) {
      return refreshed.record;
    }
  } catch {
    // 忽略异常并降级回陈旧缓存
  }

  return betaState && betaState.valid ? betaState.record : null;
}

// ─────────────────────────────────────────────────────────────────────────────
// Admin Rollout Endpoint (GET / POST /v1/admin/rollout)
// ─────────────────────────────────────────────────────────────────────────────

function makeJsonResponse(obj, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(obj), {
    status,
    headers: {
      'content-type': 'application/json; charset=utf-8',
      'cache-control': 'no-store',
      'x-tools3000-zero-pii': 'true',
      ...extraHeaders,
    },
  });
}

async function handleRolloutSetAction(body, state, { env, owner, repo, r2PublicOrigin, edgeCache, nowSec, fetchImpl }) {
  const targetTag = normalizeReleaseTag(body.targetTag);
  if (!targetTag) {
    return makeJsonResponse({ ok: false, error: 'invalid_target_tag' }, 400);
  }
  const percent = body.percent;
  if (!Number.isInteger(percent) || percent < 0 || percent > 100) {
    return makeJsonResponse({ ok: false, error: 'invalid_percent' }, 400);
  }
  const halted = body.halted === true;
  const haltReason = sanitizeHaltReason(body.haltReason || '');

  const fetched = await fetchGitHubReleaseByTag(targetTag, env, fetchImpl);
  if (!fetched.ok) {
    return makeJsonResponse({ ok: false, error: fetched.error }, fetched.status || 502);
  }
  const assetsCheck = validateReleaseAssetsComplete(fetched.release);
  if (!assetsCheck.ok) {
    return makeJsonResponse({
      ok: false,
      error: 'incomplete_release_assets',
      missing: assetsCheck.missing,
    }, 400);
  }

  const enrichedRelease = enrichReleaseAssetsWithMirror(
    { ...fetched.release, cached_at: new Date(nowSec * 1000).toISOString() },
    owner,
    repo,
    r2PublicOrigin
  );
  const record = {
    targetTag: normalizeReleaseTag(enrichedRelease.tag_name) || targetTag,
    percent,
    halted,
    haltReason,
    updatedAtUnix: nowSec,
    release: enrichedRelease,
  };

  await upsertCacheRowInD1(env.STATS_DB, ROLLOUT_POLICY_CACHE_KEY, serializeRolloutRecord(record), fetched.etag || '', nowSec);
  await purgeAllReleaseEdgeCaches(edgeCache, owner, repo);

  return makeJsonResponse({
    ok: true,
    action: 'set',
    stableTag: state.stableTag,
    rollout: summarizeRolloutPolicy(record),
    beta: summarizeBetaPolicy(state.beta),
  }, 200);
}

async function handleRolloutPercentAction(body, state, { env, owner, repo, edgeCache, nowSec }) {
  const percent = body.percent;
  if (!Number.isInteger(percent) || percent < 0 || percent > 100) {
    return makeJsonResponse({ ok: false, error: 'invalid_percent' }, 400);
  }
  if (!state.rollout) {
    return makeJsonResponse({ ok: false, error: 'rollout_not_found' }, 404);
  }

  const keepHalted = body.halted === true ? true : (percent > 0 ? false : state.rollout.halted);
  const nextReason = keepHalted
    ? (typeof body.haltReason === 'string' ? sanitizeHaltReason(body.haltReason) : state.rollout.haltReason)
    : '';
  const updated = {
    ...state.rollout,
    percent,
    halted: keepHalted,
    haltReason: nextReason,
    updatedAtUnix: nowSec,
  };

  await upsertCacheRowInD1(env.STATS_DB, ROLLOUT_POLICY_CACHE_KEY, serializeRolloutRecord(updated), '', nowSec);
  await purgeAllReleaseEdgeCaches(edgeCache, owner, repo);

  return makeJsonResponse({
    ok: true,
    action: 'percent',
    stableTag: state.stableTag,
    rollout: summarizeRolloutPolicy(updated),
    beta: summarizeBetaPolicy(state.beta),
  }, 200);
}

async function handleRolloutHaltOrResumeAction(action, body, state, { env, owner, repo, edgeCache, nowSec }) {
  const rawChannel = body.channel === undefined || body.channel === null
    ? 'rollout'
    : String(body.channel).trim().toLowerCase();
  if (!ALLOWED_POLICY_CHANNELS.has(rawChannel)) {
    return makeJsonResponse({ ok: false, error: 'invalid_channel' }, 400);
  }

  const isHalt = action === 'halt';
  const reason = isHalt ? sanitizeHaltReason(body.reason || '') : '';

  if (rawChannel === 'rollout') {
    if (!state.rollout) {
      return makeJsonResponse({ ok: false, error: 'rollout_not_found' }, 404);
    }
    const updated = {
      ...state.rollout,
      halted: isHalt,
      haltReason: reason,
      updatedAtUnix: nowSec,
    };
    await upsertCacheRowInD1(env.STATS_DB, ROLLOUT_POLICY_CACHE_KEY, serializeRolloutRecord(updated), '', nowSec);
    await purgeAllReleaseEdgeCaches(edgeCache, owner, repo);
    return makeJsonResponse({
      ok: true,
      action,
      channel: 'rollout',
      stableTag: state.stableTag,
      rollout: summarizeRolloutPolicy(updated),
      beta: summarizeBetaPolicy(state.beta),
    }, 200);
  }

  if (!state.beta) {
    return makeJsonResponse({ ok: false, error: 'beta_not_found' }, 404);
  }
  const updatedBeta = {
    ...state.beta,
    halted: isHalt,
    haltReason: reason,
    updatedAtUnix: nowSec,
  };
  await upsertCacheRowInD1(env.STATS_DB, BETA_RELEASE_CACHE_KEY, serializeBetaRecord(updatedBeta, nowSec), '', nowSec);
  await purgeAllReleaseEdgeCaches(edgeCache, owner, repo);

  return makeJsonResponse({
    ok: true,
    action,
    channel: 'beta',
    stableTag: state.stableTag,
    rollout: summarizeRolloutPolicy(state.rollout),
    beta: summarizeBetaPolicy(updatedBeta),
  }, 200);
}

async function handleRolloutPromoteAction(body, state, { env, owner, repo, r2PublicOrigin, edgeCache, nowSec, fetchImpl }) {
  let targetRelease = null;
  let targetEtag = '';

  if (body.targetTag !== undefined && body.targetTag !== null && String(body.targetTag).trim() !== '') {
    const normalizedTag = normalizeReleaseTag(body.targetTag);
    if (!normalizedTag) {
      return makeJsonResponse({ ok: false, error: 'invalid_target_tag' }, 400);
    }
    const fetched = await fetchGitHubReleaseByTag(normalizedTag, env, fetchImpl);
    if (!fetched.ok) {
      return makeJsonResponse({ ok: false, error: fetched.error }, fetched.status || 502);
    }
    if (fetched.raw?.prerelease === true || isPreReleaseSemVer(fetched.release.tag_name)) {
      return makeJsonResponse({ ok: false, error: 'cannot_promote_prerelease' }, 400);
    }
    const assetsCheck = validateReleaseAssetsComplete(fetched.release);
    if (!assetsCheck.ok) {
      return makeJsonResponse({
        ok: false,
        error: 'incomplete_release_assets',
        missing: assetsCheck.missing,
      }, 400);
    }
    targetRelease = fetched.release;
    targetEtag = fetched.etag || '';
  } else {
    if (!state.rollout || !state.rollout.release) {
      return makeJsonResponse({ ok: false, error: 'rollout_not_found' }, 404);
    }
    if (state.rollout.release.prerelease === true || isPreReleaseSemVer(state.rollout.targetTag)) {
      return makeJsonResponse({ ok: false, error: 'cannot_promote_prerelease' }, 400);
    }
    targetRelease = state.rollout.release;
  }

  const promotedRelease = enrichReleaseAssetsWithMirror(
    { ...targetRelease, prerelease: false, cached_at: new Date(nowSec * 1000).toISOString() },
    owner,
    repo,
    r2PublicOrigin
  );
  if (!promotedRelease) {
    return makeJsonResponse({ ok: false, error: 'invalid_release_payload' }, 400);
  }

  const promotedText = JSON.stringify(promotedRelease);
  if (typeof env.STATS_DB.batch === 'function') {
    await env.STATS_DB.batch([
      env.STATS_DB.prepare(
        'INSERT INTO release_cache (cache_key, payload, etag, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(cache_key) DO UPDATE SET payload = excluded.payload, etag = excluded.etag, updated_at = excluded.updated_at'
      ).bind(RELEASE_CACHE_KEY, promotedText, targetEtag, nowSec),
      env.STATS_DB.prepare('DELETE FROM release_cache WHERE cache_key = ?1').bind(ROLLOUT_POLICY_CACHE_KEY),
    ]);
  } else {
    await upsertCacheRowInD1(env.STATS_DB, RELEASE_CACHE_KEY, promotedText, targetEtag, nowSec);
    await deleteCacheRowInD1(env.STATS_DB, ROLLOUT_POLICY_CACHE_KEY);
  }

  await purgeAllReleaseEdgeCaches(edgeCache, owner, repo, { includePublicStats: true });

  return makeJsonResponse({
    ok: true,
    action: 'promote',
    stableTag: promotedRelease.tag_name,
    rollout: null,
    beta: summarizeBetaPolicy(state.beta),
  }, 200);
}

async function handleRolloutClearAction(state, { env, owner, repo, edgeCache }) {
  await deleteCacheRowInD1(env.STATS_DB, ROLLOUT_POLICY_CACHE_KEY);
  await purgeAllReleaseEdgeCaches(edgeCache, owner, repo);

  return makeJsonResponse({
    ok: true,
    action: 'clear',
    stableTag: state.stableTag,
    rollout: null,
    beta: summarizeBetaPolicy(state.beta),
  }, 200);
}

async function handleRolloutRefreshBetaAction(body, state, { env, owner, repo, edgeCache, nowSec, fetchImpl }) {
  const rawTag = body.targetTag !== undefined && body.targetTag !== null
    ? String(body.targetTag).trim()
    : '';
  const result = await refreshBetaReleaseInD1(env, {
    targetTag: rawTag,
    fetchImpl,
    existingBetaState: state.betaState,
    nowSec,
    requireCompleteAssets: false,
  });
  if (!result.ok) {
    const errBody = { ok: false, error: result.error };
    if (Array.isArray(result.missing)) {
      errBody.missing = result.missing;
    }
    return makeJsonResponse(errBody, result.status || 502);
  }

  await purgeAllReleaseEdgeCaches(edgeCache, owner, repo);

  return makeJsonResponse({
    ok: true,
    action: 'refresh-beta',
    stableTag: state.stableTag,
    rollout: summarizeRolloutPolicy(state.rollout),
    beta: summarizeBetaPolicy(result.record),
  }, 200);
}

const ROLLOUT_ACTION_DISPATCH = Object.freeze({
  set: (body, state, ctx) => handleRolloutSetAction(body, state, ctx),
  percent: (body, state, ctx) => handleRolloutPercentAction(body, state, ctx),
  halt: (body, state, ctx) => handleRolloutHaltOrResumeAction('halt', body, state, ctx),
  resume: (body, state, ctx) => handleRolloutHaltOrResumeAction('resume', body, state, ctx),
  promote: (body, state, ctx) => handleRolloutPromoteAction(body, state, ctx),
  clear: (_body, state, ctx) => handleRolloutClearAction(state, ctx),
  'refresh-beta': (body, state, ctx) => handleRolloutRefreshBetaAction(body, state, ctx),
});

/**
 * 统一处理 GET / POST /v1/admin/rollout（复用 STATS_TOKEN 严格鉴权 + 多态策略分发）。
 */
export async function handleAdminRollout(request, url, env, _ctx, authCheck, fetchImpl = fetch) {
  if (request.method !== 'GET' && request.method !== 'POST') {
    return makeJsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'GET, POST, OPTIONS' });
  }
  const auth = await authCheck(request, url, env, { allowQueryToken: false });
  if (!auth.ok) {
    return makeJsonResponse({ ok: false, error: auth.message }, auth.status);
  }
  if (!env || !env.STATS_DB) {
    return makeJsonResponse({ ok: false, error: 'storage_unavailable' }, 503);
  }

  const owner = env.GITHUB_OWNER || DEFAULT_OWNER;
  const repo = env.GITHUB_REPO || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
  const edgeCache = typeof caches !== 'undefined' ? caches.default : null;
  const nowSec = Math.floor(Date.now() / 1000);

  let state;
  try {
    state = await readPolicyStateFromD1(env.STATS_DB, owner, repo, r2PublicOrigin);
  } catch {
    return makeJsonResponse({ ok: false, error: 'storage_error' }, 503);
  }

  if (request.method === 'GET') {
    return makeJsonResponse({
      ok: true,
      stableTag: state.stableTag,
      rollout: summarizeRolloutPolicy(state.rollout),
      beta: summarizeBetaPolicy(state.beta),
    }, 200);
  }

  let body;
  try {
    body = await request.json();
  } catch {
    return makeJsonResponse({ ok: false, error: 'invalid_json' }, 400);
  }
  if (!body || typeof body !== 'object' || Array.isArray(body)) {
    return makeJsonResponse({ ok: false, error: 'invalid_json' }, 400);
  }

  const action = typeof body.action === 'string' ? body.action.trim().toLowerCase() : '';
  const handler = Object.prototype.hasOwnProperty.call(ROLLOUT_ACTION_DISPATCH, action)
    ? ROLLOUT_ACTION_DISPATCH[action]
    : null;
  if (!handler) {
    return makeJsonResponse({ ok: false, error: 'invalid_action' }, 400);
  }

  try {
    return await handler(body, state, { env, owner, repo, r2PublicOrigin, edgeCache, nowSec, fetchImpl });
  } catch {
    return makeJsonResponse({ ok: false, error: 'storage_error' }, 503);
  }
}
