#!/usr/bin/env node
// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 腾讯云 CNB (cnb.cool) 中国大陆官方发布镜像自动同步脚本（零第三方依赖）
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
//
// 严格对齐 CNB OpenAPI (https://api.cnb.cool/swagger.json)：
//   1. 查询/创建/幂等更新 Release（基于 target_commitish 自动创建 Tag，保留 prerelease/make_latest 语义）；
//   2. 逐资产执行预签名三步上传：
//      POST /{repo}/-/releases/{id}/asset-upload-url (asset_name, size, overwrite, ttl)
//      -> PUT <upload_url>（严禁带 Authorization 头，避免对象存储预签名冲突）
//      -> POST <verify_url>?ttl=0（携带 Authorization Bearer 触发永久落库）；
//   3. 上传完成后执行公网无鉴权 Range: bytes=0-0 探活，强制断言非 HTML 且总字节数 100% 匹配。
// ─────────────────────────────────────────────────────────────────────────────

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const DEFAULT_CNB_API_BASE = 'https://api.cnb.cool';
export const DEFAULT_CNB_WEB_BASE = 'https://cnb.cool';
export const DEFAULT_CNB_REPO = 'yuan278501381/Tools3000';
export const DEFAULT_TARGET_COMMITISH = 'main';
export const DEFAULT_MAX_RETRIES = 3;
export const DEFAULT_TTL_DAYS = 0;

