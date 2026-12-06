import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import worker, {
  ALLOWED_LANG,
  ALLOWED_OS_LANG,
  getUtcCalendarBuckets,
  extractStatMutations,
  extractStatIncrements,
  extractEnvIncrements,
  extractModIncrements,
  applyStatMutationsInD1,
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

  // 3. Daily-only ping (same week & month) -> DAU + daily active version incremented
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0'), now),
    ['dau:2026-11-29', 'ver_day:2026-11-29:1.5.9']
  );

  // 4. First ping of month -> DAU + daily ver + WAU + MAU + complete monthly dimension tuple
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=v1.5.9&a=arm64&o=w11&l=zh-tw&p=winget&d=1&w=1&m=1'), now),
    [
      'dau:2026-11-29',
      'ver_day:2026-11-29:1.5.9',
      'wau:2026-W48',
      'mau:2026-11',
      'ver:2026-11:1.5.9',
      'arch:2026-11:arm64',
      'os:2026-11:w11',
      'lang:2026-11:zh-tw',
      'pkg:2026-11:winget',
    ]
  );

  // 5. Partial or unknown enum tuples are rejected atomically to keep MAU/arch/os/lang/pkg denominators identical
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=mips&o=linux&l=klingon&p=pirate&d=0&w=0&m=1'), now),
    []
  );
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=x64&o=w11&p=setup&d=1&w=1&m=1'), now),
    []
  );
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.5.9&a=x64&o=w11&l=zh-cn&p=setup&d=1&w=1&m=1'), now),
    []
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

test('extractEnvIncrements strictly decomposes whitelisted env buckets and ignores cross-slot params', () => {
  const now = new Date('2026-12-01T08:00:00Z');

  // Empty, invalid, or partial crawler probes -> zero writes (preserves denominator integrity)
  assert.deepEqual(extractEnvIncrements(new URLSearchParams(''), now), []);
  assert.deepEqual(extractEnvIncrements(new URLSearchParams('s=ssd'), now), []);
  assert.deepEqual(extractEnvIncrements(new URLSearchParams('v=1.6.4&a=x64&s=nvme&ram=64gb'), now), []);

  // Valid full payload -> decomposed single-dimension buckets; cross-slot v/a/o/f silently dropped
  const keys = extractEnvIncrements(
    new URLSearchParams('s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1&v=1.6.4&a=x64&f=cap'),
    now
  );
  assert.deepEqual(keys, [
    'env_sample:2026-12',
    'disk:2026-12:mix',
    'mon:2026-12:2',
    'dpi:2026-12:125_150',
    'ram:2026-12:32',
    'theme:2026-12:dark',
    'adm:2026-12:1',
  ]);

  // Virtualized host where fixed disk media is undetectable (s omitted) still accepted cleanly
  const noDiskKeys = extractEnvIncrements(
    new URLSearchParams('m=1&dpi=100&ram=16&th=system&adm=0'),
    now
  );
  assert.deepEqual(noDiskKeys, [
    'env_sample:2026-12',
    'mon:2026-12:1',
    'dpi:2026-12:100',
    'ram:2026-12:16',
    'theme:2026-12:system',
    'adm:2026-12:0',
  ]);
});

