// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 Zero-PII Update Cache Gateway & Aggregate Active Counter
// Host: https://api.tools3000.org
//
// Copyright (c) 2026 Yy1 (yuan278501381). GPL-3.0 License.
//
// Privacy Contract (Auditable by Source & Packet Capture):
// - Zero IP reads, zero IP storage, zero request logs, zero cookies, zero device IDs.
// - Daily / Weekly / Monthly deduplication happens strictly on the client via local dates.
// - Server only increments aggregate integer buckets when client sends d=1 / w=1 / m=1.
// ─────────────────────────────────────────────────────────────────────────────

export const ALLOWED_ARCH = new Set(['x64', 'arm64']);
export const ALLOWED_OS = new Set(['w10', 'w11', 'ws']);
export const ALLOWED_LANG = new Set(['zh', 'zh-tw', 'en', 'ja', 'ko', 'ru', 'pt-br', 'es']);
export const ALLOWED_PKG = new Set(['setup', 'portable', 'scoop', 'winget']);

const SEMVER_RE = /^\d{1,2}\.\d{1,3}\.\d{1,3}$/;
const DEFAULT_OWNER = 'yuan278501381';
const DEFAULT_REPO = 'Tools3000';
const DEFAULT_CACHE_TTL_SEC = 300;
const RELEASE_CACHE_KEY = 'latest_release_v1';
const MAX_RELEASE_BODY_CHARS = 8192;

function pad2(n) {
  return String(n).padStart(2, '0');
}

/**
 * Compute UTC day (YYYY-MM-DD), ISO-8601 week (YYYY-Www), and month (YYYY-MM).
 */
export function getUtcCalendarBuckets(now = new Date()) {
  const year = now.getUTCFullYear();
  const month = now.getUTCMonth() + 1;
  const day = now.getUTCDate();

  const dayStr = `${year}-${pad2(month)}-${pad2(day)}`;
  const monthStr = `${year}-${pad2(month)}`;

  // ISO-8601 week calculation in pure UTC
  const tmp = new Date(Date.UTC(year, now.getUTCMonth(), day));
  const isoDow = tmp.getUTCDay() || 7; // Mon=1 .. Sun=7
  tmp.setUTCDate(tmp.getUTCDate() + 4 - isoDow);
  const isoYear = tmp.getUTCFullYear();
  const yearStart = new Date(Date.UTC(isoYear, 0, 1));
  const weekNo = Math.ceil((((tmp - yearStart) / 86400000) + 1) / 7);
  const weekStr = `${isoYear}-W${pad2(weekNo)}`;

  return { day: dayStr, week: weekStr, month: monthStr };
}

/**
 * Validate whitelisted query params and produce the exact list of counter bucket keys to increment.
 * Returns [] if no deduplication flag (d/w/m) is set or params are absent.
 */
export function extractStatIncrements(searchParams, now = new Date()) {
  const dFlag = searchParams.get('d') === '1';
  const wFlag = searchParams.get('w') === '1';
  const mFlag = searchParams.get('m') === '1';
  if (!dFlag && !wFlag && !mFlag) {
    return [];
  }

  const rawVer = (searchParams.get('v') || '').trim().replace(/^v/i, '');
  // Require a valid SemVer to block blind crawler noise on /v1/latest?d=1
  if (!SEMVER_RE.test(rawVer)) {
    return [];
  }

  const { day, week, month } = getUtcCalendarBuckets(now);
  const keys = [];

  if (dFlag) {
    keys.push(`dau:${day}`);
  }
  if (wFlag) {
    keys.push(`wau:${week}`);
  }
  if (mFlag) {
    keys.push(`mau:${month}`);
    keys.push(`ver:${month}:${rawVer}`);

    const arch = (searchParams.get('a') || '').trim().toLowerCase();
    if (ALLOWED_ARCH.has(arch)) {
      keys.push(`arch:${month}:${arch}`);
    }
    const os = (searchParams.get('o') || '').trim().toLowerCase();
    if (ALLOWED_OS.has(os)) {
      keys.push(`os:${month}:${os}`);
    }
    const lang = (searchParams.get('l') || '').trim().toLowerCase();
    if (ALLOWED_LANG.has(lang)) {
      keys.push(`lang:${month}:${lang}`);
    }
    const pkg = (searchParams.get('p') || '').trim().toLowerCase();
    if (ALLOWED_PKG.has(pkg)) {
      keys.push(`pkg:${month}:${pkg}`);
    }
  }

  return keys;
}

