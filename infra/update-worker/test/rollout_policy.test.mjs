import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import worker, {
  RELEASE_CACHE_KEY,
  BETA_RELEASE_CACHE_KEY,
  ROLLOUT_POLICY_CACHE_KEY,
  POLICY_EDGE_CACHE_TTL_SEC,
  ROLLOUT_POLICY_SCHEMA_VERSION,
  parsePlausibleSemVer,
  isPreReleaseSemVer,
  normalizeReleaseTag,
  isTrustedReleaseUrl,
  sanitizeReleasePayload,
  enrichReleaseAssetsWithMirror,
  validateReleaseAssetsComplete,
  parseTagFromReleaseRedirect,
  buildReleasePayloadFromChecksums,
  parseDownloadMirrorRequest,
  parseLatestRequestMode,
  getReleaseEdgeCacheUrl,
  getAllReleaseEdgeCacheUrls,
  extractStatMutations,
  shouldTagFeedbackAsBeta,
} from '../src/index.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function makeMockRelease(tag, { prerelease = false, draft = false, includeSig = true, includeSums = true, includeExe = true, body = 'Release highlights' } = {}) {
  const assets = [];
  if (includeExe) {
    assets.push({
      name: `Tools3000-${tag}-Setup.exe`,
      size: 19_000_000,
      browser_download_url: `https://github.com/yuan278501381/Tools3000/releases/download/${tag}/Tools3000-${tag}-Setup.exe`,
    });
    assets.push({
      name: `Tools3000-${tag}-win-x64-portable.zip`,
      size: 18_500_000,
      browser_download_url: `https://github.com/yuan278501381/Tools3000/releases/download/${tag}/Tools3000-${tag}-win-x64-portable.zip`,
    });
  }
  if (includeSums) {
    assets.push({
      name: 'SHA256SUMS.txt',
      size: 512,
      browser_download_url: `https://github.com/yuan278501381/Tools3000/releases/download/${tag}/SHA256SUMS.txt`,
    });
  }
  if (includeSig) {
    assets.push({
      name: 'SHA256SUMS.txt.sig',
      size: 128,
      browser_download_url: `https://github.com/yuan278501381/Tools3000/releases/download/${tag}/SHA256SUMS.txt.sig`,
    });
  }
  return {
    tag_name: tag,
    name: `Tools3000 ${tag}`,
    html_url: `https://github.com/yuan278501381/Tools3000/releases/tag/${tag}`,
    body,
    published_at: '2026-12-25T10:00:00Z',
    draft,
    prerelease,
    assets,
  };
}

function createReleaseCacheMockD1(initialEntries = []) {
  const releaseStore = new Map(initialEntries);
  const statCounters = new Map();

  function exec(sql, params) {
    const norm = sql.replace(/\s+/g, ' ').trim();
    if (norm.startsWith('SELECT payload, etag, updated_at FROM release_cache WHERE cache_key = ?1')) {
      return releaseStore.get(String(params[0])) || null;
    }
    if (norm.startsWith('SELECT payload, updated_at FROM release_cache WHERE cache_key = ?1')) {
      return releaseStore.get(String(params[0])) || null;
    }
    if (norm.startsWith('INSERT INTO release_cache')) {
      const [cacheKey, payload, etag, updatedAt] = params;
      releaseStore.set(String(cacheKey), {
        payload: String(payload),
        etag: String(etag || ''),
        updated_at: Number(updatedAt || 0),
      });
      return { success: true };
    }
    if (norm.startsWith('DELETE FROM release_cache WHERE cache_key = ?1')) {
      releaseStore.delete(String(params[0]));
      return { success: true };
    }
    if (norm.startsWith('INSERT INTO stat_counters')) {
      const key = String(params[0]);
      statCounters.set(key, (statCounters.get(key) || 0) + 1);
      return { success: true };
    }
    if (norm.startsWith('UPDATE stat_counters')) {
      const key = String(params[0]);
      if (statCounters.has(key)) {
        statCounters.set(key, Math.max(0, statCounters.get(key) - 1));
      }
      return { success: true };
    }
    if (norm.startsWith('SELECT bucket_key, count FROM stat_counters')) {
      const results = [...statCounters.entries()].map(([bucket_key, count]) => ({ bucket_key, count }));
      return { results };
    }
    throw new Error(`Unhandled SQL in rollout mock D1: ${norm}`);
  }

  return {
    releaseStore,
    statCounters,
    prepare(sql) {
      return {
        async all() {
          return exec(sql, []);
        },
        bind(...params) {
          return {
            _sql: sql,
            _params: params,
            async first() {
              return exec(sql, params);
            },
            async run() {
              return exec(sql, params);
            },
            async all() {
              return exec(sql, params);
            },
          };
        },
      };
    },
    async batch(stmts) {
      return stmts.map((s) => exec(s._sql, s._params));
    },
  };
}

