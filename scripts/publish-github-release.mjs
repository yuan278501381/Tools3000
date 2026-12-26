#!/usr/bin/env node
/**
 * publish-github-release.mjs — GitHub Immutable Releases 三步草稿原子发布器
 *
 * 严格遵循不可变发行版铁律，彻底杜绝直发 draft=false 触发 HTTP 422 空资产锁死与复用草稿变 untagged-*：
 *   Step 1: POST /releases (draft: true, tag_name: tag) 创建草稿发行版（若已存在对应草稿则幂等复用，
 *           并在 PATCH 更新草稿时始终显式重传 tag_name 防止 GitHub 丢失标签绑定）；
 *   Step 2: 逐个上传全部资产文件（优先经由 gh release upload 流式上传并自动继承 Windows 系统代理，
 *           彻底免疫 Node Undici 300s headersTimeout 大文件超时），并逐字节校验 state === "uploaded" && remoteSize === localSize；
 *   Step 3: 二次拉取草稿资产列表与 tag_name 确认全量齐全后，执行 PATCH /releases/{id}
 *           (tag_name: tag, draft: false, make_latest: "true") 原子锁定发布，
 *           最后带指数退避回查 /releases/tags/{tag} 验证线上主资产完整一致。
 *
 * 严格遵循系统 TLS/代理安全规范：自动读取 `gh auth token` 或 GITHUB_TOKEN/GH_TOKEN，绝不禁用 SSL 验证。
 */

import fs from 'node:fs';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';

export function parseArgs(argv) {
  const opts = {
    repo: 'yuan278501381/Tools3000',
    tag: '',
    title: '',
    notesFile: '',
    makeLatest: true,
    preRelease: false,
    allowUnsignedManifest: false,
    assets: [],
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    switch (a) {
      case '--repo': opts.repo = argv[++i]; break;
      case '--tag': opts.tag = argv[++i]; break;
      case '--title': opts.title = argv[++i]; break;
      case '--notes-file': opts.notesFile = argv[++i]; break;
      case '--no-latest': opts.makeLatest = false; break;
      case '--allow-unsigned-manifest': opts.allowUnsignedManifest = true; break;
      case '--prerelease':
        opts.preRelease = true;
        opts.makeLatest = false;
        break;
      case '--asset': opts.assets.push(argv[++i]); break;
      default: break;
    }
  }
  if (/-(?:alpha|beta|rc)\.\d+$/i.test(opts.tag)) {
    opts.preRelease = true;
    opts.makeLatest = false;
  }
  return opts;
}

/**
 * 构造草稿更新 PATCH 载荷：必须显式携带 tag_name，防止 GitHub Immutable Releases 在复用草稿转正时生成 untagged-*
 */
export function buildDraftUpdatePayload({ tag, title, notesBody, preRelease }) {
  return {
    tag_name: tag,
    name: title,
    body: notesBody,
    draft: true,
    prerelease: Boolean(preRelease),
  };
}

/**
 * 解析当前发布通道模式，便于日志与 CI 审计清晰区分：
 *   - beta-prerelease          : prerelease=true, make_latest="false"
 *   - stable-rollout-no-latest : prerelease=false, make_latest="false"（灰度放量或非主架构）
 *   - stable-latest            : prerelease=false, make_latest="true"（正式全量）
 */
export function resolveReleaseMode({ preRelease, makeLatest }) {
  if (preRelease) return 'beta-prerelease';
  return makeLatest ? 'stable-latest' : 'stable-rollout-no-latest';
}

/**
 * 构造原子转正发布 PATCH 载荷：显式重传 tag_name 并绑定不可变正式/预发布标记
 */
export function buildPublishPayload({ tag, preRelease, makeLatest }) {
  const effectiveMakeLatest = preRelease ? false : Boolean(makeLatest);
  return {
    tag_name: tag,
    draft: false,
    prerelease: Boolean(preRelease),
    make_latest: effectiveMakeLatest ? 'true' : 'false',
  };
}

/**
 * 解析 Windows 注册表 Internet Settings 的 ProxyServer 字段（支持 "127.0.0.1:10808" 或 "http=...;https=..."）
 */
