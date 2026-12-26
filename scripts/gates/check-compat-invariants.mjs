/**
 * check-compat-invariants.mjs — Tools3000 12 维全域兼容性地基静态红线门禁 (第 14 重门禁)
 *
 * 严格零外部 npm 依赖、纯 ASCII 状态标签 ([OK]/[INFO]/[WARN]/[ERROR])、0 Unicode Emoji。
 * 强制守护 4 重高频兼容性退化红线（对新增违规 0 容忍，对历史存量执行精确文件级只降不升棘轮）：
 *   1. [Rule-C1-CaptureOverlayDirtySSOT] 截图弹层脏区单一事实源不变式（防 WinServer 2019 / DXGI Present1 截断复发）：
 *      - src/capture/CaptureState.h 必须保留 forEachActivePopupRect 与 forEachActiveOverlayRect，
 *        forEachActiveOverlayRect 必须消费 forEachActivePopupRect，且 isPointBlockedByCapturePopup 必须调用 forEachActivePopupRect；
 *      - src/capture/CaptureFrameDirtyBounds.h 中 collectDynamicHudBounds 必须调用 forEachActiveOverlayRect；
 *      - src/capture/CaptureModelessPinHelper.h 中 computeLayeredDirtyRect 与 collectModelessInteractiveRects 必须调用 forEachActiveOverlayRect。
 *   2. [Rule-C2-GpuiFlexNoCrushTitle] 防止 GPUI 横向主标题被 flex_shrink_0 + whitespace_nowrap 挤压成竖排（防 #547 复发）：
 *      - src/ui_gpui/gpui_host/src/views/settings_modals/whats_new.rs 必须保留 choose_attribution_layout 标题优先与副行折行契约，
 *        且零容忍禁止任何同元素 .flex_shrink_0() + .whitespace_nowrap() 回退；
 *      - 全仓 src/ui_gpui/gpui_host/src/views/**\/*.rs 对同元素链上无截断护栏的 .flex_shrink_0() + .whitespace_nowrap()
 *        建立精确文件级只降不升棘轮（新增必须改用 flex_wrap / whitespace_normal / max_w+truncate 或声明 // compat-nowrap-safe: <reason>）。
 *   3. [Rule-C3-RawSyncFileProbe] 高危同步裸文件系统调用扩散棘轮（防网络盘/SMB 假死与 OneDrive/云占位符意外水化爆盘）：
 *      - 扫描 src/ui/、src/dialog/、src/search/ 中裸 GetFileAttributesW( / SHGetFileInfoW(（排除测试文件、注释、字符串与 SafePathProbe.h）；
 *      - 既有文件 <= 精确基线上限，新增文件严格 0 容忍，倒逼新代码统一改用 tools3000::common::safe_path::probePathSafe。
 *   4. [Rule-C4-LocaleFloatToString] 协议与数值序列化防区域小数点污染守卫（防欧洲 LC_NUMERIC ',' 小数点破坏 JSON/CSS/IPC）：
 *      - 扫描 src/core/、src/capture/、src/ocr/、src/search/、src/service/、src/ui/ 中对浮点数调用 std::to_string( / std::to_wstring(；
 *      - 当前全仓基线 0 处（精确文件级只降不升棘轮默认 0 容忍），拦截并提示改用 std::format / fmt::format / std::to_chars。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_REPO_ROOT = path.resolve(__dirname, '..', '..');

const IGNORED_DIRS = new Set([
  'target',
  'node_modules',
  'build',
  'build-x64',
  'build-arm64',
  '.git',
  'dist',
  'out',
  'third_party',
  'vcpkg_installed',
]);

const CPP_EXTS = ['.cpp', '.cc', '.cxx', '.h', '.hpp'];
const RUST_EXTS = ['.rs'];

// ============================================================================
// Gate 2B: GPUI views 同元素 .flex_shrink_0() + .whitespace_nowrap() 只降不升棘轮
// 仅登记当前仓库已评审的短按钮/短计数胶囊点位（每文件 <= 1）；whats_new.rs 及所有其他文件严格 0 容忍。
// ============================================================================
export const LEGACY_GPUI_SHRINK_NOWRAP_CEILINGS = Object.freeze({
  'src/ui_gpui/gpui_host/src/views/quicklook/mod.rs': 1,
  'src/ui_gpui/gpui_host/src/views/quicklook/structured_views.rs': 1,
  'src/ui_gpui/gpui_host/src/views/search_overlays.rs': 1,
  'src/ui_gpui/gpui_host/src/views/settings_system/hotkeys.rs': 1,
  'src/ui_gpui/gpui_host/src/views/settings_system/performance.rs': 1,
  'src/ui_gpui/gpui_host/src/views/settings_system/workflows_picker.rs': 1,
  'src/ui_gpui/gpui_host/src/views/settings_topbar.rs': 1,
  'src/ui_gpui/gpui_host/src/views/stats_studio.rs': 1,
});

// ============================================================================
// Gate 3: src/ui, src/dialog, src/search 裸 GetFileAttributesW / SHGetFileInfoW 精确棘轮
// 只降不升；未登记文件及新文件严格 0 容忍，统一收敛至 tools3000::common::safe_path::probePathSafe。
// ============================================================================
export const GATE3_TARGET_DIRS = Object.freeze([
  'src/ui',
  'src/dialog',
  'src/search',
]);

export const LEGACY_RAW_SYNC_FILE_PROBE_CEILINGS = Object.freeze({
  'src/dialog/DialogEngine.cpp': 4,
  'src/dialog/DialogNonStandardUiaHelper.h': 1,
  'src/dialog/ExplorerTracker.cpp': 1,
  'src/dialog/SystemRecentFolders.cpp': 2,
  'src/search/BrowserBookmarkIndex.cpp': 1,
  'src/search/SearchInteractionHandlers.cpp': 1,
  'src/search/SearchPinnedItems.h': 1,
  'src/search/SystemCommandCatalog.cpp': 1,
  'src/search/UserFolderIndexWorker.cpp': 1,
  'src/ui/QuickLookOfficePdfWorker.cpp': 1,
  'src/ui/ShellActionCliDispatcher.h': 2,
});

// ============================================================================
// Gate 4: 浮点数 std::to_string / std::to_wstring 防区域小数点污染棘轮
// 当前仓库实测基线为 0，新引入严格 0 容忍。
// ============================================================================
export const GATE4_TARGET_DIRS = Object.freeze([
  'src/core',
  'src/capture',
  'src/ocr',
  'src/search',
  'src/service',
  'src/ui',
]);

export const LEGACY_LOCALE_FLOAT_TO_STRING_CEILINGS = Object.freeze({});

const GPUI_NOWRAP_EXEMPT_RE = /\/\/\s*compat-nowrap-safe:\s*\S+/i;

// ============================================================================
// 通用词法辅助（严格保留换行与偏移，确保行号 100% 精准）
// ============================================================================

function walkFiles(dir, exts, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORED_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, exts, out);
    } else if (exts.some((ext) => entry.name.toLowerCase().endsWith(ext))) {
      out.push(full);
    }
  }
  return out;
}

function toRelPosix(repoRoot, absPath) {
  return path.relative(repoRoot, absPath).replace(/\\/g, '/');
}

function isTestSourcePath(relPath) {
  return (
    /(?:^|\/)tests?\//i.test(relPath) ||
    /(?:_test|_tests|Tests?)\.(?:cpp|cc|cxx|h|hpp|rs)$/i.test(relPath)
  );
}

function lineNumberAt(src, index) {
  let line = 1;
  for (let i = 0; i < index && i < src.length; i++) {
    if (src.charCodeAt(i) === 10) line++;
  }
  return line;
}

/**
 * 将源片段中的非换行字符等长替换为空格（保留全部 \n 确保行号精确）
 */
