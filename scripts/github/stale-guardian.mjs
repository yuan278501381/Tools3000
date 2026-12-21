#!/usr/bin/env node
/**
 * stale-guardian.mjs — 克制的等待单（needs-info / awaiting-verification）自动温和收口守卫
 *
 * 严格红线（杜绝社区反感的激进 Stale Bot 行为）：
 *   1. 仅扫描明确带有 `needs-info` 或 `awaiting-verification` 标签的 Open Issue；
 *   2. 绝对不碰任何 Pull Request、普通 `bug`、`enhancement`、`performance` 或带 `pinned`/`keep-open` 的单；
 *   3. 两阶段温和流转：静默满 7 天发出温和提醒（幂等防刷屏）；提醒后再静默满 7 天（总计 >= 14 天）才自动归档关闭，
 *      且随时支持用户留言重新跟进；单次执行设置安全动作上限防误操作。
 */

import { pathToFileURL } from 'node:url';
import { createGitHubClient } from './github-api.mjs';

export const WAITING_LABELS = Object.freeze(['needs-info', 'awaiting-verification']);
export const EXEMPT_LABELS = new Set(['pinned', 'keep-open', 'security']);
export const WARN_AFTER_DAYS = 7;
export const CLOSE_AFTER_WARN_DAYS = 7;
export const MAX_ACTIONS_PER_RUN = 20;

export const STALE_WARN_MARKER_PREFIX = '<!-- tools3000-waiting-reminder:';
export const STALE_CLOSE_MARKER = '<!-- tools3000-waiting-closed:v1 -->';

const MS_PER_DAY = 24 * 60 * 60 * 1000;

function toLowerLabelSet(issue) {
  const set = new Set();
  for (const l of issue?.labels || []) {
    const name = typeof l === 'string' ? l : l?.name;
    if (name) set.add(String(name).toLowerCase());
  }
  return set;
}

export function buildWaitingReminderMarkdown({ waitingKind }) {
  const marker = `${STALE_WARN_MARKER_PREFIX}${waitingKind} -->`;
  if (waitingKind === 'awaiting-verification') {
    return [
      marker,
      '**[温和提醒 / Friendly Verification Reminder]**',
      '',
      '该问题已连续 7 天暂无新回复。如果您已经升级至最新正式版且问题已解决，无需额外操作，系统将在 **7 天后** 自动归档关闭此 Issue；如果升级后问题依然复现，随时在此留言，我们将立即继续跟进。',
      '',
      '> **English:** No new updates for 7 days. If upgrading to the latest release resolved this issue, no action is needed and this issue will be automatically archived in **7 days**. Reply anytime if it still reproduces.',
    ].join('\n');
  }

  return [
    marker,
    '**[温和提醒 / Friendly Information Reminder]**',
    '',
    '该 Issue 标记为「待补充信息」已满 7 天，暂未收到进一步复现步骤或诊断日志。如您方便补充版本号、复现步骤或软件内导出的脱敏日志，欢迎直接回复；若 **7 天后** 仍无新回复，系统将先自动归档关闭（日后随时可留言重开）。',
    '',
    '> **English:** This issue has been waiting for additional details for 7 days. Please reply with your version, repro steps, or logs if you still need help; otherwise it will be automatically archived in **7 days** (and can be reopened anytime).',
  ].join('\n');
}

export function buildWaitingClosedMarkdown({ waitingKind, isKnownFixed }) {
  if (waitingKind === 'awaiting-verification' || isKnownFixed) {
    return [
      STALE_CLOSE_MARKER,
      '**[自动归档 / Auto-Archived After Verification Window]**',
      '',
      '由于提醒后已超过 7 天暂无新反馈，系统暂将此 Issue 归档关闭。如果后续在最新正式版中再次遇到相同问题，随时留言即可重新打开跟进。感谢您使用并反馈 Tools3000！',
      '',
      '> **English:** Automatically archived after the verification window with no further replies. Please comment anytime if this still reproduces on the latest release.',
    ].join('\n');
  }

  return [
    STALE_CLOSE_MARKER,
    '**[自动归档 / Auto-Archived Due to Missing Information]**',
    '',
    '由于缺少可复现信息且提醒后超过 7 天暂无补充，系统暂将此 Issue 归档关闭。日后如有补充日志或复现步骤，欢迎随时留言重新开启。',
    '',
    '> **English:** Automatically archived after waiting for additional diagnostic details with no further replies. Feel free to comment anytime with more details to reopen.',
  ].join('\n');
}

/**
 * 纯状态机判定单条等待 Issue 的下一步动作（warn / close / none）
 */
