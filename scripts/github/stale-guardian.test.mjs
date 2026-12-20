import test from 'node:test';
import assert from 'node:assert/strict';
import {
  STALE_WARN_MARKER_PREFIX,
  evaluateWaitingIssue,
  runWaitingIssuesSweep,
} from './stale-guardian.mjs';
import { createGitHubClient } from './github-api.mjs';

const DAY_MS = 24 * 60 * 60 * 1000;
const NOW = Date.parse('2026-12-20T05:00:00Z');
const daysAgoIso = (days) => new Date(NOW - days * DAY_MS).toISOString();

test('evaluateWaitingIssue strictly ignores normal bugs, features, pinned issues, and PRs', () => {
  assert.equal(
    evaluateWaitingIssue({
      issue: { number: 1, state: 'open', labels: [{ name: 'bug' }], updated_at: daysAgoIso(30) },
      nowMs: NOW,
    }).action,
    'none',
  );
  assert.equal(
    evaluateWaitingIssue({
      issue: {
        number: 2,
        state: 'open',
        labels: [{ name: 'enhancement' }],
        updated_at: daysAgoIso(90),
      },
      nowMs: NOW,
    }).action,
    'none',
  );
  assert.equal(
    evaluateWaitingIssue({
      issue: {
        number: 3,
        state: 'open',
        labels: [{ name: 'needs-info' }, { name: 'pinned' }],
        updated_at: daysAgoIso(30),
      },
      nowMs: NOW,
    }).action,
    'none',
  );
  assert.equal(
    evaluateWaitingIssue({
      issue: {
        number: 4,
        state: 'open',
        pull_request: {},
        labels: [{ name: 'needs-info' }],
        updated_at: daysAgoIso(30),
      },
      nowMs: NOW,
    }).action,
    'none',
  );
});

test('evaluateWaitingIssue follows 7-day warn -> 7-day close lifecycle and cancels close on human reply', () => {
  // 5 天内不打扰
  assert.equal(
    evaluateWaitingIssue({
      issue: {
        number: 10,
        state: 'open',
        labels: [{ name: 'awaiting-verification' }, { name: 'known-fixed' }],
        created_at: daysAgoIso(5),
        updated_at: daysAgoIso(5),
      },
      comments: [],
      nowMs: NOW,
    }).action,
    'none',
  );

  // 8 天无回复 -> 温和提醒
  const warnDecision = evaluateWaitingIssue({
    issue: {
      number: 11,
      state: 'open',
      labels: [{ name: 'awaiting-verification' }, { name: 'known-fixed' }],
      created_at: daysAgoIso(8),
      updated_at: daysAgoIso(8),
    },
    comments: [],
    nowMs: NOW,
  });
  assert.equal(warnDecision.action, 'warn');
  assert.equal(warnDecision.waitingKind, 'awaiting-verification');

  // 已提醒 8 天且期间无人类回复 -> 自动以 completed 归档关闭
  const closeDecision = evaluateWaitingIssue({
    issue: {
      number: 12,
      state: 'open',
      labels: [{ name: 'awaiting-verification' }, { name: 'known-fixed' }],
      created_at: daysAgoIso(16),
      updated_at: daysAgoIso(8),
    },
    comments: [
      {
        created_at: daysAgoIso(8),
        user: { login: 'github-actions[bot]' },
        body: `${STALE_WARN_MARKER_PREFIX}awaiting-verification -->\nreminder`,
      },
    ],
    nowMs: NOW,
  });
  assert.equal(closeDecision.action, 'close');
  assert.equal(closeDecision.stateReason, 'completed');

  // 提醒后人类有回复 -> 绝不关闭
  const repliedDecision = evaluateWaitingIssue({
    issue: {
      number: 13,
      state: 'open',
      labels: [{ name: 'needs-info' }],
      created_at: daysAgoIso(18),
      updated_at: daysAgoIso(1),
    },
    comments: [
      {
        created_at: daysAgoIso(9),
        user: { login: 'github-actions[bot]' },
        body: `${STALE_WARN_MARKER_PREFIX}needs-info -->\nreminder`,
      },
      {
        created_at: daysAgoIso(1),
        user: { login: 'human_user' },
        body: '补上最新日志了',
      },
    ],
    nowMs: NOW,
  });
  assert.equal(repliedDecision.action, 'none');
  assert.equal(repliedDecision.reason, 'human_replied_after_warning');
});

test('runWaitingIssuesSweep executes warn and close actions cleanly across labeled issues', async () => {
  const closedPatches = [];
  const commentsPosted = [];

  const fetchImpl = async (url, options = {}) => {
    const method = options.method || 'GET';
    const body = options.body ? JSON.parse(options.body) : undefined;

    if (method === 'GET' && url.includes('labels=needs-info')) {
      return {
        ok: true,
        status: 200,
        text: async () =>
          JSON.stringify([
            {
              number: 201,
              state: 'open',
              labels: [{ name: 'needs-info' }],
              created_at: daysAgoIso(9),
              updated_at: daysAgoIso(9),
            },
          ]),
      };
    }
    if (method === 'GET' && url.includes('labels=awaiting-verification')) {
      return {
        ok: true,
        status: 200,
        text: async () =>
          JSON.stringify([
            {
              number: 202,
              state: 'open',
              labels: [{ name: 'awaiting-verification' }, { name: 'known-fixed' }],
              created_at: daysAgoIso(17),
              updated_at: daysAgoIso(8),
            },
          ]),
      };
    }
    if (method === 'GET' && url.includes('/issues/201/comments')) {
      return { ok: true, status: 200, text: async () => '[]' };
    }
    if (method === 'GET' && url.includes('/issues/202/comments')) {
      return {
        ok: true,
        status: 200,
        text: async () =>
          JSON.stringify([
            {
              id: 50,
              created_at: daysAgoIso(8),
              user: { login: 'github-actions[bot]' },
              body: `${STALE_WARN_MARKER_PREFIX}awaiting-verification -->\nwarn`,
            },
          ]),
      };
    }
    if (method === 'POST' && /\/issues\/(\d+)\/comments/.test(url)) {
      const num = Number(url.match(/\/issues\/(\d+)\/comments/)[1]);
      commentsPosted.push({ num, body: body.body });
      return { ok: true, status: 201, text: async () => JSON.stringify({ id: 999 }) };
    }
    if (method === 'PATCH' && /\/issues\/(\d+)$/.test(url)) {
      const num = Number(url.match(/\/issues\/(\d+)$/)[1]);
      closedPatches.push({ num, patch: body });
      return { ok: true, status: 200, text: async () => JSON.stringify({ number: num }) };
    }
    return { ok: true, status: 200, text: async () => '[]' };
  };

  const client = createGitHubClient({
    token: 'test-token',
    repo: 'yuan278501381/Tools3000',
    fetchImpl,
  });

  const res = await runWaitingIssuesSweep({ client, nowMs: NOW });
  assert.equal(res.scanned, 2);
  assert.equal(res.warned.length, 1);
  assert.equal(res.warned[0].number, 201);
  assert.equal(res.closed.length, 1);
  assert.equal(res.closed[0].number, 202);
  assert.equal(closedPatches[0].patch.state, 'closed');
  assert.equal(closedPatches[0].patch.state_reason, 'completed');
  assert.equal(commentsPosted.length, 2);
});