function maskPreserveNewlines(slice) {
  return slice.replace(/[^\n]/g, ' ');
}

/**
 * 剥离 C/C++ 注释与字符串/字符/原始字符串字面量，用空格等长占位并保留全部换行
 */
export function stripCppCommentsAndStrings(src) {
  const parts = [];
  let segStart = 0;
  let i = 0;
  const n = src.length;

  const flushCode = (end) => {
    if (end > segStart) parts.push(src.slice(segStart, end));
  };

  while (i < n) {
    const ch = src.charCodeAt(i);
    // C++11 原始字符串 R"delim(...)delim"
    if (ch === 82 && src.charCodeAt(i + 1) === 34 && (i === 0 || !/[A-Za-z0-9_]/.test(src[i - 1]))) {
      let j = i + 2;
      while (j < n && src[j] !== '(' && src[j] !== '\n' && j - (i + 2) <= 16) j++;
      if (j < n && src[j] === '(') {
        const delim = src.slice(i + 2, j);
        const endSeq = `)${delim}"`;
        const endIdx = src.indexOf(endSeq, j + 1);
        const stop = endIdx === -1 ? n : endIdx + endSeq.length;
        flushCode(i);
        parts.push(maskPreserveNewlines(src.slice(i, stop)));
        i = stop;
        segStart = stop;
        continue;
      }
    }
    if (ch === 47) {
      const next = src.charCodeAt(i + 1);
      if (next === 47) {
        flushCode(i);
        const nl = src.indexOf('\n', i + 2);
        const stop = nl === -1 ? n : nl;
        parts.push(' '.repeat(stop - i));
        i = stop;
        segStart = stop;
        continue;
      }
      if (next === 42) {
        flushCode(i);
        const endIdx = src.indexOf('*/', i + 2);
        const stop = endIdx === -1 ? n : endIdx + 2;
        parts.push(maskPreserveNewlines(src.slice(i, stop)));
        i = stop;
        segStart = stop;
        continue;
      }
    }
    if (ch === 34 || ch === 39) {
      flushCode(i);
      const quote = ch;
      let j = i + 1;
      while (j < n) {
        const c = src.charCodeAt(j);
        if (c === 92 && j + 1 < n) {
          j += 2;
          continue;
        }
        if (c === quote) {
          j++;
          break;
        }
        j++;
      }
      parts.push(maskPreserveNewlines(src.slice(i, j)));
      i = j;
      segStart = j;
      continue;
    }
    i++;
  }
  flushCode(n);
  return parts.join('');
}

/**
 * 剥离 Rust 生产代码的注释与 #[cfg(test)] 段（支持 Rust 嵌套块注释与原始字符串），保留行号位置
 */
export function stripRustCommentsAndTests(src) {
  const cfgTestIdx = src.indexOf('#[cfg(test)]');
  const prod = cfgTestIdx === -1 ? src : src.slice(0, cfgTestIdx);
  const parts = [];
  let segStart = 0;
  let i = 0;
  const n = prod.length;

  const flushCode = (end) => {
    if (end > segStart) parts.push(prod.slice(segStart, end));
  };

  while (i < n) {
    const ch = prod.charCodeAt(i);
    // 原始字符串 r#"..."# / br#"..."#
    if ((ch === 114 || (ch === 98 && prod.charCodeAt(i + 1) === 114)) && (i === 0 || !/[A-Za-z0-9_]/.test(prod[i - 1]))) {
      const startR = ch === 98 ? i + 2 : i + 1;
      let hashes = 0;
      let j = startR;
      while (j < n && prod.charCodeAt(j) === 35) {
        hashes++;
        j++;
      }
      if (j < n && prod.charCodeAt(j) === 34) {
        const endSeq = `"${'#'.repeat(hashes)}`;
        const endIdx = prod.indexOf(endSeq, j + 1);
        const stop = endIdx === -1 ? n : endIdx + endSeq.length;
        flushCode(i);
        parts.push(maskPreserveNewlines(prod.slice(i, stop)));
        i = stop;
        segStart = stop;
        continue;
      }
    }
    if (ch === 47) {
      const next = prod.charCodeAt(i + 1);
      if (next === 47) {
        flushCode(i);
        const nl = prod.indexOf('\n', i + 2);
        const stop = nl === -1 ? n : nl;
        parts.push(' '.repeat(stop - i));
        i = stop;
        segStart = stop;
        continue;
      }
      if (next === 42) {
        flushCode(i);
        let depth = 1;
        let j = i + 2;
        while (j < n && depth > 0) {
          if (prod.charCodeAt(j) === 47 && prod.charCodeAt(j + 1) === 42) {
            depth++;
            j += 2;
          } else if (prod.charCodeAt(j) === 42 && prod.charCodeAt(j + 1) === 47) {
            depth--;
            j += 2;
          } else {
            j++;
          }
        }
        parts.push(maskPreserveNewlines(prod.slice(i, j)));
        i = j;
        segStart = j;
        continue;
      }
    }
    if (ch === 34) {
      flushCode(i);
      let j = i + 1;
      while (j < n) {
        const c = prod.charCodeAt(j);
        if (c === 92 && j + 1 < n) {
          j += 2;
          continue;
        }
        if (c === 34) {
          j++;
          break;
        }
        j++;
      }
      parts.push(maskPreserveNewlines(prod.slice(i, j)));
      i = j;
      segStart = j;
      continue;
    }
    i++;
  }
  flushCode(n);
  return { prod, clean: parts.join('') };
}