export function evaluateWaitingIssue({ issue, comments = [], nowMs = Date.now() }) {
  if (!issue || issue.pull_request || issue.state !== 'open') {
    return { action: 'none', reason: 'not_open_issue' };
  }

  const labelSet = toLowerLabelSet(issue);
  for (const exempt of EXEMPT_LABELS) {
    if (labelSet.has(exempt)) {
      return { action: 'none', reason: `exempt_label:${exempt}` };
    }
  }

  const hasAwaiting = labelSet.has('awaiting-verification');
  const hasNeedsInfo = labelSet.has('needs-info');
  if (!hasAwaiting && !hasNeedsInfo) {
    return { action: 'none', reason: 'not_waiting_label' };
  }

  const waitingKind = hasAwaiting ? 'awaiting-verification' : 'needs-info';
  const isKnownFixed = labelSet.has('known-fixed');

  // 查找最近一次机器人发出的等待提醒评论与最近一次有效活动时间
  let latestWarnTimeMs = null;
  let latestActivityAfterWarn = false;
  let latestNonBotTimeMs = Date.parse(issue.created_at || 0) || 0;

  for (const c of comments) {
    const ts = Date.parse(c?.created_at || 0) || 0;
    const body = String(c?.body || '');
    const isWarnComment = body.includes(STALE_WARN_MARKER_PREFIX);
    const isAnyBotComment =
      body.includes('<!-- tools3000-') ||
      String(c?.user?.login || '').toLowerCase() === 'github-actions[bot]';

    if (isWarnComment) {
      if (latestWarnTimeMs === null || ts > latestWarnTimeMs) {
        latestWarnTimeMs = ts;
        latestActivityAfterWarn = false;
      }
    } else if (!isAnyBotComment) {
      if (ts > latestNonBotTimeMs) latestNonBotTimeMs = ts;
      if (latestWarnTimeMs !== null && ts > latestWarnTimeMs) {
        latestActivityAfterWarn = true;
      }
    }
  }

  // 如果已经发过提醒且提醒之后有新的人类评论 -> 绝不关闭
  if (latestWarnTimeMs !== null && latestActivityAfterWarn) {
    return { action: 'none', reason: 'human_replied_after_warning' };
  }

  // 阶段 2：提醒发出后满 CLOSE_AFTER_WARN_DAYS 天且无新动态 -> 温和关闭
  if (latestWarnTimeMs !== null) {
    const daysSinceWarn = (nowMs - latestWarnTimeMs) / MS_PER_DAY;
    if (daysSinceWarn >= CLOSE_AFTER_WARN_DAYS) {
      return {
        action: 'close',
        waitingKind,
        isKnownFixed,
        stateReason: waitingKind === 'awaiting-verification' || isKnownFixed
          ? 'completed'
          : 'not_planned',
        daysSinceWarn: Number(daysSinceWarn.toFixed(1)),
      };
    }
    return { action: 'none', reason: 'within_close_grace_window' };
  }

  // 阶段 1：以最新更新时间（及人类评论时间）起满 WARN_AFTER_DAYS 天无响应 -> 温和提醒
  const updatedMs = Date.parse(issue.updated_at || 0) || 0;
  const lastTouchMs = Math.max(updatedMs, latestNonBotTimeMs);
  const idleDays = (nowMs - lastTouchMs) / MS_PER_DAY;
  if (idleDays >= WARN_AFTER_DAYS) {
    return {
      action: 'warn',
      waitingKind,
      isKnownFixed,
      idleDays: Number(idleDays.toFixed(1)),
    };
  }

  return { action: 'none', reason: 'within_warn_grace_window' };
}

export async function runWaitingIssuesSweep({
  client,
  nowMs = Date.now(),
  maxActions = MAX_ACTIONS_PER_RUN,
}) {
  const candidatesByNumber = new Map();

  for (const label of WAITING_LABELS) {
    const res = await client.request(
      `/issues?state=open&labels=${encodeURIComponent(label)}&sort=updated&direction=asc&per_page=100`,
    );
    if (!res.ok || !Array.isArray(res.json)) continue;
    for (const issue of res.json) {
      if (!issue || issue.pull_request) continue;
      candidatesByNumber.set(issue.number, issue);
    }
  }

  const warned = [];
  const closed = [];
  const skipped = [];
  let actionCount = 0;

  for (const issue of candidatesByNumber.values()) {
    if (actionCount >= maxActions) {
      skipped.push({ number: issue.number, reason: 'max_actions_reached' });
      continue;
    }

    const comments = await client.listIssueComments(issue.number);
    const decision = evaluateWaitingIssue({ issue, comments, nowMs });

    if (decision.action === 'warn') {
      const marker = `${STALE_WARN_MARKER_PREFIX}${decision.waitingKind} -->`;
      const body = buildWaitingReminderMarkdown({ waitingKind: decision.waitingKind });
      const res = await client.postCommentIfMarkerAbsent(issue.number, { marker, body });
      if (res.posted) {
        warned.push({ number: issue.number, waitingKind: decision.waitingKind });
        actionCount++;
      }
    } else if (decision.action === 'close') {
      const body = buildWaitingClosedMarkdown({
        waitingKind: decision.waitingKind,
        isKnownFixed: decision.isKnownFixed,
      });
      await client.postCommentIfMarkerAbsent(issue.number, {
        marker: STALE_CLOSE_MARKER,
        body,
      });
      await client.updateIssue(issue.number, {
        state: 'closed',
        state_reason: decision.stateReason,
      });
      closed.push({
        number: issue.number,
        waitingKind: decision.waitingKind,
        stateReason: decision.stateReason,
      });
      actionCount++;
    } else {
      skipped.push({ number: issue.number, reason: decision.reason });
    }
  }

  return {
    scanned: candidatesByNumber.size,
    warned,
    closed,
    skippedCount: skipped.length,
  };
}

async function runCli() {
  const token = process.env.GITHUB_TOKEN;
  const repo = process.env.GITHUB_REPOSITORY;
  const dryRun = process.argv.includes('--dry-run');
  const client = createGitHubClient({ token, repo, dryRun });
  const result = await runWaitingIssuesSweep({ client });
  console.log(`[OK] Waiting issues sweep complete: ${JSON.stringify(result)}`);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;

if (isEntrypoint && process.argv.includes('--run-sweep')) {
  runCli().catch((err) => {
    console.error(`[ERROR] ${err?.message || err}`);
    process.exit(1);
  });
}
