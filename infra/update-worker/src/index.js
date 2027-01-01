// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 Zero-PII Update Cache Gateway & Aggregate Active Counter
// Host: https://api.tools3000.org
//
// Copyright (c) 2026 Yy1 (yuan278501381). GPL-3.0 License.
//
// Privacy Contract (Auditable by Source & Packet Capture):
// - Zero IP reads, zero IP storage, zero request logs, zero cookies, zero device IDs.
// - Daily / Weekly / Monthly deduplication happens strictly on the client via local dates.
// - Four physically decoupled low-entropy slots (/v1/latest, /v1/env, /v1/mod, /v1/pref) never share
//   identifying cross-slot dimensions and are immediately decomposed into single-dimension counts.
// ─────────────────────────────────────────────────────────────────────────────

import {
  MAX_IMAGE_DIM,
  MAX_IMAGE_PIXELS,
  MAX_ANIM_DIM,
  MAX_ANIM_PIXELS,
  MAX_ANIM_FRAMES,
  MAX_JPEG_ICC_BYTES,
  MAX_MP4_METADATA_BYTES,
  WEBM_TAIL_SCAN_BYTES,
  containsArchiveMagic,
  validateAndSanitizeFeedbackMedia,
} from './media_security.js';

import {
  DEFAULT_OWNER,
  DEFAULT_REPO,
  DEFAULT_CACHE_TTL_SEC,
  POLICY_EDGE_CACHE_TTL_SEC,
  ROLLOUT_POLICY_SCHEMA_VERSION,
  MAX_PLAUSIBLE_MAJOR_VERSION,
  MAX_RELEASE_BODY_CHARS,
  MAX_HALT_REASON_CHARS,
  RELEASE_CACHE_KEY,
  BETA_RELEASE_CACHE_KEY,
  ROLLOUT_POLICY_CACHE_KEY,
  PUBLIC_STATS_CACHE_URL,
  ALLOWED_R2_PUBLIC_ORIGINS,
  SEMVER_RE,
  PRERELEASE_SUFFIX_RE,
  ALLOWED_UPDATE_CHANNELS,
  ALLOWED_UPDATE_CAPS,
  ALLOWED_POLICY_CHANNELS,
  ALLOWED_ROLLOUT_ADMIN_ACTIONS,
  resolveTrustedR2PublicOrigin,
  isSafeReleasePathSegment,
  parsePlausibleSemVer,
  isPreReleaseSemVer,
  normalizeReleaseTag,
  isTrustedReleaseUrl,
  sanitizeReleasePayload,
  enrichReleaseAssetsWithMirror,
  validateReleaseAssetsComplete,
  parseTagFromReleaseRedirect,
  buildReleasePayloadFromChecksums,
  parseLatestRequestMode,
  getReleaseEdgeCacheUrl,
  getAllReleaseEdgeCacheUrls,
  purgeAllReleaseEdgeCaches,
  sanitizeHaltReason,
  parseRolloutPolicyRow,
  parseBetaPolicyRow,
  summarizeRolloutPolicy,
  summarizeBetaPolicy,
  composeLatestPolicyResponse,
  shouldTagFeedbackAsBeta,
  readCacheRowFromD1,
  readPolicyStateFromD1,
  resolveBetaPolicyWithCache,
  refreshBetaReleaseInD1,
  handleAdminRollout,
} from './rollout_policy.js';

export {
  MAX_IMAGE_DIM,
  MAX_IMAGE_PIXELS,
  MAX_ANIM_DIM,
  MAX_ANIM_PIXELS,
  MAX_ANIM_FRAMES,
  MAX_JPEG_ICC_BYTES,
  MAX_MP4_METADATA_BYTES,
  WEBM_TAIL_SCAN_BYTES,
  containsArchiveMagic,
  validateAndSanitizeFeedbackMedia,
  RELEASE_CACHE_KEY,
  BETA_RELEASE_CACHE_KEY,
  ROLLOUT_POLICY_CACHE_KEY,
  POLICY_EDGE_CACHE_TTL_SEC,
  ROLLOUT_POLICY_SCHEMA_VERSION,
  ALLOWED_R2_PUBLIC_ORIGINS,
  SEMVER_RE,
  PRERELEASE_SUFFIX_RE,
  ALLOWED_UPDATE_CHANNELS,
  ALLOWED_UPDATE_CAPS,
  ALLOWED_POLICY_CHANNELS,
  ALLOWED_ROLLOUT_ADMIN_ACTIONS,
  resolveTrustedR2PublicOrigin,
  parsePlausibleSemVer,
  isPreReleaseSemVer,
  normalizeReleaseTag,
  isTrustedReleaseUrl,
  sanitizeReleasePayload,
  enrichReleaseAssetsWithMirror,
  validateReleaseAssetsComplete,
  parseTagFromReleaseRedirect,
  buildReleasePayloadFromChecksums,
  parseLatestRequestMode,
  getReleaseEdgeCacheUrl,
  getAllReleaseEdgeCacheUrls,
  purgeAllReleaseEdgeCaches,
  sanitizeHaltReason,
  parseRolloutPolicyRow,
  parseBetaPolicyRow,
  summarizeRolloutPolicy,
  summarizeBetaPolicy,
  composeLatestPolicyResponse,
  shouldTagFeedbackAsBeta,
  readPolicyStateFromD1,
  resolveBetaPolicyWithCache,
  refreshBetaReleaseInD1,
  handleAdminRollout,
};

export const ALLOWED_ARCH = new Set(['x64', 'arm64']);
export const ALLOWED_OS = new Set(['w10', 'w11', 'ws']);
const FUTURE_OS_RE = /^(w(1[0-9]|2[0-9])|ws)$/;
export function isAllowedOsClass(os) {
  return typeof os === 'string' && FUTURE_OS_RE.test(os);
}
export const ALLOWED_LANG = new Set([
  'zh', 'zh-tw', 'en', 'ja', 'ko', 'ru', 'pt-br', 'es',
  'de', 'fr', 'pl', 'tr', 'vi', 'it', 'id', 'ar',
]);
export const ALLOWED_OS_LANG = new Set([
  'zh', 'zh-tw', 'en', 'ja', 'ko', 'ru', 'pt', 'es',
  'de', 'fr', 'pl', 'tr', 'vi', 'it', 'id', 'ar',
  'uk', 'nl', 'cs', 'th', 'hi', 'sv', 'hu', 'he', 'fa', 'other',
]);
export const ALLOWED_PKG = new Set(['setup', 'portable', 'scoop', 'winget']);

// Slot 2 (/v1/env) strict whitelists — coarse static environment buckets only
export const ALLOWED_DISK = new Set(['ssd', 'hdd', 'mix']);
export const ALLOWED_MONITORS = new Set(['1', '2', '3p']);
export const ALLOWED_DPI = new Set(['100', '125_150', '175p']);
export const ALLOWED_RAM = new Set(['le8', '16', '32', 'gt32']);
export const ALLOWED_THEME = new Set(['light', 'dark', 'system']);
export const ALLOWED_ADMIN = new Set(['0', '1']);

// Slot 3 (/v1/mod) strict whitelists — 72h steady-state built-in modules & engine tiers
// Single Source of Truth for built-in modules: when adding future built-in modules,
// append one entry with an incremented `since` catalog revision so adoption-rate denominators
// count only installs whose catalog includes that module (zero cross-version dilution).
export const MODULE_CATALOG = Object.freeze({
  cap: { since: 1, zh: '截图与录屏', en: 'Capture & Recorder' },
  sch: { since: 1, zh: '极速文件搜索', en: 'Omni File Search' },
  clp: { since: 1, zh: '剪贴板历史', en: 'Clipboard History' },
  gst: { since: 1, zh: '鼠标手势', en: 'Mouse Gestures' },
  dlg: { since: 1, zh: '文件对话框助手', en: 'Dialog Enhancer' },
  kc:  { since: 1, zh: '屏幕按键显示', en: 'Keycast Overlay' },
  sp:  { since: 1, zh: '鼠标演示与特效', en: 'Mouse Spotlight' },
  te:  { since: 1, zh: '文本扩展器', en: 'Text Expander' },
  wm:  { since: 1, zh: '窗口管理套件', en: 'Window Manager' },
  cl:  { since: 1, zh: '键盘映射', en: 'Keyboard Remapper' },
  ql:  { since: 1, zh: '空格快速预览', en: 'Spacebar QuickLook' },
  rb:  { since: 1, zh: '远程协助增强', en: 'Remote Boost' },
  fl:  { since: 1, zh: '文件占用解锁', en: 'File Locksmith' },
  pv:  { since: 1, zh: 'Picasa 图片查看器', en: 'Picasa Viewer' },
  td:  { since: 3, zh: '待办清单 (To Do)', en: 'To Do List' },
  // 窗口管理套件 (WindowKit) 8 大细分子模块开关（since: 2，按 c>=2 样本独立计算分母，零跨版本稀释）
  wm_sz:   { since: 2, parent: 'wm', zh: '屏幕分区停靠 (SnapZones)', en: 'SnapZones' },
  wm_ws:   { since: 2, parent: 'wm', zh: '工作区快照 (Workspaces)', en: 'Workspaces' },
  wm_qs:   { since: 2, parent: 'wm', zh: 'Alt+Tab 快速切窗增强', en: 'Alt+Tab Quick Switch' },
  wm_top:  { since: 2, parent: 'wm', zh: '窗口置顶 (Always on Top)', en: 'Always on Top' },
  wm_op:   { since: 2, parent: 'wm', zh: '窗口透明度调节', en: 'Window Opacity' },
  wm_drag: { since: 2, parent: 'wm', zh: 'Alt 随处拖移与缩放', en: 'Alt-Drag Move & Resize' },
  wm_fb:   { since: 2, parent: 'wm', zh: '焦点窗口高亮边框', en: 'Focus Border' },
  wm_mm:   { since: 2, parent: 'wm', zh: '多屏与新窗自动居中', en: 'Multi-Monitor & Auto-Center' },
  // 细粒度子功能真实月活分布（since: 4，按 c>=4 样本独立计算分母，仅记录当月是否真实触发过）
  use_cap:   { since: 4, kind: 'usage', coreModule: 'cap', primaryUsageOf: 'cap', zh: '截图 (区域/窗口/长截屏/贴图)', en: 'Screenshot & Pin' },
  use_rec:   { since: 4, kind: 'usage', coreModule: 'cap', zh: '屏幕录制 (视频/GIF)', en: 'Screen Recording' },
  use_ocr:   { since: 4, kind: 'usage', coreModule: 'cap', zh: 'OCR 文字识别', en: 'OCR Text Recognition' },
  use_tr:    { since: 4, kind: 'usage', coreModule: 'cap', zh: '划词与截屏原位翻译', en: 'In-Place & Capture Translate' },
  use_pq:    { since: 4, kind: 'usage', coreModule: 'clp', zh: '剪贴板粘贴队列', en: 'Clipboard Paste Queue' },
  use_fm_3p: { since: 4, kind: 'usage', zh: '第三方文件管理器适配', en: '3rd-Party File Manager Integration' },
  use_draw:  { since: 4, kind: 'usage', coreModule: 'cap', zh: '屏幕实时画图与标注', en: 'Screen Drawing & Annotation' },
  use_wf:    { since: 4, kind: 'usage', zh: '动作流与超级面板', en: 'Workflows & Super Panel' },
  // 细粒度子功能真实月活分布二期（since: 5，按 c>=5 样本独立计算分母，仅记录当月是否真实触发过）
  use_pin:       { since: 5, kind: 'usage', coreModule: 'cap', zh: '桌面贴图 (F3)', en: 'Desktop Pin (F3)' },
  use_scroll:    { since: 5, kind: 'usage', coreModule: 'cap', zh: '长截图与全向拼接', en: 'Scrolling & 2D Pan Capture' },
  use_collage:   { since: 5, kind: 'usage', coreModule: 'cap', zh: '多图拼图工作台', en: 'Collage Workbench' },
  use_sch_ft:    { since: 5, kind: 'usage', coreModule: 'sch', zh: '正文全文检索 (content:)', en: 'Full-Text Content Search' },
  use_sch_pin:   { since: 5, kind: 'usage', coreModule: 'sch', zh: '搜索快捷启动固定项', en: 'Search Quick-Launch Pins' },
  use_hc:        { since: 5, kind: 'usage', coreModule: 'gst', zh: '屏幕触发角与贴边', en: 'Hot Corners & Edges' },
  use_tr_win:    { since: 5, kind: 'usage', zh: '独立多引擎翻译工作台', en: 'Standalone Multi-Engine Translator' },
  use_cli_mcp:   { since: 5, kind: 'usage', zh: '外部 CLI 与 AI MCP 管道', en: 'External CLI & AI MCP Pipe' },
  use_clp_trash: { since: 5, kind: 'usage', coreModule: 'clp', zh: '剪贴板回收站还原', en: 'Clipboard Trash Restore' },
  // 细粒度子功能真实月活分布三期（since: 6，按 c>=6 样本独立计算分母，覆盖全 14 核心模块真实使用 + 进阶功能）
  use_sch:        { since: 6, kind: 'usage', coreModule: 'sch', primaryUsageOf: 'sch', zh: '全局快速搜索使用', en: 'Omni Search Usage' },
  use_clp:        { since: 6, kind: 'usage', coreModule: 'clp', primaryUsageOf: 'clp', zh: '剪贴板历史呼出与粘贴', en: 'Clipboard History Usage' },
  use_gst:        { since: 6, kind: 'usage', coreModule: 'gst', primaryUsageOf: 'gst', zh: '鼠标手势触发', en: 'Mouse Gestures Trigger' },
  use_dlg:        { since: 6, kind: 'usage', coreModule: 'dlg', primaryUsageOf: 'dlg', zh: '文件对话框快捷跳转', en: 'Dialog Enhancer Jump' },
  use_te:         { since: 6, kind: 'usage', coreModule: 'te', primaryUsageOf: 'te', zh: '文本扩展器短语展开', en: 'Text Expander Trigger' },
  use_ql:         { since: 6, kind: 'usage', coreModule: 'ql', primaryUsageOf: 'ql', zh: '空格快速预览文件', en: 'QuickLook File Preview' },
  use_pv:         { since: 6, kind: 'usage', coreModule: 'pv', primaryUsageOf: 'pv', zh: 'Picasa 看图器打开', en: 'Picasa Viewer Open' },
  use_td:         { since: 6, kind: 'usage', coreModule: 'td', primaryUsageOf: 'td', zh: '待办清单 (To Do) 使用', en: 'To Do List Usage' },
  use_cl:         { since: 6, kind: 'usage', coreModule: 'cl', primaryUsageOf: 'cl', zh: '键盘映射规则触发', en: 'Keyboard Remapper Trigger' },
  use_fl:         { since: 6, kind: 'usage', coreModule: 'fl', primaryUsageOf: 'fl', zh: '文件占用解锁查询', en: 'File Locksmith Inspect' },
  use_sp:         { since: 6, kind: 'usage', coreModule: 'sp', primaryUsageOf: 'sp', zh: '聚光灯与鼠标特效触发', en: 'Spotlight & Mouse FX Trigger' },
  use_kc:         { since: 6, kind: 'usage', coreModule: 'kc', primaryUsageOf: 'kc', zh: '屏幕按键回显触发', en: 'Keycast OSD Trigger' },
  use_rb:         { since: 6, kind: 'usage', coreModule: 'rb', primaryUsageOf: 'rb', zh: '远程协助增强生效', en: 'Remote Boost Activation' },
  use_inpaint:    { since: 6, kind: 'usage', coreModule: 'cap', zh: 'AI 无痕擦除 (MI-GAN)', en: 'AI Inpaint Eraser (MI-GAN)' },
  use_cap_beauty: { since: 6, kind: 'usage', coreModule: 'cap', zh: '截图美化外壳导出', en: 'Screenshot Beauty Frame' },
  use_pin_live:   { since: 6, kind: 'usage', coreModule: 'cap', zh: '贴图原位实况选字', en: 'Pin Live Text Selection' },
  use_ev_ipc:     { since: 6, kind: 'usage', coreModule: 'sch', zh: 'Everything 1.4 外部协议桥接', en: 'Everything 1.4 External IPC Bridge' },
  use_superpanel: { since: 6, kind: 'usage', zh: '上下文超级面板呼出', en: 'Context Super Panel' },
  use_backup:     { since: 6, kind: 'usage', zh: '云端/本地配置自动备份', en: 'Auto Config Backup' },
});
export const CURRENT_MODULE_CATALOG_REV = 6;
export const ALLOWED_MODULES = new Set(Object.keys(MODULE_CATALOG));
export const ALLOWED_OCR = new Set(['none', 'winml_gpu', 'winml_cpu', 'opencv']);
export const ALLOWED_INDEX = new Set(['off', 'lt500k', '500k_2m', 'gt2m']);
export const MAX_MODULES_PER_REQUEST = 96;
const MAX_MODULE_CATALOG_REV = 99;

// Slot 4 (/v1/pref) strict whitelists — 72h steady-state core default preferences & coarse Windows Region
export const ALLOWED_PREF_SEARCH_HOME = new Set(['files', 'launcher', 'recent']);
export const ALLOWED_PREF_CAPTURE_POST = new Set(['toolbar', 'pin', 'copy', 'ocr', 'translate']);
export const ALLOWED_PREF_CAPTURE_GRAN = new Set(['std', 'fine', 'off']);
export const ALLOWED_PREF_WIN_S = new Set(['0', '1']);
export const ALLOWED_PREF_TRANSLATE_MODE = new Set(['free', 'byok', 'local']);
export const ALLOWED_PREF_SEARCH_MEM = new Set(['full', 'trim', 'stop']);
export const ALLOWED_PREF_SURFACE_MATERIAL = new Set(['mica', 'acrylic', 'solid']);
export const ALLOWED_PREF_REGION = new Set([
  'cn', 'us', 'tw', 'hk', 'jp', 'kr', 'de', 'fr', 'gb', 'ru',
  'br', 'es', 'it', 'pl', 'tr', 'vn', 'id', 'in', 'ca', 'au', 'other',
]);

export const DOWNLOAD_MIRROR_HOST = 'dl.tools3000.org';
export const ALLOWED_CNB_MIRROR_REPOS = new Set(['yuan278501381/Tools3000']);
const DEFAULT_CNB_PROBE_TIMEOUT_MS = 1200;
const CNB_PROBE_HIT_TTL_SEC = 86400;
const CNB_PROBE_MISS_TTL_SEC = 60;
const MIRROR_TAG_RE = /^v\d{1,2}\.\d{1,3}\.\d{1,3}(?:-[A-Za-z0-9._-]{1,32})?$/;
const MIRROR_ASSET_NAME_RE = /^(?:Tools3000-[A-Za-z0-9._-]{1,96}\.(?:exe|zip)|SHA256SUMS\.txt(?:\.sig)?)$/;
const SAFE_RANGE_HEADER_RE = /^bytes=\d*-\d*(?:,\s*\d*-\d*)*$/;

/**
 * 解析并白名单校验 CNB 中国大陆条件跳转配置（默认关闭，支持通过 CNB_REDIRECT_ENABLED 一键秒级回滚）。
 */
export function resolveCnbMirrorConfig(env) {
  const rawEnabled = String((env && env.CNB_REDIRECT_ENABLED) || '').trim().toLowerCase();
  const enabled = rawEnabled === 'true' || rawEnabled === '1';
  const rawRepo = String((env && env.CNB_MIRROR_REPO) || `${DEFAULT_OWNER}/${DEFAULT_REPO}`).trim();
  const repo = ALLOWED_CNB_MIRROR_REPOS.has(rawRepo) ? rawRepo : '';
  const rawTimeout = Number.parseInt(String((env && env.CNB_PROBE_TIMEOUT_MS) || ''), 10);
  const probeTimeoutMs = Number.isFinite(rawTimeout) && rawTimeout >= 300 && rawTimeout <= 5000
    ? rawTimeout
    : DEFAULT_CNB_PROBE_TIMEOUT_MS;
  return {
    enabled: enabled && Boolean(repo),
    repo,
    probeTimeoutMs,
  };
}

/**
 * 无状态边缘区域提示（仅输出 'cn' 或 'global' 两个极低熵值，零 IP 读取、零日志、零存储）：
 * - 仅中国大陆直连流量返回 'cn'；港澳台、日韩、欧美、东南亚及海外代理出口一律返回 'global'。
 */
export function resolveEdgeRegionHint(request) {
  const country = String(
    (request && request.cf && request.cf.country)
      || (request && request.headers && request.headers.get('cf-ipcountry'))
      || ''
  ).trim().toUpperCase();
  return country === 'CN' ? 'cn' : 'global';
}

/**
 * 判定本次下载请求是否应尝试 CNB 中国大陆条件 302 跳转：
 * - 仅对 .exe/.zip 大文件开启，小文件 SHA256SUMS.txt 与 .sig 恒走 CF Edge Cache 200 直吐（保老客户端 3.5s 验签稳健）；
 * - 仅读取 Cloudflare 无状态国家码（零 IP 读取、零落盘）；支持 ?origin=github / ?mirror=cf 排障逃生口。
 */
export function shouldAttemptCnbRedirect(request, parsed, cnbConfig) {
  if (!cnbConfig || !cnbConfig.enabled || !parsed || !parsed.isBinary) {
    return false;
  }
  try {
    const reqUrl = new URL(request.url);
    const originParam = (reqUrl.searchParams.get('origin') || '').trim().toLowerCase();
    const mirrorParam = (reqUrl.searchParams.get('mirror') || '').trim().toLowerCase();
    if (originParam === 'github' || mirrorParam === 'cf') {
      return false;
    }
  } catch {
    // ignore malformed URL
  }
  return resolveEdgeRegionHint(request) === 'cn';
}

function getCnbProbeCacheRequest(repo, tag, fileName) {
  return new Request(
    `https://${DOWNLOAD_MIRROR_HOST}/__internal/cnb-probe/${encodeURIComponent(repo)}/${encodeURIComponent(tag)}/${encodeURIComponent(fileName)}`
  );
}

const UNTRUSTED_CNB_REDIRECT_PATH_RE = /(?:^|\/)(?:login|auth|signin|sign-in|sso|oauth|captcha|waf|challenge|forbidden|error)(?:\/|$|\?)|\.x?html?$/i;

/**
 * 校验 CNB 探活 301/302/307/308 Location 是否归属可信 CNB / 腾讯云对象存储下载域，
 * 严防跳转至 /login、/auth 或风控 HTML 页面导致误判假阳性并污染 24h Edge Cache。
 */
export function isTrustedCnbProbeLocation(location) {
  const raw = String(location || '').trim();
  if (!raw || raw.length > 2048) {
    return false;
  }
  let parsed;
  try {
    parsed = new URL(raw);
  } catch {
    return false;
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password) {
    return false;
  }
  const host = parsed.hostname.toLowerCase();
  const isTrustedHost =
    host === 'cnb.cool'
    || host.endsWith('.cnb.cool')
    || host.endsWith('.myqcloud.com')
    || host.endsWith('.tencentcos.cn');
  if (!isTrustedHost) {
    return false;
  }
  const pathLower = parsed.pathname.toLowerCase();
  if (UNTRUSTED_CNB_REDIRECT_PATH_RE.test(pathLower)) {
    return false;
  }
  return true;
}

/**
 * 带 Edge Cache 记忆的 CNB 资产探活：
 * - 热命中 0ms 直接决策，避免拖垮在野老版本客户端 2.5s 探测窗口；
 * - 200 要求非 HTML 且（若携带 content-length）必须 > 0；301/302/307/308 要求 Location 归属可信 CNB/COS 下载域（排除 /login /auth / HTML 跳转）；
 * - 命中记录 24h hit 缓存，返回 404 时记录 60s miss 负缓存，超时/5xx/假阳性不缓存并无缝回退 CF 流式代理。
 */
async function probeCnbAssetAvailable(cnbUrl, repo, tag, fileName, timeoutMs, ctx, fetchImpl, edgeCache) {
  const cacheReq = edgeCache ? getCnbProbeCacheRequest(repo, tag, fileName) : null;
  if (edgeCache && cacheReq) {
    try {
      const cached = await edgeCache.match(cacheReq);
      if (cached) {
        const verdict = (await cached.text()).trim();
        if (verdict === 'hit') return true;
        if (verdict === 'miss') return false;
      }
    } catch {
      // ignore cache read error
    }
  }

  const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
  const timer = controller ? setTimeout(() => controller.abort(), timeoutMs) : null;
  let resp;
  try {
    resp = await fetchImpl(cnbUrl, {
      method: 'HEAD',
      headers: {
        'user-agent': 'Tools3000-Download-Mirror-Probe/1.0',
        accept: '*/*',
      },
      redirect: 'manual',
      ...(controller ? { signal: controller.signal } : {}),
    });
  } catch {
    return false;
  } finally {
    if (timer) clearTimeout(timer);
  }

  const contentType = String((resp.headers && resp.headers.get('content-type')) || '').toLowerCase();
  const location = String((resp.headers && resp.headers.get('location')) || '').trim();
  const rawContentLength = resp.headers ? resp.headers.get('content-length') : null;
  let hasPositiveLength = true;
  if (rawContentLength !== null && String(rawContentLength).trim() !== '') {
    const parsedLength = Number.parseInt(String(rawContentLength).trim(), 10);
    hasPositiveLength = Number.isFinite(parsedLength) && parsedLength > 0;
  }

  const isNonHtml200 =
    resp.status === 200
    && !contentType.includes('text/html')
    && !contentType.includes('application/xhtml+xml')
    && hasPositiveLength;
  const isTrustedRedirect =
    (resp.status === 301 || resp.status === 302 || resp.status === 307 || resp.status === 308)
    && isTrustedCnbProbeLocation(location);
  const isHit = isNonHtml200 || isTrustedRedirect;

  if (edgeCache && cacheReq && (isHit || resp.status === 404)) {
    const ttl = isHit ? CNB_PROBE_HIT_TTL_SEC : CNB_PROBE_MISS_TTL_SEC;
    const cacheResp = new Response(isHit ? 'hit' : 'miss', {
      status: 200,
      headers: {
        'content-type': 'text/plain; charset=utf-8',
        'cache-control': `public, max-age=${ttl}`,
      },
    });
    const putPromise = edgeCache.put(cacheReq, cacheResp).catch(() => undefined);
    if (ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(putPromise);
    } else {
      await putPromise;
    }
  }
  return isHit;
}

