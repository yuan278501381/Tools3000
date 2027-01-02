import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import worker, {
  ALLOWED_LANG,
  ALLOWED_OS_LANG,
  ALLOWED_PREF_SEARCH_HOME,
  ALLOWED_PREF_CAPTURE_POST,
  ALLOWED_PREF_CAPTURE_GRAN,
  ALLOWED_PREF_WIN_S,
  ALLOWED_PREF_TRANSLATE_MODE,
  ALLOWED_PREF_SEARCH_MEM,
  ALLOWED_PREF_SURFACE_MATERIAL,
  ALLOWED_PREF_REGION,
  CURRENT_MODULE_CATALOG_REV,
  MAX_MODULES_PER_REQUEST,
  MODULE_CATALOG,
  FEEDBACK_ASSET_CHUNK_CHARS,
  FEEDBACK_MAX_ISSUE_BODY_CHARS,
  FEEDBACK_MAX_BODY_BYTES,
  FEEDBACK_MAX_SINGLE_IMAGE_BYTES,
  FEEDBACK_MAX_TOTAL_MEDIA_BYTES,
  FEEDBACK_MAX_CLIPS,
  isAnimatedWebpBytes,
  matchesMediaMagicBytes,
  parseSingleByteRange,
  renderFeedbackWatchHtml,
  buildFeedbackIssueMarkdown,
  getUtcCalendarBuckets,
  extractStatMutations,
  extractStatIncrements,
  extractEnvIncrements,
  extractModIncrements,
  extractPrefIncrements,
  applyStatMutationsInD1,
  resolveTrustedR2PublicOrigin,
  resolveCnbMirrorConfig,
  resolveEdgeRegionHint,
  shouldAttemptCnbRedirect,
  isTrustedCnbProbeLocation,
  parseDownloadMirrorRequest,
  handleReleaseAssetMirror,
  sanitizeReleasePayload,
  parseTagFromReleaseRedirect,
  buildReleasePayloadFromChecksums,
  timingSafeEqualStr,
  timingSafeEqualSha256,
  isStatsWriteEnabled,
  aggregateStatsRows,
  renderDashboardHtml,
  sha256HexUtf8,
  verifyFeedbackPow,
  matchesImageMagicBytes,
  redactFeedbackTextServerFallback,
  FEEDBACK_STATUS_MAX_IDS,
  FEEDBACK_STATUS_CACHE_TTL_SEC,
  FEEDBACK_STATUS_NEGATIVE_CACHE_TTL_SEC,
  FEEDBACK_STATUS_FRESH_CACHE_TTL_SEC,
  FEEDBACK_STATUS_FRESH_COOLDOWN_SEC,
  FEEDBACK_STATUS_MAX_FRESH_IDS,
  parseFeedbackStatusIds,
  summarizeFeedbackReplyBody,
  pickLatestHumanReply,
  handleFeedbackStatusGet,
  resolveLatestReleasePayload,
  handleAdminRefreshRelease,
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
  assert.ok(fromSums.assets.some((a) => a.name === 'SHA256SUMS.txt.sig'));
});

test('timingSafeEqualStr, timingSafeEqualSha256 and stats dashboard rendering behave securely and without emojis', async () => {
  assert.equal(timingSafeEqualStr('secret-123', 'secret-123'), true);
  assert.equal(timingSafeEqualStr('secret-123', 'secret-124'), false);
  assert.equal(timingSafeEqualStr('short', 'much-longer-secret'), false);
  assert.equal(timingSafeEqualStr('', ''), false);

  assert.equal(await timingSafeEqualSha256('secret-123', 'secret-123'), true);
  assert.equal(await timingSafeEqualSha256('secret-123', 'secret-124'), false);
  assert.equal(await timingSafeEqualSha256('short', 'much-longer-secret'), false);
  assert.equal(await timingSafeEqualSha256('much-longer-secret', 'short'), false);
  assert.equal(await timingSafeEqualSha256('', 'secret-123'), false);
  assert.equal(await timingSafeEqualSha256('', ''), false);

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
    dayBeforeYesterday: '2026-11-30',
    week: '2026-W48',
    twoWeeksAgoWeek: '2026-W47',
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

// ─────────────────────────────────────────────────────────────────────────────
// Zero-IP Feedback Relay (/v1/feedback & /v1/feedback/asset/:id) Tests
// ─────────────────────────────────────────────────────────────────────────────

function createFeedbackMockD1() {
  const nonces = new Map();       // nonce_hash -> expires_at
  const rateBuckets = new Map();  // bucket_key -> { count, updated_at }
  const assets = new Map();       // asset_id -> { asset_id, mime_type, byte_size, chunk_count, created_at, expires_at }
  const assetChunks = new Map();  // asset_id -> Map<seq, data_b64>
  const blockedHashes = new Map(); // sha256 -> { sha256, reason, created_at }
  const issueAssets = new Map();   // `${issue_number}:${asset_id}` -> { issue_number, asset_id, sha256, created_at }

  function execStmt(sql, params) {
    const normalized = sql.replace(/\s+/g, ' ').trim();

    if (normalized.startsWith('DELETE FROM feedback_pow_nonces WHERE expires_at <= ?1')) {
      const nowSec = Number(params[0]);
      let removed = 0;
      for (const [k, exp] of nonces.entries()) {
        if (exp <= nowSec) {
          nonces.delete(k);
          removed++;
        }
      }
      return { meta: { changes: removed } };
    }

    if (normalized.startsWith('SELECT nonce_hash FROM feedback_pow_nonces WHERE nonce_hash = ?1')) {
      const hash = String(params[0]);
      return nonces.has(hash) ? { nonce_hash: hash } : null;
    }

    if (normalized.startsWith('INSERT OR IGNORE INTO feedback_pow_nonces')) {
      const hash = String(params[0]);
      const exp = Number(params[1]);
      if (nonces.has(hash)) {
        return { meta: { changes: 0 } };
      }
      nonces.set(hash, exp);
      return { meta: { changes: 1 } };
    }

    if (normalized.startsWith('SELECT bucket_key, count FROM feedback_rate_buckets WHERE bucket_key IN (?1, ?2)')) {
      const keys = [String(params[0]), String(params[1])];
      const results = [];
      for (const k of keys) {
        if (rateBuckets.has(k)) {
          results.push({ bucket_key: k, count: rateBuckets.get(k).count });
        }
      }
      return { results };
    }

    if (normalized.startsWith('INSERT INTO feedback_rate_buckets')) {
      const key = String(params[0]);
      const updatedAt = Number(params[1]);
      const cur = rateBuckets.get(key)?.count || 0;
      rateBuckets.set(key, { count: cur + 1, updated_at: updatedAt });
      return { meta: { changes: 1 } };
    }

    if (normalized.startsWith('INSERT INTO feedback_assets ')) {
      const [asset_id, mime_type, byte_size, chunk_count, created_at, expires_at] = params;
      assets.set(String(asset_id), {
        asset_id: String(asset_id),
        mime_type: String(mime_type),
        byte_size: Number(byte_size),
        chunk_count: Number(chunk_count),
        created_at: Number(created_at),
        expires_at: Number(expires_at),
      });
      return { meta: { changes: 1 } };
    }

    if (normalized.startsWith('INSERT INTO feedback_asset_chunks ')) {
      const [asset_id, seq, data_b64] = params;
      const id = String(asset_id);
      if (!assetChunks.has(id)) assetChunks.set(id, new Map());
      assetChunks.get(id).set(Number(seq), String(data_b64));
      return { meta: { changes: 1 } };
    }

    if (normalized.startsWith('SELECT asset_id, mime_type, byte_size, chunk_count, expires_at FROM feedback_assets WHERE asset_id = ?1')) {
      return assets.get(String(params[0])) || null;
    }

    if (normalized.startsWith('SELECT seq, data_b64 FROM feedback_asset_chunks WHERE asset_id = ?1 ORDER BY seq ASC')) {
      const map = assetChunks.get(String(params[0]));
      if (!map) return { results: [] };
      const results = [...map.entries()]
        .sort((a, b) => a[0] - b[0])
        .map(([seq, data_b64]) => ({ seq, data_b64 }));
      return { results };
    }

    if (normalized.startsWith('DELETE FROM feedback_asset_chunks WHERE asset_id IN (SELECT asset_id FROM feedback_assets WHERE expires_at <= ?1)')) {
      const nowSec = Number(params[0]);
      let removed = 0;
      for (const [id, meta] of assets.entries()) {
        if (meta.expires_at <= nowSec) {
          if (assetChunks.delete(id)) removed++;
        }
      }
      return { meta: { changes: removed } };
    }

    if (normalized.startsWith('DELETE FROM feedback_assets WHERE expires_at <= ?1')) {
      const nowSec = Number(params[0]);
      let removed = 0;
      for (const [id, meta] of assets.entries()) {
        if (meta.expires_at <= nowSec) {
          assets.delete(id);
          removed++;
        }
      }
      return { meta: { changes: removed } };
    }

    if (normalized.startsWith('DELETE FROM feedback_asset_chunks WHERE asset_id = ?1')) {
      const existed = assetChunks.delete(String(params[0]));
      return { meta: { changes: existed ? 1 : 0 } };
    }

    if (normalized.startsWith('DELETE FROM feedback_assets WHERE asset_id = ?1')) {
      const existed = assets.delete(String(params[0]));
      return { meta: { changes: existed ? 1 : 0 } };
    }

    if (normalized.startsWith('SELECT sha256 FROM feedback_blocked_hashes WHERE sha256 = ?1')) {
      const row = blockedHashes.get(String(params[0]).toLowerCase());
      return row ? { sha256: row.sha256 } : null;
    }

    if (normalized.startsWith('INSERT OR REPLACE INTO feedback_blocked_hashes')) {
      const [sha256, reason, created_at] = params;
      const key = String(sha256).toLowerCase();
      blockedHashes.set(key, { sha256: key, reason: String(reason), created_at: Number(created_at) });
      return { meta: { changes: 1 } };
    }

    if (normalized.startsWith('INSERT OR IGNORE INTO feedback_issue_assets')) {
      const [issue_number, asset_id, sha256, created_at] = params;
      const key = `${Number(issue_number)}:${String(asset_id)}`;
      if (!issueAssets.has(key)) {
        issueAssets.set(key, {
          issue_number: Number(issue_number),
          asset_id: String(asset_id),
          sha256: String(sha256 || '').toLowerCase(),
          created_at: Number(created_at),
        });
        return { meta: { changes: 1 } };
      }
      return { meta: { changes: 0 } };
    }

    if (normalized.startsWith('SELECT asset_id, sha256 FROM feedback_issue_assets WHERE issue_number = ?1')) {
      const num = Number(params[0]);
      const results = [];
      for (const row of issueAssets.values()) {
        if (row.issue_number === num) {
          results.push({ asset_id: row.asset_id, sha256: row.sha256 });
        }
      }
      return { results };
    }

    if (normalized.startsWith('SELECT sha256 FROM feedback_issue_assets WHERE asset_id = ?1')) {
      const id = String(params[0]);
      for (const row of issueAssets.values()) {
        if (row.asset_id === id) {
          return { sha256: row.sha256 };
        }
      }
      return null;
    }

    if (normalized.startsWith('DELETE FROM feedback_issue_assets WHERE issue_number = ?1')) {
      const num = Number(params[0]);
      let removed = 0;
      for (const [k, row] of issueAssets.entries()) {
        if (row.issue_number === num) {
          issueAssets.delete(k);
          removed++;
        }
      }
      return { meta: { changes: removed } };
    }

    if (normalized.startsWith('DELETE FROM feedback_issue_assets WHERE asset_id = ?1')) {
      const id = String(params[0]);
      let removed = 0;
      for (const [k, row] of issueAssets.entries()) {
        if (row.asset_id === id) {
          issueAssets.delete(k);
          removed++;
        }
      }
      return { meta: { changes: removed } };
    }

    throw new Error(`Unhandled mock D1 SQL: ${normalized}`);
  }

  return {
    tables: { nonces, rateBuckets, assets, assetChunks, blockedHashes, issueAssets },
    prepare(sql) {
      return {
        bind(...params) {
          return {
            _sql: sql,
            _params: params,
            async run() {
              return execStmt(sql, params);
            },
            async first() {
              return execStmt(sql, params);
            },
            async all() {
              return execStmt(sql, params);
            },
          };
        },
      };
    },
    async batch(stmts) {
      const out = [];
      for (const s of stmts) {
        out.push(execStmt(s._sql, s._params));
      }
      return out;
    },
  };
}

async function solvePow(challenge, leadingZeros = 4) {
  const prefix = '0'.repeat(leadingZeros);
  for (let i = 0; i < 500000; i++) {
    const nonce = String(i);
    const hex = await sha256HexUtf8(`${challenge}:${nonce}`);
    if (hex.startsWith(prefix)) {
      return nonce;
    }
  }
  throw new Error('Failed to solve PoW in test');
}

const VALID_1X1_PNG_DATA_URI =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+8r8AAAAASUVORK5CYII=';
const VALID_1X1_JPG_DATA_URI =
  'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==';
const VALID_1X1_WEBP_DATA_URI =
  'data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=';

test('0002_feedback_relay.sql migration strictly forbids IP, device-id, and user-agent columns', () => {
  const sql = fs.readFileSync(
    path.join(__dirname, '..', 'migrations', '0002_feedback_relay.sql'),
    'utf8'
  );
  assert.ok(sql.includes('feedback_pow_nonces'));
  assert.ok(sql.includes('feedback_rate_buckets'));
  assert.ok(sql.includes('feedback_assets'));
  assert.ok(sql.includes('feedback_asset_chunks'));
  assert.equal(/\bip_addr|\bclient_ip\b|\bremote_ip\b|\bdevice_id\b|\buser_agent\b/i.test(sql), false);
});

test('POST /v1/feedback enforces token preflight, PoW difficulty/skew/replay, and global zero-IP rate limits', async () => {
  const db = createFeedbackMockD1();
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };

  // 1. Missing token -> 503 relay_not_configured
  const noTokenResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ type: 'bug', title: 'test' }),
    }),
    { STATS_DB: db },
    ctx
  );
  assert.equal(noTokenResp.status, 503);
  assert.deepEqual(await noTokenResp.json(), { ok: false, error: 'relay_not_configured' });

  // 2. Invalid PoW (wrong nonce / expired challenge beyond +-900s) -> 400 invalid_pow
  const nowSec = Math.floor(Date.now() / 1000);
  const badPowResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-tools3000-pow-challenge': `t3k-${nowSec}`,
        'x-tools3000-pow-nonce': 'badnonce',
      },
      body: JSON.stringify({ type: 'bug', title: 'test' }),
    }),
    { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_test_token_value' },
    ctx
  );
  assert.equal(badPowResp.status, 400);
  assert.deepEqual(await badPowResp.json(), { ok: false, error: 'invalid_pow' });

  const staleCheck = await verifyFeedbackPow(`t3k-${nowSec - 1200}`, '0', nowSec);
  assert.equal(staleCheck.ok, false);

  // 3. Replay guard & expired nonce cleanup
  db.tables.nonces.set('expired_dummy_hash', nowSec - 60);
  const challenge1 = `t3k-${nowSec}`;
  const nonce1 = await solvePow(challenge1, 4);

  const origFetch = globalThis.fetch;
  try {
    globalThis.fetch = async () => new Response(JSON.stringify({
      number: 101,
      html_url: 'https://github.com/yuan278501381/Tools3000/issues/101',
    }), { status: 201, headers: { 'content-type': 'application/json' } });

    const okResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': challenge1,
          'x-tools3000-pow-nonce': nonce1,
        },
        body: JSON.stringify({ type: 'feature', title: 'Add dark mode toggle', description: 'Please add it.' }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_test_token_value' },
      ctx
    );
    assert.equal(okResp.status, 201);
    assert.equal(db.tables.nonces.has('expired_dummy_hash'), false);

    // Replaying exact same challenge + nonce -> 400 pow_replayed
    const replayResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': challenge1,
          'x-tools3000-pow-nonce': nonce1,
        },
        body: JSON.stringify({ type: 'feature', title: 'Add dark mode toggle', description: 'Please add it.' }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_test_token_value' },
      ctx
    );
    assert.equal(replayResp.status, 400);
    assert.deepEqual(await replayResp.json(), { ok: false, error: 'pow_replayed' });

    // 4. Global hourly rate limit (30/hour) -> 429 rate_limited
    const nowUtc = new Date();
    const y = nowUtc.getUTCFullYear();
    const m = String(nowUtc.getUTCMonth() + 1).padStart(2, '0');
    const d = String(nowUtc.getUTCDate()).padStart(2, '0');
    const h = String(nowUtc.getUTCHours()).padStart(2, '0');
    db.tables.rateBuckets.set(`hour:${y}-${m}-${d}-${h}`, { count: 30, updated_at: nowSec });

    const challenge2 = `t3k-${nowSec + 1}`;
    const nonce2 = await solvePow(challenge2, 4);
    const limitedResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': challenge2,
          'x-tools3000-pow-nonce': nonce2,
        },
        body: JSON.stringify({ type: 'bug', title: 'Should be rate limited' }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_test_token_value' },
      ctx
    );
    assert.equal(limitedResp.status, 429);
    assert.deepEqual(await limitedResp.json(), { ok: false, error: 'rate_limited' });
  } finally {
    globalThis.fetch = origFetch;
  }
  await Promise.all(pending);
});