const SAFE_REPO_RE = /^[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+$/;
const SAFE_TAG_RE = /^v\d{1,2}\.\d{1,3}\.\d{1,3}(?:-(?:alpha|beta|rc)\.\d{1,3})?$/i;
const PRERELEASE_TAG_RE = /-(?:alpha|beta|rc)\.\d+$/i;
const ALLOWED_ASSET_EXTENSIONS = new Set(['.exe', '.zip', '.txt', '.sig']);

/**
 * 校验 CNB 仓库路径（owner/repo）。
 */
export function normalizeCnbRepo(rawRepo) {
  const cleaned = String(rawRepo || DEFAULT_CNB_REPO).trim().replace(/^\/+|\/+$/g, '');
  if (!SAFE_REPO_RE.test(cleaned) || cleaned.includes('..')) {
    throw new Error(`Invalid CNB repository path: ${rawRepo}`);
  }
  return cleaned;
}

/**
 * 校验并标准化 Release Tag（要求形如 vX.Y.Z 或 vX.Y.Z-beta.N）。
 */
export function normalizeReleaseTag(rawTag) {
  const trimmed = String(rawTag || '').trim();
  const withPrefix = trimmed.startsWith('v') || trimmed.startsWith('V')
    ? `v${trimmed.slice(1)}`
    : `v${trimmed}`;
  if (!SAFE_TAG_RE.test(withPrefix) || withPrefix.includes('..')) {
    throw new Error(`Invalid release tag for CNB sync: ${rawTag}`);
  }
  return withPrefix;
}

/**
 * 校验资产文件名合法性（严禁目录穿越与空白字符）。
 */
export function validateAssetFileName(rawName) {
  const clean = path.basename(String(rawName || '').trim());
  if (!clean || clean.includes('..') || clean.includes('/') || clean.includes('\\') || /\s/.test(clean)) {
    throw new Error(`Invalid asset filename for CNB sync: ${rawName}`);
  }
  return clean;
}

/**
 * 构造 CNB 公开免登录 Release 直链：
 * https://cnb.cool/<owner>/<repo>/-/releases/download/<tag>/<filename>
 */
export function buildCnbPublicDownloadUrl(repo, tag, fileName, webBase = DEFAULT_CNB_WEB_BASE) {
  const safeRepo = normalizeCnbRepo(repo);
  const safeTag = normalizeReleaseTag(tag);
  const safeName = validateAssetFileName(fileName);
  const base = String(webBase || DEFAULT_CNB_WEB_BASE).trim().replace(/\/+$/, '');
  return `${base}/${safeRepo}/-/releases/download/${encodeURIComponent(safeTag)}/${encodeURIComponent(safeName)}`;
}

/**
 * 解析并标准化 verify_url（兼容相对路径与绝对 URL，强制归属 cnb.cool / *.cnb.cool 且禁止凭据，仅测试环回放行 localhost/127.0.0.1，确保携带 ttl=<days>）。
 */
export function buildCnbVerifyUrl(rawVerifyUrl, ttlDays = DEFAULT_TTL_DAYS, apiBase = DEFAULT_CNB_API_BASE) {
  const raw = String(rawVerifyUrl || '').trim();
  if (!raw) {
    throw new Error('CNB asset-upload-url response missing verify_url');
  }
  const base = String(apiBase || DEFAULT_CNB_API_BASE).trim().replace(/\/+$/, '');
  if (/^\/\//.test(raw)) {
    throw new Error(`Refusing protocol-relative CNB verify_url: ${raw}`);
  }
  const resolved = /^https?:\/\//i.test(raw)
    ? new URL(raw)
    : new URL(raw.startsWith('/') ? `${base}${raw}` : `${base}/${raw}`);
  if (resolved.username || resolved.password) {
    throw new Error(`Refusing CNB verify_url with embedded credentials: ${resolved.toString()}`);
  }
  const host = resolved.hostname.toLowerCase();
  const isLoopback = host === '127.0.0.1' || host === 'localhost' || host === '::1' || host === '[::1]';
  const isTrustedCnbHost = host === 'cnb.cool' || host.endsWith('.cnb.cool');
  if (!isLoopback && (!isTrustedCnbHost || resolved.protocol !== 'https:')) {
    throw new Error(`Refusing untrusted or non-HTTPS CNB verify_url: ${resolved.toString()}`);
  }
  if (!resolved.searchParams.has('ttl')) {
    resolved.searchParams.set('ttl', String(ttlDays));
  }
  return resolved.toString();
}

/**
 * 构造 CNB Release 创建 / 更新载荷。
 */
export function buildCnbReleasePayload({
  tag,
  title,
  notesBody,
  targetCommitish = DEFAULT_TARGET_COMMITISH,
  preRelease = false,
  makeLatest = true,
  isUpdate = false,
}) {
  const safeTag = normalizeReleaseTag(tag);
  const effectivePreRelease = Boolean(preRelease) || PRERELEASE_TAG_RE.test(safeTag);
  const effectiveMakeLatest = effectivePreRelease ? false : Boolean(makeLatest);
  const payload = {
    name: String(title || `Tools3000 ${safeTag}`).trim() || `Tools3000 ${safeTag}`,
    body: String(notesBody || ''),
    draft: false,
    prerelease: effectivePreRelease,
    make_latest: effectiveMakeLatest ? 'true' : 'false',
  };
  if (!isUpdate) {
    payload.tag_name = safeTag;
    payload.target_commitish = String(targetCommitish || DEFAULT_TARGET_COMMITISH).trim() || DEFAULT_TARGET_COMMITISH;
  }
  return payload;
}

/**
 * 构造 CNB Release 附件预签名申请载荷（对齐 openapi.PostReleaseAssetUploadURLForm）。
 */
export function buildCnbAssetUploadUrlPayload({ fileName, sizeBytes, overwrite = true, ttlDays = DEFAULT_TTL_DAYS }) {
  const safeName = validateAssetFileName(fileName);
  const size = Number(sizeBytes);
  if (!Number.isInteger(size) || size <= 0) {
    throw new Error(`Invalid asset size for ${safeName}: ${sizeBytes}`);
  }
  const ttl = Number(ttlDays);
  if (!Number.isInteger(ttl) || ttl < 0 || ttl > 180) {
    throw new Error(`Invalid CNB asset ttl (must be integer 0..180): ${ttlDays}`);
  }
  return {
    asset_name: safeName,
    size,
    overwrite: Boolean(overwrite),
    ttl,
  };
}

/**
 * 解析 HTTP Content-Range 头（例如 "bytes 0-0/55674040"）并返回总字节数。
 */
export function parseContentRangeTotal(headerValue) {
  const m = String(headerValue || '').trim().match(/^bytes\s+\d+-\d+\/(\d+)$/i);
  if (!m) return null;
  const parsed = Number.parseInt(m[1], 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
}

export function parseCliArgs(argv) {
  const args = {
    repo: process.env.CNB_REPO || DEFAULT_CNB_REPO,
    apiBase: process.env.CNB_API_BASE || DEFAULT_CNB_API_BASE,
    webBase: process.env.CNB_WEB_BASE || DEFAULT_CNB_WEB_BASE,
    tag: '',
    title: '',
    notesFile: '',
    targetCommitish: DEFAULT_TARGET_COMMITISH,
    preRelease: false,
    makeLatest: true,
    overwrite: true,
    ttlDays: DEFAULT_TTL_DAYS,
    maxRetries: DEFAULT_MAX_RETRIES,
    skipProbe: false,
    requireToken: false,
    json: false,
    assets: [],
  };

  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--repo' && argv[i + 1]) {
      args.repo = argv[++i];
    } else if (a === '--api-base' && argv[i + 1]) {
      args.apiBase = argv[++i];
    } else if (a === '--web-base' && argv[i + 1]) {
      args.webBase = argv[++i];
    } else if (a === '--tag' && argv[i + 1]) {
      args.tag = argv[++i];
    } else if (a === '--title' && argv[i + 1]) {
      args.title = argv[++i];
    } else if (a === '--notes-file' && argv[i + 1]) {
      args.notesFile = argv[++i];
    } else if (a === '--target-commitish' && argv[i + 1]) {
      args.targetCommitish = argv[++i];
    } else if (a === '--prerelease') {
      args.preRelease = true;
      args.makeLatest = false;
    } else if (a === '--no-latest') {
      args.makeLatest = false;
    } else if (a === '--no-overwrite') {
      args.overwrite = false;
    } else if (a === '--ttl' && argv[i + 1]) {
      const parsed = Number.parseInt(argv[++i], 10);
      if (!Number.isFinite(parsed) || parsed < 0 || parsed > 180) {
        throw new Error(`Invalid --ttl value (expected 0..180): ${parsed}`);
      }
      args.ttlDays = parsed;
    } else if (a === '--max-retries' && argv[i + 1]) {
      const parsed = Number.parseInt(argv[++i], 10);
      if (Number.isFinite(parsed) && parsed >= 1 && parsed <= 10) {
        args.maxRetries = parsed;
      }
    } else if (a === '--asset' && argv[i + 1]) {
      args.assets.push(argv[++i]);
    } else if (a === '--skip-probe') {
      args.skipProbe = true;
    } else if (a === '--require-token') {
      args.requireToken = true;
    } else if (a === '--json') {
      args.json = true;
    } else {
      throw new Error(`Unknown or incomplete argument: ${a}`);
    }
  }

  if (args.tag && PRERELEASE_TAG_RE.test(args.tag)) {
    args.preRelease = true;
    args.makeLatest = false;
  }
  return args;
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function sha256Hex(buf) {
  return crypto.createHash('sha256').update(buf).digest('hex');
}

function buildMirrorNotesBody(tag, rawNotes) {
  const safeTag = normalizeReleaseTag(tag);
  const banner = [
    `> 本发行版为 GitHub 官方发布 [Tools3000 ${safeTag}](https://github.com/yuan278501381/Tools3000/releases/tag/${safeTag}) 的中国大陆高速下载镜像，由官方发布流水线自动同步，全部产物字节级一致并附带 Ed25519 签名校验。`,
    '',
  ].join('\n');
  const trimmed = String(rawNotes || '').trim();
  if (!trimmed) {
    return banner.trim();
  }
  if (trimmed.includes('中国大陆高速下载镜像')) {
    return trimmed;
  }
  return `${banner}${trimmed}`;
}

async function fetchJsonWithRetry(url, init, { maxRetries = DEFAULT_MAX_RETRIES, fetchImpl = fetch, label = 'CNB API' } = {}) {
  let lastErr = null;
  for (let attempt = 1; attempt <= maxRetries; attempt++) {
    try {
      const resp = await fetchImpl(url, init);
      const text = await resp.text().catch(() => '');
      let json = null;
      if (text) {
        try {
          json = JSON.parse(text);
        } catch {
          json = null;
        }
      }
      if (resp.ok || resp.status === 404) {
        return { status: resp.status, ok: resp.ok, json, text, headers: resp.headers };
      }
      const retryable = resp.status >= 500 || resp.status === 429 || resp.status === 408;
      lastErr = new Error(`${label} HTTP ${resp.status}: ${text.slice(0, 400)}`);
      if (!retryable || attempt >= maxRetries) {
        throw lastErr;
      }
    } catch (err) {
      lastErr = err;
      if (attempt >= maxRetries) {
        throw err;
      }
    }
    const delayMs = 800 * Math.pow(2, attempt - 1);
    console.log(`[WARN] ${label} retry ${attempt}/${maxRetries - 1} in ${delayMs}ms...`);
    await sleep(delayMs);
  }
  throw lastErr || new Error(`${label} failed`);
}

/**
 * 查询或创建/幂等更新 CNB Release，返回 releaseId。
 */
export async function ensureCnbRelease({
  apiBase = DEFAULT_CNB_API_BASE,
  repo,
  token,
  tag,
  title,
  notesBody,
  targetCommitish = DEFAULT_TARGET_COMMITISH,
  preRelease = false,
  makeLatest = true,
  maxRetries = DEFAULT_MAX_RETRIES,
  fetchImpl = fetch,
}) {
  const safeRepo = normalizeCnbRepo(repo);
  const safeTag = normalizeReleaseTag(tag);
  const base = String(apiBase || DEFAULT_CNB_API_BASE).trim().replace(/\/+$/, '');
  const authHeaders = {
    Authorization: `Bearer ${token}`,
    Accept: 'application/json',
  };

  const lookupUrl = `${base}/${safeRepo}/-/releases/tags/${encodeURIComponent(safeTag)}`;
  const existing = await fetchJsonWithRetry(lookupUrl, { method: 'GET', headers: authHeaders }, {
    maxRetries,
    fetchImpl,
    label: `CNB lookup release ${safeTag}`,
  });

  if (existing.ok && existing.json && existing.json.id) {
    const releaseId = String(existing.json.id);
    const patchPayload = buildCnbReleasePayload({
      tag: safeTag,
      title,
      notesBody,
      preRelease,
      makeLatest,
      isUpdate: true,
    });
    const patchUrl = `${base}/${safeRepo}/-/releases/${encodeURIComponent(releaseId)}`;
    const patched = await fetchJsonWithRetry(
      patchUrl,
      {
        method: 'PATCH',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify(patchPayload),
      },
      { maxRetries, fetchImpl, label: `CNB update release ${safeTag}` },
    );
    if (!patched.ok) {
      throw new Error(`Failed to update CNB release ${safeTag} (HTTP ${patched.status}): ${patched.text.slice(0, 300)}`);
    }
    return { releaseId, created: false, tag: safeTag };
  }

  const createPayload = buildCnbReleasePayload({
    tag: safeTag,
    title,
    notesBody,
    targetCommitish,
    preRelease,
    makeLatest,
    isUpdate: false,
  });
  const createUrl = `${base}/${safeRepo}/-/releases`;
  const created = await fetchJsonWithRetry(
    createUrl,
    {
      method: 'POST',
      headers: { ...authHeaders, 'Content-Type': 'application/json' },
      body: JSON.stringify(createPayload),
    },
    { maxRetries, fetchImpl, label: `CNB create release ${safeTag}` },
  );
  if (!created.ok || !created.json || !created.json.id) {
    throw new Error(`Failed to create CNB release ${safeTag} (HTTP ${created.status}): ${created.text.slice(0, 400)}`);
  }
  return { releaseId: String(created.json.id), created: true, tag: safeTag };
}

/**
 * 按 CNB 预签名三步协议上传单个 Release 附件。
 */
export async function uploadSingleCnbAsset({
  apiBase = DEFAULT_CNB_API_BASE,
  webBase = DEFAULT_CNB_WEB_BASE,
  repo,
  token,
  tag,
  releaseId,
  filePath,
  overwrite = true,
  ttlDays = DEFAULT_TTL_DAYS,
  maxRetries = DEFAULT_MAX_RETRIES,
  fetchImpl = fetch,
}) {
  const safeRepo = normalizeCnbRepo(repo);
  const safeTag = normalizeReleaseTag(tag);
  const absPath = path.resolve(filePath);
  const fileName = validateAssetFileName(path.basename(absPath));
  const body = fs.readFileSync(absPath);
  const sizeBytes = body.length;
  if (sizeBytes <= 0) {
    throw new Error(`Refusing to upload empty asset: ${absPath}`);
  }
  const sha256 = sha256Hex(body);
  const base = String(apiBase || DEFAULT_CNB_API_BASE).trim().replace(/\/+$/, '');
  const authHeaders = {
    Authorization: `Bearer ${token}`,
    Accept: 'application/json',
  };

  let lastErr = null;
  for (let attempt = 1; attempt <= maxRetries; attempt++) {
    try {
      // Step 1: 申请预签名上传 URL
      const reqUrl = `${base}/${safeRepo}/-/releases/${encodeURIComponent(String(releaseId))}/asset-upload-url`;
      const reqPayload = buildCnbAssetUploadUrlPayload({ fileName, sizeBytes, overwrite, ttlDays });
      const ticketResp = await fetchImpl(reqUrl, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify(reqPayload),
      });
      const ticketText = await ticketResp.text().catch(() => '');
      if (!ticketResp.ok) {
        const retryable = ticketResp.status >= 500 || ticketResp.status === 429 || ticketResp.status === 408;
        lastErr = new Error(`CNB asset-upload-url HTTP ${ticketResp.status} for ${fileName}: ${ticketText.slice(0, 300)}`);
        if (!retryable || attempt >= maxRetries) throw lastErr;
        throw Object.assign(lastErr, { _retryable: true });
      }
      const ticketJson = JSON.parse(ticketText);
      const uploadUrl = String(ticketJson?.upload_url || '').trim();
      const verifyUrl = buildCnbVerifyUrl(ticketJson?.verify_url, ttlDays, base);
      if (!uploadUrl) {
        throw new Error(`CNB asset-upload-url missing upload_url for ${fileName}`);
      }

      // Step 2: PUT 二进制本体到预签名对象存储（严禁携带 Authorization 头）
      const putResp = await fetchImpl(uploadUrl, {
        method: 'PUT',
        headers: {
          'Content-Type': 'application/octet-stream',
          'Content-Length': String(sizeBytes),
        },
        body,
      });
      if (!putResp.ok) {
        const putErr = (await putResp.text().catch(() => '')).slice(0, 300);
        const retryable = putResp.status >= 500 || putResp.status === 429 || putResp.status === 408;
        lastErr = new Error(`CNB presigned PUT HTTP ${putResp.status} for ${fileName}: ${putErr}`);
        if (!retryable || attempt >= maxRetries) throw lastErr;
        throw Object.assign(lastErr, { _retryable: true });
      }

      // Step 3: POST verify_url 确认落库（必须带 Authorization Bearer）
      const verifyResp = await fetchImpl(verifyUrl, {
        method: 'POST',
        headers: authHeaders,
      });
      if (!verifyResp.ok) {
        const verifyErr = (await verifyResp.text().catch(() => '')).slice(0, 300);
        const retryable = verifyResp.status >= 500 || verifyResp.status === 429 || verifyResp.status === 408;
        lastErr = new Error(`CNB verify_url HTTP ${verifyResp.status} for ${fileName}: ${verifyErr}`);
        if (!retryable || attempt >= maxRetries) throw lastErr;
        throw Object.assign(lastErr, { _retryable: true });
      }

      return {
        fileName,
        bytes: sizeBytes,
        sha256,
        publicUrl: buildCnbPublicDownloadUrl(safeRepo, safeTag, fileName, webBase),
      };
    } catch (err) {
      lastErr = err;
      if (attempt >= maxRetries) {
        throw err;
      }
      const delayMs = 1000 * Math.pow(2, attempt - 1);
      console.log(`[WARN] CNB asset upload retry ${attempt}/${maxRetries - 1} for ${fileName} in ${delayMs}ms: ${err.message}`);
      await sleep(delayMs);
    }
  }
  throw lastErr || new Error(`Failed to upload ${fileName} to CNB`);
}