/**
 * Strictly sanitize GitHub Release JSON: keep only trusted fields & official download URLs.
 */
export function sanitizeReleasePayload(raw, owner = DEFAULT_OWNER, repo = DEFAULT_REPO) {
  if (!raw || typeof raw !== 'object') return null;
  const tagName = typeof raw.tag_name === 'string' ? raw.tag_name.trim() : '';
  if (!tagName) return null;

  const expectedDownloadPrefix = `https://github.com/${owner}/${repo}/releases/download/`.toLowerCase();
  const expectedHtmlPrefix = `https://github.com/${owner}/${repo}/releases`.toLowerCase();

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
      if (!name || name.length > 160 || name.includes('..') || name.includes('/') || name.includes('\\')) {
        continue;
      }
      if (!dlUrl.toLowerCase().startsWith(expectedDownloadPrefix)) {
        continue;
      }
      assets.push({ name, size, browser_download_url: dlUrl });
    }
  }

  return {
    tag_name: tagName,
    name: typeof raw.name === 'string' ? raw.name.trim() : tagName,
    html_url: htmlUrl,
    body,
    published_at: typeof raw.published_at === 'string' ? raw.published_at : '',
    assets,
    gateway: 'tools3000-api',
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
  const ver = tag.replace(/^v/i, '');
  return SEMVER_RE.test(ver) ? `v${ver}` : '';
}

/**
 * Build trusted official release payload from a release tag + SHA256SUMS.txt manifest (zero GitHub API quota cost).
 */
export function buildReleasePayloadFromChecksums(tagName, sha256SumsText, owner = DEFAULT_OWNER, repo = DEFAULT_REPO) {
  const ver = String(tagName || '').trim().replace(/^v/i, '');
  if (!SEMVER_RE.test(ver)) return null;
  const tag = `v${ver}`;
  const baseDownload = `https://github.com/${owner}/${repo}/releases/download/${tag}`;
  const seen = new Set();
  const assets = [];

  if (typeof sha256SumsText === 'string' && sha256SumsText.trim()) {
    for (const rawLine of sha256SumsText.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line) continue;
      // 格式: <64-hex>  <filename> 或 <64-hex> *<filename>
      const m = line.match(/^[0-9a-fA-F]{64}\s+\*?(.+)$/);
      if (!m) continue;
      const name = m[1].trim();
      if (!name || name.length > 160 || name.includes('..') || name.includes('/') || name.includes('\\')) continue;
      if (seen.has(name)) continue;
      seen.add(name);
      assets.push({
        name,
        size: 0,
        browser_download_url: `${baseDownload}/${name}`,
      });
    }
  }

  // 兜底补齐标准安装包、便携包与官方 SHA256SUMS.txt 校验清单
  const standardFallbackNames = [
    `Tools3000-${tag}-Setup.exe`,
    `Tools3000-${tag}-win-x64-portable.zip`,
    'SHA256SUMS.txt',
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
    assets,
  }, owner, repo);
}

/**
 * Constant-time string comparison for admin stats token verification.
 */
export function timingSafeEqualStr(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string') return false;
  const enc = new TextEncoder();
  const ab = enc.encode(a);
  const bb = enc.encode(b);
  if (ab.length === 0 || ab.length !== bb.length) return false;
  let diff = 0;
  for (let i = 0; i < ab.length; i++) {
    diff |= ab[i] ^ bb[i];
  }
  return diff === 0;
}

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function listRecentDays(now, count) {
  const days = [];
  for (let i = count - 1; i >= 0; i--) {
    const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - i));
    days.push(getUtcCalendarBuckets(d).day);
  }
  return days;
}

function listRecentMonths(now, count) {
  const months = [];
  for (let i = count - 1; i >= 0; i--) {
    const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - i, 1));
    months.push(getUtcCalendarBuckets(d).month);
  }
  return months;
}

