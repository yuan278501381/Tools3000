#!/usr/bin/env node
/**
 * publish-github-release.mjs — GitHub Immutable Releases 三步草稿原子发布器
 *
 * 严格遵循不可变发行版铁律，彻底杜绝直发 draft=false 触发 HTTP 422 空资产锁死：
 *   Step 1: POST /releases (draft: true) 创建草稿发行版（若已存在对应草稿则幂等复用）；
 *   Step 2: 逐个上传全部资产文件，并逐字节校验 state === "uploaded" && remoteSize === localSize；
 *   Step 3: 二次拉取草稿资产列表确认全量齐全后，执行 PATCH /releases/{id} (draft: false, make_latest: "true")
 *           原子锁定发布，最后回查 /releases/latest 验证线上主资产完整一致。
 *
 * 严格遵循系统 TLS/代理安全规范：自动读取 `gh auth token` 或 GITHUB_TOKEN/GH_TOKEN，
 * 使用 Node 原生 fetch（自动读取 NODE_EXTRA_CA_CERTS 进行严格 TLS 证书校验），绝不禁用 SSL 验证。
 */

import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

function parseArgs(argv) {
  const opts = {
    repo: 'yuan278501381/Tools3000',
    tag: '',
    title: '',
    notesFile: '',
    makeLatest: true,
    preRelease: false,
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

function guessContentType(fileName) {
  const ext = path.extname(fileName).toLowerCase();
  if (ext === '.exe') return 'application/vnd.microsoft.portable-executable';
  if (ext === '.zip') return 'application/zip';
  if (ext === '.txt' || ext === '.sha256') return 'text/plain; charset=utf-8';
  return 'application/octet-stream';
}

async function ghApi(url, { token, method = 'GET', body = undefined, headers = {} } = {}) {
  const res = await fetch(url, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: 'application/vnd.github+json',
      'X-GitHub-Api-Version': '2022-11-28',
      'User-Agent': 'Tools3000-Release-Publisher/1.0',
      ...headers,
    },
    body,
  });
  const text = await res.text();
  let json = null;
  try { json = text ? JSON.parse(text) : null; } catch {}
  return { ok: res.ok, status: res.status, json, text };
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

  const localAssets = opts.assets.map((p) => {
    const abs = path.resolve(p);
    if (!fs.existsSync(abs)) throw new Error(`找不到待上传资产: ${abs}`);
    const st = fs.statSync(abs);
    if (!st.isFile() || st.size <= 0) throw new Error(`资产文件无效或为空: ${abs}`);
    return { abs, name: path.basename(abs), size: st.size };
  });

  const token = resolveGitHubToken();
  const apiBase = `https://api.github.com/repos/${opts.repo}`;
  const notesBody = fs.readFileSync(opts.notesFile, 'utf8');
  const title = opts.title || `Tools3000 ${opts.tag}`;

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
      body: JSON.stringify({ name: title, body: notesBody, draft: true, prerelease: opts.preRelease }),
    });
    if (!upd.ok) throw new Error(`更新草稿发行版失败 (HTTP ${upd.status}): ${upd.text}`);
    draft = upd.json;
  } else {
    console.log(`[INFO] [Step 1/3] 创建草稿 GitHub Release: ${opts.tag} (draft=true, prerelease=${opts.preRelease})...`);
    const created = await ghApi(`${apiBase}/releases`, {
      token,
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        tag_name: opts.tag,
        name: title,
        body: notesBody,
        draft: true,
        prerelease: opts.preRelease,
      }),
    });
    if (!created.ok) throw new Error(`创建草稿发行版失败 (HTTP ${created.status}): ${created.text}`);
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

  // 2.5 二次读取草稿全量资产表确认 100% 齐全后再解锁发布
  const verifyDraft = await ghApi(`${apiBase}/releases/${draft.id}`, { token });
  if (!verifyDraft.ok || !verifyDraft.json) {
    throw new Error(`二次查验草稿失败 (HTTP ${verifyDraft.status})`);
  }
  const remoteMap = new Map((verifyDraft.json.assets || []).map((a) => [a.name, a]));
  for (const asset of localAssets) {
    const ra = remoteMap.get(asset.name);
    if (!ra || ra.state !== 'uploaded' || ra.size !== asset.size) {
      throw new Error(`发布前终审失败，草稿缺少完整资产: ${asset.name}`);
    }
  }

  // 3. 原子切换为发布态并锁定不可变资产（Pre-release 强制 prerelease=true, make_latest=false 绝不污染正式通道）
  const effectiveMakeLatest = opts.preRelease ? false : opts.makeLatest;
  console.log(`[INFO] [Step 3/3] 原子发布并锁定 ${opts.tag} (draft=false, prerelease=${opts.preRelease}, make_latest=${effectiveMakeLatest})...`);
  const pubRes = await ghApi(`${apiBase}/releases/${draft.id}`, {
    token,
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      draft: false,
      prerelease: opts.preRelease,
      make_latest: effectiveMakeLatest ? 'true' : 'false',
    }),
  });
  if (!pubRes.ok || !pubRes.json || pubRes.json.draft !== false) {
    throw new Error(`原子发布失败 (HTTP ${pubRes.status}): ${pubRes.text}`);
  }

  // 3.5 回查线上 Tag 验真（核验资产数量与 prerelease 标志严格吻合）
  const finalCheck = await ghApi(`${apiBase}/releases/tags/${encodeURIComponent(opts.tag)}`, { token });
  if (!finalCheck.ok || !finalCheck.json || (finalCheck.json.assets || []).length < localAssets.length) {
    throw new Error(`发布后线上验真异常: ${finalCheck.status}`);
  }
  if (Boolean(finalCheck.json.prerelease) !== Boolean(opts.preRelease)) {
    throw new Error(`发布后线上 prerelease 标志不匹配: expected=${opts.preRelease}, actual=${finalCheck.json.prerelease}`);
  }
  console.log(`[OK] GitHub Release ${opts.tag} 原子发布并验真成功: ${finalCheck.json.html_url} (prerelease=${finalCheck.json.prerelease}, assets=${finalCheck.json.assets.length}, immutable=${finalCheck.json.immutable})`);
}

main().catch((err) => {
  console.error(`[ERROR] ${err?.message || err}`);
  process.exit(1);
});