/**
 * 严格解析并白名单校验下载加速镜像路径：仅放行本仓库官方发布资产
 * `/releases/<tag>/<filename>`（.exe / .zip / SHA256SUMS.txt / SHA256SUMS.txt.sig），彻底杜绝开放代理滥用。
 */
export function parseDownloadMirrorRequest(pathname, owner = DEFAULT_OWNER, repo = DEFAULT_REPO) {
  if (typeof pathname !== 'string' || !pathname.startsWith('/releases/')) {
    return null;
  }
  const rest = pathname.slice('/releases/'.length);
  const parts = rest.split('/');
  if (parts.length !== 2) {
    return null;
  }
  const [tag, fileName] = parts;
  if (!tag || !fileName || tag.includes('..') || fileName.includes('..')) {
    return null;
  }
  if (!MIRROR_TAG_RE.test(tag) || !MIRROR_ASSET_NAME_RE.test(fileName)) {
    return null;
  }
  const lower = fileName.toLowerCase();
  const contentType = lower.endsWith('.exe')
    ? 'application/vnd.microsoft.portable-executable'
    : lower.endsWith('.zip')
      ? 'application/zip'
      : 'text/plain; charset=utf-8';
  return {
    tag,
    fileName,
    contentType,
    isBinary: lower.endsWith('.exe') || lower.endsWith('.zip'),
    upstreamUrl: `https://github.com/${owner}/${repo}/releases/download/${tag}/${fileName}`,
  };
}

/**
 * 在 Cloudflare 边缘节点以零内存流式方式代理本仓库官方 Release 资产（并支持中国大陆大文件条件 302 跳转至 CNB），
 * 支持 HEAD 竞速探测、Range 断点续传、Edge Cache 热命中与零 IP 隐私契约。
 */
export async function handleReleaseAssetMirror(
  request,
  pathname,
  env,
  ctx,
  fetchImpl = fetch,
  edgeCacheOverride = undefined
) {
  if (request.method !== 'GET' && request.method !== 'HEAD') {
    return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'GET, HEAD, OPTIONS' });
  }
  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const parsed = parseDownloadMirrorRequest(pathname, owner, repo);
  if (!parsed) {
    return jsonResponse({ ok: false, error: 'not_found' }, 404);
  }

  // 中国大陆 .exe/.zip 大文件条件 302 至官方 CNB 腾讯镜像（带 Edge Cache 探活，未命中无缝回退 CF 流式代理）
  const cnbConfig = resolveCnbMirrorConfig(env);
  if (shouldAttemptCnbRedirect(request, parsed, cnbConfig)) {
    const cnbUrl = `https://cnb.cool/${cnbConfig.repo}/-/releases/download/${parsed.tag}/${parsed.fileName}`;
    const edgeCache = edgeCacheOverride !== undefined
      ? edgeCacheOverride
      : (typeof caches !== 'undefined' ? caches.default : null);
    const available = await probeCnbAssetAvailable(
      cnbUrl,
      cnbConfig.repo,
      parsed.tag,
      parsed.fileName,
      cnbConfig.probeTimeoutMs,
      ctx,
      fetchImpl,
      edgeCache
    );
    if (available) {
      return new Response(null, {
        status: 302,
        headers: {
          location: cnbUrl,
          'cache-control': 'private, no-store',
          vary: 'CF-IPCountry',
          'x-content-type-options': 'nosniff',
          'x-tools3000-mirror': 'cnb-cn-redirect',
          'x-tools3000-zero-pii': 'true',
        },
      });
    }
  }

  const rawRange = (request.headers.get('range') || '').trim();
  const safeRange = rawRange && SAFE_RANGE_HEADER_RE.test(rawRange) ? rawRange : '';

  const upstreamHeaders = {
    'user-agent': 'Tools3000-Download-Mirror/1.0',
    accept: '*/*',
  };
  if (safeRange) {
    upstreamHeaders.range = safeRange;
  }

  let upstream;
  try {
    upstream = await fetchImpl(parsed.upstreamUrl, {
      method: request.method,
      headers: upstreamHeaders,
      redirect: 'follow',
      cf: {
        cacheEverything: true,
        cacheTtlByStatus: {
          '200-299': 86400,
          404: 60,
          '500-599': 0,
        },
      },
    });
  } catch {
    return jsonResponse({ ok: false, error: 'upstream_unavailable' }, 502);
  }

  if (upstream.status === 404) {
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404, {
      'cache-control': 'public, max-age=60',
    });
  }
  if (upstream.status !== 200 && upstream.status !== 206) {
    return jsonResponse({ ok: false, error: 'upstream_unavailable', upstream_status: upstream.status }, 502);
  }

  const outHeaders = new Headers({
    'content-type': parsed.contentType,
    'cache-control': 'public, max-age=31536000, immutable',
    'accept-ranges': upstream.headers.get('accept-ranges') || 'bytes',
    'x-content-type-options': 'nosniff',
    'x-tools3000-mirror': 'cf-worker-stream',
    'x-tools3000-zero-pii': 'true',
  });
  for (const h of ['content-length', 'content-range', 'etag', 'last-modified']) {
    const val = upstream.headers.get(h);
    if (val) {
      outHeaders.set(h, val);
    }
  }
  if (parsed.isBinary) {
    outHeaders.set('content-disposition', `attachment; filename="${parsed.fileName}"`);
  }

  return new Response(request.method === 'HEAD' ? null : upstream.body, {
    status: upstream.status,
    headers: outHeaders,
  });
}

const PUBLIC_STATS_CACHE_TTL_SEC = 300;

function getReleaseCacheTtlSec(env) {
  return Math.max(
    60,
    Number.parseInt((env && env.CACHE_TTL_SECONDS) || String(DEFAULT_CACHE_TTL_SEC), 10) || DEFAULT_CACHE_TTL_SEC
  );
}

function pad2(n) {
  return String(n).padStart(2, '0');
}

/**
 * Compute UTC day (YYYY-MM-DD), ISO-8601 week (YYYY-Www), and month (YYYY-MM).
 */
export function getUtcCalendarBuckets(now = new Date()) {
  const year = now.getUTCFullYear();
  const month = now.getUTCMonth() + 1;
  const day = now.getUTCDate();

  const dayStr = `${year}-${pad2(month)}-${pad2(day)}`;
  const monthStr = `${year}-${pad2(month)}`;

  // ISO-8601 week calculation in pure UTC
  const tmp = new Date(Date.UTC(year, now.getUTCMonth(), day));
  const isoDow = tmp.getUTCDay() || 7; // Mon=1 .. Sun=7
  tmp.setUTCDate(tmp.getUTCDate() + 4 - isoDow);
  const isoYear = tmp.getUTCFullYear();
  const yearStart = new Date(Date.UTC(isoYear, 0, 1));
  const weekNo = Math.ceil((((tmp - yearStart) / 86400000) + 1) / 7);
  const weekStr = `${isoYear}-W${pad2(weekNo)}`;

  return { day: dayStr, week: weekStr, month: monthStr };
}

export function isStatsWriteEnabled(env) {
  if (!env || env.STATS_WRITE_ENABLED === undefined || env.STATS_WRITE_ENABLED === null) {
    return true;
  }
  if (env.STATS_WRITE_ENABLED === false) {
    return false;
  }
  const normalized = String(env.STATS_WRITE_ENABLED).trim().toLowerCase();
  return normalized !== 'false' && normalized !== '0';
}

const MAX_STAT_MINOR_VERSION = 99;
const MAX_STAT_PATCH_VERSION = 299;
const MAX_STAT_PRERELEASE_NUM = 99;

function parsePlausibleStatSemVer(raw) {
  const cleaned = parsePlausibleSemVer(raw);
  if (!cleaned) return '';
  const [core, pre] = cleaned.split('-');
  const [majorStr, minorStr, patchStr] = core.split('.');
  const major = Number.parseInt(majorStr, 10);
  const minor = Number.parseInt(minorStr, 10);
  const patch = Number.parseInt(patchStr, 10);
  if (
    !Number.isFinite(major) || major < 0 || major > MAX_PLAUSIBLE_MAJOR_VERSION ||
    !Number.isFinite(minor) || minor < 0 || minor > MAX_STAT_MINOR_VERSION ||
    !Number.isFinite(patch) || patch < 0 || patch > MAX_STAT_PATCH_VERSION
  ) {
    return '';
  }
  if (pre) {
    const preNumStr = pre.split('.')[1];
    const preNum = Number.parseInt(preNumStr, 10);
    if (!Number.isFinite(preNum) || preNum < 0 || preNum > MAX_STAT_PRERELEASE_NUM) {
      return '';
    }
  }
  return cleaned;
}

/**
 * 校验 Slot 1 白名单查询参数并生成精确的单维计数器增减集合（零 PII、零迁移对存储）。
 * - d/w/m 任一为 1 时：与历史口径完全一致，decrements 恒为空数组。
 * - d=0 && w=0 && m=0 && vu=1 时：同 UTC 日内升级新版本即时无状态刷新，仅递增新版本 ver_day，
 *   绝不递增 dau/wau/mau；若携带合法且与 v 不同的 pv，则同步对旧版本 ver_day 执行饱和递减。
 */
export function extractStatMutations(searchParams, now = new Date()) {
  const dFlag = searchParams.get('d') === '1';
  const wFlag = searchParams.get('w') === '1';
  const mFlag = searchParams.get('m') === '1';
  const vuFlag = searchParams.get('vu') === '1';
  if (!dFlag && !wFlag && !mFlag && !vuFlag) {
    return { increments: [], decrements: [] };
  }

  // 强制要求合法且可信的 SemVer（含段长与上界约束），阻断盲目爬虫或垃圾版本膨胀 D1 行数
  const rawVer = parsePlausibleStatSemVer(searchParams.get('v'));
  if (!rawVer) {
    return { increments: [], decrements: [] };
  }

  // 强制要求完整合法的 Slot 1 白名单四元组 (a, o, l, p)，防止残缺探测拆分分母
  const arch = (searchParams.get('a') || '').trim().toLowerCase();
  const os = (searchParams.get('o') || '').trim().toLowerCase();
  const lang = (searchParams.get('l') || '').trim().toLowerCase();
  const pkg = (searchParams.get('p') || '').trim().toLowerCase();
  if (
    !ALLOWED_ARCH.has(arch) ||
    !isAllowedOsClass(os) ||
    !ALLOWED_LANG.has(lang) ||
    !ALLOWED_PKG.has(pkg)
  ) {
    return { increments: [], decrements: [] };
  }

  const { day, week, month } = getUtcCalendarBuckets(now);
  const increments = [];
  const decrements = [];

  if (dFlag || wFlag || mFlag) {
    if (dFlag) {
      increments.push(`dau:${day}`);
      // 日活实时版本分布（单维整数计数）：相比月度首访口径可即时反映升级渗透率
      increments.push(`ver_day:${day}:${rawVer}`);
    }
    if (wFlag) {
      increments.push(`wau:${week}`);
    }
    if (mFlag) {
      increments.push(
        `mau:${month}`,
        `ver:${month}:${rawVer}`,
        `arch:${month}:${arch}`,
        `os:${month}:${os}`,
        `lang:${month}:${lang}`,
        `pkg:${month}:${pkg}`,
      );
      // 可选单维系统主语系计数 (ol)：与界面语种 l 物理独立拆散，零交叉关联、100% 向下兼容旧客户端
      const osLang = (searchParams.get('ol') || '').trim().toLowerCase();
      if (ALLOWED_OS_LANG.has(osLang)) {
        increments.push(`os_lang:${month}:${osLang}`);
      }
    }
    return { increments, decrements };
  }

  // 同 UTC 日内升级版本无状态净迁移分支 (d=0 && w=0 && m=0 && vu=1)
  const rawPrevParam = searchParams.get('pv');
  if (rawPrevParam !== null && rawPrevParam.trim() !== '') {
    const prevVer = parsePlausibleStatSemVer(rawPrevParam);
    // 非法 pv 或与当前版本相同一律整包拒绝，防止伪造或重放虚增 ver_day
    if (!prevVer || prevVer === rawVer) {
      return { increments: [], decrements: [] };
    }
    decrements.push(`ver_day:${day}:${prevVer}`);
  }
  increments.push(`ver_day:${day}:${rawVer}`);
  return { increments, decrements };
}

/**
 * 向后兼容导出：仅返回 Slot 1 需递增的计数器桶键列表。
 */
export function extractStatIncrements(searchParams, now = new Date()) {
  return extractStatMutations(searchParams, now).increments;
}

/**
 * Slot 2 (/v1/env): validate coarse static environment buckets and decompose immediately
 * into independent single-dimension monthly counters. Cross-slot keys (v/a/o/l/p/f) are ignored.
 * Requires all 5 mandatory environment dimensions (m, dpi, ram, th, adm) to prevent partial crawler
 * probes from skewing env_sample denominators; s (disk) is optional for virtualized hosts.
 */
export function extractEnvIncrements(searchParams, now = new Date()) {
  const { month } = getUtcCalendarBuckets(now);

  const mon = (searchParams.get('m') || '').trim().toLowerCase();
  const dpi = (searchParams.get('dpi') || '').trim().toLowerCase();
  const ram = (searchParams.get('ram') || '').trim().toLowerCase();
  const theme = (searchParams.get('th') || '').trim().toLowerCase();
  const adm = (searchParams.get('adm') || '').trim().toLowerCase();

  if (
    !ALLOWED_MONITORS.has(mon) ||
    !ALLOWED_DPI.has(dpi) ||
    !ALLOWED_RAM.has(ram) ||
    !ALLOWED_THEME.has(theme) ||
    !ALLOWED_ADMIN.has(adm)
  ) {
    return [];
  }

  const keys = [`env_sample:${month}`];
  const disk = (searchParams.get('s') || '').trim().toLowerCase();
  if (ALLOWED_DISK.has(disk)) {
    keys.push(`disk:${month}:${disk}`);
  }
  keys.push(
    `mon:${month}:${mon}`,
    `dpi:${month}:${dpi}`,
    `ram:${month}:${ram}`,
    `theme:${month}:${theme}`,
    `adm:${month}:${adm}`,
  );
  return keys;
}

/**
 * Slot 3 (/v1/mod): 校验满 72 小时稳态内置模块开关与粗粒度引擎档位，立即拆散为单维月度计数。
 * - 常规月度上报：要求显式携带 f、合法 ocr 与 idx，保证 mod_sample 与各模块/引擎分母严格一致。
 * - 目录修订增量补报 (cu=1)：当设备同月已按旧目录上报过、随后升级到 c>=2 新目录时触发，
 *   仅递增 mod_cat:${month}:${catalogRev} 与 MODULE_CATALOG 中 since === catalogRev 的新增子模块，
 *   绝不重复递增 mod_sample、ocr、idx 或旧版模块，确保零重复计数与零跨版本稀释。
 */
export function extractModIncrements(searchParams, now = new Date()) {
  if (!searchParams.has('f')) {
    return [];
  }
  const ocr = (searchParams.get('ocr') || '').trim().toLowerCase();
  const idx = (searchParams.get('idx') || '').trim().toLowerCase();
  if (!ALLOWED_OCR.has(ocr) || !ALLOWED_INDEX.has(idx)) {
    return [];
  }

  const rawCu = searchParams.get('cu');
  if (rawCu !== null && rawCu !== '' && rawCu !== '0' && rawCu !== '1') {
    return [];
  }
  const isCatalogUpgrade = rawCu === '1';

  const { month } = getUtcCalendarBuckets(now);
  const rawCatalogRev = (searchParams.get('c') || '').trim();
  let catalogRev = 1;
  if (rawCatalogRev) {
    if (!/^\d{1,2}$/.test(rawCatalogRev)) {
      return [];
    }
    const parsedRev = Number.parseInt(rawCatalogRev, 10);
    if (!Number.isFinite(parsedRev) || parsedRev < 1 || parsedRev > MAX_MODULE_CATALOG_REV) {
      return [];
    }
    catalogRev = parsedRev;
  }

  // 目录修订增量补报仅对 c >= 2 的新目录修订有效
  if (isCatalogUpgrade && catalogRev < 2) {
    return [];
  }

  const keys = isCatalogUpgrade
    ? [`mod_cat:${month}:${catalogRev}`]
    : [`mod_sample:${month}`, `mod_cat:${month}:${catalogRev}`];

  const rawModules = (searchParams.get('f') || '').trim();
  if (rawModules) {
    const seen = new Set();
    for (const part of rawModules.split(',')) {
      const code = part.trim().toLowerCase();
      if (!code || seen.has(code) || !ALLOWED_MODULES.has(code)) {
        continue;
      }
      const meta = MODULE_CATALOG[code];
      if (!meta) {
        continue;
      }
      if (isCatalogUpgrade) {
        // 增量补报仅统计当前新目录修订引入的模块（例如 c=2 的 8 个 wm_* 子模块），绝不重计旧模块
        if (meta.since !== catalogRev) {
          continue;
        }
      } else if (meta.since > catalogRev) {
        // 常规上报丢弃高于声明目录版本号的模块，保证分子分母版本对齐
        continue;
      }
      seen.add(code);
      keys.push(`mod:${month}:${code}`);
      if (seen.size >= MAX_MODULES_PER_REQUEST) {
        break;
      }
    }
  }

  if (!isCatalogUpgrade) {
    keys.push(`ocr:${month}:${ocr}`, `idx:${month}:${idx}`);
  }
  return keys;
}

/**
 * Slot 4 (/v1/pref): 校验满 72 小时稳态核心默认偏好与粗粒度 Windows 区域白名单，立即拆散为独立单维月度计数。
 * - 严格忽略任何跨槽字段 (v/a/o/l/ol/p/f/ocr/idx/s/m/dpi/ram/th/adm) 与任何不在白名单的未知值；
 * - 只要 8 个参数中至少有 1 个命中白名单（100% 向下兼容旧客户端 6 参数请求），即生成当月 pref_sample 与对应单维计数器增量，零 IP 读取、零原报文留存。
 */
export function extractPrefIncrements(searchParams, now = new Date()) {
  const { month } = getUtcCalendarBuckets(now);

  const sh = (searchParams.get('sh') || '').trim().toLowerCase();
  const cp = (searchParams.get('cp') || '').trim().toLowerCase();
  const cg = (searchParams.get('cg') || '').trim().toLowerCase();
  const sw = (searchParams.get('sw') || '').trim().toLowerCase();
  const tm = (searchParams.get('tm') || '').trim().toLowerCase();
  const sm = (searchParams.get('sm') || '').trim().toLowerCase();
  const mat = (searchParams.get('mat') || '').trim().toLowerCase();
  const rg = (searchParams.get('rg') || '').trim().toLowerCase();

  const dimKeys = [];
  if (ALLOWED_PREF_SEARCH_HOME.has(sh)) {
    dimKeys.push(`pref_sh:${month}:${sh}`);
  }
  if (ALLOWED_PREF_CAPTURE_POST.has(cp)) {
    dimKeys.push(`pref_cp:${month}:${cp}`);
  }
  if (ALLOWED_PREF_CAPTURE_GRAN.has(cg)) {
    dimKeys.push(`pref_cg:${month}:${cg}`);
  }
  if (ALLOWED_PREF_WIN_S.has(sw)) {
    dimKeys.push(`pref_sw:${month}:${sw}`);
  }
  if (ALLOWED_PREF_TRANSLATE_MODE.has(tm)) {
    dimKeys.push(`pref_tm:${month}:${tm}`);
  }
  if (ALLOWED_PREF_SEARCH_MEM.has(sm)) {
    dimKeys.push(`pref_sm:${month}:${sm}`);
  }
  if (ALLOWED_PREF_SURFACE_MATERIAL.has(mat)) {
    dimKeys.push(`pref_mat:${month}:${mat}`);
  }
  if (ALLOWED_PREF_REGION.has(rg)) {
    dimKeys.push(`pref_rg:${month}:${rg}`);
  }

  if (dimKeys.length === 0) {
    return [];
  }
  return [`pref_sample:${month}`, ...dimKeys];
}

/**
 * Constant-time SHA-256 digest comparison (eliminates length-leak timing side channel).
 */
export async function timingSafeEqualSha256(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string') return false;
  const enc = new TextEncoder();
  const [digestA, digestB] = await Promise.all([
    crypto.subtle.digest('SHA-256', enc.encode(a)),
    crypto.subtle.digest('SHA-256', enc.encode(b)),
  ]);
  const bytesA = new Uint8Array(digestA);
  const bytesB = new Uint8Array(digestB);
  let equalDigests = false;
  if (typeof crypto.subtle.timingSafeEqual === 'function') {
    equalDigests = crypto.subtle.timingSafeEqual(bytesA, bytesB);
  } else {
    let diff = 0;
    for (let i = 0; i < 32; i++) {
      diff |= bytesA[i] ^ bytesB[i];
    }
    equalDigests = diff === 0;
  }
  return equalDigests && a.length > 0 && b.length > 0;
}

/**
 * Constant-time string comparison for sync callers (zero length-leak early return).
 */
export function timingSafeEqualStr(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string') return false;
  const enc = new TextEncoder();
  const ab = enc.encode(a);
  const bb = enc.encode(b);
  const maxLen = Math.max(ab.length, bb.length);
  let diff = ab.length ^ bb.length;
  for (let i = 0; i < maxLen; i++) {
    diff |= (ab[i] || 0) ^ (bb[i] || 0);
  }
  return diff === 0 && ab.length > 0 && bb.length > 0;
}

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function listRecentDays(now, count) {
  const days = [];
  for (let i = count - 1; i >= 0; i--) {
    const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - i));
    days.push(getUtcCalendarBuckets(d).day);
  }
  return days;
}

function listRecentWeeks(now, count) {
  const weeks = [];
  for (let i = count - 1; i >= 0; i--) {
    const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - i * 7));
    weeks.push(getUtcCalendarBuckets(d).week);
  }
  return weeks;
}

function listRecentMonths(now, count) {
  const months = [];
  for (let i = count - 1; i >= 0; i--) {
    const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - i, 1));
    months.push(getUtcCalendarBuckets(d).month);
  }
  return months;
}

/**
 * Aggregate raw stat_counters rows into dashboard-ready structured summary.
 */
