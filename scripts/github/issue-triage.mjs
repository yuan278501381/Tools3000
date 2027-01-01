#!/usr/bin/env node
/**
 * issue-triage.mjs — Tools3000 GitHub Issue 智能分诊、已知已修复版本秒回与相似历史单推荐引擎
 *
 * 核心能力（100% 运行于 GitHub 侧，零客户端改动，不触碰 PR）：
 *   1. 环境快照与手填版本高精度解析（兼容 `via-in-app` JSON 快照与手填 `V1.73` 等容错格式）；
 *   2. 高信噪比核心语义区与 60KB+ 诊断日志物理隔离，彻底杜绝日志关键字污染领域模块标签；
 *   3. 自动补全缺失类型标签（bug/enhancement/performance）与领域模块标签（area:*，最多 2 个）；
 *   4. 已知已修复高发缺陷精确秒回（按 portableMode 自动置顶安装包/便携包加速直链）+ 通用旧版温和升级指引；
 *   5. 中英双语 bigram 相似历史单推荐（仅辅助参考，绝不擅自关单）与极简缺信息引导（needs-info）；
 *   6. 零废话刷屏原则：无需提示时仅静默打标不评论；用户追评时自动移除 needs-info / awaiting-verification。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  AREA_CLASSIFICATION_RULES,
  KNOWN_FIXED_RULES,
  MANAGED_LABELS,
  buildDownloadLinks,
} from './catalog.mjs';
import { createGitHubClient } from './github-api.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const PROJECT_ROOT = path.resolve(__dirname, '..', '..');

export const TRIAGE_COMMENT_MARKER = '<!-- tools3000-issue-triage:v1 -->';
export const OUTDATED_PATCH_LAG_THRESHOLD = 3;
export const SIMILAR_ISSUE_MIN_SCORE = 0.34;
export const MAX_AREA_LABELS = 2;

const TRUSTED_BOT_LOGINS = new Set([
  'github-actions[bot]',
  'dependabot[bot]',
  'renovate[bot]',
]);

const MAINTAINER_ASSOCIATIONS = new Set(['OWNER', 'MEMBER', 'COLLABORATOR']);

const STOP_WORDS = new Set([
  'bug',
  'report',
  'feature',
  'request',
  'issue',
  'tools3000',
  'windows',
  'win10',
  'win11',
  'x64',
  'arm64',
  'the',
  'and',
  'for',
  'with',
  'from',
  'that',
  'this',
  'not',
  'when',
  'after',
  'before',
  'into',
  'have',
  'has',
  'does',
  'cant',
  'cannot',
  'problem',
  'description',
  'steps',
  'reproduce',
  'performance',
  'memory',
  'feedback',
  'general',
  'response',
]);

/**
 * 健壮解析 Tools3000 SemVer（支持 v1.7.10 / 1.7.5 / 容错手填 V1.73 -> 1.7.3）
 */
export function parseSemver(raw, { allowCompactTwoDigitMinor = false } = {}) {
  if (!raw || typeof raw !== 'string') return null;
  const text = raw.trim();
  if (!text) return null;

  // 1. 标准三段 SemVer: v1.7.10 或 1.7.2-beta.1
  const full = text.match(/(?:^|[^0-9.])v?(\d{1,2})\.(\d{1,2})\.(\d{1,3})(?:-[0-9a-zA-Z.-]+)?(?![0-9.])/i);
  if (full) {
    const major = Number(full[1]);
    const minor = Number(full[2]);
    const patch = Number(full[3]);
    // 排除 Windows 10.0.26100 等操作系统版本号
    if (major >= 10 || patch >= 1000) return null;
    return {
      major,
      minor,
      patch,
      normalized: `${major}.${minor}.${patch}`,
    };
  }

  // 2. 仅在明确版本字段内启用两段手误容错（如真实 Issue #361 中的 "V1.73" -> "1.7.3"）
  if (allowCompactTwoDigitMinor) {
    const compact = text.match(/(?:^|[^0-9.])v?([0-9])\.([4-9])([0-9])(?![0-9.])/i);
    if (compact) {
      const major = Number(compact[1]);
      const minor = Number(compact[2]);
      const patch = Number(compact[3]);
      return {
        major,
        minor,
        patch,
        normalized: `${major}.${minor}.${patch}`,
      };
    }
  }

  return null;
}

