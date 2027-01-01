import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildReleaseNotificationMarkdown,
  buildReleaseNotifyMarker,
  extractReferencedIssueNumbers,
  processReleasePublished,
} from './release-notifier.mjs';
import { createGitHubClient } from './github-api.mjs';

test('extractReferencedIssueNumbers parses issue refs while excluding explicit PR mentions and external URLs', () => {
  const notes = `
1. Eliminated write amplification (#372, @dsyrock)
2. Fixed clipboard dedup (#374, @shantian2026) and #318
3. Adopted PR #371 and pull request #276
4. See https://github.com/yuan278501381/Tools3000/issues/368
5. Ignore external https://github.com/other/repo/issues/999 and hex color #1d76db
`;
  const nums = extractReferencedIssueNumbers(notes);
  assert.deepEqual(nums, [318, 368, 372, 374]);
});

test('processReleasePublished skips draft/prerelease, skips PRs and not_planned issues, and notifies idempotently', async () => {
  const postedComments = [];
  const addedLabels = [];

  const mockIssues = {
    372: { number: 372, state: 'closed', state_reason: 'completed', labels: [{ name: 'bug' }] },
    371: {
      number: 371,
      state: 'closed',
      pull_request: { url: 'https://api.github.com/pulls/371' },
      labels: [],
    },
    369: {
      number: 369,
      state: 'closed',
      state_reason: 'not_planned',
      labels: [{ name: 'duplicate' }],
    },
    374: {
      number: 374,
      state: 'open',
      labels: [{ name: 'bug' }],
    },
  };

  const mockComments = {
    372: [],
    374: [{ id: 88, body: `${buildReleaseNotifyMarker('v1.7.10')}\nalready notified` }],
  };

  const fetchImpl = async (url, options = {}) => {
    const method = options.method || 'GET';
    const body = options.body ? JSON.parse(options.body) : undefined;

    if (method === 'GET' && /\/issues\/(\d+)$/.test(url)) {
      const id = Number(url.match(/\/issues\/(\d+)$/)[1]);
      return { ok: true, status: 200, text: async () => JSON.stringify(mockIssues[id]) };
    }
    if (method === 'GET' && /\/issues\/(\d+)\/comments/.test(url)) {
      const id = Number(url.match(/\/issues\/(\d+)\/comments/)[1]);
      return { ok: true, status: 200, text: async () => JSON.stringify(mockComments[id] || []) };
    }
    if (method === 'GET' && url.includes('/labels?per_page=100')) {
      return { ok: true, status: 200, text: async () => JSON.stringify([{ name: 'released' }]) };
    }
    if (method === 'POST' && /\/issues\/(\d+)\/comments/.test(url)) {
      const id = Number(url.match(/\/issues\/(\d+)\/comments/)[1]);
      postedComments.push({ id, body: body.body });
      return { ok: true, status: 201, text: async () => JSON.stringify({ id: 901 }) };
    }
    if (method === 'POST' && /\/issues\/(\d+)\/labels/.test(url)) {
      const id = Number(url.match(/\/issues\/(\d+)\/labels/)[1]);
      addedLabels.push({ id, labels: body.labels });
      return { ok: true, status: 200, text: async () => '[]' };
    }
    return { ok: true, status: 200, text: async () => '{}' };
  };

  const client = createGitHubClient({
    token: 'test-token',
    repo: 'yuan278501381/Tools3000',
    fetchImpl,
  });

  // Pre-release 严格跳过
  const preRes = await processReleasePublished({
    release: { tag_name: 'v1.8.0-beta.1', prerelease: true, body: 'Fixes #372' },
    client,
  });
  assert.equal(preRes.skipped, true);

  // 正式版仅通知 #372（#371 是 PR 跳过、#369 是 duplicate/not_planned 跳过、#374 已有幂等标记跳过发评论）
  const res = await processReleasePublished({
    release: {
      tag_name: 'v1.7.10',
      draft: false,
      prerelease: false,
      body: 'Fixed #372, #371, #369, #374',
    },
    client,
    projectRoot: 'C:/nonexistent-dir-so-only-release-body-is-used',
  });

  assert.equal(res.skipped, false);
  assert.deepEqual(res.notified, [372]);
  assert.equal(postedComments.length, 1);
  assert.equal(postedComments[0].id, 372);
  assert.ok(postedComments[0].body.includes('https://cnb.cool/yuan278501381/Tools3000/-/releases/download/v1.7.10/Tools3000-v1.7.10-Setup.exe'));
  assert.ok(postedComments[0].body.includes('https://dl.tools3000.org/releases/v1.7.10/Tools3000-v1.7.10-Setup.exe'));
  assert.ok(addedLabels.some((x) => x.id === 372 && x.labels.includes('released')));
});

test('buildReleaseNotificationMarkdown includes dedup marker and bilingual upgrade links', () => {
  const md = buildReleaseNotificationMarkdown({ tag: 'v1.7.10' });
  assert.ok(md.includes('<!-- tools3000-release-notify:v1.7.10 -->'));
  assert.ok(md.includes('scoop update tools3000'));
  assert.ok(md.includes('Tools3000-v1.7.10-win-x64-portable.zip'));
});