test('extractModIncrements deduplicates valid module shortcodes, validates catalog rev and rejects partial probes', () => {
  const now = new Date('2026-12-01T08:00:00Z');

  // Empty, partial, bogus, or invalid catalog rev -> zero writes
  assert.deepEqual(extractModIncrements(new URLSearchParams(''), now), []);
  assert.deepEqual(extractModIncrements(new URLSearchParams('f=cap'), now), []);
  assert.deepEqual(extractModIncrements(new URLSearchParams('ocr=none&idx=off'), now), []);
  assert.deepEqual(extractModIncrements(new URLSearchParams('f=cap&ocr=none&idx=off&c=abc'), now), []);
  assert.deepEqual(extractModIncrements(new URLSearchParams('f=evil,unknown&ocr=cuda&idx=huge'), now), []);

  // Deduplicates repeated modules, drops unknown codes, records catalog rev c=1, ignores hardware/version keys
  const keys = extractModIncrements(
    new URLSearchParams('f=cap,sch,cap,wm,bogus,clp&ocr=winml_gpu&idx=500k_2m&c=1&s=ssd&v=1.6.4'),
    now
  );
  assert.deepEqual(keys, [
    'mod_sample:2026-12',
    'mod_cat:2026-12:1',
    'mod:2026-12:cap',
    'mod:2026-12:sch',
    'mod:2026-12:wm',
    'mod:2026-12:clp',
    'ocr:2026-12:winml_gpu',
    'idx:2026-12:500k_2m',
  ]);

  // All built-in modules disabled (empty f) with valid ocr/idx still counts as 1 steady-state sample
  const minimalKeys = extractModIncrements(new URLSearchParams('f=&ocr=none&idx=off'), now);
  assert.deepEqual(minimalKeys, [
    'mod_sample:2026-12',
    'mod_cat:2026-12:1',
    'ocr:2026-12:none',
    'idx:2026-12:off',
  ]);

  // Implausible major SemVer in /v1/latest is rejected
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=99.1.0&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1'), now),
    []
  );

  // Forward-compatible Windows major families (e.g. w12, w13) are accepted while invalid OS strings reject the whole tuple
  const futureOsKeys = extractStatIncrements(
    new URLSearchParams('v=1.6.4&a=arm64&o=w12&l=en&p=setup&d=0&w=0&m=1'),
    now
  );
  assert.ok(futureOsKeys.includes('os:2026-12:w12'));
  const badOsKeys = extractStatIncrements(
    new URLSearchParams('v=1.6.4&a=x64&o=linux&l=en&p=setup&d=0&w=0&m=1'),
    now
  );
  assert.deepEqual(badOsKeys, []);
});