/**
 * Aggregate raw stat_counters rows into dashboard-ready structured summary.
 */
export function aggregateStatsRows(rows, now = new Date()) {
  const map = new Map();
  for (const r of rows || []) {
    if (r && typeof r.bucket_key === 'string') {
      map.set(r.bucket_key, Number(r.count) || 0);
    }
  }

  const cur = getUtcCalendarBuckets(now);
  const yesterday = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 1))
  ).day;
  const prevWeek = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 7))
  ).week;
  const prevMonth = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - 1, 1))
  ).month;

  const dailySeries = listRecentDays(now, 30).map((day) => ({
    day,
    count: map.get(`dau:${day}`) || 0,
  }));

  const monthlySeries = listRecentMonths(now, 12).map((month) => ({
    month,
    count: map.get(`mau:${month}`) || 0,
  }));

  const extractBreakdown = (prefix) => {
    const fullPrefix = `${prefix}:${cur.month}:`;
    const items = [];
    for (const [k, v] of map.entries()) {
      if (k.startsWith(fullPrefix) && v > 0) {
        items.push({ label: k.slice(fullPrefix.length), count: v });
      }
    }
    items.sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
    return items;
  };

  return {
    generatedAtUtc: now.toISOString(),
    zeroPiiGuaranteed: true,
    currentBuckets: cur,
    summary: {
      dauToday: map.get(`dau:${cur.day}`) || 0,
      dauYesterday: map.get(`dau:${yesterday}`) || 0,
      wauThisWeek: map.get(`wau:${cur.week}`) || 0,
      wauLastWeek: map.get(`wau:${prevWeek}`) || 0,
      mauThisMonth: map.get(`mau:${cur.month}`) || 0,
      mauLastMonth: map.get(`mau:${prevMonth}`) || 0,
    },
    dailySeries,
    monthlySeries,
    breakdowns: {
      version: extractBreakdown('ver'),
      arch: extractBreakdown('arch'),
      os: extractBreakdown('os'),
      lang: extractBreakdown('lang'),
      pkg: extractBreakdown('pkg'),
    },
  };
}

function renderBarSvg(series, labelKey) {
  const width = 760;
  const height = 160;
  const padX = 12;
  const padY = 16;
  const innerW = width - padX * 2;
  const innerH = height - padY * 2 - 18;
  const maxVal = Math.max(1, ...series.map((s) => s.count));
  const step = innerW / Math.max(1, series.length);
  const barW = Math.max(4, step - 4);

  const bars = series.map((item, idx) => {
    const h = Math.round((item.count / maxVal) * innerH);
    const x = (padX + idx * step + (step - barW) / 2).toFixed(1);
    const y = (padY + innerH - h).toFixed(1);
    const lbl = escapeHtml(item[labelKey]);
    return `<g><title>${lbl}: ${item.count}</title><rect x="${x}" y="${y}" width="${barW.toFixed(1)}" height="${Math.max(2, h)}" rx="3" fill="var(--accent)" opacity="${item.count > 0 ? '0.9' : '0.22'}" /></g>`;
  }).join('');

  const firstLbl = escapeHtml(series[0]?.[labelKey] || '');
  const midLbl = escapeHtml(series[Math.floor(series.length / 2)]?.[labelKey] || '');
  const lastLbl = escapeHtml(series[series.length - 1]?.[labelKey] || '');

  return `<svg viewBox="0 0 ${width} ${height}" width="100%" role="img" aria-label="Activity trend chart">
    <line x1="${padX}" y1="${padY + innerH}" x2="${width - padX}" y2="${padY + innerH}" stroke="var(--line)" stroke-width="1" />
    ${bars}
    <text x="${padX}" y="${height - 2}" fill="var(--muted)" font-size="11">${firstLbl}</text>
    <text x="${width / 2}" y="${height - 2}" fill="var(--muted)" font-size="11" text-anchor="middle">${midLbl}</text>
    <text x="${width - padX}" y="${height - 2}" fill="var(--muted)" font-size="11" text-anchor="end">${lastLbl}</text>
  </svg>`;
}

