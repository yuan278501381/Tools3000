#!/usr/bin/env node
// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 Cloudflare R2 发布资产自动镜像同步脚本（零第三方依赖）
// Copyright (c) 2026 Yy1 (yuan278501381). GPL-3.0 License.
//
// 双策略上传：
// 1. 优先使用标准 AWS S3 SigV4 PUT 直连 Cloudflare R2 S3 API
//    所需环境变量：
//      - T3K_R2_ACCOUNT_ID
//      - T3K_R2_ACCESS_KEY_ID
//      - T3K_R2_SECRET_ACCESS_KEY
//      - T3K_R2_BUCKET（可选，默认 tools3000-releases）
// 2. 若未提供 S3 密钥但显式传入 --via-wrangler 或设置 T3K_R2_USE_WRANGLER=1，
//    则回退调用 `wrangler r2 object put --remote`。
// 3. 若未配置凭据，输出清晰 [INFO] 跳过状态并以退出码 0 结束，绝不阻断既有发版流。
// ─────────────────────────────────────────────────────────────────────────────

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

export const DEFAULT_R2_BUCKET = 'tools3000-releases';
export const IMMUTABLE_CACHE_CONTROL = 'public, max-age=31536000, immutable';
export const DEFAULT_MAX_RETRIES = 3;

const ALLOWED_ASSET_EXTENSIONS = new Set(['.exe', '.zip', '.txt', '.sig']);

/**
 * 校验 tag 与文件名安全性并生成 R2 对象键：releases/<tag>/<filename>
 */
export function buildR2ObjectKey(tag, fileName) {
  const cleanTag = String(tag || '').trim();
  const cleanName = path.basename(String(fileName || '').trim());
  if (!cleanTag || cleanTag.includes('..') || cleanTag.includes('/') || cleanTag.includes('\\') || /\s/.test(cleanTag)) {
    throw new Error(`Invalid release tag for R2 object key: ${tag}`);
  }
  if (!cleanName || cleanName.includes('..') || cleanName.includes('/') || cleanName.includes('\\') || /\s/.test(cleanName)) {
    throw new Error(`Invalid asset filename for R2 object key: ${fileName}`);
  }
  return `releases/${cleanTag}/${cleanName}`;
}

/**
 * 根据资产扩展名返回标准 HTTP Content-Type。
 */
export function resolveAssetContentType(fileName) {
  const ext = path.extname(String(fileName || '')).toLowerCase();
  switch (ext) {
    case '.exe':
      return 'application/vnd.microsoft.portable-executable';
    case '.zip':
      return 'application/zip';
    case '.txt':
    case '.sig':
      return 'text/plain; charset=utf-8';
    default:
      return 'application/octet-stream';
  }
}

function sha256Hex(data) {
  return crypto.createHash('sha256').update(data).digest('hex');
}

function hmacSha256(key, data) {
  return crypto.createHmac('sha256', key).update(data, 'utf8').digest();
}

function encodeRfc3986Segment(str) {
  return encodeURIComponent(str).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
}

function encodeCanonicalPath(objectPath) {
  return objectPath
    .split('/')
    .map((seg) => encodeRfc3986Segment(seg))
    .join('/');
}

/**
 * 生成 Cloudflare R2 兼容的 AWS S3 Signature Version 4 PUT 请求头与目标 URL。
 */