export function aggregateStatsRows(rows, now = new Date()) {
  const map = new Map();
  for (const r of rows || []) {
    if (r && typeof r.bucket_key === 'string') {
      map.set(r.bucket_key, Number(r.count) || 0);
    }
  }

  const cur = getUtcCalendarBuckets(now);
  const yesterday = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 1))
  ).day;
  const dayBeforeYesterday = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 2))
  ).day;
  const prevWeek = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 7))
  ).week;
  const twoWeeksAgoWeek = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 14))
  ).week;
  const prevMonth = getUtcCalendarBuckets(
    new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - 1, 1))
  ).month;

  const dailySeries = listRecentDays(now, 30).map((day) => ({
    day,
    count: map.get(`dau:${day}`) || 0,
  }));

  const weeklySeries = listRecentWeeks(now, 12).map((week) => ({
    week,
    count: map.get(`wau:${week}`) || 0,
  }));

  const monthlySeries = listRecentMonths(now, 12).map((month) => ({
    month,
    count: map.get(`mau:${month}`) || 0,
  }));

  const extractBreakdownForBucket = (prefix, bucket) => {
    const fullPrefix = `${prefix}:${bucket}:`;
    const items = [];
    for (const [k, v] of map.entries()) {
      if (k.startsWith(fullPrefix) && v > 0) {
        items.push({ label: k.slice(fullPrefix.length), count: v });
      }
    }
    items.sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
    return items;
  };
  const extractBreakdown = (prefix) => extractBreakdownForBucket(prefix, cur.month);

  const modSamplesThisMonth = map.get(`mod_sample:${cur.month}`) || 0;
  const catalogRevCounts = new Map();
  let totalCatalogRevSamples = 0;
  const catPrefix = `mod_cat:${cur.month}:`;
  for (const [k, v] of map.entries()) {
    if (k.startsWith(catPrefix) && v > 0) {
      const rev = Number.parseInt(k.slice(catPrefix.length), 10);
      if (Number.isFinite(rev) && rev >= 1) {
        catalogRevCounts.set(rev, v);
        totalCatalogRevSamples += v;
      }
    }
  }
  const computeEligibleSamples = (sinceRev) => {
    // 核心目录 (since <= 1) 始终以本月主样本 mod_sample 为精准分母，
    // 避免同月目录修订补报 (cu=1 仅递增 mod_cat:2) 导致 sum(mod_cat) 重复累加。
    if (sinceRev <= 1) {
      return modSamplesThisMonth > 0 ? modSamplesThisMonth : totalCatalogRevSamples;
    }
    if (totalCatalogRevSamples <= 0) {
      return 0;
    }
    let eligible = 0;
    for (const [rev, count] of catalogRevCounts.entries()) {
      if (rev >= sinceRev) {
        eligible += count;
      }
    }
    return modSamplesThisMonth > 0 ? Math.min(eligible, modSamplesThisMonth) : eligible;
  };

  const modulesWithDenominator = extractBreakdown('mod').map((item) => {
    const meta = MODULE_CATALOG[item.label];
    const since = meta ? meta.since : 1;
    const eligibleSamples = computeEligibleSamples(since);
    return {
      label: item.label,
      count: item.count,
      since,
      parent: meta?.parent || null,
      kind: meta?.kind || 'module',
      coreModule: meta?.coreModule || null,
      primaryUsageOf: meta?.primaryUsageOf || null,
      eligibleSamples: since <= 1
        ? (eligibleSamples > 0 ? eligibleSamples : modSamplesThisMonth)
        : eligibleSamples,
    };
  });

  const moduleMeta = {};
  for (const [code, meta] of Object.entries(MODULE_CATALOG)) {
    moduleMeta[code] = {
      zh: meta.zh,
      en: meta.en,
      since: meta.since,
      parent: meta.parent || null,
      kind: meta.kind || 'module',
      coreModule: meta.coreModule || null,
      primaryUsageOf: meta.primaryUsageOf || null,
      eligibleSamples: computeEligibleSamples(meta.since),
    };
  }

  const diskBreakdown = extractBreakdown('disk');
  const diskIdentifiedTotal = diskBreakdown.reduce((acc, it) => acc + it.count, 0);
  const osLangBreakdown = extractBreakdown('os_lang');
  const osLangSampleTotal = osLangBreakdown.reduce((acc, it) => acc + it.count, 0);
  const prefSamplesThisMonth = map.get(`pref_sample:${cur.month}`) || 0;

  return {
    generatedAtUtc: now.toISOString(),
    zeroPiiGuaranteed: true,
    currentBuckets: cur,
    previousBuckets: {
      day: yesterday,
      dayBeforeYesterday,
      week: prevWeek,
      twoWeeksAgoWeek,
      month: prevMonth,
    },
    summary: {
      dauToday: map.get(`dau:${cur.day}`) || 0,
      dauYesterday: map.get(`dau:${yesterday}`) || 0,
      dauDayBeforeYesterday: map.get(`dau:${dayBeforeYesterday}`) || 0,
      wauThisWeek: map.get(`wau:${cur.week}`) || 0,
      wauLastWeek: map.get(`wau:${prevWeek}`) || 0,
      wauTwoWeeksAgo: map.get(`wau:${twoWeeksAgoWeek}`) || 0,
      mauThisMonth: map.get(`mau:${cur.month}`) || 0,
      mauLastMonth: map.get(`mau:${prevMonth}`) || 0,
    },
    dailySeries,
    weeklySeries,
    monthlySeries,
    breakdowns: {
      version: extractBreakdown('ver'),
      versionToday: extractBreakdownForBucket('ver_day', cur.day),
      versionYesterday: extractBreakdownForBucket('ver_day', yesterday),
      arch: extractBreakdown('arch'),
      os: extractBreakdown('os'),
      lang: extractBreakdown('lang'),
      osLang: osLangBreakdown,
      osLangSampleTotal,
      pkg: extractBreakdown('pkg'),
    },
    moduleMeta,
    insights: {
      envSamplesThisMonth: map.get(`env_sample:${cur.month}`) || 0,
      modSamplesThisMonth,
      prefSamplesThisMonth,
      diskIdentifiedTotal,
      disk: diskBreakdown,
      monitors: extractBreakdown('mon'),
      dpi: extractBreakdown('dpi'),
      ram: extractBreakdown('ram'),
      theme: extractBreakdown('theme'),
      admin: extractBreakdown('adm'),
      modules: modulesWithDenominator,
      ocr: extractBreakdown('ocr'),
      indexScale: extractBreakdown('idx'),
      pref: {
        sample: prefSamplesThisMonth,
        searchHome: extractBreakdown('pref_sh'),
        capturePost: extractBreakdown('pref_cp'),
        captureGranularity: extractBreakdown('pref_cg'),
        takeoverWinS: extractBreakdown('pref_sw'),
        translateMode: extractBreakdown('pref_tm'),
        searchMem: extractBreakdown('pref_sm'),
        surfaceMaterial: extractBreakdown('pref_mat'),
        region: extractBreakdown('pref_rg'),
      },
    },
  };
}

function renderBarSvg(series, labelKey) {
  const width = 760;
  const height = 160;
  const padX = 12;
  const padY = 16;
  const innerW = width - padX * 2;
  const innerH = height - padY * 2 - 18;
  const maxVal = Math.max(1, ...series.map((s) => s.count));
  const step = innerW / Math.max(1, series.length);
  const barW = Math.max(4, step - 4);

  const bars = series.map((item, idx) => {
    const h = Math.round((item.count / maxVal) * innerH);
    const x = (padX + idx * step + (step - barW) / 2).toFixed(1);
    const y = (padY + innerH - h).toFixed(1);
    const lbl = escapeHtml(item[labelKey]);
    return `<g><title>${lbl}: ${item.count}</title><rect x="${x}" y="${y}" width="${barW.toFixed(1)}" height="${Math.max(2, h)}" rx="3" fill="var(--accent)" opacity="${item.count > 0 ? '0.9' : '0.22'}" /></g>`;
  }).join('');

  const firstLbl = escapeHtml(series[0]?.[labelKey] || '');
  const midLbl = escapeHtml(series[Math.floor(series.length / 2)]?.[labelKey] || '');
  const lastLbl = escapeHtml(series[series.length - 1]?.[labelKey] || '');

  return `<svg viewBox="0 0 ${width} ${height}" width="100%" role="img" aria-label="Activity trend chart">
    <line x1="${padX}" y1="${padY + innerH}" x2="${width - padX}" y2="${padY + innerH}" stroke="var(--line)" stroke-width="1" />
    ${bars}
    <text x="${padX}" y="${height - 2}" fill="var(--muted)" font-size="11">${firstLbl}</text>
    <text x="${width / 2}" y="${height - 2}" fill="var(--muted)" font-size="11" text-anchor="middle">${midLbl}</text>
    <text x="${width - padX}" y="${height - 2}" fill="var(--muted)" font-size="11" text-anchor="end">${lastLbl}</text>
  </svg>`;
}

const MODULE_LABELS = Object.freeze(
  Object.fromEntries(
    Object.entries(MODULE_CATALOG).map(([code, meta]) => [code, `${meta.zh} (${code})`])
  )
);

const UI_LANG_LABELS = Object.freeze({
  zh: '简体中文 (zh)',
  'zh-tw': '繁體中文 (zh-tw)',
  en: '英语 (en)',
  ja: '日语 (ja)',
  ko: '韩语 (ko)',
  ru: '俄语 (ru)',
  'pt-br': '葡萄牙语 · 巴西 (pt-br)',
  es: '西班牙语 (es)',
  de: '德语 (de)',
  fr: '法语 (fr)',
  pl: '波兰语 (pl)',
  tr: '土耳其语 (tr)',
  vi: '越南语 (vi)',
  it: '意大利语 (it)',
  id: '印度尼西亚语 (id)',
  ar: '阿拉伯语 (ar)',
});

const OS_LANG_LABELS = Object.freeze({
  zh: '简体中文 (zh)',
  'zh-tw': '繁體中文 (zh-tw)',
  en: '英语 (en)',
  ja: '日语 (ja)',
  ko: '韩语 (ko)',
  ru: '俄语 (ru)',
  pt: '葡萄牙语 (pt)',
  es: '西班牙语 (es)',
  de: '德语 (de)',
  fr: '法语 (fr)',
  pl: '波兰语 (pl)',
  tr: '土耳其语 (tr)',
  vi: '越南语 (vi)',
  it: '意大利语 (it)',
  id: '印度尼西亚语 (id)',
  ar: '阿拉伯语 (ar)',
  uk: '乌克兰语 (uk)',
  nl: '荷兰语 (nl)',
  cs: '捷克语 (cs)',
  th: '泰语 (th)',
  hi: '印地语 (hi)',
  sv: '瑞典语 (sv)',
  hu: '匈牙利语 (hu)',
  he: '希伯来语 (he)',
  fa: '波斯语 (fa)',
  other: '其他系统语系 (other)',
});

const ENV_LABEL_MAPS = Object.freeze({
  disk: {
    ssd: '全固态盘 SSD (ssd)',
    mix: 'SSD + HDD 混合 (mix)',
    hdd: '纯机械盘 HDD (hdd)',
  },
  monitors: {
    '1': '单屏 (1)',
    '2': '双屏 (2)',
    '3p': '三屏及以上 (3p)',
  },
  dpi: {
    '100': '100% 标准屏 (100)',
    '125_150': '125% ~ 150% 高分屏 (125_150)',
    '175p': '175%+ 超高分屏 (175p)',
  },
  ram: {
    le8: '<= 8 GB (le8)',
    '16': '9 ~ 16 GB (16)',
    '32': '17 ~ 32 GB (32)',
    gt32: '> 32 GB (gt32)',
  },
  theme: {
    system: '跟随系统 (system)',
    light: '浅色主题 (light)',
    dark: '深色主题 (dark)',
  },
  admin: {
    '1': '管理员提权运行 (1)',
    '0': '标准用户权限 (0)',
  },
  ocr: {
    winml_gpu: 'WinML DirectML GPU (winml_gpu)',
    winml_cpu: 'WinML CPU SIMD (winml_cpu)',
    opencv: 'OpenCV DNN 回退 (opencv)',
    none: '未启用或尚未运行 (none)',
  },
  indexScale: {
    off: '未开启或未建索引 (off)',
    lt500k: '< 50 万条记录 (lt500k)',
    '500k_2m': '50 万 ~ 200 万条 (500k_2m)',
    gt2m: '> 200 万条记录 (gt2m)',
  },
  prefSearchHome: {
    files: '文件搜索视图 (files)',
    launcher: '快捷启动页 (launcher)',
    recent: '最近使用与历史 (recent)',
  },
  prefCapturePost: {
    toolbar: '展开标注工具栏 (toolbar)',
    pin: '直接贴图到桌面 (pin)',
    copy: '直接复制到剪贴板 (copy)',
    ocr: '直接 OCR 识字 (ocr)',
    translate: '直接截屏翻译 (translate)',
  },
  prefCaptureGran: {
    std: '标准窗口识别 (std)',
    fine: '精细控件识别 (fine)',
    off: '关闭智能识别 (off)',
  },
  prefWinS: {
    '1': '接管系统 Win+S (1)',
    '0': '保留系统默认 Win+S (0)',
  },
  prefTranslateMode: {
    free: '内置免费公共引擎 (free)',
    byok: '自定义 API 密钥 BYOK (byok)',
    local: '本地离线 Ollama (local)',
  },
  prefSearchMem: {
    full: '全量常驻极速响应 (full)',
    trim: '闲置自动收缩工作集 (trim)',
    stop: '闲置自动停服释放 (stop)',
  },
  prefSurfaceMaterial: {
    mica: 'Mica 云母材质 (mica)',
    acrylic: 'Acrylic 亚克力材质 (acrylic)',
    solid: '纯色不透明表面 (solid)',
  },
  prefRegion: {
    cn: '中国大陆 (cn)',
    us: '美国 (us)',
    tw: '中国台湾 (tw)',
    hk: '中国香港 (hk)',
    jp: '日本 (jp)',
    kr: '韩国 (kr)',
    de: '德国 (de)',
    fr: '法国 (fr)',
    gb: '英国 (gb)',
    ru: '俄罗斯 (ru)',
    br: '巴西 (br)',
    es: '西班牙 (es)',
    it: '意大利 (it)',
    pl: '波兰 (pl)',
    tr: '土耳其 (tr)',
    vn: '越南 (vn)',
    id: '印度尼西亚 (id)',
    in: '印度 (in)',
    ca: '加拿大 (ca)',
    au: '澳大利亚 (au)',
    other: '其他国家/地区 (other)',
  },
});

function formatDisplayLabel(rawLabel, labelMap) {
  if (typeof labelMap === 'function') {
    return labelMap(rawLabel);
  }
  if (labelMap && Object.prototype.hasOwnProperty.call(labelMap, rawLabel)) {
    return labelMap[rawLabel];
  }
  return rawLabel;
}

function formatOsDisplayLabel(rawOs) {
  if (rawOs === 'ws') return 'Windows Server (ws)';
  const m = /^w(\d{2})$/.exec(rawOs || '');
  if (m) return `Windows ${m[1]} (${rawOs})`;
  return rawOs;
}

function renderBreakdownRows(items, labelMap = null) {
  const total = items.reduce((acc, it) => acc + it.count, 0);
  if (items.length === 0) {
    return '<p class="empty">暂无本月数据</p>';
  }
  return items.map((it) => {
    const pct = total > 0 ? ((it.count / total) * 100).toFixed(1) : '0.0';
    const displayLabel = formatDisplayLabel(it.label, labelMap);
    return `<div class="bd-row">
          <div class="bd-head"><span class="bd-lbl">${escapeHtml(displayLabel)}</span><span class="bd-val">${it.count} (${pct}%)</span></div>
          <div class="bd-track"><div class="bd-fill" style="width:${pct}%"></div></div>
        </div>`;
  }).join('');
}

function renderBreakdownCard(title, items, labelMap = null) {
  return `<section class="card"><h3>${escapeHtml(title)}</h3>${renderBreakdownRows(items, labelMap)}</section>`;
}

function renderGroupedBreakdownCard(title, groups, subtitle = '') {
  const subHtml = subtitle ? `<div class="card-sub">${escapeHtml(subtitle)}</div>` : '';
  const bodyHtml = groups.map((g, idx) => {
    const cls = idx > 0 ? 'bd-subgroup bd-subgroup--sep' : 'bd-subgroup';
    return `<div class="${cls}"><div class="bd-subhead">${escapeHtml(g.label)}</div>${renderBreakdownRows(g.items, g.labelMap || null)}</div>`;
  }).join('');
  return `<section class="card"><h3>${escapeHtml(title)}</h3>${subHtml}${bodyHtml}</section>`;
}

function renderModuleAdoptionCard(title, items, sampleDenominator, moduleMeta = {}) {
  const subHtml = `<div class="card-sub">稳态样本基数 (满 72h): ${sampleDenominator} 台设备 · 启用率按包含该模块的目录版本基数独立计算</div>`;
  if (sampleDenominator <= 0 || items.length === 0) {
    return `<section class="card"><h3>${escapeHtml(title)}</h3>${subHtml}<p class="empty">暂无本月稳态模块数据</p></section>`;
  }
  const getKind = (it) => it.kind || moduleMeta?.[it.label]?.kind || 'module';
  const topItems = items.filter((it) => !(it.parent || moduleMeta?.[it.label]?.parent) && getKind(it) !== 'usage');
  const wmItems = items.filter((it) => (it.parent || moduleMeta?.[it.label]?.parent) === 'wm' && getKind(it) !== 'usage');
  const usageItems = items.filter((it) => getKind(it) === 'usage');

  const renderRows = (list, fallbackDenom) => list.map((it) => {
    const denom = it.explicitDenominator
      ? Math.max(0, Number(it.eligibleSamples) || 0)
      : ((Number(it.eligibleSamples) > 0) ? Number(it.eligibleSamples) : fallbackDenom);
    const rate = denom > 0 ? Math.min(100, (it.count / denom) * 100) : 0;
    const pct = rate.toFixed(1);
    const displayLabel = formatDisplayLabel(it.label, MODULE_LABELS);
    return `<div class="bd-row">
          <div class="bd-head"><span class="bd-lbl">${escapeHtml(displayLabel)}</span><span class="bd-val">${it.count}/${denom} (${pct}%)</span></div>
          <div class="bd-track"><div class="bd-fill" style="width:${pct}%"></div></div>
        </div>`;
  }).join('');

  const topHtml = `<div class="mod-grid">${renderRows(topItems, sampleDenominator)}</div>`;
  const wmEligible = Number(moduleMeta?.wm_sz?.eligibleSamples || 0);
  let wmSubHtml = '';
  if (wmEligible > 0 || wmItems.length > 0) {
    const wmCountMap = new Map(wmItems.map((it) => [it.label, it.count]));
    const fullWmRows = Object.entries(MODULE_CATALOG)
      .filter(([, meta]) => meta.parent === 'wm' && meta.kind !== 'usage')
      .map(([code, meta]) => ({
        label: code,
        count: wmCountMap.get(code) || 0,
        eligibleSamples: wmEligible,
        since: meta.since,
        parent: 'wm',
      }))
      .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
    wmSubHtml = `<div class="bd-subgroup bd-subgroup--sep">
      <div class="bd-subhead">窗口管理套件细分子模块 (目录修订 c>=2 · 有效稳态基数: ${wmEligible} 台，仅总开关开启时计入)</div>
      <div class="mod-grid">${renderRows(fullWmRows, wmEligible)}</div>
    </div>`;
  }

  const usageV4Eligible = Number(moduleMeta?.use_cap?.eligibleSamples || 0);
  const usageV5Eligible = Number(moduleMeta?.use_pin?.eligibleSamples || 0);
  const usageV6Eligible = Number(moduleMeta?.use_sch?.eligibleSamples || 0);
  const usageEligible = Math.max(usageV4Eligible, usageV5Eligible, usageV6Eligible);
  let usageSubHtml = '';
  if (usageEligible > 0 || usageItems.length > 0) {
    const usageCountMap = new Map(usageItems.map((it) => [it.label, it.count]));
    const fullUsageRows = Object.entries(MODULE_CATALOG)
      .filter(([, meta]) => meta.kind === 'usage')
      .map(([code, meta]) => {
        const metaDenom = moduleMeta && moduleMeta[code] && Number.isFinite(Number(moduleMeta[code].eligibleSamples))
          ? Number(moduleMeta[code].eligibleSamples)
          : (meta.since >= 6 ? usageV6Eligible : (meta.since >= 5 ? usageV5Eligible : usageV4Eligible));
        return {
          label: code,
          count: usageCountMap.get(code) || 0,
          eligibleSamples: metaDenom,
          explicitDenominator: true,
          since: meta.since,
          kind: 'usage',
        };
      })
      .sort((a, b) => {
        const ra = a.eligibleSamples > 0 ? a.count / a.eligibleSamples : -1;
        const rb = b.eligibleSamples > 0 ? b.count / b.eligibleSamples : -1;
        return rb - ra || b.count - a.count || a.label.localeCompare(b.label);
      });
    const denomParts = [`c>=4 基数: ${usageV4Eligible} 台`];
    if (usageV5Eligible > 0) denomParts.push(`c>=5 基数: ${usageV5Eligible} 台`);
    if (usageV6Eligible > 0) denomParts.push(`c>=6 基数: ${usageV6Eligible} 台`);
    const usageDenomSummary = denomParts.length > 1
      ? denomParts.join(' · ')
      : `c>=4 · 有效稳态基数: ${usageV4Eligible} 台`;
    usageSubHtml = `<div class="bd-subgroup bd-subgroup--sep">
      <div class="bd-subhead">细粒度子功能真实月活分布 (${usageDenomSummary}，按各自目录基数独立计算，仅记录当月真实触发过的内置功能)</div>
      <div class="mod-grid">${renderRows(fullUsageRows, usageEligible)}</div>
    </div>`;
  }
  return `<section class="card"><h3>${escapeHtml(title)}</h3>${subHtml}${topHtml}${wmSubHtml}${usageSubHtml}</section>`;
}

function renderReleasePolicyCard(releasePolicy) {
  if (!releasePolicy || typeof releasePolicy !== 'object') {
    return '';
  }
  const stableTag = releasePolicy.stableTag ? escapeHtml(releasePolicy.stableTag) : '(未缓存)';
  const rollout = releasePolicy.rollout || null;
  const beta = releasePolicy.beta || null;

  let rolloutHtml = '<span class="policy-muted">[INFO] 无活跃灰度策略（全量走稳定基线）</span>';
  if (rollout && rollout.targetTag) {
    const tagEsc = escapeHtml(rollout.targetTag);
    const pct = Number.isFinite(Number(rollout.percent)) ? Math.max(0, Math.min(100, Number(rollout.percent))) : 0;
    const statusBadge = rollout.halted
      ? '<span class="badge badge-warn">[WARN] HALTED</span>'
      : '<span class="badge badge-ok">[OK] ACTIVE</span>';
    const reasonHtml = rollout.halted && rollout.haltReason
      ? ` · 原因: ${escapeHtml(rollout.haltReason)}`
      : '';
    rolloutHtml = `<span class="bd-lbl">${tagEsc}</span> · 灰度比例 <span class="bd-lbl">${pct}%</span> ${statusBadge}${reasonHtml}`;
  }

  let betaHtml = '<span class="policy-muted">[INFO] 暂无活跃预发布版本</span>';
  if (beta && beta.targetTag) {
    const betaTagEsc = escapeHtml(beta.targetTag);
    const betaBadge = beta.halted
      ? '<span class="badge badge-warn">[WARN] HALTED</span>'
      : '<span class="badge badge-ok">[OK] READY</span>';
    const betaReason = beta.halted && beta.haltReason
      ? ` · 原因: ${escapeHtml(beta.haltReason)}`
      : '';
    betaHtml = `<span class="bd-lbl">${betaTagEsc}</span> ${betaBadge}${betaReason}`;
  }

  return `<section class="card">
      <h2>发布策略与灰度通道状态</h2>
      <div class="policy-grid">
        <div class="policy-item">
          <div class="kpi-label">稳定版基线 (latest_release_v1)</div>
          <div class="policy-val"><span class="bd-lbl">${stableTag}</span></div>
        </div>
        <div class="policy-item">
          <div class="kpi-label">正式版分阶段灰度 (rollout_policy_v1)</div>
          <div class="policy-val">${rolloutHtml}</div>
        </div>
        <div class="policy-item">
          <div class="kpi-label">Beta 预发布通道 (beta_release_v1)</div>
          <div class="policy-val">${betaHtml}</div>
        </div>
      </div>
    </section>`;
}

/**
 * Render self-contained, zero-CDN, zero-Emoji private HTML dashboard for /stats.
 */