/**
 * 从已剥离注释/字符串的源码中提取匹配签名的完整花括号函数体（自动跳过仅分号前置声明）
 */
export function extractBalancedFunctionBody(cleanSrc, signatureRe) {
  const re = new RegExp(signatureRe.source, signatureRe.flags.includes('g') ? signatureRe.flags : `${signatureRe.flags}g`);
  let m;
  while ((m = re.exec(cleanSrc)) !== null) {
    // 跳过参数列表括号，再找函数体 '{' 或声明终止 ';'
    let pos = m.index + m[0].length;
    if (cleanSrc[pos - 1] === '(') {
      let pDepth = 1;
      while (pos < cleanSrc.length && pDepth > 0) {
        if (cleanSrc[pos] === '(') pDepth++;
        else if (cleanSrc[pos] === ')') pDepth--;
        pos++;
      }
    }
    while (pos < cleanSrc.length && cleanSrc[pos] !== '{' && cleanSrc[pos] !== ';') {
      pos++;
    }
    if (pos >= cleanSrc.length || cleanSrc[pos] === ';') {
      continue;
    }
    const openBrace = pos;
    let bDepth = 1;
    pos++;
    while (pos < cleanSrc.length && bDepth > 0) {
      if (cleanSrc[pos] === '{') bDepth++;
      else if (cleanSrc[pos] === '}') bDepth--;
      pos++;
    }
    if (bDepth === 0) {
      return cleanSrc.slice(openBrace, pos);
    }
  }
  return null;
}

/**
 * 从 openParenIdx（指向 '('）提取平衡括号内文本
 */
function extractBalancedParenContent(cleanSrc, openParenIdx) {
  if (cleanSrc[openParenIdx] !== '(') return '';
  let depth = 1;
  let j = openParenIdx + 1;
  while (j < cleanSrc.length && depth > 0) {
    if (cleanSrc[j] === '(') depth++;
    else if (cleanSrc[j] === ')') depth--;
    j++;
  }
  return cleanSrc.slice(openParenIdx + 1, j - (depth === 0 ? 1 : 0));
}

// ============================================================================
// Gate 1: 截图弹层脏区单一事实源不变式（防 WinServer 2019 / Present1 截断复发）
// ============================================================================

