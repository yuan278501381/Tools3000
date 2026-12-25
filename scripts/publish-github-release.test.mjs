import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildDraftUpdatePayload,
  buildPublishPayload,
  guessContentType,
  parseArgs,
  parseWindowsProxyServer,
  resolveReleaseMode,
  validateRequiredReleaseAssets,
} from './publish-github-release.mjs';
import { resolveAssetContentType } from './upload-r2-release.mjs';

test('draft update and publish payloads always include explicit tag_name to prevent untagged releases', () => {
  const draftPayload = buildDraftUpdatePayload({
    tag: 'v1.7.4',
    title: 'Tools3000 v1.7.4',
    notesBody: '# Notes',
    preRelease: false,
  });
  assert.equal(draftPayload.tag_name, 'v1.7.4');
  assert.equal(draftPayload.draft, true);
  assert.equal(draftPayload.prerelease, false);

  const pubStable = buildPublishPayload({ tag: 'v1.7.4', preRelease: false, makeLatest: true });
  assert.deepEqual(pubStable, {
    tag_name: 'v1.7.4',
    draft: false,
    prerelease: false,
    make_latest: 'true',
  });

  const pubStableRollout = buildPublishPayload({ tag: 'v1.8.0', preRelease: false, makeLatest: false });
  assert.deepEqual(pubStableRollout, {
    tag_name: 'v1.8.0',
    draft: false,
    prerelease: false,
    make_latest: 'false',
  });

  const pubBeta = buildPublishPayload({ tag: 'v1.8.0-beta.1', preRelease: true, makeLatest: true });
  assert.deepEqual(pubBeta, {
    tag_name: 'v1.8.0-beta.1',
    draft: false,
    prerelease: true,
    make_latest: 'false',
  });

  assert.equal(resolveReleaseMode({ preRelease: false, makeLatest: true }), 'stable-latest');
  assert.equal(resolveReleaseMode({ preRelease: false, makeLatest: false }), 'stable-rollout-no-latest');
  assert.equal(resolveReleaseMode({ preRelease: true, makeLatest: true }), 'beta-prerelease');
});

test('parseWindowsProxyServer handles host:port and scheme-mapped registry values', () => {
  assert.equal(parseWindowsProxyServer('127.0.0.1:10808'), 'http://127.0.0.1:10808');
  assert.equal(parseWindowsProxyServer('http://127.0.0.1:7890'), 'http://127.0.0.1:7890');
  assert.equal(
    parseWindowsProxyServer('http=127.0.0.1:8080;https=127.0.0.1:8443'),
    'http://127.0.0.1:8443',
  );
  assert.equal(parseWindowsProxyServer(''), '');
});

test('parseArgs handles stable-rollout (--no-latest) without marking prerelease', () => {
  const opts = parseArgs([
    '--tag', 'v1.8.0',
    '--no-latest',
    '--notes-file', 'docs/RELEASE_NOTES_v1.8.0.md',
    '--asset', 'Tools3000-v1.8.0-Setup.exe',
  ]);
  assert.equal(opts.preRelease, false);
  assert.equal(opts.makeLatest, false);
  assert.deepEqual(
    buildPublishPayload({ tag: opts.tag, preRelease: opts.preRelease, makeLatest: opts.makeLatest }),
    {
      tag_name: 'v1.8.0',
      draft: false,
      prerelease: false,
      make_latest: 'false',
    },
  );
});

test('parseArgs auto-marks prerelease tags and preserves assets', () => {
  const opts = parseArgs([
    '--tag', 'v1.8.0-rc.1',
    '--notes-file', 'docs/RELEASE_NOTES_v1.8.0-rc.1.md',
    '--asset', 'a.exe',
    '--asset', 'b.zip',
  ]);
  assert.equal(opts.preRelease, true);
  assert.equal(opts.makeLatest, false);
  assert.equal(opts.allowUnsignedManifest, false);
  assert.deepEqual(opts.assets, ['a.exe', 'b.zip']);
});

test('validateRequiredReleaseAssets blocks SHA256SUMS.txt without SHA256SUMS.txt.sig', () => {
  assert.throws(
    () =>
      validateRequiredReleaseAssets([
        'Tools3000-v1.7.19-Setup.exe',
        'Tools3000-v1.7.19-win-x64-portable.zip',
        'SHA256SUMS.txt',
      ]),
    /SHA256SUMS\.txt\.sig/,
  );

  assert.doesNotThrow(() =>
    validateRequiredReleaseAssets([
      'Tools3000-v1.7.19-Setup.exe',
      'Tools3000-v1.7.19-win-x64-portable.zip',
      'SHA256SUMS.txt',
      'SHA256SUMS.txt.sig',
    ]),
  );

  assert.doesNotThrow(() =>
    validateRequiredReleaseAssets(['SHA256SUMS.txt'], { allowUnsignedManifest: true }),
  );
});

test('.sig release manifest signature resolves to UTF-8 text content type for GitHub and R2', () => {
  assert.equal(guessContentType('SHA256SUMS.txt.sig'), 'text/plain; charset=utf-8');
  assert.equal(resolveAssetContentType('SHA256SUMS.txt.sig'), 'text/plain; charset=utf-8');
});
