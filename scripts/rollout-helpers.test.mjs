import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import {
  ADMIN_ROLLOUT_PATH,
  DEFAULT_GATEWAY_BASE_URL,
  buildGitHubPromotePatchPayload,
  buildManifestPromoteCommitMessage,
  buildRolloutRequest,
  extractAuthoritativeHashesFromManifest,
  formatRolloutStatusSummary,
  getExpectedReleaseAssetNames,
  isPreReleaseTag,
  isStableTag,
  normalizeChannel,
  normalizeGatewayBaseUrl,
  normalizeTag,
  parseSha256Sums,
  parseTag,
  validateReleaseForPromotion,
  validateRolloutPercent,
} from './rollout-helpers.mjs';

const HELPER_SCRIPT = path.join(path.dirname(fileURLToPath(import.meta.url)), 'rollout-helpers.mjs');
const FAKE_SETUP_SHA = 'a'.repeat(64);
const FAKE_PORTABLE_SHA = 'b'.repeat(64);

test('tag normalization and SemVer classification enforce stable vs prerelease boundaries', () => {
  assert.equal(normalizeTag('1.8.0'), 'v1.8.0');
  assert.equal(normalizeTag('v1.8.0'), 'v1.8.0');
  assert.equal(normalizeTag(' V1.8.0-beta.2 '), 'v1.8.0-beta.2');
  assert.equal(normalizeTag(''), '');

  assert.equal(isStableTag('v1.8.0'), true);
  assert.equal(isStableTag('1.8.0'), true);
  assert.equal(isStableTag('v1.8.0-beta.1'), false);
  assert.equal(isStableTag('invalid'), false);

  assert.equal(isPreReleaseTag('v1.8.0-alpha.1'), true);
  assert.equal(isPreReleaseTag('v1.8.0-beta.3'), true);
  assert.equal(isPreReleaseTag('v1.8.0-rc.1'), true);
  assert.equal(isPreReleaseTag('v1.8.0'), false);
  assert.equal(isPreReleaseTag('v1.8.0-nightly.1'), false);

  const parsedBeta = parseTag('v2.1.0-beta.4');
  assert.deepEqual(parsedBeta, {
    tag: 'v2.1.0-beta.4',
    version: '2.1.0-beta.4',
    major: 2,
    minor: 1,
    patch: 0,
    isPreRelease: true,
    preChannel: 'beta',
    preNumber: 4,
  });
});

test('validateRolloutPercent accepts integer 0..100 and rejects out-of-range or non-integer values', () => {
  assert.equal(validateRolloutPercent(0), 0);
  assert.equal(validateRolloutPercent(10), 10);
  assert.equal(validateRolloutPercent('35'), 35);
  assert.equal(validateRolloutPercent(100), 100);

  assert.throws(() => validateRolloutPercent(-1), /越界/);
  assert.throws(() => validateRolloutPercent(101), /越界/);
  assert.throws(() => validateRolloutPercent('12.5'), /整数/);
  assert.throws(() => validateRolloutPercent(12.5), /整数/);
  assert.throws(() => validateRolloutPercent(''), /缺少必需参数/);
  assert.throws(() => validateRolloutPercent(null), /缺少必需参数/);
  assert.throws(() => validateRolloutPercent(0, { min: 1, max: 99 }), /越界/);
});

test('normalizeGatewayBaseUrl and normalizeChannel enforce safe protocol and channel values', () => {
  assert.equal(normalizeGatewayBaseUrl(''), DEFAULT_GATEWAY_BASE_URL);
  assert.equal(normalizeGatewayBaseUrl('https://api.tools3000.org///'), 'https://api.tools3000.org');
  assert.equal(normalizeGatewayBaseUrl('http://127.0.0.1:8787/'), 'http://127.0.0.1:8787');
  assert.throws(() => normalizeGatewayBaseUrl('ftp://api.tools3000.org'), /协议/);
  assert.throws(() => normalizeGatewayBaseUrl('not-a-url'), /无效/);

  assert.equal(normalizeChannel('rollout'), 'rollout');
  assert.equal(normalizeChannel('BETA'), 'beta');
  assert.equal(normalizeChannel(''), 'rollout');
  assert.throws(() => normalizeChannel('canary'), /无效的通道/);
});

