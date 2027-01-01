import test from 'node:test';
import assert from 'node:assert/strict';
import {
  TRIAGE_COMMENT_MARKER,
  buildTriageCommentMarkdown,
  classifyIssue,
  extractIssueSections,
  findSimilarIssues,
  matchKnownFixedIssue,
  parseSemver,
  processIssueCommentReengagement,
  processIssueOpened,
  readRepoVersion,
} from './issue-triage.mjs';
import { createGitHubClient } from './github-api.mjs';

function createMockFetch(routes) {
  const calls = [];
  const fetchImpl = async (url, options = {}) => {
    const method = options.method || 'GET';
    const body = options.body ? JSON.parse(options.body) : undefined;
    calls.push({ url, method, body });
    for (const handler of routes) {
      const res = handler({ url, method, body });
      if (res) {
        const status = res.status ?? 200;
        const payload = res.json !== undefined ? JSON.stringify(res.json) : (res.text ?? '');
        return {
          ok: status >= 200 && status < 300,
          status,
          text: async () => payload,
        };
      }
    }
    return { ok: true, status: 200, text: async () => '{}' };
  };
  return { fetchImpl, calls };
}

test('parseSemver handles standard versions, compact typo V1.73, and rejects Windows OS versions', () => {
  assert.equal(parseSemver('v1.7.10')?.normalized, '1.7.10');
  assert.equal(parseSemver('1.7.5 (Portable)')?.normalized, '1.7.5');
  assert.equal(
    parseSemver('V1.73', { allowCompactTwoDigitMinor: true })?.normalized,
    '1.7.3',
  );
  // 未显式开启容错时不误解析两段数
  assert.equal(parseSemver('V1.73'), null);
  // 严禁把 Windows 10.0.26300 当作 Tools3000 版本
  assert.equal(parseSemver('Windows 10.0.26300'), null);
});

test('real Issue #361 (V1.73 + signatureInvalid) matches updater known-fixed rule with manual overwrite links', () => {
  const title = '[Bug] 我的客户端更新总是提示更新过程发生异常：signatureInvalid';
  const body = `### Problem Description / 问题描述

截图显示 signatureInvalid

### Steps to Reproduce / 复现步骤

点击检查更新

### Tools3000 Version / 软件版本

V1.73

### Windows Version & Architecture / 系统与架构

Windows 11 (x64)`;

  const cls = classifyIssue({ title, body, existingLabels: ['bug'] });
  assert.equal(cls.sections.reportedVersion?.normalized, '1.7.3');
  assert.ok(cls.labelsToAdd.includes('area:updater-installer'));

  const fix = matchKnownFixedIssue({
    title,
    sections: cls.sections,
    latestVersion: '1.7.10',
    isFeatureRequest: cls.isFeatureRequest,
  });
  assert.equal(fix.kind, 'known_fixed');
  assert.equal(fix.rule?.id, 'updater-signature-invalid-v175');

  const md = buildTriageCommentMarkdown({
    issueAuthor: 'reporter01',
    isViaInApp: false,
    reportedVersion: cls.sections.reportedVersion,
    portableMode: null,
    latestVersion: '1.7.10',
    fixMatch: fix,
    needsInfo: false,
    similarIssues: [],
  });
  assert.ok(md.includes(TRIAGE_COMMENT_MARKER));
  assert.ok(md.includes('@reporter01'));
  assert.ok(md.includes('https://dl.tools3000.org/releases/v1.7.10/Tools3000-v1.7.10-Setup.exe'));
  assert.ok(md.includes('v1.7.5'));
  // signatureInvalid 规则需要手动覆盖，不应误导用户去点应用内一键更新
  assert.ok(!md.includes('应用内一键更新'));
});

