import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

import {
  buildCnbAssetUploadUrlPayload,
  buildCnbPublicDownloadUrl,
  buildCnbReleasePayload,
  buildCnbVerifyUrl,
  ensureCnbRelease,
  normalizeCnbRepo,
  normalizeReleaseTag,
  parseCliArgs,
  parseContentRangeTotal,
  probeCnbPublicAsset,
  uploadSingleCnbAsset,
} from './upload-cnb-release.mjs';

test('normalizeCnbRepo & normalizeReleaseTag reject traversal and normalize valid inputs', () => {
  assert.equal(normalizeCnbRepo('yuan278501381/Tools3000'), 'yuan278501381/Tools3000');
  assert.equal(normalizeCnbRepo('/yuan278501381/Tools3000/'), 'yuan278501381/Tools3000');
  assert.throws(() => normalizeCnbRepo('../evil/repo'));
  assert.throws(() => normalizeCnbRepo('onlyone'));

  assert.equal(normalizeReleaseTag('1.7.25'), 'v1.7.25');
  assert.equal(normalizeReleaseTag('V1.7.26-beta.1'), 'v1.7.26-beta.1');
  assert.throws(() => normalizeReleaseTag('v1.7.25/../evil'));
  assert.throws(() => normalizeReleaseTag('not-a-tag'));
});

test('buildCnbPublicDownloadUrl & buildCnbVerifyUrl construct canonical HTTPS endpoints', () => {
  assert.equal(
    buildCnbPublicDownloadUrl('yuan278501381/Tools3000', 'v1.7.25', 'Tools3000-v1.7.25-Setup.exe'),
    'https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.25/Tools3000-v1.7.25-Setup.exe',
  );
  assert.equal(
    buildCnbVerifyUrl('/yuan278501381/Tools3000/-/releases/42/asset-upload-confirmation/tok/foo', 0),
    'https://api.cnb.cool/yuan278501381/Tools3000/-/releases/42/asset-upload-confirmation/tok/foo?ttl=0',
  );
  assert.equal(
    buildCnbVerifyUrl('https://api.cnb.cool/a/b?ttl=7', 0),
    'https://api.cnb.cool/a/b?ttl=7',
  );
  assert.equal(
    buildCnbVerifyUrl('https://cnb.cool/a/b', 0),
    'https://cnb.cool/a/b?ttl=0',
  );
  assert.equal(
    buildCnbVerifyUrl('http://127.0.0.1:8080/verify', 0),
    'http://127.0.0.1:8080/verify?ttl=0',
  );
  assert.equal(
    buildCnbVerifyUrl('http://localhost:8080/verify', 0),
    'http://localhost:8080/verify?ttl=0',
  );
  assert.throws(() => buildCnbVerifyUrl('http://evil.example/verify', 0));
  assert.throws(() => buildCnbVerifyUrl('https://evil.example/verify', 0));
  assert.throws(() => buildCnbVerifyUrl('https://evilcnb.cool/verify', 0));
  assert.throws(() => buildCnbVerifyUrl('http://api.cnb.cool/verify', 0));
  assert.throws(() => buildCnbVerifyUrl('//evil.example/verify', 0));
  assert.throws(() => buildCnbVerifyUrl('https://user:pass@api.cnb.cool/verify', 0));
});

test('buildCnbReleasePayload enforces prerelease isolation and target_commitish', () => {
  const stable = buildCnbReleasePayload({
    tag: 'v1.7.26',
    title: 'Tools3000 v1.7.26',
    notesBody: 'hello',
    preRelease: false,
    makeLatest: true,
    isUpdate: false,
  });
  assert.equal(stable.tag_name, 'v1.7.26');
  assert.equal(stable.target_commitish, 'main');
  assert.equal(stable.prerelease, false);
  assert.equal(stable.make_latest, 'true');

  const beta = buildCnbReleasePayload({
    tag: 'v1.8.0-beta.1',
    title: 'Tools3000 v1.8.0-beta.1',
    notesBody: 'beta',
    preRelease: false,
    makeLatest: true,
    isUpdate: false,
  });
  assert.equal(beta.prerelease, true);
  assert.equal(beta.make_latest, 'false');

  const patch = buildCnbReleasePayload({
    tag: 'v1.7.26',
    title: 'Tools3000 v1.7.26',
    notesBody: 'updated',
    isUpdate: true,
  });
  assert.equal('tag_name' in patch, false);
  assert.equal('target_commitish' in patch, false);
});