/**
 * 无鉴权公网探活：验证免登录下载、302 跳转、非 text/html 劫持页与精确文件总长度。
 */
export async function probeCnbPublicAsset({
  publicUrl,
  expectedBytes,
  maxRetries = 3,
  fetchImpl = fetch,
}) {
  let lastErr = null;
  for (let attempt = 1; attempt <= maxRetries; attempt++) {
    try {
      const resp = await fetchImpl(publicUrl, {
        method: 'GET',
        headers: {
          Range: 'bytes=0-0',
          'User-Agent': 'Tools3000-CNB-Probe/1.0',
        },
        redirect: 'follow',
      });
      const contentType = String(resp.headers.get('content-type') || '').toLowerCase();
      if (resp.body && typeof resp.body.cancel === 'function') {
        await resp.body.cancel().catch(() => {});
      }
      if (resp.status !== 200 && resp.status !== 206) {
        throw new Error(`Public probe HTTP ${resp.status} for ${publicUrl}`);
      }
      if (contentType.includes('text/html')) {
        throw new Error(`Public probe returned HTML (login/block page) for ${publicUrl}`);
      }
      let remoteTotal = null;
      if (resp.status === 206) {
        remoteTotal = parseContentRangeTotal(resp.headers.get('content-range'));
      } else {
        const cl = Number.parseInt(String(resp.headers.get('content-length') || ''), 10);
        if (Number.isFinite(cl) && cl > 0) {
          remoteTotal = cl;
        }
      }
      if (expectedBytes > 0 && remoteTotal !== null && remoteTotal !== expectedBytes) {
        throw new Error(`Public probe size mismatch for ${publicUrl}: remote=${remoteTotal}, local=${expectedBytes}`);
      }
      return {
        ok: true,
        status: resp.status,
        supportsRange: resp.status === 206,
        remoteTotal,
        contentType,
      };
    } catch (err) {
      lastErr = err;
      if (attempt < maxRetries) {
        const delayMs = 800 * Math.pow(2, attempt - 1);
        await sleep(delayMs);
      }
    }
  }
  throw lastErr || new Error(`Public probe failed for ${publicUrl}`);
}