test('POST /v1/feedback validates image magic bytes, rejects forged payloads, and supports 512 KiB D1 chunked multi-screenshot asset round-trip to GitHub #265', async () => {
  // 1. Magic byte unit checks
  assert.equal(matchesImageMagicBytes('image/png', new Uint8Array([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])), true);
  assert.equal(matchesImageMagicBytes('image/jpeg', new Uint8Array([0xFF, 0xD8, 0xFF, 0xE0])), true);
  assert.equal(matchesImageMagicBytes('image/webp', new Uint8Array([0x52, 0x49, 0x46, 0x46, 0, 0, 0, 0, 0x57, 0x45, 0x42, 0x50])), true);
  assert.equal(matchesImageMagicBytes('image/png', new TextEncoder().encode('<script>alert(1)</script>')), false);
  assert.equal(matchesImageMagicBytes('image/png', new Uint8Array([0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0])), false);

  // 2. Server-side fallback redaction
  const fakeGhTok = ['ghp_', '1234567890abcdefghij123456'].join('');
  const redacted = redactFeedbackTextServerFallback(
    `dir=C:\\Users\\Alice\\Desktop tok=Bearer secretTok123 gh=${fakeGhTok} key=sk-abcdefghijklmnopqrstuvwxyz1234`
  );
  assert.equal(redacted.includes('Alice'), false);
  assert.equal(redacted.includes('secretTok123'), false);
  assert.equal(redacted.includes(fakeGhTok.slice(0, 14)), false);
  assert.equal(redacted.includes('sk-abcdefgh'), false);

  const db = createFeedbackMockD1();
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };
  const nowSec = Math.floor(Date.now() / 1000);

  // 3. Reject forged non-image disguised as data:image/png;base64,...
  const fakePngB64 = Buffer.from('<html>not a png</html>').toString('base64');
  const chBad = `t3k-${nowSec - 2}`;
  const ncBad = await solvePow(chBad, 4);
  const forgedResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-tools3000-pow-challenge': chBad,
        'x-tools3000-pow-nonce': ncBad,
      },
      body: JSON.stringify({
        type: 'bug',
        title: 'Forged screenshot test',
        screenshots: [{ name: 'evil.png', dataUri: `data:image/png;base64,${fakePngB64}` }],
      }),
    }),
    { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
    ctx
  );
  assert.equal(forgedResp.status, 400);
  assert.deepEqual(await forgedResp.json(), { ok: false, error: 'invalid_screenshot_magic' });

  // 4. Full multi-screenshot submission including a large (> 512 KiB base64) structurally valid PNG split across 2 D1 chunks + GitHub #265
  const baseValidPng = Buffer.from(VALID_1X1_PNG_DATA_URI.split(',')[1], 'base64');
  const idatPayloadLen = 450 * 1024;
  const bigPngBytes = new Uint8Array(33 + 12 + idatPayloadLen + 12);
  bigPngBytes.set(baseValidPng.subarray(0, 33), 0); // 8B PNG sig + 25B valid 1x1 IHDR
  // Valid IDAT chunk carrying 450 KiB payload so base64 exceeds 512 KiB chunk threshold
  const idatOff = 33;
  bigPngBytes[idatOff] = (idatPayloadLen >>> 24) & 0xFF;
  bigPngBytes[idatOff + 1] = (idatPayloadLen >>> 16) & 0xFF;
  bigPngBytes[idatOff + 2] = (idatPayloadLen >>> 8) & 0xFF;
  bigPngBytes[idatOff + 3] = idatPayloadLen & 0xFF;
  bigPngBytes.set([0x49, 0x44, 0x41, 0x54], idatOff + 4); // "IDAT"
  for (let i = 0; i < idatPayloadLen; i++) {
    bigPngBytes[idatOff + 8 + i] = (i * 31) & 0xFF;
  }
  bigPngBytes.set([0x00, 0x00, 0x00, 0x00], idatOff + 8 + idatPayloadLen); // CRC32 slot
  bigPngBytes.set(baseValidPng.subarray(baseValidPng.length - 12), idatOff + 12 + idatPayloadLen); // 12B IEND
  const bigPngB64 = Buffer.from(bigPngBytes).toString('base64');
  assert.ok(bigPngB64.length > FEEDBACK_ASSET_CHUNK_CHARS);

  // Oversized log to verify tail-preserving 62,000-char safe cap
  const fakeLongLogTok = ['ghp_', '1234567890123456789012345'].join('');
  const longLogLines = [];
  for (let i = 0; i < 1500; i++) {
    longLogLines.push(`[2026-12-16 12:00:00.${String(i % 1000).padStart(3, '0')}] [info] line_${i} path=C:\\Users\\Bob\\work token=${fakeLongLogTok}`);
  }
  longLogLines.push('[2026-12-16 12:01:00.000] [error] FINAL_HIGH_SIGNAL_TAIL_MARKER');

  let capturedGhUrl = '';
  let capturedGhHeaders = null;
  let capturedGhBody = null;
  const origFetch = globalThis.fetch;
  try {
    globalThis.fetch = async (url, init) => {
      capturedGhUrl = String(url);
      capturedGhHeaders = init?.headers || {};
      capturedGhBody = JSON.parse(String(init?.body || '{}'));
      return new Response(JSON.stringify({
        number: 265,
        html_url: 'https://github.com/yuan278501381/Tools3000/issues/265',
      }), { status: 201, headers: { 'content-type': 'application/json' } });
    };

    const chOk = `t3k-${nowSec}`;
    const ncOk = await solvePow(chOk, 4);
    const submitResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': chOk,
          'x-tools3000-pow-nonce': ncOk,
        },
        body: JSON.stringify({
          type: 'bug',
          title: 'Multi-monitor screenshot glitch',
          description: 'Occurs on 150% DPI with C:\\Users\\SecretUser\\demo.png and Bearer mySecretTok99',
          stepsToReproduce: '1. Press F1\n2. Drag across screens',
          contact: 'user-handle-optional',
          environment: { appVersion: '1.7.0', arch: 'x64' },
          redactedMainLog: longLogLines.join('\n'),
          screenshots: [
            { name: 'big_capture.png', dataUri: `data:image/png;base64,${bigPngB64}` },
            { name: 'small_webp.webp', dataUri: VALID_1X1_WEBP_DATA_URI },
          ],
        }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
      ctx
    );

    assert.equal(submitResp.status, 201);
    const submitJson = await submitResp.json();
    assert.deepEqual(submitJson, {
      ok: true,
      trackingId: '#265',
      issueNumber: 265,
      issueUrl: 'https://github.com/yuan278501381/Tools3000/issues/265',
      attachedScreenshots: 2,
    });
  } finally {
    globalThis.fetch = origFetch;
  }

  await Promise.all(pending);

  // Verify GitHub Issues API request
  assert.equal(capturedGhUrl, 'https://api.github.com/repos/yuan278501381/Tools3000/issues');
  assert.equal(capturedGhHeaders['User-Agent'], 'Tools3000-Feedback-Relay/1.0');
  assert.equal(capturedGhHeaders['Authorization'], 'Bearer ghp_real_test_token');
  assert.equal(capturedGhHeaders['Accept'], 'application/vnd.github+json');
  assert.deepEqual(capturedGhBody.labels, ['via-in-app', 'bug']);
  assert.equal(capturedGhBody.title, '[Bug Report] Multi-monitor screenshot glitch');
  assert.ok(capturedGhBody.body.length <= FEEDBACK_MAX_ISSUE_BODY_CHARS);
  assert.equal(capturedGhBody.body.includes('SecretUser'), false);
  assert.equal(capturedGhBody.body.includes('mySecretTok99'), false);
  assert.equal(capturedGhBody.body.includes('ghp_1234567890'), false);
  assert.ok(capturedGhBody.body.includes('FINAL_HIGH_SIGNAL_TAIL_MARKER'));
  assert.ok(capturedGhBody.body.includes('脱敏运行日志 · tools3000.log（自动裁剪高信噪比尾部）'));
  assert.ok(capturedGhBody.body.includes('完整脱敏日志附件'));
  assert.equal(/\p{Extended_Pictographic}/u.test(capturedGhBody.body), false);

  // Extract hosted asset URLs embedded in Issue body (2 screenshots + 1 full diagnostic log asset linked twice: view + download)
  const assetMatches = [...capturedGhBody.body.matchAll(/https:\/\/api\.tools3000\.org\/v1\/feedback\/asset\/([a-f0-9]{32})/g)];
  const uniqueAssetIds = [...new Set(assetMatches.map((m) => m[1]))];
  assert.equal(uniqueAssetIds.length, 3);

  const bigAssetId = uniqueAssetIds[0];
  const webpAssetId = uniqueAssetIds[1];
  const logAssetId = uniqueAssetIds[2];
  assert.equal(db.tables.assets.get(bigAssetId).chunk_count, 2);
  assert.equal(db.tables.assetChunks.get(bigAssetId).size, 2);

  // Verify full diagnostic log asset round-trip (inline view + ?download=1 attachment header + untruncated head & tail)
  const getLogResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/asset/${logAssetId}`),
    { STATS_DB: db },
    ctx
  );
  assert.equal(getLogResp.status, 200);
  assert.equal(getLogResp.headers.get('content-type'), 'text/plain; charset=utf-8');
  assert.equal(getLogResp.headers.get('content-disposition'), null);
  const fullLogBody = await getLogResp.text();
  assert.ok(fullLogBody.includes('=== tools3000.log ==='));
  assert.ok(fullLogBody.includes('line_0'));
  assert.ok(fullLogBody.includes('FINAL_HIGH_SIGNAL_TAIL_MARKER'));
  assert.equal(fullLogBody.includes('ghp_1234567890'), false);

  const getLogDlResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/asset/${logAssetId}?download=1`),
    { STATS_DB: db },
    ctx
  );
  assert.equal(getLogDlResp.status, 200);
  assert.equal(getLogDlResp.headers.get('content-disposition'), 'attachment; filename="tools3000_diagnostics.log"');

  const getBigResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/asset/${bigAssetId}`),
    { STATS_DB: db },
    ctx
  );
  assert.equal(getBigResp.status, 200);
  assert.equal(getBigResp.headers.get('content-type'), 'image/png');
  assert.equal(getBigResp.headers.get('cache-control'), 'public, max-age=86400, immutable');
  assert.equal(getBigResp.headers.get('x-content-type-options'), 'nosniff');
  assert.equal(getBigResp.headers.get('content-security-policy'), "default-src 'none'");
  const restoredBig = new Uint8Array(await getBigResp.arrayBuffer());
  assert.deepEqual(restoredBig, bigPngBytes);

  const getWebpResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/asset/${webpAssetId}`),
    { STATS_DB: db },
    ctx
  );
  assert.equal(getWebpResp.status, 200);
  assert.equal(getWebpResp.headers.get('content-type'), 'image/webp');

  // Invalid asset id format & expired asset -> 404
  const badIdResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback/asset/not-a-valid-hex-id'),
    { STATS_DB: db },
    ctx
  );
  assert.equal(badIdResp.status, 404);

  db.tables.assets.get(webpAssetId).expires_at = nowSec - 10;
  const expiredResp = await worker.fetch(
    new Request(`https://api.tools3000.org/v1/feedback/asset/${webpAssetId}`),
    { STATS_DB: db },
    ctx
  );
  assert.equal(expiredResp.status, 404);

  // Also ensure 1x1 JPEG constant passes magic validation in helper sanity check
  const jpgB64 = VALID_1X1_JPG_DATA_URI.split(',')[1];
  assert.equal(matchesImageMagicBytes('image/jpeg', new Uint8Array(Buffer.from(jpgB64, 'base64'))), true);
  assert.equal(matchesImageMagicBytes('image/png', new Uint8Array(Buffer.from(VALID_1X1_PNG_DATA_URI.split(',')[1], 'base64'))), true);
});

test('POST /v1/feedback preserves per-log quotas so oversized service logs never crowd out main tools3000.log', async () => {
  const db = createFeedbackMockD1();
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };
  const nowSec = Math.floor(Date.now() / 1000);

  const makeHeavyLog = (prefix, tailMarker) => {
    const lines = [];
    for (let i = 0; i < 1600; i++) {
      lines.push(`[2026-12-17 00:59:00.${String(i % 1000).padStart(3, '0')}] [${prefix}] sample diagnostic event payload padding_0123456789_${i}`);
    }
    lines.push(`[2026-12-17 01:00:00.000] [${prefix}] ${tailMarker}`);
    return lines.join('\n');
  };

  let capturedBody = '';
  const origFetch = globalThis.fetch;
  try {
    globalThis.fetch = async (_url, init) => {
      capturedBody = JSON.parse(String(init?.body || '{}')).body || '';
      return new Response(JSON.stringify({
        number: 267,
        html_url: 'https://github.com/yuan278501381/Tools3000/issues/267',
      }), { status: 201, headers: { 'content-type': 'application/json' } });
    };

    const ch = `t3k-${nowSec}`;
    const nc = await solvePow(ch, 4);
    const resp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': ch,
          'x-tools3000-pow-nonce': nc,
        },
        body: JSON.stringify({
          type: 'bug',
          title: 'Three oversized logs fairness regression',
          redactedMainLog: makeHeavyLog('main', 'MAIN_LOG_TAIL_SURVIVED'),
          redactedWindowKitLog: makeHeavyLog('wk', 'WINDOW_KIT_TAIL_SURVIVED'),
          redactedServiceLog: makeHeavyLog('svc', 'SERVICE_LOG_TAIL_SURVIVED'),
        }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
      ctx
    );
    assert.equal(resp.status, 201);
  } finally {
    globalThis.fetch = origFetch;
  }
  await Promise.all(pending);

  assert.ok(capturedBody.length <= FEEDBACK_MAX_ISSUE_BODY_CHARS);
  assert.ok(capturedBody.includes('### Diagnostic Logs'));
  assert.ok(capturedBody.includes('完整脱敏日志附件'));
  assert.ok(capturedBody.includes('脱敏运行日志 · tools3000.log'), 'Main log section must be present');
  assert.ok(capturedBody.includes('脱敏运行日志 · window_kit.log'), 'WindowKit log section must be present');
  assert.ok(capturedBody.includes('脱敏运行日志 · Tools3000_Service.log'), 'Service log section must be present');
  assert.ok(capturedBody.includes('MAIN_LOG_TAIL_SURVIVED'), 'Main log tail must NOT be crowded out by service log');
  assert.ok(capturedBody.includes('WINDOW_KIT_TAIL_SURVIVED'), 'WindowKit log tail must be preserved');
  assert.ok(capturedBody.includes('SERVICE_LOG_TAIL_SURVIVED'), 'Service log tail must be preserved');
});

test('R2 public origin whitelist attaches mirror_download_url while pinning browser_download_url to GitHub', () => {
  assert.equal(resolveTrustedR2PublicOrigin('https://dl.tools3000.org'), 'https://dl.tools3000.org');
  assert.equal(resolveTrustedR2PublicOrigin('  HTTPS://DL.TOOLS3000.ORG/  '), 'https://dl.tools3000.org');
  assert.equal(resolveTrustedR2PublicOrigin({ R2_PUBLIC_ORIGIN: 'https://dl.tools3000.org' }), 'https://dl.tools3000.org');
  assert.equal(resolveTrustedR2PublicOrigin('http://dl.tools3000.org'), '');
  assert.equal(resolveTrustedR2PublicOrigin('https://dl.tools3000.org.evil.com'), '');
  assert.equal(resolveTrustedR2PublicOrigin('https://evil.example'), '');
  assert.equal(resolveTrustedR2PublicOrigin(''), '');

  const rawRelease = {
    tag_name: 'v1.8.0',
    name: 'Tools3000 v1.8.0',
    html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0',
    assets: [
      {
        name: 'Tools3000-v1.8.0-Setup.exe',
        size: 18500000,
        browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe',
      },
      {
        name: 'SHA256SUMS.txt',
        size: 512,
        browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/SHA256SUMS.txt',
      },
      {
        name: 'Evil.exe',
        size: 123,
        browser_download_url: 'https://evil.example/Evil.exe',
      },
    ],
  };

  // Without mirror origin: fully backward-compatible (no mirror fields)
  const noMirror = sanitizeReleasePayload(rawRelease);
  assert.equal(noMirror.mirror_origin, undefined);
  assert.equal(noMirror.assets.length, 2);
  assert.equal(noMirror.assets[0].mirror_download_url, undefined);

  // Untrusted mirror origin: silently ignored
  const badMirror = sanitizeReleasePayload(rawRelease, 'yuan278501381', 'Tools3000', 'https://evil.example');
  assert.equal(badMirror.mirror_origin, undefined);
  assert.equal(badMirror.assets[0].mirror_download_url, undefined);

  // Official whitelisted R2 origin: adds mirror_origin & mirror_download_url while preserving GitHub URL
  const withMirror = sanitizeReleasePayload(rawRelease, 'yuan278501381', 'Tools3000', 'https://dl.tools3000.org/');
  assert.equal(withMirror.mirror_origin, 'https://dl.tools3000.org');
  assert.equal(withMirror.assets.length, 2);
  assert.equal(
    withMirror.assets[0].browser_download_url,
    'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe'
  );
  assert.equal(
    withMirror.assets[0].mirror_download_url,
    'https://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe'
  );
  assert.equal(
    withMirror.assets[1].mirror_download_url,
    'https://dl.tools3000.org/releases/v1.8.0/SHA256SUMS.txt'
  );

  // Checksum fallback builder also attaches trusted R2 mirror URLs
  const built = buildReleasePayloadFromChecksums(
    'v1.8.0',
    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Tools3000-v1.8.0-Setup.exe\n',
    'yuan278501381',
    'Tools3000',
    'https://dl.tools3000.org'
  );
  assert.equal(built.mirror_origin, 'https://dl.tools3000.org');
  const setupAsset = built.assets.find((a) => a.name === 'Tools3000-v1.8.0-Setup.exe');
  assert.ok(setupAsset);
  assert.equal(
    setupAsset.browser_download_url,
    'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe'
  );
  assert.equal(
    setupAsset.mirror_download_url,
    'https://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe'
  );
});

test('GET /v1/latest dynamically enriches cached release payload when R2_PUBLIC_ORIGIN is configured', async () => {
  const cachedWithoutMirror = JSON.stringify({
    tag_name: 'v1.8.1',
    name: 'Tools3000 v1.8.1',
    html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.1',
    body: 'Notes',
    published_at: '2026-12-17T00:00:00Z',
    gateway: 'tools3000-api',
    assets: [
      {
        name: 'Tools3000-v1.8.1-Setup.exe',
        size: 19000000,
        browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.1/Tools3000-v1.8.1-Setup.exe',
      },
    ],
  });
  const nowSec = Math.floor(Date.now() / 1000);
  const mockDb = {
    prepare(sql) {
      return {
        bind() {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return { payload: cachedWithoutMirror, etag: '"e1"', updated_at: nowSec };
              }
              return null;
            },
            async run() { return { success: true }; },
          };
        },
      };
    },
    async batch() { return []; },
  };
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };

  const resp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/latest'),
    { STATS_DB: mockDb, R2_PUBLIC_ORIGIN: 'https://dl.tools3000.org' },
    ctx
  );
  await Promise.all(pending);
  assert.equal(resp.status, 200);
  const body = await resp.json();
  assert.equal(body.mirror_origin, 'https://dl.tools3000.org');
  assert.equal(
    body.assets[0].browser_download_url,
    'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.1/Tools3000-v1.8.1-Setup.exe'
  );
  assert.equal(
    body.assets[0].mirror_download_url,
    'https://dl.tools3000.org/releases/v1.8.1/Tools3000-v1.8.1-Setup.exe'
  );
});