export function parseWindowsProxyServer(rawValue) {
  const raw = String(rawValue || '').trim();
  if (!raw) return '';
  if (raw.includes('=')) {
    const parts = raw.split(';').map((s) => s.trim()).filter(Boolean);
    const httpsEntry = parts.find((p) => /^https=/i.test(p));
    const httpEntry = parts.find((p) => /^http=/i.test(p));
    const chosen = httpsEntry || httpEntry;
    if (!chosen) return '';
    const addr = chosen.slice(chosen.indexOf('=') + 1).trim();
    if (!addr) return '';
    return /^[a-z]+:\/\//i.test(addr) ? addr : `http://${addr}`;
  }
  return /^[a-z]+:\/\//i.test(raw) ? raw : `http://${raw}`;
}

function detectSystemProxyUrl() {
  const envProxy =
    process.env.HTTPS_PROXY ||
    process.env.https_proxy ||
    process.env.HTTP_PROXY ||
    process.env.http_proxy ||
    '';
  if (envProxy.trim()) return envProxy.trim();
  if (process.platform !== 'win32') return '';
  try {
    const enableOut = execFileSync(
      'reg',
      ['query', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings', '/v', 'ProxyEnable'],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true },
    );
    if (!/ProxyEnable\s+REG_DWORD\s+0x1\b/i.test(enableOut)) {
      return '';
    }
    const serverOut = execFileSync(
      'reg',
      ['query', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings', '/v', 'ProxyServer'],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true },
    );
    const m = serverOut.match(/ProxyServer\s+REG_SZ\s+(.+)/i);
    return m ? parseWindowsProxyServer(m[1]) : '';
  } catch {
    return '';
  }
}

function resolveGitHubToken() {
  if (process.env.GH_TOKEN && process.env.GH_TOKEN.trim()) return process.env.GH_TOKEN.trim();
  if (process.env.GITHUB_TOKEN && process.env.GITHUB_TOKEN.trim()) return process.env.GITHUB_TOKEN.trim();
  const out = execFileSync('gh', ['auth', 'token'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  }).trim();
  if (!out) throw new Error('无法获取 GitHub 访问令牌（请登录 gh CLI 或设置 GH_TOKEN）');
  return out;
}

export function guessContentType(fileName) {
  const ext = path.extname(fileName).toLowerCase();
  if (ext === '.exe') return 'application/vnd.microsoft.portable-executable';
  if (ext === '.zip') return 'application/zip';
  if (ext === '.txt' || ext === '.sha256' || ext === '.sig') return 'text/plain; charset=utf-8';
  return 'application/octet-stream';
}

/**
 * 发布前资产完整性门禁：若资产列表包含 SHA256SUMS.txt，则必须同步携带 SHA256SUMS.txt.sig，
 * 防止在 GitHub Immutable Release 转正锁定后无法补传 Ed25519 签名而阻断全量应用内自动更新。
 */
export function validateRequiredReleaseAssets(assetNames, { allowUnsignedManifest = false } = {}) {
  const normalized = new Set((assetNames || []).map((name) => path.basename(String(name || '')).toLowerCase()));
  if (normalized.has('sha256sums.txt') && !normalized.has('sha256sums.txt.sig') && !allowUnsignedManifest) {
    throw new Error(
      '发布前安全拦截：资产列表包含 SHA256SUMS.txt 但缺少 SHA256SUMS.txt.sig（Ed25519 清单签名）。' +
      'Immutable GitHub Release 转正后将永久锁定无法补传，并导致应用内自动更新验签失败！' +
      '请先运行 `node scripts/sign-release-manifest.mjs sign` 生成签名文件并一并传入 --asset。',
    );
  }
}

function hasGhCli() {
  const res = spawnSync('gh', ['--version'], { stdio: 'ignore', windowsHide: true });
  return res.status === 0;
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function ghApi(url, { token, method = 'GET', body = undefined, headers = {}, maxAttempts = 4 } = {}) {
  const canRetry = !body || typeof body === 'string' || Buffer.isBuffer(body) || body instanceof Uint8Array;
  const attempts = canRetry ? Math.max(1, maxAttempts) : 1;
  let lastError = null;
  for (let attempt = 1; attempt <= attempts; attempt++) {
    try {
      const res = await fetch(url, {
        method,
        headers: {
          Authorization: `Bearer ${token}`,
          Accept: 'application/vnd.github+json',
          'X-GitHub-Api-Version': '2022-11-28',
          'User-Agent': 'Tools3000-Release-Publisher/1.2',
          ...headers,
        },
        body,
      });
      const text = await res.text();
      let json = null;
      try { json = text ? JSON.parse(text) : null; } catch {}
      if (!res.ok && attempt < attempts && (res.status === 429 || res.status >= 500)) {
        const delayMs = attempt * 2000;
        console.warn(`[WARN] GitHub API ${method} ${url} 返回 HTTP ${res.status}，${delayMs}ms 后执行第 ${attempt + 1}/${attempts} 次重试...`);
        await sleep(delayMs);
        continue;
      }
      return { ok: res.ok, status: res.status, json, text };
    } catch (err) {
      lastError = err;
      if (attempt < attempts) {
        const delayMs = attempt * 2000;
        console.warn(`[WARN] GitHub API ${method} ${url} 网络瞬断 (${err?.message || err})，${delayMs}ms 后执行第 ${attempt + 1}/${attempts} 次重试...`);
        await sleep(delayMs);
        continue;
      }
    }
  }
  throw lastError || new Error(`GitHub API ${method} ${url} 请求失败`);
}

async function uploadAssetViaGhCli({ repo, tag, asset, proxyUrl, token }) {
  const env = { ...process.env };
  if (proxyUrl) {
    env.HTTP_PROXY = env.HTTP_PROXY || proxyUrl;
    env.HTTPS_PROXY = env.HTTPS_PROXY || proxyUrl;
  }
  if (token && !env.GH_TOKEN && !env.GITHUB_TOKEN) {
    env.GH_TOKEN = token;
  }

  for (let attempt = 1; attempt <= 3; attempt++) {
    const res = spawnSync(
      'gh',
      ['release', 'upload', tag, asset.abs, '--repo', repo, '--clobber'],
      { encoding: 'utf8', env, windowsHide: true },
    );
    if (res.status === 0) {
      return true;
    }
    const errSnippet = (res.stderr || res.stdout || '').trim().slice(0, 240);
    console.warn(`[WARN] gh release upload ${asset.name} 第 ${attempt}/3 次失败 (exit=${res.status}): ${errSnippet}`);
    if (attempt < 3) {
      await sleep(attempt * 2000);
    }
  }
  return false;
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!opts.tag) throw new Error('缺少必需参数 --tag');
  if (!opts.notesFile || !fs.existsSync(opts.notesFile)) {
    throw new Error(`找不到发布说明文件: ${opts.notesFile}`);
  }
  if (opts.assets.length === 0) {
    throw new Error('至少需要通过 --asset 指定 1 个发布资产文件');
  }

  const proxyUrl = detectSystemProxyUrl();
  if (proxyUrl) {
    process.env.HTTP_PROXY = process.env.HTTP_PROXY || proxyUrl;
    process.env.HTTPS_PROXY = process.env.HTTPS_PROXY || proxyUrl;
    process.env.NODE_USE_ENV_PROXY = process.env.NODE_USE_ENV_PROXY || '1';
  }

  const localAssets = opts.assets.map((p) => {
    const abs = path.resolve(p);
    if (!fs.existsSync(abs)) throw new Error(`找不到待上传资产: ${abs}`);
    const st = fs.statSync(abs);
    if (!st.isFile() || st.size <= 0) throw new Error(`资产文件无效或为空: ${abs}`);
    return { abs, name: path.basename(abs), size: st.size };
  });

  validateRequiredReleaseAssets(
    localAssets.map((a) => a.name),
    { allowUnsignedManifest: opts.allowUnsignedManifest },
  );

  const token = resolveGitHubToken();
  const apiBase = `https://api.github.com/repos/${opts.repo}`;
  const notesBody = fs.readFileSync(opts.notesFile, 'utf8');
  const title = opts.title || `Tools3000 ${opts.tag}`;
  const ghAvailable = hasGhCli();

  // 0. 严禁覆盖已存在的正式发行版
  const existingPub = await ghApi(`${apiBase}/releases/tags/${encodeURIComponent(opts.tag)}`, { token });
  if (existingPub.ok && existingPub.json && existingPub.json.draft === false) {
    throw new Error(`正式 GitHub Release ${opts.tag} 已存在 (id=${existingPub.json.id})，严禁覆盖不可变正式版本！`);
  }

  // 1. 创建或复用同 Tag 草稿发行版 (draft: true)
  let draft = null;
  const listRes = await ghApi(`${apiBase}/releases?per_page=30`, { token });
  if (listRes.ok && Array.isArray(listRes.json)) {
    draft = listRes.json.find((r) => r.draft === true && r.tag_name === opts.tag) || null;
  }

  if (draft) {
    console.log(`[INFO] 发现已存在的 ${opts.tag} 草稿发行版 (id=${draft.id})，执行幂等更新并核验资产...`);
    const upd = await ghApi(`${apiBase}/releases/${draft.id}`, {
      token,
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(buildDraftUpdatePayload({
        tag: opts.tag,
        title,
        notesBody,
        preRelease: opts.preRelease,
      })),
    });
    if (!upd.ok || !upd.json) throw new Error(`更新草稿发行版失败 (HTTP ${upd.status}): ${upd.text}`);
    if (upd.json.tag_name !== opts.tag) {
      throw new Error(`草稿发行版 tag_name 异常: expected=${opts.tag}, actual=${upd.json.tag_name}`);
    }
    draft = upd.json;
  } else {
    console.log(`[INFO] [Step 1/3] 创建草稿 GitHub Release: ${opts.tag} (draft=true, prerelease=${opts.preRelease})...`);
    const created = await ghApi(`${apiBase}/releases`, {
      token,
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(buildDraftUpdatePayload({
        tag: opts.tag,
        title,
        notesBody,
        preRelease: opts.preRelease,
      })),
    });
    if (!created.ok || !created.json) throw new Error(`创建草稿发行版失败 (HTTP ${created.status}): ${created.text}`);
    if (created.json.tag_name !== opts.tag) {
      throw new Error(`新建草稿 tag_name 异常: expected=${opts.tag}, actual=${created.json.tag_name}`);
    }
    draft = created.json;
    console.log(`[OK] 草稿发行版已创建: id=${draft.id}`);
  }

  // 2. 上传全部资产并逐字节核验 state=uploaded && size 匹配
  const uploadBase = String(draft.upload_url || '').replace(/\{[^}]*\}$/, '');
  if (!uploadBase) throw new Error('草稿发行版缺少 upload_url');

  const currentAssets = Array.isArray(draft.assets) ? draft.assets : [];
  console.log(`[INFO] [Step 2/3] 逐个上传并核验 ${localAssets.length} 个资产...`);
  for (const asset of localAssets) {
    const existing = currentAssets.find((a) => a.name === asset.name);
    if (existing) {
      if (existing.state === 'uploaded' && existing.size === asset.size) {
        console.log(`[OK] 资产已完整存在于草稿中，跳过重复上传: ${asset.name} (${asset.size} bytes)`);
        continue;
      }
      console.log(`[WARN] 清理草稿中不完整旧资产: ${asset.name} (id=${existing.id}, state=${existing.state}, size=${existing.size})`);
      await ghApi(`${apiBase}/releases/assets/${existing.id}`, { token, method: 'DELETE' });
    }

    let uploadedViaGh = false;
    if (ghAvailable) {
      uploadedViaGh = await uploadAssetViaGhCli({
        repo: opts.repo,
        tag: opts.tag,
        asset,
        proxyUrl,
        token,
      });
    }

    if (uploadedViaGh) {
      const refreshed = await ghApi(`${apiBase}/releases/${draft.id}`, { token });
      const ra = refreshed.ok && refreshed.json
        ? (refreshed.json.assets || []).find((a) => a.name === asset.name)
        : null;
      if (!ra || ra.state !== 'uploaded' || ra.size !== asset.size) {
        throw new Error(`资产 ${asset.name} 校验失败: state=${ra?.state}, remoteSize=${ra?.size}, localSize=${asset.size}`);
      }
      console.log(`[OK] 上传并验真通过 (gh 流式): ${asset.name} (${ra.size} bytes, state=${ra.state})`);
    } else {
      const buf = fs.readFileSync(asset.abs);
      const upUrl = `${uploadBase}?name=${encodeURIComponent(asset.name)}`;
      const upRes = await ghApi(upUrl, {
        token,
        method: 'POST',
        headers: {
          'Content-Type': guessContentType(asset.name),
          'Content-Length': String(buf.length),
        },
        body: buf,
      });
      if (!upRes.ok || !upRes.json) {
        throw new Error(`上传资产 ${asset.name} 失败 (HTTP ${upRes.status}): ${upRes.text}`);
      }
      if (upRes.json.state !== 'uploaded' || upRes.json.size !== asset.size) {
        throw new Error(`资产 ${asset.name} 校验失败: state=${upRes.json.state}, remoteSize=${upRes.json.size}, localSize=${asset.size}`);
      }
      console.log(`[OK] 上传并验真通过: ${asset.name} (${upRes.json.size} bytes, state=${upRes.json.state})`);
    }
  }

  // 2.5 二次读取草稿全量资产表与 tag_name，确认 100% 齐全且标签未漂移后再解锁发布
  const verifyDraft = await ghApi(`${apiBase}/releases/${draft.id}`, { token });
  if (!verifyDraft.ok || !verifyDraft.json) {
    throw new Error(`二次查验草稿失败 (HTTP ${verifyDraft.status})`);
  }
  if (verifyDraft.json.tag_name !== opts.tag) {
    throw new Error(`发布前终审失败，草稿 tag_name 异常: expected=${opts.tag}, actual=${verifyDraft.json.tag_name}`);
  }
  const remoteMap = new Map((verifyDraft.json.assets || []).map((a) => [a.name, a]));
  for (const asset of localAssets) {
    const ra = remoteMap.get(asset.name);
    if (!ra || ra.state !== 'uploaded' || ra.size !== asset.size) {
      throw new Error(`发布前终审失败，草稿缺少完整资产: ${asset.name}`);
    }
  }

  // 3. 原子切换为发布态并锁定不可变资产（显式传入 tag_name，杜绝 untagged-* 漂移）
  const pubPayload = buildPublishPayload({
    tag: opts.tag,
    preRelease: opts.preRelease,
    makeLatest: opts.makeLatest,
  });
  const releaseMode = resolveReleaseMode({
    preRelease: opts.preRelease,
    makeLatest: opts.makeLatest,
  });
  console.log(`[INFO] [Step 3/3] 原子发布并锁定 ${opts.tag} (mode=${releaseMode}, draft=false, prerelease=${pubPayload.prerelease}, make_latest=${pubPayload.make_latest})...`);
  const pubRes = await ghApi(`${apiBase}/releases/${draft.id}`, {
    token,
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(pubPayload),
  });
  if (!pubRes.ok || !pubRes.json || pubRes.json.draft !== false) {
    throw new Error(`原子发布失败 (HTTP ${pubRes.status}): ${pubRes.text}`);
  }
  if (pubRes.json.tag_name !== opts.tag) {
    throw new Error(`原子发布后 tag_name 异常: expected=${opts.tag}, actual=${pubRes.json.tag_name}`);
  }

  // 3.5 带指数退避回查线上 Tag 验真（免疫 GitHub 发布瞬间的最终一致性读延迟）
  let finalCheck = null;
  for (const delayMs of [0, 1500, 3000, 5000]) {
    if (delayMs > 0) await sleep(delayMs);
    finalCheck = await ghApi(`${apiBase}/releases/tags/${encodeURIComponent(opts.tag)}`, { token });
    if (finalCheck.ok && finalCheck.json && (finalCheck.json.assets || []).length >= localAssets.length) {
      break;
    }
  }
  if (!finalCheck || !finalCheck.ok || !finalCheck.json || (finalCheck.json.assets || []).length < localAssets.length) {
    throw new Error(`发布后线上验真异常: ${finalCheck?.status}`);
  }
  if (finalCheck.json.tag_name !== opts.tag) {
    throw new Error(`发布后线上 tag_name 不匹配: expected=${opts.tag}, actual=${finalCheck.json.tag_name}`);
  }
  if (Boolean(finalCheck.json.prerelease) !== Boolean(opts.preRelease)) {
    throw new Error(`发布后线上 prerelease 标志不匹配: expected=${opts.preRelease}, actual=${finalCheck.json.prerelease}`);
  }
  console.log(`[OK] GitHub Release ${opts.tag} 原子发布并验真成功: ${finalCheck.json.html_url} (mode=${releaseMode}, prerelease=${finalCheck.json.prerelease}, make_latest=${pubPayload.make_latest}, assets=${finalCheck.json.assets.length}, immutable=${finalCheck.json.immutable})`);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;

if (isEntrypoint) {
  main().catch((err) => {
    console.error(`[ERROR] ${err?.message || err}`);
    process.exit(1);
  });
}