export function signS3V4PutHeaders({
  accountId,
  accessKeyId,
  secretAccessKey,
  bucket,
  objectKey,
  payloadHashHex,
  contentType,
  cacheControl = IMMUTABLE_CACHE_CONTROL,
  contentLength,
  now = new Date(),
}) {
  const host = `${accountId}.r2.cloudflarestorage.com`;
  const canonicalUri = `/${encodeCanonicalPath(`${bucket}/${objectKey}`)}`;
  const amzDate = now.toISOString().replace(/[:-]|\.\d{3}/g, '');
  const dateStamp = amzDate.slice(0, 8);
  const region = 'auto';
  const service = 's3';

  const headersToSign = {
    'cache-control': cacheControl,
    'content-type': contentType,
    host,
    'x-amz-content-sha256': payloadHashHex,
    'x-amz-date': amzDate,
  };

  const sortedHeaderKeys = Object.keys(headersToSign).sort();
  const canonicalHeaders = sortedHeaderKeys
    .map((k) => `${k}:${String(headersToSign[k]).trim().replace(/\s+/g, ' ')}\n`)
    .join('');
  const signedHeaders = sortedHeaderKeys.join(';');

  const canonicalRequest = [
    'PUT',
    canonicalUri,
    '',
    canonicalHeaders,
    signedHeaders,
    payloadHashHex,
  ].join('\n');

  const credentialScope = `${dateStamp}/${region}/${service}/aws4_request`;
  const stringToSign = [
    'AWS4-HMAC-SHA256',
    amzDate,
    credentialScope,
    sha256Hex(Buffer.from(canonicalRequest, 'utf8')),
  ].join('\n');

  const kDate = hmacSha256(`AWS4${secretAccessKey}`, dateStamp);
  const kRegion = hmacSha256(kDate, region);
  const kService = hmacSha256(kRegion, service);
  const kSigning = hmacSha256(kService, 'aws4_request');
  const signature = crypto.createHmac('sha256', kSigning).update(stringToSign, 'utf8').digest('hex');

  const authorization =
    `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${credentialScope}, ` +
    `SignedHeaders=${signedHeaders}, Signature=${signature}`;

  return {
    url: `https://${host}${canonicalUri}`,
    headers: {
      Host: host,
      'Content-Type': contentType,
      'Content-Length': String(contentLength),
      'Cache-Control': cacheControl,
      'x-amz-content-sha256': payloadHashHex,
      'x-amz-date': amzDate,
      Authorization: authorization,
    },
  };
}