test('MODULE_CATALOG v4 isolates granular feature-usage denominators (c>=4), supports cu=1 delta, and renders zero-Emoji section', () => {
  assert.ok(CURRENT_MODULE_CATALOG_REV >= 4);
  const usageCodes = ['use_cap', 'use_rec', 'use_ocr', 'use_tr', 'use_pq', 'use_fm_3p', 'use_draw', 'use_wf'];
  for (const code of usageCodes) {
    assert.ok(MODULE_CATALOG[code], `Missing MODULE_CATALOG entry for ${code}`);
    assert.equal(MODULE_CATALOG[code].since, 4);
    assert.equal(MODULE_CATALOG[code].kind, 'usage');
  }

  const now = new Date('2026-12-17T08:00:00Z');
  // 1. Regular monthly c=4 report increments mod_sample, mod_cat:4, core modules & use_* codes
  const fullKeys = extractModIncrements(
    new URLSearchParams('f=cap,sch,use_cap,use_ocr,use_fm_3p,use_draw,use_wf,invalid_code&ocr=winml_gpu&idx=lt500k&c=4'),
    now
  );
  assert.ok(fullKeys.includes('mod_sample:2026-12'));
  assert.ok(fullKeys.includes('mod_cat:2026-12:4'));
  assert.ok(fullKeys.includes('mod:2026-12:cap'));
  assert.ok(fullKeys.includes('mod:2026-12:use_cap'));
  assert.ok(fullKeys.includes('mod:2026-12:use_ocr'));
  assert.ok(fullKeys.includes('mod:2026-12:use_fm_3p'));
  assert.ok(fullKeys.includes('mod:2026-12:use_draw'));
  assert.ok(fullKeys.includes('mod:2026-12:use_wf'));
  assert.equal(fullKeys.includes('mod:2026-12:invalid_code'), false);

  // 2. Same-month catalog upgrade delta (c=4&cu=1) increments ONLY mod_cat:4 and since===4 items
  const deltaKeys = extractModIncrements(
    new URLSearchParams('f=cap,wm,wm_sz,td,use_cap,use_pq,use_draw,use_wf&ocr=winml_gpu&idx=lt500k&c=4&cu=1'),
    now
  );
  assert.deepEqual(deltaKeys, [
    'mod_cat:2026-12:4',
    'mod:2026-12:use_cap',
    'mod:2026-12:use_pq',
    'mod:2026-12:use_draw',
    'mod:2026-12:use_wf',
  ]);

  // 3. Aggregation isolates c>=4 eligibleSamples from legacy c=1/c=3 samples
  const stats = aggregateStatsRows(
    [
      { bucket_key: 'mod_sample:2026-12', count: 100 },
      { bucket_key: 'mod_cat:2026-12:3', count: 80 },
      { bucket_key: 'mod_cat:2026-12:4', count: 20 },
      { bucket_key: 'mod:2026-12:cap', count: 90 },
      { bucket_key: 'mod:2026-12:use_cap', count: 16 },
      { bucket_key: 'mod:2026-12:use_ocr', count: 10 },
      { bucket_key: 'mod:2026-12:use_fm_3p', count: 4 },
    ],
    now
  );
  const useCapRow = stats.insights.modules.find((m) => m.label === 'use_cap');
  assert.ok(useCapRow);
  assert.equal(useCapRow.kind, 'usage');
  assert.equal(useCapRow.since, 4);
  assert.equal(useCapRow.eligibleSamples, 20);
  assert.equal(stats.moduleMeta.use_rec.eligibleSamples, 20);
  assert.equal(stats.moduleMeta.use_rec.kind, 'usage');

  // 4. Private /stats HTML renders dedicated c>=4 feature-usage block with zero Unicode Emoji
  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('细粒度子功能真实月活分布 (c>=4'));
  assert.ok(html.includes('16/20 (80.0%)'));
  assert.ok(html.includes('10/20 (50.0%)'));
  assert.ok(html.includes('4/20 (20.0%)'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('parseDownloadMirrorRequest strictly whitelists official release assets and rejects abuse paths', () => {
  const setup = parseDownloadMirrorRequest('/releases/v1.7.0/Tools3000-v1.7.0-Setup.exe');
  assert.ok(setup);
  assert.equal(setup.tag, 'v1.7.0');
  assert.equal(setup.fileName, 'Tools3000-v1.7.0-Setup.exe');
  assert.equal(setup.isBinary, true);
  assert.equal(setup.contentType, 'application/vnd.microsoft.portable-executable');
  assert.equal(
    setup.upstreamUrl,
    'https://github.com/yuan278501381/Tools3000/releases/download/v1.7.0/Tools3000-v1.7.0-Setup.exe'
  );

  const portable = parseDownloadMirrorRequest('/releases/v1.7.0-rc.1/Tools3000-v1.7.0-rc.1-win-x64-portable.zip');
  assert.ok(portable);
  assert.equal(portable.contentType, 'application/zip');

  const sums = parseDownloadMirrorRequest('/releases/v1.7.0/SHA256SUMS.txt');
  assert.ok(sums);
  assert.equal(sums.isBinary, false);
  assert.equal(sums.contentType, 'text/plain; charset=utf-8');

  const sumsSig = parseDownloadMirrorRequest('/releases/v1.7.13/SHA256SUMS.txt.sig');
  assert.ok(sumsSig);
  assert.equal(sumsSig.isBinary, false);
  assert.equal(sumsSig.contentType, 'text/plain; charset=utf-8');
  assert.equal(
    sumsSig.upstreamUrl,
    'https://github.com/yuan278501381/Tools3000/releases/download/v1.7.13/SHA256SUMS.txt.sig'
  );

  // Strict open-proxy / traversal / foreign-asset rejection
  assert.equal(parseDownloadMirrorRequest('/releases/v1.7.13/SHA256SUMS.txt.sig2'), null);
  assert.equal(parseDownloadMirrorRequest('/releases/v1.7.13/Other.sig'), null);
  assert.equal(parseDownloadMirrorRequest('/releases/../v1.7.0/Tools3000-v1.7.0-Setup.exe'), null);
  assert.equal(parseDownloadMirrorRequest('/releases/v1.7.0/../../etc/passwd'), null);
  assert.equal(parseDownloadMirrorRequest('/releases/v1.7.0/OtherApp.exe'), null);
  assert.equal(parseDownloadMirrorRequest('/releases/v1.7.0/Tools3000-v1.7.0-Setup.msi'), null);
  assert.equal(parseDownloadMirrorRequest('/releases/latest/Tools3000-v1.7.0-Setup.exe'), null);
  assert.equal(parseDownloadMirrorRequest('/v1/latest'), null);
});

test('handleReleaseAssetMirror streams GET/HEAD/Range from GitHub and isolates dl.tools3000.org host', async () => {
  const calls = [];
  const fakeFetch = async (url, init) => {
    calls.push({ url, init });
    if (url.includes('v9.9.9')) {
      return new Response('not found', { status: 404 });
    }
    const isRange = Boolean(init.headers && init.headers.range);
    const body = init.method === 'HEAD' ? null : (isRange ? 'PART' : 'FULL_SETUP_BYTES');
    return new Response(body, {
      status: isRange ? 206 : 200,
      headers: {
        'content-length': isRange ? '4' : '16',
        'accept-ranges': 'bytes',
        ...(isRange ? { 'content-range': 'bytes 0-3/16' } : {}),
        etag: '"abc123"',
      },
    });
  };

  // 1. HEAD probe succeeds with zero body & immutable cache headers
  const headResp = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v1.7.0/Tools3000-v1.7.0-Setup.exe', { method: 'HEAD' }),
    '/releases/v1.7.0/Tools3000-v1.7.0-Setup.exe',
    {},
    { waitUntil() {} },
    fakeFetch
  );
  assert.equal(headResp.status, 200);
  assert.equal(headResp.headers.get('content-length'), '16');
  assert.equal(headResp.headers.get('x-tools3000-mirror'), 'cf-worker-stream');
  assert.equal(headResp.headers.get('content-disposition'), 'attachment; filename="Tools3000-v1.7.0-Setup.exe"');
  assert.equal(await headResp.text(), '');

  // 2. Range GET preserves 206 Partial Content and Content-Range
  const rangeResp = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v1.7.0/Tools3000-v1.7.0-Setup.exe', {
      method: 'GET',
      headers: { Range: 'bytes=0-3' },
    }),
    '/releases/v1.7.0/Tools3000-v1.7.0-Setup.exe',
    {},
    { waitUntil() {} },
    fakeFetch
  );
  assert.equal(rangeResp.status, 206);
  assert.equal(rangeResp.headers.get('content-range'), 'bytes 0-3/16');
  assert.equal(await rangeResp.text(), 'PART');
  assert.equal(calls[1].init.headers.range, 'bytes=0-3');

  // 3. Upstream 404 maps cleanly to 404 without open-proxy leak
  const missResp = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v9.9.9/Tools3000-v9.9.9-Setup.exe', { method: 'GET' }),
    '/releases/v9.9.9/Tools3000-v9.9.9-Setup.exe',
    {},
    { waitUntil() {} },
    fakeFetch
  );
  assert.equal(missResp.status, 404);

  // 4. dl.tools3000.org host isolates API/stats/feedback endpoints
  const dlHealth = await worker.fetch(
    new Request('https://dl.tools3000.org/v1/health'),
    {},
    { waitUntil() {} }
  );
  assert.equal(dlHealth.status, 200);
  const dlHealthJson = await dlHealth.json();
  assert.equal(dlHealthJson.service, 'tools3000-download-mirror');

  const dlStatsBlocked = await worker.fetch(
    new Request('https://dl.tools3000.org/v1/stats'),
    {},
    { waitUntil() {} }
  );
  assert.equal(dlStatsBlocked.status, 404);
});

test('handleReleaseAssetMirror redirects CN binary assets to CNB with Edge Cache probe and keeps manifests direct', async () => {
  const cacheStore = new Map();
  const fakeCache = {
    async match(req) {
      const hit = cacheStore.get(req.url);
      return hit ? hit.clone() : undefined;
    },
    async put(req, resp) {
      cacheStore.set(req.url, resp.clone());
    },
  };

  let cnbProbeCount = 0;
  let githubCalls = 0;
  const fakeFetch = async (url, init) => {
    if (url.startsWith('https://cnb.cool/')) {
      cnbProbeCount += 1;
      assert.equal(init.method, 'HEAD');
      if (url.includes('v1.7.25')) {
        return new Response(null, {
          status: 302,
          headers: { location: 'https://cos.ap-shanghai.myqcloud.com/t3k/Tools3000-v1.7.25-Setup.exe' },
        });
      }
      return new Response('not found', { status: 404 });
    }
    githubCalls += 1;
    return new Response('GITHUB_FALLBACK_BYTES', {
      status: 200,
      headers: { 'content-length': '21', 'accept-ranges': 'bytes' },
    });
  };

  const cnbEnv = {
    CNB_MIRROR_REPO: 'yuan278501381/Tools3000',
    CNB_REDIRECT_ENABLED: 'true',
  };

  // 1. CN 请求大文件 .exe 首次探测 CNB 命中 -> 返回 302 并写入 Edge Cache
  const cnExeReq1 = new Request('https://dl.tools3000.org/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe', {
    method: 'GET',
    headers: { 'cf-ipcountry': 'CN' },
  });
  const resp1 = await handleReleaseAssetMirror(
    cnExeReq1,
    '/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe',
    cnbEnv,
    { waitUntil(p) { return p; } },
    fakeFetch,
    fakeCache
  );
  assert.equal(resp1.status, 302);
  assert.equal(
    resp1.headers.get('location'),
    'https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.25/Tools3000-v1.7.25-Setup.exe'
  );
  assert.equal(resp1.headers.get('x-tools3000-mirror'), 'cnb-cn-redirect');
  assert.equal(resp1.headers.get('cache-control'), 'private, no-store');
  assert.equal(resp1.headers.get('vary'), 'CF-IPCountry');
  assert.equal(cnbProbeCount, 1);
  assert.equal(githubCalls, 0);

  // 2. 第二次 CN 同文件请求直接命中 Edge Cache，不再发 HEAD 探活（0ms 决策）
  const resp2 = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe', {
      method: 'GET',
      headers: { 'cf-ipcountry': 'CN' },
    }),
    '/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe',
    cnbEnv,
    { waitUntil(p) { return p; } },
    fakeFetch,
    fakeCache
  );
  assert.equal(resp2.status, 302);
  assert.equal(cnbProbeCount, 1);

  // 3. 小文件 SHA256SUMS.txt 与 .sig 绝不做 302，保持 CF 200 直吐（保老客户端 3.5s 验签稳健）
  const manifestResp = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v1.7.25/SHA256SUMS.txt.sig', {
      method: 'GET',
      headers: { 'cf-ipcountry': 'CN' },
    }),
    '/releases/v1.7.25/SHA256SUMS.txt.sig',
    cnbEnv,
    { waitUntil(p) { return p; } },
    fakeFetch,
    fakeCache
  );
  assert.equal(manifestResp.status, 200);
  assert.equal(manifestResp.headers.get('x-tools3000-mirror'), 'cf-worker-stream');
  assert.equal(githubCalls, 1);

  // 4. 非中国大陆请求（如 US）直接走 CF 流式代理，不跳转 CNB
  const usResp = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe', {
      method: 'GET',
      headers: { 'cf-ipcountry': 'US' },
    }),
    '/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe',
    cnbEnv,
    { waitUntil(p) { return p; } },
    fakeFetch,
    fakeCache
  );
  assert.equal(usResp.status, 200);
  assert.equal(usResp.headers.get('x-tools3000-mirror'), 'cf-worker-stream');
  assert.equal(githubCalls, 2);

  // 5. CNB 尚未同步（404）时自动无缝回退 CF 流式代理，不向客户端暴露 404
  const unsyncedResp = await handleReleaseAssetMirror(
    new Request('https://dl.tools3000.org/releases/v1.7.26/Tools3000-v1.7.26-Setup.exe', {
      method: 'GET',
      headers: { 'cf-ipcountry': 'CN' },
    }),
    '/releases/v1.7.26/Tools3000-v1.7.26-Setup.exe',
    cnbEnv,
    { waitUntil(p) { return p; } },
    fakeFetch,
    fakeCache
  );
  assert.equal(unsyncedResp.status, 200);
  assert.equal(unsyncedResp.headers.get('x-tools3000-mirror'), 'cf-worker-stream');
  assert.equal(cnbProbeCount, 2);
  assert.equal(githubCalls, 3);

  // 6. 关闭一键回滚开关 CNB_REDIRECT_ENABLED=false 或非法仓库白名单 -> 立即停用 302
  assert.equal(resolveCnbMirrorConfig({ CNB_REDIRECT_ENABLED: 'false', CNB_MIRROR_REPO: 'yuan278501381/Tools3000' }).enabled, false);
  assert.equal(resolveCnbMirrorConfig({ CNB_REDIRECT_ENABLED: 'true', CNB_MIRROR_REPO: 'evil/repo' }).enabled, false);
  assert.equal(
    shouldAttemptCnbRedirect(
      new Request('https://dl.tools3000.org/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe?mirror=cf', {
        headers: { 'cf-ipcountry': 'CN' },
      }),
      parseDownloadMirrorRequest('/releases/v1.7.25/Tools3000-v1.7.25-Setup.exe'),
      resolveCnbMirrorConfig(cnbEnv)
    ),
    false
  );

  // 7. 港澳台与全球非 CN 地区一律返回 global 区域提示，绝不误导流至 CNB
  assert.equal(resolveEdgeRegionHint(new Request('https://api.tools3000.org/v1/latest', { headers: { 'cf-ipcountry': 'CN' } })), 'cn');
  for (const code of ['US', 'JP', 'DE', 'HK', 'TW', 'SG', '']) {
    const req = code
      ? new Request('https://api.tools3000.org/v1/latest', { headers: { 'cf-ipcountry': code } })
      : new Request('https://api.tools3000.org/v1/latest');
    assert.equal(resolveEdgeRegionHint(req), 'global');
  }

  // 8. P2-CLD-1: CNB 探活必须拒绝不可信跳转域、/login /auth 风控页及 200 HTML / 零字节响应，且不污染 hit 缓存
  assert.equal(isTrustedCnbProbeLocation('https://cos.ap-shanghai.myqcloud.com/t3k/a.exe'), true);
  assert.equal(isTrustedCnbProbeLocation('https://dl.cnb.cool/releases/a.exe'), true);
  assert.equal(isTrustedCnbProbeLocation('https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.26/a.exe'), true);
  assert.equal(isTrustedCnbProbeLocation('https://evil.example/payload.exe'), false);
  assert.equal(isTrustedCnbProbeLocation('https://cnb.cool/login?next=/foo'), false);
  assert.equal(isTrustedCnbProbeLocation('https://cnb.cool/auth/oauth'), false);
  assert.equal(isTrustedCnbProbeLocation('https://cnb.cool/error.html'), false);
  assert.equal(isTrustedCnbProbeLocation('http://cos.ap-shanghai.myqcloud.com/a.exe'), false);

  for (const [tag, fakeHead] of [
    ['v1.7.90', () => new Response(null, { status: 302, headers: { location: 'https://evil.example/Tools3000-Setup.exe' } })],
    ['v1.7.91', () => new Response(null, { status: 307, headers: { location: 'https://cnb.cool/login?redirect=1' } })],
    ['v1.7.92', () => new Response(null, { status: 200, headers: { 'content-type': 'application/octet-stream', 'content-length': '0' } })],
    ['v1.7.93', () => new Response('<html>gate</html>', { status: 200, headers: { 'content-type': 'text/html; charset=utf-8', 'content-length': '17' } })],
  ]) {
    const resp = await handleReleaseAssetMirror(
      new Request(`https://dl.tools3000.org/releases/${tag}/Tools3000-${tag}-Setup.exe`, {
        method: 'GET',
        headers: { 'cf-ipcountry': 'CN' },
      }),
      `/releases/${tag}/Tools3000-${tag}-Setup.exe`,
      cnbEnv,
      { waitUntil(p) { return p; } },
      async (url) => {
        if (url.startsWith('https://cnb.cool/')) {
          return fakeHead();
        }
        return new Response('GITHUB_FALLBACK', { status: 200, headers: { 'content-length': '15' } });
      },
      fakeCache
    );
    assert.equal(resp.status, 200, `Expected GitHub fallback for ${tag}`);
    assert.equal(resp.headers.get('x-tools3000-mirror'), 'cf-worker-stream');
    assert.equal(cacheStore.has(`https://dl.tools3000.org/__internal/cnb-probe/yuan278501381%2FTools3000/${tag}/Tools3000-${tag}-Setup.exe`), false);
  }
});