test('buildCnbAssetUploadUrlPayload aligns with CNB OpenAPI PostReleaseAssetUploadURLForm', () => {
  const p = buildCnbAssetUploadUrlPayload({
    fileName: 'Tools3000-v1.7.25-Setup.exe',
    sizeBytes: 55674040,
    overwrite: true,
    ttlDays: 0,
  });
  assert.deepEqual(p, {
    asset_name: 'Tools3000-v1.7.25-Setup.exe',
    size: 55674040,
    overwrite: true,
    ttl: 0,
  });
  assert.throws(() => buildCnbAssetUploadUrlPayload({ fileName: 'a.exe', sizeBytes: 0 }));
  assert.throws(() => buildCnbAssetUploadUrlPayload({ fileName: 'a.exe', sizeBytes: 10, ttlDays: 999 }));
});

test('ensureCnbRelease creates when 404 and patches idempotently when 200', async () => {
  const calls = [];
  const fakeFetchCreate = async (url, init) => {
    calls.push({ url, method: init.method, body: init.body });
    if (init.method === 'GET') {
      return new Response('not found', { status: 404 });
    }
    return new Response(JSON.stringify({ id: 'rel-101' }), { status: 201 });
  };
  const created = await ensureCnbRelease({
    repo: 'yuan278501381/Tools3000',
    token: 'secret-tok',
    tag: 'v1.7.25',
    title: 'Tools3000 v1.7.25',
    notesBody: 'release notes',
    fetchImpl: fakeFetchCreate,
  });
  assert.equal(created.releaseId, 'rel-101');
  assert.equal(created.created, true);
  assert.equal(calls.length, 2);
  assert.equal(calls[1].method, 'POST');
  assert.equal(JSON.parse(calls[1].body).target_commitish, 'main');

  const patchCalls = [];
  const fakeFetchPatch = async (url, init) => {
    patchCalls.push({ url, method: init.method });
    if (init.method === 'GET') {
      return new Response(JSON.stringify({ id: 'rel-101' }), { status: 200 });
    }
    return new Response(JSON.stringify({ id: 'rel-101' }), { status: 200 });
  };
  const updated = await ensureCnbRelease({
    repo: 'yuan278501381/Tools3000',
    token: 'secret-tok',
    tag: 'v1.7.25',
    title: 'Tools3000 v1.7.25',
    notesBody: 'updated notes',
    fetchImpl: fakeFetchPatch,
  });
  assert.equal(updated.created, false);
  assert.equal(patchCalls[1].method, 'PATCH');
});

