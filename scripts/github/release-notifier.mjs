#!/usr/bin/env node
/**
 * release-notifier.mjs — 正式版发布后自动回访已修复 Issue 通知机器人
 *
 * 职责与安全红线：
 *   1. 监听 release: [published]（仅正式版，自动跳过 draft 与 prerelease）；
 *   2. 同时从 GitHub Release 正文与仓库 docs/RELEASE_NOTES_<tag>.md 中提取提及的 Issue 编号；
 *   3. 严格过滤掉 Pull Request（绝不触碰 PR），过滤 invalid / duplicate / wontfix / not_planned 单；
 *   4. 基于隐形标记 <!-- tools3000-release-notify:<tag> --> 严格幂等防刷屏，自动打标 released
 *      并发表清晰的中英双语升级指引（应用内更新 + 加速直链 + Scoop）。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  MANAGED_LABELS,
  REPO_NAME,
  REPO_OWNER,
  buildDownloadLinks,
} from './catalog.mjs';
import { createGitHubClient } from './github-api.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const PROJECT_ROOT = path.resolve(__dirname, '..', '..');

const SKIPPED_LABELS = new Set(['invalid', 'duplicate', 'wontfix']);

export function buildReleaseNotifyMarker(tag) {
  return `<!-- tools3000-release-notify:${String(tag || '').trim()} -->`;
}

/**
 * 从 Release Notes 文本中精准提取本仓 Issue 编号（去重并升序排列）
 */
export function extractReferencedIssueNumbers(...texts) {
  const found = new Set();
  const full = texts.filter(Boolean).join('\n');

  // 去掉完整其他仓库的引用，保留本仓 URL 或裸 #123 引用
  const sanitized = full.replace(
    /https?:\/\/github\.com\/(?!yuan278501381\/tools3000\/)[^\s)\]]+/gi,
    ' ',
  );

  // 1. 显式本仓 URL: github.com/yuan278501381/Tools3000/issues/372
  const urlRegex = new RegExp(
    `github\\.com/${REPO_OWNER}/${REPO_NAME}/issues/(\\d{1,6})\\b`,
    'gi',
  );
  let m;
  while ((m = urlRegex.exec(sanitized)) !== null) {
    const num = Number(m[1]);
    if (num > 0) found.add(num);
  }

  // 2. 排除显式 PR 前缀（如 "PR #371"、"PR `#371`"），再提取其余 #NNN
  const withoutPrMentions = sanitized
    .replace(/\b(?:PR|pull\s+request)\s*`?#(\d{1,6})`?/gi, ' ')
    .replace(/https?:\/\/\S+#\d+/g, ' ');

  const hashRegex = /(?:^|[^a-zA-Z0-9/&])`?#(\d{1,6})`?(?![0-9a-fA-F]{3,})/g;
  while ((m = hashRegex.exec(withoutPrMentions)) !== null) {
    const num = Number(m[1]);
    if (num > 0) found.add(num);
  }

  return [...found].sort((a, b) => a - b);
}

export function buildReleaseNotificationMarkdown({ tag }) {
  const cleanTag = String(tag || '').startsWith('v') ? String(tag) : `v${tag}`;
  const version = cleanTag.replace(/^v/i, '');
  const links = buildDownloadLinks(version);

  return [
    buildReleaseNotifyMarker(cleanTag),
    `**[版本发布通知 / Shipped in ${cleanTag}]**`,
    '',
    `此问题对应的修复或改进已随 **Tools3000 [${cleanTag}](${links.releasePageUrl})** 正式发布，欢迎升级体验：`,
    '- **应用内一键升级**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`；',
    `- **标准安装版覆盖安装**：[CNB 中国大陆镜像](${links.setupCnbUrl}) | [加速直链下载](${links.setupMirrorUrl}) | [GitHub 官方下载](${links.setupGithubUrl})`,
    `- **绿色便携版覆盖解压**：[CNB 中国大陆镜像](${links.portableCnbUrl}) | [加速直链下载](${links.portableMirrorUrl}) | [GitHub 官方下载](${links.portableGithubUrl})`,
    '- **Scoop 用户**：终端执行 `scoop update tools3000`。',
    '',
    '如果升级至最新版本后仍有异常，欢迎随时在本条 Issue 下反馈。',
    '',
    `> **English:** The fix or enhancement tracked by this issue has shipped in **Tools3000 [${cleanTag}](${links.releasePageUrl})**. You can upgrade in-app (\`Settings -> Insights & About -> About -> Check for Updates\`), via [Installer](${links.setupGithubUrl}) / [Portable](${links.portableGithubUrl}), or with \`scoop update tools3000\`. Feel free to comment here if anything still needs attention.`,
  ].join('\n');
}