test('GET /v1/public-stats exposes officialLatestVersion from D1 release_cache so rogue versions cannot hijack latest badge', async () => {
  const mockDb = {
    prepare(sql) {
      return {
        async all() {
          return {
            results: [
              { bucket_key: 'ver_day:2026-12-17:1.7.0', count: 7 },
              { bucket_key: 'ver_day:2026-12-17:1.7.7', count: 1 },
            ],
          };
        },
        bind() {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return { payload: JSON.stringify({ tag_name: 'v1.7.0' }) };
              }
              return null;
            },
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
  const body = await resp.json();
  assert.equal(body.officialLatestVersion, '1.7.0');
});

test('parseFeedbackStatusIds, summarizeFeedbackReplyBody and pickLatestHumanReply sanitize cleanly', () => {
  // 1. Strict positive-integer parsing, deduplication, ascending sort, max-20 cap
  assert.deepEqual(parseFeedbackStatusIds('377, 371, 377, abc, -5, 0, 99999999, 12'), [12, 371, 377]);
  assert.deepEqual(parseFeedbackStatusIds(''), []);
  const many = Array.from({ length: 30 }, (_, idx) => String(100 + idx)).join(',');
  assert.equal(parseFeedbackStatusIds(many).length, FEEDBACK_STATUS_MAX_IDS);

  // 2. Markdown & Emoji sanitization + truncation
  const summary = summarizeFeedbackReplyBody(
    '<!-- note -->\n> quoted\n### 已修复\n请升级到 [v1.7.12](https://github.com/yuan278501381/Tools3000/releases) 查看 ![img](https://example.com/a.png)\n```cpp\nint x=1;\n```',
    120
  );
  assert.ok(summary.includes('已修复'));
  assert.ok(summary.includes('v1.7.12'));
  assert.equal(summary.includes('https://example.com'), false);
  assert.equal(summary.includes('<!--'), false);
  assert.equal(/\p{Extended_Pictographic}/u.test(summary), false);

  // 3. Skip bots, prefer latest maintainer reply over later community +1, fallback to human reply
  const repliesWithMaintainer = [
    {
      user: { login: 'github-actions[bot]', type: 'Bot' },
      author_association: 'NONE',
      body: 'Thanks for reporting!',
      created_at: '2026-12-20T01:00:00Z',
    },
    {
      user: { login: 'yuan278501381', type: 'User' },
      author_association: 'OWNER',
      body: '已定位到焦点切换问题，将在 v1.7.12 修复。',
      created_at: '2026-12-20T02:00:00Z',
    },
    {
      user: { login: 'community-user', type: 'User' },
      author_association: 'NONE',
      body: '+1 期待更新',
      created_at: '2026-12-20T03:00:00Z',
    },
  ];
  const pickedMaintainer = pickLatestHumanReply(repliesWithMaintainer, 'yuan278501381');
  assert.ok(pickedMaintainer);
  assert.equal(pickedMaintainer.author, 'yuan278501381');
  assert.equal(pickedMaintainer.isMaintainer, true);
  assert.ok(pickedMaintainer.body.includes('v1.7.12'));

  const repliesCommunityOnly = [
    {
      user: { login: 'github-actions[bot]', type: 'Bot' },
      author_association: 'NONE',
      body: 'Auto triage',
      created_at: '2026-12-20T01:00:00Z',
    },
    {
      user: { login: 'helper-dev', type: 'User' },
      author_association: 'NONE',
      body: '临时可以用 Alt+Esc 绕过',
      created_at: '2026-12-20T02:00:00Z',
    },
  ];
  const pickedHuman = pickLatestHumanReply(repliesCommunityOnly, 'yuan278501381');
  assert.ok(pickedHuman);
  assert.equal(pickedHuman.author, 'helper-dev');
  assert.equal(pickedHuman.isMaintainer, false);

  const botOnly = pickLatestHumanReply([repliesCommunityOnly[0]], 'yuan278501381');
  assert.equal(botOnly, null);
});

test('GET /v1/feedback/status aggregates public issue states, skips PRs/404, fetches last comment page, and enforces Zero-PII', async () => {
  const seenUrls = [];
  const fakeFetch = async (url, init) => {
    seenUrls.push({ url, auth: init?.headers?.Authorization || '' });
    if (url.endsWith('/issues/375')) {
      return new Response(JSON.stringify({
        number: 375,
        state: 'closed',
        state_reason: 'completed',
        title: '[Bug] 截图工具栏圆角异常',
        html_url: 'https://github.com/yuan278501381/Tools3000/issues/375',
        labels: [{ name: 'via-in-app' }, { name: 'bug' }],
        comments: 35,
        updated_at: '2026-12-20T08:00:00Z',
      }), { status: 200, headers: { 'content-type': 'application/json' } });
    }
    if (url.includes('/issues/375/comments?per_page=30&page=2')) {
      return new Response(JSON.stringify([
        {
          user: { login: 'yuan278501381', type: 'User' },
          author_association: 'OWNER',
          body: '已在 v1.7.12 修复并发布。',
          created_at: '2026-12-20T07:55:00Z',
        },
      ]), { status: 200, headers: { 'content-type': 'application/json' } });
    }
    if (url.endsWith('/issues/371')) {
      // Pull request should be excluded silently
      return new Response(JSON.stringify({
        number: 371,
        state: 'closed',
        title: 'PR should not appear',
        pull_request: { url: 'https://api.github.com/repos/yuan278501381/Tools3000/pulls/371' },
      }), { status: 200, headers: { 'content-type': 'application/json' } });
    }
    if (url.endsWith('/issues/9999')) {
      return new Response('Not Found', { status: 404 });
    }
    return new Response('Unexpected', { status: 500 });
  };

  const req = new Request('https://api.tools3000.org/v1/feedback/status?ids=9999,375,371,375');
  const resp = await handleFeedbackStatusGet(
    req,
    new URL(req.url),
    { FEEDBACK_GITHUB_TOKEN: 'ghp_test_token' },
    { waitUntil() {} },
    fakeFetch
  );
  assert.equal(resp.status, 200);
  assert.equal(resp.headers.get('x-tools3000-zero-pii'), 'true');
  assert.equal(resp.headers.get('cache-control'), `public, max-age=${FEEDBACK_STATUS_CACHE_TTL_SEC}`);

  const json = await resp.json();
  assert.equal(json.ok, true);
  assert.deepEqual(Object.keys(json.items), ['375']);
  assert.equal(json.items['375'].state, 'closed');
  assert.equal(json.items['375'].stateReason, 'completed');
  assert.equal(json.items['375'].commentsCount, 35);
  assert.equal(json.items['375'].latestReplyAuthor, 'yuan278501381');
  assert.equal(json.items['375'].latestReplyIsMaintainer, true);
  assert.ok(json.items['375'].latestReplyBody.includes('v1.7.12'));
  assert.ok(seenUrls.some((c) => c.url.includes('/issues/375/comments?per_page=30&page=2') && c.auth === 'Bearer ghp_test_token'));

  // Invalid ids -> 400
  const badReq = new Request('https://api.tools3000.org/v1/feedback/status?ids=invalid,0,-1');
  const badResp = await handleFeedbackStatusGet(badReq, new URL(badReq.url), {}, { waitUntil() {} }, fakeFetch);
  assert.equal(badResp.status, 400);

  // Upstream all rate-limited -> 503
  const rlReq = new Request('https://api.tools3000.org/v1/feedback/status?ids=375');
  const rlResp = await handleFeedbackStatusGet(
    rlReq,
    new URL(rlReq.url),
    {},
    { waitUntil() {} },
    async () => new Response('rate limit', { status: 403 })
  );
  assert.equal(rlResp.status, 503);
  const rlBody = await rlResp.json();
  assert.equal(rlBody.error, 'github_upstream_rate_limited');

  // Route method guard: POST /v1/feedback/status -> 405
  const postResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback/status?ids=375', { method: 'POST' }),
    {},
    { waitUntil() {} }
  );
  assert.equal(postResp.status, 405);
});

test('GET /v1/feedback/status supports ?fresh=1 and Cache-Control: no-cache to bypass 300s cache with 10s anti-abuse micro-cache and refreshes main cache', async () => {
  let nowSec = 1_766_583_554;
  let upstreamCalls = 0;
  let phase = 'initial';

  const fakeFetch = async (url) => {
    upstreamCalls += 1;
    if (url.endsWith('/issues/497')) {
      if (phase === 'initial') {
        return new Response(JSON.stringify({
          number: 497,
          state: 'open',
          state_reason: null,
          title: '[Feature] Issue 497',
          html_url: 'https://github.com/yuan278501381/Tools3000/issues/497',
          labels: [{ name: 'via-in-app' }],
          comments: 0,
          updated_at: '2026-12-24T13:30:00Z',
        }), { status: 200, headers: { 'content-type': 'application/json' } });
      }
      if (phase === 'closed_not_planned') {
        return new Response(JSON.stringify({
          number: 497,
          state: 'closed',
          state_reason: 'not_planned',
          title: '[Feature] Issue 497',
          html_url: 'https://github.com/yuan278501381/Tools3000/issues/497',
          labels: [{ name: 'via-in-app' }],
          comments: 1,
          updated_at: '2026-12-24T13:35:00Z',
        }), { status: 200, headers: { 'content-type': 'application/json' } });
      }
      return new Response(JSON.stringify({
        number: 497,
        state: 'open',
        state_reason: 'reopened',
        title: '[Feature] Issue 497',
        html_url: 'https://github.com/yuan278501381/Tools3000/issues/497',
        labels: [{ name: 'via-in-app' }],
        comments: 2,
        updated_at: '2026-12-24T13:36:00Z',
      }), { status: 200, headers: { 'content-type': 'application/json' } });
    }
    if (url.includes('/issues/497/comments?per_page=30&page=1')) {
      return new Response(JSON.stringify([
        {
          user: { login: 'yuan278501381', type: 'User' },
          author_association: 'OWNER',
          body: phase === 'closed_not_planned' ? '暂不计划实现该特性' : '已重新开启评估',
          created_at: '2026-12-24T13:34:50Z',
        },
      ]), { status: 200, headers: { 'content-type': 'application/json' } });
    }
    return new Response('Unexpected', { status: 500 });
  };

  const cacheStore = new Map();
  const pendingWaitUntils = [];
  const flushWaitUntils = async () => {
    while (pendingWaitUntils.length > 0) {
      await Promise.all(pendingWaitUntils.splice(0));
    }
  };
  const ctx = {
    waitUntil(p) {
      pendingWaitUntils.push(Promise.resolve(p));
    },
  };

  const origCaches = globalThis.caches;
  globalThis.caches = {
    default: {
      async match(req) {
        const entry = cacheStore.get(req.url);
        if (!entry) return undefined;
        if (nowSec >= entry.expiresAt) {
          cacheStore.delete(req.url);
          return undefined;
        }
        return entry.response.clone();
      },
      async put(req, resp) {
        const cc = resp.headers.get('cache-control') || '';
        const m = /max-age=(\d+)/i.exec(cc);
        const maxAge = m ? Number.parseInt(m[1], 10) : 0;
        cacheStore.set(req.url, {
          response: resp.clone(),
          maxAge,
          expiresAt: nowSec + maxAge,
        });
      },
    },
  };

  try {
    const mainKey = 'https://api.tools3000.org/__internal/feedback-issue-v1/497';
    const freshKey = 'https://api.tools3000.org/__internal/feedback-issue-fresh-v1/497';

    // 1. 首次普通请求：命中 GitHub (open/0 评论)，仅写主 300s 缓存键，不污染 fresh 键
    const req1 = new Request('https://api.tools3000.org/v1/feedback/status?ids=497');
    const resp1 = await handleFeedbackStatusGet(req1, new URL(req1.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.equal(resp1.status, 200);
    assert.equal(resp1.headers.get('cache-control'), `public, max-age=${FEEDBACK_STATUS_CACHE_TTL_SEC}`);
    const body1 = await resp1.json();
    assert.equal(body1.items['497'].state, 'open');
    assert.equal(upstreamCalls, 1);
    assert.equal(cacheStore.get(mainKey)?.maxAge, FEEDBACK_STATUS_CACHE_TTL_SEC);
    assert.equal(cacheStore.has(freshKey), false);

    // 2. GitHub 上维护者回复并关闭为 not_planned；此时普通请求仍命中 300s 主缓存
    phase = 'closed_not_planned';
    nowSec += 5;
    const req2 = new Request('https://api.tools3000.org/v1/feedback/status?ids=497');
    const resp2 = await handleFeedbackStatusGet(req2, new URL(req2.url), {}, ctx, fakeFetch);
    const body2 = await resp2.json();
    assert.equal(body2.items['497'].state, 'open');
    assert.equal(upstreamCalls, 1);

    // 3. 手动点击「刷新进度」携带 ?fresh=1：绕过 300s 主缓存实时拉取 GitHub，并同步回写主 300s 缓存与 10s 防刷键
    const reqFresh1 = new Request('https://api.tools3000.org/v1/feedback/status?ids=497&fresh=1');
    const respFresh1 = await handleFeedbackStatusGet(reqFresh1, new URL(reqFresh1.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.equal(respFresh1.status, 200);
    assert.equal(respFresh1.headers.get('cache-control'), `public, max-age=${FEEDBACK_STATUS_FRESH_COOLDOWN_SEC}`);
    const bodyFresh1 = await respFresh1.json();
    assert.equal(bodyFresh1.cacheTtlSeconds, FEEDBACK_STATUS_FRESH_COOLDOWN_SEC);
    assert.equal(bodyFresh1.items['497'].state, 'closed');
    assert.equal(bodyFresh1.items['497'].stateReason, 'not_planned');
    assert.equal(bodyFresh1.items['497'].latestReplyAuthor, 'yuan278501381');
    assert.ok(bodyFresh1.items['497'].latestReplyBody.includes('暂不计划'));
    assert.equal(upstreamCalls, 3); // issue + comments
    assert.equal(cacheStore.get(freshKey)?.maxAge, FEEDBACK_STATUS_FRESH_COOLDOWN_SEC);
    assert.equal(cacheStore.get(mainKey)?.maxAge, FEEDBACK_STATUS_CACHE_TTL_SEC);

    // 4. 10 秒防刷窗口内连续 ?fresh=1 命中防刷微缓存，不消耗 GitHub Token
    nowSec += 4;
    const reqFresh2 = new Request('https://api.tools3000.org/v1/feedback/status?ids=497&fresh=1');
    const respFresh2 = await handleFeedbackStatusGet(reqFresh2, new URL(reqFresh2.url), {}, ctx, fakeFetch);
    const bodyFresh2 = await respFresh2.json();
    assert.equal(bodyFresh2.items['497'].stateReason, 'not_planned');
    assert.equal(upstreamCalls, 3);

    // 5. 普通请求现已命中被最新响应覆盖的主 300s 缓存，直接看到 not_planned
    const req3 = new Request('https://api.tools3000.org/v1/feedback/status?ids=497');
    const resp3 = await handleFeedbackStatusGet(req3, new URL(req3.url), {}, ctx, fakeFetch);
    const body3 = await resp3.json();
    assert.equal(body3.items['497'].state, 'closed');
    assert.equal(body3.items['497'].stateReason, 'not_planned');
    assert.equal(upstreamCalls, 3);

    // 6. 超过 10s 防刷窗口后，仅凭 Cache-Control: no-cache 同样绕过主 300s 缓存实时拉取最新状态
    phase = 'reopened';
    nowSec += FEEDBACK_STATUS_FRESH_COOLDOWN_SEC + 1;
    const reqNoCache = new Request('https://api.tools3000.org/v1/feedback/status?ids=497', {
      headers: { 'Cache-Control': 'no-cache' },
    });
    const respNoCache = await handleFeedbackStatusGet(reqNoCache, new URL(reqNoCache.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    const bodyNoCache = await respNoCache.json();
    assert.equal(bodyNoCache.items['497'].state, 'open');
    assert.equal(bodyNoCache.items['497'].stateReason, 'reopened');
    assert.ok(bodyNoCache.items['497'].latestReplyBody.includes('重新开启'));
    assert.equal(upstreamCalls, 5);
  } finally {
    globalThis.caches = origCaches;
  }
});

test('MODULE_CATALOG v5 adds 9 granular feature-usage codes (c>=5), expands MAX_MODULES_PER_REQUEST, supports cu=1 delta, and isolates denominators', () => {
  assert.ok(CURRENT_MODULE_CATALOG_REV >= 5);
  const v5Expected = {
    use_pin:       { zh: '桌面贴图 (F3)', en: 'Desktop Pin (F3)' },
    use_scroll:    { zh: '长截图与全向拼接', en: 'Scrolling & 2D Pan Capture' },
    use_collage:   { zh: '多图拼图工作台', en: 'Collage Workbench' },
    use_sch_ft:    { zh: '正文全文检索 (content:)', en: 'Full-Text Content Search' },
    use_sch_pin:   { zh: '搜索快捷启动固定项', en: 'Search Quick-Launch Pins' },
    use_hc:        { zh: '屏幕触发角与贴边', en: 'Hot Corners & Edges' },
    use_tr_win:    { zh: '独立多引擎翻译工作台', en: 'Standalone Multi-Engine Translator' },
    use_cli_mcp:   { zh: '外部 CLI 与 AI MCP 管道', en: 'External CLI & AI MCP Pipe' },
    use_clp_trash: { zh: '剪贴板回收站还原', en: 'Clipboard Trash Restore' },
  };
  const v5Codes = Object.keys(v5Expected);
  assert.equal(v5Codes.length, 9);
  const upToV5Codes = Object.entries(MODULE_CATALOG)
    .filter(([, meta]) => meta.since <= 5)
    .map(([code]) => code);
  assert.equal(upToV5Codes.length, 40);
  for (const [code, labels] of Object.entries(v5Expected)) {
    const meta = MODULE_CATALOG[code];
    assert.ok(meta, `Missing MODULE_CATALOG entry for ${code}`);
    assert.equal(meta.since, 5);
    assert.equal(meta.kind, 'usage');
    assert.equal(meta.zh, labels.zh);
    assert.equal(meta.en, labels.en);
  }

  const now = new Date('2026-12-21T08:00:00Z');

  // 1. Regular monthly c=5 report accepts all 40 catalog modules (since<=5) without truncation
  const fullKeys = extractModIncrements(
    new URLSearchParams(`f=${upToV5Codes.join(',')},bogus_v5&ocr=winml_gpu&idx=500k_2m&c=5`),
    now
  );
  assert.ok(fullKeys.includes('mod_sample:2026-12'));
  assert.ok(fullKeys.includes('mod_cat:2026-12:5'));
  assert.ok(fullKeys.includes('ocr:2026-12:winml_gpu'));
  assert.ok(fullKeys.includes('idx:2026-12:500k_2m'));
  assert.equal(fullKeys.includes('mod:2026-12:bogus_v5'), false);
  for (const code of upToV5Codes) {
    assert.ok(fullKeys.includes(`mod:2026-12:${code}`), `Expected mod bucket for ${code}`);
  }

  // 2. Older c=4 declaration drops since=5 entries to preserve strict denominator alignment
  const legacyC4Keys = extractModIncrements(
    new URLSearchParams('f=cap,use_cap,use_pin,use_scroll,use_clp_trash&ocr=none&idx=off&c=4'),
    now
  );
  assert.ok(legacyC4Keys.includes('mod:2026-12:cap'));
  assert.ok(legacyC4Keys.includes('mod:2026-12:use_cap'));
  assert.equal(legacyC4Keys.includes('mod:2026-12:use_pin'), false);
  assert.equal(legacyC4Keys.includes('mod:2026-12:use_scroll'), false);
  assert.equal(legacyC4Keys.includes('mod:2026-12:use_clp_trash'), false);

  // 3. Same-month catalog upgrade delta (c=5&cu=1) increments ONLY mod_cat:5 and since===5 items
  const deltaKeys = extractModIncrements(
    new URLSearchParams('f=cap,wm_sz,td,use_cap,use_wf,use_pin,use_sch_ft,use_cli_mcp,use_clp_trash,use_pin&ocr=winml_gpu&idx=gt2m&c=5&cu=1'),
    now
  );
  assert.deepEqual(deltaKeys, [
    'mod_cat:2026-12:5',
    'mod:2026-12:use_pin',
    'mod:2026-12:use_sch_ft',
    'mod:2026-12:use_cli_mcp',
    'mod:2026-12:use_clp_trash',
  ]);

  // 4. Aggregation isolates c>=4 (50) and c>=5 (20) denominators cleanly without cross-version dilution
  const stats = aggregateStatsRows([
    { bucket_key: 'mod_sample:2026-12', count: 100 },
    { bucket_key: 'mod_cat:2026-12:3', count: 50 },
    { bucket_key: 'mod_cat:2026-12:4', count: 30 },
    { bucket_key: 'mod_cat:2026-12:5', count: 20 },
    { bucket_key: 'mod:2026-12:cap', count: 90 },
    { bucket_key: 'mod:2026-12:use_cap', count: 40 },
    { bucket_key: 'mod:2026-12:use_pin', count: 15 },
    { bucket_key: 'mod:2026-12:use_cli_mcp', count: 5 },
  ], now);

  const capRow = stats.insights.modules.find((m) => m.label === 'cap');
  const useCapRow = stats.insights.modules.find((m) => m.label === 'use_cap');
  const usePinRow = stats.insights.modules.find((m) => m.label === 'use_pin');
  const useCliRow = stats.insights.modules.find((m) => m.label === 'use_cli_mcp');
  assert.equal(capRow.eligibleSamples, 100);
  assert.equal(useCapRow.eligibleSamples, 50);
  assert.equal(usePinRow.eligibleSamples, 20);
  assert.equal(usePinRow.since, 5);
  assert.equal(usePinRow.kind, 'usage');
  assert.equal(useCliRow.eligibleSamples, 20);
  assert.equal(stats.moduleMeta.use_clp_trash.eligibleSamples, 20);
  assert.equal(stats.moduleMeta.use_clp_trash.since, 5);
  assert.equal(stats.moduleMeta.use_clp_trash.kind, 'usage');

  // 5. Private /stats dashboard renders independent c>=4 and c>=5 denominators with zero Unicode Emoji
  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('c>=4 基数: 50 台'));
  assert.ok(html.includes('c>=5 基数: 20 台'));
  assert.ok(html.includes('40/50 (80.0%)'));
  assert.ok(html.includes('15/20 (75.0%)'));
  assert.ok(html.includes('5/20 (25.0%)'));
  assert.ok(html.includes('0/20 (0.0%)'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('Slot 4 (/v1/pref) enforces strict whitelists, ignores cross-slot fields, writes D1, and aggregates into /v1/public-stats', async () => {
  // 1. Whitelist contract exact verification (Slot 4 v2: 8 dimensions, 100% backward compatible)
  assert.deepEqual([...ALLOWED_PREF_SEARCH_HOME], ['files', 'launcher', 'recent']);
  assert.deepEqual([...ALLOWED_PREF_CAPTURE_POST], ['toolbar', 'pin', 'copy', 'ocr', 'translate']);
  assert.deepEqual([...ALLOWED_PREF_CAPTURE_GRAN], ['std', 'fine', 'off']);
  assert.deepEqual([...ALLOWED_PREF_WIN_S], ['0', '1']);
  assert.deepEqual([...ALLOWED_PREF_TRANSLATE_MODE], ['free', 'byok', 'local']);
  assert.deepEqual([...ALLOWED_PREF_SEARCH_MEM], ['full', 'trim', 'stop']);
  assert.deepEqual([...ALLOWED_PREF_SURFACE_MATERIAL], ['mica', 'acrylic', 'solid']);
  assert.deepEqual([...ALLOWED_PREF_REGION], [
    'cn', 'us', 'tw', 'hk', 'jp', 'kr', 'de', 'fr', 'gb', 'ru',
    'br', 'es', 'it', 'pl', 'tr', 'vn', 'id', 'in', 'ca', 'au', 'other',
  ]);
  assert.equal(ALLOWED_PREF_REGION.size, 21);

  const now = new Date('2026-12-21T09:00:00Z');

  // 2. Empty, invalid, or cross-slot-only probes -> zero D1 writes
  assert.deepEqual(extractPrefIncrements(new URLSearchParams(''), now), []);
  assert.deepEqual(
    extractPrefIncrements(
      new URLSearchParams('v=1.7.15&a=x64&o=w11&l=zh&ol=zh&p=setup&f=cap&ocr=winml_gpu&idx=lt500k&s=ssd&m=2&dpi=100&ram=32&th=dark&adm=1'),
      now
    ),
    []
  );
  assert.deepEqual(
    extractPrefIncrements(
      new URLSearchParams('sh=home&cp=save&sw=yes&tm=openai&sm=aggressive&rg=mars'),
      now
    ),
    []
  );

  // 3. Full valid 6-field payload with mixed case + cross-slot fields -> decomposed single-dimension buckets
  const fullKeys = extractPrefIncrements(
    new URLSearchParams('sh=LAUNCHER&cp=Pin&sw=1&tm=Local&sm=Trim&rg=CN&v=1.7.15&a=x64&o=w11&l=zh&ol=zh&p=setup&f=cap&ocr=winml_gpu&idx=lt500k&s=ssd&m=2&dpi=100&ram=32&th=dark&adm=1'),
    now
  );
  assert.deepEqual(fullKeys, [
    'pref_sample:2026-12',
    'pref_sh:2026-12:launcher',
    'pref_cp:2026-12:pin',
    'pref_sw:2026-12:1',
    'pref_tm:2026-12:local',
    'pref_sm:2026-12:trim',
    'pref_rg:2026-12:cn',
  ]);

  // 4. Partial valid payload (at least 1 valid dimension) is accepted; unknown sibling values silently dropped
  assert.deepEqual(
    extractPrefIncrements(new URLSearchParams('sh=files&cp=bogus&rg=invalid'), now),
    ['pref_sample:2026-12', 'pref_sh:2026-12:files']
  );
  for (const rg of ALLOWED_PREF_REGION) {
    assert.deepEqual(
      extractPrefIncrements(new URLSearchParams(`rg=${rg}`), now),
      ['pref_sample:2026-12', `pref_rg:2026-12:${rg}`]
    );
  }

  // 5. End-to-end GET /v1/pref writes to D1 and returns standard zero-PII JSON
  const recordedKeys = [];
  const mockWriteDb = {
    prepare() {
      return { bind(key) { return key; } };
    },
    async batch(keys) {
      recordedKeys.push(...keys);
    },
  };
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };

  const prefResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/pref?sh=files&cp=toolbar&sw=0&tm=byok&sm=full&rg=de&v=1.7.15&s=ssd'),
    { STATS_DB: mockWriteDb },
    ctx
  );
  assert.equal(prefResp.status, 200);
  assert.equal(prefResp.headers.get('x-tools3000-zero-pii'), 'true');
  assert.match(prefResp.headers.get('x-tools3000-utc-buckets') || '', /^\d{4}-\d{2}-\d{2},\d{4}-W\d{2},\d{4}-\d{2}$/);
  const prefJson = await prefResp.json();
  assert.equal(prefJson.ok, true);
  assert.equal(prefJson.slot, 'pref');
  assert.equal(prefJson.zero_pii, true);
  assert.match(prefJson.utc_month, /^\d{4}-\d{2}$/);

  // Invalid / empty GET /v1/pref responds cleanly 200 with zero D1 writes
  const countBeforeEmpty = recordedKeys.length;
  const emptyPrefResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/pref?sh=bad&v=1.7.15'),
    { STATS_DB: mockWriteDb },
    ctx
  );
  assert.equal(emptyPrefResp.status, 200);

  await Promise.all(pending);
  assert.equal(recordedKeys.length, 7);
  assert.ok(countBeforeEmpty <= recordedKeys.length);
  assert.ok(recordedKeys.some((k) => k.startsWith('pref_sample:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':files') && k.startsWith('pref_sh:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':toolbar') && k.startsWith('pref_cp:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':0') && k.startsWith('pref_sw:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':byok') && k.startsWith('pref_tm:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':full') && k.startsWith('pref_sm:')));
  assert.ok(recordedKeys.some((k) => k.endsWith(':de') && k.startsWith('pref_rg:')));
  // Ensure no cross-slot keys leaked
  assert.equal(recordedKeys.some((k) => k.startsWith('ver:') || k.startsWith('disk:')), false);

  // Method & host guards
  const postPrefResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/pref?sh=files', { method: 'POST' }),
    {},
    { waitUntil() {} }
  );
  assert.equal(postPrefResp.status, 405);
  const dlPrefResp = await worker.fetch(
    new Request('https://dl.tools3000.org/v1/pref?sh=files'),
    {},
    { waitUntil() {} }
  );
  assert.equal(dlPrefResp.status, 404);

  // 6. Aggregation into /v1/public-stats & private /stats HTML
  const curMonth = getUtcCalendarBuckets(new Date()).month;
  const aggMockDb = {
    prepare(sql) {
      return {
        async all() {
          return {
            results: [
              { bucket_key: `pref_sample:${curMonth}`, count: 60 },
              { bucket_key: `pref_sh:${curMonth}:files`, count: 42 },
              { bucket_key: `pref_sh:${curMonth}:launcher`, count: 18 },
              { bucket_key: `pref_cp:${curMonth}:toolbar`, count: 36 },
              { bucket_key: `pref_cp:${curMonth}:pin`, count: 15 },
              { bucket_key: `pref_cp:${curMonth}:copy`, count: 9 },
              { bucket_key: `pref_sw:${curMonth}:1`, count: 24 },
              { bucket_key: `pref_sw:${curMonth}:0`, count: 36 },
              { bucket_key: `pref_tm:${curMonth}:free`, count: 45 },
              { bucket_key: `pref_tm:${curMonth}:byok`, count: 10 },
              { bucket_key: `pref_tm:${curMonth}:local`, count: 5 },
              { bucket_key: `pref_sm:${curMonth}:trim`, count: 39 },
              { bucket_key: `pref_sm:${curMonth}:full`, count: 15 },
              { bucket_key: `pref_sm:${curMonth}:stop`, count: 6 },
              { bucket_key: `pref_rg:${curMonth}:cn`, count: 30 },
              { bucket_key: `pref_rg:${curMonth}:us`, count: 12 },
              { bucket_key: `pref_rg:${curMonth}:de`, count: 6 },
              { bucket_key: `pref_rg:${curMonth}:other`, count: 12 },
            ],
          };
        },
        bind() {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return { payload: JSON.stringify({ tag_name: 'v1.7.15' }) };
              }
              return null;
            },
          };
        },
      };
    },
  };

  const publicResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/public-stats'),
    { STATS_DB: aggMockDb },
    { waitUntil() {} }
  );
  assert.equal(publicResp.status, 200);
  const publicData = await publicResp.json();
  assert.equal(publicData.insights.prefSamplesThisMonth, 60);
  assert.equal(publicData.insights.pref.sample, 60);
  assert.deepEqual(publicData.insights.pref.searchHome, [
    { label: 'files', count: 42 },
    { label: 'launcher', count: 18 },
  ]);
  assert.deepEqual(publicData.insights.pref.capturePost, [
    { label: 'toolbar', count: 36 },
    { label: 'pin', count: 15 },
    { label: 'copy', count: 9 },
  ]);
  assert.deepEqual(publicData.insights.pref.takeoverWinS, [
    { label: '0', count: 36 },
    { label: '1', count: 24 },
  ]);
  assert.deepEqual(publicData.insights.pref.translateMode, [
    { label: 'free', count: 45 },
    { label: 'byok', count: 10 },
    { label: 'local', count: 5 },
  ]);
  assert.deepEqual(publicData.insights.pref.searchMem, [
    { label: 'trim', count: 39 },
    { label: 'full', count: 15 },
    { label: 'stop', count: 6 },
  ]);
  assert.deepEqual(publicData.insights.pref.region, [
    { label: 'cn', count: 30 },
    { label: 'other', count: 12 },
    { label: 'us', count: 12 },
    { label: 'de', count: 6 },
  ]);

  const dashHtml = renderDashboardHtml(publicData);
  assert.ok(dashHtml.includes('四槽物理脱钩'));
  assert.ok(dashHtml.includes('偏好样本 60'));
  assert.ok(dashHtml.includes('文件搜索视图 (files)'));
  assert.ok(dashHtml.includes('直接贴图到桌面 (pin)'));
  assert.ok(dashHtml.includes('本地离线 Ollama (local)'));
  assert.ok(dashHtml.includes('闲置自动收缩工作集 (trim)'));
  assert.ok(dashHtml.includes('中国大陆 (cn)'));
  assert.equal(dashHtml.includes('NaN'), false);
  assert.equal(/\p{Extended_Pictographic}/u.test(dashHtml), false);
});

test('POST /v1/admin/refresh-release enforces auth, refreshes D1 release_cache, purges edge caches, and reflects immediately in /v1/public-stats', async () => {
  // 1. Method guard (GET -> 405) & auth guard (missing STATS_TOKEN -> 503, wrong token -> 401)
  const getMethodResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/refresh-release', { method: 'GET' }),
    { STATS_TOKEN: 'admin-secret' },
    { waitUntil() {} }
  );
  assert.equal(getMethodResp.status, 405);

  const missingSecretResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/refresh-release', { method: 'POST' }),
    {},
    { waitUntil() {} }
  );
  assert.equal(missingSecretResp.status, 503);

  const wrongTokenResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/refresh-release', {
      method: 'POST',
      headers: { Authorization: 'Bearer wrong-token' },
    }),
    { STATS_TOKEN: 'admin-secret' },
    { waitUntil() {} }
  );
  assert.equal(wrongTokenResp.status, 401);

  // 2. Authorized POST force-refreshes D1 release_cache, purges release + public-stats-v3 edge caches,
  //    and subsequent GET /v1/public-stats immediately exposes the new officialLatestVersion
  const releaseStore = new Map([
    [
      'latest_release_v1',
      {
        payload: JSON.stringify({ tag_name: 'v1.7.15', name: 'Tools3000 v1.7.15', assets: [] }),
        etag: '"old-etag"',
        updated_at: Math.floor(Date.now() / 1000) - 30,
      },
    ],
  ]);
  const mockDb = {
    prepare(sql) {
      return {
        async all() {
          return {
            results: [
              { bucket_key: 'ver_day:2026-12-21:1.7.15', count: 120 },
              { bucket_key: 'ver_day:2026-12-21:1.7.16', count: 2 },
            ],
          };
        },
        bind(...args) {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return releaseStore.get(args[0]) || null;
              }
              return null;
            },
            async run() {
              if (sql.includes('INSERT INTO release_cache')) {
                const [cacheKey, payload, etag, updatedAt] = args;
                releaseStore.set(cacheKey, { payload, etag, updated_at: updatedAt });
              }
              return { success: true };
            },
          };
        },
      };
    },
  };

  const edgeEntries = new Map([
    ['https://api.tools3000.org/__internal/release-cache/yuan278501381/Tools3000', new Response('stale-release')],
    ['https://api.tools3000.org/__internal/release-cache/yuan278501381/Tools3000/r2', new Response('stale-release-r2')],
    [
      'https://api.tools3000.org/__internal/public-stats-v3',
      new Response(JSON.stringify({ public: true, officialLatestVersion: '1.7.15' }), {
        headers: { 'content-type': 'application/json; charset=utf-8' },
      }),
    ],
  ]);
  const deletedEdgeUrls = [];
  const fakeCaches = {
    default: {
      async match(req) {
        const hit = edgeEntries.get(req.url);
        return hit ? hit.clone() : undefined;
      },
      async put(req, resp) {
        edgeEntries.set(req.url, resp.clone());
      },
      async delete(req) {
        deletedEdgeUrls.push(req.url);
        return edgeEntries.delete(req.url);
      },
    },
  };

  const seenFetchHeaders = [];
  const origFetch = globalThis.fetch;
  const origCaches = globalThis.caches;
  globalThis.caches = fakeCaches;
  globalThis.fetch = async (url, init) => {
    seenFetchHeaders.push({ url, headers: init?.headers || {} });
    if (String(url).includes('/repos/yuan278501381/Tools3000/releases/latest')) {
      return new Response(
        JSON.stringify({
          tag_name: 'v1.7.16',
          name: 'Tools3000 v1.7.16',
          html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.16',
          body: 'Release notes',
          published_at: '2026-12-21T10:00:00Z',
          assets: [
            {
              name: 'Tools3000-v1.7.16-Setup.exe',
              size: 18000000,
              browser_download_url:
                'https://github.com/yuan278501381/Tools3000/releases/download/v1.7.16/Tools3000-v1.7.16-Setup.exe',
            },
          ],
        }),
        { status: 200, headers: { 'content-type': 'application/json', etag: '"etag-1716"' } }
      );
    }
    return new Response('Not Found', { status: 404 });
  };

  try {
    const env = {
      STATS_DB: mockDb,
      STATS_TOKEN: 'admin-secret',
      R2_PUBLIC_ORIGIN: 'https://dl.tools3000.org',
    };
    const refreshResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/refresh-release', {
        method: 'POST',
        headers: { Authorization: 'Bearer admin-secret' },
      }),
      env,
      { waitUntil() {} }
    );
    assert.equal(refreshResp.status, 200);
    const refreshBody = await refreshResp.json();
    assert.equal(refreshBody.ok, true);
    assert.equal(refreshBody.latestVersion, '1.7.16');
    assert.match(refreshBody.refreshedAtUtc, /^\d{4}-\d{2}-\d{2}T/);

    // Force-refresh must bypass If-None-Match so GitHub returns full latest metadata
    assert.equal(seenFetchHeaders[0].headers['If-None-Match'], undefined);
    // Both release edge caches and public-stats-v3 must be purged immediately
    assert.ok(deletedEdgeUrls.includes('https://api.tools3000.org/__internal/release-cache/yuan278501381/Tools3000'));
    assert.ok(deletedEdgeUrls.includes('https://api.tools3000.org/__internal/release-cache/yuan278501381/Tools3000/r2'));
    assert.ok(deletedEdgeUrls.includes('https://api.tools3000.org/__internal/public-stats-v3'));

    // Subsequent GET /v1/public-stats sees 1.7.16 immediately instead of stale 1.7.15
    const pendingStats = [];
    const statsResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/public-stats'),
      env,
      { waitUntil(p) { pendingStats.push(p); } }
    );
    assert.equal(statsResp.status, 200);
    const statsBody = await statsResp.json();
    assert.equal(statsBody.officialLatestVersion, '1.7.16');
    await Promise.all(pendingStats);
  } finally {
    globalThis.fetch = origFetch;
    globalThis.caches = origCaches;
  }
});