function createMockEdgeCache() {
  const store = new Map();
  const deletedUrls = [];
  const putEntries = [];
  return {
    store,
    deletedUrls,
    putEntries,
    cachesObj: {
      default: {
        async match(req) {
          const hit = store.get(req.url);
          return hit ? hit.clone() : undefined;
        },
        async put(req, resp) {
          const cc = resp.headers.get('cache-control') || '';
          putEntries.push({ url: req.url, cacheControl: cc });
          store.set(req.url, resp.clone());
        },
        async delete(req) {
          deletedUrls.push(req.url);
          return store.delete(req.url);
        },
      },
    },
  };
}

test('rollout_policy.js statically guarantees Zero-PII and Zero-Emoji compliance', () => {
  const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'rollout_policy.js'), 'utf8');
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
    assert.equal(rx.test(src), false, `Forbidden privacy pattern matched in rollout_policy.js: ${rx}`);
  }
  assert.equal(/\p{Extended_Pictographic}/u.test(src), false, 'rollout_policy.js must contain zero Unicode Emoji');
});

test('SemVer prerelease whitelist, trusted URL validation, checksum builder, and Stat Slot 1 support alpha/beta/rc cleanly', () => {
  // 1. Valid stable & prerelease SemVer
  assert.equal(parsePlausibleSemVer('1.8.0'), '1.8.0');
  assert.equal(parsePlausibleSemVer('v1.8.0-beta.1'), '1.8.0-beta.1');
  assert.equal(parsePlausibleSemVer('V1.8.0-Alpha.12'), '1.8.0-alpha.12');
  assert.equal(parsePlausibleSemVer('2.0.0-rc.3'), '2.0.0-rc.3');
  assert.equal(normalizeReleaseTag('1.8.0-beta.1'), 'v1.8.0-beta.1');
  assert.equal(isPreReleaseSemVer('v1.8.0-beta.1'), true);
  assert.equal(isPreReleaseSemVer('v1.8.0'), false);

  // 2. Reject malformed or implausible SemVer strings
  for (const bad of [
    '',
    '1.8',
    '1.8.0-beta',
    '1.8.0-dev.1',
    '1.8.0-beta.1000',
    '1.8.0-beta.1+meta',
    '21.0.0-beta.1',
    '99.0.0',
    '01.8.0',
    '1.08.0',
    '1.8.0-beta.01',
    '../1.8.0-beta.1',
  ]) {
    assert.equal(parsePlausibleSemVer(bad), '', `Expected rejection for ${bad}`);
  }

  // 3. Trusted Release URL check supports prerelease tags on GitHub and dl.tools3000.org
  assert.equal(
    isTrustedReleaseUrl('https://github.com/yuan278501381/Tools3000/releases/download/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'),
    true
  );
  assert.equal(
    isTrustedReleaseUrl('https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0-beta.1'),
    true
  );
  assert.equal(
    isTrustedReleaseUrl('https://dl.tools3000.org/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'),
    true
  );
  assert.equal(isTrustedReleaseUrl('http://dl.tools3000.org/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'), false);
  assert.equal(isTrustedReleaseUrl('https://evil.example/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'), false);
  assert.equal(isTrustedReleaseUrl('https://github.com/other/Tools3000/releases/tag/v1.8.0-beta.1'), false);
  assert.equal(isTrustedReleaseUrl('https://dl.tools3000.org/releases/v1.8.0-beta.1/../evil.exe'), false);

  // 4. Redirect parser, checksum payload builder, mirror parser, and mirror enrichment handle prerelease tags
  assert.equal(
    parseTagFromReleaseRedirect('https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0-beta.1'),
    'v1.8.0-beta.1'
  );
  const builtBeta = buildReleasePayloadFromChecksums(
    'v1.8.0-beta.1',
    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Tools3000-v1.8.0-beta.1-Setup.exe\n',
    'yuan278501381',
    'Tools3000',
    'https://dl.tools3000.org'
  );
  assert.equal(builtBeta.tag_name, 'v1.8.0-beta.1');
  assert.equal(builtBeta.prerelease, true);
  assert.equal(builtBeta.gateway, 'tools3000-api');
  assert.equal(builtBeta.mirror_origin, 'https://dl.tools3000.org');
  const betaExe = builtBeta.assets.find((a) => a.name === 'Tools3000-v1.8.0-beta.1-Setup.exe');
  assert.equal(
    betaExe.mirror_download_url,
    'https://dl.tools3000.org/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'
  );
  assert.ok(parseDownloadMirrorRequest('/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'));

  const enriched = enrichReleaseAssetsWithMirror(
    makeMockRelease('v1.8.0-rc.1', { prerelease: true }),
    'yuan278501381',
    'Tools3000',
    'https://dl.tools3000.org'
  );
  assert.equal(enriched.gateway, 'tools3000-api');
  assert.equal(enriched.prerelease, true);
  assert.equal(enriched.mirror_origin, 'https://dl.tools3000.org');
  assert.equal(validateReleaseAssetsComplete(enriched).ok, true);

  // 5. Slot 1 stat counters accept prerelease v and pv with zero cross-dimension keys
  const now = new Date('2026-12-25T12:00:00Z');
  const betaDaily = extractStatMutations(
    new URLSearchParams('v=1.8.0-beta.1&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1&ch=beta&cap=rollout1'),
    now
  );
  assert.ok(betaDaily.increments.includes('dau:2026-12-25'));
  assert.ok(betaDaily.increments.includes('ver_day:2026-12-25:1.8.0-beta.1'));
  assert.ok(betaDaily.increments.includes('ver:2026-12:1.8.0-beta.1'));
  assert.equal(betaDaily.increments.some((k) => k.includes('beta:') || k.includes('rollout')), false);

  const betaUpgrade = extractStatMutations(
    new URLSearchParams('v=1.8.0-beta.2&pv=1.8.0-beta.1&a=arm64&o=w11&l=en&p=portable&d=0&w=0&m=0&vu=1&ch=beta&cap=rollout1'),
    now
  );
  assert.deepEqual(betaUpgrade, {
    increments: ['ver_day:2026-12-25:1.8.0-beta.2'],
    decrements: ['ver_day:2026-12-25:1.8.0-beta.1'],
  });
});