function parseCliArgs(argv) {
  const args = {
    tag: '',
    bucket: '',
    assets: [],
    viaWrangler: false,
    json: false,
    maxRetries: DEFAULT_MAX_RETRIES,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--tag' && argv[i + 1]) {
      args.tag = argv[++i];
    } else if (a === '--bucket' && argv[i + 1]) {
      args.bucket = argv[++i];
    } else if (a === '--asset' && argv[i + 1]) {
      args.assets.push(argv[++i]);
    } else if (a === '--via-wrangler') {
      args.viaWrangler = true;
    } else if (a === '--json') {
      args.json = true;
    } else if (a === '--max-retries' && argv[i + 1]) {
      const parsed = Number.parseInt(argv[++i], 10);
      if (Number.isFinite(parsed) && parsed >= 1 && parsed <= 10) {
        args.maxRetries = parsed;
      }
    } else {
      throw new Error(`Unknown or incomplete argument: ${a}`);
    }
  }
  return args;
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function uploadSingleViaS3({
  accountId,
  accessKeyId,
  secretAccessKey,
  bucket,
  objectKey,
  filePath,
  contentType,
  maxRetries,
}) {
  const body = fs.readFileSync(filePath);
  const payloadHashHex = sha256Hex(body);

  let lastErr = null;
  for (let attempt = 1; attempt <= maxRetries; attempt++) {
    try {
      const signed = signS3V4PutHeaders({
        accountId,
        accessKeyId,
        secretAccessKey,
        bucket,
        objectKey,
        payloadHashHex,
        contentType,
        cacheControl: IMMUTABLE_CACHE_CONTROL,
        contentLength: body.length,
      });

      const resp = await fetch(signed.url, {
        method: 'PUT',
        headers: signed.headers,
        body,
      });

      if (resp.ok) {
        const etag = resp.headers.get('etag') || '';
        return {
          objectKey,
          bytes: body.length,
          sha256: payloadHashHex,
          etag,
          strategy: 's3-sigv4',
        };
      }

      const errText = (await resp.text().catch(() => '')).slice(0, 400);
      const retryable = resp.status >= 500 || resp.status === 429 || resp.status === 408;
      lastErr = new Error(`R2 S3 PUT HTTP ${resp.status}: ${errText}`);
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
    console.log(`[WARN] R2 upload retry ${attempt}/${maxRetries - 1} for ${objectKey} in ${delayMs}ms...`);
    await sleep(delayMs);
  }
  throw lastErr || new Error(`Failed to upload ${objectKey} to R2`);
}

async function uploadSingleViaWrangler({
  bucket,
  objectKey,
  filePath,
  contentType,
  maxRetries,
}) {
  const stat = fs.statSync(filePath);
  const sha256 = sha256Hex(fs.readFileSync(filePath));
  const target = `${bucket}/${objectKey}`;
  const isWin = process.platform === 'win32';
  const cmd = isWin ? 'npx.cmd' : 'npx';
  const cliArgs = [
    '--yes',
    'wrangler',
    'r2',
    'object',
    'put',
    target,
    '--file',
    filePath,
    '--content-type',
    contentType,
    '--cache-control',
    IMMUTABLE_CACHE_CONTROL,
    '--remote',
  ];

  let lastErr = null;
  for (let attempt = 1; attempt <= maxRetries; attempt++) {
    const res = spawnSync(cmd, cliArgs, {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      shell: false,
    });
    if (res.status === 0) {
      return {
        objectKey,
        bytes: stat.size,
        sha256,
        etag: '',
        strategy: 'wrangler',
      };
    }
    const detail = `${res.stderr || ''}\n${res.stdout || ''}`.trim().slice(0, 400);
    lastErr = new Error(`wrangler r2 object put failed (code=${res.status}): ${detail}`);
    if (attempt < maxRetries) {
      const delayMs = 1000 * Math.pow(2, attempt - 1);
      console.log(`[WARN] Wrangler R2 retry ${attempt}/${maxRetries - 1} for ${objectKey} in ${delayMs}ms...`);
      await sleep(delayMs);
    }
  }
  throw lastErr;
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

  const bucket = (args.bucket || process.env.T3K_R2_BUCKET || DEFAULT_R2_BUCKET).trim();
  const accountId = (process.env.T3K_R2_ACCOUNT_ID || '').trim();
  const accessKeyId = (process.env.T3K_R2_ACCESS_KEY_ID || '').trim();
  const secretAccessKey = (process.env.T3K_R2_SECRET_ACCESS_KEY || '').trim();
  const hasS3Creds = Boolean(accountId && accessKeyId && secretAccessKey);
  const useWrangler = args.viaWrangler || (!hasS3Creds && process.env.T3K_R2_USE_WRANGLER === '1');

  if (!hasS3Creds && !useWrangler) {
    console.log(
      '[INFO] Cloudflare R2 credentials not configured (T3K_R2_ACCOUNT_ID / T3K_R2_ACCESS_KEY_ID / T3K_R2_SECRET_ACCESS_KEY); skipping R2 mirror sync.'
    );
    emitSummary(
      {
        ok: true,
        skipped: true,
        reason: 'missing_credentials',
        bucket,
        tag: args.tag,
        uploaded: [],
      },
      args.json
    );
    return;
  }

  // 预检所有本地资产存在且非空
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
    const fileName = path.basename(absPath);
    const ext = path.extname(fileName).toLowerCase();
    if (!ALLOWED_ASSET_EXTENSIONS.has(ext)) {
      console.log(`[INFO] Uploading non-standard asset extension to R2: ${fileName}`);
    }
    resolvedAssets.push({
      absPath,
      fileName,
      objectKey: buildR2ObjectKey(args.tag, fileName),
      contentType: resolveAssetContentType(fileName),
      bytes: st.size,
    });
  }

  const strategyLabel = hasS3Creds && !args.viaWrangler ? 'S3 SigV4' : 'Wrangler CLI';
  console.log(
    `[R2] Syncing ${resolvedAssets.length} release asset(s) for ${args.tag} to bucket '${bucket}' via ${strategyLabel}...`
  );

  const uploaded = [];
  for (const item of resolvedAssets) {
    const result = hasS3Creds && !args.viaWrangler
      ? await uploadSingleViaS3({
          accountId,
          accessKeyId,
          secretAccessKey,
          bucket,
          objectKey: item.objectKey,
          filePath: item.absPath,
          contentType: item.contentType,
          maxRetries: args.maxRetries,
        })
      : await uploadSingleViaWrangler({
          bucket,
          objectKey: item.objectKey,
          filePath: item.absPath,
          contentType: item.contentType,
          maxRetries: args.maxRetries,
        });

    uploaded.push({
      ...result,
      publicUrl: `https://dl.tools3000.org/${result.objectKey}`,
    });
    console.log(
      `[OK] Uploaded ${result.objectKey} (${result.bytes} bytes, sha256=${result.sha256.slice(0, 12)}...)`
    );
  }

  console.log(`[OK] Cloudflare R2 mirror sync completed for ${args.tag} (${uploaded.length} objects).`);
  emitSummary(
    {
      ok: true,
      skipped: false,
      bucket,
      tag: args.tag,
      uploaded,
    },
    args.json
  );
}

const isEntrypoint = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isEntrypoint) {
  main().catch((err) => {
    console.error(`[ERROR] R2 mirror sync failed: ${err?.message || err}`);
    process.exit(1);
  });
}