export function checkGate1CaptureOverlayDirtySsot(repoRoot) {
  const violations = [];
  let checkedContracts = 0;

  const stateRel = 'src/capture/CaptureState.h';
  const stateAbs = path.join(repoRoot, stateRel);
  if (!fs.existsSync(stateAbs)) {
    violations.push(`[Rule-C1-CaptureOverlayDirtySSOT] 缺失核心头文件: ${stateRel}`);
  } else {
    const cleanState = stripCppCommentsAndStrings(fs.readFileSync(stateAbs, 'utf8'));

    checkedContracts++;
    const popupBody = extractBalancedFunctionBody(cleanState, /\bvoid\s+forEachActivePopupRect\s*\(/);
    if (!popupBody) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${stateRel} 缺失 forEachActivePopupRect 单一事实源遍历器（严禁移除或拆分弹层遍历契约）`,
      );
    }

    checkedContracts++;
    const overlayBody = extractBalancedFunctionBody(cleanState, /\bvoid\s+forEachActiveOverlayRect\s*\(/);
    if (!overlayBody) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${stateRel} 缺失 forEachActiveOverlayRect 单一事实源遍历器（供 Present1 与分层窗脏区共同消费）`,
      );
    } else if (!/\bforEachActivePopupRect\s*\(/.test(overlayBody)) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${stateRel} 中 forEachActiveOverlayRect 未调用 forEachActivePopupRect，会导致交互弹层漏出渲染脏区`,
      );
    }

    checkedContracts++;
    const blockedBody = extractBalancedFunctionBody(cleanState, /\bbool\s+isPointBlockedByCapturePopup\s*\(/);
    if (!blockedBody) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${stateRel} 缺失 isPointBlockedByCapturePopup 阻挡命中判定函数`,
      );
    } else if (!/\bforEachActivePopupRect\s*\(/.test(blockedBody)) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${stateRel} 中 isPointBlockedByCapturePopup 未调用 forEachActivePopupRect（严禁绕开 SSOT 手写弹层分支）`,
      );
    }
  }

  const dirtyBoundsRel = 'src/capture/CaptureFrameDirtyBounds.h';
  const dirtyBoundsAbs = path.join(repoRoot, dirtyBoundsRel);
  if (!fs.existsSync(dirtyBoundsAbs)) {
    violations.push(`[Rule-C1-CaptureOverlayDirtySSOT] 缺失脏区包络头文件: ${dirtyBoundsRel}`);
  } else {
    checkedContracts++;
    const cleanDirty = stripCppCommentsAndStrings(fs.readFileSync(dirtyBoundsAbs, 'utf8'));
    const hudBody = extractBalancedFunctionBody(cleanDirty, /\bCaptureFrameVisualBounds\s+collectDynamicHudBounds\s*\(/);
    if (!hudBody) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${dirtyBoundsRel} 缺失 collectDynamicHudBounds 函数定义`,
      );
    } else if (!/\bforEachActiveOverlayRect\s*\(/.test(hudBody)) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${dirtyBoundsRel} 中 collectDynamicHudBounds 未调用 forEachActiveOverlayRect（将导致 DXGI Present1 脏区漏裁弹层）`,
      );
    }
  }

  const modelessRel = 'src/capture/CaptureModelessPinHelper.h';
  const modelessAbs = path.join(repoRoot, modelessRel);
  if (!fs.existsSync(modelessAbs)) {
    violations.push(`[Rule-C1-CaptureOverlayDirtySSOT] 缺失非模态贴图辅助头文件: ${modelessRel}`);
  } else {
    const cleanModeless = stripCppCommentsAndStrings(fs.readFileSync(modelessAbs, 'utf8'));

    checkedContracts++;
    const layeredBody = extractBalancedFunctionBody(cleanModeless, /\bRECT\s+computeLayeredDirtyRect\s*\(/);
    if (!layeredBody) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${modelessRel} 缺失 computeLayeredDirtyRect 函数定义`,
      );
    } else if (!/\bforEachActiveOverlayRect\s*\(/.test(layeredBody)) {
      violations.push(
        `[Rule-C1-CaptureOverlayDirtySSOT] ${modelessRel} 中 computeLayeredDirtyRect 未调用 forEachActiveOverlayRect（将导致 UpdateLayeredWindowIndirect 漏裁弹层）`,
      );
    }

    const interactiveBody = extractBalancedFunctionBody(cleanModeless, /\bcollectModelessInteractiveRects\s*\(/);
    if (interactiveBody) {
      checkedContracts++;
      if (!/\bforEachActiveOverlayRect\s*\(/.test(interactiveBody)) {
        violations.push(
          `[Rule-C1-CaptureOverlayDirtySSOT] ${modelessRel} 中 collectModelessInteractiveRects 未调用 forEachActiveOverlayRect（会导致非模态穿透区域裁切活跃弹层）`,
        );
      }
    }
  }

  return { checkedContracts, violations };
}

// ============================================================================
// Gate 2: GPUI 横向主标题防挤压红线（防 #547 复发 + 全仓 views 精确棘轮）
// ============================================================================

/**
 * 扫描单个 Rust 视图文件中同一元素链同时出现 .flex_shrink_0() 与 .whitespace_nowrap() 的组合。
 * 识别以下两类同元素写法：
 *   1. 直接同链：.flex_shrink_0() ... .whitespace_nowrap()（无分号/逗号/负括号深度/无 .child( 间隔）
 *   2. 条件闭包同链：.flex_shrink_0() ... .when(..., |el| el.whitespace_nowrap())（反之亦然）
 * 豁免规则（allowExemptions=true 时，即非 whats_new.rs 常规视图）：
 *   - 同一链上已显式包含 .truncate() 或 .text_ellipsis() 有界截断；
 *   - 或命中行及前置 2 行内声明 // compat-nowrap-safe: <reason> 注解。
 */
export function scanGpuiShrinkNowrapFile(relPath, rawSrc, options = {}) {
  const allowExemptions = options.allowExemptions ?? true;
  const { prod, clean } = stripRustCommentsAndTests(rawSrc);
  const rawLines = prod.split(/\r?\n/);

  const tokenRe = /\.(?:flex_shrink_0|whitespace_nowrap)\s*\(\s*\)/g;
  const tokens = [];
  let m;
  while ((m = tokenRe.exec(clean)) !== null) {
    tokens.push({
      kind: m[0].includes('flex_shrink_0') ? 'shrink' : 'nowrap',
      pos: m.index,
      end: m.index + m[0].length,
    });
  }

  const hits = [];
  const seenLines = new Set();

  for (let i = 0; i < tokens.length; i++) {
    for (let j = i + 1; j < tokens.length; j++) {
      if (tokens[i].kind === tokens[j].kind) continue;
      const between = clean.slice(tokens[i].end, tokens[j].pos);
      if (between.length > 2000) break;

      // 检查是否位于同一元素链（含 .when(..., |el| el.xxx()) 单层条件闭包）
      let depth = 0;
      let minDepth = 0;
      let brokenBySep = false;
      for (let k = 0; k < between.length; k++) {
        const ch = between[k];
        if (ch === '(' || ch === '{' || ch === '[') {
          depth++;
        } else if (ch === ')' || ch === '}' || ch === ']') {
          depth--;
          if (depth < minDepth) minDepth = depth;
          if (depth < 0) {
            // 唯一合法穿透：从内层 .when(..., |el| el.xxx()) 回到同一外层链继续调用
            break;
          }
        } else if (depth === 0 && (ch === ';' || ch === ',')) {
          brokenBySep = true;
          break;
        }
      }

      if (brokenBySep) continue;

      const isDirectSameChain = depth === 0 && minDepth === 0 && !/\.child(?:ren)?\s*\(/.test(between);
      const isWhenBridgeChain =
        depth === 1 &&
        minDepth === 0 &&
        /\.when(?:_some)?\s*\([^)]*,\s*\|[A-Za-z0-9_,\s]+\|/.test(between) &&
        !/\.child(?:ren)?\s*\(/.test(between);

      if (!isDirectSameChain && !isWhenBridgeChain) continue;

      const lineA = lineNumberAt(prod, tokens[i].pos);
      const lineB = lineNumberAt(prod, tokens[j].pos);
      if (seenLines.has(lineA) || seenLines.has(lineB)) continue;

      if (allowExemptions) {
        // 提取同元素链前后窗口检查 .truncate() / .text_ellipsis() 有界截断
        const chainAround = clean.slice(Math.max(0, tokens[i].pos - 260), Math.min(clean.length, tokens[j].end + 260));
        if (/\.(?:truncate|text_ellipsis)\s*\(\s*\)/.test(chainAround)) {
          continue;
        }
        // 检查行内或前置 2 行是否有显式 // compat-nowrap-safe: <reason> 注解
        let hasExemptAnnotation = false;
        const checkStart = Math.max(0, lineA - 3);
        const checkEnd = Math.min(rawLines.length - 1, lineB);
        for (let lnIdx = checkStart; lnIdx <= checkEnd; lnIdx++) {
          if (GPUI_NOWRAP_EXEMPT_RE.test(rawLines[lnIdx])) {
            hasExemptAnnotation = true;
            break;
          }
        }
        if (hasExemptAnnotation) continue;
      }

      seenLines.add(lineA);
      seenLines.add(lineB);
      hits.push({
        relPath,
        lineA,
        lineB,
        snippet: (rawLines[lineA - 1] || '').trim(),
      });
      break;
    }
  }

  return hits;
}

export function checkGate2GpuiTitleCrush(repoRoot, options = {}) {
  const ceilings = options.gpuiShrinkNowrapCeilings ?? LEGACY_GPUI_SHRINK_NOWRAP_CEILINGS;
  const violations = [];
  const infos = [];

  // ── 2A: whats_new.rs 专项契约（防 #547 回归，零容忍）────────────────────────
  const whatsNewRel = 'src/ui_gpui/gpui_host/src/views/settings_modals/whats_new.rs';
  const whatsNewAbs = path.join(repoRoot, whatsNewRel);
  if (!fs.existsSync(whatsNewAbs)) {
    violations.push(`[Rule-C2-GpuiFlexNoCrushTitle] 缺失更新日志视图文件: ${whatsNewRel}`);
  } else {
    const rawWn = fs.readFileSync(whatsNewAbs, 'utf8');
    const { clean: cleanWn } = stripRustCommentsAndTests(rawWn);

    const fnBody = extractBalancedFunctionBody(cleanWn, /\bfn\s+choose_attribution_layout\s*\(/);
    if (!fnBody) {
      violations.push(
        `[Rule-C2-GpuiFlexNoCrushTitle] ${whatsNewRel} 缺失 choose_attribution_layout 标题优先与副行折行裁决函数（#547 防回退契约）`,
      );
    } else {
      const callMatches = cleanWn.match(/\bchoose_attribution_layout\s*\(/g) || [];
      if (callMatches.length < 2) {
        violations.push(
          `[Rule-C2-GpuiFlexNoCrushTitle] ${whatsNewRel} 定义了 choose_attribution_layout 但在渲染主路径中未调用（疑似旁路退化）`,
        );
      }
    }

    if (!/\bAttributionLayout::SubtitleBelow\b/.test(cleanWn) || !/\bAttributionLayout::InlineTrailing\b/.test(cleanWn)) {
      violations.push(
        `[Rule-C2-GpuiFlexNoCrushTitle] ${whatsNewRel} 缺失 AttributionLayout::SubtitleBelow / InlineTrailing 双排版分支`,
      );
    }

    if (!/AttributionLayout::InlineTrailing[\s\S]{0,360}\.flex_wrap\s*\(\s*\)/.test(cleanWn)) {
      violations.push(
        `[Rule-C2-GpuiFlexNoCrushTitle] ${whatsNewRel} 的 InlineTrailing 标题行必须启用 .flex_wrap() 保护主标题不被挤压成竖排`,
      );
    }

    // 严禁旧 inline_attr_el 或任意致谢元素重新挂上 .flex_shrink_0().whitespace_nowrap()
    if (/\binline_attr_el\b/.test(cleanWn)) {
      violations.push(
        `[Rule-C2-GpuiFlexNoCrushTitle] ${whatsNewRel} 检测到旧版 inline_attr_el 致谢挤压变量回潮（请保持 AttributionLayout 分流契约）`,
      );
    }

    const wnStrictHits = scanGpuiShrinkNowrapFile(whatsNewRel, rawWn, { allowExemptions: false });
    for (const h of wnStrictHits) {
      violations.push(
        `[Rule-C2-GpuiFlexNoCrushTitle] ${whatsNewRel}:${h.lineA}..${h.lineB} 禁止在更新日志视图同元素同时链式调用 .flex_shrink_0() 与 .whitespace_nowrap()（易复发 #547 主标题竖排挤压，请改用 .whitespace_normal().max_w_full() 或副行折行）`,
      );
    }
  }

  // ── 2B: 全仓 GPUI views 精确文件级只降不升棘轮 ──────────────────────────────
  const viewsRoot = path.join(repoRoot, 'src', 'ui_gpui', 'gpui_host', 'src', 'views');
  const viewFiles = walkFiles(viewsRoot, RUST_EXTS).sort();
  let scannedViews = 0;
  let totalShrinkNowrap = 0;

  for (const abs of viewFiles) {
    const rel = toRelPosix(repoRoot, abs);
    if (isTestSourcePath(rel)) continue;
    scannedViews++;
    if (rel === whatsNewRel) continue; // 已由 2A 零容忍守卫覆盖

    const raw = fs.readFileSync(abs, 'utf8');
    const hits = scanGpuiShrinkNowrapFile(rel, raw, { allowExemptions: true });
    totalShrinkNowrap += hits.length;

    const ceil = ceilings[rel] ?? 0;
    if (hits.length > ceil) {
      const locs = hits.map((h) => `L${h.lineA}..L${h.lineB}`).join(', ');
      violations.push(
        `[Rule-C2-GpuiFlexNoCrushTitle] ${rel} 检测到 ${hits.length} 处同元素 .flex_shrink_0() + .whitespace_nowrap() 组合（棘轮上限 ${ceil}）[${locs}]；长动态文本/多标签副信息胶囊严禁无保护挤压同排主标题，请改用父容器 .flex_wrap() + .whitespace_normal()、加 .max_w()+.truncate()，或确认属固定短按钮后添加 // compat-nowrap-safe: <原因>`,
      );
    } else if (ceil > 0 && hits.length < ceil) {
      infos.push(`[INFO] [Ratchet-Tighten] Rule-C2 ${rel} 已降至 ${hits.length}/${ceil}，可收紧棘轮上限`);
    }
  }

  const ceilingTotal = Object.values(ceilings).reduce((a, b) => a + b, 0);
  return {
    scannedViews,
    totalShrinkNowrap,
    ceilingTotal,
    violations,
    infos,
  };
}

// ============================================================================
// Gate 3: 高危同步裸文件系统调用扩散棘轮（防网络盘/SMB 假死与云占位符爆盘）
// ============================================================================

const RAW_SYNC_FILE_PROBE_RE = /\b(GetFileAttributesW|SHGetFileInfoW)\s*\(/g;

export function scanRawSyncFileProbeFile(relPath, rawSrc) {
  if (/SafePathProbe\.h$/i.test(relPath)) return [];
  const clean = stripCppCommentsAndStrings(rawSrc);
  const hits = [];
  let m;
  const re = new RegExp(RAW_SYNC_FILE_PROBE_RE.source, 'g');
  while ((m = re.exec(clean)) !== null) {
    hits.push({
      relPath,
      lineNo: lineNumberAt(rawSrc, m.index),
      api: m[1],
    });
  }
  return hits;
}

export function checkGate3RawSyncFileProbe(repoRoot, options = {}) {
  const targetDirs = options.gate3TargetDirs ?? GATE3_TARGET_DIRS;
  const ceilings = options.rawSyncFileProbeCeilings ?? LEGACY_RAW_SYNC_FILE_PROBE_CEILINGS;
  const violations = [];
  const infos = [];
  const perFileCounts = {};

  const files = [];
  for (const relDir of targetDirs) {
    walkFiles(path.join(repoRoot, relDir), CPP_EXTS, files);
  }
  files.sort();

  let scannedFiles = 0;
  let totalCalls = 0;

  for (const abs of files) {
    const rel = toRelPosix(repoRoot, abs);
    if (isTestSourcePath(rel) || /SafePathProbe\.h$/i.test(rel)) continue;
    scannedFiles++;

    const raw = fs.readFileSync(abs, 'utf8');
    const hits = scanRawSyncFileProbeFile(rel, raw);
    totalCalls += hits.length;
    if (hits.length > 0) {
      perFileCounts[rel] = hits.length;
    }

    const ceil = ceilings[rel] ?? 0;
    if (hits.length > ceil) {
      const locs = hits.map((h) => `L${h.lineNo}:${h.api}`).join(', ');
      violations.push(
        `[Rule-C3-RawSyncFileProbe] ${rel} 检测到 ${hits.length} 处裸同步文件探测 API（棘轮上限 ${ceil}）[${locs}]；请改用 tools3000::common::safe_path::probePathSafe 替代裸 GetFileAttributesW / SHGetFileInfoW，防止离线 SMB/网络盘阻塞与云占位符意外水化`,
      );
    } else if (ceil > 0 && hits.length < ceil) {
      infos.push(`[INFO] [Ratchet-Tighten] Rule-C3 ${rel} 裸同步文件探测已降至 ${hits.length}/${ceil}，可收紧棘轮上限`);
    }
  }

  const ceilingTotal = Object.values(ceilings).reduce((a, b) => a + b, 0);
  return {
    scannedFiles,
    totalCalls,
    ceilingTotal,
    perFileCounts,
    violations,
    infos,
  };
}

// ============================================================================
// Gate 4: 协议与数值序列化防区域小数点污染守卫（std::to_string / to_wstring(float/double)）
// ============================================================================

const INT_OUTER_CAST_RE =
  /^\s*(?:static_cast\s*<\s*(?:signed\s+|unsigned\s+)?(?:char|short|int|long(?:\s+long)?|size_t|ssize_t|ptrdiff_t|uintmax_t|intmax_t|int(?:8|16|32|64)_t|uint(?:8|16|32|64)_t|DWORD|WORD|BYTE|LONG|ULONG|UINT|INT|INT64|UINT64|LONGLONG|ULONGLONG)\s*>|std::(?:lround|llround)\s*\()/;

const FLOAT_LITERAL_RE =
  /(?:^|[^\w.])\d+\.\d+(?:[eE][+-]?\d+)?[fFlL]?(?:$|[^\w.])|(?:^|[^\w.])\d+(?:[eE][+-]?\d+)[fFlL]?(?:$|[^\w.])|(?:^|[^\w.])\d+[fF]\b/;

const CPP_DECL_TYPE_PREFIX =
  '(?:^|[;,({\\n])\\s*(?:const\\s+|constexpr\\s+|static\\s+|mutable\\s+|volatile\\s+)*';

/**
 * 扫描全仓所有 C++ 文件构建“无歧义纯浮点字段名集合”（只曾声明为 float/double 且从未在全仓声明为整型）
 */
export function buildPureFloatFieldIndex(repoRoot) {
  const srcRoot = path.join(repoRoot, 'src');
  const allCpp = walkFiles(srcRoot, CPP_EXTS);
  const floatFields = new Set();
  const intFields = new Set();

  const rxFloat = new RegExp(
    `${CPP_DECL_TYPE_PREFIX}(?:float|double|long\\s+double)\\s+([A-Za-z_][A-Za-z0-9_]*)\\s*(?:=|;|\\[|\\{)`,
    'g',
  );
  const rxInt = new RegExp(
    `${CPP_DECL_TYPE_PREFIX}(?:signed\\s+|unsigned\\s+)?(?:int|long\\s+long|long|short|size_t|ptrdiff_t|uintmax_t|intmax_t|int(?:8|16|32|64)_t|uint(?:8|16|32|64)_t|DWORD|WORD|BYTE|LONG|ULONG|UINT|INT|BOOL|bool|HRESULT)\\s+([A-Za-z_][A-Za-z0-9_]*)\\s*(?:=|;|\\[|\\{|,|\\))`,
    'g',
  );

  for (const abs of allCpp) {
    const clean = stripCppCommentsAndStrings(fs.readFileSync(abs, 'utf8'));
    let m;
    rxFloat.lastIndex = 0;
    while ((m = rxFloat.exec(clean)) !== null) floatFields.add(m[1]);
    rxInt.lastIndex = 0;
    while ((m = rxInt.exec(clean)) !== null) intFields.add(m[1]);
  }

  const pure = new Set();
  for (const name of floatFields) {
    if (!intFields.has(name) && name.length >= 3) {
      pure.add(name);
    }
  }
  return pure;
}

/**
 * 向上查找局部变量或函数形参在当前调用点之前最近一次类型声明
 */
function resolveLocalVarTypeBefore(cleanSrc, callIdx, varName) {
  const prev = cleanSrc.slice(Math.max(0, callIdx - 4000), callIdx);
  const rx = new RegExp(
    `${CPP_DECL_TYPE_PREFIX}(float|double|long\\s+double|(?:signed\\s+|unsigned\\s+)?(?:int|long\\s+long|long|short|size_t|ptrdiff_t|uintmax_t|intmax_t|int(?:8|16|32|64)_t|uint(?:8|16|32|64)_t|DWORD|WORD|BYTE|LONG|ULONG|UINT|INT|BOOL|bool))\\s*(?:&|\\*)?\\s*\\b${varName}\\b(?=\\s*[=,;)\\[{])`,
    'g',
  );
  let m;
  let lastType = null;
  while ((m = rx.exec(prev)) !== null) {
    lastType = m[1];
  }
  return lastType;
}

const PRESERVING_MATH_FN_RE = /^(?:std::)?(?:clamp|min|max)$/;
const FLOAT_MATH_IDENT_RE =
  /^(?:std::)?(?:floor|ceil|round|trunc|fabs|sqrt|pow|sin|cos|tan|asin|acos|atan|atan2|log|log10|log2|exp|fmod|lerp|hypot|fma)$/;

/**
 * 规约 C++ 顶层表达式：
 *   - 剥离外层 std::clamp / std::min / std::max 包装，保留其内部操作数；
 *   - 将顶层 static_cast<float/double>(...) / float(...) / double(...) 标记为 __FLOAT_CAST__；
 *   - 将顶层返回浮点的标准数学函数 std::round/floor/sqrt(...) 标记为 __FLOAT_MATH__；
 *   - 将其余不透明函数调用 foo(...) 替换为单个空格，避免把 int 返回函数的浮点入参（如 zoomPercent(clamped)）误判为浮点返回值。
 */
function reduceTopLevelExpr(expr) {
  let out = '';
  let i = 0;
  const n = expr.length;
  while (i < n) {
    // 识别 C++ 显式浮点模板强转：static_cast<float|double|long double>(...)
    if (expr.startsWith('static_cast', i) || expr.startsWith('reinterpret_cast', i)) {
      const sub = expr.slice(i);
      const cm = sub.match(/^(?:static_cast|reinterpret_cast)\s*<\s*([^>]+)\s*>\s*\(/);
      if (cm) {
        const targetType = cm[1].trim();
        let depth = 1;
        let p = i + cm[0].length;
        while (p < n && depth > 0) {
          if (expr[p] === '(') depth++;
          else if (expr[p] === ')') depth--;
          p++;
        }
        if (/^(?:const\s+)?(?:float|double|long\s+double)$/.test(targetType)) {
          out += ' __FLOAT_CAST__ ';
        } else {
          out += ' ';
        }
        i = p;
        continue;
      }
    }

    // 识别 C 风格浮点强转：(float) / (double) / (long double)
    if (expr[i] === '(') {
      const cCast = expr.slice(i).match(/^\(\s*(?:const\s+)?(?:float|double|long\s+double)\s*\)/);
      if (cCast) {
        out += ' __FLOAT_CAST__ ';
        i += cCast[0].length;
        continue;
      }
    }

    if (/[A-Za-z_]/.test(expr[i])) {
      let j = i;
      while (j < n && /[A-Za-z0-9_:]/.test(expr[j])) j++;
      const ident = expr.slice(i, j);
      let k = j;
      while (k < n && /\s/.test(expr[k])) k++;
      if (k < n && expr[k] === '(') {
        if (PRESERVING_MATH_FN_RE.test(ident)) {
          out += ' ';
          i = k + 1;
          continue;
        }
        let depth = 1;
        let p = k + 1;
        while (p < n && depth > 0) {
          if (expr[p] === '(') depth++;
          else if (expr[p] === ')') depth--;
          p++;
        }
        if (ident === 'float' || ident === 'double') {
          out += ' __FLOAT_CAST__ ';
        } else if (FLOAT_MATH_IDENT_RE.test(ident)) {
          out += ' __FLOAT_MATH__ ';
        } else {
          out += ' ';
        }
        i = p;
        continue;
      }
      out += ident;
      i = j;
      continue;
    }
    out += expr[i++];
  }
  return out;
}

/**
 * 扫描单文件中对浮点参数调用 std::to_string( / std::to_wstring( 的高危点位
 */
export function scanLocaleFloatToStringFile(relPath, rawSrc, pureFloatFields = new Set()) {
  const clean = stripCppCommentsAndStrings(rawSrc);
  const hits = [];

  const callRe = /\bstd::(to_w?string)\s*\(/g;
  let m;
  while ((m = callRe.exec(clean)) !== null) {
    const fnName = m[1];
    const openParenIdx = m.index + m[0].length - 1;
    const arg = extractBalancedParenContent(clean, openParenIdx).replace(/\s+/g, ' ').trim();
    if (!arg) continue;

    // 显式整数转型或 lround/llround 明确安全
    if (INT_OUTER_CAST_RE.test(arg)) continue;

    const topExpr = reduceTopLevelExpr(arg).trim();

    let reason = null;
    if (topExpr.includes('__FLOAT_CAST__')) {
      reason = 'float-cast';
    } else if (topExpr.includes('__FLOAT_MATH__')) {
      reason = 'float-math';
    } else if (FLOAT_LITERAL_RE.test(topExpr)) {
      reason = 'float-literal';
    } else {
      const simpleVar = arg.match(/^([A-Za-z_][A-Za-z0-9_]*)$/);
      if (simpleVar) {
        const declType = resolveLocalVarTypeBefore(clean, m.index, simpleVar[1]);
        if (declType && /^(?:float|double|long\s+double)$/.test(declType)) {
          reason = `local-${declType}`;
        }
      } else if (topExpr) {
        // 检查顶层成员访问 obj.field / ptr->field（仅查全仓无歧义纯浮点字段索引，0 误报）
        const memberRe = /(?:\.|->)([A-Za-z_][A-Za-z0-9_]*)\b(?!\s*\()/g;
        let mm;
        while ((mm = memberRe.exec(topExpr)) !== null) {
          const fld = mm[1];
          if (pureFloatFields.has(fld)) {
            reason = `float-field:${fld}`;
            break;
          }
        }
        // 检查顶层算术表达式或 clamp/min/max 中含已知局部浮点变量（如 std::to_string(scale * 100)）
        if (!reason && (/[+\-*/]/.test(topExpr) || /\b(?:clamp|min|max)\s*\(/.test(arg))) {
          const identRe = /\b([A-Za-z_][A-Za-z0-9_]*)\b/g;
          let im;
          while ((im = identRe.exec(topExpr)) !== null) {
            const name = im[1];
            if (name === 'std' || name === 'clamp' || name === 'min' || name === 'max') continue;
            const prevCh = topExpr[im.index - 1];
            if (prevCh === '.' || prevCh === '>') continue;
            const declType = resolveLocalVarTypeBefore(clean, m.index, name);
            if (declType && /^(?:float|double|long\s+double)$/.test(declType)) {
              reason = `expr-local-${declType}:${name}`;
              break;
            }
          }
        }
      }
    }

    if (reason) {
      hits.push({
        relPath,
        lineNo: lineNumberAt(rawSrc, m.index),
        fnName: `std::${fnName}`,
        arg,
        reason,
      });
    }
  }

  return hits;
}

export function checkGate4LocaleFloatToString(repoRoot, options = {}) {
  const targetDirs = options.gate4TargetDirs ?? GATE4_TARGET_DIRS;
  const ceilings = options.localeFloatToStringCeilings ?? LEGACY_LOCALE_FLOAT_TO_STRING_CEILINGS;
  const pureFloatFields = options.pureFloatFields ?? buildPureFloatFieldIndex(repoRoot);
  const violations = [];
  const infos = [];
  const perFileCounts = {};

  const files = [];
  for (const relDir of targetDirs) {
    walkFiles(path.join(repoRoot, relDir), CPP_EXTS, files);
  }
  files.sort();

  let scannedFiles = 0;
  let totalHits = 0;

  for (const abs of files) {
    const rel = toRelPosix(repoRoot, abs);
    if (isTestSourcePath(rel)) continue;
    scannedFiles++;

    const raw = fs.readFileSync(abs, 'utf8');
    const hits = scanLocaleFloatToStringFile(rel, raw, pureFloatFields);
    totalHits += hits.length;
    if (hits.length > 0) {
      perFileCounts[rel] = hits.length;
    }

    const ceil = ceilings[rel] ?? 0;
    if (hits.length > ceil) {
      const locs = hits.map((h) => `L${h.lineNo}:${h.fnName}(${h.arg})[${h.reason}]`).join(', ');
      violations.push(
        `[Rule-C4-LocaleFloatToString] ${rel} 检测到 ${hits.length} 处对浮点数调用 std::to_string/to_wstring（棘轮上限 ${ceil}）[${locs}]；C++ std::to_string(float/double) 受当前 C locale LC_NUMERIC 小数点影响（欧洲区域将产出 "1,500000" 破坏 JSON/CSS/IPC），请改用 locale-independent 的 std::format / fmt::format / std::to_chars`,
      );
    } else if (ceil > 0 && hits.length < ceil) {
      infos.push(`[INFO] [Ratchet-Tighten] Rule-C4 ${rel} 浮点 std::to_string 已降至 ${hits.length}/${ceil}，可收紧棘轮上限`);
    }
  }

  const ceilingTotal = Object.values(ceilings).reduce((a, b) => a + b, 0);
  return {
    scannedFiles,
    totalHits,
    ceilingTotal,
    perFileCounts,
    violations,
    infos,
  };
}

// ============================================================================
// 总审计入口（可编程调用，供 node:test 隔离单测与 CLI 复用）
// ============================================================================

export function runCompatInvariantsAudit(repoRoot, options = {}) {
  const g1 = checkGate1CaptureOverlayDirtySsot(repoRoot);
  const g2 = checkGate2GpuiTitleCrush(repoRoot, options);
  const g3 = checkGate3RawSyncFileProbe(repoRoot, options);
  const g4 = checkGate4LocaleFloatToString(repoRoot, options);

  const violations = [
    ...g1.violations,
    ...g2.violations,
    ...g3.violations,
    ...g4.violations,
  ];
  const infos = [...g2.infos, ...g3.infos, ...g4.infos];

  return {
    passed: violations.length === 0,
    violations,
    infos,
    stats: {
      gate1Contracts: g1.checkedContracts,
      gate2ScannedViews: g2.scannedViews,
      gate2ShrinkNowrapTotal: g2.totalShrinkNowrap,
      gate2ShrinkNowrapCeiling: g2.ceilingTotal,
      gate3ScannedFiles: g3.scannedFiles,
      gate3RawProbeTotal: g3.totalCalls,
      gate3RawProbeCeiling: g3.ceilingTotal,
      gate3PerFileCounts: g3.perFileCounts,
      gate4ScannedFiles: g4.scannedFiles,
      gate4FloatToStringTotal: g4.totalHits,
      gate4FloatToStringCeiling: g4.ceilingTotal,
      gate4PerFileCounts: g4.perFileCounts,
    },
  };
}

function parseCliArgs(argv) {
  let repoRoot = DEFAULT_REPO_ROOT;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--root' && argv[i + 1]) {
      repoRoot = path.resolve(argv[++i]);
    }
  }
  return { repoRoot };
}

function main() {
  const t0 = Date.now();
  const { repoRoot } = parseCliArgs(process.argv.slice(2));
  const result = runCompatInvariantsAudit(repoRoot);
  const elapsed = Date.now() - t0;

  for (const info of result.infos) {
    console.log(info);
  }

  if (!result.passed) {
    console.error(`[ERROR] 兼容红线静态门禁拦截 ${result.violations.length} 处违规 (${elapsed}ms):`);
    for (const v of result.violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  const s = result.stats;
  console.log(
    `[OK] 兼容红线静态门禁通过 (${elapsed}ms): Gate1_OverlayDirtySSOT=${s.gate1Contracts}契约(0绕过), Gate2_GpuiFlexNoCrush=${s.gate2ScannedViews}视图(棘轮=${s.gate2ShrinkNowrapTotal}/${s.gate2ShrinkNowrapCeiling}, whats_new=OK), Gate3_RawSyncFileProbe=${s.gate3ScannedFiles}文件(棘轮=${s.gate3RawProbeTotal}/${s.gate3RawProbeCeiling}), Gate4_LocaleFloatToString=${s.gate4ScannedFiles}文件(棘轮=${s.gate4FloatToStringTotal}/${s.gate4FloatToStringCeiling})`,
  );
}

const isDirectEntry =
  Boolean(process.argv[1]) && path.resolve(process.argv[1]) === path.resolve(__filename);
if (isDirectEntry) {
  main();
}