test('GET /v1/latest keeps legacy clients isolated, attaches t3k_policy for cap=rollout1/ch=beta, fetches beta on demand, and separates Edge Cache keys', async () => {
  const nowSec = Math.floor(Date.now() / 1000);
  const stableRelease = sanitizeReleasePayload(
    makeMockRelease('v1.7.21', { prerelease: false, body: 'Stable 1.7.21' }),
    'yuan278501381',
    'Tools3000',
    'https://dl.tools3000.org'
  );
  const rolloutRelease = sanitizeReleasePayload(
    makeMockRelease('v1.8.0', { prerelease: false, body: 'Staged 1.8.0' }),
    'yuan278501381',
    'Tools3000'
  );
  const betaUpstream = makeMockRelease('v1.8.0-beta.1', { prerelease: true, body: 'Beta 1.8.0-beta.1' });

  const db = createReleaseCacheMockD1([
    [RELEASE_CACHE_KEY, { payload: JSON.stringify(stableRelease), etag: '"e-stable"', updated_at: nowSec }],
    [
      ROLLOUT_POLICY_CACHE_KEY,
      {
        payload: JSON.stringify({
          _kind: 'rollout_policy_v1',
          targetTag: 'v1.8.0',
          percent: 10,
          halted: false,
          haltReason: '',
          updatedAtUnix: nowSec,
          release: rolloutRelease,
        }),
        etag: '',
        updated_at: nowSec,
      },
    ],
  ]);

  const edge = createMockEdgeCache();
  const seenUpstreamUrls = [];
  const origFetch = globalThis.fetch;
  const origCaches = globalThis.caches;
  globalThis.caches = edge.cachesObj;
  globalThis.fetch = async (url) => {
    seenUpstreamUrls.push(String(url));
    if (String(url).includes('/releases?per_page=15')) {
      return new Response(
        JSON.stringify([
          makeMockRelease('v1.8.0-beta.2', { prerelease: true, draft: true }), // must skip draft
          makeMockRelease('v1.7.21', { prerelease: false, draft: false }),     // must skip non-prerelease
          betaUpstream,
        ]),
        { status: 200, headers: { 'content-type': 'application/json', etag: '"e-beta"' } }
      );
    }
    return new Response('Not Found', { status: 404 });
  };

  try {
    const env = { STATS_DB: db, R2_PUBLIC_ORIGIN: 'https://dl.tools3000.org' };
    const pending = [];
    const ctx = { waitUntil(p) { pending.push(p); } };

    // 1. Legacy client (no cap=rollout1 and no ch=beta) MUST NOT see t3k_policy or trigger beta fetch
    const legacyResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest?v=1.7.20&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0'),
      env,
      ctx
    );
    await Promise.all(pending.splice(0));
    assert.equal(legacyResp.status, 200);
    const legacyBody = await legacyResp.json();
    assert.equal(legacyBody.tag_name, 'v1.7.21');
    assert.equal(legacyBody.gateway, 'tools3000-api');
    assert.equal(legacyBody.prerelease, false);
    assert.equal(legacyBody.t3k_policy, undefined);
    assert.equal(seenUpstreamUrls.length, 0);

    // Legacy ch=stable without cap=rollout1 also stays legacy
    assert.deepEqual(parseLatestRequestMode(new URLSearchParams('ch=stable')), {
      channel: 'stable',
      hasRolloutCap: false,
      wantsPolicy: false,
      variant: 'legacy',
    });

    // 2. New client with cap=rollout1 (stable channel): gets top-level stable + t3k_policy + on-demand beta fetch cached to D1
    const stablePolicyResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest?v=1.7.21&a=x64&o=w11&l=zh&p=setup&d=0&w=0&m=0&cap=rollout1'),
      env,
      ctx
    );
    await Promise.all(pending.splice(0));
    assert.equal(stablePolicyResp.status, 200);
    const stablePolicyBody = await stablePolicyResp.json();
    assert.equal(stablePolicyBody.tag_name, 'v1.7.21');
    assert.equal(stablePolicyBody.gateway, 'tools3000-api');
    assert.equal(stablePolicyBody.prerelease, false);
    assert.ok(stablePolicyBody.t3k_policy);
    assert.equal(stablePolicyBody.t3k_policy.schema, ROLLOUT_POLICY_SCHEMA_VERSION);
    assert.equal(stablePolicyBody.t3k_policy.channel, 'stable');
    assert.equal(stablePolicyBody.t3k_policy.stableTag, 'v1.7.21');
    assert.equal(stablePolicyBody.t3k_policy.rollout.targetTag, 'v1.8.0');
    assert.equal(stablePolicyBody.t3k_policy.rollout.percent, 10);
    assert.equal(stablePolicyBody.t3k_policy.rollout.halted, false);
    assert.equal(stablePolicyBody.t3k_policy.rollout.release.gateway, 'tools3000-api');
    assert.equal(stablePolicyBody.t3k_policy.rollout.release.mirror_origin, 'https://dl.tools3000.org');
    assert.equal(
      stablePolicyBody.t3k_policy.rollout.release.assets[0].mirror_download_url,
      'https://dl.tools3000.org/releases/v1.8.0/Tools3000-v1.8.0-Setup.exe'
    );
    assert.equal(stablePolicyBody.t3k_policy.beta.targetTag, 'v1.8.0-beta.1');
    assert.equal(stablePolicyBody.t3k_policy.beta.halted, false);
    assert.equal(stablePolicyBody.t3k_policy.beta.release.prerelease, true);
    assert.equal(stablePolicyBody.t3k_policy.beta.release.gateway, 'tools3000-api');
    assert.equal(stablePolicyBody.t3k_policy.beta.release.mirror_origin, 'https://dl.tools3000.org');
    assert.equal(
      stablePolicyBody.t3k_policy.beta.release.assets[0].mirror_download_url,
      'https://dl.tools3000.org/releases/v1.8.0-beta.1/Tools3000-v1.8.0-beta.1-Setup.exe'
    );
    assert.equal(seenUpstreamUrls.length, 1);
    assert.ok(db.releaseStore.has(BETA_RELEASE_CACHE_KEY));

    // 3. Beta channel request (ch=beta) hits D1 beta cache (no second GitHub call) & uses separate policy-beta Edge Cache key
    const betaPolicyResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest?v=1.8.0-beta.1&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0&ch=beta&cap=rollout1'),
      env,
      ctx
    );
    await Promise.all(pending.splice(0));
    assert.equal(betaPolicyResp.status, 200);
    const betaPolicyBody = await betaPolicyResp.json();
    assert.equal(betaPolicyBody.t3k_policy.channel, 'beta');
    assert.equal(betaPolicyBody.t3k_policy.beta.targetTag, 'v1.8.0-beta.1');
    assert.equal(seenUpstreamUrls.length, 1);
    assert.equal(db.statCounters.get(`ver_day:${new Date().toISOString().slice(0, 10)}:1.8.0-beta.1`), 1);

    // 4. Verify all 3 Edge Cache keys are distinct and policy keys enforce <= 5s TTL for global 5s halt convergence
    const legacyKey = getReleaseEdgeCacheUrl('yuan278501381', 'Tools3000', 'legacy', true);
    const policyStableKey = getReleaseEdgeCacheUrl('yuan278501381', 'Tools3000', 'policy-stable', true);
    const policyBetaKey = getReleaseEdgeCacheUrl('yuan278501381', 'Tools3000', 'policy-beta', true);
    assert.ok(edge.store.has(legacyKey));
    assert.ok(edge.store.has(policyStableKey));
    assert.ok(edge.store.has(policyBetaKey));
    const policyPut = edge.putEntries.find((e) => e.url === policyStableKey);
    assert.ok(policyPut);
    assert.equal(policyPut.cacheControl, `public, max-age=${POLICY_EDGE_CACHE_TTL_SEC}`);
  } finally {
    globalThis.fetch = origFetch;
    globalThis.caches = origCaches;
  }
});