test('GET /v1/public-stats triggers background release_cache refresh via ctx.waitUntil when D1 updated_at exceeds ttlSec', async () => {
  const staleUpdatedAt = Math.floor(Date.now() / 1000) - 900;
  const releaseStore = new Map([
    [
      'latest_release_v1',
      {
        payload: JSON.stringify({ tag_name: 'v1.7.15', name: 'Tools3000 v1.7.15', assets: [] }),
        etag: '"etag-1715"',
        updated_at: staleUpdatedAt,
      },
    ],
  ]);
  const mockDb = {
    prepare(sql) {
      return {
        async all() {
          return {
            results: [
              { bucket_key: 'ver_day:2026-12-21:1.7.15', count: 50 },
              { bucket_key: 'ver_day:2026-12-21:1.7.16', count: 3 },
            ],
          };
        },
        bind(...args) {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return releaseStore.get(args[0]) || null;
              }
              return null;
            },
            async run() {
              if (sql.includes('INSERT INTO release_cache')) {
                const [cacheKey, payload, etag, updatedAt] = args;
                releaseStore.set(cacheKey, { payload, etag, updated_at: updatedAt });
              }
              return { success: true };
            },
          };
        },
      };
    },
  };

  let upstreamCalls = 0;
  const origFetch = globalThis.fetch;
  globalThis.fetch = async (url) => {
    upstreamCalls += 1;
    if (String(url).includes('/repos/yuan278501381/Tools3000/releases/latest')) {
      return new Response(
        JSON.stringify({
          tag_name: 'v1.7.16',
          name: 'Tools3000 v1.7.16',
          html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.16',
          body: '',
          published_at: '2026-12-21T10:00:00Z',
          assets: [],
        }),
        { status: 200, headers: { 'content-type': 'application/json', etag: '"etag-1716"' } }
      );
    }
    return new Response('Not Found', { status: 404 });
  };

  try {
    const pending = [];
    const ctx = { waitUntil(p) { pending.push(p); } };
    const env = { STATS_DB: mockDb, CACHE_TTL_SECONDS: '300' };

    const firstResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/public-stats'),
      env,
      ctx
    );
    assert.equal(firstResp.status, 200);
    const firstBody = await firstResp.json();
    assert.equal(firstBody.officialLatestVersion, '1.7.15');
    assert.ok(pending.length >= 1);

    // Wait for background refresh scheduled via ctx.waitUntil to finish writing D1
    await Promise.all(pending);
    assert.ok(upstreamCalls >= 1);
    const updatedRow = releaseStore.get('latest_release_v1');
    assert.ok(updatedRow);
    assert.equal(JSON.parse(updatedRow.payload).tag_name, 'v1.7.16');
    assert.ok(updatedRow.updated_at > staleUpdatedAt);

    // Next /v1/public-stats read returns fresh 1.7.16 without re-hitting upstream
    const callsBeforeSecond = upstreamCalls;
    const secondPending = [];
    const secondResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/public-stats'),
      env,
      { waitUntil(p) { secondPending.push(p); } }
    );
    assert.equal(secondResp.status, 200);
    const secondBody = await secondResp.json();
    assert.equal(secondBody.officialLatestVersion, '1.7.16');
    await Promise.all(secondPending);
    assert.equal(upstreamCalls, callsBeforeSecond);
  } finally {
    globalThis.fetch = origFetch;
  }
});