export function compareSemver(a, b) {
  const va = typeof a === 'string' ? parseSemver(a) : a;
  const vb = typeof b === 'string' ? parseSemver(b) : b;
  if (!va || !vb) return 0;
  if (va.major !== vb.major) return va.major > vb.major ? 1 : -1;
  if (va.minor !== vb.minor) return va.minor > vb.minor ? 1 : -1;
  if (va.patch !== vb.patch) return va.patch > vb.patch ? 1 : -1;
  return 0;
}

export function isVersionSignificantlyOutdated(reported, latest) {
  const vr = typeof reported === 'string' ? parseSemver(reported) : reported;
  const vl = typeof latest === 'string' ? parseSemver(latest) : latest;
  if (!vr || !vl) return false;
  if (compareSemver(vr, vl) >= 0) return false;
  if (vr.major < vl.major) return true;
  if (vr.minor < vl.minor) return true;
  return vl.patch - vr.patch >= OUTDATED_PATCH_LAG_THRESHOLD;
}

/**
 * 读取仓库本地 VERSION 单一事实源
 */
export function readRepoVersion(projectRoot = PROJECT_ROOT) {
  try {
    const raw = fs.readFileSync(path.join(projectRoot, 'VERSION'), 'utf8').trim();
    const parsed = parseSemver(raw);
    return parsed ? parsed.normalized : null;
  } catch {
    return null;
  }
}

/**
 * 将 Issue 正文物理拆分为：
 *   - envSnapshot: via-in-app 注入的权威环境 JSON（含 appVersion / portableMode）
 *   - reportedVersion: 精准解析出的用户版本号
 *   - coreText: 仅含标题 + 问题描述 + 复现步骤（已剔除 60KB 日志与环境快照，专供精准分类与查重）
 *   - logText: 折叠诊断日志与崩溃摘要（仅限已知精确错误码规则检索）
 */