test('GET/POST /v1/admin/rollout full lifecycle (set, percent, halt, resume, promote, clear, refresh-beta) with strict validation and instant cache purge', async () => {
  const nowSec = Math.floor(Date.now() / 1000);
  const initialStable = sanitizeReleasePayload(
    makeMockRelease('v1.7.21', { prerelease: false }),
    'yuan278501381',
    'Tools3000',
    'https://dl.tools3000.org'
  );
  const db = createReleaseCacheMockD1([
    [RELEASE_CACHE_KEY, { payload: JSON.stringify(initialStable), etag: '"e-1721"', updated_at: nowSec }],
  ]);

  const edge = createMockEdgeCache();
  const seedEdgeCaches = () => {
    for (const u of getAllReleaseEdgeCacheUrls('yuan278501381', 'Tools3000')) {
      edge.store.set(u, new Response('cached'));
    }
    edge.store.set('https://api.tools3000.org/__internal/public-stats-v3', new Response('cached-stats'));
  };

  let betaPhase = 'beta1';
  const origFetch = globalThis.fetch;
  const origCaches = globalThis.caches;
  globalThis.caches = edge.cachesObj;
  globalThis.fetch = async (url) => {
    const s = String(url);
    if (s.endsWith('/releases/tags/v1.8.0')) {
      return new Response(JSON.stringify(makeMockRelease('v1.8.0', { prerelease: false })), {
        status: 200,
        headers: { 'content-type': 'application/json', etag: '"e-180"' },
      });
    }
    if (s.endsWith('/releases/tags/v1.8.1')) {
      return new Response(JSON.stringify(makeMockRelease('v1.8.1', { prerelease: false })), {
        status: 200,
        headers: { 'content-type': 'application/json', etag: '"e-181"' },
      });
    }
    if (s.endsWith('/releases/tags/v1.8.2')) {
      return new Response(JSON.stringify(makeMockRelease('v1.8.2', { draft: true })), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    }
    if (s.endsWith('/releases/tags/v1.8.3')) {
      return new Response(JSON.stringify(makeMockRelease('v1.8.3', { includeSig: false })), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    }
    if (s.endsWith('/releases/tags/v1.8.0-beta.1')) {
      return new Response(JSON.stringify(makeMockRelease('v1.8.0-beta.1', { prerelease: true })), {
        status: 200,
        headers: { 'content-type': 'application/json', etag: '"e-b1"' },
      });
    }
    if (s.includes('/releases?per_page=15')) {
      const list = betaPhase === 'beta1'
        ? [makeMockRelease('v1.8.0-beta.1', { prerelease: true })]
        : [makeMockRelease('v1.8.0-beta.2', { prerelease: true })];
      return new Response(JSON.stringify(list), {
        status: 200,
        headers: { 'content-type': 'application/json', etag: '"e-list"' },
      });
    }
    return new Response('Not Found', { status: 404 });
  };

  const env = {
    STATS_DB: db,
    STATS_TOKEN: 'rollout-secret',
    R2_PUBLIC_ORIGIN: 'https://dl.tools3000.org',
  };
  const authHeaders = {
    Authorization: 'Bearer rollout-secret',
    'Content-Type': 'application/json',
  };
  const ctx = { waitUntil() {} };

  try {
    // 0. Auth & method guards
    const noTokenResp = await worker.fetch(new Request('https://api.tools3000.org/v1/admin/rollout'), { STATS_DB: db }, ctx);
    assert.equal(noTokenResp.status, 503);
    const badAuthResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', { headers: { Authorization: 'Bearer wrong' } }),
      env,
      ctx
    );
    assert.equal(badAuthResp.status, 401);
    const delMethodResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', { method: 'DELETE', headers: authHeaders }),
      env,
      ctx
    );
    assert.equal(delMethodResp.status, 405);

    // 1. Validation rejections on set (draft, missing sig, bad percent, bad tag)
    const draftResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'set', targetTag: 'v1.8.2', percent: 10 }),
      }),
      env,
      ctx
    );
    assert.equal(draftResp.status, 400);
    assert.equal((await draftResp.json()).error, 'release_is_draft');

    const incompleteResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'set', targetTag: 'v1.8.3', percent: 10 }),
      }),
      env,
      ctx
    );
    assert.equal(incompleteResp.status, 400);
    const incompleteBody = await incompleteResp.json();
    assert.equal(incompleteBody.error, 'incomplete_release_assets');
    assert.ok(incompleteBody.missing.includes('SHA256SUMS.txt.sig'));

    const badPctResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'set', targetTag: 'v1.8.0', percent: 105 }),
      }),
      env,
      ctx
    );
    assert.equal(badPctResp.status, 400);
    assert.equal((await badPctResp.json()).error, 'invalid_percent');

    // 2. action: "set" succeeds, stores rollout_policy_v1, and purges all 6 Release Edge Cache keys
    seedEdgeCaches();
    edge.deletedUrls.length = 0;
    const setResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'set', targetTag: 'v1.8.0', percent: 10 }),
      }),
      env,
      ctx
    );
    assert.equal(setResp.status, 200);
    const setBody = await setResp.json();
    assert.equal(setBody.ok, true);
    assert.equal(setBody.action, 'set');
    assert.equal(setBody.stableTag, 'v1.7.21');
    assert.equal(setBody.rollout.targetTag, 'v1.8.0');
    assert.equal(setBody.rollout.percent, 10);
    assert.equal(setBody.rollout.halted, false);
    assert.equal(setBody.rollout.assetCount, 4);
    assert.equal(setBody.rollout.release, undefined); // summary omits full release payload
    for (const u of getAllReleaseEdgeCacheUrls('yuan278501381', 'Tools3000')) {
      assert.ok(edge.deletedUrls.includes(u), `Expected purge for ${u}`);
    }

    // 3. GET /v1/admin/rollout returns compact status summary
    const getResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', { headers: { Authorization: 'Bearer rollout-secret' } }),
      env,
      ctx
    );
    assert.equal(getResp.status, 200);
    const getBody = await getResp.json();
    assert.equal(getBody.ok, true);
    assert.equal(getBody.stableTag, 'v1.7.21');
    assert.equal(getBody.rollout.targetTag, 'v1.8.0');
    assert.equal(getBody.rollout.percent, 10);
    assert.equal(getBody.beta, null);

    // 4. action: "halt" (rollout) purges cache and immediately reflects in GET /v1/latest?cap=rollout1
    const warmResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest?cap=rollout1'),
      env,
      { waitUntil(p) { return p; } }
    );
    assert.equal((await warmResp.json()).t3k_policy.rollout.halted, false);

    edge.deletedUrls.length = 0;
    const haltResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'halt', channel: 'rollout', reason: 'Crash spike in OCR module' }),
      }),
      env,
      ctx
    );
    assert.equal(haltResp.status, 200);
    const haltBody = await haltResp.json();
    assert.equal(haltBody.rollout.halted, true);
    assert.equal(haltBody.rollout.haltReason, 'Crash spike in OCR module');
    assert.ok(edge.deletedUrls.includes(getReleaseEdgeCacheUrl('yuan278501381', 'Tools3000', 'policy-stable', true)));

    const postHaltLatest = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest?cap=rollout1'),
      env,
      ctx
    );
    const postHaltBody = await postHaltLatest.json();
    assert.equal(postHaltBody.t3k_policy.rollout.halted, true);
    assert.equal(postHaltBody.t3k_policy.rollout.haltReason, 'Crash spike in OCR module');

    // 5. action: "percent" with percent > 0 automatically unhalts unless halted:true
    const pctResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'percent', percent: 30 }),
      }),
      env,
      ctx
    );
    assert.equal(pctResp.status, 200);
    const pctBody = await pctResp.json();
    assert.equal(pctBody.rollout.percent, 30);
    assert.equal(pctBody.rollout.halted, false);
    assert.equal(pctBody.rollout.haltReason, '');

    // 6. action: "refresh-beta" + halt/resume beta + preserve halt on same-tag TTL refresh, clear halt on new beta tag
    const refBetaResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'refresh-beta', targetTag: 'v1.8.0-beta.1' }),
      }),
      env,
      ctx
    );
    assert.equal(refBetaResp.status, 200);
    const refBetaBody = await refBetaResp.json();
    assert.equal(refBetaBody.beta.targetTag, 'v1.8.0-beta.1');
    assert.equal(refBetaBody.beta.halted, false);

    const haltBetaResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'halt', channel: 'beta', reason: 'Beta regression #900' }),
      }),
      env,
      ctx
    );
    assert.equal(haltBetaResp.status, 200);
    assert.equal((await haltBetaResp.json()).beta.halted, true);

    // Refreshing beta while GitHub still serves v1.8.0-beta.1 MUST keep halted=true
    const refSameBetaResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'refresh-beta' }),
      }),
      env,
      ctx
    );
    const refSameBetaBody = await refSameBetaResp.json();
    assert.equal(refSameBetaBody.beta.targetTag, 'v1.8.0-beta.1');
    assert.equal(refSameBetaBody.beta.halted, true);
    assert.equal(refSameBetaBody.beta.haltReason, 'Beta regression #900');

    // Resume beta explicitly
    const resumeBetaResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'resume', channel: 'beta' }),
      }),
      env,
      ctx
    );
    const resumeBetaBody = await resumeBetaResp.json();
    assert.equal(resumeBetaBody.beta.halted, false);
    assert.equal(resumeBetaBody.beta.haltReason, '');

    // 7. action: "promote" promotes rollout v1.8.0 -> latest_release_v1, removes rollout_policy_v1, purges public-stats
    seedEdgeCaches();
    edge.deletedUrls.length = 0;
    const promoteResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'promote' }),
      }),
      env,
      ctx
    );
    assert.equal(promoteResp.status, 200);
    const promoteBody = await promoteResp.json();
    assert.equal(promoteBody.stableTag, 'v1.8.0');
    assert.equal(promoteBody.rollout, null);
    assert.equal(db.releaseStore.has(ROLLOUT_POLICY_CACHE_KEY), false);
    assert.equal(JSON.parse(db.releaseStore.get(RELEASE_CACHE_KEY).payload).tag_name, 'v1.8.0');
    assert.ok(edge.deletedUrls.includes('https://api.tools3000.org/__internal/public-stats-v3'));

    // Legacy client immediately sees v1.8.0
    const legacyAfterPromote = await worker.fetch(
      new Request('https://api.tools3000.org/v1/latest'),
      env,
      ctx
    );
    const legacyAfterBody = await legacyAfterPromote.json();
    assert.equal(legacyAfterBody.tag_name, 'v1.8.0');
    assert.equal(legacyAfterBody.t3k_policy, undefined);

    // Promote rejects prerelease tag explicitly
    const promotePreResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'promote', targetTag: 'v1.8.0-beta.1' }),
      }),
      env,
      ctx
    );
    assert.equal(promotePreResp.status, 400);
    assert.equal((await promotePreResp.json()).error, 'cannot_promote_prerelease');

    // 8. action: "set" + action: "clear" deletes rollout_policy_v1 and clears Edge Cache
    await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'set', targetTag: 'v1.8.1', percent: 5 }),
      }),
      env,
      ctx
    );
    assert.equal(db.releaseStore.has(ROLLOUT_POLICY_CACHE_KEY), true);
    const clearResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: authHeaders,
        body: JSON.stringify({ action: 'clear' }),
      }),
      env,
      ctx
    );
    assert.equal(clearResp.status, 200);
    assert.equal((await clearResp.json()).rollout, null);
    assert.equal(db.releaseStore.has(ROLLOUT_POLICY_CACHE_KEY), false);

    // 9. POST /v1/admin/refresh-release also refreshes beta_release_v1 when present & purges extended policy caches
    betaPhase = 'beta2';
    seedEdgeCaches();
    edge.deletedUrls.length = 0;
    const origFetchInner = globalThis.fetch;
    globalThis.fetch = async (url, init) => {
      if (String(url).includes('/releases/latest')) {
        return new Response(JSON.stringify(makeMockRelease('v1.8.1', { prerelease: false })), {
          status: 200,
          headers: { 'content-type': 'application/json', etag: '"e-181-latest"' },
        });
      }
      return origFetchInner(url, init);
    };
    const refreshAllResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/refresh-release', {
        method: 'POST',
        headers: { Authorization: 'Bearer rollout-secret' },
      }),
      env,
      ctx
    );
    assert.equal(refreshAllResp.status, 200);
    const refreshAllBody = await refreshAllResp.json();
    assert.equal(refreshAllBody.ok, true);
    assert.equal(refreshAllBody.latestVersion, '1.8.1');
    assert.equal(refreshAllBody.betaTag, 'v1.8.0-beta.2');
    for (const u of getAllReleaseEdgeCacheUrls('yuan278501381', 'Tools3000')) {
      assert.ok(edge.deletedUrls.includes(u), `Expected extended cache purge for ${u}`);
    }
  } finally {
    globalThis.fetch = origFetch;
    globalThis.caches = origCaches;
  }
});