function renderBreakdownRows(items) {
  const total = items.reduce((acc, it) => acc + it.count, 0);
  if (items.length === 0) {
    return '<p class="empty">暂无本月数据</p>';
  }
  return items.map((it) => {
    const pct = total > 0 ? ((it.count / total) * 100).toFixed(1) : '0.0';
    return `<div class="bd-row">
          <div class="bd-head"><span class="bd-lbl">${escapeHtml(it.label)}</span><span class="bd-val">${it.count} (${pct}%)</span></div>
          <div class="bd-track"><div class="bd-fill" style="width:${pct}%"></div></div>
        </div>`;
  }).join('');
}

function renderBreakdownCard(title, items) {
  return `<section class="card"><h3>${escapeHtml(title)}</h3>${renderBreakdownRows(items)}</section>`;
}

function renderGroupedBreakdownCard(title, groups) {
  const bodyHtml = groups.map((g, idx) => {
    const cls = idx > 0 ? 'bd-subgroup bd-subgroup--sep' : 'bd-subgroup';
    return `<div class="${cls}"><div class="bd-subhead">${escapeHtml(g.label)}</div>${renderBreakdownRows(g.items)}</div>`;
  }).join('');
  return `<section class="card"><h3>${escapeHtml(title)}</h3>${bodyHtml}</section>`;
}

/**
 * Render self-contained, zero-CDN, zero-Emoji private HTML dashboard for /stats.
 */