export function extractIssueSections(title = '', body = '') {
  const safeTitle = String(title || '').trim();
  const safeBody = String(body || '');
  const isViaInApp = /Submitted via Tools3000 in-app feedback relay/i.test(safeBody);

  // 1. 解析 Environment Snapshot JSON
  let envSnapshot = null;
  const envMatch = safeBody.match(/###\s*Environment Snapshot[\r\n]+```json[\r\n]+([\s\S]*?)```/i);
  if (envMatch) {
    try {
      const parsed = JSON.parse(envMatch[1]);
      if (parsed && typeof parsed === 'object') {
        envSnapshot = parsed;
      }
    } catch {}
  }

  // 2. 提取折叠诊断日志区与崩溃摘要区
  const logChunks = [];
  const detailsRegex = /<details>[\s\S]*?<\/details>/gi;
  let m;
  while ((m = detailsRegex.exec(safeBody)) !== null) {
    logChunks.push(m[0]);
  }
  const templateLogMatch = safeBody.match(
    /###\s*Logs or Screenshots[^\r\n]*[\r\n]+([\s\S]*?)(?=\n###\s|$)/i,
  );
  if (templateLogMatch) {
    logChunks.push(templateLogMatch[1]);
  }
  const logText = logChunks.join('\n').trim();

  // 3. 构造高信噪比核心语义区（剔除环境快照、日志区、附件图片 HTML）
  let coreBody = safeBody;
  // 截断 ### Diagnostic Logs / ### Environment Snapshot 之后的重型机器区块
  coreBody = coreBody.replace(/###\s*Environment Snapshot[\s\S]*$/i, '');
  coreBody = coreBody.replace(/###\s*Diagnostic Logs[\s\S]*$/i, '');
  coreBody = coreBody.replace(/<details>[\s\S]*?<\/details>/gi, ' ');
  coreBody = coreBody.replace(/###\s*Logs or Screenshots[^\r\n]*[\r\n]+[\s\S]*?(?=\n###\s|$)/gi, ' ');
  coreBody = coreBody.replace(/###\s*Screenshots\s*\(\d+\)[\s\S]*?(?=\n###\s|$)/gi, ' ');
  coreBody = coreBody.replace(/>\s*\[INFO\]\s*Submitted via Tools3000[^\r\n]*/gi, ' ');
  coreBody = coreBody.replace(/!\[[^\]]*\]\([^)]+\)/g, ' ');
  coreBody = coreBody.replace(/<img\b[^>]*>/gi, ' ');
  coreBody = coreBody.replace(/<sub>[\s\S]*?<\/sub>/gi, ' ');

  // 4. 按权威优先级提取用户软件版本号
  let reportedVersion = null;
  if (envSnapshot?.appVersion) {
    reportedVersion = parseSemver(String(envSnapshot.appVersion), {
      allowCompactTwoDigitMinor: true,
    });
  }

  // 网页 Issue 模板字段: ### Tools3000 Version / 软件版本
  if (!reportedVersion) {
    const tplVerMatch = safeBody.match(
      /###\s*Tools3000 Version[^\r\n]*[\r\n]+([^\r\n#][^\r\n]*)/i,
    );
    if (tplVerMatch && !/_No response_/i.test(tplVerMatch[1])) {
      reportedVersion = parseSemver(tplVerMatch[1], {
        allowCompactTwoDigitMinor: true,
      });
    }
  }

  // 兜底：从标题或核心描述提取显式版本标识（绝不误抓 Windows 10.0 / Build）
  if (!reportedVersion) {
    const explicitVer = `${safeTitle}\n${coreBody}`.match(
      /(?:tools3000\s*v?|版本[：:\s]*v?|version[：:\s]*v?|\bv)(\d\.\d{1,2}\.\d{1,3})/i,
    );
    if (explicitVer) {
      reportedVersion = parseSemver(explicitVer[1]);
    }
  }

  // 提取用于缺信息评估的纯用户自然语言内容（剥除模板标题和 _No response_）
  const narrativeText = coreBody
    .replace(/###\s*[^\r\n]+/g, ' ')
    .replace(/_No response_/gi, ' ')
    .replace(/\[[^\]]+\]\(https?:\/\/[^)]+\)/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();

  const hasAttachmentsOrImages =
    /!\[[^\]]*\]\([^)]+\)|<img\b[^>]*>|github\.com\/user-attachments\/files\//i.test(safeBody);

  return {
    isViaInApp,
    envSnapshot,
    portableMode: typeof envSnapshot?.portableMode === 'boolean' ? envSnapshot.portableMode : null,
    reportedVersion,
    coreText: `${safeTitle}\n${coreBody}`.trim(),
    narrativeText,
    logText,
    hasLogs: logText.replace(/[`\s]|text|_No response_/gi, '').length >= 24,
    hasAttachmentsOrImages,
  };
}

/**
 * 分类引擎：补齐缺失类型标签 + 精准匹配最多 2 个 area:* 模块标签 + 缺信息判断
 */
export function classifyIssue({ title = '', body = '', existingLabels = [] } = {}) {
  const sections = extractIssueSections(title, body);
  const existingSet = new Set(existingLabels.map((l) => String(l).toLowerCase()));
  const labelsToAdd = [];

  // 1. 推断缺失的基础类型标签（尊重已有标签，绝不强行覆盖）
  const hasTypeLabel =
    existingSet.has('bug') ||
    existingSet.has('enhancement') ||
    existingSet.has('performance') ||
    existingSet.has('question') ||
    existingSet.has('documentation');

  const lowerTitle = String(title || '').toLowerCase();
  let inferredType = null;
  if (/^\s*\[(?:perf|performance|memory)/i.test(title) || /(?:内存泄漏|内存飙升|cpu\s*占满|写放大|卡顿严重)/i.test(title)) {
    inferredType = 'performance';
  } else if (
    /^\s*\[(?:feat|feature|enhancement|rfc|proposal|建议|需求)/i.test(title) ||
    /(?:建议增加|能否增加|希望增加|希望支持|功能优化|功能建议|feature request)/i.test(title)
  ) {
    inferredType = 'enhancement';
  } else if (
    /^\s*\[(?:bug|fix|crash|问题|故障)/i.test(title) ||
    /(?:报错|崩溃|异常|失败|无响应|失灵|失效|无法|不工作|闪退|黑屏|黑底|贴不上|未去重)/i.test(title)
  ) {
    inferredType = 'bug';
  } else if (/^\s*\[(?:question|help|咨询)/i.test(title) || /(?:请问|怎么设置|如何使用|how to)/i.test(lowerTitle)) {
    inferredType = 'question';
  }

  if (!hasTypeLabel && inferredType) {
    labelsToAdd.push(inferredType);
    existingSet.add(inferredType);
  }

  const isFeatureRequest =
    existingSet.has('enhancement') && !existingSet.has('bug') && !existingSet.has('performance');
  const isBugOrPerf =
    existingSet.has('bug') || existingSet.has('performance') || inferredType === 'bug' || inferredType === 'performance';

  // 2. 基于权重打分匹配最相关的 area:* 模块（严格只在 coreText 中匹配，绝不被日志污染）
  const scores = [];
  for (const rule of AREA_CLASSIFICATION_RULES) {
    let score = 0;
    for (const rx of rule.strongPatterns) {
      if (rx.test(title)) score += 6;
      else if (rx.test(sections.coreText)) score += 4;
    }
    for (const rx of rule.weakPatterns || []) {
      if (rx.test(title)) score += 2;
      else if (rx.test(sections.coreText)) score += 1;
    }
    if (score >= 4) {
      scores.push({ label: rule.label, score });
    }
  }
  scores.sort((a, b) => b.score - a.score);

  const areaLabels = scores.slice(0, MAX_AREA_LABELS).map((s) => s.label);
  for (const lbl of areaLabels) {
    if (!existingSet.has(lbl.toLowerCase())) {
      labelsToAdd.push(lbl);
      existingSet.add(lbl.toLowerCase());
    }
  }

  // 3. 缺信息判断：仅对网页手工提交、既没版本号、又没日志/截图附件、且正文极短的 Bug 才温和提醒
  const needsInfo =
    isBugOrPerf &&
    !sections.isViaInApp &&
    !sections.reportedVersion &&
    !sections.hasLogs &&
    !sections.hasAttachmentsOrImages &&
    sections.narrativeText.length < 35;

  return {
    sections,
    isFeatureRequest,
    isBugOrPerf,
    areaLabels,
    labelsToAdd,
    needsInfo,
  };
}

/**
 * 已知已修复高发缺陷匹配 + 旧版本滞后检测
 */
export function matchKnownFixedIssue({
  title = '',
  sections,
  latestVersion,
  isFeatureRequest = false,
}) {
  if (isFeatureRequest) {
    return { kind: 'none', rule: null };
  }

  const reported = sections?.reportedVersion;
  if (!reported || !latestVersion) {
    return { kind: 'none', rule: null };
  }

  const latestParsed = parseSemver(latestVersion);
  if (!latestParsed || compareSemver(reported, latestParsed) >= 0) {
    return { kind: 'none', rule: null };
  }

  for (const rule of KNOWN_FIXED_RULES) {
    const maxAffected = parseSemver(rule.affectedMaxVersion);
    const fixedIn = parseSemver(rule.fixedInVersion);
    if (!maxAffected || !fixedIn) continue;
    // 用户报告版本 <= 影响上限，且最新正式版已经包含该修复
    if (compareSemver(reported, maxAffected) > 0) continue;
    if (compareSemver(latestParsed, fixedIn) < 0) continue;

    const matched = rule.match({
      title,
      coreText: sections.coreText,
      logText: rule.allowLogMatch ? sections.logText : '',
    });
    if (matched) {
      return { kind: 'known_fixed', rule };
    }
  }

  if (isVersionSignificantlyOutdated(reported, latestParsed)) {
    return { kind: 'outdated_general', rule: null };
  }

  return { kind: 'none', rule: null };
}

/**
 * 中英双语词元 + 中文 bigram 特征提取（零外部依赖，适合 GitHub Issue 查重参考）
 */
export function extractSimilarityTokens(text) {
  const tokens = new Set();
  const normalized = String(text || '')
    .toLowerCase()
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/https?:\/\/\S+/g, ' ');

  // 英文/技术标识符词元
  const words = normalized.match(/[a-z0-9_.-]{2,}/g) || [];
  for (const w of words) {
    const clean = w.replace(/^[._-]+|[._-]+$/g, '');
    if (clean.length < 2 || STOP_WORDS.has(clean) || /^\d+$/.test(clean)) continue;
    tokens.add(`w:${clean}`);
  }

  // 连续汉字 bigram
  const hanRuns = normalized.match(/[\u4e00-\u9fff]{2,}/g) || [];
  for (const run of hanRuns) {
    for (let i = 0; i < run.length - 1; i++) {
      tokens.add(`zh:${run.slice(i, i + 2)}`);
    }
  }

  return tokens;
}

function blendedTokenSimilarity(setA, setB) {
  if (setA.size === 0 || setB.size === 0) return 0;
  let inter = 0;
  for (const t of setA) {
    if (setB.has(t)) inter++;
  }
  const union = setA.size + setB.size - inter;
  if (union === 0) return 0;
  const jaccard = inter / union;
  const minSize = Math.min(setA.size, setB.size);
  // 短标题完整命中长标题核心短语时（至少共享 3 个有效特征词元），结合包含度避免被长标题长度过度稀释
  if (inter >= 3 && minSize >= 3) {
    const containment = inter / minSize;
    return Math.max(jaccard, jaccard * 0.45 + containment * 0.55);
  }
  return jaccard;
}

/**
 * 检索近期最相似的 1~3 条候选 Issue（严格排除 PR 与当前单本身，不擅自关单）
 */
export function findSimilarIssues(currentIssue, candidateIssues = [], { maxResults = 3 } = {}) {
  const curTitleTokens = extractSimilarityTokens(currentIssue.title || '');
  const curBodyTokens = extractSimilarityTokens(currentIssue.narrativeText || '');
  const curAreaSet = new Set((currentIssue.areaLabels || []).map((x) => x.toLowerCase()));

  const scored = [];
  for (const cand of candidateIssues) {
    if (!cand || cand.pull_request) continue;
    if (cand.number === currentIssue.number) continue;
    const candLabels = (cand.labels || []).map((l) =>
      typeof l === 'string' ? l.toLowerCase() : String(l?.name || '').toLowerCase(),
    );
    if (candLabels.includes('invalid') || candLabels.includes('duplicate')) continue;

    const candTitleTokens = extractSimilarityTokens(cand.title || '');
    const titleSim = blendedTokenSimilarity(curTitleTokens, candTitleTokens);
    const candSec = extractIssueSections(cand.title || '', cand.body || '');
    const bodySim = blendedTokenSimilarity(curBodyTokens, extractSimilarityTokens(candSec.narrativeText));

    let score = titleSim * 0.72 + bodySim * 0.28;
    // 领域一致时温和加权
    if (curAreaSet.size > 0 && candLabels.some((l) => curAreaSet.has(l))) {
      score += 0.05;
    }

    if (score >= SIMILAR_ISSUE_MIN_SCORE && titleSim >= 0.25) {
      scored.push({
        number: cand.number,
        title: String(cand.title || '').trim(),
        state: cand.state === 'closed' ? 'closed' : 'open',
        htmlUrl: cand.html_url || '',
        score: Number(score.toFixed(3)),
      });
    }
  }

  scored.sort((a, b) => {
    // 优先把高相似且已解决关闭的历史单排前面，便于用户立即获得参考
    if (Math.abs(b.score - a.score) > 0.06) return b.score - a.score;
    if (a.state !== b.state) return a.state === 'closed' ? -1 : 1;
    return b.number - a.number;
  });

  return scored.slice(0, maxResults);
}

/**
 * 拼装高信噪比、克制、中英双语的分诊回复评论（若无有效信息则返回 null，做到零废话不刷屏）
 */
export function buildTriageCommentMarkdown({
  issueAuthor,
  isViaInApp,
  reportedVersion,
  portableMode,
  latestVersion,
  fixMatch,
  needsInfo,
  similarIssues = [],
}) {
  const hasFixNotice = fixMatch && fixMatch.kind !== 'none';
  const hasSimilar = Array.isArray(similarIssues) && similarIssues.length > 0;
  if (!hasFixNotice && !needsInfo && !hasSimilar) {
    return null;
  }

  const links = buildDownloadLinks(latestVersion);
  const lines = [TRIAGE_COMMENT_MARKER];
  const greeting =
    !isViaInApp && issueAuthor ? `@${issueAuthor} ` : '';

  if (fixMatch?.kind === 'known_fixed' && fixMatch.rule) {
    const rule = fixMatch.rule;
    lines.push(`${greeting}**[自动排查 / Known Fix Available · ${links.tag}]**`);
    lines.push('');
    lines.push(
      `检测到您当前使用的版本为 \`v${reportedVersion.normalized}\`。${rule.zhSummary}`,
    );
    lines.push('');
    lines.push(rule.zhUpgradeNote);
    lines.push('');
    lines.push('**升级方式 / Upgrade Options:**');
    if (portableMode === true) {
      lines.push(
        `- **绿色便携版 (${links.tag})**：[CNB 中国大陆镜像](${links.portableCnbUrl}) | [加速直链下载](${links.portableMirrorUrl}) | [GitHub 官方下载](${links.portableGithubUrl})（解压覆盖程序目录，完整保留 \`data/\` 配置与数据）`,
      );
      lines.push(
        `- **标准安装版 (${links.tag})**：[CNB 中国大陆镜像](${links.setupCnbUrl}) | [加速直链下载](${links.setupMirrorUrl}) | [GitHub 官方下载](${links.setupGithubUrl})`,
      );
    } else {
      lines.push(
        `- **标准安装版 (${links.tag})**：[CNB 中国大陆镜像](${links.setupCnbUrl}) | [加速直链下载](${links.setupMirrorUrl}) | [GitHub 官方下载](${links.setupGithubUrl})（直接运行覆盖安装，完整保留全部配置与数据）`,
      );
      lines.push(
        `- **绿色便携版 (${links.tag})**：[CNB 中国大陆镜像](${links.portableCnbUrl}) | [加速直链下载](${links.portableMirrorUrl}) | [GitHub 官方下载](${links.portableGithubUrl})`,
      );
    }
    if (!rule.requiresManualOverwrite) {
      lines.push('- **应用内一键更新**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，或执行 `scoop update tools3000`。');
    }
    lines.push(`- **发行说明**：[查看 ${links.tag} Release Notes](${links.releasePageUrl})`);
    lines.push('');
    lines.push(
      '如果升级至最新版本后该问题仍然复现，请直接在本条 Issue 下留言说明，系统会自动解除等待验证标记并通知维护者继续跟进。',
    );
    lines.push('');
    lines.push(
      `> **English Summary:** Detected \`v${reportedVersion.normalized}\`. ${rule.enSummary} ${rule.enUpgradeNote} If the issue still persists after upgrading to [${links.tag}](${links.releasePageUrl}), simply reply below and we will follow up.`,
    );
  } else if (fixMatch?.kind === 'outdated_general') {
    lines.push(`${greeting}**[版本提示 / Newer Release Available · ${links.tag}]**`);
    lines.push('');
    lines.push(
      `检测到您当前使用的版本为 \`v${reportedVersion.normalized}\`，而最新正式版已更新至 **[${links.tag}](${links.releasePageUrl})**。近期版本包含大量稳定性、体验与兼容性修复，建议先升级到最新版本验证问题是否已解决：`,
    );
    lines.push('- **应用内一键更新**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`；');
    lines.push(
      `- **手动覆盖下载**：[CNB 安装版 (${links.tag})](${links.setupCnbUrl}) | [标准安装版 (${links.tag})](${links.setupMirrorUrl}) | [绿色便携版 (${links.tag})](${links.portableMirrorUrl}) | [GitHub Release](${links.releasePageUrl})`,
    );
    lines.push('');
    lines.push(
      '若升级到最新版后问题依然存在，欢迎直接留言告知，我们会第一时间跟进排查。',
    );
    lines.push('');
    lines.push(
      `> **English Summary:** You appear to be running \`v${reportedVersion.normalized}\`, while [${links.tag}](${links.releasePageUrl}) is now available. Please upgrade and reply here if the issue still reproduces on the latest release.`,
    );
  }

  if (needsInfo) {
    if (hasFixNotice) lines.push('');
    lines.push(`${hasFixNotice ? '' : greeting}**[补充信息引导 / More Information Needed]**`);
    lines.push('');
    lines.push('为了帮助我们更快复现并定位问题，方便补充以下任意一项信息吗？');
    lines.push('- 当前使用的 Tools3000 版本号（可在 `设置 -> 关于` 查看）与 Windows 版本；');
    lines.push('- 简短的复现步骤、截图，或直接使用软件内 `设置 -> 问题反馈` 一键导出脱敏诊断日志。');
    lines.push('');
    lines.push(
      '> **English:** To help us reproduce this faster, please share your Tools3000 version (`Settings -> About`), Windows version, minimal repro steps, or an exported sanitized diagnostic bundle from in-app Feedback.',
    );
  }

  if (hasSimilar) {
    if (hasFixNotice || needsInfo) lines.push('');
    lines.push('**[相关历史参考 / Potentially Related Issues]**');
    for (const item of similarIssues) {
      const stateBadge = item.state === 'closed' ? '[已解决/Closed]' : '[进行中/Open]';
      lines.push(`- #${item.number} ${stateBadge} ${item.title}`);
    }
  }

  return lines.join('\n');
}

/**
 * 处理新打开 / 重新打开的 Issue 事件（支持依赖注入 client 供测试全链路验证）
 */
export async function processIssueOpened({
  event,
  client,
  projectRoot = PROJECT_ROOT,
}) {
  const issue = event?.issue;
  if (!issue || issue.pull_request) {
    return { skipped: true, reason: 'not_an_issue' };
  }

  const authorLogin = String(issue.user?.login || '').toLowerCase();
  if (TRUSTED_BOT_LOGINS.has(authorLogin)) {
    return { skipped: true, reason: 'bot_author' };
  }

  const existingLabels = (issue.labels || []).map((l) =>
    typeof l === 'string' ? l : String(l?.name || ''),
  );
  if (existingLabels.some((l) => l.toLowerCase() === 'invalid')) {
    return { skipped: true, reason: 'invalid_issue' };
  }

  const classification = classifyIssue({
    title: issue.title,
    body: issue.body,
    existingLabels,
  });

  // 获取最新稳定版本号（在仓库 VERSION 与 GitHub 最新正式 Release 中取较高者，杜绝硬编码）
  const repoVer = readRepoVersion(projectRoot);
  const ghLatestTag = await client.getLatestStableReleaseTag();
  const ghLatestVer = ghLatestTag ? parseSemver(ghLatestTag)?.normalized : null;
  let latestVersion = ghLatestVer || repoVer;
  if (ghLatestVer && repoVer) {
    latestVersion = compareSemver(ghLatestVer, repoVer) >= 0 ? ghLatestVer : repoVer;
  }

  const fixMatch = matchKnownFixedIssue({
    title: issue.title,
    sections: classification.sections,
    latestVersion,
    isFeatureRequest: classification.isFeatureRequest,
  });

  const labelsToAdd = [...classification.labelsToAdd];
  if (fixMatch.kind === 'known_fixed') {
    if (fixMatch.rule?.areaLabel) labelsToAdd.push(fixMatch.rule.areaLabel);
    labelsToAdd.push('known-fixed', 'outdated-version', 'awaiting-verification');
  } else if (fixMatch.kind === 'outdated_general') {
    labelsToAdd.push('outdated-version', 'awaiting-verification');
  }

  if (classification.needsInfo && fixMatch.kind === 'none') {
    labelsToAdd.push('needs-info');
  }

  const existingLower = new Set(existingLabels.map((l) => l.toLowerCase()));
  const finalNewLabels = [...new Set(labelsToAdd)].filter(
    (l) => !existingLower.has(l.toLowerCase()),
  );

  // 检索近期相似历史单（仅当尚未被直接命中已知修复规则，或作为补充参考）
  let similarIssues = [];
  if (fixMatch.kind === 'none') {
    const recent = await client.listRecentIssues({ state: 'all', perPage: 80 });
    similarIssues = findSimilarIssues(
      {
        number: issue.number,
        title: issue.title,
        narrativeText: classification.sections.narrativeText,
        areaLabels: classification.areaLabels,
      },
      recent,
    );
  }

  if (finalNewLabels.length > 0) {
    await client.addLabels(issue.number, finalNewLabels, MANAGED_LABELS);
  }

  const commentBody = buildTriageCommentMarkdown({
    issueAuthor: issue.user?.login,
    isViaInApp: classification.sections.isViaInApp,
    reportedVersion: classification.sections.reportedVersion,
    portableMode: classification.sections.portableMode,
    latestVersion,
    fixMatch,
    needsInfo: classification.needsInfo && fixMatch.kind === 'none',
    similarIssues,
  });

  let commentResult = { posted: false, reason: 'silent_triage' };
  if (commentBody) {
    commentResult = await client.postCommentIfMarkerAbsent(issue.number, {
      marker: TRIAGE_COMMENT_MARKER,
      body: commentBody,
    });
  }

  return {
    skipped: false,
    issueNumber: issue.number,
    reportedVersion: classification.sections.reportedVersion?.normalized || null,
    latestVersion,
    fixMatchKind: fixMatch.kind,
    matchedRuleId: fixMatch.rule?.id || null,
    addedLabels: finalNewLabels,
    similarCount: similarIssues.length,
    commentPosted: commentResult.posted,
  };
}

/**
 * 当带有 needs-info / awaiting-verification 的 Issue 收到用户新追评时，
 * 自动移除等待标签让该 Issue 重新浮出水面进入维护者视线。
 */
export async function processIssueCommentReengagement({ event, client }) {
  const issue = event?.issue;
  const comment = event?.comment;
  if (!issue || !comment || issue.pull_request || issue.state !== 'open') {
    return { skipped: true, reason: 'not_open_issue_comment' };
  }

  const commenterLogin = String(comment.user?.login || '').toLowerCase();
  const commentBody = String(comment.body || '');
  if (
    TRUSTED_BOT_LOGINS.has(commenterLogin) ||
    commentBody.includes('<!-- tools3000-')
  ) {
    return { skipped: true, reason: 'bot_comment' };
  }

  const existingLabels = (issue.labels || []).map((l) =>
    typeof l === 'string' ? l : String(l?.name || ''),
  );
  const waitingLabels = existingLabels.filter((l) => {
    const low = l.toLowerCase();
    return low === 'needs-info' || low === 'awaiting-verification';
  });
  if (waitingLabels.length === 0) {
    return { skipped: true, reason: 'no_waiting_labels' };
  }

  const isViaInApp = existingLabels.some((l) => l.toLowerCase() === 'via-in-app');
  const isAuthorReply =
    commenterLogin &&
    commenterLogin === String(issue.user?.login || '').toLowerCase();
  const isMaintainer = MAINTAINER_ASSOCIATIONS.has(
    String(comment.author_association || 'NONE').toUpperCase(),
  );

  // 普通 Issue：仅发帖人回复解除等待（避免维护者追问把 needs-info 误删）；
  // via-in-app 匿名反馈：任意外部非维护者人类用户追评均可解除等待。
  const shouldClear = isViaInApp ? !isMaintainer : isAuthorReply;
  if (!shouldClear) {
    return { skipped: true, reason: 'maintainer_or_third_party_comment' };
  }

  const removed = [];
  for (const label of waitingLabels) {
    const res = await client.removeLabel(issue.number, label);
    if (res.removed) removed.push(label);
  }

  return {
    skipped: false,
    issueNumber: issue.number,
    removedLabels: removed,
  };
}

async function runCli() {
  const eventPath = process.env.GITHUB_EVENT_PATH;
  const eventName = process.env.GITHUB_EVENT_NAME || 'issues';
  const token = process.env.GITHUB_TOKEN;
  const repo = process.env.GITHUB_REPOSITORY;
  const dryRun = process.argv.includes('--dry-run');

  if (!eventPath || !fs.existsSync(eventPath)) {
    throw new Error('Missing GITHUB_EVENT_PATH');
  }

  const event = JSON.parse(fs.readFileSync(eventPath, 'utf8'));
  const client = createGitHubClient({ token, repo, dryRun });

  if (eventName === 'issue_comment') {
    const res = await processIssueCommentReengagement({ event, client });
    console.log(`[OK] Issue re-engagement check complete: ${JSON.stringify(res)}`);
    return;
  }

  const res = await processIssueOpened({ event, client });
  console.log(`[OK] Issue triage complete: ${JSON.stringify(res)}`);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;

if (isEntrypoint && process.argv.includes('--run-github-event')) {
  runCli().catch((err) => {
    console.error(`[ERROR] ${err?.message || err}`);
    process.exit(1);
  });
}