test('shouldTagFeedbackAsBeta accurately detects prerelease flags, beta channel, and SemVer prerelease suffixes', () => {
  assert.equal(shouldTagFeedbackAsBeta({ environment: { isPreRelease: true, appVersion: '1.8.0' } }), true);
  assert.equal(shouldTagFeedbackAsBeta({ environment: { updateChannel: 'beta', appVersion: '1.8.0' } }), true);
  assert.equal(shouldTagFeedbackAsBeta({ environment: { updateChannel: 'BETA', appVersion: '1.8.0' } }), true);
  assert.equal(shouldTagFeedbackAsBeta({ environment: { appVersion: '1.8.0-beta.1' } }), true);
  assert.equal(shouldTagFeedbackAsBeta({ environment: { appVersion: 'v1.8.0-rc.2' } }), true);
  assert.equal(shouldTagFeedbackAsBeta({ environment: { appVersion: '1.8.0-alpha.1' } }), true);

  assert.equal(shouldTagFeedbackAsBeta({ environment: { isPreRelease: false, updateChannel: 'stable', appVersion: '1.8.0' } }), false);
  assert.equal(shouldTagFeedbackAsBeta({ environment: { appVersion: '1.7.21' } }), false);
  assert.equal(shouldTagFeedbackAsBeta({}), false);
  assert.equal(shouldTagFeedbackAsBeta(null), false);
});