export function renderDashboardHtml(stats) {
  const s = stats.summary;
  const b = stats.breakdowns;
  const monthLabel = escapeHtml(stats.currentBuckets.month);
  const dayLabel = escapeHtml(stats.currentBuckets.day);
  const weekLabel = escapeHtml(stats.currentBuckets.week);

  return `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <meta name="robots" content="noindex, nofollow" />
  <title>Tools3000 零隐私活跃看板</title>
  <style>
    :root {
      color-scheme: dark light;
      --bg: #0f1115;
      --card: #171a21;
      --line: #272c38;
      --text: #eef1f7;
      --muted: #9aa4b6;
      --accent: #3b82f6;
      --accent-soft: rgba(59, 130, 246, 0.16);
      --font-sans: 'Inter Variable', 'Segoe UI Variable Text', -apple-system, 'PingFang SC', 'Microsoft YaHei UI', sans-serif;
      --font-mono: 'JetBrains Mono', 'Cascadia Code', 'Consolas', monospace;
    }
    @media (prefers-color-scheme: light) {
      :root {
        --bg: #f6f7f9;
        --card: #ffffff;
        --line: #e4e7ee;
        --text: #151922;
        --muted: #5c6678;
        --accent: #2563eb;
        --accent-soft: rgba(37, 99, 235, 0.12);
      }
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      padding: 24px 18px 40px;
      background: var(--bg);
      color: var(--text);
      font-family: var(--font-sans);
      line-height: 1.5;
    }
    .wrap { max-width: 960px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }
    header { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: baseline; gap: 8px; }
    h1 { margin: 0; font-size: 1.35rem; font-weight: 700; letter-spacing: -0.02em; }
    .meta { font-size: 0.84rem; color: var(--muted); font-family: var(--font-mono); }
    .badge {
      display: inline-block; padding: 2px 8px; border-radius: 999px;
      background: var(--accent-soft); color: var(--accent); font-size: 0.78rem; font-weight: 600;
    }
    .kpi-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
    .bd-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
    @media (max-width: 700px) {
      .kpi-grid, .bd-grid { grid-template-columns: 1fr; }
    }
    .card {
      background: var(--card);
      border: 1px solid var(--line);
      border-radius: 12px;
      padding: 16px;
    }
    .kpi-label { font-size: 0.84rem; color: var(--muted); font-weight: 600; }
    .kpi-num {
      margin: 6px 0 4px;
      font-size: 2rem;
      font-weight: 700;
      font-variant-numeric: tabular-nums lining-nums;
      letter-spacing: -0.03em;
    }
    .kpi-sub { font-size: 0.82rem; color: var(--muted); font-variant-numeric: tabular-nums lining-nums; }
    h2, h3 { margin: 0 0 12px; font-size: 0.96rem; font-weight: 650; }
    .bd-row { margin-bottom: 10px; }
    .bd-row:last-child { margin-bottom: 0; }
    .bd-head {
      display: flex; justify-content: space-between; gap: 8px;
      font-size: 0.84rem; margin-bottom: 4px;
      font-variant-numeric: tabular-nums lining-nums;
    }
    .bd-lbl { font-family: var(--font-mono); font-weight: 600; }
    .bd-val { color: var(--muted); }
    .bd-track { height: 7px; border-radius: 999px; background: var(--line); overflow: hidden; }
    .bd-fill { height: 100%; border-radius: 999px; background: var(--accent); }
    .bd-subgroup--sep { margin-top: 14px; padding-top: 12px; border-top: 1px solid var(--line); }
    .bd-subhead { font-size: 0.78rem; font-weight: 650; color: var(--muted); margin-bottom: 8px; letter-spacing: 0.02em; }
    .empty { margin: 0; font-size: 0.84rem; color: var(--muted); }
  </style>
</head>
<body>
  <main class="wrap">
    <header>
      <div>
        <h1>Tools3000 零隐私活跃看板 <span class="badge">ZERO-PII</span></h1>
      </div>
      <div class="meta">UTC ${escapeHtml(stats.generatedAtUtc.slice(0, 19).replace('T', ' '))}</div>
    </header>

    <section class="kpi-grid">
      <article class="card">
        <div class="kpi-label">今日活跃 DAU (${dayLabel})</div>
        <div class="kpi-num">${s.dauToday}</div>
        <div class="kpi-sub">昨日: ${s.dauYesterday}</div>
      </article>
      <article class="card">
        <div class="kpi-label">本周活跃 WAU (${weekLabel})</div>
        <div class="kpi-num">${s.wauThisWeek}</div>
        <div class="kpi-sub">上周: ${s.wauLastWeek}</div>
      </article>
      <article class="card">
        <div class="kpi-label">本月活跃 MAU (${monthLabel})</div>
        <div class="kpi-num">${s.mauThisMonth}</div>
        <div class="kpi-sub">上月: ${s.mauLastMonth}</div>
      </article>
    </section>

    <section class="card">
      <h2>近 30 天 DAU 趋势</h2>
      ${renderBarSvg(stats.dailySeries, 'day')}
    </section>

    <section class="card">
      <h2>近 12 个月 MAU 趋势</h2>
      ${renderBarSvg(stats.monthlySeries, 'month')}
    </section>

    <div class="bd-grid">
      ${renderBreakdownCard(`本月版本分布 (${monthLabel})`, b.version)}
      ${renderBreakdownCard(`本月分发形态 (${monthLabel})`, b.pkg)}
      ${renderBreakdownCard(`本月界面语种 (${monthLabel})`, b.lang)}
      ${renderGroupedBreakdownCard(`本月系统与架构 (${monthLabel})`, [
        { label: '操作系统', items: b.os },
        { label: 'CPU 架构', items: b.arch },
      ])}
    </div>
  </main>
</body>
</html>`;
}

async function incrementCountersInD1(db, keys) {
  if (!db || !keys || keys.length === 0) return;
  const stmt = db.prepare(
    'INSERT INTO stat_counters (bucket_key, count) VALUES (?1, 1) ON CONFLICT(bucket_key) DO UPDATE SET count = count + 1'
  );
  await db.batch(keys.map((k) => stmt.bind(k)));
}