export function renderDashboardHtml(stats) {
  const s = stats.summary;
  const b = stats.breakdowns;
  const ins = stats.insights || {
    envSamplesThisMonth: 0,
    modSamplesThisMonth: 0,
    prefSamplesThisMonth: 0,
    disk: [],
    monitors: [],
    dpi: [],
    ram: [],
    theme: [],
    admin: [],
    modules: [],
    ocr: [],
    indexScale: [],
    pref: {
      sample: 0,
      searchHome: [],
      capturePost: [],
      captureGranularity: [],
      takeoverWinS: [],
      translateMode: [],
      searchMem: [],
      surfaceMaterial: [],
      region: [],
    },
  };
  const prefIns = ins.pref || {
    sample: Number(ins.prefSamplesThisMonth) || 0,
    searchHome: [],
    capturePost: [],
    captureGranularity: [],
    takeoverWinS: [],
    translateMode: [],
    searchMem: [],
    surfaceMaterial: [],
    region: [],
  };
  const prefSampleCount = Number(prefIns.sample || ins.prefSamplesThisMonth || 0);
  const monthLabel = escapeHtml(stats.currentBuckets.month);
  const dayLabel = escapeHtml(stats.currentBuckets.day);
  const weekLabel = escapeHtml(stats.currentBuckets.week);
  const osLangItems = Array.isArray(b.osLang) ? b.osLang : [];
  const osLangTotal = Number.isFinite(b.osLangSampleTotal)
    ? b.osLangSampleTotal
    : osLangItems.reduce((acc, it) => acc + (Number(it.count) || 0), 0);

  return `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <meta name="robots" content="noindex, nofollow" />
  <title>Tools3000 零隐私活跃看板</title>
  <style>
    :root {
      color-scheme: dark light;
      --bg: #0f1115;
      --card: #171a21;
      --line: #272c38;
      --text: #eef1f7;
      --muted: #9aa4b6;
      --accent: #3b82f6;
      --accent-soft: rgba(59, 130, 246, 0.16);
      --font-sans: 'Inter Variable', 'Segoe UI Variable Text', -apple-system, 'PingFang SC', 'Microsoft YaHei UI', sans-serif;
      --font-mono: 'JetBrains Mono', 'Cascadia Code', 'Consolas', monospace;
    }
    @media (prefers-color-scheme: light) {
      :root {
        --bg: #f6f7f9;
        --card: #ffffff;
        --line: #e4e7ee;
        --text: #151922;
        --muted: #5c6678;
        --accent: #2563eb;
        --accent-soft: rgba(37, 99, 235, 0.12);
      }
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      padding: 24px 18px 40px;
      background: var(--bg);
      color: var(--text);
      font-family: var(--font-sans);
      line-height: 1.5;
    }
    .wrap { max-width: 960px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }
    header { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: baseline; gap: 8px; }
    h1 { margin: 0; font-size: 1.35rem; font-weight: 700; letter-spacing: -0.02em; }
    .meta { font-size: 0.84rem; color: var(--muted); font-family: var(--font-mono); }
    .badge {
      display: inline-block; padding: 2px 8px; border-radius: 999px;
      background: var(--accent-soft); color: var(--accent); font-size: 0.78rem; font-weight: 600;
    }
    .kpi-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
    .bd-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
    .mod-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 20px; }
    @media (max-width: 700px) {
      .kpi-grid, .bd-grid, .mod-grid { grid-template-columns: 1fr; }
    }
    .section-divider {
      margin-top: 8px;
      padding-top: 14px;
      border-top: 1px solid var(--line);
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      justify-content: space-between;
      gap: 8px;
    }
    .section-divider h2 { margin: 0; font-size: 1.05rem; font-weight: 700; }
    .card-sub {
      margin: -6px 0 12px;
      font-size: 0.78rem;
      color: var(--muted);
      font-variant-numeric: tabular-nums lining-nums;
    }
    .card {
      background: var(--card);
      border: 1px solid var(--line);
      border-radius: 12px;
      padding: 16px;
    }
    .kpi-label { font-size: 0.84rem; color: var(--muted); font-weight: 600; }
    .kpi-num {
      margin: 6px 0 4px;
      font-size: 2rem;
      font-weight: 700;
      font-variant-numeric: tabular-nums lining-nums;
      letter-spacing: -0.03em;
    }
    .kpi-sub { font-size: 0.82rem; color: var(--muted); font-variant-numeric: tabular-nums lining-nums; }
    h2, h3 { margin: 0 0 12px; font-size: 0.96rem; font-weight: 650; }
    .bd-row { margin-bottom: 10px; }
    .bd-row:last-child { margin-bottom: 0; }
    .bd-head {
      display: flex; justify-content: space-between; gap: 8px;
      font-size: 0.84rem; margin-bottom: 4px;
      font-variant-numeric: tabular-nums lining-nums;
    }
    .bd-lbl { font-family: var(--font-mono); font-weight: 600; }
    .bd-val { color: var(--muted); }
    .bd-track { height: 7px; border-radius: 999px; background: var(--line); overflow: hidden; }
    .bd-fill { height: 100%; border-radius: 999px; background: var(--accent); }
    .bd-subgroup--sep { margin-top: 14px; padding-top: 12px; border-top: 1px solid var(--line); }
    .bd-subhead { font-size: 0.78rem; font-weight: 650; color: var(--muted); margin-bottom: 8px; letter-spacing: 0.02em; }
    .empty { margin: 0; font-size: 0.84rem; color: var(--muted); }
    .policy-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
    @media (max-width: 700px) { .policy-grid { grid-template-columns: 1fr; } }
    .policy-item { padding: 10px 12px; border: 1px solid var(--line); border-radius: 10px; }
    .policy-val { margin-top: 6px; font-size: 0.86rem; line-height: 1.45; }
    .policy-muted { color: var(--muted); font-size: 0.82rem; }
    .badge-ok { background: rgba(16, 185, 129, 0.16); color: #10b981; }
    .badge-warn { background: rgba(245, 158, 11, 0.18); color: #f59e0b; }
  </style>
</head>
<body>
  <main class="wrap">
    <header>
      <div>
        <h1>Tools3000 零隐私活跃看板 <span class="badge">ZERO-PII</span></h1>
      </div>
      <div class="meta">UTC ${escapeHtml(stats.generatedAtUtc.slice(0, 19).replace('T', ' '))}</div>
    </header>

    <section class="kpi-grid">
      <article class="card">
        <div class="kpi-label">今日活跃 DAU (${dayLabel})</div>
        <div class="kpi-num">${s.dauToday}</div>
        <div class="kpi-sub">昨日: ${s.dauYesterday}${Number.isFinite(s.dauDayBeforeYesterday) ? ` · 前日: ${s.dauDayBeforeYesterday}` : ''}</div>
      </article>
      <article class="card">
        <div class="kpi-label">本周活跃 WAU (${weekLabel})</div>
        <div class="kpi-num">${s.wauThisWeek}</div>
        <div class="kpi-sub">上周: ${s.wauLastWeek}${Number.isFinite(s.wauTwoWeeksAgo) ? ` · 上上周: ${s.wauTwoWeeksAgo}` : ''}</div>
      </article>
      <article class="card">
        <div class="kpi-label">本月活跃 MAU (${monthLabel})</div>
        <div class="kpi-num">${s.mauThisMonth}</div>
        <div class="kpi-sub">上月: ${s.mauLastMonth}</div>
      </article>
    </section>

    ${renderReleasePolicyCard(stats.releasePolicy)}

    <section class="card">
      <h2>近 30 天 DAU 趋势</h2>
      ${renderBarSvg(stats.dailySeries, 'day')}
    </section>

    ${Array.isArray(stats.weeklySeries) && stats.weeklySeries.length > 0 ? `<section class="card">
      <h2>近 12 周 WAU 趋势</h2>
      ${renderBarSvg(stats.weeklySeries, 'week')}
    </section>` : ''}

    <section class="card">
      <h2>近 12 个月 MAU 趋势</h2>
      ${renderBarSvg(stats.monthlySeries, 'month')}
    </section>

    <div class="bd-grid">
      ${(Array.isArray(b.versionToday) && b.versionToday.length > 0)
        ? renderGroupedBreakdownCard(`版本分布 (${dayLabel} / ${monthLabel})`, [
            { label: `今日活跃版本 (DAU 口径 · ${dayLabel})`, items: b.versionToday },
            { label: `本月首访版本 (MAU 口径 · ${monthLabel})`, items: b.version },
          ], '今日版本随升级实时刷新；本月首访版本按设备当月首次联网版本记录')
        : renderBreakdownCard(`本月首访版本分布 (${monthLabel})`, b.version)}
      ${renderBreakdownCard(`本月分发形态 (${monthLabel})`, b.pkg, {
        setup: '标准安装包 (setup)',
        portable: '绿色便携版 (portable)',
        scoop: 'Scoop 包管理器 (scoop)',
        winget: 'WinGet 包管理器 (winget)',
      })}
      ${renderGroupedBreakdownCard(`本月界面语种与系统主语系 (${monthLabel})`, [
        { label: '界面语种 (16 语种)', items: b.lang, labelMap: UI_LANG_LABELS },
        { label: `Windows 系统主语系 (可选采样 ${osLangTotal}/${s.mauThisMonth} 台)`, items: osLangItems, labelMap: OS_LANG_LABELS },
      ], '界面语种与系统主语系彼此独立单维计数，零交叉关联')}
      ${renderGroupedBreakdownCard(`本月系统与架构 (${monthLabel})`, [
        { label: '操作系统', items: b.os, labelMap: formatOsDisplayLabel },
        { label: 'CPU 架构', items: b.arch, labelMap: { x64: 'x64 (64 位 Intel/AMD)', arm64: 'ARM64 (Windows on ARM)' } },
      ])}
    </div>

    <div class="section-divider">
      <h2>硬件环境、稳态模块与核心偏好洞察 (${monthLabel})</h2>
      <div class="meta">四槽物理脱钩 · 环境样本 ${ins.envSamplesThisMonth} · 稳态模块样本 ${ins.modSamplesThisMonth} · 偏好样本 ${prefSampleCount}</div>
    </div>

    ${renderModuleAdoptionCard(`内置模块稳态启用率 (${monthLabel})`, ins.modules, ins.modSamplesThisMonth, stats.moduleMeta)}

    <div class="bd-grid">
      ${renderGroupedBreakdownCard(`磁盘介质与搜索索引规模 (${monthLabel})`, [
        { label: `固定磁盘拓扑 (仅内置 DRIVE_FIXED · 已识别 ${ins.diskIdentifiedTotal || 0}/${ins.envSamplesThisMonth} 台)`, items: ins.disk, labelMap: ENV_LABEL_MAPS.disk },
        { label: '本地索引条数规模', items: ins.indexScale, labelMap: ENV_LABEL_MAPS.indexScale },
      ], `环境样本基数: ${ins.envSamplesThisMonth} 台 · 索引样本基数: ${ins.modSamplesThisMonth} 台`)}
      ${renderGroupedBreakdownCard(`多屏布局与 DPI 缩放 (${monthLabel})`, [
        { label: '显示器数量', items: ins.monitors, labelMap: ENV_LABEL_MAPS.monitors },
        { label: '最高 DPI 缩放档位', items: ins.dpi, labelMap: ENV_LABEL_MAPS.dpi },
      ], `环境样本基数: ${ins.envSamplesThisMonth} 台`)}
      ${renderGroupedBreakdownCard(`物理内存与运行权限 (${monthLabel})`, [
        { label: '物理内存容量', items: ins.ram, labelMap: ENV_LABEL_MAPS.ram },
        { label: '运行权限状态', items: ins.admin, labelMap: ENV_LABEL_MAPS.admin },
      ], `环境样本基数: ${ins.envSamplesThisMonth} 台`)}
      ${renderGroupedBreakdownCard(`外观主题与离线 OCR 后端 (${monthLabel})`, [
        { label: '界面外观主题', items: ins.theme, labelMap: ENV_LABEL_MAPS.theme },
        { label: '离线 OCR 推理后端', items: ins.ocr, labelMap: ENV_LABEL_MAPS.ocr },
      ], `环境样本基数: ${ins.envSamplesThisMonth} 台 · OCR 样本基数: ${ins.modSamplesThisMonth} 台`)}
      ${renderGroupedBreakdownCard(`搜索启动页、后台内存策略与窗口材质 (${monthLabel})`, [
        { label: '搜索空态启动页 (sh)', items: prefIns.searchHome || [], labelMap: ENV_LABEL_MAPS.prefSearchHome },
        { label: '搜索服务内存策略 (sm)', items: prefIns.searchMem || [], labelMap: ENV_LABEL_MAPS.prefSearchMem },
        { label: '窗口背景材质 (mat)', items: prefIns.surfaceMaterial || [], labelMap: ENV_LABEL_MAPS.prefSurfaceMaterial },
      ], `偏好样本基数 (Slot 4 · 满 72h): ${prefSampleCount} 台`)}
      ${renderGroupedBreakdownCard(`截图默认动作、识别粒度、Win+S 与翻译模式 (${monthLabel})`, [
        { label: '截图框选后默认动作 (cp)', items: prefIns.capturePost || [], labelMap: ENV_LABEL_MAPS.prefCapturePost },
        { label: '截图智能识别粒度 (cg)', items: prefIns.captureGranularity || [], labelMap: ENV_LABEL_MAPS.prefCaptureGran },
        { label: '接管系统 Win+S (sw)', items: prefIns.takeoverWinS || [], labelMap: ENV_LABEL_MAPS.prefWinS },
        { label: '翻译引擎模式 (tm)', items: prefIns.translateMode || [], labelMap: ENV_LABEL_MAPS.prefTranslateMode },
      ], `偏好样本基数 (Slot 4 · 满 72h): ${prefSampleCount} 台`)}
    </div>

    ${renderBreakdownCard(`Windows 系统区域 Top-20 粗桶分布 (${monthLabel} · 偏好样本 ${prefSampleCount} 台 · 零 IP)`, prefIns.region || [], ENV_LABEL_MAPS.prefRegion)}
  </main>
</body>
</html>`;
}

/**
 * 原子批量写入 D1 单维整数计数器（支持递增与下限为 0 的饱和递减，100% 保持单维表结构）。
 */
export async function applyStatMutationsInD1(db, mutations) {
  if (!db || !mutations) return;
  const increments = Array.isArray(mutations.increments) ? mutations.increments : [];
  const decrements = Array.isArray(mutations.decrements) ? mutations.decrements : [];
  if (increments.length === 0 && decrements.length === 0) return;

  const statements = [];
  if (increments.length > 0) {
    const incStmt = db.prepare(
      'INSERT INTO stat_counters (bucket_key, count) VALUES (?1, 1) ON CONFLICT(bucket_key) DO UPDATE SET count = count + 1'
    );
    for (const k of increments) {
      statements.push(incStmt.bind(k));
    }
  }
  if (decrements.length > 0) {
    const decStmt = db.prepare(
      'UPDATE stat_counters SET count = CASE WHEN count > 0 THEN count - 1 ELSE 0 END WHERE bucket_key = ?1'
    );
    for (const k of decrements) {
      statements.push(decStmt.bind(k));
    }
  }
  await db.batch(statements);
}

async function incrementCountersInD1(db, keys) {
  await applyStatMutationsInD1(db, { increments: keys, decrements: [] });
}

function applyMirrorOriginToSerializedPayload(payloadText, owner, repo, r2PublicOrigin) {
  if (!payloadText) return payloadText;
  const trustedMirror = resolveTrustedR2PublicOrigin(r2PublicOrigin);
  try {
    const parsed = JSON.parse(payloadText);
    const currentMirror = typeof parsed?.mirror_origin === 'string' ? parsed.mirror_origin : '';
    if (currentMirror === trustedMirror) {
      return payloadText;
    }
    const resanitized = sanitizeReleasePayload(parsed, owner, repo, trustedMirror);
    if (!resanitized) return payloadText;
    if (typeof parsed.cached_at === 'string' && parsed.cached_at) {
      resanitized.cached_at = parsed.cached_at;
    }
    return JSON.stringify(resanitized);
  } catch {
    return payloadText;
  }
}

export async function resolveLatestReleasePayload(env, ctx, options = {}) {
  const { forceRefresh = false, fetchImpl = fetch } = options || {};
  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
  const ttlSec = getReleaseCacheTtlSec(env);
  const nowSec = Math.floor(Date.now() / 1000);
  const waitUntil = (promise) => {
    if (ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(promise);
    }
  };

  // 1. Cloudflare Edge Cache（内存级零 D1 读取开销，按镜像开关隔离键）
  const edgeCache = typeof caches !== 'undefined' ? caches.default : null;
  const cacheSuffix = r2PublicOrigin ? '/r2' : '';
  const cacheReq = new Request(`https://api.tools3000.org/__internal/release-cache/${owner}/${repo}${cacheSuffix}`);
  if (!forceRefresh && edgeCache) {
    const hit = await edgeCache.match(cacheReq);
    if (hit) {
      return applyMirrorOriginToSerializedPayload(await hit.text(), owner, repo, r2PublicOrigin);
    }
  }

  // 2. D1 持久缓存（跨边缘节点共享，防冷启反复打 GitHub）
  let d1Row = null;
  if (!forceRefresh && env && env.STATS_DB) {
    try {
      d1Row = await env.STATS_DB
        .prepare('SELECT payload, etag, updated_at FROM release_cache WHERE cache_key = ?1')
        .bind(RELEASE_CACHE_KEY)
        .first();
      if (d1Row && d1Row.payload && (nowSec - Number(d1Row.updated_at || 0)) < ttlSec) {
        const adapted = applyMirrorOriginToSerializedPayload(d1Row.payload, owner, repo, r2PublicOrigin);
        if (edgeCache) {
          const ttlLeft = Math.max(30, ttlSec - (nowSec - Number(d1Row.updated_at || 0)));
          waitUntil(
            edgeCache.put(
              cacheReq,
              new Response(adapted, {
                headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': `public, max-age=${ttlLeft}` },
              })
            )
          );
        }
        return adapted;
      }
    } catch {
      // D1 暂不可用时继续尝试上游 GitHub
    }
  }

  // 3. 回源链路 A：GitHub Releases API（常规模式携带 If-None-Match；强刷模式跳过 ETag 直取最新）
  const headers = {
    'Accept': 'application/vnd.github+json',
    'X-GitHub-Api-Version': '2022-11-28',
    'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)',
  };
  if (!forceRefresh && d1Row?.etag) {
    headers['If-None-Match'] = d1Row.etag;
  }
  if (env && env.GITHUB_TOKEN) {
    headers['Authorization'] = `Bearer ${env.GITHUB_TOKEN}`;
  }

  const upstreamUrl = `https://api.github.com/repos/${owner}/${repo}/releases/latest`;
  let payloadText = null;
  let newEtag = (!forceRefresh && d1Row?.etag) ? d1Row.etag : '';

  try {
    const resp = await fetchImpl(upstreamUrl, { headers });
    if (!forceRefresh && resp.status === 304 && d1Row?.payload) {
      payloadText = applyMirrorOriginToSerializedPayload(d1Row.payload, owner, repo, r2PublicOrigin);
    } else if (resp.status === 200) {
      const rawJson = await resp.json();
      const sanitized = sanitizeReleasePayload(rawJson, owner, repo, r2PublicOrigin);
      if (sanitized) {
        sanitized.cached_at = new Date().toISOString();
        payloadText = JSON.stringify(sanitized);
        newEtag = resp.headers.get('etag') || '';
      }
    }
  } catch {
    // 忽略异常，自动进入零限流回源链路 B/C
  }

  // 4. 回源链路 B（永久免 API 限流）：GitHub /releases/latest 302 Location + SHA256SUMS.txt 静态资产清单
  if (!payloadText) {
    try {
      const webResp = await fetchImpl(`https://github.com/${owner}/${repo}/releases/latest`, {
        redirect: 'manual',
        headers: { 'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)' },
      });
      const loc = webResp.headers.get('location') || '';
      const resolvedTag = parseTagFromReleaseRedirect(loc);
      if (resolvedTag) {
        let sumsText = '';
        try {
          const sumsResp = await fetchImpl(
            `https://github.com/${owner}/${repo}/releases/download/${resolvedTag}/SHA256SUMS.txt`,
            { headers: { 'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)' } }
          );
          if (sumsResp.status === 200) {
            sumsText = await sumsResp.text();
          }
        } catch {
          // 即使校验文件暂不可达，仍由标准文件名保底
        }
        const built = buildReleasePayloadFromChecksums(resolvedTag, sumsText, owner, repo, r2PublicOrigin);
        if (built) {
          built.cached_at = new Date().toISOString();
          payloadText = JSON.stringify(built);
          newEtag = '';
        }
      }
    } catch {
      // 继续尝试链路 C
    }
  }

  // 5. 回源链路 C（永久免 API 限流）：raw.githubusercontent.com Scoop 清单兜底
  if (!payloadText) {
    try {
      const scoopResp = await fetchImpl(
        `https://raw.githubusercontent.com/${owner}/${repo}/main/bucket/tools3000.json`,
        { headers: { 'User-Agent': 'Tools3000-Release-Gateway/1.0 (+https://tools3000.org)' } }
      );
      if (scoopResp.status === 200) {
        const manifest = await scoopResp.json();
        const ver = typeof manifest?.version === 'string' ? manifest.version.trim() : '';
        const built = buildReleasePayloadFromChecksums(ver, '', owner, repo, r2PublicOrigin);
        if (built) {
          built.cached_at = new Date().toISOString();
          payloadText = JSON.stringify(built);
          newEtag = '';
        }
      }
    } catch {
      // 最后交由 D1 陈旧缓存兜底
    }
  }

  if (!payloadText && !forceRefresh && d1Row?.payload) {
    return applyMirrorOriginToSerializedPayload(d1Row.payload, owner, repo, r2PublicOrigin);
  }
  if (!payloadText) {
    return null;
  }

  if (env && env.STATS_DB) {
    const upsertPromise = env.STATS_DB
      .prepare(
        'INSERT INTO release_cache (cache_key, payload, etag, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(cache_key) DO UPDATE SET payload = excluded.payload, etag = excluded.etag, updated_at = excluded.updated_at'
      )
      .bind(RELEASE_CACHE_KEY, payloadText, newEtag, nowSec)
      .run();
    if (forceRefresh) {
      await upsertPromise;
    } else {
      waitUntil(upsertPromise.catch(() => undefined));
    }
  }
  if (edgeCache) {
    if (forceRefresh) {
      await purgeAllReleaseEdgeCaches(edgeCache, owner, repo, { includePublicStats: true });
    } else {
      waitUntil(
        edgeCache.put(
          cacheReq,
          new Response(payloadText, {
            headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': `public, max-age=${ttlSec}` },
          })
        )
      );
    }
  }
  return payloadText;
}

/**
 * 解析 GET /v1/latest 完整响应（100% 兼容存量老客户端 + 按通道独立 Edge Cache 的双轨策略分发）：
 * - 老客户端（无 cap=rollout1 且无 ch=beta）：严格返回纯稳定版 JSON，绝不暴露灰度或 Beta；
 * - 新客户端（携带 cap=rollout1 或 ch=beta）：顶层保留稳定版字段并附加 t3k_policy（独立短 TTL Edge Cache，5 秒内全球熔断生效）。
 */
export async function resolveLatestResponseWithPolicy(searchParams, env, ctx, options = {}) {
  const { fetchImpl = fetch } = options || {};
  const mode = parseLatestRequestMode(searchParams);
  if (!mode.wantsPolicy) {
    return await resolveLatestReleasePayload(env, ctx, { forceRefresh: false, fetchImpl });
  }

  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
  const ttlSec = getReleaseCacheTtlSec(env);
  const nowSec = Math.floor(Date.now() / 1000);
  const waitUntil = (promise) => {
    if (ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(promise);
    }
  };

  const edgeCache = typeof caches !== 'undefined' ? caches.default : null;
  const policyCacheReq = new Request(
    getReleaseEdgeCacheUrl(owner, repo, mode.variant, Boolean(r2PublicOrigin))
  );
  if (edgeCache) {
    const hit = await edgeCache.match(policyCacheReq);
    if (hit) {
      return await hit.text();
    }
  }

  const stableText = await resolveLatestReleasePayload(env, ctx, { forceRefresh: false, fetchImpl });
  if (!stableText) {
    return null;
  }

  let stableObj;
  try {
    stableObj = JSON.parse(stableText);
  } catch {
    return stableText;
  }

  const policyState = await readPolicyStateFromD1(env && env.STATS_DB, owner, repo, r2PublicOrigin);
  const betaRecord = await resolveBetaPolicyWithCache(env, ctx, {
    ttlSec,
    fetchImpl,
    nowSec,
    existingBetaState: policyState.betaState,
  });

  const composed = composeLatestPolicyResponse(
    stableObj,
    {
      channel: mode.channel,
      rollout: policyState.rollout,
      beta: betaRecord,
    },
    owner,
    repo,
    r2PublicOrigin
  );
  if (!composed) {
    return stableText;
  }

  const composedText = JSON.stringify(composed);
  if (edgeCache) {
    const policyEdgeTtl = Math.max(1, Math.min(ttlSec, POLICY_EDGE_CACHE_TTL_SEC));
    waitUntil(
      edgeCache.put(
        policyCacheReq,
        new Response(composedText, {
          headers: {
            'content-type': 'application/json; charset=utf-8',
            'cache-control': `public, max-age=${policyEdgeTtl}`,
          },
        })
      ).catch(() => undefined)
    );
  }
  return composedText;
}

export async function handleAdminRefreshRelease(request, url, env, ctx, fetchImpl = fetch) {
  const auth = await isAuthorizedStatsRequest(request, url, env, { allowQueryToken: false });
  if (!auth.ok) {
    return jsonResponse({ ok: false, error: auth.message }, auth.status);
  }
  let payloadText = null;
  try {
    payloadText = await resolveLatestReleasePayload(env, ctx, {
      forceRefresh: true,
      fetchImpl,
    });
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }
  if (!payloadText) {
    return jsonResponse({ ok: false, error: 'upstream_unavailable' }, 502);
  }

  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
  const edgeCache = typeof caches !== 'undefined' ? caches.default : null;

  // 若 D1 中已存在 beta_release_v1，同步刷新并清理全部扩展 Edge Cache Key
  let betaTag = '';
  if (env && env.STATS_DB) {
    try {
      const existingBetaRow = await readCacheRowFromD1(env.STATS_DB, BETA_RELEASE_CACHE_KEY);
      const parsedBeta = parseBetaPolicyRow(existingBetaRow, owner, repo, r2PublicOrigin);
      if (parsedBeta.valid) {
        const betaRefresh = await refreshBetaReleaseInD1(env, {
          fetchImpl,
          existingBetaState: parsedBeta,
          requireCompleteAssets: false,
        });
        if (betaRefresh.ok && betaRefresh.record) {
          betaTag = betaRefresh.record.targetTag;
        }
        await purgeAllReleaseEdgeCaches(edgeCache, owner, repo, { includePublicStats: true });
      }
    } catch {
      // Beta 刷新失败不阻断正式版主刷新返回
    }
  }

  let latestVersion = '';
  try {
    const parsed = JSON.parse(payloadText);
    latestVersion = parsePlausibleSemVer(parsed && parsed.tag_name);
  } catch {
    latestVersion = '';
  }
  return jsonResponse({
    ok: true,
    latestVersion,
    ...(betaTag ? { betaTag } : {}),
    refreshedAtUtc: new Date().toISOString(),
  }, 200);
}

async function isAuthorizedStatsRequest(request, url, env, { allowQueryToken = false } = {}) {
  const expected = env.STATS_TOKEN || '';
  if (!expected) return { ok: false, status: 503, message: 'STATS_TOKEN secret not configured' };

  const authHeader = request.headers.get('authorization') || '';
  const bearer = authHeader.startsWith('Bearer ') ? authHeader.slice(7).trim() : '';
  const queryToken = allowQueryToken ? (url.searchParams.get('token') || '') : '';
  const provided = bearer || queryToken;
  if (!(await timingSafeEqualSha256(provided, expected))) {
    return { ok: false, status: 401, message: 'Unauthorized' };
  }
  return { ok: true, status: 200, message: '' };
}

