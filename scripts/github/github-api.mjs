/**
 * github-api.mjs — Tools3000 GitHub Actions 统一 REST 传输层与幂等原语
 *
 * 设计准则：
 *   1. 零第三方依赖（基于 Node 20/22 原生 fetch），适合 sparse-checkout 毫秒级启动；
 *   2. 统一认证头、API 版本头、限流/瞬时网络抖动有界退避重试；
 *   3. 提供标签自动补齐（ensureLabelsExist）与 HTML 隐形标记幂等评论（upsertMarkedComment），
 *      彻底杜绝因标签未预建报 422 或重复事件刷屏评论。
 */

const DEFAULT_API_ORIGIN = 'https://api.github.com';
const API_VERSION = '2022-11-28';
const USER_AGENT = 'Tools3000-GitHub-Automation/1.0';
const RETRYABLE_STATUSES = new Set([429, 500, 502, 503, 504]);
const MAX_RETRY_ATTEMPTS = 3;

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function createGitHubClient({
  token,
  repo,
  apiOrigin = DEFAULT_API_ORIGIN,
  fetchImpl = globalThis.fetch,
  dryRun = false,
} = {}) {
  if (!repo || !String(repo).includes('/')) {
    throw new Error(`Invalid GitHub repository identifier: ${repo}`);
  }
  if (!token && !dryRun) {
    throw new Error('Missing GITHUB_TOKEN');
  }

  const baseUrl = `${apiOrigin.replace(/\/+$/, '')}/repos/${repo}`;

  async function request(pathOrUrl, { method = 'GET', body = undefined } = {}) {
    const url = /^https?:\/\//i.test(pathOrUrl)
      ? pathOrUrl
      : `${baseUrl}${pathOrUrl.startsWith('/') ? '' : '/'}${pathOrUrl}`;

    if (dryRun && method !== 'GET') {
      return {
        ok: true,
        status: 200,
        dryRun: true,
        json: { id: 0, dryRun: true },
        text: '{"dryRun":true}',
      };
    }

    let lastResponse = null;
    for (let attempt = 1; attempt <= MAX_RETRY_ATTEMPTS; attempt++) {
      try {
        const headers = {
          Accept: 'application/vnd.github+json',
          'X-GitHub-Api-Version': API_VERSION,
          'User-Agent': USER_AGENT,
        };
        if (token) {
          headers.Authorization = `Bearer ${token}`;
        }
        if (body !== undefined) {
          headers['Content-Type'] = 'application/json';
        }

        const res = await fetchImpl(url, {
          method,
          headers,
          body: body !== undefined ? JSON.stringify(body) : undefined,
        });
        const text = await res.text();
        let json = null;
        try {
          json = text ? JSON.parse(text) : null;
        } catch {}

        lastResponse = { ok: res.ok, status: res.status, json, text };
        if (res.ok || !RETRYABLE_STATUSES.has(res.status) || attempt === MAX_RETRY_ATTEMPTS) {
          return lastResponse;
        }
      } catch (err) {
        if (attempt === MAX_RETRY_ATTEMPTS) {
          throw err;
        }
      }
      await sleep(300 * attempt);
    }
    return lastResponse;
  }

  async function ensureLabelsExist(labelNames, labelCatalog) {
    const uniqueNames = [...new Set(labelNames.filter(Boolean))];
    if (uniqueNames.length === 0) return;

    const existing = new Set();
    const listRes = await request('/labels?per_page=100');
    if (listRes.ok && Array.isArray(listRes.json)) {
      for (const item of listRes.json) {
        if (item?.name) existing.add(String(item.name).toLowerCase());
      }
    }

    for (const name of uniqueNames) {
      if (existing.has(name.toLowerCase())) continue;
      const spec = labelCatalog[name] || {
        color: '5319e7',
        description: `Tools3000 automated label (${name})`,
      };
      const createRes = await request('/labels', {
        method: 'POST',
        body: {
          name,
          color: String(spec.color || '5319e7').replace(/^#/, ''),
          description: String(spec.description || '').slice(0, 100),
        },
      });
      // 422 already_exists 属于并发竞态正常幂等
      if (!createRes.ok && createRes.status !== 422) {
        console.log(`[WARN] Failed to create label "${name}": HTTP ${createRes.status}`);
      } else {
        existing.add(name.toLowerCase());
      }
    }
  }

  async function listIssueComments(issueNumber, { perPage = 100 } = {}) {
    const res = await request(`/issues/${issueNumber}/comments?per_page=${perPage}`);
    if (!res.ok || !Array.isArray(res.json)) return [];
    return res.json;
  }

  async function postCommentIfMarkerAbsent(issueNumber, { marker, body }) {
    if (!marker || !body) return { posted: false, reason: 'empty' };
    const comments = await listIssueComments(issueNumber);
    const existing = comments.find(
      (c) => typeof c?.body === 'string' && c.body.includes(marker),
    );
    if (existing) {
      return { posted: false, reason: 'marker_exists', commentId: existing.id };
    }
    const postRes = await request(`/issues/${issueNumber}/comments`, {
      method: 'POST',
      body: { body },
    });
    if (!postRes.ok) {
      throw new Error(
        `Failed to post comment on #${issueNumber}: HTTP ${postRes.status} ${postRes.text}`,
      );
    }
    return { posted: true, commentId: postRes.json?.id ?? 0 };
  }

  async function addLabels(issueNumber, labels, labelCatalog = {}) {
    const unique = [...new Set(labels.filter(Boolean))];
    if (unique.length === 0) return { ok: true, added: [] };
    await ensureLabelsExist(unique, labelCatalog);
    const res = await request(`/issues/${issueNumber}/labels`, {
      method: 'POST',
      body: { labels: unique },
    });
    if (!res.ok) {
      throw new Error(
        `Failed to add labels [${unique.join(', ')}] on #${issueNumber}: HTTP ${res.status} ${res.text}`,
      );
    }
    return { ok: true, added: unique };
  }

  async function removeLabel(issueNumber, labelName) {
    if (!labelName) return { ok: true, removed: false };
    const encoded = encodeURIComponent(labelName);
    const res = await request(`/issues/${issueNumber}/labels/${encoded}`, {
      method: 'DELETE',
    });
    if (res.status === 404) {
      return { ok: true, removed: false };
    }
    if (!res.ok) {
      throw new Error(
        `Failed to remove label "${labelName}" on #${issueNumber}: HTTP ${res.status} ${res.text}`,
      );
    }
    return { ok: true, removed: true };
  }

  async function updateIssue(issueNumber, patch) {
    const res = await request(`/issues/${issueNumber}`, {
      method: 'PATCH',
      body: patch,
    });
    if (!res.ok) {
      throw new Error(
        `Failed to update issue #${issueNumber}: HTTP ${res.status} ${res.text}`,
      );
    }
    return res.json;
  }

  async function lockIssue(issueNumber, lockReason = 'spam') {
    const res = await request(`/issues/${issueNumber}/lock`, {
      method: 'PUT',
      body: { lock_reason: lockReason },
    });
    if (!res.ok && res.status !== 404) {
      throw new Error(
        `Failed to lock issue #${issueNumber}: HTTP ${res.status} ${res.text}`,
      );
    }
    return { ok: true };
  }

  async function getIssue(issueNumber) {
    const res = await request(`/issues/${issueNumber}`);
    if (!res.ok) return null;
    return res.json;
  }

  async function listRecentIssues({ state = 'all', perPage = 80 } = {}) {
    const res = await request(
      `/issues?state=${encodeURIComponent(state)}&sort=updated&direction=desc&per_page=${perPage}`,
    );
    if (!res.ok || !Array.isArray(res.json)) return [];
    // GitHub /issues 接口会混入 PR，这里严格过滤，彻底不碰 PR
    return res.json.filter((item) => !item?.pull_request);
  }

  async function getLatestStableReleaseTag() {
    const res = await request('/releases/latest');
    if (!res.ok || !res.json?.tag_name) return null;
    return String(res.json.tag_name).trim();
  }

  return {
    request,
    ensureLabelsExist,
    listIssueComments,
    postCommentIfMarkerAbsent,
    addLabels,
    removeLabel,
    updateIssue,
    lockIssue,
    getIssue,
    listRecentIssues,
    getLatestStableReleaseTag,
  };
}