async function fetchLatestReleaseWithCache(env, ctx) {
  const owner = env.GITHUB_OWNER || DEFAULT_OWNER;
  const repo = env.GITHUB_REPO || DEFAULT_REPO;
  const ttlSec = Math.max(60, Number.parseInt(env.CACHE_TTL_SECONDS || String(DEFAULT_CACHE_TTL_SEC), 10) || DEFAULT_CACHE_TTL_SEC);
  const nowSec = Math.floor(Date.now() / 1000);

  // 1. Cloudflare Edge Cache（内存级零 D1 读取开销）
  const edgeCache = typeof caches !== 'undefined' ? caches.default : null;
  const cacheReq = new Request(`https://api.tools3000.org/__internal/release-cache/${owner}/${repo}`);
  if (edgeCache) {
    const hit = await edgeCache.match(cacheReq);
    if (hit) {
      return await hit.text();
    }
  }

  // 2. D1 持久缓存（跨边缘节点共享，防冷启反复打 GitHub）
  let d1Row = null;
  if (env.STATS_DB) {
    try {
      d1Row = await env.STATS_DB
        .prepare('SELECT payload, etag, updated_at FROM release_cache WHERE cache_key = ?1')
        .bind(RELEASE_CACHE_KEY)
        .first();
      if (d1Row && d1Row.payload && (nowSec - Number(d1Row.updated_at || 0)) < ttlSec) {
        if (edgeCache) {
          const ttlLeft = Math.max(30, ttlSec - (nowSec - Number(d1Row.updated_at || 0)));
          ctx.waitUntil(
            edgeCache.put(
              cacheReq,
              new Response(d1Row.payload, {
                headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': `public, max-age=${ttlLeft}` },
              })
            )
          );
        }
        return d1Row.payload;
      }
    } catch {
      // D1 暂不可用时继续尝试上游 GitHub
    }
  }

  // 3. 回源链路 A：GitHub Releases API（携带 If-None-Match 与可选 GITHUB_TOKEN）
  const headers = {
    'Accept': 'application/vnd.github+json',
    'X-GitHub-Api-Version': '2022-11-28',
    'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)',
  };
  if (d1Row?.etag) {
    headers['If-None-Match'] = d1Row.etag;
  }
  if (env.GITHUB_TOKEN) {
    headers['Authorization'] = `Bearer ${env.GITHUB_TOKEN}`;
  }

  const upstreamUrl = `https://api.github.com/repos/${owner}/${repo}/releases/latest`;
  let payloadText = null;
  let newEtag = d1Row?.etag || '';

  try {
    const resp = await fetch(upstreamUrl, { headers });
    if (resp.status === 304 && d1Row?.payload) {
      payloadText = d1Row.payload;
    } else if (resp.status === 200) {
      const rawJson = await resp.json();
      const sanitized = sanitizeReleasePayload(rawJson, owner, repo);
      if (sanitized) {
        sanitized.cached_at = new Date().toISOString();
        payloadText = JSON.stringify(sanitized);
        newEtag = resp.headers.get('etag') || '';
      }
    }
  } catch {
    // 忽略异常，自动进入零限流回源链路 B/C
  }

  // 4. 回源链路 B（永久免 API 限流）：GitHub /releases/latest 302 Location + SHA256SUMS.txt 静态资产清单
  if (!payloadText) {
    try {
      const webResp = await fetch(`https://github.com/${owner}/${repo}/releases/latest`, {
        redirect: 'manual',
        headers: { 'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)' },
      });
      const loc = webResp.headers.get('location') || '';
      const resolvedTag = parseTagFromReleaseRedirect(loc);
      if (resolvedTag) {
        let sumsText = '';
        try {
          const sumsResp = await fetch(
            `https://github.com/${owner}/${repo}/releases/download/${resolvedTag}/SHA256SUMS.txt`,
            { headers: { 'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)' } }
          );
          if (sumsResp.status === 200) {
            sumsText = await sumsResp.text();
          }
        } catch {
          // 即使校验文件暂不可达，仍由标准文件名保底
        }
        const built = buildReleasePayloadFromChecksums(resolvedTag, sumsText, owner, repo);
        if (built) {
          built.cached_at = new Date().toISOString();
          payloadText = JSON.stringify(built);
          newEtag = '';
        }
      }
    } catch {
      // 继续尝试链路 C
    }
  }

  // 5. 回源链路 C（永久免 API 限流）：raw.githubusercontent.com Scoop 清单兜底
  if (!payloadText) {
    try {
      const scoopResp = await fetch(
        `https://raw.githubusercontent.com/${owner}/${repo}/main/bucket/tools3000.json`,
        { headers: { 'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)' } }
      );
      if (scoopResp.status === 200) {
        const manifest = await scoopResp.json();
        const ver = typeof manifest?.version === 'string' ? manifest.version.trim() : '';
        const built = buildReleasePayloadFromChecksums(ver, '', owner, repo);
        if (built) {
          built.cached_at = new Date().toISOString();
          payloadText = JSON.stringify(built);
          newEtag = '';
        }
      }
    } catch {
      // 最后交由 D1 陈旧缓存兜底
    }
  }

  if (!payloadText && d1Row?.payload) {
    return d1Row.payload;
  }
  if (!payloadText) {
    return null;
  }

  if (env.STATS_DB) {
    ctx.waitUntil(
      env.STATS_DB
        .prepare(
          'INSERT INTO release_cache (cache_key, payload, etag, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(cache_key) DO UPDATE SET payload = excluded.payload, etag = excluded.etag, updated_at = excluded.updated_at'
        )
        .bind(RELEASE_CACHE_KEY, payloadText, newEtag, nowSec)
        .run()
        .catch(() => undefined)
    );
  }
  if (edgeCache) {
    ctx.waitUntil(
      edgeCache.put(
        cacheReq,
        new Response(payloadText, {
          headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': `public, max-age=${ttlSec}` },
        })
      )
    );
  }
  return payloadText;
}