test('buildRolloutRequest aligns 100% with api.tools3000.org /v1/admin/rollout contract', () => {
  assert.deepEqual(buildRolloutRequest({ action: 'status' }), {
    method: 'GET',
    path: ADMIN_ROLLOUT_PATH,
    body: null,
  });

  assert.deepEqual(
    buildRolloutRequest({ action: 'set-percent', tag: '1.8.0', percent: 10 }),
    {
      method: 'POST',
      path: ADMIN_ROLLOUT_PATH,
      body: { action: 'set', targetTag: 'v1.8.0', percent: 10, halted: false },
    },
  );

  assert.deepEqual(
    buildRolloutRequest({ action: 'set-percent', percent: '30' }),
    {
      method: 'POST',
      path: ADMIN_ROLLOUT_PATH,
      body: { action: 'percent', percent: 30 },
    },
  );

  assert.deepEqual(
    buildRolloutRequest({ action: 'halt', channel: 'beta', reason: 'crash spike' }),
    {
      method: 'POST',
      path: ADMIN_ROLLOUT_PATH,
      body: { action: 'halt', channel: 'beta', reason: 'crash spike' },
    },
  );

  assert.deepEqual(
    buildRolloutRequest({ action: 'resume', channel: 'rollout' }),
    {
      method: 'POST',
      path: ADMIN_ROLLOUT_PATH,
      body: { action: 'resume', channel: 'rollout' },
    },
  );

  assert.deepEqual(
    buildRolloutRequest({ action: 'promote', tag: 'v1.8.0' }),
    {
      method: 'POST',
      path: ADMIN_ROLLOUT_PATH,
      body: { action: 'promote', targetTag: 'v1.8.0' },
    },
  );

  assert.deepEqual(buildRolloutRequest({ action: 'clear' }), {
    method: 'POST',
    path: ADMIN_ROLLOUT_PATH,
    body: { action: 'clear' },
  });

  assert.deepEqual(
    buildRolloutRequest({ action: 'refresh-beta', tag: '1.8.0-beta.1' }),
    {
      method: 'POST',
      path: ADMIN_ROLLOUT_PATH,
      body: { action: 'refresh-beta', targetTag: 'v1.8.0-beta.1' },
    },
  );
});

test('buildRolloutRequest blocks cross-channel tag misuse', () => {
  assert.throws(
    () => buildRolloutRequest({ action: 'set-percent', tag: 'v1.8.0-beta.1', percent: 10 }),
    /正式 SemVer/,
  );
  assert.throws(
    () => buildRolloutRequest({ action: 'promote', tag: 'v1.8.0-rc.1' }),
    /正式稳定版/,
  );
  assert.throws(
    () => buildRolloutRequest({ action: 'refresh-beta', tag: 'v1.8.0' }),
    /预发布版/,
  );
  assert.throws(
    () => buildRolloutRequest({ action: 'unknown' }),
    /不支持的操作/,
  );
});

test('validateReleaseForPromotion verifies published immutable 4-asset bundle', () => {
  const expected = getExpectedReleaseAssetNames('v1.8.0');
  const fullRelease = {
    id: 123456,
    tag_name: 'v1.8.0',
    draft: false,
    prerelease: false,
    immutable: true,
    html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.8.0',
    assets: [
      { id: 1, name: expected.setup, state: 'uploaded', size: 18_000_000, browser_download_url: 'https://example/setup.exe' },
      { id: 2, name: expected.portable, state: 'uploaded', size: 17_000_000, browser_download_url: 'https://example/portable.zip' },
      { id: 3, name: expected.checksums, state: 'uploaded', size: 220, browser_download_url: 'https://example/SHA256SUMS.txt' },
      { id: 4, name: expected.signature, state: 'uploaded', size: 120, browser_download_url: 'https://example/SHA256SUMS.txt.sig' },
    ],
  };

  const verified = validateReleaseForPromotion(fullRelease, 'v1.8.0');
  assert.equal(verified.id, 123456);
  assert.equal(verified.version, '1.8.0');
  assert.equal(verified.assets.checksums.id, 3);
  assert.equal(verified.assets.signature.name, 'SHA256SUMS.txt.sig');

  assert.throws(
    () => validateReleaseForPromotion({ ...fullRelease, draft: true }, 'v1.8.0'),
    /草稿/,
  );

  assert.throws(
    () =>
      validateReleaseForPromotion(
        { ...fullRelease, assets: fullRelease.assets.slice(0, 3) },
        'v1.8.0',
      ),
    /SHA256SUMS\.txt\.sig/,
  );

  assert.throws(
    () =>
      validateReleaseForPromotion(
        {
          ...fullRelease,
          assets: fullRelease.assets.map((a) =>
            a.name === expected.setup ? { ...a, state: 'starter' } : a,
          ),
        },
        'v1.8.0',
      ),
    /未就绪/,
  );
});