export async function processReleasePublished({
  release,
  client,
  projectRoot = PROJECT_ROOT,
}) {
  if (!release || !release.tag_name) {
    return { skipped: true, reason: 'missing_release' };
  }
  if (release.draft || release.prerelease) {
    return { skipped: true, reason: 'draft_or_prerelease', tag: release.tag_name };
  }

  const tag = String(release.tag_name).trim();
  const notesPath = path.join(projectRoot, 'docs', `RELEASE_NOTES_${tag}.md`);
  let localNotes = '';
  if (fs.existsSync(notesPath)) {
    localNotes = fs.readFileSync(notesPath, 'utf8');
  }

  const issueNumbers = extractReferencedIssueNumbers(release.body || '', localNotes);
  const notified = [];
  const skipped = [];

  for (const num of issueNumbers) {
    const issue = await client.getIssue(num);
    if (!issue) {
      skipped.push({ number: num, reason: 'not_found' });
      continue;
    }
    // 严格遵守边界：绝不碰任何 Pull Request
    if (issue.pull_request) {
      skipped.push({ number: num, reason: 'is_pull_request' });
      continue;
    }
    if (issue.state === 'closed' && issue.state_reason === 'not_planned') {
      skipped.push({ number: num, reason: 'closed_not_planned' });
      continue;
    }

    const labelNames = (issue.labels || []).map((l) =>
      typeof l === 'string' ? l.toLowerCase() : String(l?.name || '').toLowerCase(),
    );
    if (labelNames.some((l) => SKIPPED_LABELS.has(l))) {
      skipped.push({ number: num, reason: 'skipped_label' });
      continue;
    }

    const marker = buildReleaseNotifyMarker(tag);
    const body = buildReleaseNotificationMarkdown({ tag });
    const postRes = await client.postCommentIfMarkerAbsent(num, { marker, body });

    if (!labelNames.includes('released')) {
      await client.addLabels(num, ['released'], MANAGED_LABELS);
    }

    if (postRes.posted) {
      notified.push(num);
    } else {
      skipped.push({ number: num, reason: postRes.reason });
    }
  }

  return {
    skipped: false,
    tag,
    referenced: issueNumbers,
    notified,
    skippedItems: skipped,
  };
}

async function runCli() {
  const token = process.env.GITHUB_TOKEN;
  const repo = process.env.GITHUB_REPOSITORY;
  const dryRun = process.argv.includes('--dry-run');
  const tagArgIdx = process.argv.indexOf('--tag');
  const explicitTag = tagArgIdx >= 0 ? process.argv[tagArgIdx + 1] : '';

  const client = createGitHubClient({ token, repo, dryRun });
  let release = null;

  if (explicitTag) {
    const res = await client.request(`/releases/tags/${encodeURIComponent(explicitTag)}`);
    release = res.ok
      ? res.json
      : { tag_name: explicitTag, body: '', draft: false, prerelease: false };
  } else {
    const eventPath = process.env.GITHUB_EVENT_PATH;
    if (!eventPath || !fs.existsSync(eventPath)) {
      throw new Error('Missing GITHUB_EVENT_PATH or --tag');
    }
    const event = JSON.parse(fs.readFileSync(eventPath, 'utf8'));
    release = event.release;
  }

  const result = await processReleasePublished({ release, client });
  console.log(`[OK] Release issue notification complete: ${JSON.stringify(result)}`);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;

if (isEntrypoint && process.argv.includes('--run-github-event')) {
  runCli().catch((err) => {
    console.error(`[ERROR] ${err?.message || err}`);
    process.exit(1);
  });
}