test('uploadSingleCnbAsset executes 3-step presigned upload without leaking Bearer to PUT', async () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 't3k-cnb-test-'));
  const assetPath = path.join(tmpDir, 'SHA256SUMS.txt');
  fs.writeFileSync(assetPath, 'deadbeef  Tools3000-v1.7.25-Setup.exe\n', 'utf8');

  const steps = [];
  const fakeFetch = async (url, init) => {
    steps.push({ url, method: init.method, headers: init.headers, body: init.body });
    if (url.endsWith('/asset-upload-url')) {
      const parsed = JSON.parse(init.body);
      assert.equal(parsed.asset_name, 'SHA256SUMS.txt');
      assert.equal(parsed.overwrite, true);
      assert.equal(parsed.ttl, 0);
      return new Response(
        JSON.stringify({
          upload_url: 'https://cos.ap-shanghai.myqcloud.com/presigned-put',
          verify_url: '/yuan278501381/Tools3000/-/releases/rel-101/asset-upload-confirmation/tok123/SHA256SUMS.txt',
        }),
        { status: 200 },
      );
    }
    if (url.startsWith('https://cos.ap-shanghai.myqcloud.com/')) {
      assert.equal(init.method, 'PUT');
      assert.equal('Authorization' in init.headers, false);
      assert.equal('authorization' in init.headers, false);
      return new Response('', { status: 200 });
    }
    if (url.includes('/asset-upload-confirmation/')) {
      assert.equal(init.method, 'POST');
      assert.equal(init.headers.Authorization, 'Bearer secret-tok');
      assert.ok(url.endsWith('?ttl=0'));
      return new Response('{}', { status: 200 });
    }
    throw new Error(`Unexpected fetch URL: ${url}`);
  };

  try {
    const res = await uploadSingleCnbAsset({
      repo: 'yuan278501381/Tools3000',
      token: 'secret-tok',
      tag: 'v1.7.25',
      releaseId: 'rel-101',
      filePath: assetPath,
      fetchImpl: fakeFetch,
    });
    assert.equal(steps.length, 3);
    assert.equal(res.fileName, 'SHA256SUMS.txt');
    assert.equal(
      res.publicUrl,
      'https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.25/SHA256SUMS.txt',
    );
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('probeCnbPublicAsset accepts 206 with matching size and rejects text/html login gates', async () => {
  assert.equal(parseContentRangeTotal('bytes 0-0/55674040'), 55674040);
  assert.equal(parseContentRangeTotal('invalid'), null);

  const okProbe = await probeCnbPublicAsset({
    publicUrl: 'https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.25/Tools3000-v1.7.25-Setup.exe',
    expectedBytes: 55674040,
    maxRetries: 1,
    fetchImpl: async () =>
      new Response('M', {
        status: 206,
        headers: {
          'content-type': 'application/octet-stream',
          'content-range': 'bytes 0-0/55674040',
        },
      }),
  });
  assert.equal(okProbe.ok, true);
  assert.equal(okProbe.supportsRange, true);
  assert.equal(okProbe.remoteTotal, 55674040);

  await assert.rejects(
    probeCnbPublicAsset({
      publicUrl: 'https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.25/Tools3000-v1.7.25-Setup.exe',
      expectedBytes: 55674040,
      maxRetries: 1,
      fetchImpl: async () =>
        new Response('<html>login</html>', {
          status: 200,
          headers: { 'content-type': 'text/html; charset=utf-8' },
        }),
    }),
    /HTML/,
  );

  await assert.rejects(
    probeCnbPublicAsset({
      publicUrl: 'https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.25/Tools3000-v1.7.25-Setup.exe',
      expectedBytes: 55674040,
      maxRetries: 1,
      fetchImpl: async () =>
        new Response('M', {
          status: 206,
          headers: {
            'content-type': 'application/octet-stream',
            'content-range': 'bytes 0-0/1234',
          },
        }),
    }),
    /size mismatch/,
  );
});

test('parseCliArgs handles flags and prerelease auto-detection', () => {
  const parsed = parseCliArgs([
    '--tag',
    'v1.8.0-beta.2',
    '--asset',
    'Output/a.exe',
    '--asset',
    'Output/SHA256SUMS.txt',
    '--ttl',
    '0',
    '--require-token',
    '--json',
  ]);
  assert.equal(parsed.tag, 'v1.8.0-beta.2');
  assert.equal(parsed.preRelease, true);
  assert.equal(parsed.makeLatest, false);
  assert.equal(parsed.requireToken, true);
  assert.equal(parsed.json, true);
  assert.deepEqual(parsed.assets, ['Output/a.exe', 'Output/SHA256SUMS.txt']);
});