test('real Issue #369 (via-in-app 60KB log) isolates diagnostic logs so Search/Clipboard labels are NOT falsely added', () => {
  const title = '[Bug Report] 截图后单击确定无响应';
  const body = `> [INFO] Submitted via Tools3000 in-app feedback relay (Zero-IP edge gateway).

### Description
截图后展示出来的功能项部分功能双击有效，部分功能单击双击都无响应，比如提取文字无响应，但是快捷键可以使用

### Environment Snapshot
\`\`\`json
{
  "appVersion": "1.7.2",
  "portableMode": true,
  "os": "Windows 10.0 (Build 26300)"
}
\`\`\`

### Diagnostic Logs
<details>
<summary>脱敏运行日志 · tools3000.log</summary>

\`\`\`text
[service] Tools3000_Service.exe Periodic USN interval checkpoint database snapshot saved
[clipboard] ClipboardManager paste queue dedup ready
[windowkit] WindowKit snap zones idle
[gesture] Plugin_Gesture mouse hook active
\`\`\`
</details>`;

  const cls = classifyIssue({ title, body, existingLabels: ['bug', 'via-in-app'] });
  assert.equal(cls.sections.isViaInApp, true);
  assert.equal(cls.sections.reportedVersion?.normalized, '1.7.2');
  assert.equal(cls.sections.portableMode, true);
  assert.ok(cls.labelsToAdd.includes('area:capture'));
  // 诊断日志里包含 Tools3000_Service / clipboard / windowkit / gesture，但绝不能误标到这些模块！
  assert.ok(!cls.labelsToAdd.includes('area:search'));
  assert.ok(!cls.labelsToAdd.includes('area:clipboard'));
  assert.ok(!cls.labelsToAdd.includes('area:window-kit'));
  assert.ok(!cls.labelsToAdd.includes('area:gesture'));

  const fix = matchKnownFixedIssue({
    title,
    sections: cls.sections,
    latestVersion: '1.7.10',
    isFeatureRequest: cls.isFeatureRequest,
  });
  assert.equal(fix.kind, 'known_fixed');
  assert.equal(fix.rule?.id, 'capture-press-release-buttons-v172');

  const md = buildTriageCommentMarkdown({
    issueAuthor: 'yuan278501381',
    isViaInApp: true,
    reportedVersion: cls.sections.reportedVersion,
    portableMode: true,
    latestVersion: '1.7.10',
    fixMatch: fix,
    needsInfo: false,
    similarIssues: [],
  });
  // via-in-app 匿名反馈不 @ 机器人代发账号，且 portableMode=true 优先置顶绿色便携版下载链接
  assert.ok(!md.includes('@yuan278501381'));
  const portablePos = md.indexOf('绿色便携版');
  const setupPos = md.indexOf('标准安装版');
  assert.ok(portablePos > 0 && portablePos < setupPos);
});

test('latest-version complete bug report triggers silent labeling with zero noisy comments', async () => {
  const currentVersion = readRepoVersion() || '1.7.10';
  const currentTag = `v${currentVersion}`;
  const { fetchImpl, calls } = createMockFetch([
    ({ url, method }) =>
      method === 'GET' && url.includes('/releases/latest')
        ? { json: { tag_name: currentTag } }
        : null,
    ({ url, method }) =>
      method === 'GET' && url.includes('/issues?state=all')
        ? { json: [] }
        : null,
    ({ url, method }) =>
      method === 'GET' && url.includes('/labels?per_page=100')
        ? { json: [{ name: 'bug' }, { name: 'area:search' }] }
        : null,
  ]);
  const client = createGitHubClient({
    token: 'test-token',
    repo: 'yuan278501381/Tools3000',
    fetchImpl,
  });

  const result = await processIssueOpened({
    event: {
      issue: {
        number: 400,
        title: '[Bug] 全局搜索在网络映射盘路径下排序异常',
        body: `### Tools3000 Version / 软件版本\n${currentTag}\n### Problem Description\n在 SMB 映射盘输入关键字搜索，中文文件名排序顺序与预期不一致，复现步骤非常稳定。`,
        user: { login: 'dev_user' },
        labels: [],
      },
    },
    client,
  });

  assert.equal(result.skipped, false);
  assert.equal(result.fixMatchKind, 'none');
  assert.ok(result.addedLabels.includes('bug'));
  assert.ok(result.addedLabels.includes('area:search'));
  assert.equal(result.commentPosted, false);
  assert.ok(!calls.some((c) => c.method === 'POST' && c.url.includes('/comments')));
});