test('aggregateStatsRows exposes daily active versions and previousBuckets alongside monthly breakdowns', () => {
  const now = new Date('2026-12-02T11:30:00Z');
  const stats = aggregateStatsRows([
    { bucket_key: 'dau:2026-12-02', count: 100 },
    { bucket_key: 'dau:2026-12-01', count: 95 },
    { bucket_key: 'ver_day:2026-12-02:1.6.8', count: 62 },
    { bucket_key: 'ver_day:2026-12-02:1.6.3', count: 38 },
    { bucket_key: 'ver_day:2026-12-01:1.6.3', count: 95 },
    { bucket_key: 'mau:2026-12', count: 150 },
    { bucket_key: 'ver:2026-12:1.6.3', count: 120 },
    { bucket_key: 'ver:2026-12:1.6.8', count: 30 },
  ], now);

  assert.deepEqual(stats.previousBuckets, {
    day: '2026-12-01',
    week: '2026-W48',
    month: '2026-11',
  });
  assert.deepEqual(stats.breakdowns.versionToday, [
    { label: '1.6.8', count: 62 },
    { label: '1.6.3', count: 38 },
  ]);
  assert.deepEqual(stats.breakdowns.versionYesterday, [
    { label: '1.6.3', count: 95 },
  ]);

  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('今日活跃版本 (DAU 口径 · 2026-12-02)'));
  assert.ok(html.includes('62 (62.0%)'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('dashboard computes module adoption rate against mod_sample denominator and stays emoji-free', () => {
  const now = new Date('2026-12-01T10:00:00Z');
  const stats = aggregateStatsRows([
    { bucket_key: 'env_sample:2026-12', count: 200 },
    { bucket_key: 'disk:2026-12:ssd', count: 140 },
    { bucket_key: 'disk:2026-12:mix', count: 50 },
    { bucket_key: 'disk:2026-12:hdd', count: 10 },
    { bucket_key: 'mon:2026-12:2', count: 120 },
    { bucket_key: 'dpi:2026-12:125_150', count: 110 },
    { bucket_key: 'ram:2026-12:32', count: 95 },
    { bucket_key: 'theme:2026-12:dark', count: 130 },
    { bucket_key: 'adm:2026-12:1', count: 160 },
    { bucket_key: 'mod_sample:2026-12', count: 100 },
    { bucket_key: 'mod:2026-12:cap', count: 80 },
    { bucket_key: 'mod:2026-12:sch', count: 50 },
    { bucket_key: 'ocr:2026-12:winml_gpu', count: 60 },
    { bucket_key: 'idx:2026-12:500k_2m', count: 45 },
  ], now);

  assert.equal(stats.insights.envSamplesThisMonth, 200);
  assert.equal(stats.insights.modSamplesThisMonth, 100);
  assert.equal(stats.insights.disk[0].label, 'ssd');
  assert.equal(stats.insights.modules[0].label, 'cap');

  const html = renderDashboardHtml(stats);
  // Adoption rate must use modSamplesThisMonth (100) as denominator: 80/100=80.0%, 50/100=50.0%
  assert.ok(html.includes('80/100 (80.0%)'));
  assert.ok(html.includes('50/100 (50.0%)'));
  // Must NOT use sum of module counts (130) which would distort 80/130=61.5%
  assert.equal(html.includes('61.5%'), false);
  // Disk share: 140/200=70.0%, 50/200=25.0%, 10/200=5.0%
  assert.ok(html.includes('140 (70.0%)'));
  assert.ok(html.includes('50 (25.0%)'));
  assert.ok(html.includes('10 (5.0%)'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('/v1/env and /v1/mod endpoints batch-write decoupled buckets to D1 and return zero-pii responses', async () => {
  const recordedKeys = [];
  const mockDb = {
    prepare() {
      return {
        bind(key) {
          return key;
        },
      };
    },
    async batch(keys) {
      recordedKeys.push(...keys);
    },
  };
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };

  const envResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/env?s=ssd&m=2&dpi=100&ram=16&th=system&adm=1'),
    { STATS_DB: mockDb },
    ctx
  );
  assert.equal(envResp.status, 200);
  assert.equal(envResp.headers.get('x-tools3000-zero-pii'), 'true');
  assert.match(envResp.headers.get('x-tools3000-utc-buckets') || '', /^\d{4}-\d{2}-\d{2},\d{4}-W\d{2},\d{4}-\d{2}$/);
  const envJson = await envResp.json();
  assert.equal(envJson.ok, true);
  assert.equal(envJson.slot, 'env');
  assert.equal(envJson.zero_pii, true);
  assert.match(envJson.utc_month, /^\d{4}-\d{2}$/);

  const modResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/mod?f=cap,sch,wm&ocr=winml_cpu&idx=lt500k&c=1'),
    { STATS_DB: mockDb },
    ctx
  );
  assert.equal(modResp.status, 200);
  assert.equal(modResp.headers.get('x-tools3000-zero-pii'), 'true');
  assert.match(modResp.headers.get('x-tools3000-utc-buckets') || '', /^\d{4}-\d{2}-\d{2},\d{4}-W\d{2},\d{4}-\d{2}$/);
  const modJson = await modResp.json();
  assert.equal(modJson.ok, true);
  assert.equal(modJson.slot, 'mod');
  assert.equal(modJson.zero_pii, true);
  assert.match(modJson.utc_month, /^\d{4}-\d{2}$/);

  await Promise.all(pending);
  assert.ok(recordedKeys.some((k) => k.startsWith('env_sample:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':ssd')));
  assert.ok(recordedKeys.some((k) => k.startsWith('mod_sample:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':wm')));
});

test('/v1/public-stats serves CORS-enabled zero-PII aggregate JSON without token', async () => {
  const mockDb = {
    prepare() {
      return {
        async all() {
          return {
            results: [
              { bucket_key: 'env_sample:2026-12', count: 40 },
              { bucket_key: 'disk:2026-12:ssd', count: 30 },
              { bucket_key: 'disk:2026-12:mix', count: 10 },
              { bucket_key: 'mod_sample:2026-12', count: 25 },
              { bucket_key: 'mod:2026-12:cap', count: 20 },
            ],
          };
        },
      };
    },
  };

  const resp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/public-stats'),
    { STATS_DB: mockDb },
    { waitUntil() {} }
  );
  assert.equal(resp.status, 200);
  assert.equal(resp.headers.get('access-control-allow-origin'), '*');
  assert.equal(resp.headers.get('x-tools3000-zero-pii'), 'true');
  assert.ok((resp.headers.get('cache-control') || '').includes('max-age=300'));
  const data = await resp.json();
  assert.equal(data.public, true);
  assert.equal(data.zeroPiiGuaranteed, true);
  assert.equal(typeof data.summary.mauThisMonth, 'number');
  assert.equal(typeof data.insights.envSamplesThisMonth, 'number');
});

test('WindowKit 8 submodules (catalogRev=2) use isolated c>=2 denominator with zero cross-version dilution', () => {
  const now = new Date('2026-12-03T08:00:00Z');
  const keys = extractModIncrements(
    new URLSearchParams('f=wm,wm_sz,wm_ws,wm_qs,wm_top,wm_op,wm_drag,wm_fb,wm_mm,wm_fake&ocr=none&idx=off&c=2'),
    now
  );
  assert.deepEqual(keys, [
    'mod_sample:2026-12',
    'mod_cat:2026-12:2',
    'mod:2026-12:wm',
    'mod:2026-12:wm_sz',
    'mod:2026-12:wm_ws',
    'mod:2026-12:wm_qs',
    'mod:2026-12:wm_top',
    'mod:2026-12:wm_op',
    'mod:2026-12:wm_drag',
    'mod:2026-12:wm_fb',
    'mod:2026-12:wm_mm',
    'ocr:2026-12:none',
    'idx:2026-12:off',
  ]);

  // 80 legacy c=1 installs + 20 new c=2 installs:
  // core modules (since=1) use denominator 100, while wm_* submodules (since=2) MUST use denominator 20 (zero dilution)
  const stats = aggregateStatsRows([
    { bucket_key: 'mod_sample:2026-12', count: 100 },
    { bucket_key: 'mod_cat:2026-12:1', count: 80 },
    { bucket_key: 'mod_cat:2026-12:2', count: 20 },
    { bucket_key: 'mod:2026-12:cap', count: 90 },
    { bucket_key: 'mod:2026-12:wm', count: 30 },
    { bucket_key: 'mod:2026-12:wm_sz', count: 10 },
    { bucket_key: 'mod:2026-12:wm_qs', count: 5 },
  ], now);

  const capEntry = stats.insights.modules.find((m) => m.label === 'cap');
  const szEntry = stats.insights.modules.find((m) => m.label === 'wm_sz');
  const qsEntry = stats.insights.modules.find((m) => m.label === 'wm_qs');
  assert.equal(capEntry.eligibleSamples, 100);
  assert.equal(szEntry.eligibleSamples, 20);
  assert.equal(szEntry.parent, 'wm');
  assert.equal(qsEntry.eligibleSamples, 20);
  assert.equal(stats.moduleMeta.wm_ws.parent, 'wm');
  assert.equal(stats.moduleMeta.wm_ws.eligibleSamples, 20);

  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('窗口管理套件细分子模块'));
  assert.ok(html.includes('10/20 (50.0%)'));
  assert.ok(html.includes('5/20 (25.0%)'));
  assert.ok(html.includes('0/20 (0.0%)'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('Slot 1 同日升级无状态净迁移 (vu=1 + 可选 pv) 与 D1 饱和递减原子性', async () => {
  const now = new Date('2026-12-03T12:00:00Z');

  // 1. vu=1 无 pv：仅增 ver_day，绝不增 dau/wau/mau，decrements 为空
  const noPrev = extractStatMutations(
    new URLSearchParams('v=1.6.14&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'),
    now
  );
  assert.deepEqual(noPrev, {
    increments: ['ver_day:2026-12-03:1.6.14'],
    decrements: [],
  });
  // extractStatIncrements 保持向后兼容
  assert.deepEqual(
    extractStatIncrements(new URLSearchParams('v=1.6.14&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'), now),
    ['ver_day:2026-12-03:1.6.14']
  );

  // 2. vu=1 且携带合法 pv：原子递增新版本 ver_day 并递减旧版本 ver_day
  const withPrev = extractStatMutations(
    new URLSearchParams('v=v1.6.14&pv=v1.6.12&a=x64&o=w11&l=en&p=winget&d=0&w=0&m=0&vu=1'),
    now
  );
  assert.deepEqual(withPrev, {
    increments: ['ver_day:2026-12-03:1.6.14'],
    decrements: ['ver_day:2026-12-03:1.6.12'],
  });

  // 3. 当 d/w/m 任一为 1 时，即使附带 vu=1&pv=...，仍按原有口径处理且 decrements 恒为空
  const normalDaily = extractStatMutations(
    new URLSearchParams('v=1.6.14&pv=1.6.12&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0&vu=1'),
    now
  );
  assert.deepEqual(normalDaily, {
    increments: ['dau:2026-12-03', 'ver_day:2026-12-03:1.6.14'],
    decrements: [],
  });

  // 4. pv === v、非法 pv、超范围主版本 pv 或残缺白名单元组一律整包拒绝
  assert.deepEqual(
    extractStatMutations(new URLSearchParams('v=1.6.14&pv=1.6.14&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'), now),
    { increments: [], decrements: [] }
  );
  assert.deepEqual(
    extractStatMutations(new URLSearchParams('v=1.6.14&pv=invalid&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'), now),
    { increments: [], decrements: [] }
  );
  assert.deepEqual(
    extractStatMutations(new URLSearchParams('v=1.6.14&pv=99.0.0&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'), now),
    { increments: [], decrements: [] }
  );
  assert.deepEqual(
    extractStatMutations(new URLSearchParams('v=1.6.14&pv=1.6.12&a=x64&o=w11&p=setup&d=0&w=0&m=0&vu=1'), now),
    { increments: [], decrements: [] }
  );

  // 5. 模拟真实 D1 stat_counters 表：验证 dau 不变、旧版 ver_day 减 1 且下限 0、新版 ver_day 加 1，且无任何迁移对键
  const table = new Map();
  const mockD1 = {
    prepare(sql) {
      return {
        bind(key) {
          return { sql, key };
        },
      };
    },
    async batch(stmts) {
      for (const { sql, key } of stmts) {
        if (sql.includes('INSERT INTO stat_counters')) {
          table.set(key, (table.get(key) || 0) + 1);
        } else if (sql.includes('CASE WHEN count > 0 THEN count - 1 ELSE 0 END')) {
          if (table.has(key)) {
            const cur = table.get(key);
            table.set(key, cur > 0 ? cur - 1 : 0);
          }
        } else {
          throw new Error(`Unexpected SQL: ${sql}`);
        }
      }
    },
  };

  // 先模拟同日首次上报 v1.6.12 (d=1)
  await applyStatMutationsInD1(
    mockD1,
    extractStatMutations(new URLSearchParams('v=1.6.12&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0'), now)
  );
  assert.equal(table.get('dau:2026-12-03'), 1);
  assert.equal(table.get('ver_day:2026-12-03:1.6.12'), 1);

  // 同日升级至 v1.6.14 (vu=1&pv=1.6.12)
  await applyStatMutationsInD1(
    mockD1,
    extractStatMutations(new URLSearchParams('v=1.6.14&pv=1.6.12&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'), now)
  );
  assert.equal(table.get('dau:2026-12-03'), 1);
  assert.equal(table.get('ver_day:2026-12-03:1.6.12'), 0);
  assert.equal(table.get('ver_day:2026-12-03:1.6.14'), 1);

  // 再次对已归零的 1.6.12 与不存在的 1.6.10 递减：必须饱和钳制在 0，绝不出现负数
  await applyStatMutationsInD1(
    mockD1,
    { increments: [], decrements: ['ver_day:2026-12-03:1.6.12', 'ver_day:2026-12-03:1.6.10'] }
  );
  assert.equal(table.get('ver_day:2026-12-03:1.6.12'), 0);
  assert.equal(table.has('ver_day:2026-12-03:1.6.10'), false);
  // 确认没有任何包含迁移对(->)的组合键
  for (const key of table.keys()) {
    assert.equal(key.includes('->'), false);
  }

  // 6. 端到端 /v1/latest?vu=1&pv=1.6.12 路由验证（命中 D1 release_cache 缓存，零外网依赖）
  const todayStr = getUtcCalendarBuckets(new Date()).day;
  const routeTable = new Map([
    [`dau:${todayStr}`, 5],
    [`ver_day:${todayStr}:1.6.12`, 3],
    [`ver_day:${todayStr}:1.6.14`, 2],
  ]);
  const cachedPayload = JSON.stringify({
    tag_name: 'v1.6.14',
    name: 'Tools3000 v1.6.14',
    html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.6.14',
    body: '',
    published_at: '',
    assets: [],
    gateway: 'tools3000-api',
  });
  const routeDb = {
    prepare(sql) {
      return {
        bind(key) {
          return {
            sql,
            key,
            async first() {
              if (sql.includes('FROM release_cache')) {
                return { payload: cachedPayload, etag: '', updated_at: Math.floor(Date.now() / 1000) };
              }
              return null;
            },
          };
        },
      };
    },
    async batch(stmts) {
      for (const { sql, key } of stmts) {
        if (sql.includes('INSERT INTO stat_counters')) {
          routeTable.set(key, (routeTable.get(key) || 0) + 1);
        } else if (sql.includes('CASE WHEN count > 0 THEN count - 1 ELSE 0 END')) {
          if (routeTable.has(key)) {
            const cur = routeTable.get(key);
            routeTable.set(key, cur > 0 ? cur - 1 : 0);
          }
        }
      }
    },
  };
  const pendingLatest = [];
  const latestResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/latest?v=1.6.14&pv=1.6.12&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1'),
    { STATS_DB: routeDb },
    { waitUntil(p) { pendingLatest.push(p); } }
  );
  assert.equal(latestResp.status, 200);
  await Promise.all(pendingLatest);
  assert.equal(routeTable.get(`dau:${todayStr}`), 5);
  assert.equal(routeTable.get(`ver_day:${todayStr}:1.6.12`), 2);
  assert.equal(routeTable.get(`ver_day:${todayStr}:1.6.14`), 3);
});

test('Slot 3 目录修订升级当月增量补报 (cu=1) 仅增新目录分母与新增子模块，零主样本污染', async () => {
  const now = new Date('2026-12-03T12:00:00Z');

  // 1. cu=1&c=2：即使 f 中携带旧版模块 (cap/sch/wm) 也绝不重计，且绝不重复加 mod_sample/ocr/idx
  const deltaKeys = extractModIncrements(
    new URLSearchParams('f=cap,sch,wm,wm_sz,wm_qs,wm_top,wm_sz,unknown&ocr=winml_gpu&idx=500k_2m&c=2&cu=1'),
    now
  );
  assert.deepEqual(deltaKeys, [
    'mod_cat:2026-12:2',
    'mod:2026-12:wm_sz',
    'mod:2026-12:wm_qs',
    'mod:2026-12:wm_top',
  ]);

  // 2. cu=1&c=2 且用户未开启任何 wm_* 子模块 (f=)：仍计入 mod_cat:2026-12:2 分母，防幸存者偏差
  const emptyDeltaKeys = extractModIncrements(
    new URLSearchParams('f=&ocr=none&idx=off&c=2&cu=1'),
    now
  );
  assert.deepEqual(emptyDeltaKeys, ['mod_cat:2026-12:2']);

  // 3. cu=1&c=1 或省略 c (默认 c=1) 一律拒绝
  assert.deepEqual(
    extractModIncrements(new URLSearchParams('f=cap,wm_sz&ocr=none&idx=off&c=1&cu=1'), now),
    []
  );
  assert.deepEqual(
    extractModIncrements(new URLSearchParams('f=cap&ocr=none&idx=off&cu=1'), now),
    []
  );

  // 4. cu=1 缺失 f、非法 ocr/idx 或非法 cu 值一律拒绝
  assert.deepEqual(
    extractModIncrements(new URLSearchParams('ocr=none&idx=off&c=2&cu=1'), now),
    []
  );
  assert.deepEqual(
    extractModIncrements(new URLSearchParams('f=wm_sz&ocr=bad&idx=off&c=2&cu=1'), now),
    []
  );
  assert.deepEqual(
    extractModIncrements(new URLSearchParams('f=wm_sz&ocr=none&idx=off&c=2&cu=2'), now),
    []
  );

  // 5. 聚合分母一致性校验：80 台 c=1 + 20 台 c=2 常规上报，其中 10 台 c=1 当月升级发 cu=1&c=2 补报
  // 核心模块 (since=1) 分母必须保持 100（绝不被 80+30=110 稀释），wm_* (since=2) 分母精准为 30
  const stats = aggregateStatsRows([
    { bucket_key: 'mod_sample:2026-12', count: 100 },
    { bucket_key: 'mod_cat:2026-12:1', count: 80 },
    { bucket_key: 'mod_cat:2026-12:2', count: 30 },
    { bucket_key: 'mod:2026-12:cap', count: 90 },
    { bucket_key: 'mod:2026-12:wm_sz', count: 15 },
  ], now);
  const capEntry = stats.insights.modules.find((m) => m.label === 'cap');
  const szEntry = stats.insights.modules.find((m) => m.label === 'wm_sz');
  assert.equal(capEntry.eligibleSamples, 100);
  assert.equal(szEntry.eligibleSamples, 30);
  assert.equal(stats.moduleMeta.cap.eligibleSamples, 100);
  assert.equal(stats.moduleMeta.wm_sz.eligibleSamples, 30);

  // 6. 端到端 /v1/mod?cu=1&c=2 路由验证 D1 仅写入 mod_cat 与 wm_*
  const recorded = [];
  const mockDb = {
    prepare() {
      return { bind(key) { return key; } };
    },
    async batch(keys) {
      recorded.push(...keys);
    },
  };
  const pending = [];
  const resp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/mod?f=cap,wm_sz,wm_ws&ocr=winml_gpu&idx=lt500k&c=2&cu=1'),
    { STATS_DB: mockDb },
    { waitUntil(p) { pending.push(p); } }
  );
  assert.equal(resp.status, 200);
  await Promise.all(pending);
  assert.equal(recorded.some((k) => k.startsWith('mod_sample:')), false);
  assert.equal(recorded.some((k) => k.endsWith(':cap')), false);
  assert.equal(recorded.some((k) => k.startsWith('ocr:')), false);
  assert.equal(recorded.some((k) => k.startsWith('idx:')), false);
  assert.ok(recorded.some((k) => k.endsWith(':2') && k.startsWith('mod_cat:')));
  assert.ok(recorded.some((k) => k.endsWith(':wm_sz')));
  assert.ok(recorded.some((k) => k.endsWith(':wm_ws')));
});

test('16-language ALLOWED_LANG and 26-bucket optional ALLOWED_OS_LANG (ol) stay aligned, backward-compatible, and zero-PII', () => {
  const now = new Date('2026-12-06T08:00:00Z');

  // 1. Single Source of Truth alignment with i18n/languages.manifest.json
  const manifestPath = path.resolve(__dirname, '..', '..', '..', 'i18n', 'languages.manifest.json');
  const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  const expectedLangs = manifest.languages.map((item) => item.telemetry);
  const expectedOsLangs = manifest.telemetryOsPrimaryBuckets;
  assert.equal(expectedLangs.length, 16);
  assert.deepEqual([...ALLOWED_LANG], expectedLangs);
  assert.deepEqual([...ALLOWED_OS_LANG], expectedOsLangs);

  // 2. Every single one of the 16 UI languages is accepted cleanly
  for (const lang of expectedLangs) {
    const mut = extractStatMutations(
      new URLSearchParams(`v=1.6.28&a=x64&o=w11&l=${lang}&p=setup&d=0&w=0&m=1`),
      now
    );
    assert.ok(mut.increments.includes(`lang:2026-12:${lang}`), `Expected lang bucket for ${lang}`);
    assert.equal(mut.increments.some((k) => k.startsWith('os_lang:')), false);
    assert.deepEqual(mut.decrements, []);
  }

  // 3. Every single one of the 26 OS primary language buckets (including 'other') writes an independent os_lang counter when m=1
  for (const osLang of expectedOsLangs) {
    const mut = extractStatMutations(
      new URLSearchParams(`v=1.6.28&a=arm64&o=w11&l=en&ol=${osLang}&p=winget&d=0&w=0&m=1`),
      now
    );
    assert.ok(mut.increments.includes('lang:2026-12:en'));
    assert.ok(mut.increments.includes(`os_lang:2026-12:${osLang}`), `Expected os_lang bucket for ${osLang}`);
    // Strictly single-dimension counters: zero cross-key correlation between l and ol
    for (const key of mut.increments) {
      assert.equal(key.split(':').length <= 3, true, `Unexpected multi-dimension bucket key: ${key}`);
      assert.equal(key.includes('en:'), false);
    }
  }

  // 4. Invalid/unknown ol values are silently ignored without breaking valid update check counters
  for (const badOl of ['klingon', 'pt-br', 'zh-cn', 'en-us', '123', '']) {
    const mut = extractStatMutations(
      new URLSearchParams(`v=1.6.28&a=x64&o=w11&l=de&ol=${encodeURIComponent(badOl)}&p=portable&d=1&w=1&m=1`),
      now
    );
    assert.ok(mut.increments.includes('mau:2026-12'));
    assert.ok(mut.increments.includes('lang:2026-12:de'));
    assert.equal(mut.increments.some((k) => k.startsWith('os_lang:')), false, `Invalid ol '${badOl}' must not be written`);
  }

  // 5. When m=0 (daily ping or same-day upgrade vu=1), ol MUST NOT be written
  const dailyWithOl = extractStatMutations(
    new URLSearchParams('v=1.6.28&a=x64&o=w11&l=fr&ol=fr&p=setup&d=1&w=0&m=0'),
    now
  );
  assert.deepEqual(dailyWithOl, {
    increments: ['dau:2026-12-06', 'ver_day:2026-12-06:1.6.28'],
    decrements: [],
  });
  const upgradeWithOl = extractStatMutations(
    new URLSearchParams('v=1.6.28&pv=1.6.27&a=x64&o=w11&l=ar&ol=ar&p=setup&d=0&w=0&m=0&vu=1'),
    now
  );
  assert.deepEqual(upgradeWithOl, {
    increments: ['ver_day:2026-12-06:1.6.28'],
    decrements: ['ver_day:2026-12-06:1.6.27'],
  });
});

test('aggregateStatsRows and renderDashboardHtml expose 16 UI languages, breakdowns.osLang, osLangSampleTotal, and zero emojis', () => {
  const now = new Date('2026-12-06T09:00:00Z');
  const rows = [
    { bucket_key: 'mau:2026-12', count: 500 },
    { bucket_key: 'lang:2026-12:zh', count: 120 },
    { bucket_key: 'lang:2026-12:en', count: 100 },
    { bucket_key: 'lang:2026-12:de', count: 45 },
    { bucket_key: 'lang:2026-12:fr', count: 35 },
    { bucket_key: 'lang:2026-12:pl', count: 25 },
    { bucket_key: 'lang:2026-12:tr', count: 20 },
    { bucket_key: 'lang:2026-12:vi', count: 18 },
    { bucket_key: 'lang:2026-12:it', count: 16 },
    { bucket_key: 'lang:2026-12:id', count: 14 },
    { bucket_key: 'lang:2026-12:ar', count: 12 },
    { bucket_key: 'os_lang:2026-12:en', count: 80 },
    { bucket_key: 'os_lang:2026-12:de', count: 40 },
    { bucket_key: 'os_lang:2026-12:uk', count: 25 },
    { bucket_key: 'os_lang:2026-12:other', count: 15 },
  ];

  const stats = aggregateStatsRows(rows, now);
  assert.deepEqual(stats.breakdowns.osLang, [
    { label: 'en', count: 80 },
    { label: 'de', count: 40 },
    { label: 'uk', count: 25 },
    { label: 'other', count: 15 },
  ]);
  assert.equal(stats.breakdowns.osLangSampleTotal, 160);

  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('德语 (de)'));
  assert.ok(html.includes('法语 (fr)'));
  assert.ok(html.includes('波兰语 (pl)'));
  assert.ok(html.includes('土耳其语 (tr)'));
  assert.ok(html.includes('越南语 (vi)'));
  assert.ok(html.includes('意大利语 (it)'));
  assert.ok(html.includes('印度尼西亚语 (id)'));
  assert.ok(html.includes('阿拉伯语 (ar)'));
  assert.ok(html.includes('乌克兰语 (uk)'));
  assert.ok(html.includes('其他系统语系 (other)'));
  assert.ok(html.includes('可选采样 160/500 台'));
  // Percentages for osLang computed independently against osLangSampleTotal=160: 80/160=50.0%, 40/160=25.0%
  assert.ok(html.includes('80 (50.0%)'));
  assert.ok(html.includes('40 (25.0%)'));
  // Zero Unicode Emoji assertion
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);

  // Empty osLang gracefully yields osLangSampleTotal=0 and renders empty state without NaN/errors
  const emptyStats = aggregateStatsRows([{ bucket_key: 'mau:2026-12', count: 10 }], now);
  assert.deepEqual(emptyStats.breakdowns.osLang, []);
  assert.equal(emptyStats.breakdowns.osLangSampleTotal, 0);
  const emptyHtml = renderDashboardHtml(emptyStats);
  assert.ok(emptyHtml.includes('可选采样 0/10 台'));
  assert.equal(emptyHtml.includes('NaN'), false);
  assert.equal(/\p{Extended_Pictographic}/u.test(emptyHtml), false);
});