test('parseSha256Sums and extractAuthoritativeHashesFromManifest extract Setup and Portable SHA-256', () => {
  const manifest = `\uFEFF${FAKE_SETUP_SHA.toUpperCase()}  Tools3000-v1.8.0-Setup.exe\r\n${FAKE_PORTABLE_SHA} *Tools3000-v1.8.0-win-x64-portable.zip\r\n`;
  const map = parseSha256Sums(manifest);
  assert.equal(map['Tools3000-v1.8.0-Setup.exe'], FAKE_SETUP_SHA);
  assert.equal(map['Tools3000-v1.8.0-win-x64-portable.zip'], FAKE_PORTABLE_SHA);

  const hashes = extractAuthoritativeHashesFromManifest(manifest, 'v1.8.0');
  assert.deepEqual(hashes, {
    tag: 'v1.8.0',
    version: '1.8.0',
    setupFileName: 'Tools3000-v1.8.0-Setup.exe',
    setupSha256: FAKE_SETUP_SHA,
    setupSha256Upper: FAKE_SETUP_SHA.toUpperCase(),
    portableFileName: 'Tools3000-v1.8.0-win-x64-portable.zip',
    portableSha256: FAKE_PORTABLE_SHA,
  });

  assert.throws(
    () => extractAuthoritativeHashesFromManifest(`${FAKE_SETUP_SHA}  Tools3000-v1.8.0-Setup.exe\n`, 'v1.8.0'),
    /缺少便携包哈希/,
  );
  assert.throws(() => parseSha256Sums('not-a-valid-line\n'), /非法行/);
  assert.throws(() => parseSha256Sums('   \n'), /为空/);
});

test('GitHub promote patch payload, commit message, and status summary comply with standards', () => {
  assert.deepEqual(buildGitHubPromotePatchPayload(), {
    prerelease: false,
    make_latest: 'true',
  });

  const msg = buildManifestPromoteCommitMessage('v1.8.0');
  assert.match(msg, /v1\.8\.0/);
  assert.match(msg, /\[业务角度\]/);
  assert.match(msg, /\[技术角度\]/);
  assert.equal(/\p{Extended_Pictographic}/u.test(msg), false);

  const summary = formatRolloutStatusSummary({
    stableTag: 'v1.7.21',
    rollout: { targetTag: 'v1.8.0', percent: 25, halted: false },
    beta: { targetTag: 'v1.8.1-beta.1', halted: true, reason: 'investigating telemetry' },
    updatedAt: '2026-12-25T14:00:00Z',
  });
  assert.match(summary, /v1\.7\.21/);
  assert.match(summary, /v1\.8\.0 \| percent=25% \| state=ACTIVE/);
  assert.match(summary, /v1\.8\.1-beta\.1 \| state=HALTED/);
  assert.match(summary, /investigating telemetry/);
  assert.equal(/\p{Extended_Pictographic}/u.test(summary), false);
});

test('rollout-helpers.mjs CLI subcommands serialize/deserialize JSON cleanly for rollout.ps1', () => {
  const reqRes = spawnSync(
    process.execPath,
    [
      HELPER_SCRIPT,
      'build-request',
      '--action', 'set-percent',
      '--tag', '1.8.0',
      '--percent', '15',
      '--gateway-base-url', 'http://127.0.0.1:8787/',
    ],
    { encoding: 'utf8', windowsHide: true },
  );
  assert.equal(reqRes.status, 0, reqRes.stderr);
  assert.deepEqual(JSON.parse(reqRes.stdout), {
    method: 'POST',
    path: '/v1/admin/rollout',
    body: { action: 'set', targetTag: 'v1.8.0', percent: 15, halted: false },
    baseUrl: 'http://127.0.0.1:8787',
    url: 'http://127.0.0.1:8787/v1/admin/rollout',
  });

  const manifestInput = `${FAKE_SETUP_SHA}  Tools3000-v1.8.0-Setup.exe\n${FAKE_PORTABLE_SHA}  Tools3000-v1.8.0-win-x64-portable.zip\n`;
  const parseRes = spawnSync(
    process.execPath,
    [HELPER_SCRIPT, 'parse-sha256sums', '--tag', 'v1.8.0'],
    { input: manifestInput, encoding: 'utf8', windowsHide: true },
  );
  assert.equal(parseRes.status, 0, parseRes.stderr);
  assert.equal(JSON.parse(parseRes.stdout).setupSha256Upper, FAKE_SETUP_SHA.toUpperCase());
  assert.equal(JSON.parse(parseRes.stdout).portableSha256, FAKE_PORTABLE_SHA);

  const commitRes = spawnSync(
    process.execPath,
    [HELPER_SCRIPT, 'promote-commit-msg', '--tag', 'v1.8.0'],
    { encoding: 'utf8', windowsHide: true },
  );
  assert.equal(commitRes.status, 0, commitRes.stderr);
  assert.match(commitRes.stdout, /\[业务角度\]/);
  assert.match(commitRes.stdout, /\[技术角度\]/);
  assert.equal(/\p{Extended_Pictographic}/u.test(commitRes.stdout), false);
});