test('feature request on older version never falsely triggers outdated bug warning', () => {
  const sections = extractIssueSections(
    '[Feature Request] 建议增加桌面便签透明同步功能',
    '### Environment Snapshot\n```json\n{"appVersion":"1.6.0"}\n```',
  );
  const fix = matchKnownFixedIssue({
    title: '[Feature Request] 建议增加桌面便签透明同步功能',
    sections,
    latestVersion: '1.7.10',
    isFeatureRequest: true,
  });
  assert.equal(fix.kind, 'none');
});

test('brief web bug without version/logs/images gets needs-info and similar issue suggestions', () => {
  const cls = classifyIssue({
    title: '[Bug] 剪贴板历史未去重',
    body: '重复了两条',
    existingLabels: ['bug'],
  });
  assert.equal(cls.needsInfo, true);

  const similar = findSimilarIssues(
    {
      number: 405,
      title: '[Bug] 剪贴板历史未去重',
      narrativeText: cls.sections.narrativeText,
      areaLabels: cls.areaLabels,
    },
    [
      {
        number: 374,
        title: '[Bug Report] 剪贴板历史未去重：上游工具连写两次剪贴板时留下两条重复记录',
        body: '剪贴板历史未去重问题',
        state: 'closed',
        labels: [{ name: 'bug' }, { name: 'area:clipboard' }],
      },
      {
        number: 371,
        title: 'PR 剪贴板历史未去重',
        pull_request: { url: 'https://api.github.com/pulls/371' },
        state: 'open',
        labels: [],
      },
      {
        number: 370,
        title: '[Bug Report] 当win的开始菜单出现时,截屏功能无法正常获取焦点',
        body: '开始菜单展开时截屏无法获焦',
        state: 'open',
        labels: [{ name: 'bug' }, { name: 'area:capture' }],
      },
    ],
  );
  assert.equal(similar.length, 1);
  assert.equal(similar[0].number, 374);
});

test('processIssueCommentReengagement removes waiting labels on author reply but ignores maintainer and bot comments', async () => {
  const { fetchImpl, calls } = createMockFetch([
    ({ method, url }) =>
      method === 'DELETE' && url.includes('/labels/') ? { status: 200, json: [] } : null,
  ]);
  const client = createGitHubClient({
    token: 'test-token',
    repo: 'yuan278501381/Tools3000',
    fetchImpl,
  });

  // 维护者追评不应移除 needs-info
  const maintRes = await processIssueCommentReengagement({
    event: {
      issue: {
        number: 410,
        state: 'open',
        user: { login: 'reporter02' },
        labels: [{ name: 'needs-info' }],
      },
      comment: {
        user: { login: 'yuan278501381' },
        author_association: 'OWNER',
        body: '请问您用的哪个版本？',
      },
    },
    client,
  });
  assert.equal(maintRes.skipped, true);

  // 原发帖人回复后自动移除 awaiting-verification 与 needs-info
  const userRes = await processIssueCommentReengagement({
    event: {
      issue: {
        number: 410,
        state: 'open',
        user: { login: 'reporter02' },
        labels: [{ name: 'awaiting-verification' }, { name: 'needs-info' }],
      },
      comment: {
        user: { login: 'reporter02' },
        author_association: 'NONE',
        body: '已升级到 v1.7.10，还是偶发复现，附日志。',
      },
    },
    client,
  });
  assert.equal(userRes.skipped, false);
  assert.deepEqual(userRes.removedLabels.sort(), ['awaiting-verification', 'needs-info']);
  assert.equal(calls.filter((c) => c.method === 'DELETE').length, 2);
});