function jsonResponse(obj, status = 200, extraHeaders = {}) {
  return new Response(typeof obj === 'string' ? obj : JSON.stringify(obj), {
    status,
    headers: {
      'content-type': 'application/json; charset=utf-8',
      'cache-control': 'no-store',
      'x-tools3000-zero-pii': 'true',
      ...extraHeaders,
    },
  });
}

// ─────────────────────────────────────────────────────────────────────────────
// Zero-IP In-App Feedback Relay (/v1/feedback & /v1/feedback/asset/:id)
// - Strictly zero IP access, zero cookies, zero client identity headers.
// - Anti-spam via SHA-256 PoW + D1 nonce replay guard + global hour/day caps.
// - Multi-screenshot hosting via D1 512 KiB base64 chunking (90-day TTL, $0/mo).
// ─────────────────────────────────────────────────────────────────────────────

export const ALLOWED_FEEDBACK_TYPES = new Set(['bug', 'feature', 'performance', 'other']);
export const FEEDBACK_POW_LEADING_ZEROS = 4;
export const FEEDBACK_POW_MAX_SKEW_SEC = 900;
export const FEEDBACK_POW_NONCE_TTL_SEC = 1800;
export const FEEDBACK_RATE_LIMIT_HOUR_DEFAULT = 30;
export const FEEDBACK_RATE_LIMIT_DAY_DEFAULT = 150;
export const FEEDBACK_MAX_BODY_BYTES = 12 * 1024 * 1024;
export const FEEDBACK_MAX_TITLE_CHARS = 200;
export const FEEDBACK_MAX_DESC_CHARS = 5000;
export const FEEDBACK_MAX_STEPS_CHARS = 2500;
export const FEEDBACK_MAX_CONTACT_CHARS = 200;
export const FEEDBACK_MAX_SCREENSHOTS = 5;
export const FEEDBACK_MAX_CLIPS = 1;
export const FEEDBACK_MAX_SINGLE_IMAGE_BYTES = 5 * 1024 * 1024;
export const FEEDBACK_MAX_SINGLE_CLIP_BYTES = 5 * 1024 * 1024;
export const FEEDBACK_MAX_TOTAL_IMAGE_BYTES = 8 * 1024 * 1024;
export const FEEDBACK_MAX_TOTAL_MEDIA_BYTES = 8 * 1024 * 1024;
export const FEEDBACK_ASSET_CHUNK_CHARS = 512 * 1024;
export const FEEDBACK_ASSET_TTL_SEC = 90 * 24 * 3600;
export const FEEDBACK_MAX_ISSUE_BODY_CHARS = 62000;

const FEEDBACK_CHALLENGE_RE = /^t3k-(\d{10,12})$/;
const FEEDBACK_NONCE_RE = /^[A-Za-z0-9_-]{1,64}$/;
const FEEDBACK_ASSET_ID_RE = /^[a-f0-9]{32}$/;
const FEEDBACK_SHA256_HEX_RE = /^[a-f0-9]{64}$/i;
const FEEDBACK_WEBHOOK_MAX_BODY_BYTES = 1024 * 1024;
const FEEDBACK_PURGE_MAX_ASSET_IDS = 100;
const FEEDBACK_WEBHOOK_PURGE_LABELS = new Set(['spam', 'malicious', 'abuse']);
const FEEDBACK_WEBHOOK_BLOCK_LABELS = new Set(['malicious', 'abuse']);
const FEEDBACK_DATA_URI_RE = /^data:(image\/(?:png|jpeg|webp|gif)|video\/(?:mp4|webm));base64,([A-Za-z0-9+/=\s]+)$/i;
export const ALLOWED_FEEDBACK_MEDIA_MIMES = new Set([
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/gif',
  'video/mp4',
  'video/webm',
]);

const FEEDBACK_TYPE_META = Object.freeze({
  bug: { tag: 'Bug Report', label: 'bug' },
  feature: { tag: 'Feature Request', label: 'enhancement' },
  performance: { tag: 'Performance / Memory', label: 'performance' },
  other: { tag: 'General Feedback', label: 'feedback' },
});

/**
 * 校验并标准化独立反馈附件沙箱 Origin（仅接受纯 https://host[:port]，拒绝路径/查询/凭据）。
 */
export function resolveFeedbackAssetOrigin(rawOrEnv) {
  const raw = typeof rawOrEnv === 'string'
    ? rawOrEnv
    : (rawOrEnv && typeof rawOrEnv === 'object' ? rawOrEnv.FEEDBACK_ASSET_ORIGIN : '');
  const trimmed = String(raw || '').trim().replace(/\/+$/, '');
  if (!trimmed) return null;
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (
    parsed.protocol !== 'https:' ||
    !parsed.hostname ||
    parsed.username ||
    parsed.password ||
    (parsed.pathname && parsed.pathname !== '/') ||
    parsed.search ||
    parsed.hash
  ) {
    return null;
  }
  return {
    origin: parsed.origin.toLowerCase(),
    hostname: parsed.hostname.toLowerCase(),
  };
}

function resolvePrimaryFeedbackOrigin(env) {
  const raw = String((env && env.FEEDBACK_PUBLIC_ORIGIN) || 'https://api.tools3000.org')
    .trim()
    .replace(/\/+$/, '');
  try {
    const parsed = new URL(raw);
    if (parsed.protocol === 'https:' && parsed.hostname) {
      return {
        origin: parsed.origin.toLowerCase(),
        hostname: parsed.hostname.toLowerCase(),
      };
    }
  } catch {
    // fallback below
  }
  return {
    origin: 'https://api.tools3000.org',
    hostname: 'api.tools3000.org',
  };
}

/**
 * 返回独立于主 API Host 的有效沙箱 Origin 配置；未配置或与主 API 同 Host 时返回 null（优雅回退同域）。
 */
function resolveDistinctAssetSandboxOrigin(env) {
  const asset = resolveFeedbackAssetOrigin(env);
  if (!asset) return null;
  const primary = resolvePrimaryFeedbackOrigin(env);
  if (asset.hostname === primary.hostname || asset.hostname === DOWNLOAD_MIRROR_HOST) {
    return null;
  }
  return asset;
}

export function getFeedbackMediaBaseOrigin(env) {
  const asset = resolveFeedbackAssetOrigin(env);
  if (asset) return asset.origin;
  return resolvePrimaryFeedbackOrigin(env).origin;
}

export async function sha256HexBytes(bytes) {
  const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  const digestBuf = await crypto.subtle.digest('SHA-256', view);
  const out = new Uint8Array(digestBuf);
  let hex = '';
  for (let i = 0; i < out.length; i++) {
    hex += out[i].toString(16).padStart(2, '0');
  }
  return hex;
}

export async function sha256HexUtf8(text) {
  const data = new TextEncoder().encode(String(text));
  return await sha256HexBytes(data);
}

/**
 * 使用 WebCrypto HMAC-SHA256 与常量时间比对严格验证 GitHub Webhook X-Hub-Signature-256。
 */
export async function verifyGitHubWebhookSignature(secret, rawBytes, signatureHeader) {
  if (typeof secret !== 'string' || !secret) return false;
  if (typeof signatureHeader !== 'string') return false;
  const trimmed = signatureHeader.trim();
  const match = /^sha256=([a-f0-9]{64})$/i.exec(trimmed);
  if (!match) return false;

  const secretBytes = new TextEncoder().encode(secret);
  const payloadView = rawBytes instanceof Uint8Array
    ? rawBytes
    : new Uint8Array(rawBytes);

  const key = await crypto.subtle.importKey(
    'raw',
    secretBytes,
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    ['sign']
  );
  const sigBuf = await crypto.subtle.sign('HMAC', key, payloadView);
  const sigBytes = new Uint8Array(sigBuf);
  let expectedHex = '';
  for (let i = 0; i < sigBytes.length; i++) {
    expectedHex += sigBytes[i].toString(16).padStart(2, '0');
  }
  return await timingSafeEqualSha256(expectedHex, match[1].toLowerCase());
}

export async function verifyFeedbackPow(challenge, nonce, nowSec = Math.floor(Date.now() / 1000)) {
  const ch = typeof challenge === 'string' ? challenge.trim() : '';
  const nc = typeof nonce === 'string' ? nonce.trim() : '';
  const m = FEEDBACK_CHALLENGE_RE.exec(ch);
  if (!m || !FEEDBACK_NONCE_RE.test(nc)) {
    return { ok: false, digestHex: '' };
  }
  const challengeSec = Number.parseInt(m[1], 10);
  if (!Number.isFinite(challengeSec) || Math.abs(nowSec - challengeSec) > FEEDBACK_POW_MAX_SKEW_SEC) {
    return { ok: false, digestHex: '' };
  }
  const digestHex = await sha256HexUtf8(`${ch}:${nc}`);
  const prefix = '0'.repeat(FEEDBACK_POW_LEADING_ZEROS);
  if (!digestHex.startsWith(prefix)) {
    return { ok: false, digestHex };
  }
  return { ok: true, digestHex };
}

export function decodeBase64Strict(rawB64) {
  if (typeof rawB64 !== 'string') return null;
  const cleanB64 = rawB64.replace(/\s+/g, '');
  if (!cleanB64 || cleanB64.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(cleanB64)) {
    return null;
  }
  try {
    const bin = atob(cleanB64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      bytes[i] = bin.charCodeAt(i);
    }
    return { cleanB64, bytes };
  } catch {
    return null;
  }
}

export function isAnimatedWebpBytes(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length < 30) return false;
  if (
    bytes[0] !== 0x52 || bytes[1] !== 0x49 || bytes[2] !== 0x46 || bytes[3] !== 0x46 ||
    bytes[8] !== 0x57 || bytes[9] !== 0x45 || bytes[10] !== 0x42 || bytes[11] !== 0x50
  ) {
    return false;
  }
  // VP8X extended header: chunk FourCC "VP8X" at offset 12..16, flags byte at offset 20 (bit 1 = Animation)
  if (
    bytes[12] === 0x56 && bytes[13] === 0x50 && bytes[14] === 0x38 && bytes[15] === 0x58 &&
    (bytes[20] & 0x02) !== 0
  ) {
    return true;
  }
  // Scan early chunks for explicit "ANIM" FourCC
  let offset = 12;
  const scanLimit = Math.min(bytes.length - 8, 4096);
  while (offset <= scanLimit) {
    if (
      bytes[offset] === 0x41 && bytes[offset + 1] === 0x4E &&
      bytes[offset + 2] === 0x49 && bytes[offset + 3] === 0x4D
    ) {
      return true;
    }
    const chunkSize = (
      bytes[offset + 4] |
      (bytes[offset + 5] << 8) |
      (bytes[offset + 6] << 16) |
      (bytes[offset + 7] << 24)
    ) >>> 0;
    const padded = chunkSize + (chunkSize & 1);
    const next = offset + 8 + padded;
    if (next <= offset) break;
    offset = next;
  }
  return false;
}

export function matchesImageMagicBytes(mimeType, bytes) {
  if (!(bytes instanceof Uint8Array)) return false;
  if (mimeType === 'image/png') {
    return bytes.length >= 8 &&
      bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4E && bytes[3] === 0x47 &&
      bytes[4] === 0x0D && bytes[5] === 0x0A && bytes[6] === 0x1A && bytes[7] === 0x0A;
  }
  if (mimeType === 'image/jpeg') {
    return bytes.length >= 3 &&
      bytes[0] === 0xFF && bytes[1] === 0xD8 && bytes[2] === 0xFF;
  }
  if (mimeType === 'image/webp') {
    return bytes.length >= 12 &&
      bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46 &&
      bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50;
  }
  if (mimeType === 'image/gif') {
    return bytes.length >= 6 &&
      bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38 &&
      (bytes[4] === 0x37 || bytes[4] === 0x39) && bytes[5] === 0x61;
  }
  if (mimeType === 'video/mp4') {
    if (bytes.length < 12) return false;
    // ISO BMFF ftyp box: [4-byte big-endian size]["ftyp"][4-byte major brand]
    if (bytes[4] !== 0x66 || bytes[5] !== 0x74 || bytes[6] !== 0x79 || bytes[7] !== 0x70) {
      return false;
    }
    const boxSize = (
      (bytes[0] << 24) | (bytes[1] << 16) | (bytes[2] << 8) | bytes[3]
    ) >>> 0;
    if (boxSize === 1) {
      return bytes.length >= 16;
    }
    return boxSize === 0 || (boxSize >= 8 && boxSize <= bytes.length);
  }
  if (mimeType === 'video/webm') {
    // EBML header magic bytes: 1A 45 DF A3
    return bytes.length >= 4 &&
      bytes[0] === 0x1A && bytes[1] === 0x45 && bytes[2] === 0xDF && bytes[3] === 0xA3;
  }
  return false;
}

export const matchesMediaMagicBytes = matchesImageMagicBytes;

export function isFeedbackVideoMime(mimeType) {
  return mimeType === 'video/mp4' || mimeType === 'video/webm';
}

export function feedbackMediaExtensionForMime(mimeType) {
  switch (String(mimeType || '').toLowerCase()) {
    case 'image/png': return 'png';
    case 'image/jpeg': return 'jpg';
    case 'image/webp': return 'webp';
    case 'image/gif': return 'gif';
    case 'video/mp4': return 'mp4';
    case 'video/webm': return 'webm';
    default: return 'bin';
  }
}

/**
 * 解析 RFC 9110 单区间 HTTP Range 请求头（如 `bytes=0-1023`、`bytes=512-`、`bytes=-512`）。
 * 多区间请求返回 `{ mode: 'ignore' }` 交由服务端回退 200 全量；单区间越界返回 `{ mode: 'unsatisfiable' }` -> 416。
 */
export function parseSingleByteRange(rangeHeader, totalLength) {
  if (typeof rangeHeader !== 'string' || !rangeHeader.trim()) {
    return { mode: 'none' };
  }
  const trimmed = rangeHeader.trim();
  if (!trimmed.toLowerCase().startsWith('bytes=')) {
    return { mode: 'ignore' };
  }
  const spec = trimmed.slice(6).trim();
  if (!spec || spec.includes(',')) {
    return { mode: 'ignore' };
  }
  const m = /^(\d*)-(\d*)$/.exec(spec);
  if (!m) {
    return { mode: 'ignore' };
  }
  const [, startStr, endStr] = m;
  if (!startStr && !endStr) {
    return { mode: 'unsatisfiable' };
  }
  if (!Number.isFinite(totalLength) || totalLength <= 0) {
    return { mode: 'unsatisfiable' };
  }

  let start = 0;
  let end = totalLength - 1;
  if (!startStr) {
    const suffixLen = Number.parseInt(endStr, 10);
    if (!Number.isFinite(suffixLen) || suffixLen <= 0) {
      return { mode: 'unsatisfiable' };
    }
    start = Math.max(0, totalLength - suffixLen);
    end = totalLength - 1;
  } else {
    start = Number.parseInt(startStr, 10);
    if (!Number.isFinite(start) || start < 0 || start >= totalLength) {
      return { mode: 'unsatisfiable' };
    }
    if (endStr) {
      const parsedEnd = Number.parseInt(endStr, 10);
      if (!Number.isFinite(parsedEnd) || parsedEnd < start) {
        return { mode: 'unsatisfiable' };
      }
      end = Math.min(parsedEnd, totalLength - 1);
    }
  }
  return { mode: 'partial', start, end };
}

/**
 * 服务端兜底隐私脱敏（防止旧客户端或异常路径漏掉本地密钥/令牌/用户名路径）。
 */
