import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildDraftUpdatePayload,
  buildPublishPayload,
  parseArgs,
  parseWindowsProxyServer,
} from './publish-github-release.mjs';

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

  const pubBeta = buildPublishPayload({ tag: 'v1.8.0-beta.1', preRelease: true, makeLatest: true });
  assert.deepEqual(pubBeta, {
    tag_name: 'v1.8.0-beta.1',
    draft: false,
    prerelease: true,
    make_latest: 'false',
  });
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

test('parseArgs auto-marks prerelease tags and preserves assets', () => {
  const opts = parseArgs([
    '--tag', 'v1.8.0-rc.1',
    '--notes-file', 'docs/RELEASE_NOTES_v1.8.0-rc.1.md',
    '--asset', 'a.exe',
    '--asset', 'b.zip',
  ]);
  assert.equal(opts.preRelease, true);
  assert.equal(opts.makeLatest, false);
  assert.deepEqual(opts.assets, ['a.exe', 'b.zip']);
});