function isAuthorizedStatsRequest(request, url, env) {
  const expected = env.STATS_TOKEN || '';
  if (!expected) return { ok: false, status: 503, message: 'STATS_TOKEN secret not configured' };

  const authHeader = request.headers.get('authorization') || '';
  const bearer = authHeader.startsWith('Bearer ') ? authHeader.slice(7).trim() : '';
  const queryToken = url.searchParams.get('token') || '';
  const provided = bearer || queryToken;
  if (!timingSafeEqualStr(provided, expected)) {
    return { ok: false, status: 401, message: 'Unauthorized' };
  }
  return { ok: true, status: 200, message: '' };
}

function jsonResponse(obj, status = 200, extraHeaders = {}) {
  return new Response(typeof obj === 'string' ? obj : JSON.stringify(obj), {
    status,
    headers: {
      'content-type': 'application/json; charset=utf-8',
      'cache-control': 'no-store',
      'x-tools3000-zero-pii': 'true',
      ...extraHeaders,
    },
  });
}

export default {
  async fetch(request, env, ctx) {
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return jsonResponse({ error: 'Method Not Allowed' }, 405);
    }

    const url = new URL(request.url);
    const pathname = url.pathname;

    if (pathname === '/' || pathname === '/v1/health') {
      return jsonResponse({
        ok: true,
        service: 'tools3000-api',
        homepage: 'https://tools3000.org',
        zero_pii: true,
      });
    }

    if (pathname === '/v1/latest') {
      const incrementKeys = extractStatIncrements(url.searchParams, new Date());
      if (incrementKeys.length > 0 && env.STATS_DB) {
        ctx.waitUntil(incrementCountersInD1(env.STATS_DB, incrementKeys).catch(() => undefined));
      }

      const payloadText = await fetchLatestReleaseWithCache(env, ctx);
      if (!payloadText) {
        return jsonResponse({ error: 'upstream_unavailable' }, 502);
      }
      return jsonResponse(payloadText, 200);
    }

    if (pathname === '/v1/stats' || pathname === '/stats') {
      const auth = isAuthorizedStatsRequest(request, url, env);
      if (!auth.ok) {
        return jsonResponse({ error: auth.message }, auth.status);
      }
      if (!env.STATS_DB) {
        return jsonResponse({ error: 'STATS_DB binding unavailable' }, 503);
      }
      const { results } = await env.STATS_DB
        .prepare('SELECT bucket_key, count FROM stat_counters')
        .all();
      const summary = aggregateStatsRows(results, new Date());
      if (pathname === '/v1/stats') {
        return jsonResponse(summary, 200);
      }
      return new Response(renderDashboardHtml(summary), {
        status: 200,
        headers: {
          'content-type': 'text/html; charset=utf-8',
          'cache-control': 'no-store',
          'x-robots-tag': 'noindex, nofollow',
        },
      });
    }

    return jsonResponse({ error: 'Not Found' }, 404);
  },
};