export function redactFeedbackTextServerFallback(input) {
  if (typeof input !== 'string' || !input) return '';
  return input
    .replace(/([A-Za-z]:[/\\]Users[/\\])([^/\\\r\n\t"':*?<>|]+)/gi, '$1<USER>')
    .replace(/(https?:\/\/)([^/\s:@]+):([^/\s@]+)@/gi, '$1[REDACTED_CRED]@')
    .replace(/(Bearer\s+)[A-Za-z0-9\-._~+/]+=*/gi, '$1[REDACTED_TOKEN]')
    .replace(/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b/g, '[REDACTED_TOKEN]')
    .replace(
      /\b(?:ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9\-_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{16,})\b/g,
      '[REDACTED_KEY]'
    )
    .replace(
      /((?:password|passwd|secret|api[_-]?key|access[_-]?token|refresh[_-]?token|authorization)\s*[:=]\s*["']?)([^"'\s,;}\r\n]{4,})/gi,
      '$1[REDACTED_SECRET]'
    );
}

function generateAssetIdHex() {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  let hex = '';
  for (let i = 0; i < bytes.length; i++) {
    hex += bytes[i].toString(16).padStart(2, '0');
  }
  return hex;
}

function getFeedbackRateKeys(now = new Date()) {
  const y = now.getUTCFullYear();
  const m = pad2(now.getUTCMonth() + 1);
  const d = pad2(now.getUTCDate());
  const h = pad2(now.getUTCHours());
  return {
    hourKey: `hour:${y}-${m}-${d}-${h}`,
    dayKey: `day:${y}-${m}-${d}`,
  };
}

function sanitizeFeedbackLabelName(raw, fallback) {
  const cleaned = String(raw || '')
    .replace(/[\r\n`[\]()<>]/g, '')
    .trim()
    .slice(0, 80);
  return cleaned || fallback;
}

function formatAssetByteSize(bytes) {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function escapeMarkdownCodeFence(text) {
  return String(text || '').replace(/```/g, '`\u200b``');
}

function validateAndNormalizeFeedbackPayload(rawBodyObj) {
  if (!rawBodyObj || typeof rawBodyObj !== 'object' || Array.isArray(rawBodyObj)) {
    return { ok: false, status: 400, error: 'invalid_json' };
  }

  const rawType = typeof rawBodyObj.type === 'string' ? rawBodyObj.type.trim().toLowerCase() : '';
  if (!ALLOWED_FEEDBACK_TYPES.has(rawType)) {
    return { ok: false, status: 400, error: 'invalid_type' };
  }

  const rawTitle = typeof rawBodyObj.title === 'string' ? rawBodyObj.title.trim() : '';
  if (!rawTitle || rawTitle.length > FEEDBACK_MAX_TITLE_CHARS) {
    return { ok: false, status: 400, error: 'invalid_title' };
  }

  const rawDescription = rawBodyObj.description == null ? '' : rawBodyObj.description;
  if (typeof rawDescription !== 'string' || rawDescription.length > FEEDBACK_MAX_DESC_CHARS) {
    return { ok: false, status: 400, error: 'invalid_description' };
  }

  const rawSteps = rawBodyObj.stepsToReproduce == null ? '' : rawBodyObj.stepsToReproduce;
  if (typeof rawSteps !== 'string' || rawSteps.length > FEEDBACK_MAX_STEPS_CHARS) {
    return { ok: false, status: 400, error: 'invalid_steps' };
  }

  const rawContact = rawBodyObj.contact == null ? '' : rawBodyObj.contact;
  if (typeof rawContact !== 'string' || rawContact.length > FEEDBACK_MAX_CONTACT_CHARS) {
    return { ok: false, status: 400, error: 'invalid_contact' };
  }

  let mediaInputs = [];
  if (rawBodyObj.attachments !== undefined && rawBodyObj.attachments !== null) {
    if (!Array.isArray(rawBodyObj.attachments)) {
      return { ok: false, status: 400, error: 'invalid_screenshots' };
    }
    mediaInputs.push(...rawBodyObj.attachments);
  }
  if (rawBodyObj.screenshots !== undefined && rawBodyObj.screenshots !== null) {
    if (!Array.isArray(rawBodyObj.screenshots)) {
      return { ok: false, status: 400, error: 'invalid_screenshots' };
    }
    if (mediaInputs.length === 0) {
      mediaInputs.push(...rawBodyObj.screenshots);
    }
  }
  if (
    mediaInputs.length === 0 &&
    typeof rawBodyObj.screenshotDataUri === 'string' &&
    rawBodyObj.screenshotDataUri.trim().length > 0
  ) {
    mediaInputs = [{ name: 'screenshot', dataUri: rawBodyObj.screenshotDataUri.trim() }];
  }

  if (mediaInputs.length > FEEDBACK_MAX_SCREENSHOTS + FEEDBACK_MAX_CLIPS) {
    return { ok: false, status: 400, error: 'too_many_screenshots' };
  }

  const validatedScreenshots = [];
  let totalMediaBytes = 0;
  let imageCount = 0;
  let clipCount = 0;
  for (let i = 0; i < mediaInputs.length; i++) {
    const item = mediaInputs[i];
    const dataUri = typeof item === 'string'
      ? item.trim()
      : (item && typeof item === 'object' && typeof item.dataUri === 'string' ? item.dataUri.trim() : '');
    const m = FEEDBACK_DATA_URI_RE.exec(dataUri);
    if (!m) {
      return { ok: false, status: 400, error: 'invalid_screenshot_format' };
    }
    const mimeType = m[1].toLowerCase();
    const decoded = decodeBase64Strict(m[2]);
    if (!decoded || decoded.bytes.length === 0) {
      return { ok: false, status: 400, error: 'invalid_screenshot_base64' };
    }
    const maxSingleAllowed = Math.max(FEEDBACK_MAX_SINGLE_IMAGE_BYTES, FEEDBACK_MAX_SINGLE_CLIP_BYTES);
    if (decoded.bytes.length > maxSingleAllowed) {
      return { ok: false, status: 400, error: 'screenshot_too_large' };
    }
    const sanitized = validateAndSanitizeFeedbackMedia(mimeType, decoded.bytes);
    if (!sanitized.ok || !sanitized.bytes) {
      return { ok: false, status: 400, error: sanitized.error || 'invalid_media_structure' };
    }
    const explicitKind = (item && typeof item === 'object' && typeof item.kind === 'string')
      ? item.kind.trim().toLowerCase()
      : '';
    const isClip = isFeedbackVideoMime(mimeType) ||
      mimeType === 'image/gif' ||
      explicitKind === 'clip' ||
      (mimeType === 'image/webp' && sanitized.isAnimated);
    const kind = isClip ? 'clip' : 'image';
    if (isClip) {
      clipCount += 1;
      if (clipCount > FEEDBACK_MAX_CLIPS) {
        return { ok: false, status: 400, error: 'too_many_clips' };
      }
    } else {
      imageCount += 1;
      if (imageCount > FEEDBACK_MAX_SCREENSHOTS) {
        return { ok: false, status: 400, error: 'too_many_screenshots' };
      }
    }
    const singleLimit = isClip ? FEEDBACK_MAX_SINGLE_CLIP_BYTES : FEEDBACK_MAX_SINGLE_IMAGE_BYTES;
    if (sanitized.bytes.byteLength > singleLimit) {
      return { ok: false, status: 400, error: 'screenshot_too_large' };
    }
    totalMediaBytes += sanitized.bytes.byteLength;
    if (totalMediaBytes > FEEDBACK_MAX_TOTAL_MEDIA_BYTES) {
      return { ok: false, status: 400, error: 'screenshots_total_too_large' };
    }
    const fallbackName = isClip ? `clip_${clipCount}.${feedbackMediaExtensionForMime(mimeType)}` : `screenshot_${imageCount}`;
    const rawName = (item && typeof item === 'object') ? (item.name || item.originalName || fallbackName) : fallbackName;
    const rawDuration = (item && typeof item === 'object' && Number.isFinite(Number(item.durationSec)))
      ? Math.max(0, Math.min(60, Number(item.durationSec)))
      : 0;
    validatedScreenshots.push({
      name: sanitizeFeedbackLabelName(redactFeedbackTextServerFallback(String(rawName)), fallbackName),
      mimeType,
      kind,
      durationSec: rawDuration,
      byteSize: sanitized.bytes.byteLength,
      bytes: sanitized.bytes,
      cleanB64: encodeBytesToBase64(sanitized.bytes),
      strippedChunks: sanitized.strippedChunks,
    });
  }

  const envObj = (rawBodyObj.environment && typeof rawBodyObj.environment === 'object' && !Array.isArray(rawBodyObj.environment))
    ? rawBodyObj.environment
    : null;

  return {
    ok: true,
    data: {
      type: rawType,
      title: redactFeedbackTextServerFallback(rawTitle).replace(/[\r\n]+/g, ' ').trim(),
      description: redactFeedbackTextServerFallback(rawDescription).trim(),
      stepsToReproduce: redactFeedbackTextServerFallback(rawSteps).trim(),
      contact: redactFeedbackTextServerFallback(rawContact).replace(/[\r\n]+/g, ' ').trim(),
      environmentJson: envObj ? redactFeedbackTextServerFallback(JSON.stringify(envObj, null, 2)).slice(0, 4000) : '',
      isBetaFeedback: shouldTagFeedbackAsBeta(rawBodyObj),
      redactedMainLog: typeof rawBodyObj.redactedMainLog === 'string'
        ? redactFeedbackTextServerFallback(rawBodyObj.redactedMainLog)
        : '',
      redactedServiceLog: typeof rawBodyObj.redactedServiceLog === 'string'
        ? redactFeedbackTextServerFallback(rawBodyObj.redactedServiceLog)
        : '',
      redactedWindowKitLog: typeof rawBodyObj.redactedWindowKitLog === 'string'
        ? redactFeedbackTextServerFallback(rawBodyObj.redactedWindowKitLog)
        : '',
      redactedLatestCrash: typeof rawBodyObj.redactedLatestCrash === 'string'
        ? redactFeedbackTextServerFallback(rawBodyObj.redactedLatestCrash)
        : '',
      screenshots: validatedScreenshots,
    },
  };
}

function encodeBytesToBase64(bytes) {
  let bin = '';
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const sub = bytes.subarray(i, i + chunkSize);
    bin += String.fromCharCode(...sub);
  }
  return btoa(bin);
}

function buildFullDiagnosticLogText(normalized) {
  const sections = [];
  if (normalized.redactedLatestCrash && normalized.redactedLatestCrash.trim()) {
    sections.push(`=== latest_crash_redacted.txt ===\n${normalized.redactedLatestCrash.trim()}`);
  }
  if (normalized.redactedMainLog && normalized.redactedMainLog.trim()) {
    sections.push(`=== tools3000.log ===\n${normalized.redactedMainLog.trim()}`);
  }
  if (normalized.redactedWindowKitLog && normalized.redactedWindowKitLog.trim()) {
    sections.push(`=== window_kit.log ===\n${normalized.redactedWindowKitLog.trim()}`);
  }
  if (normalized.redactedServiceLog && normalized.redactedServiceLog.trim()) {
    sections.push(`=== Tools3000_Service.log ===\n${normalized.redactedServiceLog.trim()}`);
  }
  if (sections.length === 0) return '';
  const header = [
    '# Tools3000 Sanitized Diagnostic Log Bundle',
    `# Title: ${normalized.title || ''}`,
    `# Type: ${normalized.type || 'bug'}`,
    '',
  ].join('\n');
  let fullText = header + sections.join('\n\n') + '\n';
  const maxLogChars = 2 * 1024 * 1024;
  if (fullText.length > maxLogChars) {
    fullText = fullText.slice(fullText.length - maxLogChars);
  }
  return fullText;
}

function clipLogTailToBudget(rawText, budgetChars) {
  const escaped = escapeMarkdownCodeFence(rawText.trim());
  if (escaped.length <= budgetChars) return escaped;
  const prefixNotice = '... [truncated head; showing latest high-signal tail] ...\n';
  const keep = Math.max(64, budgetChars - prefixNotice.length);
  let tail = escaped.slice(escaped.length - keep);
  const firstNl = tail.indexOf('\n');
  if (firstNl > 0 && firstNl < 256) {
    tail = tail.slice(firstNl + 1);
  }
  return prefixNotice + tail;
}

export function buildFeedbackIssueMarkdown(normalized, hostedAssets = [], hostedLogAsset = null) {
  const parts = [];
  parts.push('> [INFO] Submitted via Tools3000 in-app feedback relay (Zero-IP edge gateway).');
  parts.push('');
  parts.push('### Description');
  parts.push(normalized.description || '(No description provided)');
  parts.push('');

  if (normalized.stepsToReproduce) {
    parts.push('### Steps to Reproduce');
    parts.push(normalized.stepsToReproduce);
    parts.push('');
  }

  if (normalized.contact) {
    parts.push('### Contact (Optional)');
    parts.push(normalized.contact);
    parts.push('');
  }

  if (hostedAssets.length > 0) {
    const staticImages = [];
    const clips = [];
    for (const asset of hostedAssets) {
      const mime = String(asset.mimeType || '').toLowerCase();
      const isClip = asset.kind === 'clip' || isFeedbackVideoMime(mime) || mime === 'image/gif';
      if (isClip) {
        clips.push(asset);
      } else {
        staticImages.push(asset);
      }
    }

    if (staticImages.length > 0) {
      parts.push(`### Screenshots (${staticImages.length})`);
      for (let i = 0; i < staticImages.length; i++) {
        const asset = staticImages[i];
        const alt = `screenshot_${i + 1}`;
        parts.push(`![${alt}](${asset.url})`);
        parts.push(`<sub>${asset.name} (${formatAssetByteSize(asset.byteSize)})</sub>`);
        parts.push('');
      }
    }

    if (clips.length > 0) {
      parts.push('### Screen Recording / 复现短录屏');
      for (const asset of clips) {
        const mime = String(asset.mimeType || '').toLowerCase();
        const durTag = asset.durationSec > 0 ? ` · ${asset.durationSec.toFixed(1)}s` : '';
        const sizeStr = formatAssetByteSize(asset.byteSize);
        if (isFeedbackVideoMime(mime)) {
          const watchUrl = asset.watchUrl || asset.url.replace('/v1/feedback/asset/', '/v1/feedback/watch/');
          parts.push(
            `**Screen Recording / 复现短录屏**: [点击观看短录屏 (${asset.name} · ${sizeStr}${durTag})](${watchUrl}) | [下载原视频](${asset.url}?download=1)`
          );
          parts.push('');
        } else {
          // image/gif 与动图 image/webp 直接输出标准 Markdown 图片语法，在 GitHub Issue 原位自动循环播放
          parts.push(`![clip](${asset.url})`);
          parts.push(`<sub>${asset.name} (${sizeStr}${durTag} · 90 天有效)</sub>`);
          parts.push('');
        }
      }
    }
  }

  if (normalized.environmentJson) {
    parts.push('### Environment Snapshot');
    parts.push('```json');
    parts.push(escapeMarkdownCodeFence(normalized.environmentJson));
    parts.push('```');
    parts.push('');
  }

  if (normalized.redactedLatestCrash) {
    const crashText = escapeMarkdownCodeFence(normalized.redactedLatestCrash.slice(0, 2000));
    parts.push('<details>');
    parts.push('<summary>Latest Crash / Terminate Summary</summary>');
    parts.push('');
    parts.push('```text');
    parts.push(crashText);
    parts.push('```');
    parts.push('</details>');
    parts.push('');
  }

  const logEntries = [];
  if (normalized.redactedMainLog && normalized.redactedMainLog.trim()) {
    logEntries.push({
      fileName: 'tools3000.log',
      weight: 0.60,
      text: normalized.redactedMainLog.trim(),
    });
  }
  if (normalized.redactedWindowKitLog && normalized.redactedWindowKitLog.trim()) {
    logEntries.push({
      fileName: 'window_kit.log',
      weight: 0.22,
      text: normalized.redactedWindowKitLog.trim(),
    });
  }
  if (normalized.redactedServiceLog && normalized.redactedServiceLog.trim()) {
    logEntries.push({
      fileName: 'Tools3000_Service.log',
      weight: 0.18,
      text: normalized.redactedServiceLog.trim(),
    });
  }

  if (hostedLogAsset || logEntries.length > 0) {
    parts.push('### Diagnostic Logs');
    if (hostedLogAsset && hostedLogAsset.url) {
      parts.push(
        `- **完整脱敏日志附件** (${formatAssetByteSize(hostedLogAsset.byteSize)} · 90 天有效): ` +
        `[在线查看完整日志](${hostedLogAsset.url}) | [下载完整日志 (.log)](${hostedLogAsset.url}?download=1)`
      );
      parts.push('');
    }
  }

  let body = parts.join('\n');

  if (logEntries.length > 0) {
    const wrappers = logEntries.map((entry) => {
      const open = `<details>\n<summary>脱敏运行日志 · ${entry.fileName}（自动裁剪高信噪比尾部）</summary>\n\n\`\`\`text\n`;
      const close = '\n```\n</details>\n\n';
      return { entry, open, close };
    });
    const wrapperOverhead = wrappers.reduce((acc, w) => acc + w.open.length + w.close.length, 0);
    let totalBudget = FEEDBACK_MAX_ISSUE_BODY_CHARS - body.length - wrapperOverhead;

    if (totalBudget > 256) {
      // 按主次权重独立分配配额，并把短日志未用完的预算结转给其余日志，确保主程序 tools3000.log 绝不被后台服务日志挤光
      const escapedLens = wrappers.map((w) => escapeMarkdownCodeFence(w.entry.text).length);
      const quotas = new Array(wrappers.length).fill(0);
      let remainingPool = totalBudget;
      let activeIndices = wrappers.map((_, i) => i);

      for (let round = 0; round < 3 && remainingPool > 0 && activeIndices.length > 0; round++) {
        const weightSum = activeIndices.reduce((acc, i) => acc + wrappers[i].entry.weight, 0);
        if (weightSum <= 0) break;
        const nextActive = [];
        let spentThisRound = 0;
        for (const i of activeIndices) {
          const share = Math.floor((remainingPool * wrappers[i].entry.weight) / weightSum);
          const need = escapedLens[i] - quotas[i];
          if (need <= share) {
            quotas[i] += need;
            spentThisRound += need;
          } else {
            quotas[i] += share;
            spentThisRound += share;
            nextActive.push(i);
          }
        }
        remainingPool -= spentThisRound;
        if (spentThisRound === 0) break;
        activeIndices = nextActive;
      }

      for (let i = 0; i < wrappers.length; i++) {
        if (quotas[i] < 128) continue;
        const excerpt = clipLogTailToBudget(wrappers[i].entry.text, quotas[i]);
        body += wrappers[i].open + excerpt + wrappers[i].close;
      }
    }
  }

  if (body.length > FEEDBACK_MAX_ISSUE_BODY_CHARS) {
    body = body.slice(0, FEEDBACK_MAX_ISSUE_BODY_CHARS);
  }
  return body;
}

async function storeFeedbackTextAssetInD1(db, fullLogText, nowSec, assetOrigin) {
  if (!db || !fullLogText || !fullLogText.trim()) return null;
  const bytes = new TextEncoder().encode(fullLogText);
  if (bytes.byteLength === 0) return null;
  const cleanB64 = encodeBytesToBase64(bytes);
  const sha256 = await sha256HexBytes(bytes);
  const assetId = generateAssetIdHex();
  const expiresAt = nowSec + FEEDBACK_ASSET_TTL_SEC;
  const mimeType = 'text/plain; charset=utf-8';
  const chunks = [];
  for (let offset = 0; offset < cleanB64.length; offset += FEEDBACK_ASSET_CHUNK_CHARS) {
    chunks.push(cleanB64.slice(offset, offset + FEEDBACK_ASSET_CHUNK_CHARS));
  }
  const statements = [
    db.prepare(
      'INSERT INTO feedback_assets (asset_id, mime_type, byte_size, chunk_count, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)'
    ).bind(assetId, mimeType, bytes.byteLength, chunks.length, nowSec, expiresAt),
  ];
  const chunkStmt = db.prepare(
    'INSERT INTO feedback_asset_chunks (asset_id, seq, data_b64) VALUES (?1, ?2, ?3)'
  );
  for (let seq = 0; seq < chunks.length; seq++) {
    statements.push(chunkStmt.bind(assetId, seq, chunks[seq]));
  }
  await db.batch(statements);
  return {
    assetId,
    name: 'tools3000_diagnostics.log',
    mimeType,
    byteSize: bytes.byteLength,
    chunkCount: chunks.length,
    sha256,
    url: `${assetOrigin}/v1/feedback/asset/${assetId}`,
  };
}

async function storeFeedbackAssetsInD1(db, screenshots, nowSec, assetOrigin) {
  const hosted = [];
  if (!screenshots || screenshots.length === 0) return hosted;

  const expiresAt = nowSec + FEEDBACK_ASSET_TTL_SEC;
  const statements = [];
  const metaStmt = db.prepare(
    'INSERT INTO feedback_assets (asset_id, mime_type, byte_size, chunk_count, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)'
  );
  const chunkStmt = db.prepare(
    'INSERT INTO feedback_asset_chunks (asset_id, seq, data_b64) VALUES (?1, ?2, ?3)'
  );

  for (const shot of screenshots) {
    const assetId = generateAssetIdHex();
    const chunks = [];
    for (let offset = 0; offset < shot.cleanB64.length; offset += FEEDBACK_ASSET_CHUNK_CHARS) {
      chunks.push(shot.cleanB64.slice(offset, offset + FEEDBACK_ASSET_CHUNK_CHARS));
    }
    statements.push(metaStmt.bind(assetId, shot.mimeType, shot.byteSize, chunks.length, nowSec, expiresAt));
    for (let seq = 0; seq < chunks.length; seq++) {
      statements.push(chunkStmt.bind(assetId, seq, chunks[seq]));
    }
    hosted.push({
      assetId,
      name: shot.name,
      mimeType: shot.mimeType,
      kind: shot.kind || (isFeedbackVideoMime(shot.mimeType) || shot.mimeType === 'image/gif' ? 'clip' : 'image'),
      durationSec: Number(shot.durationSec) || 0,
      byteSize: shot.byteSize,
      chunkCount: chunks.length,
      sha256: shot.sha256 || '',
      url: `${assetOrigin}/v1/feedback/asset/${assetId}`,
      watchUrl: `${assetOrigin}/v1/feedback/watch/${assetId}`,
    });
  }

  await db.batch(statements);
  return hosted;
}

/**
 * 查询 D1 恶意哈希黑名单；若旧库尚未执行 0003 迁移则安全降级不崩溃。
 */
async function hasAnyBlockedAssetHash(db, sha256List) {
  if (!db || !Array.isArray(sha256List) || sha256List.length === 0) return false;
  const unique = [...new Set(sha256List.filter((h) => typeof h === 'string' && FEEDBACK_SHA256_HEX_RE.test(h)))];
  if (unique.length === 0) return false;
  try {
    const stmt = db.prepare('SELECT sha256 FROM feedback_blocked_hashes WHERE sha256 = ?1');
    for (const hash of unique) {
      const row = await stmt.bind(hash.toLowerCase()).first();
      if (row && row.sha256) {
        return true;
      }
    }
  } catch {
    // 兼容未跑 0003_feedback_security_guard.sql 迁移的旧库实例，优雅降级不阻断正常提交
    return false;
  }
  return false;
}

/**
 * 记录 GitHub Issue 与托管附件（含诊断日志）的关联索引；旧库未迁移时静默降级不破坏建单回包。
 */
async function recordFeedbackIssueAssets(db, issueNumber, assets, nowSec) {
  if (!db || !Number.isSafeInteger(issueNumber) || issueNumber <= 0 || !Array.isArray(assets) || assets.length === 0) {
    return;
  }
  try {
    const stmt = db.prepare(
      'INSERT OR IGNORE INTO feedback_issue_assets (issue_number, asset_id, sha256, created_at) VALUES (?1, ?2, ?3, ?4)'
    );
    const batchStmts = assets
      .filter((a) => a && FEEDBACK_ASSET_ID_RE.test(String(a.assetId || '')))
      .map((a) => stmt.bind(issueNumber, a.assetId, String(a.sha256 || '').toLowerCase(), nowSec));
    if (batchStmts.length > 0) {
      await db.batch(batchStmts);
    }
  } catch {
    // 兼容旧库未执行 0003 迁移
  }
}

async function computeStoredAssetSha256(db, assetId) {
  try {
    const chunkRows = await db
      .prepare('SELECT seq, data_b64 FROM feedback_asset_chunks WHERE asset_id = ?1 ORDER BY seq ASC')
      .bind(assetId)
      .all();
    const rows = chunkRows?.results || [];
    if (rows.length === 0) return '';
    let joined = '';
    for (let i = 0; i < rows.length; i++) {
      if (Number(rows[i].seq) !== i || typeof rows[i].data_b64 !== 'string') {
        return '';
      }
      joined += rows[i].data_b64;
    }
    const decoded = decodeBase64Strict(joined);
    if (!decoded) return '';
    return await sha256HexBytes(decoded.bytes);
  } catch {
    return '';
  }
}

/**
 * 按 Issue 编号或 assetIds 物理清空反馈附件、关联映射，并按需拉黑内容 SHA-256。
 */
async function purgeFeedbackAssets(db, {
  issueNumber = 0,
  assetIds = [],
  hashes = [],
  blockHashes = false,
  reason = 'admin_purge',
  nowSec = Math.floor(Date.now() / 1000),
}) {
  const targetAssetIds = new Set();
  const targetHashes = new Set();

  for (const id of assetIds) {
    const cleanId = String(id || '').trim().toLowerCase();
    if (FEEDBACK_ASSET_ID_RE.test(cleanId)) {
      targetAssetIds.add(cleanId);
    }
  }
  for (const h of hashes) {
    const cleanHash = String(h || '').trim().toLowerCase();
    if (FEEDBACK_SHA256_HEX_RE.test(cleanHash)) {
      targetHashes.add(cleanHash);
    }
  }

  if (Number.isSafeInteger(issueNumber) && issueNumber > 0) {
    try {
      const linked = await db
        .prepare('SELECT asset_id, sha256 FROM feedback_issue_assets WHERE issue_number = ?1')
        .bind(issueNumber)
        .all();
      for (const row of linked?.results || []) {
        if (row && FEEDBACK_ASSET_ID_RE.test(String(row.asset_id || ''))) {
          targetAssetIds.add(String(row.asset_id).toLowerCase());
        }
        if (blockHashes && row && FEEDBACK_SHA256_HEX_RE.test(String(row.sha256 || ''))) {
          targetHashes.add(String(row.sha256).toLowerCase());
        }
      }
    } catch {
      // 若旧库无 feedback_issue_assets 表则忽略
    }
  }

  if (blockHashes && targetAssetIds.size > 0) {
    for (const id of targetAssetIds) {
      let foundHash = '';
      try {
        const row = await db
          .prepare('SELECT sha256 FROM feedback_issue_assets WHERE asset_id = ?1')
          .bind(id)
          .first();
        if (row && FEEDBACK_SHA256_HEX_RE.test(String(row.sha256 || ''))) {
          foundHash = String(row.sha256).toLowerCase();
        }
      } catch {
        // fallback below
      }
      if (!foundHash) {
        foundHash = await computeStoredAssetSha256(db, id);
      }
      if (foundHash) {
        targetHashes.add(foundHash);
      }
    }
  }

  const assetIdList = [...targetAssetIds];
  if (assetIdList.length > 0) {
    await cleanupFeedbackAssetsByIds(db, assetIdList);
  }

  try {
    const cleanupLinkStmts = [];
    if (Number.isSafeInteger(issueNumber) && issueNumber > 0) {
      cleanupLinkStmts.push(
        db.prepare('DELETE FROM feedback_issue_assets WHERE issue_number = ?1').bind(issueNumber)
      );
    }
    if (assetIdList.length > 0) {
      const delLinkByAsset = db.prepare('DELETE FROM feedback_issue_assets WHERE asset_id = ?1');
      for (const id of assetIdList) {
        cleanupLinkStmts.push(delLinkByAsset.bind(id));
      }
    }
    if (cleanupLinkStmts.length > 0) {
      await db.batch(cleanupLinkStmts);
    }
  } catch {
    // 若旧库无 feedback_issue_assets 表则跳过
  }

  const hashList = [...targetHashes];
  let blockedCount = 0;
  if (blockHashes && hashList.length > 0) {
    const cleanReason = String(reason || 'admin_purge').replace(/[\r\n]+/g, ' ').trim().slice(0, 200);
    const blockStmt = db.prepare(
      'INSERT OR REPLACE INTO feedback_blocked_hashes (sha256, reason, created_at) VALUES (?1, ?2, ?3)'
    );
    await db.batch(hashList.map((h) => blockStmt.bind(h, cleanReason, nowSec)));
    blockedCount = hashList.length;
  }

  return {
    deletedAssets: assetIdList.length,
    blockedHashes: blockedCount,
    assetIds: assetIdList,
    hashes: blockHashes ? hashList : [],
  };
}

async function cleanupFeedbackAssetsByIds(db, assetIds) {
  if (!db || !assetIds || assetIds.length === 0) return;
  const stmts = [];
  const delChunks = db.prepare('DELETE FROM feedback_asset_chunks WHERE asset_id = ?1');
  const delMeta = db.prepare('DELETE FROM feedback_assets WHERE asset_id = ?1');
  for (const id of assetIds) {
    stmts.push(delChunks.bind(id), delMeta.bind(id));
  }
  await db.batch(stmts);
}

async function cleanupExpiredFeedbackAssets(db, nowSec) {
  if (!db) return;
  await db.batch([
    db.prepare(
      'DELETE FROM feedback_asset_chunks WHERE asset_id IN (SELECT asset_id FROM feedback_assets WHERE expires_at <= ?1)'
    ).bind(nowSec),
    db.prepare('DELETE FROM feedback_assets WHERE expires_at <= ?1').bind(nowSec),
  ]);
}

async function handleFeedbackSubmit(request, env, ctx) {
  const githubToken = String(env.FEEDBACK_GITHUB_TOKEN || env.GITHUB_TOKEN || '').trim();
  const isDryRun = env.FEEDBACK_DRY_RUN === '1' || env.FEEDBACK_DRY_RUN === 'true' || env.FEEDBACK_DRY_RUN === true;

  // 1. Token / dry-run preflight
  if (!githubToken && !isDryRun) {
    return jsonResponse({ ok: false, error: 'relay_not_configured' }, 503);
  }

  const now = new Date();
  const nowSec = Math.floor(now.getTime() / 1000);

  // 2. Lightweight stateless SHA-256 PoW verification (zero D1 operations)
  const powChallenge = request.headers.get('x-tools3000-pow-challenge') || '';
  const powNonce = request.headers.get('x-tools3000-pow-nonce') || '';
  const powCheck = await verifyFeedbackPow(powChallenge, powNonce, nowSec);
  if (!powCheck.ok) {
    return jsonResponse({ ok: false, error: 'invalid_pow' }, 400);
  }

  if (!env.STATS_DB) {
    return jsonResponse({ ok: false, error: 'storage_unavailable' }, 503);
  }

  // 3. Payload size check & strict JSON + image magic/structure validation BEFORE touching D1
  const contentLenHeader = request.headers.get('content-length');
  if (contentLenHeader) {
    const declaredLen = Number.parseInt(contentLenHeader, 10);
    if (Number.isFinite(declaredLen) && declaredLen > FEEDBACK_MAX_BODY_BYTES) {
      return jsonResponse({ ok: false, error: 'payload_too_large' }, 413);
    }
  }

  let rawText = '';
  try {
    const buf = await request.arrayBuffer();
    if (buf.byteLength > FEEDBACK_MAX_BODY_BYTES) {
      return jsonResponse({ ok: false, error: 'payload_too_large' }, 413);
    }
    rawText = new TextDecoder('utf-8').decode(buf);
  } catch {
    return jsonResponse({ ok: false, error: 'invalid_body' }, 400);
  }

  let parsedBody = null;
  try {
    parsedBody = JSON.parse(rawText);
  } catch {
    return jsonResponse({ ok: false, error: 'invalid_json' }, 400);
  }

  const validated = validateAndNormalizeFeedbackPayload(parsedBody);
  if (!validated.ok) {
    return jsonResponse({ ok: false, error: validated.error }, validated.status);
  }
  const normalized = validated.data;

  // 3.5 Compute SHA-256 on sanitized media bytes & check D1 blocked-hash blacklist (read-only, zero D1 writes)
  if (normalized.screenshots.length > 0) {
    const mediaHashes = [];
    for (const shot of normalized.screenshots) {
      const hashHex = await sha256HexBytes(shot.bytes);
      shot.sha256 = hashHex;
      mediaHashes.push(hashHex);
    }
    const isBlocked = await hasAnyBlockedAssetHash(env.STATS_DB, mediaHashes);
    if (isBlocked) {
      return jsonResponse({ ok: false, error: 'asset_hash_blocked' }, 403);
    }
  }

  // 4. D1 replay guard & global zero-IP rate limits (executed only after payload validation succeeds)
  const hourLimit = Math.max(
    1,
    Number.parseInt(String(env.FEEDBACK_RATE_LIMIT_HOUR || FEEDBACK_RATE_LIMIT_HOUR_DEFAULT), 10) ||
      FEEDBACK_RATE_LIMIT_HOUR_DEFAULT
  );
  const dayLimit = Math.max(
    1,
    Number.parseInt(String(env.FEEDBACK_RATE_LIMIT_DAY || FEEDBACK_RATE_LIMIT_DAY_DEFAULT), 10) ||
      FEEDBACK_RATE_LIMIT_DAY_DEFAULT
  );
  const { hourKey, dayKey } = getFeedbackRateKeys(now);

  try {
    // 顺带清理过期 nonce
    await env.STATS_DB
      .prepare('DELETE FROM feedback_pow_nonces WHERE expires_at <= ?1')
      .bind(nowSec)
      .run();

    // 防重放：同一 challenge:nonce 仅允许消费一次
    const existingNonce = await env.STATS_DB
      .prepare('SELECT nonce_hash FROM feedback_pow_nonces WHERE nonce_hash = ?1')
      .bind(powCheck.digestHex)
      .first();
    if (existingNonce) {
      return jsonResponse({ ok: false, error: 'pow_replayed' }, 400);
    }

    // 全局限流检查（不记录任何 IP）
    const rateRows = await env.STATS_DB
      .prepare('SELECT bucket_key, count FROM feedback_rate_buckets WHERE bucket_key IN (?1, ?2)')
      .bind(hourKey, dayKey)
      .all();
    const rateMap = new Map();
    for (const row of rateRows?.results || []) {
      rateMap.set(row.bucket_key, Number(row.count) || 0);
    }
    if ((rateMap.get(hourKey) || 0) >= hourLimit || (rateMap.get(dayKey) || 0) >= dayLimit) {
      return jsonResponse({ ok: false, error: 'rate_limited' }, 429);
    }

    // 原子占位 PoW nonce（并发重放竞争兜底）
    const insertRes = await env.STATS_DB
      .prepare('INSERT OR IGNORE INTO feedback_pow_nonces (nonce_hash, expires_at) VALUES (?1, ?2)')
      .bind(powCheck.digestHex, nowSec + FEEDBACK_POW_NONCE_TTL_SEC)
      .run();
    if (insertRes && insertRes.meta && insertRes.meta.changes === 0) {
      return jsonResponse({ ok: false, error: 'pow_replayed' }, 400);
    }
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }

  // 5. Increment global hour/day rate buckets after payload passes validation
  try {
    const incRateStmt = env.STATS_DB.prepare(
      'INSERT INTO feedback_rate_buckets (bucket_key, count, updated_at) VALUES (?1, 1, ?2) ON CONFLICT(bucket_key) DO UPDATE SET count = count + 1, updated_at = excluded.updated_at'
    );
    await env.STATS_DB.batch([
      incRateStmt.bind(hourKey, nowSec),
      incRateStmt.bind(dayKey, nowSec),
    ]);
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }

  // 6. Store sanitized screenshots + full sanitized diagnostic log in D1 with 512 KiB chunks
  const assetOrigin = getFeedbackMediaBaseOrigin(env);
  let hostedAssets = [];
  let hostedLogAsset = null;
  if (normalized.screenshots.length > 0) {
    try {
      hostedAssets = await storeFeedbackAssetsInD1(env.STATS_DB, normalized.screenshots, nowSec, assetOrigin);
    } catch {
      return jsonResponse({ ok: false, error: 'asset_storage_failed' }, 503);
    }
  }
  const fullDiagnosticLogText = buildFullDiagnosticLogText(normalized);
  if (fullDiagnosticLogText) {
    try {
      hostedLogAsset = await storeFeedbackTextAssetInD1(env.STATS_DB, fullDiagnosticLogText, nowSec, assetOrigin);
    } catch {
      // 日志附件落库失败不阻断提交，正文独立配额折叠块仍完整保留尾部日志
      hostedLogAsset = null;
    }
  }
  const allHostedAssetRecords = [
    ...hostedAssets,
    ...(hostedLogAsset ? [hostedLogAsset] : []),
  ];
  const allHostedAssetIds = allHostedAssetRecords.map((a) => a.assetId);
  if (ctx && typeof ctx.waitUntil === 'function') {
    ctx.waitUntil(cleanupExpiredFeedbackAssets(env.STATS_DB, nowSec).catch(() => undefined));
  }

  // 7. Build structured GitHub Issue body & submit to GitHub Issues API
  const typeMeta = FEEDBACK_TYPE_META[normalized.type] || FEEDBACK_TYPE_META.bug;
  const issueTitle = (normalized.title.startsWith('[')
    ? normalized.title
    : `[${typeMeta.tag}] ${normalized.title}`
  ).slice(0, 240);
  const issueBody = buildFeedbackIssueMarkdown(normalized, hostedAssets, hostedLogAsset);
  const labelSet = new Set(['via-in-app', typeMeta.label]);
  if (normalized.isBetaFeedback) {
    labelSet.add('beta');
  }
  const labels = [...labelSet];

  const owner = env.GITHUB_OWNER || DEFAULT_OWNER;
  const repo = env.GITHUB_REPO || DEFAULT_REPO;

  const attachedClipsCount = hostedAssets.filter((a) => a.kind === 'clip').length;
  const attachedImagesCount = hostedAssets.length - attachedClipsCount;

  if (isDryRun && !githubToken) {
    const simulatedNumber = 99999;
    await recordFeedbackIssueAssets(env.STATS_DB, simulatedNumber, allHostedAssetRecords, nowSec);
    const dryBody = {
      ok: true,
      dryRun: true,
      trackingId: `#${simulatedNumber}`,
      issueNumber: simulatedNumber,
      issueUrl: `https://github.com/${owner}/${repo}/issues/${simulatedNumber}`,
      attachedScreenshots: attachedImagesCount,
    };
    if (attachedClipsCount > 0) {
      dryBody.attachedClips = attachedClipsCount;
    }
    return jsonResponse(dryBody, 201);
  }

  let ghResp = null;
  try {
    ghResp = await fetch(`https://api.github.com/repos/${owner}/${repo}/issues`, {
      method: 'POST',
      headers: {
        'User-Agent': 'Tools3000-Feedback-Relay/1.0',
        'Authorization': `Bearer ${githubToken}`,
        'Accept': 'application/vnd.github+json',
        'X-GitHub-Api-Version': '2022-11-28',
        'Content-Type': 'application/json; charset=utf-8',
      },
      body: JSON.stringify({
        title: issueTitle,
        body: issueBody,
        labels,
      }),
    });
  } catch {
    if (allHostedAssetIds.length > 0 && ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(cleanupFeedbackAssetsByIds(env.STATS_DB, allHostedAssetIds).catch(() => undefined));
    }
    return jsonResponse({ ok: false, error: 'github_upstream_unreachable' }, 502);
  }

  if (!ghResp.ok) {
    if (allHostedAssetIds.length > 0 && ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(cleanupFeedbackAssetsByIds(env.STATS_DB, allHostedAssetIds).catch(() => undefined));
    }
    const errCode = (ghResp.status === 403 || ghResp.status === 429)
      ? 'github_upstream_rate_limited'
      : `github_upstream_http_${ghResp.status}`;
    return jsonResponse({ ok: false, error: errCode }, 503);
  }

  let created = null;
  try {
    created = await ghResp.json();
  } catch {
    return jsonResponse({ ok: false, error: 'github_invalid_response' }, 502);
  }

  const issueNumber = Number(created?.number || 0);
  await recordFeedbackIssueAssets(env.STATS_DB, issueNumber, allHostedAssetRecords, nowSec);
  const issueUrl = (typeof created?.html_url === 'string' && created.html_url.startsWith('https://github.com/'))
    ? created.html_url
    : `https://github.com/${owner}/${repo}/issues/${issueNumber}`;

  const respPayload = {
    ok: true,
    trackingId: `#${issueNumber}`,
    issueNumber,
    issueUrl,
    attachedScreenshots: attachedImagesCount,
  };
  if (attachedClipsCount > 0) {
    respPayload.attachedClips = attachedClipsCount;
  }
  return jsonResponse(respPayload, 201);
}

/**
 * 应急一键清理入口（POST /v1/feedback/admin/purge）：
 * 需严格携带 Authorization: Bearer <FEEDBACK_ADMIN_TOKEN>（常量时间比对），未配置 Secret 默认 503 禁用。
 */
async function handleFeedbackAdminPurge(request, env) {
  const adminToken = String((env && env.FEEDBACK_ADMIN_TOKEN) || '').trim();
  if (!adminToken) {
    return jsonResponse({ ok: false, error: 'admin_purge_not_configured' }, 503);
  }
  const authHeader = request.headers.get('authorization') || '';
  const provided = authHeader.startsWith('Bearer ') ? authHeader.slice(7).trim() : '';
  if (!(await timingSafeEqualSha256(provided, adminToken))) {
    return jsonResponse({ ok: false, error: 'unauthorized' }, 401);
  }
  if (!env.STATS_DB) {
    return jsonResponse({ ok: false, error: 'storage_unavailable' }, 503);
  }

  let body;
  try {
    body = await request.json();
  } catch {
    return jsonResponse({ ok: false, error: 'invalid_json' }, 400);
  }
  if (!body || typeof body !== 'object' || Array.isArray(body)) {
    return jsonResponse({ ok: false, error: 'invalid_json' }, 400);
  }

  const issueNumber = body.issueNumber !== undefined && body.issueNumber !== null
    ? Number(body.issueNumber)
    : 0;
  const hasValidIssue = Number.isSafeInteger(issueNumber) && issueNumber > 0;
  if (body.issueNumber !== undefined && body.issueNumber !== null && !hasValidIssue) {
    return jsonResponse({ ok: false, error: 'invalid_purge_target' }, 400);
  }

  const rawAssetIds = Array.isArray(body.assetIds) ? body.assetIds : [];
  if (body.assetIds !== undefined && !Array.isArray(body.assetIds)) {
    return jsonResponse({ ok: false, error: 'invalid_purge_target' }, 400);
  }
  if (rawAssetIds.length > FEEDBACK_PURGE_MAX_ASSET_IDS) {
    return jsonResponse({ ok: false, error: 'too_many_asset_ids' }, 400);
  }
  const validAssetIds = [];
  for (const id of rawAssetIds) {
    const s = String(id || '').trim().toLowerCase();
    if (!FEEDBACK_ASSET_ID_RE.test(s)) {
      return jsonResponse({ ok: false, error: 'invalid_purge_target' }, 400);
    }
    validAssetIds.push(s);
  }

  const rawHashes = Array.isArray(body.hashes) ? body.hashes : [];
  if (body.hashes !== undefined && !Array.isArray(body.hashes)) {
    return jsonResponse({ ok: false, error: 'invalid_purge_target' }, 400);
  }
  if (rawHashes.length > FEEDBACK_PURGE_MAX_ASSET_IDS) {
    return jsonResponse({ ok: false, error: 'too_many_hashes' }, 400);
  }
  const validHashes = [];
  for (const h of rawHashes) {
    const s = String(h || '').trim().toLowerCase();
    if (!FEEDBACK_SHA256_HEX_RE.test(s)) {
      return jsonResponse({ ok: false, error: 'invalid_purge_target' }, 400);
    }
    validHashes.push(s);
  }

  if (!hasValidIssue && validAssetIds.length === 0 && validHashes.length === 0) {
    return jsonResponse({ ok: false, error: 'invalid_purge_target' }, 400);
  }

  const blockHashes = body.blockHashes === true || (validHashes.length > 0 && body.blockHashes !== false);
  const reason = typeof body.reason === 'string' && body.reason.trim()
    ? body.reason.trim()
    : 'admin_purge';
  const nowSec = Math.floor(Date.now() / 1000);

  try {
    const result = await purgeFeedbackAssets(env.STATS_DB, {
      issueNumber: hasValidIssue ? issueNumber : 0,
      assetIds: validAssetIds,
      hashes: validHashes,
      blockHashes,
      reason,
      nowSec,
    });
    return jsonResponse({ ok: true, ...result }, 200);
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }
}

/**
 * GitHub Issues Webhook 联动清理入口（POST /v1/feedback/webhook/github）：
 * 严格使用 WebCrypto HMAC-SHA256 校验 X-Hub-Signature-256；
 * 当 Issue 被删除或打上 spam / malicious / abuse 标签时自动物理清空关联附件（malicious / abuse 同时拉黑哈希）。
 */
async function handleFeedbackGitHubWebhook(request, env) {
  const webhookSecret = String((env && env.FEEDBACK_GITHUB_WEBHOOK_SECRET) || '').trim();
  if (!webhookSecret) {
    return jsonResponse({ ok: false, error: 'webhook_not_configured' }, 503);
  }
  if (!env.STATS_DB) {
    return jsonResponse({ ok: false, error: 'storage_unavailable' }, 503);
  }

  const contentLen = Number.parseInt(request.headers.get('content-length') || '', 10);
  if (Number.isFinite(contentLen) && contentLen > FEEDBACK_WEBHOOK_MAX_BODY_BYTES) {
    return jsonResponse({ ok: false, error: 'payload_too_large' }, 413);
  }

  let rawBytes;
  try {
    const buf = await request.arrayBuffer();
    if (buf.byteLength > FEEDBACK_WEBHOOK_MAX_BODY_BYTES) {
      return jsonResponse({ ok: false, error: 'payload_too_large' }, 413);
    }
    rawBytes = new Uint8Array(buf);
  } catch {
    return jsonResponse({ ok: false, error: 'invalid_body' }, 400);
  }

  const sigHeader = request.headers.get('x-hub-signature-256') || '';
  const sigOk = await verifyGitHubWebhookSignature(webhookSecret, rawBytes, sigHeader);
  if (!sigOk) {
    return jsonResponse({ ok: false, error: 'invalid_signature' }, 401);
  }

  const eventName = (request.headers.get('x-github-event') || '').trim().toLowerCase();
  if (eventName === 'ping') {
    return jsonResponse({ ok: true, event: 'ping', action: 'pong' }, 200);
  }
  if (eventName !== 'issues') {
    return jsonResponse({ ok: true, ignored: true, reason: 'unsupported_event' }, 200);
  }

  let payload;
  try {
    payload = JSON.parse(new TextDecoder('utf-8').decode(rawBytes));
  } catch {
    return jsonResponse({ ok: false, error: 'invalid_json' }, 400);
  }

  const expectedFullRepo = `${(env.GITHUB_OWNER || DEFAULT_OWNER)}/${(env.GITHUB_REPO || DEFAULT_REPO)}`.toLowerCase();
  const payloadRepo = String(payload?.repository?.full_name || '').trim().toLowerCase();
  if (payloadRepo && payloadRepo !== expectedFullRepo) {
    return jsonResponse({ ok: true, ignored: true, reason: 'repository_mismatch' }, 200);
  }

  const action = String(payload?.action || '').trim().toLowerCase();
  const issueNumber = Number(payload?.issue?.number || 0);
  let shouldPurge = false;
  let blockHashes = false;
  let reason = '';

  if (action === 'deleted') {
    shouldPurge = true;
    blockHashes = false;
    reason = 'github_issue_deleted';
  } else if (action === 'labeled') {
    const labelName = String(payload?.label?.name || '').trim().toLowerCase();
    if (FEEDBACK_WEBHOOK_PURGE_LABELS.has(labelName)) {
      shouldPurge = true;
      blockHashes = FEEDBACK_WEBHOOK_BLOCK_LABELS.has(labelName);
      reason = `github_label_${labelName}`;
    }
  }

  if (!shouldPurge) {
    return jsonResponse({ ok: true, ignored: true, reason: 'event_not_actionable' }, 200);
  }
  if (!Number.isSafeInteger(issueNumber) || issueNumber <= 0) {
    return jsonResponse({ ok: false, error: 'invalid_issue_number' }, 400);
  }

  try {
    const result = await purgeFeedbackAssets(env.STATS_DB, {
      issueNumber,
      blockHashes,
      reason,
      nowSec: Math.floor(Date.now() / 1000),
    });
    return jsonResponse({
      ok: true,
      action,
      issueNumber,
      reason,
      ...result,
    }, 200);
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }
}

async function handleFeedbackAssetGet(request, pathname, env, ctx) {
  const assetId = pathname.slice('/v1/feedback/asset/'.length);
  if (!FEEDBACK_ASSET_ID_RE.test(assetId)) {
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }
  if (!env.STATS_DB) {
    return jsonResponse({ ok: false, error: 'storage_unavailable' }, 503);
  }

  const nowSec = Math.floor(Date.now() / 1000);
  let meta = null;
  try {
    meta = await env.STATS_DB
      .prepare('SELECT asset_id, mime_type, byte_size, chunk_count, expires_at FROM feedback_assets WHERE asset_id = ?1')
      .bind(assetId)
      .first();
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }

  if (!meta) {
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }

  if (Number(meta.expires_at || 0) <= nowSec) {
    if (ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(cleanupFeedbackAssetsByIds(env.STATS_DB, [assetId]).catch(() => undefined));
    }
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }

  let chunkRows = null;
  try {
    chunkRows = await env.STATS_DB
      .prepare('SELECT seq, data_b64 FROM feedback_asset_chunks WHERE asset_id = ?1 ORDER BY seq ASC')
      .bind(assetId)
      .all();
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }

  const rows = chunkRows?.results || [];
  const expectedChunks = Number(meta.chunk_count || 0);
  if (expectedChunks <= 0 || rows.length !== expectedChunks) {
    return jsonResponse({ ok: false, error: 'asset_corrupted' }, 404);
  }

  let joinedB64 = '';
  for (let i = 0; i < rows.length; i++) {
    if (Number(rows[i].seq) !== i || typeof rows[i].data_b64 !== 'string') {
      return jsonResponse({ ok: false, error: 'asset_corrupted' }, 404);
    }
    joinedB64 += rows[i].data_b64;
  }

  const decoded = decodeBase64Strict(joinedB64);
  if (!decoded) {
    return jsonResponse({ ok: false, error: 'asset_corrupted' }, 404);
  }

  const url = new URL(request.url);
  const mimeType = meta.mime_type || 'application/octet-stream';
  const totalBytes = decoded.bytes.byteLength;
  const headers = {
    'content-type': mimeType,
    'accept-ranges': 'bytes',
    'cache-control': 'public, max-age=86400, immutable',
    'x-content-type-options': 'nosniff',
    'referrer-policy': 'no-referrer',
    'cross-origin-resource-policy': 'cross-origin',
    'content-security-policy': "default-src 'none'",
    'x-tools3000-zero-pii': 'true',
  };
  if (url.searchParams.get('download') === '1') {
    if (mimeType.startsWith('text/plain')) {
      headers['content-disposition'] = 'attachment; filename="tools3000_diagnostics.log"';
    } else {
      const ext = feedbackMediaExtensionForMime(mimeType);
      headers['content-disposition'] = `attachment; filename="tools3000_feedback_${assetId.slice(0, 12)}.${ext}"`;
    }
  }

  const rangeCheck = parseSingleByteRange(request.headers.get('range') || '', totalBytes);
  if (rangeCheck.mode === 'unsatisfiable') {
    return new Response(null, {
      status: 416,
      headers: {
        ...headers,
        'content-range': `bytes */${totalBytes}`,
      },
    });
  }

  if (rangeCheck.mode === 'partial') {
    const slice = decoded.bytes.subarray(rangeCheck.start, rangeCheck.end + 1);
    headers['content-range'] = `bytes ${rangeCheck.start}-${rangeCheck.end}/${totalBytes}`;
    headers['content-length'] = String(slice.byteLength);
    if (request.method === 'HEAD') {
      return new Response(null, { status: 206, headers });
    }
    return new Response(slice, { status: 206, headers });
  }

  headers['content-length'] = String(totalBytes);
  if (request.method === 'HEAD') {
    return new Response(null, { status: 200, headers });
  }
  return new Response(decoded.bytes, { status: 200, headers });
}

/**
 * 极简零追踪 HTML5 短录屏安全播放页（/v1/feedback/watch/:id）。
 * 严苛 CSP 锁死外域资源与脚本，自动适配系统深浅色，支持视频 Range 拖动与原始下载。
 */
export function renderFeedbackWatchHtml(assetId, mimeType, byteSize) {
  const safeId = escapeHtml(assetId);
  const safeMime = String(mimeType || '').toLowerCase();
  const extLabel = feedbackMediaExtensionForMime(safeMime).toUpperCase();
  const sizeLabel = formatAssetByteSize(Number(byteSize) || 0);
  const assetPath = `/v1/feedback/asset/${safeId}`;
  const downloadPath = `${assetPath}?download=1`;
  const isVideo = isFeedbackVideoMime(safeMime);

  const mediaTag = isVideo
    ? `<video controls playsinline preload="metadata" src="${assetPath}"></video>`
    : `<img src="${assetPath}" alt="Tools3000 feedback media">`;

  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta name="color-scheme" content="light dark">
<title>Tools3000 Screen Recording (${escapeHtml(extLabel)} · ${escapeHtml(sizeLabel)})</title>
<style>
  :root {
    color-scheme: light dark;
    --bg: #f6f8fa;
    --card: #ffffff;
    --border: rgba(15, 23, 42, 0.12);
    --text: #0f172a;
    --muted: #475569;
    --accent: #2563eb;
    --accent-hover: #1d4ed8;
    --stage: #0b0f19;
  }
  @media (prefers-color-scheme: dark) {
    :root {
      --bg: #0b0f17;
      --card: #131924;
      --border: rgba(248, 250, 252, 0.12);
      --text: #f1f5f9;
      --muted: #94a3b8;
      --accent: #3b82f6;
      --accent-hover: #60a5fa;
      --stage: #05070c;
    }
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    min-height: 100vh;
    background: var(--bg);
    color: var(--text);
    font-family: 'Segoe UI Variable Text', -apple-system, BlinkMacSystemFont, 'PingFang SC', 'Microsoft YaHei UI', sans-serif;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }
  main {
    width: min(960px, 100%);
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 14px;
    padding: 18px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.12);
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 14px;
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  h1 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }
  .badge {
    display: inline-flex;
    align-items: center;
    padding: 2px 9px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    border: 1px solid var(--border);
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 7px 14px;
    border-radius: 8px;
    background: var(--accent);
    color: #ffffff;
    text-decoration: none;
    font-size: 13px;
    font-weight: 600;
  }
  .btn:hover { background: var(--accent-hover); }
  .stage {
    width: 100%;
    background: var(--stage);
    border-radius: 10px;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--border);
  }
  video, img {
    display: block;
    max-width: 100%;
    max-height: 74vh;
    width: auto;
    height: auto;
  }
  footer {
    margin-top: 12px;
    font-size: 12px;
    color: var(--muted);
    display: flex;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
</head>
<body>
<main>
  <header>
    <div class="meta">
      <h1>Tools3000 Screen Recording</h1>
      <span class="badge">${escapeHtml(extLabel)}</span>
      <span class="badge">${escapeHtml(sizeLabel)}</span>
    </div>
    <a class="btn" href="${downloadPath}" download referrerpolicy="no-referrer">Download / 下载原文件</a>
  </header>
  <div class="stage">${mediaTag}</div>
  <footer>
    <span>Zero-tracking isolated media viewer · 零追踪隔离播放页</span>
    <span>Auto-expires after 90 days · 90 天后自动清理</span>
  </footer>
</main>
</body>
</html>`;
}

async function handleFeedbackWatchGet(request, pathname, env, ctx) {
  const assetId = pathname.slice('/v1/feedback/watch/'.length);
  if (!FEEDBACK_ASSET_ID_RE.test(assetId)) {
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }
  if (!env.STATS_DB) {
    return jsonResponse({ ok: false, error: 'storage_unavailable' }, 503);
  }

  const nowSec = Math.floor(Date.now() / 1000);
  let meta = null;
  try {
    meta = await env.STATS_DB
      .prepare('SELECT asset_id, mime_type, byte_size, chunk_count, expires_at FROM feedback_assets WHERE asset_id = ?1')
      .bind(assetId)
      .first();
  } catch {
    return jsonResponse({ ok: false, error: 'storage_error' }, 503);
  }

  if (!meta) {
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }
  if (Number(meta.expires_at || 0) <= nowSec) {
    if (ctx && typeof ctx.waitUntil === 'function') {
      ctx.waitUntil(cleanupFeedbackAssetsByIds(env.STATS_DB, [assetId]).catch(() => undefined));
    }
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }

  const mimeType = String(meta.mime_type || '').toLowerCase();
  if (!ALLOWED_FEEDBACK_MEDIA_MIMES.has(mimeType)) {
    return jsonResponse({ ok: false, error: 'asset_not_found' }, 404);
  }

  const html = renderFeedbackWatchHtml(assetId, mimeType, Number(meta.byte_size || 0));
  const headers = {
    'content-type': 'text/html; charset=utf-8',
    'cache-control': 'public, max-age=3600',
    'x-content-type-options': 'nosniff',
    'referrer-policy': 'no-referrer',
    'x-robots-tag': 'noindex, nofollow',
    'content-security-policy': "default-src 'none'; media-src 'self'; img-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    'x-tools3000-zero-pii': 'true',
  };
  if (request.method === 'HEAD') {
    return new Response(null, { status: 200, headers });
  }
  return new Response(html, { status: 200, headers });
}

export const FEEDBACK_STATUS_MAX_IDS = 20;
export const FEEDBACK_STATUS_CACHE_TTL_SEC = 300;
export const FEEDBACK_STATUS_NEGATIVE_CACHE_TTL_SEC = 60;
export const FEEDBACK_STATUS_FRESH_CACHE_TTL_SEC = 10;
export const FEEDBACK_STATUS_FRESH_COOLDOWN_SEC = 10;
export const FEEDBACK_STATUS_MAX_FRESH_IDS = 5;
const FEEDBACK_STATUS_REPLY_MAX_CHARS = 280;
const FEEDBACK_STATUS_ID_RE = /^[1-9]\d{0,6}$/;
const FEEDBACK_MAINTAINER_ASSOCIATIONS = new Set(['OWNER', 'MEMBER', 'COLLABORATOR']);

/**
 * 严格解析 `/v1/feedback/status?ids=...` 中的公开 Issue 编号集合：
 * 仅允许正整数、自动去重并升序排序（提高边缘缓存命中率），单次最多 20 条。
 */
export function parseFeedbackStatusIds(rawIds) {
  if (typeof rawIds !== 'string' || !rawIds.trim()) {
    return [];
  }
  const unique = new Set();
  for (const part of rawIds.split(',')) {
    const token = part.trim();
    if (!FEEDBACK_STATUS_ID_RE.test(token)) {
      continue;
    }
    const num = Number.parseInt(token, 10);
    if (Number.isSafeInteger(num) && num > 0) {
      unique.add(num);
    }
    if (unique.size >= FEEDBACK_STATUS_MAX_IDS) {
      break;
    }
  }
  return [...unique].sort((a, b) => a - b);
}

/**
 * 将 GitHub Issue 评论 Markdown 提炼为简洁、零 Emoji 的纯文本摘要，便于桌面端卡片回显。
 */
export function summarizeFeedbackReplyBody(rawBody, maxChars = FEEDBACK_STATUS_REPLY_MAX_CHARS) {
  if (typeof rawBody !== 'string' || !rawBody.trim()) {
    return '';
  }
  let text = rawBody
    .replace(/<!--[\s\S]*?-->/g, ' ')
    .replace(/```[\s\S]*?```/g, ' [code] ')
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]+>/g, ' ')
    .replace(/^[ \t]*>+[ \t]?/gm, '')
    .replace(/^[ \t]*#{1,6}[ \t]+/gm, '')
    .replace(/[*_`~]/g, '')
    .replace(/\p{Extended_Pictographic}/gu, '')
    .replace(/\r?\n+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  if (!text) {
    return '';
  }
  const limit = Math.max(32, Number(maxChars) || FEEDBACK_STATUS_REPLY_MAX_CHARS);
  if (text.length > limit) {
    text = `${text.slice(0, limit - 3).trimEnd()}...`;
  }
  return text;
}

function isBotComment(comment) {
  const user = comment && typeof comment === 'object' ? comment.user : null;
  const login = typeof user?.login === 'string' ? user.login.trim().toLowerCase() : '';
  const userType = typeof user?.type === 'string' ? user.type.trim().toLowerCase() : '';
  if (userType === 'bot') {
    return true;
  }
  return login.endsWith('[bot]') || login === 'github-actions';
}

/**
 * 从 GitHub Issue 评论列表中筛选最具价值的最新人类回复：
 * 1. 自动过滤自动分流/CI Bot 评论；
 * 2. 优先取最新的项目维护者（OWNER / MEMBER / COLLABORATOR）回复；
 * 3. 若尚无维护者回复，回退取最新一条非 Bot 社区用户回复。
 */
export function pickLatestHumanReply(comments, ownerLogin = DEFAULT_OWNER) {
  if (!Array.isArray(comments) || comments.length === 0) {
    return null;
  }
  const ownerLower = String(ownerLogin || DEFAULT_OWNER).trim().toLowerCase();
  let latestMaintainer = null;
  let latestHuman = null;

  for (let i = comments.length - 1; i >= 0; i--) {
    const item = comments[i];
    if (!item || typeof item !== 'object' || isBotComment(item)) {
      continue;
    }
    const summary = summarizeFeedbackReplyBody(item.body || '');
    if (!summary) {
      continue;
    }
    const author = typeof item.user?.login === 'string' ? item.user.login.trim() : '';
    const assoc = typeof item.author_association === 'string'
      ? item.author_association.trim().toUpperCase()
      : '';
    const isMaintainer = FEEDBACK_MAINTAINER_ASSOCIATIONS.has(assoc)
      || (author !== '' && author.toLowerCase() === ownerLower);
    const createdAt = typeof item.updated_at === 'string' && item.updated_at
      ? item.updated_at
      : (typeof item.created_at === 'string' ? item.created_at : '');

    const candidate = {
      author,
      isMaintainer,
      body: summary,
      createdAt,
    };
    if (!latestHuman) {
      latestHuman = candidate;
    }
    if (isMaintainer) {
      latestMaintainer = candidate;
      break;
    }
  }

  return latestMaintainer || latestHuman;
}

/**
 * 零 PII 只读反馈进度批量查询：按单 Issue 独立缓存键聚合作者回复与关闭状态，
 * 默认走 300s 单 Issue 边缘缓存（404/410 负缓存 60s），仅对缓存未命中 ID 回源 GitHub；
 * 当客户端携带 `?fresh=1` 或 `Cache-Control: no-cache` 且 `ids.length <= 5` 时，
 * 绕过 300s 主缓存并启用单 Issue 10 秒防刷冷却微缓存保护 GitHub 配额，回源后同步覆盖主缓存；
 * 若 `ids.length > 5` 仍请求 `fresh`，则自动退回主缓存防止组合枚举耗尽配额。
 */
export async function handleFeedbackStatusGet(request, url, env, ctx, fetchImpl = fetch) {
  const ids = parseFeedbackStatusIds(url.searchParams.get('ids') || '');
  if (ids.length === 0) {
    return jsonResponse({ ok: false, error: 'invalid_ids' }, 400, {
      'access-control-allow-origin': '*',
    });
  }

  const freshParam = (url.searchParams.get('fresh') || '').trim().toLowerCase();
  const reqCacheControl = (request.headers.get('cache-control') || '').toLowerCase();
  const wantFreshRaw = freshParam === '1'
    || freshParam === 'true'
    || /\bno-cache\b/.test(reqCacheControl);
  const allowFreshBypass = wantFreshRaw && ids.length <= FEEDBACK_STATUS_MAX_FRESH_IDS;

  const edgeCache = typeof caches !== 'undefined' && caches.default ? caches.default : null;
  const makeIssueCacheReq = (id) => new Request(`https://api.tools3000.org/__internal/feedback-issue-v1/${id}`);
  const makeIssueFreshCacheReq = (id) => new Request(`https://api.tools3000.org/__internal/feedback-issue-fresh-v1/${id}`);

  const items = {};
  const missedIds = [];

  if (edgeCache) {
    await Promise.all(ids.map(async (id) => {
      const readReq = allowFreshBypass ? makeIssueFreshCacheReq(id) : makeIssueCacheReq(id);
      try {
        const hit = await edgeCache.match(readReq);
        if (hit) {
          const cached = await hit.json();
          if (cached && typeof cached === 'object') {
            if (cached.found && cached.item && typeof cached.item === 'object') {
              items[String(id)] = cached.item;
            }
            return;
          }
        }
      } catch {
        // 缓存读取异常时回退拉取上游
      }
      missedIds.push(id);
    }));
  } else {
    missedIds.push(...ids);
  }

  const owner = (env && env.GITHUB_OWNER) || DEFAULT_OWNER;
  const repo = (env && env.GITHUB_REPO) || DEFAULT_REPO;
  const token = (env && (env.FEEDBACK_GITHUB_TOKEN || env.GITHUB_TOKEN)) || '';
  const ghHeaders = {
    'User-Agent': 'Tools3000-Feedback-Status/1.0',
    'Accept': 'application/vnd.github+json',
    'X-GitHub-Api-Version': '2022-11-28',
  };
  if (token) {
    ghHeaders.Authorization = `Bearer ${token}`;
  }

  let upstreamFailures = 0;
  let rateLimited = false;
  const fetchedEntries = [];
  const concurrency = 4;

  const fetchSingleIssue = async (issueNumber) => {
    let issueResp;
    try {
      issueResp = await fetchImpl(
        `https://api.github.com/repos/${owner}/${repo}/issues/${issueNumber}`,
        { method: 'GET', headers: ghHeaders }
      );
    } catch {
      upstreamFailures += 1;
      return;
    }

    if (issueResp.status === 404 || issueResp.status === 410) {
      fetchedEntries.push({
        id: issueNumber,
        found: false,
        item: null,
        ttl: FEEDBACK_STATUS_NEGATIVE_CACHE_TTL_SEC,
      });
      return;
    }
    if (issueResp.status === 403 || issueResp.status === 429) {
      rateLimited = true;
      upstreamFailures += 1;
      return;
    }
    if (!issueResp.ok) {
      upstreamFailures += 1;
      return;
    }

    let issue;
    try {
      issue = await issueResp.json();
    } catch {
      upstreamFailures += 1;
      return;
    }

    // 严格忽略 Pull Request，仅聚合真实 Issue（同样负缓存 60s）
    if (!issue || typeof issue !== 'object' || issue.pull_request) {
      fetchedEntries.push({
        id: issueNumber,
        found: false,
        item: null,
        ttl: FEEDBACK_STATUS_NEGATIVE_CACHE_TTL_SEC,
      });
      return;
    }

    const commentsCount = Number.isFinite(Number(issue.comments))
      ? Math.max(0, Number(issue.comments))
      : 0;
    let latestReply = null;

    if (commentsCount > 0) {
      const perPage = 30;
      const lastPage = Math.max(1, Math.ceil(commentsCount / perPage));
      try {
        const commentsResp = await fetchImpl(
          `https://api.github.com/repos/${owner}/${repo}/issues/${issueNumber}/comments?per_page=${perPage}&page=${lastPage}`,
          { method: 'GET', headers: ghHeaders }
        );
        if (commentsResp.ok) {
          const commentsData = await commentsResp.json();
          latestReply = pickLatestHumanReply(commentsData, owner);
        }
      } catch {
        // 评论拉取失败不影响主状态返回
      }
    }

    const issueUrl = (typeof issue.html_url === 'string' && issue.html_url.startsWith('https://github.com/'))
      ? issue.html_url
      : `https://github.com/${owner}/${repo}/issues/${issueNumber}`;
    const labels = Array.isArray(issue.labels)
      ? issue.labels
        .map((l) => (typeof l === 'string' ? l : (l && typeof l.name === 'string' ? l.name : '')))
        .filter(Boolean)
        .slice(0, 12)
      : [];

    const itemObj = {
      issueNumber,
      state: issue.state === 'closed' ? 'closed' : 'open',
      stateReason: typeof issue.state_reason === 'string' ? issue.state_reason : '',
      title: String(issue.title || '').replace(/\p{Extended_Pictographic}/gu, '').trim().slice(0, 240),
      issueUrl,
      labels,
      commentsCount,
      updatedAt: typeof issue.updated_at === 'string' ? issue.updated_at : '',
      latestReplyAuthor: latestReply ? latestReply.author : '',
      latestReplyIsMaintainer: latestReply ? latestReply.isMaintainer : false,
      latestReplyBody: latestReply ? latestReply.body : '',
      latestReplyAt: latestReply ? latestReply.createdAt : '',
    };
    items[String(issueNumber)] = itemObj;
    fetchedEntries.push({
      id: issueNumber,
      found: true,
      item: itemObj,
      ttl: FEEDBACK_STATUS_CACHE_TTL_SEC,
    });
  };

  for (let i = 0; i < missedIds.length; i += concurrency) {
    const batch = missedIds.slice(i, i + concurrency);
    await Promise.all(batch.map((id) => fetchSingleIssue(id)));
  }

  if (Object.keys(items).length === 0 && missedIds.length > 0 && upstreamFailures >= missedIds.length) {
    return jsonResponse(
      { ok: false, error: rateLimited ? 'github_upstream_rate_limited' : 'github_upstream_unavailable' },
      503,
      { 'access-control-allow-origin': '*' }
    );
  }

  if (edgeCache && fetchedEntries.length > 0) {
    const putTasks = [];
    for (const entry of fetchedEntries) {
      const bodyStr = JSON.stringify({ found: entry.found, item: entry.item });
      putTasks.push(
        edgeCache.put(
          makeIssueCacheReq(entry.id),
          new Response(bodyStr, {
            status: 200,
            headers: {
              'content-type': 'application/json; charset=utf-8',
              'cache-control': `public, max-age=${entry.ttl}`,
            },
          })
        ).catch(() => undefined)
      );
      if (allowFreshBypass) {
        putTasks.push(
          edgeCache.put(
            makeIssueFreshCacheReq(entry.id),
            new Response(bodyStr, {
              status: 200,
              headers: {
                'content-type': 'application/json; charset=utf-8',
                'cache-control': `public, max-age=${FEEDBACK_STATUS_FRESH_COOLDOWN_SEC}`,
              },
            })
          ).catch(() => undefined)
        );
      }
    }
    if (putTasks.length > 0) {
      const allPuts = Promise.all(putTasks);
      if (ctx && typeof ctx.waitUntil === 'function') {
        ctx.waitUntil(allPuts);
      }
    }
  }

  const checkedAt = new Date().toISOString();
  const activeTtlSec = allowFreshBypass
    ? FEEDBACK_STATUS_FRESH_COOLDOWN_SEC
    : FEEDBACK_STATUS_CACHE_TTL_SEC;
  const payload = {
    ok: true,
    items,
    checkedAt,
    cacheTtlSeconds: activeTtlSec,
  };
  const headers = {
    'content-type': 'application/json; charset=utf-8',
    'cache-control': `public, max-age=${activeTtlSec}`,
    'access-control-allow-origin': '*',
    'x-tools3000-zero-pii': 'true',
  };
  if (request.method === 'HEAD') {
    return new Response(null, { status: 200, headers });
  }
  return new Response(JSON.stringify(payload), { status: 200, headers });
}

/**
 * 从 D1 官方发布缓存读取权威最新正式版本号（去除前导 v）及其 TTL 过期状态，
 * 供公开统计看板锚定「最新版本占比」，并在无人访问 /v1/latest 导致缓存过期时顺带触发异步刷新。
 */
async function readOfficialLatestReleaseFromD1(db, ttlSec = DEFAULT_CACHE_TTL_SEC, nowSec = Math.floor(Date.now() / 1000)) {
  if (!db) return { version: '', stale: false };
  try {
    const row = await db
      .prepare('SELECT payload, updated_at FROM release_cache WHERE cache_key = ?1')
      .bind(RELEASE_CACHE_KEY)
      .first();
    if (!row || typeof row.payload !== 'string') {
      return { version: '', stale: true };
    }
    const parsed = JSON.parse(row.payload);
    const version = parsePlausibleSemVer(parsed && parsed.tag_name);
    const hasUpdatedAt = row.updated_at !== undefined && row.updated_at !== null;
    const updatedAt = hasUpdatedAt ? Number(row.updated_at) : nowSec;
    const stale = !version || (hasUpdatedAt && (!Number.isFinite(updatedAt) || (nowSec - updatedAt) >= ttlSec));
    return { version, stale };
  } catch {
    return { version: '', stale: false };
  }
}

export default {
  async fetch(request, env, ctx) {
    if (request.method === 'OPTIONS') {
      return new Response(null, {
        status: 204,
        headers: {
          'access-control-allow-origin': '*',
          'access-control-allow-methods': 'GET, HEAD, POST, OPTIONS',
          'access-control-allow-headers': 'Content-Type, X-Tools3000-Pow-Challenge, X-Tools3000-Pow-Nonce, Authorization, Cache-Control',
          'access-control-max-age': '86400',
        },
      });
    }

    const url = new URL(request.url);
    const pathname = url.pathname;
    const hostname = url.hostname.toLowerCase();

    // 专属下载加速域 (dl.tools3000.org) 严格与 API/统计/反馈路由物理隔离
    if (hostname === DOWNLOAD_MIRROR_HOST) {
      if (pathname === '/' || pathname === '/v1/health') {
        const cnbConfig = resolveCnbMirrorConfig(env);
        return jsonResponse({
          ok: true,
          service: 'tools3000-download-mirror',
          mode: cnbConfig.enabled ? 'cnb-cn-redirect+cf-worker-stream' : 'cf-worker-stream',
          cnb_redirect_enabled: cnbConfig.enabled,
          homepage: 'https://tools3000.org',
          zero_pii: true,
        }, 200, {
          'access-control-allow-origin': '*',
        });
      }
      if (pathname.startsWith('/releases/')) {
        return await handleReleaseAssetMirror(request, pathname, env, ctx);
      }
      return jsonResponse({ ok: false, error: 'not_found' }, 404);
    }

    // 独立反馈附件沙箱子域双向物理隔离（Blast-Radius Isolation）
    const sandboxOrigin = resolveDistinctAssetSandboxOrigin(env);
    if (sandboxOrigin && hostname === sandboxOrigin.hostname) {
      if (pathname.startsWith('/v1/feedback/asset/')) {
        if (request.method !== 'GET' && request.method !== 'HEAD') {
          return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'GET, HEAD, OPTIONS' });
        }
        return await handleFeedbackAssetGet(request, pathname, env, ctx);
      }
      if (pathname.startsWith('/v1/feedback/watch/')) {
        if (request.method !== 'GET' && request.method !== 'HEAD') {
          return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'GET, HEAD, OPTIONS' });
        }
        return await handleFeedbackWatchGet(request, pathname, env, ctx);
      }
      return jsonResponse({ ok: false, error: 'not_found' }, 404);
    }

    if (pathname === '/v1/feedback') {
      if (request.method !== 'POST') {
        return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'POST, OPTIONS' });
      }
      return await handleFeedbackSubmit(request, env, ctx);
    }

    if (pathname === '/v1/feedback/admin/purge') {
      if (request.method !== 'POST') {
        return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'POST, OPTIONS' });
      }
      return await handleFeedbackAdminPurge(request, env);
    }

    if (pathname === '/v1/feedback/webhook/github') {
      if (request.method !== 'POST') {
        return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'POST, OPTIONS' });
      }
      return await handleFeedbackGitHubWebhook(request, env);
    }

    if (pathname === '/v1/feedback/status') {
      if (request.method !== 'GET' && request.method !== 'HEAD') {
        return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'GET, HEAD, OPTIONS' });
      }
      return await handleFeedbackStatusGet(request, url, env, ctx);
    }

    if (pathname.startsWith('/v1/feedback/asset/') || pathname.startsWith('/v1/feedback/watch/')) {
      if (request.method !== 'GET' && request.method !== 'HEAD') {
        return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'GET, HEAD, OPTIONS' });
      }
      if (sandboxOrigin) {
        const redirectTarget = `${sandboxOrigin.origin}${pathname}${url.search}`;
        return new Response(null, {
          status: 308,
          headers: {
            location: redirectTarget,
            'referrer-policy': 'no-referrer',
            'x-content-type-options': 'nosniff',
            'cache-control': 'public, max-age=3600',
            'x-tools3000-zero-pii': 'true',
          },
        });
      }
      if (pathname.startsWith('/v1/feedback/asset/')) {
        return await handleFeedbackAssetGet(request, pathname, env, ctx);
      }
      return await handleFeedbackWatchGet(request, pathname, env, ctx);
    }

    if (pathname === '/v1/admin/refresh-release') {
      if (request.method !== 'POST') {
        return jsonResponse({ ok: false, error: 'method_not_allowed' }, 405, { allow: 'POST, OPTIONS' });
      }
      return await handleAdminRefreshRelease(request, url, env, ctx);
    }

    if (pathname === '/v1/admin/rollout') {
      return await handleAdminRollout(request, url, env, ctx, isAuthorizedStatsRequest);
    }

    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return jsonResponse({ error: 'Method Not Allowed' }, 405);
    }

    if (pathname === '/' || pathname === '/v1/health') {
      return jsonResponse({
        ok: true,
        service: 'tools3000-api',
        homepage: 'https://tools3000.org',
        public_stats: 'https://tools3000.org/stats.html',
        zero_pii: true,
      }, 200, {
        'access-control-allow-origin': '*',
      });
    }

    if (pathname === '/v1/latest') {
      const now = new Date();
      const buckets = getUtcCalendarBuckets(now);
      if (isStatsWriteEnabled(env)) {
        const mutations = extractStatMutations(url.searchParams, now);
        if ((mutations.increments.length > 0 || mutations.decrements.length > 0) && env.STATS_DB) {
          ctx.waitUntil(applyStatMutationsInD1(env.STATS_DB, mutations).catch(() => undefined));
        }
      }

      const payloadText = await resolveLatestResponseWithPolicy(url.searchParams, env, ctx);
      if (!payloadText) {
        return jsonResponse({ error: 'upstream_unavailable' }, 502);
      }
      return jsonResponse(payloadText, 200, {
        'x-tools3000-utc-buckets': `${buckets.day},${buckets.week},${buckets.month}`,
        'x-tools3000-region-hint': resolveEdgeRegionHint(request),
      });
    }

    if (pathname === '/v1/env') {
      const now = new Date();
      const buckets = getUtcCalendarBuckets(now);
      if (isStatsWriteEnabled(env)) {
        const incrementKeys = extractEnvIncrements(url.searchParams, now);
        if (incrementKeys.length > 0 && env.STATS_DB) {
          ctx.waitUntil(incrementCountersInD1(env.STATS_DB, incrementKeys).catch(() => undefined));
        }
      }
      return jsonResponse({ ok: true, slot: 'env', utc_month: buckets.month, zero_pii: true }, 200, {
        'x-tools3000-utc-buckets': `${buckets.day},${buckets.week},${buckets.month}`,
      });
    }

    if (pathname === '/v1/mod') {
      const now = new Date();
      const buckets = getUtcCalendarBuckets(now);
      if (isStatsWriteEnabled(env)) {
        const incrementKeys = extractModIncrements(url.searchParams, now);
        if (incrementKeys.length > 0 && env.STATS_DB) {
          ctx.waitUntil(incrementCountersInD1(env.STATS_DB, incrementKeys).catch(() => undefined));
        }
      }
      return jsonResponse({ ok: true, slot: 'mod', utc_month: buckets.month, zero_pii: true }, 200, {
        'x-tools3000-utc-buckets': `${buckets.day},${buckets.week},${buckets.month}`,
      });
    }

    if (pathname === '/v1/pref') {
      const now = new Date();
      const buckets = getUtcCalendarBuckets(now);
      if (isStatsWriteEnabled(env)) {
        const incrementKeys = extractPrefIncrements(url.searchParams, now);
        if (incrementKeys.length > 0 && env.STATS_DB) {
          ctx.waitUntil(incrementCountersInD1(env.STATS_DB, incrementKeys).catch(() => undefined));
        }
      }
      return jsonResponse({ ok: true, slot: 'pref', utc_month: buckets.month, zero_pii: true }, 200, {
        'x-tools3000-utc-buckets': `${buckets.day},${buckets.week},${buckets.month}`,
      });
    }

    if (pathname === '/v1/public-stats') {
      if (!env.STATS_DB) {
        return jsonResponse({ error: 'STATS_DB binding unavailable' }, 503, {
          'access-control-allow-origin': '*',
        });
      }
      const edgeCache = typeof caches !== 'undefined' ? caches.default : null;
      const cacheReq = new Request(PUBLIC_STATS_CACHE_URL);
      if (edgeCache) {
        const hit = await edgeCache.match(cacheReq);
        if (hit) {
          return hit;
        }
      }
      const releaseTtlSec = getReleaseCacheTtlSec(env);
      const nowSec = Math.floor(Date.now() / 1000);
      const [{ results }, releaseState] = await Promise.all([
        env.STATS_DB.prepare('SELECT bucket_key, count FROM stat_counters').all(),
        readOfficialLatestReleaseFromD1(env.STATS_DB, releaseTtlSec, nowSec),
      ]);
      const officialLatestVersion = releaseState.version;
      const summary = {
        public: true,
        cacheTtlSeconds: PUBLIC_STATS_CACHE_TTL_SEC,
        ...(officialLatestVersion ? { officialLatestVersion } : {}),
        ...aggregateStatsRows(results, new Date()),
      };
      const bodyText = JSON.stringify(summary);
      const response = new Response(bodyText, {
        status: 200,
        headers: {
          'content-type': 'application/json; charset=utf-8',
          'cache-control': `public, max-age=${PUBLIC_STATS_CACHE_TTL_SEC}`,
          'access-control-allow-origin': '*',
          'x-tools3000-zero-pii': 'true',
        },
      });
      if (edgeCache) {
        ctx.waitUntil(edgeCache.put(cacheReq, response.clone()).catch(() => undefined));
      }
      if (releaseState.stale && ctx && typeof ctx.waitUntil === 'function') {
        ctx.waitUntil(
          resolveLatestReleasePayload(env, ctx)
            .then((refreshedText) => {
              if (!refreshedText || !edgeCache) return;
              try {
                const parsed = JSON.parse(refreshedText);
                const nextVer = parsePlausibleSemVer(parsed && parsed.tag_name);
                if (nextVer && nextVer !== officialLatestVersion) {
                  return edgeCache.delete(cacheReq);
                }
              } catch {
                // ignore parse error
              }
            })
            .catch(() => undefined)
        );
      }
      return response;
    }

    if (pathname === '/v1/stats' || pathname === '/stats') {
      const auth = await isAuthorizedStatsRequest(request, url, env, {
        allowQueryToken: pathname === '/stats',
      });
      if (!auth.ok) {
        return jsonResponse({ error: auth.message }, auth.status);
      }
      if (!env.STATS_DB) {
        return jsonResponse({ error: 'STATS_DB binding unavailable' }, 503);
      }
      const releaseTtlSec = getReleaseCacheTtlSec(env);
      const nowSec = Math.floor(Date.now() / 1000);
      const owner = env.GITHUB_OWNER || DEFAULT_OWNER;
      const repo = env.GITHUB_REPO || DEFAULT_REPO;
      const r2PublicOrigin = resolveTrustedR2PublicOrigin(env);
      const [{ results }, releaseState, policyState] = await Promise.all([
        env.STATS_DB.prepare('SELECT bucket_key, count FROM stat_counters').all(),
        readOfficialLatestReleaseFromD1(env.STATS_DB, releaseTtlSec, nowSec),
        readPolicyStateFromD1(env.STATS_DB, owner, repo, r2PublicOrigin),
      ]);
      const officialLatestVersion = releaseState.version;
      if (releaseState.stale && ctx && typeof ctx.waitUntil === 'function') {
        ctx.waitUntil(resolveLatestReleasePayload(env, ctx).catch(() => undefined));
      }
      const releasePolicy = {
        stableTag: policyState.stableTag || (officialLatestVersion ? `v${officialLatestVersion}` : ''),
        rollout: summarizeRolloutPolicy(policyState.rollout),
        beta: summarizeBetaPolicy(policyState.beta),
      };
      const summary = {
        ...(officialLatestVersion ? { officialLatestVersion } : {}),
        releasePolicy,
        ...aggregateStatsRows(results, new Date()),
      };
      if (pathname === '/v1/stats') {
        return jsonResponse(summary, 200);
      }
      return new Response(renderDashboardHtml(summary), {
        status: 200,
        headers: {
          'content-type': 'text/html; charset=utf-8',
          'cache-control': 'no-store',
          'x-robots-tag': 'noindex, nofollow',
        },
      });
    }

    return jsonResponse({ error: 'Not Found' }, 404);
  },
};
