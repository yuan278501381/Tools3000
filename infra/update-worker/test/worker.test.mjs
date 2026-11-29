import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import worker, {
  getUtcCalendarBuckets,
  extractStatIncrements,
  sanitizeReleasePayload,
  parseTagFromReleaseRedirect,
  buildReleasePayloadFromChecksums,
  timingSafeEqualStr,
  aggregateStatsRows,
  renderDashboardHtml,
} from '../src/index.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

test('ISO-8601 UTC calendar buckets compute day/week/month accurately across year boundary', () => {
  const b1 = getUtcCalendarBuckets(new Date('2026-11-29T02:30:00Z'));
  assert.deepEqual(b1, { day: '2026-11-29', week: '2026-W48', month: '2026-11' });

  // 2026-01-01 is Thursday -> 2026-W01
  const b2 = getUtcCalendarBuckets(new Date('2026-01-01T00:00:00Z'));
  assert.deepEqual(b2, { day: '2026-01-01', week: '2026-W01', month: '2026-01' });

  // 2027-01-01 is Friday -> belongs to 2026-W53
  const b3 = getUtcCalendarBuckets(new Date('2027-01-01T12:00:00Z'));
  assert.equal(b3.week, '2026-W53');
});

test('extractStatIncrements enforces strict whitelist and client-side d/w/m deduplication', () => {
  const now = new Date('2026-11-29T05:00:00Z');

  // 1. All flags zero -> no DB writes
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0'), now),
    []
  );

  // 2. Invalid/missing version -> rejected (anti-crawler noise)
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=bad&d=1&m=1'), now),
    []
  );

  // 3. Daily-only ping (same week & month) -> only DAU incremented
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0'), now),
    ['dau:2026-11-29']
  );

  // 4. First ping of month -> DAU + WAU + MAU + monthly dimension buckets (dirty enum values stripped)
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=v1.5.9&a=arm64&o=w11&l=zh-tw&p=winget&d=1&w=1&m=1'), now),
    [
      'dau:2026-11-29',
      'wau:2026-W48',
      'mau:2026-11',
      'ver:2026-11:1.5.9',
      'arch:2026-11:arm64',
      'os:2026-11:w11',
      'lang:2026-11:zh-tw',
      'pkg:2026-11:winget',
    ]
  );

  // 5. Unknown enum values are silently dropped while valid counters remain intact
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=mips&o=linux&l=klingon&p=pirate&d=0&w=0&m=1'), now),
    ['mau:2026-11', 'ver:2026-11:1.5.9']
  );
});

test('sanitizeReleasePayload strips untrusted URLs and path-traversal asset names', () => {
  const sanitized = sanitizeReleasePayload({
    tag_name: 'v1.5.9',
    name: 'Tools3000 v1.5.9',
    html_url: 'https://evil.example/fake',
    body: 'Release highlights',
    published_at: '2026-11-29T00:00:00Z',
    assets: [
      {
        name: 'Tools3000-v1.5.9-Setup.exe',
        size: 16800000,
        browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.5.9/Tools3000-v1.5.9-Setup.exe',
      },
      {
        name: '../evil.exe',
        size: 100,
        browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.5.9/evil.exe',
      },
      {
        name: 'spoof.exe',
        size: 100,
        browser_download_url: 'https://evil.example/spoof.exe',
      },
    ],
  });

  assert.equal(sanitized.tag_name, 'v1.5.9');
  assert.equal(sanitized.html_url, 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.9');
  assert.equal(sanitized.assets.length, 1);
  assert.equal(sanitized.assets[0].name, 'Tools3000-v1.5.9-Setup.exe');

  // 零限流 302 Location 与 SHA256SUMS.txt 构造回源测试
  assert.equal(
    parseTagFromReleaseRedirect('https://github.com/yuan278501381/Tools3000/releases/tag/v1.5.8'),
    'v1.5.8'
  );
  assert.equal(parseTagFromReleaseRedirect('https://evil.example/latest'), '');

  const sumsSample = [
    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Tools3000-v1.5.8-Setup.exe',
    'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *Tools3000-v1.5.8-win-x64-portable.zip',
  ].join('\n');
  const fromSums = buildReleasePayloadFromChecksums('v1.5.8', sumsSample);
  assert.equal(fromSums.tag_name, 'v1.5.8');
  assert.equal(fromSums.gateway, 'tools3000-api');
  assert.ok(fromSums.assets.some((a) => a.name === 'Tools3000-v1.5.8-Setup.exe'));
  assert.ok(fromSums.assets.some((a) => a.name === 'SHA256SUMS.txt'));
});

test('timingSafeEqualStr and stats dashboard rendering behave securely and without emojis', () => {
  assert.equal(timingSafeEqualStr('secret-123', 'secret-123'), true);
  assert.equal(timingSafeEqualStr('secret-123', 'secret-124'), false);
  assert.equal(timingSafeEqualStr('', ''), false);

  const now = new Date('2026-11-29T05:00:00Z');
  const stats = aggregateStatsRows([
    { bucket_key: 'dau:2026-11-29', count: 128 },
    { bucket_key: 'dau:2026-11-28', count: 112 },
    { bucket_key: 'wau:2026-W48', count: 420 },
    { bucket_key: 'mau:2026-11', count: 1050 },
    { bucket_key: 'ver:2026-11:1.5.9', count: 820 },
    { bucket_key: 'pkg:2026-11:winget', count: 310 },
    { bucket_key: 'lang:2026-11:zh', count: 700 },
    { bucket_key: 'os:2026-11:w11', count: 20 },
    { bucket_key: 'os:2026-11:w10', count: 7 },
    { bucket_key: 'arch:2026-11:x64', count: 27 },
  ], now);

  assert.equal(stats.summary.dauToday, 128);
  assert.equal(stats.summary.mauThisMonth, 1050);
  assert.equal(stats.breakdowns.version[0].label, '1.5.9');

  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('Tools3000 零隐私活跃看板'));
  assert.ok(html.includes('1050'));
  assert.ok(html.includes('winget'));
  // OS and CPU architecture groups must compute percentages independently
  assert.ok(html.includes('20 (74.1%)'));
  assert.ok(html.includes('7 (25.9%)'));
  assert.ok(html.includes('27 (100.0%)'));
  assert.equal(html.includes('37.0%'), false);
  assert.equal(html.includes('50.0%'), false);
  // Zero Unicode Emoji assertion
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('worker source statically guarantees zero IP or device-identifier access', () => {
  const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'index.js'), 'utf8');
  const forbidden = [
    /cf-connecting-ip/i,
    /x-forwarded-for/i,
    /x-real-ip/i,
    /request\.headers\.get\(\s*['"]user-agent['"]/i,
    /request\.headers\.get\(\s*['"]cookie['"]/i,
    /device[_-]?id/i,
    /machine[_-]?id/i,
  ];
  for (const rx of forbidden) {
    assert.equal(rx.test(src), false, `Forbidden privacy pattern matched: ${rx}`);
  }
});

test('worker endpoints enforce auth on /v1/stats and respond cleanly on /v1/health', async () => {
  const healthResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/health'),
    {},
    { waitUntil() {} }
  );
  assert.equal(healthResp.status, 200);
  const healthJson = await healthResp.json();
  assert.equal(healthJson.zero_pii, true);

  const unauthResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/stats?token=wrong'),
    { STATS_TOKEN: 'correct-token' },
    { waitUntil() {} }
  );
  assert.equal(unauthResp.status, 401);
});