test('MODULE_CATALOG v6 adds 19 Wave-3 usage codes (total 59), annotates coreModule/primaryUsageOf, supports cu=1 delta, and isolates c>=6 denominators', () => {
  assert.equal(CURRENT_MODULE_CATALOG_REV, 6);
  assert.equal(MAX_MODULES_PER_REQUEST, 96);
  assert.equal(Object.keys(MODULE_CATALOG).length, 59);

  const v6Expected = {
    use_sch:        { coreModule: 'sch', primaryUsageOf: 'sch', zh: '全局快速搜索使用', en: 'Omni Search Usage' },
    use_clp:        { coreModule: 'clp', primaryUsageOf: 'clp', zh: '剪贴板历史呼出与粘贴', en: 'Clipboard History Usage' },
    use_gst:        { coreModule: 'gst', primaryUsageOf: 'gst', zh: '鼠标手势触发', en: 'Mouse Gestures Trigger' },
    use_dlg:        { coreModule: 'dlg', primaryUsageOf: 'dlg', zh: '文件对话框快捷跳转', en: 'Dialog Enhancer Jump' },
    use_te:         { coreModule: 'te', primaryUsageOf: 'te', zh: '文本扩展器短语展开', en: 'Text Expander Trigger' },
    use_ql:         { coreModule: 'ql', primaryUsageOf: 'ql', zh: '空格快速预览文件', en: 'QuickLook File Preview' },
    use_pv:         { coreModule: 'pv', primaryUsageOf: 'pv', zh: 'Picasa 看图器打开', en: 'Picasa Viewer Open' },
    use_td:         { coreModule: 'td', primaryUsageOf: 'td', zh: '待办清单 (To Do) 使用', en: 'To Do List Usage' },
    use_cl:         { coreModule: 'cl', primaryUsageOf: 'cl', zh: '键盘映射规则触发', en: 'Keyboard Remapper Trigger' },
    use_fl:         { coreModule: 'fl', primaryUsageOf: 'fl', zh: '文件占用解锁查询', en: 'File Locksmith Inspect' },
    use_sp:         { coreModule: 'sp', primaryUsageOf: 'sp', zh: '聚光灯与鼠标特效触发', en: 'Spotlight & Mouse FX Trigger' },
    use_kc:         { coreModule: 'kc', primaryUsageOf: 'kc', zh: '屏幕按键回显触发', en: 'Keycast OSD Trigger' },
    use_rb:         { coreModule: 'rb', primaryUsageOf: 'rb', zh: '远程协助增强生效', en: 'Remote Boost Activation' },
    use_inpaint:    { coreModule: 'cap', primaryUsageOf: undefined, zh: 'AI 无痕擦除 (MI-GAN)', en: 'AI Inpaint Eraser (MI-GAN)' },
    use_cap_beauty: { coreModule: 'cap', primaryUsageOf: undefined, zh: '截图美化外壳导出', en: 'Screenshot Beauty Frame' },
    use_pin_live:   { coreModule: 'cap', primaryUsageOf: undefined, zh: '贴图原位实况选字', en: 'Pin Live Text Selection' },
    use_ev_ipc:     { coreModule: 'sch', primaryUsageOf: undefined, zh: 'Everything 1.4 外部协议桥接', en: 'Everything 1.4 External IPC Bridge' },
    use_superpanel: { coreModule: undefined, primaryUsageOf: undefined, zh: '上下文超级面板呼出', en: 'Context Super Panel' },
    use_backup:     { coreModule: undefined, primaryUsageOf: undefined, zh: '云端/本地配置自动备份', en: 'Auto Config Backup' },
  };
  assert.equal(Object.keys(v6Expected).length, 19);

  for (const [code, spec] of Object.entries(v6Expected)) {
    const meta = MODULE_CATALOG[code];
    assert.ok(meta, `Missing MODULE_CATALOG entry for ${code}`);
    assert.equal(meta.since, 6);
    assert.equal(meta.kind, 'usage');
    assert.equal(meta.parent, undefined, `Usage entry ${code} must not set parent`);
    assert.equal(meta.coreModule, spec.coreModule);
    assert.equal(meta.primaryUsageOf, spec.primaryUsageOf);
    assert.equal(meta.zh, spec.zh);
    assert.equal(meta.en, spec.en);
  }

  // Verify coreModule & primaryUsageOf retrofitted onto Wave 1 / Wave 2 usage entries
  assert.equal(MODULE_CATALOG.use_cap.coreModule, 'cap');
  assert.equal(MODULE_CATALOG.use_cap.primaryUsageOf, 'cap');
  for (const capSub of ['use_pin', 'use_scroll', 'use_collage', 'use_rec', 'use_draw', 'use_ocr', 'use_tr']) {
    assert.equal(MODULE_CATALOG[capSub].coreModule, 'cap', `${capSub} should map to coreModule cap`);
    assert.equal(MODULE_CATALOG[capSub].primaryUsageOf, undefined);
  }
  assert.equal(MODULE_CATALOG.use_sch_ft.coreModule, 'sch');
  assert.equal(MODULE_CATALOG.use_sch_pin.coreModule, 'sch');
  assert.equal(MODULE_CATALOG.use_pq.coreModule, 'clp');
  assert.equal(MODULE_CATALOG.use_clp_trash.coreModule, 'clp');
  assert.equal(MODULE_CATALOG.use_hc.coreModule, 'gst');

  // Verify exactly 8 wm_* entries carry parent='wm' and zero usage entries carry parent
  const wmSubCodes = Object.entries(MODULE_CATALOG).filter(([, m]) => m.parent === 'wm').map(([k]) => k);
  assert.equal(wmSubCodes.length, 8);
  for (const [code, meta] of Object.entries(MODULE_CATALOG)) {
    if (meta.kind === 'usage') {
      assert.equal(meta.parent, undefined, `Usage code ${code} must never mix into wm parent group`);
    }
  }

  const now = new Date('2026-12-22T08:00:00Z');

  // 1. Regular monthly c=6 report accepts all 59 catalog entries without truncation
  const allCodes = Object.keys(MODULE_CATALOG);
  const fullKeys = extractModIncrements(
    new URLSearchParams(`f=${allCodes.join(',')},bogus_v6&ocr=winml_gpu&idx=gt2m&c=6`),
    now
  );
  assert.ok(fullKeys.includes('mod_sample:2026-12'));
  assert.ok(fullKeys.includes('mod_cat:2026-12:6'));
  assert.equal(fullKeys.includes('mod:2026-12:bogus_v6'), false);
  for (const code of allCodes) {
    assert.ok(fullKeys.includes(`mod:2026-12:${code}`), `Expected mod bucket for ${code}`);
  }

  // 2. Legacy c=5 declaration drops since=6 entries to preserve strict denominator alignment
  const legacyC5Keys = extractModIncrements(
    new URLSearchParams('f=cap,use_cap,use_pin,use_sch,use_inpaint,use_backup&ocr=none&idx=off&c=5'),
    now
  );
  assert.ok(legacyC5Keys.includes('mod:2026-12:cap'));
  assert.ok(legacyC5Keys.includes('mod:2026-12:use_cap'));
  assert.ok(legacyC5Keys.includes('mod:2026-12:use_pin'));
  assert.equal(legacyC5Keys.includes('mod:2026-12:use_sch'), false);
  assert.equal(legacyC5Keys.includes('mod:2026-12:use_inpaint'), false);
  assert.equal(legacyC5Keys.includes('mod:2026-12:use_backup'), false);

  // 3. Same-month catalog upgrade delta (c=6&cu=1) increments ONLY mod_cat:6 and since===6 items
  const deltaKeys = extractModIncrements(
    new URLSearchParams('f=cap,wm_sz,td,use_cap,use_pin,use_sch,use_clp,use_inpaint,use_cap_beauty,use_pin_live,use_ev_ipc,use_superpanel,use_backup,use_sch&ocr=winml_gpu&idx=500k_2m&c=6&cu=1'),
    now
  );
  assert.deepEqual(deltaKeys, [
    'mod_cat:2026-12:6',
    'mod:2026-12:use_sch',
    'mod:2026-12:use_clp',
    'mod:2026-12:use_inpaint',
    'mod:2026-12:use_cap_beauty',
    'mod:2026-12:use_pin_live',
    'mod:2026-12:use_ev_ipc',
    'mod:2026-12:use_superpanel',
    'mod:2026-12:use_backup',
  ]);

  // 4. Aggregation exposes coreModule/primaryUsageOf on moduleMeta & insights.modules and isolates c>=4/c>=5/c>=6 denominators
  const stats = aggregateStatsRows([
    { bucket_key: 'mod_sample:2026-12', count: 120 },
    { bucket_key: 'mod_cat:2026-12:3', count: 40 },
    { bucket_key: 'mod_cat:2026-12:4', count: 30 },
    { bucket_key: 'mod_cat:2026-12:5', count: 25 },
    { bucket_key: 'mod_cat:2026-12:6', count: 25 },
    { bucket_key: 'mod:2026-12:cap', count: 108 },
    { bucket_key: 'mod:2026-12:wm_sz', count: 40 },
    { bucket_key: 'mod:2026-12:use_cap', count: 64 },
    { bucket_key: 'mod:2026-12:use_pin', count: 30 },
    { bucket_key: 'mod:2026-12:use_sch', count: 20 },
    { bucket_key: 'mod:2026-12:use_inpaint', count: 5 },
    { bucket_key: 'mod:2026-12:use_backup', count: 10 },
  ], now);

  const useCapRow = stats.insights.modules.find((m) => m.label === 'use_cap');
  const usePinRow = stats.insights.modules.find((m) => m.label === 'use_pin');
  const useSchRow = stats.insights.modules.find((m) => m.label === 'use_sch');
  const useInpaintRow = stats.insights.modules.find((m) => m.label === 'use_inpaint');
  const useBackupRow = stats.insights.modules.find((m) => m.label === 'use_backup');

  // c>=4 = 30+25+25 = 80, c>=5 = 25+25 = 50, c>=6 = 25
  assert.equal(useCapRow.eligibleSamples, 80);
  assert.equal(useCapRow.coreModule, 'cap');
  assert.equal(useCapRow.primaryUsageOf, 'cap');
  assert.equal(usePinRow.eligibleSamples, 50);
  assert.equal(usePinRow.coreModule, 'cap');
  assert.equal(usePinRow.primaryUsageOf, null);
  assert.equal(useSchRow.eligibleSamples, 25);
  assert.equal(useSchRow.coreModule, 'sch');
  assert.equal(useSchRow.primaryUsageOf, 'sch');
  assert.equal(useSchRow.parent, null);
  assert.equal(useInpaintRow.eligibleSamples, 25);
  assert.equal(useInpaintRow.coreModule, 'cap');
  assert.equal(useInpaintRow.primaryUsageOf, null);
  assert.equal(useBackupRow.eligibleSamples, 25);
  assert.equal(useBackupRow.coreModule, null);
  assert.equal(useBackupRow.primaryUsageOf, null);

  assert.equal(stats.moduleMeta.use_sch.coreModule, 'sch');
  assert.equal(stats.moduleMeta.use_sch.primaryUsageOf, 'sch');
  assert.equal(stats.moduleMeta.use_sch.eligibleSamples, 25);
  assert.equal(stats.moduleMeta.use_ev_ipc.coreModule, 'sch');
  assert.equal(stats.moduleMeta.use_ev_ipc.primaryUsageOf, null);
  assert.equal(stats.moduleMeta.cap.coreModule, null);
  assert.equal(stats.moduleMeta.cap.primaryUsageOf, null);

  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('c>=4 基数: 80 台'));
  assert.ok(html.includes('c>=5 基数: 50 台'));
  assert.ok(html.includes('c>=6 基数: 25 台'));
  assert.ok(html.includes('20/25 (80.0%)'));
  assert.ok(html.includes('5/25 (20.0%)'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('Slot 4 v2 (/v1/pref) supports 8 whitelisted dimensions (sh 3-state, cp 5-state, cg, mat) while preserving 6-param compatibility', async () => {
  const now = new Date('2026-12-22T09:00:00Z');

  // 1. Full 8-param payload with new enum values (sh=recent, cp=ocr/translate, cg=fine, mat=acrylic)
  const keys8 = extractPrefIncrements(
    new URLSearchParams('sh=recent&cp=translate&cg=fine&sw=1&tm=byok&sm=stop&mat=acrylic&rg=jp&v=1.7.15&f=use_sch'),
    now
  );
  assert.deepEqual(keys8, [
    'pref_sample:2026-12',
    'pref_sh:2026-12:recent',
    'pref_cp:2026-12:translate',
    'pref_cg:2026-12:fine',
    'pref_sw:2026-12:1',
    'pref_tm:2026-12:byok',
    'pref_sm:2026-12:stop',
    'pref_mat:2026-12:acrylic',
    'pref_rg:2026-12:jp',
  ]);

  // 2. Verify every individual allowed state of sh (3), cp (5), cg (3), mat (3)
  for (const sh of ['files', 'launcher', 'recent']) {
    assert.deepEqual(extractPrefIncrements(new URLSearchParams(`sh=${sh}`), now), ['pref_sample:2026-12', `pref_sh:2026-12:${sh}`]);
  }
  for (const cp of ['toolbar', 'pin', 'copy', 'ocr', 'translate']) {
    assert.deepEqual(extractPrefIncrements(new URLSearchParams(`cp=${cp}`), now), ['pref_sample:2026-12', `pref_cp:2026-12:${cp}`]);
  }
  for (const cg of ['std', 'fine', 'off']) {
    assert.deepEqual(extractPrefIncrements(new URLSearchParams(`cg=${cg}`), now), ['pref_sample:2026-12', `pref_cg:2026-12:${cg}`]);
  }
  for (const mat of ['mica', 'acrylic', 'solid']) {
    assert.deepEqual(extractPrefIncrements(new URLSearchParams(`mat=${mat}`), now), ['pref_sample:2026-12', `pref_mat:2026-12:${mat}`]);
  }

  // 3. Invalid cg/mat values rejected cleanly without poisoning valid sibling keys
  assert.deepEqual(extractPrefIncrements(new URLSearchParams('cg=ultra&mat=glass'), now), []);
  assert.deepEqual(
    extractPrefIncrements(new URLSearchParams('sh=recent&cp=ocr&cg=ultra&mat=mica'), now),
    ['pref_sample:2026-12', 'pref_sh:2026-12:recent', 'pref_cp:2026-12:ocr', 'pref_mat:2026-12:mica']
  );

  // 4. End-to-end /v1/pref writes all 8 dimensions and /v1/public-stats exposes captureGranularity & surfaceMaterial
  const curMonth = getUtcCalendarBuckets(new Date()).month;
  const mockDb = {
    prepare(sql) {
      return {
        async all() {
          return {
            results: [
              { bucket_key: `pref_sample:${curMonth}`, count: 50 },
              { bucket_key: `pref_sh:${curMonth}:recent`, count: 12 },
              { bucket_key: `pref_cp:${curMonth}:ocr`, count: 9 },
              { bucket_key: `pref_cp:${curMonth}:translate`, count: 6 },
              { bucket_key: `pref_cg:${curMonth}:std`, count: 28 },
              { bucket_key: `pref_cg:${curMonth}:fine`, count: 16 },
              { bucket_key: `pref_cg:${curMonth}:off`, count: 6 },
              { bucket_key: `pref_mat:${curMonth}:mica`, count: 31 },
              { bucket_key: `pref_mat:${curMonth}:acrylic`, count: 11 },
              { bucket_key: `pref_mat:${curMonth}:solid`, count: 8 },
            ],
          };
        },
        bind() {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return { payload: JSON.stringify({ tag_name: 'v1.7.15' }) };
              }
              return null;
            },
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
  const data = await resp.json();
  assert.deepEqual(data.insights.pref.captureGranularity, [
    { label: 'std', count: 28 },
    { label: 'fine', count: 16 },
    { label: 'off', count: 6 },
  ]);
  assert.deepEqual(data.insights.pref.surfaceMaterial, [
    { label: 'mica', count: 31 },
    { label: 'acrylic', count: 11 },
    { label: 'solid', count: 8 },
  ]);

  const html = renderDashboardHtml(data);
  assert.ok(html.includes('最近使用与历史 (recent)'));
  assert.ok(html.includes('直接 OCR 识字 (ocr)'));
  assert.ok(html.includes('直接截屏翻译 (translate)'));
  assert.ok(html.includes('标准窗口识别 (std)'));
  assert.ok(html.includes('Mica 云母材质 (mica)'));
  assert.equal(html.includes('NaN'), false);
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('aggregateStatsRows exposes 12-week ISO weeklySeries, dauDayBeforeYesterday, wauTwoWeeksAgo, and handles 53-week ISO year boundary', () => {
  // 2027-01-04 (Monday) -> 2027-W01; previous week -> 2026-W53; two weeks ago -> 2026-W52
  const boundaryNow = new Date('2027-01-04T10:00:00Z');
  const rows = [
    { bucket_key: 'dau:2027-01-04', count: 150 },
    { bucket_key: 'dau:2027-01-03', count: 140 },
    { bucket_key: 'dau:2027-01-02', count: 125 },
    { bucket_key: 'wau:2027-W01', count: 520 },
    { bucket_key: 'wau:2026-W53', count: 480 },
    { bucket_key: 'wau:2026-W52', count: 410 },
    { bucket_key: 'wau:2026-W43', count: 210 },
  ];

  const stats = aggregateStatsRows(rows, boundaryNow);
  assert.equal(stats.currentBuckets.day, '2027-01-04');
  assert.equal(stats.currentBuckets.week, '2027-W01');
  assert.equal(stats.previousBuckets.day, '2027-01-03');
  assert.equal(stats.previousBuckets.dayBeforeYesterday, '2027-01-02');
  assert.equal(stats.previousBuckets.week, '2026-W53');
  assert.equal(stats.previousBuckets.twoWeeksAgoWeek, '2026-W52');

  assert.equal(stats.summary.dauToday, 150);
  assert.equal(stats.summary.dauYesterday, 140);
  assert.equal(stats.summary.dauDayBeforeYesterday, 125);
  assert.equal(stats.summary.wauThisWeek, 520);
  assert.equal(stats.summary.wauLastWeek, 480);
  assert.equal(stats.summary.wauTwoWeeksAgo, 410);

  assert.equal(Array.isArray(stats.weeklySeries), true);
  assert.equal(stats.weeklySeries.length, 12);
  // All 12 ISO weeks must be strictly distinct and chronologically ascending ending at 2027-W01
  const weekLabels = stats.weeklySeries.map((item) => item.week);
  assert.equal(new Set(weekLabels).size, 12);
  assert.deepEqual(weekLabels.slice(-3), ['2026-W52', '2026-W53', '2027-W01']);
  assert.equal(weekLabels[0], '2026-W43');
  assert.equal(stats.weeklySeries[0].count, 210);
  assert.equal(stats.weeklySeries[9].count, 410);
  assert.equal(stats.weeklySeries[10].count, 480);
  assert.equal(stats.weeklySeries[11].count, 520);

  const html = renderDashboardHtml(stats);
  assert.ok(html.includes('近 12 周 WAU 趋势'));
  assert.ok(html.includes('前日: 125'));
  assert.ok(html.includes('上上周: 410'));
  assert.equal(/\p{Extended_Pictographic}/u.test(html), false);
});

test('short clip media magic bytes, animated WebP detection, and RFC 9110 Range parser enforce strict security contracts', () => {
  assert.equal(FEEDBACK_MAX_BODY_BYTES, 12 * 1024 * 1024);
  assert.equal(FEEDBACK_MAX_SINGLE_IMAGE_BYTES, 5 * 1024 * 1024);
  assert.equal(FEEDBACK_MAX_TOTAL_MEDIA_BYTES, 8 * 1024 * 1024);
  assert.equal(FEEDBACK_MAX_CLIPS, 1);

  // GIF87a & GIF89a
  assert.equal(matchesMediaMagicBytes('image/gif', new TextEncoder().encode('GIF89a\x01\x00\x01\x00')), true);
  assert.equal(matchesMediaMagicBytes('image/gif', new TextEncoder().encode('GIF87a\x01\x00\x01\x00')), true);
  assert.equal(matchesMediaMagicBytes('image/gif', new TextEncoder().encode('GIF99a\x01\x00\x01\x00')), false);

  // MP4 ISO BMFF ftyp box
  const validMp4 = new Uint8Array([
    0x00, 0x00, 0x00, 0x14, // box size = 20
    0x66, 0x74, 0x79, 0x70, // "ftyp"
    0x69, 0x73, 0x6F, 0x6D, // "isom"
    0x00, 0x00, 0x02, 0x00,
    0x69, 0x73, 0x6F, 0x6D,
  ]);
  assert.equal(matchesMediaMagicBytes('video/mp4', validMp4), true);
  assert.equal(matchesMediaMagicBytes('video/mp4', new TextEncoder().encode('<html>not mp4</html>')), false);
  // Box size claiming larger than buffer must fail
  const forgedMp4 = new Uint8Array(validMp4);
  forgedMp4[3] = 0xFF;
  assert.equal(matchesMediaMagicBytes('video/mp4', forgedMp4), false);

  // WebM EBML header
  assert.equal(matchesMediaMagicBytes('video/webm', new Uint8Array([0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x00])), true);
  assert.equal(matchesMediaMagicBytes('video/webm', new Uint8Array([0x00, 0x45, 0xDF, 0xA3, 0x01, 0x00])), false);

  // Animated WebP (VP8X animation bit 0x02)
  const animWebp = new Uint8Array(32);
  animWebp.set([0x52, 0x49, 0x46, 0x46, 0x18, 0, 0, 0, 0x57, 0x45, 0x42, 0x50], 0);
  animWebp.set([0x56, 0x50, 0x38, 0x58, 0x0A, 0, 0, 0, 0x02], 12);
  assert.equal(isAnimatedWebpBytes(animWebp), true);
  const staticWebp = new Uint8Array(animWebp);
  staticWebp[20] = 0x00;
  assert.equal(isAnimatedWebpBytes(staticWebp), false);

  // Single byte Range parsing
  assert.deepEqual(parseSingleByteRange('', 100), { mode: 'none' });
  assert.deepEqual(parseSingleByteRange('bytes=0-9', 100), { mode: 'partial', start: 0, end: 9 });
  assert.deepEqual(parseSingleByteRange('bytes=90-', 100), { mode: 'partial', start: 90, end: 99 });
  assert.deepEqual(parseSingleByteRange('bytes=-16', 100), { mode: 'partial', start: 84, end: 99 });
  assert.deepEqual(parseSingleByteRange('bytes=0-9999', 100), { mode: 'partial', start: 0, end: 99 });
  assert.deepEqual(parseSingleByteRange('bytes=100-120', 100), { mode: 'unsatisfiable' });
  assert.deepEqual(parseSingleByteRange('bytes=20-10', 100), { mode: 'unsatisfiable' });
  assert.deepEqual(parseSingleByteRange('bytes=0-1,4-5', 100), { mode: 'ignore' });
});

test('POST /v1/feedback supports 5 static images + 1 GIF/MP4 clip, inline GIF Markdown, MP4 watch page, and HTTP Range 206/416', async () => {
  const db = createFeedbackMockD1();
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };
  const nowSec = Math.floor(Date.now() / 1000);

  const gifBytes = new Uint8Array([
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00,
    0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x2C, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3B,
  ]);
  const gifDataUri = `data:image/gif;base64,${Buffer.from(gifBytes).toString('base64')}`;

  // Valid 256-byte ISO BMFF MP4 container: ftyp (24B) + moov (32B) + mdat (200B)
  const mp4Bytes = new Uint8Array(256);
  mp4Bytes.set([
    0x00, 0x00, 0x00, 0x18,
    0x66, 0x74, 0x79, 0x70, // "ftyp" (24B)
    0x69, 0x73, 0x6F, 0x6D,
    0x00, 0x00, 0x02, 0x00,
    0x69, 0x73, 0x6F, 0x6D,
    0x61, 0x76, 0x63, 0x31,
  ], 0);
  mp4Bytes.set([
    0x00, 0x00, 0x00, 0x20,
    0x6D, 0x6F, 0x6F, 0x76, // "moov" (32B)
  ], 24);
  for (let i = 32; i < 56; i++) {
    mp4Bytes[i] = i & 0x7F;
  }
  mp4Bytes.set([
    0x00, 0x00, 0x00, 0xC8,
    0x6D, 0x64, 0x61, 0x74, // "mdat" (200B)
  ], 56);
  for (let i = 64; i < mp4Bytes.length; i++) {
    mp4Bytes[i] = i & 0xFF;
  }
  const mp4DataUri = `data:video/mp4;base64,${Buffer.from(mp4Bytes).toString('base64')}`;

  // 1. Reject 2 clips in one submission -> 400 too_many_clips
  const chTwo = `t3k-${nowSec - 5}`;
  const ncTwo = await solvePow(chTwo, 4);
  const twoClipResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-tools3000-pow-challenge': chTwo,
        'x-tools3000-pow-nonce': ncTwo,
      },
      body: JSON.stringify({
        type: 'bug',
        title: 'Two clips rejected',
        attachments: [
          { name: 'a.gif', kind: 'clip', dataUri: gifDataUri },
          { name: 'b.mp4', kind: 'clip', dataUri: mp4DataUri },
        ],
      }),
    }),
    { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
    ctx
  );
  assert.equal(twoClipResp.status, 400);
  assert.deepEqual(await twoClipResp.json(), { ok: false, error: 'too_many_clips' });

  // 2. Submit 5 static PNGs + 1 GIF clip via attachments[] -> GitHub Issue embeds GIF inline with ![clip](...)
  const capturedBodies = [];
  const origFetch = globalThis.fetch;
  try {
    let issueSeq = 500;
    globalThis.fetch = async (_url, init) => {
      capturedBodies.push(JSON.parse(String(init?.body || '{}')).body || '');
      issueSeq += 1;
      return new Response(JSON.stringify({
        number: issueSeq,
        html_url: `https://github.com/yuan278501381/Tools3000/issues/${issueSeq}`,
      }), { status: 201, headers: { 'content-type': 'application/json' } });
    };

    const chGif = `t3k-${nowSec - 3}`;
    const ncGif = await solvePow(chGif, 4);
    const gifResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': chGif,
          'x-tools3000-pow-nonce': ncGif,
        },
        body: JSON.stringify({
          type: 'bug',
          title: '5 screenshots plus 1 GIF repro clip',
          attachments: [
            { name: 's1.png', kind: 'image', dataUri: VALID_1X1_PNG_DATA_URI },
            { name: 's2.png', kind: 'image', dataUri: VALID_1X1_PNG_DATA_URI },
            { name: 's3.png', kind: 'image', dataUri: VALID_1X1_PNG_DATA_URI },
            { name: 's4.png', kind: 'image', dataUri: VALID_1X1_PNG_DATA_URI },
            { name: 's5.png', kind: 'image', dataUri: VALID_1X1_PNG_DATA_URI },
            { name: 'repro.gif', kind: 'clip', durationSec: 7.5, dataUri: gifDataUri },
          ],
        }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
      ctx
    );
    assert.equal(gifResp.status, 201);
    const gifJson = await gifResp.json();
    assert.equal(gifJson.attachedScreenshots, 5);
    assert.equal(gifJson.attachedClips, 1);

    const gifIssueMd = capturedBodies[0];
    assert.ok(gifIssueMd.includes('### Screenshots (5)'));
    assert.ok(gifIssueMd.includes('### Screen Recording / 复现短录屏'));
    assert.match(gifIssueMd, /!\[clip\]\(https:\/\/api\.tools3000\.org\/v1\/feedback\/asset\/[a-f0-9]{32}\)/);
    assert.ok(gifIssueMd.includes('7.5s'));
    assert.equal(/\p{Extended_Pictographic}/u.test(gifIssueMd), false);

    // 3. Submit MP4 clip via screenshots[] (backward-compatible carrier) -> Markdown links to /v1/feedback/watch/:id
    const chMp4 = `t3k-${nowSec - 1}`;
    const ncMp4 = await solvePow(chMp4, 4);
    const mp4Resp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback', {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          'x-tools3000-pow-challenge': chMp4,
          'x-tools3000-pow-nonce': ncMp4,
        },
        body: JSON.stringify({
          type: 'performance',
          title: 'Stutter repro video',
          screenshots: [
            { name: 'stutter_demo.mp4', kind: 'clip', durationSec: 11.2, dataUri: mp4DataUri },
          ],
        }),
      }),
      { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
      ctx
    );
    assert.equal(mp4Resp.status, 201);
    const mp4Json = await mp4Resp.json();
    assert.equal(mp4Json.attachedScreenshots, 0);
    assert.equal(mp4Json.attachedClips, 1);

    const mp4IssueMd = capturedBodies[1];
    assert.ok(mp4IssueMd.includes('### Screen Recording / 复现短录屏'));
    const watchMatch = mp4IssueMd.match(/https:\/\/api\.tools3000\.org\/v1\/feedback\/watch\/([a-f0-9]{32})/);
    assert.ok(watchMatch, 'MP4 clip must link to /v1/feedback/watch/:id');
    const mp4AssetId = watchMatch[1];
    assert.ok(mp4IssueMd.includes(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}?download=1`));
    assert.equal(/\p{Extended_Pictographic}/u.test(mp4IssueMd), false);

    // 4. Verify HTTP Range 206 Partial Content, suffix range, HEAD range, and 416 Range Not Satisfiable on /v1/feedback/asset/:id
    const fullMp4Resp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}`),
      { STATS_DB: db },
      ctx
    );
    assert.equal(fullMp4Resp.status, 200);
    assert.equal(fullMp4Resp.headers.get('accept-ranges'), 'bytes');
    assert.equal(fullMp4Resp.headers.get('content-type'), 'video/mp4');
    assert.equal(fullMp4Resp.headers.get('content-length'), '256');

    const rangeResp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}`, {
        headers: { Range: 'bytes=16-47' },
      }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(rangeResp.status, 206);
    assert.equal(rangeResp.headers.get('accept-ranges'), 'bytes');
    assert.equal(rangeResp.headers.get('content-range'), 'bytes 16-47/256');
    assert.equal(rangeResp.headers.get('content-length'), '32');
    const rangeBuf = new Uint8Array(await rangeResp.arrayBuffer());
    assert.deepEqual(rangeBuf, mp4Bytes.subarray(16, 48));

    const suffixRangeResp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}`, {
        headers: { Range: 'bytes=-16' },
      }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(suffixRangeResp.status, 206);
    assert.equal(suffixRangeResp.headers.get('content-range'), 'bytes 240-255/256');
    assert.deepEqual(new Uint8Array(await suffixRangeResp.arrayBuffer()), mp4Bytes.subarray(240, 256));

    const headRangeResp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}`, {
        method: 'HEAD',
        headers: { Range: 'bytes=0-31' },
      }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(headRangeResp.status, 206);
    assert.equal(headRangeResp.headers.get('content-length'), '32');
    assert.equal((await headRangeResp.arrayBuffer()).byteLength, 0);

    const oobRangeResp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}`, {
        headers: { Range: 'bytes=500-600' },
      }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(oobRangeResp.status, 416);
    assert.equal(oobRangeResp.headers.get('content-range'), 'bytes */256');

    const dlMp4Resp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/asset/${mp4AssetId}?download=1`),
      { STATS_DB: db },
      ctx
    );
    assert.equal(dlMp4Resp.status, 200);
    assert.match(dlMp4Resp.headers.get('content-disposition') || '', /^attachment; filename="tools3000_feedback_[a-f0-9]{12}\.mp4"$/);

    // 5. Verify zero-tracking isolated HTML5 watch page (/v1/feedback/watch/:id)
    const watchResp = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/watch/${mp4AssetId}`),
      { STATS_DB: db },
      ctx
    );
    assert.equal(watchResp.status, 200);
    assert.equal(watchResp.headers.get('content-type'), 'text/html; charset=utf-8');
    assert.equal(watchResp.headers.get('referrer-policy'), 'no-referrer');
    assert.equal(watchResp.headers.get('x-content-type-options'), 'nosniff');
    assert.equal(watchResp.headers.get('x-tools3000-zero-pii'), 'true');
    assert.ok((watchResp.headers.get('content-security-policy') || '').includes("media-src 'self'"));
    const watchHtml = await watchResp.text();
    assert.ok(watchHtml.includes(`<video controls playsinline preload="metadata" src="/v1/feedback/asset/${mp4AssetId}"></video>`));
    assert.ok(watchHtml.includes(`href="/v1/feedback/asset/${mp4AssetId}?download=1"`));
    assert.ok(watchHtml.includes('referrerpolicy="no-referrer"'));
    assert.ok(watchHtml.includes('prefers-color-scheme: dark'));
    assert.equal(/\p{Extended_Pictographic}/u.test(watchHtml), false);

    // Non-GET/HEAD -> 405; invalid id -> 404; expired asset -> 404
    const postWatch = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/watch/${mp4AssetId}`, { method: 'POST' }),
      { STATS_DB: db },
      ctx
    );
    assert.equal(postWatch.status, 405);
    const badWatch = await worker.fetch(
      new Request('https://api.tools3000.org/v1/feedback/watch/invalid-id'),
      { STATS_DB: db },
      ctx
    );
    assert.equal(badWatch.status, 404);
    db.tables.assets.get(mp4AssetId).expires_at = nowSec - 10;
    const expiredWatch = await worker.fetch(
      new Request(`https://api.tools3000.org/v1/feedback/watch/${mp4AssetId}`),
      { STATS_DB: db },
      ctx
    );
    assert.equal(expiredWatch.status, 404);
  } finally {
    globalThis.fetch = origFetch;
  }

  await Promise.all(pending);
});