test('GET /v1/latest?ch=beta without cap returns t3k_policy, caches empty beta sentinel to avoid GitHub spam, and resets halt on newer beta tag', async () => {
  const nowSec = Math.floor(Date.now() / 1000);
  const stableRelease = sanitizeReleasePayload(
    makeMockRelease('v1.7.21', { prerelease: false }),
    'yuan278501381',
    'Tools3000',
    'https://dl.tools3000.org'
  );
  const db = createReleaseCacheMockD1([
    [RELEASE_CACHE_KEY, { payload: JSON.stringify(stableRelease), etag: '"e-stable"', updated_at: nowSec }],
  ]);

  let listCalls = 0;
  let upstreamList = [makeMockRelease('v1.7.21', { prerelease: false })]; // no prerelease yet
  const origFetch = globalThis.fetch;
  globalThis.fetch = async (url) => {
    if (String(url).includes('/releases?per_page=15')) {
      listCalls += 1;
      return new Response(JSON.stringify(upstreamList), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    }
    return new Response('Not Found', { status: 404 });
  };

  const env = { STATS_DB: db, R2_PUBLIC_ORIGIN: 'https://dl.tools3000.org', STATS_TOKEN: 'sec' };
  const ctx = { waitUntil() {} };

  try {
    // 1. First ch=beta request (without cap) fetches GitHub list once, writes negative sentinel to D1, returns beta: null
    const resp1 = await worker.fetch(new Request('https://api.tools3000.org/v1/latest?ch=beta'), env, ctx);
    assert.equal(resp1.status, 200);
    const body1 = await resp1.json();
    assert.equal(body1.t3k_policy.channel, 'beta');
    assert.equal(body1.t3k_policy.beta, null);
    assert.equal(listCalls, 1);
    assert.equal(db.releaseStore.has(BETA_RELEASE_CACHE_KEY), true);

    // 2. Second request within TTL hits D1 sentinel -> zero additional GitHub calls
    const resp2 = await worker.fetch(new Request('https://api.tools3000.org/v1/latest?ch=beta'), env, ctx);
    assert.equal(resp2.status, 200);
    assert.equal((await resp2.json()).t3k_policy.beta, null);
    assert.equal(listCalls, 1);

    // 3. When a halted beta.1 is superseded by a brand-new beta.2 on GitHub, refresh-beta clears old halt automatically
    upstreamList = [makeMockRelease('v1.8.0-beta.1', { prerelease: true })];
    await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: { Authorization: 'Bearer sec', 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'refresh-beta' }),
      }),
      env,
      ctx
    );
    await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: { Authorization: 'Bearer sec', 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'halt', channel: 'beta', reason: 'beta.1 crash' }),
      }),
      env,
      ctx
    );
    upstreamList = [makeMockRelease('v1.8.0-beta.2', { prerelease: true })];
    const refreshNewResp = await worker.fetch(
      new Request('https://api.tools3000.org/v1/admin/rollout', {
        method: 'POST',
        headers: { Authorization: 'Bearer sec', 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'refresh-beta' }),
      }),
      env,
      ctx
    );
    assert.equal(refreshNewResp.status, 200);
    const refreshNewBody = await refreshNewResp.json();
    assert.equal(refreshNewBody.beta.targetTag, 'v1.8.0-beta.2');
    assert.equal(refreshNewBody.beta.halted, false);
    assert.equal(refreshNewBody.beta.haltReason, '');
  } finally {
    globalThis.fetch = origFetch;
  }
});