function emitSummary(summary, asJson) {
  if (asJson) {
    console.log(JSON.stringify(summary));
  }
}

async function main() {
  const args = parseCliArgs(process.argv.slice(2));
  if (!args.tag) {
    throw new Error('Missing required argument: --tag <vX.Y.Z>');
  }
  if (args.assets.length === 0) {
    throw new Error('At least one --asset <path> argument is required.');
  }

  const safeRepo = normalizeCnbRepo(args.repo);
  const safeTag = normalizeReleaseTag(args.tag);
  const token = String(process.env.CNB_TOKEN || '').trim();

  if (!token) {
    if (args.requireToken) {
      throw new Error('CNB_TOKEN environment variable is required (--require-token).');
    }
    console.log('[INFO] CNB_TOKEN not configured; skipping CNB China mirror sync.');
    emitSummary(
      { ok: true, skipped: true, reason: 'missing_token', repo: safeRepo, tag: safeTag, uploaded: [] },
      args.json,
    );
    return;
  }

  // 预检本地资产存在、非空且路径合法
  const resolvedAssets = [];
  for (const rawAsset of args.assets) {
    const absPath = path.resolve(rawAsset);
    if (!fs.existsSync(absPath)) {
      throw new Error(`Asset file not found: ${absPath}`);
    }
    const st = fs.statSync(absPath);
    if (!st.isFile() || st.size <= 0) {
      throw new Error(`Asset file is invalid or empty: ${absPath}`);
    }
    const fileName = validateAssetFileName(path.basename(absPath));
    const ext = path.extname(fileName).toLowerCase();
    if (!ALLOWED_ASSET_EXTENSIONS.has(ext)) {
      console.log(`[INFO] Uploading non-standard asset extension to CNB: ${fileName}`);
    }
    resolvedAssets.push({ absPath, fileName, bytes: st.size });
  }

  let rawNotes = '';
  if (args.notesFile) {
    const notesAbs = path.resolve(args.notesFile);
    if (!fs.existsSync(notesAbs)) {
      throw new Error(`Release notes file not found: ${notesAbs}`);
    }
    rawNotes = fs.readFileSync(notesAbs, 'utf8');
  }
  const notesBody = buildMirrorNotesBody(safeTag, rawNotes);

  console.log(
    `[CNB] Syncing ${resolvedAssets.length} release asset(s) for ${safeTag} to ${safeRepo} (prerelease=${args.preRelease}, makeLatest=${args.makeLatest}, ttl=${args.ttlDays})...`,
  );

  const rel = await ensureCnbRelease({
    apiBase: args.apiBase,
    repo: safeRepo,
    token,
    tag: safeTag,
    title: args.title || `Tools3000 ${safeTag}`,
    notesBody,
    targetCommitish: args.targetCommitish,
    preRelease: args.preRelease,
    makeLatest: args.makeLatest,
    maxRetries: args.maxRetries,
  });
  console.log(`[OK] CNB Release ready: id=${rel.releaseId}, tag=${rel.tag}, created=${rel.created}`);

  const uploaded = [];
  for (const item of resolvedAssets) {
    const res = await uploadSingleCnbAsset({
      apiBase: args.apiBase,
      webBase: args.webBase,
      repo: safeRepo,
      token,
      tag: safeTag,
      releaseId: rel.releaseId,
      filePath: item.absPath,
      overwrite: args.overwrite,
      ttlDays: args.ttlDays,
      maxRetries: args.maxRetries,
    });

    let probe = null;
    if (!args.skipProbe) {
      probe = await probeCnbPublicAsset({
        publicUrl: res.publicUrl,
        expectedBytes: res.bytes,
      });
    }

    uploaded.push({ ...res, probe });
    console.log(
      `[OK] Uploaded & verified ${res.fileName} (${res.bytes} bytes, sha256=${res.sha256.slice(0, 12)}..., range=${probe ? probe.supportsRange : 'skipped'}) -> ${res.publicUrl}`,
    );
  }

  console.log(`[OK] CNB China mirror sync completed for ${safeTag} (${uploaded.length} asset(s)).`);
  emitSummary(
    {
      ok: true,
      skipped: false,
      repo: safeRepo,
      tag: safeTag,
      releaseId: rel.releaseId,
      created: rel.created,
      uploaded,
    },
    args.json,
  );
}

const isEntrypoint = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isEntrypoint) {
  main().catch((err) => {
    console.error(`[ERROR] CNB mirror sync failed: ${err?.message || err}`);
    process.exit(1);
  });
}