test('/v1/stats and /stats dashboard render releasePolicy (stable, rollout, beta) and prerelease versions without emojis, while /v1/public-stats stays zero-PII', async () => {
  const curDay = getUtcCalendarBuckets(new Date()).day;
  const curMonth = getUtcCalendarBuckets(new Date()).month;
  const nowSec = Math.floor(Date.now() / 1000);

  const releaseStore = new Map([
    [
      'latest_release_v1',
      {
        payload: JSON.stringify({ tag_name: 'v1.7.21', name: 'Tools3000 v1.7.21', assets: [] }),
        etag: '"e-stable"',
        updated_at: nowSec,
      },
    ],
    [
      'rollout_policy_v1',
      {
        payload: JSON.stringify({
          _kind: 'rollout_policy_v1',
          targetTag: 'v1.8.0',
          percent: 15,
          halted: true,
          haltReason: 'Paused for DPI check',
          updatedAtUnix: nowSec,
          release: {
            tag_name: 'v1.8.0',
            name: 'Tools3000 v1.8.0',
            assets: [
              {
                name: 'Tools3000-v1.8.0-Setup.exe',
                size: 18000000,
                browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0/Tools3000-v1.8.0-Setup.exe',
              },
            ],
          },
        }),
        etag: '',
        updated_at: nowSec,
      },
    ],
    [
      'beta_release_v1',
      {
        payload: JSON.stringify({
          _kind: 'beta_release_v1',
          targetTag: 'v1.8.0-beta.1',
          halted: false,
          haltReason: '',
          updatedAtUnix: nowSec,
          release: {
            tag_name: 'v1.8.0-beta.1',
            name: 'Tools3000 v1.8.0-beta.1',
            prerelease: true,
            assets: [
              {
                name: 'Tools3000-v1.8.0-beta.1-Setup.exe',
                size: 18000000,
                browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe',
              },
            ],
          },
        }),
        etag: '',
        updated_at: nowSec,
      },
    ],
  ]);

  const mockDb = {
    prepare(sql) {
      return {
        async all() {
          return {
            results: [
              { bucket_key: `dau:${curDay}`, count: 80 },
              { bucket_key: `ver_day:${curDay}:1.7.21`, count: 65 },
              { bucket_key: `ver_day:${curDay}:1.8.0-beta.1`, count: 15 },
              { bucket_key: `mau:${curMonth}`, count: 200 },
              { bucket_key: `ver:${curMonth}:1.7.21`, count: 180 },
              { bucket_key: `ver:${curMonth}:1.8.0-beta.1`, count: 20 },
            ],
          };
        },
        bind(...args) {
          return {
            async first() {
              if (sql.includes('FROM release_cache')) {
                return releaseStore.get(String(args[0])) || null;
              }
              return null;
            },
          };
        },
      };
    },
  };

  const env = { STATS_DB: mockDb, STATS_TOKEN: 'stats-secret' };
  const ctx = { waitUntil() {} };

  const statsJsonResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/stats', { headers: { Authorization: 'Bearer stats-secret' } }),
    env,
    ctx
  );
  assert.equal(statsJsonResp.status, 200);
  const statsJson = await statsJsonResp.json();
  assert.equal(statsJson.releasePolicy.stableTag, 'v1.7.21');
  assert.equal(statsJson.releasePolicy.rollout.targetTag, 'v1.8.0');
  assert.equal(statsJson.releasePolicy.rollout.percent, 15);
  assert.equal(statsJson.releasePolicy.rollout.halted, true);
  assert.equal(statsJson.releasePolicy.rollout.haltReason, 'Paused for DPI check');
  assert.equal(statsJson.releasePolicy.beta.targetTag, 'v1.8.0-beta.1');
  assert.equal(statsJson.releasePolicy.beta.halted, false);
  assert.ok(statsJson.breakdowns.versionToday.some((v) => v.label === '1.8.0-beta.1' && v.count === 15));

  const dashResp = await worker.fetch(
    new Request('https://api.tools3000.org/stats?token=stats-secret'),
    env,
    ctx
  );
  assert.equal(dashResp.status, 200);
  const dashHtml = await dashResp.text();
  assert.ok(dashHtml.includes('发布策略与灰度通道状态'));
  assert.ok(dashHtml.includes('v1.7.21'));
  assert.ok(dashHtml.includes('v1.8.0'));
  assert.ok(dashHtml.includes('15%'));
  assert.ok(dashHtml.includes('[WARN] HALTED'));
  assert.ok(dashHtml.includes('Paused for DPI check'));
  assert.ok(dashHtml.includes('v1.8.0-beta.1'));
  assert.ok(dashHtml.includes('1.8.0-beta.1'));
  assert.equal(/\p{Extended_Pictographic}/u.test(dashHtml), false);

  // /v1/public-stats remains clean zero-PII without exposing internal admin policy state
  const pubResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/public-stats'),
    env,
    ctx
  );
  assert.equal(pubResp.status, 200);
  const pubJson = await pubResp.json();
  assert.equal(pubJson.zeroPiiGuaranteed, true);
  assert.equal(pubJson.releasePolicy, undefined);
});

test('POST /v1/feedback auto-appends deduplicated "beta" label for prerelease environments and omits it for stable releases', async () => {
  const db = createFeedbackMockD1();
  const pending = [];
  const ctx = { waitUntil(p) { pending.push(p); } };
  const nowSec = Math.floor(Date.now() / 1000);

  const capturedLabels = [];
  const origFetch = globalThis.fetch;
  try {
    let seq = 700;
    globalThis.fetch = async (_url, init) => {
      const payload = JSON.parse(String(init?.body || '{}'));
      capturedLabels.push(payload.labels);
      seq += 1;
      return new Response(JSON.stringify({
        number: seq,
        html_url: `https://github.com/yuan278501381/Tools3000/issues/${seq}`,
      }), { status: 201, headers: { 'content-type': 'application/json' } });
    };

    const cases = [
      { title: 'Beta flag case', environment: { isPreRelease: true, appVersion: '1.8.0' }, expectBeta: true },
      { title: 'Beta channel case', environment: { updateChannel: 'beta', appVersion: '1.8.0' }, expectBeta: true },
      { title: 'Beta semver case', environment: { appVersion: '1.8.0-beta.1' }, expectBeta: true },
      { title: 'Stable release case', environment: { isPreRelease: false, updateChannel: 'stable', appVersion: '1.7.21' }, expectBeta: false },
    ];

    for (let i = 0; i < cases.length; i++) {
      const c = cases[i];
      const ch = `t3k-${nowSec - i}`;
      const nc = await solvePow(ch, 4);
      const resp = await worker.fetch(
        new Request('https://api.tools3000.org/v1/feedback', {
          method: 'POST',
          headers: {
            'content-type': 'application/json',
            'x-tools3000-pow-challenge': ch,
            'x-tools3000-pow-nonce': nc,
          },
          body: JSON.stringify({
            type: 'bug',
            title: c.title,
            description: 'Repro details',
            environment: c.environment,
          }),
        }),
        { STATS_DB: db, FEEDBACK_GITHUB_TOKEN: 'ghp_real_test_token' },
        ctx
      );
      assert.equal(resp.status, 201);
      const labels = capturedLabels[i];
      assert.equal(new Set(labels).size, labels.length, 'Labels must be deduplicated');
      if (c.expectBeta) {
        assert.deepEqual(labels, ['via-in-app', 'bug', 'beta']);
      } else {
        assert.deepEqual(labels, ['via-in-app', 'bug']);
      }
    }
  } finally {
    globalThis.fetch = origFetch;
  }
  await Promise.all(pending);
});

test('STATS_WRITE_ENABLED kill-switch skips D1 stat_counters writes across all 4 slots while /v1/latest still serves metadata', async () => {
  assert.equal(isStatsWriteEnabled({}), true);
  assert.equal(isStatsWriteEnabled({ STATS_WRITE_ENABLED: 'true' }), true);
  assert.equal(isStatsWriteEnabled({ STATS_WRITE_ENABLED: '1' }), true);
  assert.equal(isStatsWriteEnabled({ STATS_WRITE_ENABLED: 'false' }), false);
  assert.equal(isStatsWriteEnabled({ STATS_WRITE_ENABLED: 'FALSE' }), false);
  assert.equal(isStatsWriteEnabled({ STATS_WRITE_ENABLED: '0' }), false);
  assert.equal(isStatsWriteEnabled({ STATS_WRITE_ENABLED: false }), false);

  const cachedRelease = JSON.stringify({
    tag_name: 'v1.7.26',
    name: 'Tools3000 v1.7.26',
    html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26',
    body: 'Stable release',
    published_at: '2026-12-26T00:00:00Z',
    gateway: 'tools3000-api',
    assets: [],
  });
  const nowSec = Math.floor(Date.now() / 1000);
  const statWrites = [];
  const mockDb = {
    prepare(sql) {
      return {
        bind(...params) {
          return {
            _sql: sql,
            _params: params,
            async first() {
              if (sql.includes('FROM release_cache')) {
                return { payload: cachedRelease, etag: '"e26"', updated_at: nowSec };
              }
              return null;
            },
          };
        },
      };
    },
    async batch(stmts) {
      statWrites.push(...stmts);
    },
  };

  for (const disabledVal of ['false', '0']) {
    const pending = [];
    const ctx = { waitUntil(p) { pending.push(p); } };
    const env = { STATS_DB: mockDb, STATS_WRITE_ENABLED: disabledVal };

    const latestResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest?v=1.7.26&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1'),
      env,
      ctx
    );
    assert.equal(latestResp.status, 200);
    const latestJson = await latestResp.json();
    assert.equal(latestJson.tag_name, 'v1.7.26');

    const envResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/env?s=ssd&m=2&dpi=100&ram=16&th=dark&adm=0'),
      env,
      ctx
    );
    assert.equal(envResp.status, 200);

    const modResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/mod?f=cap,sch&ocr=winml_gpu&idx=lt500k&c=6'),
      env,
      ctx
    );
    assert.equal(modResp.status, 200);

    const prefResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/pref?sh=files&cp=toolbar&sw=0&tm=free&sm=trim&rg=cn'),
      env,
      ctx
    );
    assert.equal(prefResp.status, 200);

    await Promise.all(pending);
  }
  assert.equal(statWrites.length, 0);
});

test('extractStatMutations rejects high-entropy SemVer segment explosion and leading zeros', () => {
  const now = new Date('2026-12-26T00:00:00Z');
  for (const badVer of [
    '1.999.999',
    '1.100.0',
    '1.2.300',
    '1.2.3-beta.100',
    '01.2.3',
    '1.02.3',
    '1.2.03',
    '1.2.3-alpha.01',
    '1.2.3-' + 'a'.repeat(40),
  ]) {
    assert.deepEqual(
      extractStatMutations(
        new URLSearchParams(`v=${encodeURIComponent(badVer)}&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1`),
        now
      ),
      { increments: [], decrements: [] },
      `Expected rejection for ${badVer}`
    );
    assert.deepEqual(
      extractStatMutations(
        new URLSearchParams(`v=1.7.26&pv=${encodeURIComponent(badVer)}&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&vu=1`),
        now
      ),
      { increments: [], decrements: [] },
      `Expected rejection for pv=${badVer}`
    );
  }
});

test('POST /v1/feedback validates content-length, JSON, and payload structure BEFORE touching D1 (0 D1 writes on invalid inputs)', async () => {
  let d1Touches = 0;
  const trackingDb = {
    prepare() {
      d1Touches += 1;
      return {
        bind() {
          return {
            async run() { d1Touches += 1; return { meta: { changes: 1 } }; },
            async first() { d1Touches += 1; return null; },
            async all() { d1Touches += 1; return { results: [] }; },
          };
        },
      };
    },
    async batch() {
      d1Touches += 1;
      return [];
    },
  };

  const nowSec = Math.floor(Date.now() / 1000);
  const env = { STATS_DB: trackingDb, FEEDBACK_GITHUB_TOKEN: 'ghp_test_token' };
  const ctx = { waitUntil() {} };

  // 1. Invalid JSON with valid PoW -> 400 invalid_json, 0 D1 writes/reads
  const ch1 = `t3k-${nowSec}`;
  const nc1 = await solvePow(ch1, 4);
  const badJsonResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-tools3000-pow-challenge': ch1,
        'x-tools3000-pow-nonce': nc1,
      },
      body: '{not-valid-json',
    }),
    env,
    ctx
  );
  assert.equal(badJsonResp.status, 400);
  assert.deepEqual(await badJsonResp.json(), { ok: false, error: 'invalid_json' });
  assert.equal(d1Touches, 0);

  // 2. Invalid payload structure (bad type / missing title / forged image magic) with valid PoW -> 400, 0 D1 writes/reads
  const ch2 = `t3k-${nowSec - 1}`;
  const nc2 = await solvePow(ch2, 4);
  const badTypeResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-tools3000-pow-challenge': ch2,
        'x-tools3000-pow-nonce': nc2,
      },
      body: JSON.stringify({ type: 'invalid_kind', title: 'hi' }),
    }),
    env,
    ctx
  );
  assert.equal(badTypeResp.status, 400);
  assert.deepEqual(await badTypeResp.json(), { ok: false, error: 'invalid_type' });
  assert.equal(d1Touches, 0);

  const ch3 = `t3k-${nowSec - 2}`;
  const nc3 = await solvePow(ch3, 4);
  const forgedImgResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-tools3000-pow-challenge': ch3,
        'x-tools3000-pow-nonce': nc3,
      },
      body: JSON.stringify({
        type: 'bug',
        title: 'Forged png should cause zero D1 writes',
        screenshots: [{ name: 'bad.png', dataUri: `data:image/png;base64,${Buffer.from('plain text').toString('base64')}` }],
      }),
    }),
    env,
    ctx
  );
  assert.equal(forgedImgResp.status, 400);
  assert.deepEqual(await forgedImgResp.json(), { ok: false, error: 'invalid_screenshot_magic' });
  assert.equal(d1Touches, 0);

  // 3. Declared oversized Content-Length -> 413 payload_too_large, 0 D1 writes/reads
  const ch4 = `t3k-${nowSec - 3}`;
  const nc4 = await solvePow(ch4, 4);
  const bigHeaderResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/feedback', {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'content-length': String(FEEDBACK_MAX_BODY_BYTES + 1024),
        'x-tools3000-pow-challenge': ch4,
        'x-tools3000-pow-nonce': nc4,
      },
      body: '{}',
    }),
    env,
    ctx
  );
  assert.equal(bigHeaderResp.status, 413);
  assert.deepEqual(await bigHeaderResp.json(), { ok: false, error: 'payload_too_large' });
  assert.equal(d1Touches, 0);
});

test('GET /v1/feedback/status uses per-Issue caching, 60s negative cache for 404/410, and blocks fresh=1/no-cache bypass when ids.length > 5', async () => {
  let nowSec = 1_766_600_000;
  const cacheStore = new Map();
  const pendingWaitUntils = [];
  const flushWaitUntils = async () => {
    while (pendingWaitUntils.length > 0) {
      await Promise.all(pendingWaitUntils.splice(0));
    }
  };
  const ctx = {
    waitUntil(p) {
      pendingWaitUntils.push(Promise.resolve(p));
    },
  };

  const fetchedIds = [];
  const fakeFetch = async (url) => {
    const m = /\/issues\/(\d+)$/.exec(String(url));
    if (!m) return new Response('Not Found', { status: 404 });
    const id = Number(m[1]);
    fetchedIds.push(id);
    if (id === 4041) return new Response('Not Found', { status: 404 });
    if (id === 4101) return new Response('Gone', { status: 410 });
    return new Response(JSON.stringify({
      number: id,
      state: 'open',
      title: `Issue #${id}`,
      html_url: `https://github.com/yuan278501381/Tools3000/issues/${id}`,
      labels: [],
      comments: 0,
      updated_at: '2026-12-26T00:00:00Z',
    }), { status: 200, headers: { 'content-type': 'application/json' } });
  };

  const origCaches = globalThis.caches;
  globalThis.caches = {
    default: {
      async match(req) {
        const entry = cacheStore.get(req.url);
        if (!entry) return undefined;
        if (nowSec >= entry.expiresAt) {
          cacheStore.delete(req.url);
          return undefined;
        }
        return entry.response.clone();
      },
      async put(req, resp) {
        const cc = resp.headers.get('cache-control') || '';
        const m = /max-age=(\d+)/i.exec(cc);
        const maxAge = m ? Number.parseInt(m[1], 10) : 0;
        cacheStore.set(req.url, {
          response: resp.clone(),
          maxAge,
          expiresAt: nowSec + maxAge,
        });
      },
    },
  };

  try {
    // 1. Fetch 101 and 4041 -> 101 cached 300s, 4041 negative-cached 60s
    const r1 = new Request('https://api.tools3000.org/v1/feedback/status?ids=101,4041');
    const resp1 = await handleFeedbackStatusGet(r1, new URL(r1.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.equal(resp1.status, 200);
    assert.deepEqual(Object.keys((await resp1.json()).items), ['101']);
    assert.deepEqual(fetchedIds.sort((a, b) => a - b), [101, 4041]);
    assert.equal(cacheStore.get('https://api.tools3000.org/__internal/feedback-issue-v1/101')?.maxAge, FEEDBACK_STATUS_CACHE_TTL_SEC);
    assert.equal(cacheStore.get('https://api.tools3000.org/__internal/feedback-issue-v1/4041')?.maxAge, FEEDBACK_STATUS_NEGATIVE_CACHE_TTL_SEC);

    // 2. Requesting ids=101,102,4041,4101 only fetches missed IDs [102, 4101] (101 & 4041 served from per-Issue cache!)
    fetchedIds.length = 0;
    const r2 = new Request('https://api.tools3000.org/v1/feedback/status?ids=101,102,4041,4101');
    const resp2 = await handleFeedbackStatusGet(r2, new URL(r2.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.equal(resp2.status, 200);
    const body2 = await resp2.json();
    assert.deepEqual(Object.keys(body2.items).sort(), ['101', '102']);
    assert.deepEqual(fetchedIds.sort((a, b) => a - b), [102, 4101]);
    assert.equal(cacheStore.get('https://api.tools3000.org/__internal/feedback-issue-v1/4101')?.maxAge, FEEDBACK_STATUS_NEGATIVE_CACHE_TTL_SEC);

    // 3. Re-querying 4041 and 4101 within 60s hits negative cache with 0 upstream calls
    fetchedIds.length = 0;
    nowSec += 30;
    const r3 = new Request('https://api.tools3000.org/v1/feedback/status?ids=4041,4101');
    const resp3 = await handleFeedbackStatusGet(r3, new URL(r3.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.equal(resp3.status, 200);
    assert.deepEqual((await resp3.json()).items, {});
    assert.deepEqual(fetchedIds, []);

    // 4. After 60s negative cache expires, 4041 is re-checked while 101 (300s TTL) stays cached
    nowSec += 35;
    fetchedIds.length = 0;
    const r4 = new Request('https://api.tools3000.org/v1/feedback/status?ids=101,4041');
    await handleFeedbackStatusGet(r4, new URL(r4.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.deepEqual(fetchedIds, [4041]);

    // 5. Populate issues 201..206 into main cache, then request ids=201,202,203,204,205,206 with ?fresh=1 or no-cache
    //    Because ids.length (6) > FEEDBACK_STATUS_MAX_FRESH_IDS (5), fresh bypass MUST be rejected and fall back to main cache!
    const rSeed = new Request('https://api.tools3000.org/v1/feedback/status?ids=201,202,203,204,205,206');
    await handleFeedbackStatusGet(rSeed, new URL(rSeed.url), {}, ctx, fakeFetch);
    await flushWaitUntils();

    fetchedIds.length = 0;
    const rTooManyFresh = new Request('https://api.tools3000.org/v1/feedback/status?ids=201,202,203,204,205,206&fresh=1');
    const respTooManyFresh = await handleFeedbackStatusGet(rTooManyFresh, new URL(rTooManyFresh.url), {}, ctx, fakeFetch);
    await flushWaitUntils();
    assert.equal(respTooManyFresh.status, 200);
    const bodyTooManyFresh = await respTooManyFresh.json();
    assert.equal(bodyTooManyFresh.cacheTtlSeconds, FEEDBACK_STATUS_CACHE_TTL_SEC);
    assert.deepEqual(fetchedIds, []);
    assert.equal(cacheStore.has('https://api.tools3000.org/__internal/feedback-issue-fresh-v1/201'), false);

    const rTooManyNoCache = new Request('https://api.tools3000.org/v1/feedback/status?ids=201,202,203,204,205,206', {
      headers: { 'Cache-Control': 'no-cache' },
    });
    const respTooManyNoCache = await handleFeedbackStatusGet(rTooManyNoCache, new URL(rTooManyNoCache.url), {}, ctx, fakeFetch);
    assert.equal(respTooManyNoCache.status, 200);
    assert.equal((await respTooManyNoCache.json()).cacheTtlSeconds, FEEDBACK_STATUS_CACHE_TTL_SEC);
    assert.deepEqual(fetchedIds, []);
    assert.equal(FEEDBACK_STATUS_MAX_FRESH_IDS, 5);
  } finally {
    globalThis.caches = origCaches;
  }
});

test('Admin JSON and write endpoints strictly reject ?token= query param and accept only Authorization: Bearer', async () => {
  const mockDb = {
    prepare() {
      return {
        async all() { return { results: [] }; },
        bind() {
          return {
            async first() { return null; },
            async run() { return { success: true }; },
          };
        },
      };
    },
  };
  const env = { STATS_DB: mockDb, STATS_TOKEN: 'bearer-only-secret' };
  const ctx = { waitUntil() {} };

  // 1. POST /v1/admin/refresh-release?token=... -> 401
  const refreshQueryResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/refresh-release?token=bearer-only-secret', {
      method: 'POST',
    }),
    env,
    ctx
  );
  assert.equal(refreshQueryResp.status, 401);

  // 2. GET /v1/admin/rollout?token=... & POST /v1/admin/rollout?token=... -> 401
  const rolloutGetQueryResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/rollout?token=bearer-only-secret'),
    env,
    ctx
  );
  assert.equal(rolloutGetQueryResp.status, 401);

  const rolloutPostQueryResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/rollout?token=bearer-only-secret', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ action: 'clear' }),
    }),
    env,
    ctx
  );
  assert.equal(rolloutPostQueryResp.status, 401);

  // 3. GET /v1/stats?token=... -> 401 (Bearer-only for JSON API), while Bearer succeeds 200
  const statsJsonQueryResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/stats?token=bearer-only-secret'),
    env,
    ctx
  );
  assert.equal(statsJsonQueryResp.status, 401);

  const statsJsonBearerResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/stats', {
      headers: { Authorization: 'Bearer bearer-only-secret' },
    }),
    env,
    ctx
  );
  assert.equal(statsJsonBearerResp.status, 200);

  // 4. GET /v1/admin/rollout with Authorization: Bearer -> 200
  const rolloutGetBearerResp = await worker.fetch(
    new Request('https://api.tools3000.org/v1/admin/rollout', {
      headers: { Authorization: 'Bearer bearer-only-secret' },
    }),
    env,
    ctx
  );
  assert.equal(rolloutGetBearerResp.status, 200);
});
