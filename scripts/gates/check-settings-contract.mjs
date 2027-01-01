/**
 * check-settings-contract.mjs — Tools3000 前后端设置契约 6 重防回退静态门禁 (第 13 重门禁)
 *
 * 零外部 npm 依赖、秒级执行 (< 1s)、纯 ASCII 状态前缀 ([OK]/[INFO]/[WARN]/[ERROR])、0 Emoji。
 *
 * 强制守护以下 6 重前后端设置单一事实源 (SSOT) 契约红线：
 *   - Rule S1（Schema -> Page Fetch & RPC 注册闭环）：
 *       解析 src/ui_shared/settings_model/src/schema.rs 全部 SettingDef（含宏与结构体），
 *       验证每条设置的 domain 已被 settings_view::fetch_domain_for_page（按 page_id）拉取
 *       （autoStart.set 除外），且全部写回 RPC 与 fetch_domain_for_page 拉取 RPC 在 crates/ 中存在
 *       真实 register* 注册。
 *   - Rule S2（Schema 双向同步域闭环）：
 *       验证 schema.rs 全部配置域（action 除外）100% 同时注册于
 *       crates/t3k-config/src/domain_sync.rs 与
 *       src/ui_gpui/gpui_host/src/views/settings_domain_sync.rs（归一化、消费页、只读拉取、
 *       全局搜索水合），并检验 Rust 桥接域 100% 被 GPUI 消费端识别。
 *   - Rule S3（Rust 配置前缀 -> 脏域桥零漏网）：
 *       扫描 crates/ 全部生产 .rs 中 ConfigStore::get_or/get_value/set_value/has_key/remove_key/merge_patch
 *       的一级配置前缀（含常量解析），排除 domain_sync.rs 显式声明忽略的内部前缀与窄审计
 *       瞬态/内部状态键后，验证所有业务配置根前缀均已映射到 domain_sync.rs。
 *   - Rule S4（前后端简单默认值一致性与同路径零分裂）：
 *       (S4a) 检验同一 Rust 配置路径在不同 .rs 中的 .get_or("/path", literal) 简单字面量默认值
 *             无冲突（窄白名单放行审计核实过的探针与迁移回退）；
 *       (S4b) 检验 schema.rs 中各设置项的 default_json 与对应 Rust 配置路径的简单默认字面量一致。
 *   - Rule S5（Schema 依赖图完整 + 自定义页无悬空键 + 全局搜索按需域水合防回退）：
 *       (S5a) 检验 .with_dep("target_id", ...) 目标 ID 100% 存在且无自环/环路，
 *             page_id / tab_id / .with_domain_dep 均合法；
 *       (S5b) 检验 GPUI 自定义设置页中的 find_setting_by_id / render_setting_row_by_id /
 *             toggle_wm_schema_switch / setting_id / build_rows 与 self.domains.get("...") 零悬空；
 *       (S5c) 检验 settings_view 存在全局搜索/已修改筛选的按需域水合调用，防止重构误删导致
 *             全局搜设置显示假默认值。
 *   - Rule S6（后端枚举白名单 vs GPUI 设置页前端可选项全覆盖契约）：
 *       自动从纯 Rust 后端校验源码（t3k-capture-record/t3k-tray/t3k-graphics/t3k-clipboard/
 *       t3k-dialog/t3k-keycast/t3k-gesture/t3k-ocr/t3k-translate/t3k-app/t3k-window-manager）
 *       抽取枚举设置项的合法取值白名单，与 schema.rs (`*_CHOICES`) 及 GPUI 自定义设置页源码中
 *       实际露出的 UI 可选项逐一比对，杜绝失步回退。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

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

// Schema 域名 -> C++ ConfigManager 根前缀候选表（按优先级排序，兼容历史别名）
const DOMAIN_TO_CPP_PREFIXES = Object.freeze({
  general: ['general'],
  capture: ['capture', 'screenshot'],
  recording: ['recording'],
  ocr: ['ocr'],
  translate: ['translate'],
  clipboard: ['clipboard'],
  gesture: ['gesture'],
  hotcorner: ['hotcorner', 'hotCorner'],
  text_expander: ['textExpander'],
  window_manager: ['windowManager'],
  search: ['search'],
  dialog: ['dialog'],
  file_locksmith: ['fileLocksmith'],
  picasa: ['picasa', 'picasa_viewer'],
  keycast: ['keycast'],
  spotlight: ['spotlight'],
  screenAnnotator: ['screenAnnotator'],
  remote: ['remote_boost', 'remote'],
});

// Rule S3 窄审计非设置域瞬态/内部状态键白名单（按精确键或受限正则匹配，绝不整域盲放）
const TRANSIENT_OR_INTERNAL_KEY_PATTERNS = [
  {
    pattern: /^\/feedback\/(?:relayEndpoint|lastBugSubmitUnix)$/,
    reason: '只读诊断反馈中继地址与最近 Bug 提交时间戳（非设置中心用户配置域）',
  },
  {
    pattern: /^\/todo\/enabled$/,
    reason: '历史插件启停镜像键（始终与 /plugins/todo/enabled 同步写入并经 plugins 域推送，To Do 数据独立落盘）',
  },
  {
    pattern: /^\/update\/(?:channel|downloadUrl|stagedInstallerPath|stagedInstallerSha256|stagedInstallerTrustMode|last[A-Z][A-Za-z0-9_]*|dismissedVersion|rolloutSeed)$/,
    reason: '更新检查器内部节流时间戳、暂存包路径与纯本地灰度随机种子（用户更新偏好统一归属 /general/*）',
  },
  {
    pattern: /^\/engagement\/(?:starPrompt[A-Z][A-Za-z0-9_]*|activeDays|lastActiveDay|coreActionCount)$/,
    reason: '纯本地 GitHub Star 克制引导状态机与离线陪伴里程碑计数（零上传、非设置中心配置域）',
  },
  {
    pattern: /^\/network(?:\/(?:allowLoopbackInAirgap|proxyUrl|airgapMode))?$/,
    reason: '企业 GPO 合规与离线气隙网络门控键（非设置中心 UI 域）',
  },
  {
    pattern: /^\/mcp(?:\/(?:l1ClipboardEnabled|l1OcrEnabled))?$/,
    reason: '本地 MCP 协议能力开关（非设置中心 UI 域）',
  },
  {
    pattern: /^\/features\/[a-z_]+\/enabled$/,
    reason: 'R3.1 功能总开关镜像键（随 /plugins/* 与 /capture/enabled 同步）',
  },
  {
    pattern: /^\/(?:actions\/workflows|hotCorners)$/,
    reason: '历史配置兼容迁移只读探测键（hot_corner.rs 迁移回退）',
  },
];

// Rule S4 函数级 Schema 迁移探针白名单（保留结构，按需挂载）
const MIGRATION_PROBE_FUNCTIONS = [];

// Rule S4 窄审计 Rust 回退/空串/历史漂移白名单（严格绑定文件 + 键路径 + 精确字面量）
const RUST_FALLBACK_PROBE_WHITELIST = [
  {
    file: 'crates/t3k-app/src/rpc_domains/update_ops.rs',
    keyPath: '/translate/openaiBaseUrl',
    allowedDisplays: new Set(['""']),
    reason: '空串探测：检测是否配置自定义 OpenAI 端点',
  },
  {
    file: 'crates/t3k-config/src/persistence.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['""']),
    reason: '持久化初始化空串探针（空串表示未写入，写回时回落默认）',
  },
  {
    file: 'crates/t3k-config/src/persistence.rs',
    keyPath: '/general/theme',
    allowedDisplays: new Set(['""']),
    reason: '持久化初始化空串探针（空串表示未写入，写回时回落默认）',
  },
  {
    file: 'crates/t3k-config/src/store.rs',
    keyPath: '/general/theme',
    allowedDisplays: new Set(['""']),
    reason: '内存存储只读空串探针',
  },
  {
    file: 'crates/t3k-capture-record/src/module.rs',
    keyPath: '/recording/fps',
    allowedDisplays: new Set(['0']),
    reason: '哨兵值 0 探针（读取到 <= 0 时回退默认 30 FPS）',
  },
  {
    file: 'crates/t3k-overlay-host/src/capture/live_window/prefs_io.rs',
    keyPath: '/recording/format',
    allowedDisplays: new Set(['"mp4"']),
    reason: '短别名探测（读取后立即经 record_format_str_to_idx 映射为 mp4_h264）',
  },
  // 遥测与 i18n 辅助函数对历史默认 "zh-CN" 的显式回退（非主设置读写）
  {
    file: 'crates/t3k-app/src/builtin_commands_wiring/mod.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '辅助语言判别回退默认值',
  },
  {
    file: 'crates/t3k-app/src/builtin_commands_wiring/pipeline_wiring.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '辅助语言判别回退默认值',
  },
  {
    file: 'crates/t3k-app/src/rpc_domains/shell_menu_ops.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '壳菜单语言判定回退默认值',
  },
  {
    file: 'crates/t3k-app/src/rpc_domains/update_ops.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '更新提示语言判定回退默认值',
  },
  {
    file: 'crates/t3k-app/src/rpc_domains/window_picasa_rpc.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '看图语言判定回退默认值',
  },
  {
    file: 'crates/t3k-app/src/runtime_inbound/input_bridges.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '输入桥语言判定回退默认值',
  },
  {
    file: 'crates/t3k-app/src/update_gateway.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '更新网关语言判定回退默认值',
  },
  {
    file: 'crates/t3k-update/src/module.rs',
    keyPath: '/general/language',
    allowedDisplays: new Set(['"zh-CN"']),
    reason: '更新模块语言判定回退默认值',
  },
];

// Rule S6 后端历史兼容别名 / 内部废弃取值窄白名单（仅允许登记逐项经源码核实的兼容别名，严禁盲放真实档位）
const ENUM_CONTRACT_ALLOWED_BACKEND_ALIASES = Object.freeze({
  'capture.format': {
    values: new Set(['jpeg']),
    reason: 'jpg 的历史扩展名兼容别名',
  },
  'capture.beautyShellTheme': {
    values: new Set([
      'studio_slate',
      'paper_chalk',
      'silk_mist',
      'midnight_graphite',
      'pure_minimal',
    ]),
    reason: 'BeautyBackgroundType v1 历史键名兼容别名（已 1:1 映射至 8 套现代预设键）',
  },
  'general.trayIconTheme': {
    values: new Set(['auto']),
    reason: 'system 的历史兼容别名',
  },
  'general.accentColor': {
    values: new Set(['emerald', 'rose']),
    reason: '历史强调色兼容别名（MessageBridgeConfigHandlers 写前归一化为 mint / coral）',
  },
  'general.fontFamily': {
    values: new Set(['noto-sans-sc', 'harmony-sans', 'yahei', 'pingfang']),
    reason: '旧 WebView2 时代字体键兼容别名（原生引擎仅区分 auto 与 system）',
  },
  'ocr.scriptMode': {
    values: new Set(['cjk', 'japan', 'latin']),
    reason: 'cjk 等价 auto 默认核心模型；japan/latin 为旧 PP-OCRv4 废弃兼容包（PP-OCRv6 已内置 50 语种）',
  },
  'dialog.ribbonPosition': {
    values: new Set(['top', 'bottom']),
    reason: '旧版 2 方位历史兼容别名（现已细化为 4 方位）',
  },
  'window_manager.snapZones.triggerMode': {
    values: new Set(['rightclick', 'right-click', 'topedge', 'top_edge', 'top-edge']),
    reason: 'WindowKitController / config.rs 对 right_click 与 edge 的大小写/连字符兼容别名',
  },
  'keycast.filterMode': {
    values: new Set(['shortcuts_only']),
    reason: 'smart_shortcuts 的历史兼容别名（t3k-keycast/src/style.rs::is_valid_filter_mode）',
  },
  'gesture.bypassModifier': {
    values: new Set(['win']),
    reason: 'GestureBypassModifier::Win 仅保留序列化兼容（is_active_in_mask 恒返回 false，不暴露 UI 选项）',
  },
  'gesture.targetMode': {
    values: new Set(['endPointer']),
    reason: 'GestureTargetMode::EndPointer 历史手势收尾点模式兼容枚举值（UI 仅暴露 underPointer / foreground）',
  },
});

// Rule S6 明确不在设置页露出的现场态 / 废弃兼容字段窄白名单（每条必须附清晰工程理由）
const ENUM_CONTRACT_NON_SETTINGS_PAGE_FIELDS = Object.freeze({
  'capture.sizeUnit': '由截图覆盖层顶部尺寸胶囊现场切换 (px / dp)，刻意不放入设置中心',
  'ocr.resultViewMode': '由 OCR 结果工作台窗内工具条实时记忆 (inplace / split / text)，非设置中心静态项',
  'gesture.triggerButton': '鼠标手势已升级为按规则分键触发模型，此字段仅保留 RPC 向后兼容',
});

// ── 通用源码词法与结构解析工具 ────────────────────────────────────────────────

function toRelPosix(repoRoot, absPath) {
  return path.relative(repoRoot, absPath).replace(/\\/g, '/');
}

function readUtf8Safe(repoRoot, relPath) {
  const abs = path.join(repoRoot, relPath);
  if (!fs.existsSync(abs)) {
    return null;
  }
  return fs.readFileSync(abs, 'utf8');
}

function walkFilesByExt(dirAbs, extSet, out = []) {
  if (!fs.existsSync(dirAbs)) return out;
  for (const entry of fs.readdirSync(dirAbs, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (IGNORED_DIRS.has(entry.name)) continue;
      walkFilesByExt(path.join(dirAbs, entry.name), extSet, out);
    } else if (extSet.has(path.extname(entry.name).toLowerCase())) {
      out.push(path.join(dirAbs, entry.name));
    }
  }
  return out;
}

/**
 * 剥离 C++ / Rust 单行注释与块注释，严格保留换行符以维持 1:1 行号映射，
 * 同时安全跳过普通字符串、C++ Raw String R"delim(...)delim" 与 Rust Raw String r#*"..."#*。
 */
export function stripCommentsKeepLines(src, lang = 'cpp') {
  const n = src.length;
  const parts = [];
  let segStart = 0;
  let i = 0;

  while (i < n) {
    const ch = src[i];

    // 1. 单行注释 // 或块注释 /* ... */
    if (ch === '/') {
      const nx = i + 1 < n ? src[i + 1] : '';
      if (nx === '/') {
        if (i > segStart) parts.push(src.slice(segStart, i));
        const nl = src.indexOf('\n', i + 2);
        const end = nl === -1 ? n : nl;
        parts.push(' '.repeat(end - i));
        i = end;
        segStart = i;
        continue;
      }
      if (nx === '*') {
        if (i > segStart) parts.push(src.slice(segStart, i));
        const commentStart = i;
        i += 2;
        let depth = 1;
        while (i < n && depth > 0) {
          if (lang === 'rust' && src[i] === '/' && src[i + 1] === '*') {
            depth += 1;
            i += 2;
          } else if (src[i] === '*' && src[i + 1] === '/') {
            depth -= 1;
            i += 2;
          } else {
            i += 1;
          }
        }
        parts.push(src.slice(commentStart, i).replace(/[^\n]/g, ' '));
        segStart = i;
        continue;
      }
      i += 1;
      continue;
    }

    // 2. C++ Raw String: R"delim(...)delim"
    if (lang === 'cpp' && ch === 'R' && src[i + 1] === '"') {
      const prev = i > 0 ? src[i - 1] : '';
      if (!/[A-Za-z0-9_]/.test(prev)) {
        const openParen = src.indexOf('(', i + 2);
        if (openParen !== -1 && openParen - (i + 2) <= 16) {
          const delim = src.slice(i + 2, openParen);
          if (!/[\s\\()]/.test(delim)) {
            const closeSeq = `)${delim}"`;
            const closePos = src.indexOf(closeSeq, openParen + 1);
            if (closePos !== -1) {
              i = closePos + closeSeq.length;
              continue;
            }
          }
        }
      }
      i += 1;
      continue;
    }

    // 3. Rust Raw String: r#*"..."#*
    if (lang === 'rust' && (ch === 'r' || (ch === 'b' && src[i + 1] === 'r'))) {
      const prev = i > 0 ? src[i - 1] : '';
      if (!/[A-Za-z0-9_]/.test(prev)) {
        let j = ch === 'b' ? i + 2 : i + 1;
        let hashes = 0;
        while (j < n && src[j] === '#') {
          hashes += 1;
          j += 1;
        }
        if (j < n && src[j] === '"') {
          const closeSeq = `"${'#'.repeat(hashes)}`;
          const closePos = src.indexOf(closeSeq, j + 1);
          if (closePos !== -1) {
            i = closePos + closeSeq.length;
            continue;
          }
        }
      }
      i += 1;
      continue;
    }

    // 4. 普通双引号字符串
    if (ch === '"') {
      i += 1;
      while (i < n) {
        const c = src[i];
        i += 1;
        if (c === '\\') {
          i += 1;
        } else if (c === '"') {
          break;
        }
      }
      continue;
    }

    // 5. C++ 字符字面量（Rust 的 'a 生命周期不是成对引号，避免在 Rust 中误判）
    if (lang === 'cpp' && ch === "'") {
      i += 1;
      while (i < n) {
        const c = src[i];
        i += 1;
        if (c === '\\') {
          i += 1;
        } else if (c === "'" || c === '\n') {
          break;
        }
      }
      continue;
    }

    i += 1;
  }

  if (segStart === 0) return src;
  if (segStart < n) parts.push(src.slice(segStart));
  return parts.join('');
}

/**
 * 裁剪 Rust 源码中的 `#[cfg(test)]` 单元测试块（保留换行符以维持行号一致）
 */
export function maskRustCfgTestBlocks(src) {
  const n = src.length;
  let i = 0;
  let out = '';

  const skipWsAndComments = (pos) => {
    let p = pos;
    while (p < n) {
      const c = src[p];
      if (c === ' ' || c === '\t' || c === '\r' || c === '\n') { p++; continue; }
      if (c === '/' && src[p + 1] === '/') {
        while (p < n && src[p] !== '\n') p++;
        continue;
      }
      if (c === '/' && src[p + 1] === '*') {
        let depth = 1; p += 2;
        while (p < n && depth > 0) {
          if (src[p] === '/' && src[p + 1] === '*') { depth++; p += 2; continue; }
          if (src[p] === '*' && src[p + 1] === '/') { depth--; p += 2; continue; }
          p++;
        }
        continue;
      }
      break;
    }
    return p;
  };

  const skipStringOrCharOrComment = (pos) => {
    const c = src[pos];
    if (c === '/' && src[pos + 1] === '/') {
      let p = pos + 2;
      while (p < n && src[p] !== '\n') p++;
      return p;
    }
    if (c === '/' && src[pos + 1] === '*') {
      let depth = 1; let p = pos + 2;
      while (p < n && depth > 0) {
        if (src[p] === '/' && src[p + 1] === '*') { depth++; p += 2; continue; }
        if (src[p] === '*' && src[p + 1] === '/') { depth--; p += 2; continue; }
        p++;
      }
      return p;
    }
    if ((c === 'r' || (c === 'b' && src[pos + 1] === 'r')) &&
        (pos === 0 || !/[A-Za-z0-9_]/.test(src[pos - 1]))) {
      let p = c === 'b' ? pos + 2 : pos + 1;
      let hashes = 0;
      while (src[p] === '#') { hashes++; p++; }
      if (src[p] === '"') {
        p++;
        while (p < n) {
          if (src[p] === '"') {
            let h = 0;
            while (h < hashes && src[p + 1 + h] === '#') h++;
            if (h === hashes) return p + 1 + h;
          }
          p++;
        }
        return n;
      }
    }
    if (c === '"') {
      let p = pos + 1;
      while (p < n) {
        if (src[p] === '\\' && p + 1 < n) { p += 2; continue; }
        if (src[p] === '"') return p + 1;
        p++;
      }
      return n;
    }
    if (c === '\'') {
      if (src[pos + 1] === '\\') {
        let p = pos + 2;
        while (p < n && src[p] !== '\'' && src[p] !== '\n') p++;
        if (src[p] === '\'') return p + 1;
      } else if (pos + 2 < n && src[pos + 2] === '\'' && src[pos + 1] !== '\n') {
        return pos + 3;
      }
      return pos + 1;
    }
    return pos;
  };

  const skipBracketGroup = (pos, openCh, closeCh) => {
    let p = pos + 1;
    let depth = 1;
    while (p < n && depth > 0) {
      const next = skipStringOrCharOrComment(p);
      if (next !== p) { p = next; continue; }
      if (src[p] === openCh) depth++;
      else if (src[p] === closeCh) depth--;
      p++;
    }
    return p;
  };

  const preserveNewlines = (start, end) => {
    let nl = '';
    for (let k = start; k < end; k++) {
      if (src[k] === '\n') nl += '\n';
    }
    return nl;
  };

  const cfgTestRe = /^#\[\s*cfg\s*\(\s*test\s*\)\s*\]/;

  while (i < n) {
    const next = skipStringOrCharOrComment(i);
    if (next !== i) {
      out += src.slice(i, next);
      i = next;
      continue;
    }
    if (src[i] === '#' && src[i + 1] === '[') {
      const m = cfgTestRe.exec(src.slice(i, Math.min(n, i + 40)));
      if (m) {
        const attrStart = i;
        let p = i + m[0].length;
        while (p < n) {
          p = skipWsAndComments(p);
          if (src[p] === '#' && src[p + 1] === '[') {
            p = skipBracketGroup(p + 1, '[', ']');
            continue;
          }
          break;
        }
        const headWordMatch = /^[A-Za-z_][A-Za-z0-9_]*/.exec(src.slice(p, Math.min(n, p + 32)));
        const headWord = headWordMatch ? headWordMatch[0] : '';
        const isItem = /^(?:pub|async|unsafe|const|fn|mod|impl|struct|enum|trait|type|use|static|extern|macro_rules)$/.test(headWord);

        let parenDepth = 0;
        let bracketDepth = 0;
        let endPos = p;
        let finished = false;
        while (endPos < n && !finished) {
          const skip = skipStringOrCharOrComment(endPos);
          if (skip !== endPos) { endPos = skip; continue; }
          const ch = src[endPos];
          if (ch === '(') { parenDepth++; endPos++; continue; }
          if (ch === ')') { if (parenDepth > 0) parenDepth--; endPos++; continue; }
          if (ch === '[') { bracketDepth++; endPos++; continue; }
          if (ch === ']') { if (bracketDepth > 0) bracketDepth--; endPos++; continue; }
          if (parenDepth === 0 && bracketDepth === 0) {
            if (ch === '{') {
              endPos = skipBracketGroup(endPos, '{', '}');
              finished = true;
              continue;
            }
            if (ch === ';') {
              endPos++;
              finished = true;
              continue;
            }
            if (!isItem && ch === ',') {
              endPos++;
              finished = true;
              continue;
            }
          }
          endPos++;
        }
        out += preserveNewlines(attrStart, endPos);
        i = endPos;
        continue;
      }
    }
    out += src[i];
    i++;
  }
  return out;
}

const stripRustCfgTestItems = maskRustCfgTestBlocks;

function buildLineStarts(src) {
  const starts = [0];
  for (let i = 0; i < src.length; i += 1) {
    if (src[i] === '\n') starts.push(i + 1);
  }
  return starts;
}

function lineNumberAt(lineStarts, offset) {
  let lo = 0;
  let hi = lineStarts.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (lineStarts[mid] <= offset) lo = mid + 1;
    else hi = mid - 1;
  }
  return hi + 1;
}

/**
 * 从 openIdx 处的 '{' / '(' / '[' 开始寻找与之配对的闭合符号索引（跳过字符串字面量）
 */
function findMatchingDelimiter(src, openIdx, openCh, closeCh) {
  if (src[openIdx] !== openCh) return -1;
  let depth = 0;
  let inStr = false;
  let esc = false;
  for (let i = openIdx; i < src.length; i += 1) {
    const c = src[i];
    if (inStr) {
      if (esc) esc = false;
      else if (c === '\\') esc = true;
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') {
      inStr = true;
      continue;
    }
    if (c === openCh) depth += 1;
    else if (c === closeCh) {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

/**
 * 解析带括号/中括号/大括号嵌套的逗号分隔参数列表（openIdx 指向 '(' 或 '{'）
 */
function parseBalancedArgs(src, openIdx) {
  const openCh = src[openIdx];
  const closeCh = openCh === '(' ? ')' : openCh === '{' ? '}' : ']';
  const args = [];
  let cur = '';
  let depth = 0;
  let inStr = false;
  let esc = false;

  for (let i = openIdx + 1; i < src.length; i += 1) {
    const ch = src[i];
    if (inStr) {
      cur += ch;
      if (esc) esc = false;
      else if (ch === '\\') esc = true;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') {
      inStr = true;
      cur += ch;
      continue;
    }
    if (ch === '(' || ch === '[' || ch === '{') {
      depth += 1;
      cur += ch;
      continue;
    }
    if (ch === ')' || ch === ']' || ch === '}') {
      if (depth === 0 && ch === closeCh) {
        if (cur.trim().length > 0 || args.length > 0) {
          args.push(cur.trim());
        }
        return { args, closeIdx: i };
      }
      depth -= 1;
      cur += ch;
      continue;
    }
    if (ch === ',' && depth === 0) {
      args.push(cur.trim());
      cur = '';
      continue;
    }
    cur += ch;
  }
  return null;
}

/**
 * 提取函数签名对应的完整大括号块（兼容函数参数默认值内的嵌套括号与 Rust 返回类型）
 */
function extractFunctionBody(cleanSrc, fnSignatureRegex) {
  const m = fnSignatureRegex.exec(cleanSrc);
  if (!m) return null;
  const parenStart = cleanSrc.indexOf('(', m.index);
  if (parenStart === -1) return null;
  const parenEnd = findMatchingDelimiter(cleanSrc, parenStart, '(', ')');
  if (parenEnd === -1) return null;
  const braceStart = cleanSrc.indexOf('{', parenEnd + 1);
  if (braceStart === -1) return null;
  const braceEnd = findMatchingDelimiter(cleanSrc, braceStart, '{', '}');
  if (braceEnd === -1) return null;
  return {
    body: cleanSrc.slice(braceStart + 1, braceEnd),
    startOffset: braceStart,
    endOffset: braceEnd,
  };
}

function unquoteStringLiteral(expr) {
  if (!expr) return null;
  const trimmed = expr.trim();
  if (!trimmed.startsWith('"') || !trimmed.endsWith('"')) return null;
  try {
    return JSON.parse(trimmed);
  } catch {
    return null;
  }
}

function isTestRustRelPath(rel) {
  return (
    /(?:^|\/)tests\//i.test(rel) ||
    /(?:^|\/)tests\.rs$/i.test(rel) ||
    /_tests?\.rs$/i.test(rel)
  );
}

/**
 * 解析简单 Rust 字面量（bool / number / string / "..." .to_string() / String::new()）
 */
function parseSimpleRustLiteral(expr) {
  if (!expr) return null;
  let e = expr.trim();
  if (e === 'String::new()' || e === '"".to_string()' || e === '"".to_owned()') {
    return { kind: 'string', value: '', display: '""' };
  }
  const strWrap = e.match(/^("(?:[^"\\]|\\.)*")(?:\.(?:to_string|to_owned)\(\))?$/);
  if (strWrap) {
    try {
      const s = JSON.parse(strWrap[1]);
      return { kind: 'string', value: s, display: JSON.stringify(s) };
    } catch {
      return null;
    }
  }
  if (e === 'true') return { kind: 'bool', value: true, display: 'true' };
  if (e === 'false') return { kind: 'bool', value: false, display: 'false' };
  const numM = e.match(
    /^([+-]?(?:\d[\d_]*\.?\d*|\.\d+))(?:_?(?:i8|i16|i32|i64|u8|u16|u32|u64|isize|usize|f32|f64))?$/,
  );
  if (numM) {
    const v = Number(numM[1].replace(/_/g, ''));
    if (Number.isFinite(v)) {
      return { kind: 'number', value: v, display: String(v) };
    }
  }
  return null;
}

/**
 * 解析简单 C++ 字面量（bool / number / string / std::string("...")）
 */
function parseSimpleCppLiteral(expr) {
  if (!expr) return null;
  let e = expr.trim();
  const strWrap = e.match(/^(?:std::)?string(?:_view)?\s*\(\s*("(?:[^"\\]|\\.)*")\s*\)$/);
  if (strWrap) {
    e = strWrap[1];
  }
  if (e === 'true') return { kind: 'bool', value: true, display: 'true' };
  if (e === 'false') return { kind: 'bool', value: false, display: 'false' };
  if (/^"(?:[^"\\]|\\.)*"$/.test(e)) {
    try {
      const s = JSON.parse(e);
      return { kind: 'string', value: s, display: JSON.stringify(s) };
    } catch {
      return null;
    }
  }
  const numM = e.match(/^([+-]?(?:\d+\.?\d*|\.\d+))(?:[fFlLuU]+)?$/);
  if (numM) {
    const v = Number(numM[1]);
    if (Number.isFinite(v)) {
      return { kind: 'number', value: v, display: String(v) };
    }
  }
  return null;
}

function isHexColor(str) {
  return typeof str === 'string' && /^#[0-9a-fA-F]{6}$/.test(str);
}

function literalsEqual(a, b, { caseInsensitiveHex = false } = {}) {
  if (a.kind !== b.kind) return false;
  if (a.kind === 'number') {
    return Math.abs(a.value - b.value) <= 1e-6;
  }
  if (a.kind === 'string') {
    if (caseInsensitiveHex && isHexColor(a.value) && isHexColor(b.value)) {
      return a.value.toLowerCase() === b.value.toLowerCase();
    }
    return a.value === b.value;
  }
  return a.value === b.value;
}

// ── 1. schema.rs 解析器 ──────────────────────────────────────────────────────

function parseSchemaRs(rawSchemaSrc) {
  const clean = maskRustCfgTestBlocks(stripCommentsKeepLines(rawSchemaSrc, 'rust'));
  const lineStarts = buildLineStarts(clean);
  const parseErrors = [];

  // 1a. 提取 PAGES
  const pageIds = new Set();
  const pagesDecl = clean.match(/pub\s+const\s+PAGES\s*:\s*&\[PageDef\]\s*=\s*&\[/);
  if (!pagesDecl) {
    parseErrors.push('未找到 schema.rs::PAGES 常量定义');
  } else {
    const openIdx = pagesDecl.index + pagesDecl[0].length - 1;
    const closeIdx = findMatchingDelimiter(clean, openIdx, '[', ']');
    const pagesBlock = closeIdx !== -1 ? clean.slice(openIdx + 1, closeIdx) : '';
    for (const m of pagesBlock.matchAll(/PageDef\s*\{[\s\S]*?\bid\s*:\s*"([^"]+)"/g)) {
      pageIds.add(m[1]);
    }
  }

  // 1b. 提取 PAGE_TABS
  const pageTabs = new Map(); // page_id -> Set<tab_id>
  const tabsDecl = clean.match(/pub\s+const\s+PAGE_TABS\s*:\s*&\[PageTabDef\]\s*=\s*&\[/);
  if (!tabsDecl) {
    parseErrors.push('未找到 schema.rs::PAGE_TABS 常量定义');
  } else {
    const openIdx = tabsDecl.index + tabsDecl[0].length - 1;
    const closeIdx = findMatchingDelimiter(clean, openIdx, '[', ']');
    const tabsBlock = closeIdx !== -1 ? clean.slice(openIdx + 1, closeIdx) : '';
    for (const m of tabsBlock.matchAll(/PageTabDef\s*\{([^}]+)\}/g)) {
      const pidM = m[1].match(/\bpage_id\s*:\s*"([^"]+)"/);
      const tidM = m[1].match(/\bid\s*:\s*"([^"]+)"/);
      if (pidM && tidM) {
        if (!pageTabs.has(pidM[1])) pageTabs.set(pidM[1], new Set());
        pageTabs.get(pidM[1]).add(tidM[1]);
      }
    }
  }

  // 1b.5 提取全部 const *_CHOICES: &[ChoiceOption] 选项值表（供 Rule S6 枚举契约检验）
  const choiceConsts = new Map(); // CONST_NAME -> string[]
  const choiceDeclRe = /\bconst\s+([A-Z0-9_]+)\s*:\s*&\[ChoiceOption\]\s*=\s*&\[/g;
  let cm;
  while ((cm = choiceDeclRe.exec(clean)) !== null) {
    const cName = cm[1];
    const openB = cm.index + cm[0].length - 1;
    const closeB = findMatchingDelimiter(clean, openB, '[', ']');
    if (closeB === -1) continue;
    const cBlock = clean.slice(openB + 1, closeB);
    const vals = [];
    for (const vm of cBlock.matchAll(/\bvalue\s*:\s*("(?:[^"\\]|\\.)*")/g)) {
      const parsedVal = unquoteStringLiteral(vm[1]);
      if (parsedVal !== null) vals.push(parsedVal);
    }
    choiceConsts.set(cName, vals);
  }

  // 1c. 提取 SETTINGS_SCHEMA 全部 SettingDef（宏与结构体字面量 + 链式 .with_dep/.with_domain_dep）
  const settings = [];
  const schemaDecl = clean.match(/pub\s+const\s+SETTINGS_SCHEMA\s*:\s*&\[SettingDef\]\s*=\s*&\[/);
  if (!schemaDecl) {
    parseErrors.push('未找到 schema.rs::SETTINGS_SCHEMA 常量定义');
    return { pageIds, pageTabs, choiceConsts, settings, parseErrors };
  }
  const openIdx = schemaDecl.index + schemaDecl[0].length - 1;
  const closeIdx = findMatchingDelimiter(clean, openIdx, '[', ']');
  if (closeIdx === -1) {
    parseErrors.push('schema.rs::SETTINGS_SCHEMA 数组括号不闭合');
    return { pageIds, pageTabs, choiceConsts, settings, parseErrors };
  }

  const blockStart = openIdx + 1;
  const block = clean.slice(blockStart, closeIdx);
  const itemRe = /(def_(?:toggle|choice|int|float|text|path|color|hotkey|action))!\s*\(|SettingDef\s*\{/g;
  let m;

  while ((m = itemRe.exec(block)) !== null) {
    const line = lineNumberAt(lineStarts, blockStart + m.index);
    const delimIdx = m.index + m[0].length - 1;
    const parsed = parseBalancedArgs(block, delimIdx);
    if (!parsed) {
      parseErrors.push(`schema.rs:${line} 无法解析 SettingDef 括号块`);
      break;
    }

    let item = null;
    if (m[1]) {
      const macro = m[1];
      const args = parsed.args;
      const id = unquoteStringLiteral(args[0]) ?? '';
      const page_id = unquoteStringLiteral(args[1]) ?? '';
      const tab_id = unquoteStringLiteral(args[2]) ?? '';

      if (macro === 'def_hotkey') {
        item = {
          line,
          form: macro,
          kind: 'HotkeyRow',
          id,
          page_id,
          tab_id,
          domain: 'hotkeys',
          field_path: unquoteStringLiteral(args[6]) ?? '',
          rpc_method: 'hotkey.rebind',
          default_json: '""',
        };
      } else if (macro === 'def_action') {
        item = {
          line,
          form: macro,
          kind: 'ActionRow',
          id,
          page_id,
          tab_id,
          domain: 'action',
          field_path: '',
          rpc_method: '',
          default_json: 'null',
        };
      } else if (macro === 'def_path') {
        item = {
          line,
          form: macro,
          kind: 'PathPicker',
          id,
          page_id,
          tab_id,
          domain: unquoteStringLiteral(args[6]) ?? '',
          field_path: unquoteStringLiteral(args[7]) ?? '',
          rpc_method: unquoteStringLiteral(args[8]) ?? '',
          default_json: '""',
        };
      } else {
        const kindMap = {
          def_toggle: 'Toggle',
          def_choice: 'Choice',
          def_int: 'IntStepper',
          def_float: 'FloatStepper',
          def_text: 'TextInput',
          def_color: 'ColorPicker',
        };
        item = {
          line,
          form: macro,
          kind: kindMap[macro] || macro,
          id,
          page_id,
          tab_id,
          domain: unquoteStringLiteral(args[6]) ?? '',
          field_path: unquoteStringLiteral(args[7]) ?? '',
          rpc_method: unquoteStringLiteral(args[8]) ?? '',
          default_json: unquoteStringLiteral(args[9]) ?? '',
          choicesConst: macro === 'def_choice' ? (args[10] || '').trim() : '',
        };
      }
    } else {
      const fields = {};
      for (const f of parsed.args) {
        const colon = f.indexOf(':');
        if (colon > 0) {
          fields[f.slice(0, colon).trim()] = f.slice(colon + 1).trim();
        }
      }
      const kindM = (fields.kind || '').match(/ControlKind::([A-Za-z0-9_]+)/);
      item = {
        line,
        form: 'SettingDef',
        kind: kindM ? kindM[1] : '',
        id: unquoteStringLiteral(fields.id) ?? '',
        page_id: unquoteStringLiteral(fields.page_id) ?? '',
        tab_id: unquoteStringLiteral(fields.tab_id) ?? '',
        domain: unquoteStringLiteral(fields.domain) ?? '',
        field_path: unquoteStringLiteral(fields.field_path) ?? '',
        rpc_method: unquoteStringLiteral(fields.rpc_method) ?? '',
        default_json: unquoteStringLiteral(fields.default_json) ?? '',
        choicesConst: (fields.choices || '').trim(),
      };
    }

    // 解析紧随其后的链式 .with_dep(...) / .with_domain_dep(...) / .with_lock(...)
    item.deps = [];
    item.domainDeps = [];
    let cursor = parsed.closeIdx + 1;
    while (cursor < block.length) {
      while (cursor < block.length && /\s/.test(block[cursor])) cursor += 1;
      if (block[cursor] !== '.') break;
      const chainM = block.slice(cursor).match(/^\.(with_dep|with_domain_dep|with_lock)\s*\(/);
      if (!chainM) break;
      const method = chainM[1];
      const chainOpenIdx = cursor + chainM[0].length - 1;
      const chainParsed = parseBalancedArgs(block, chainOpenIdx);
      if (!chainParsed) break;
      const chainLine = lineNumberAt(lineStarts, blockStart + cursor);
      if (method === 'with_dep') {
        item.deps.push({
          parentId: unquoteStringLiteral(chainParsed.args[0]) ?? '',
          line: chainLine,
        });
      } else if (method === 'with_domain_dep') {
        item.domainDeps.push({
          domain: unquoteStringLiteral(chainParsed.args[0]) ?? '',
          fieldPath: unquoteStringLiteral(chainParsed.args[1]) ?? '',
          line: chainLine,
        });
      }
      cursor = chainParsed.closeIdx + 1;
    }

    itemRe.lastIndex = cursor;
    settings.push(item);
  }

  return { pageIds, pageTabs, choiceConsts, settings, parseErrors };
}

// ── 2. settings_view 模块::fetch_domain_for_page 解析器 ────────────────────

const SETTINGS_VIEW_SPLIT_FILES = [
  'src/ui_gpui/gpui_host/src/views/settings_view/mod.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/ipc_sync.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/state.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/async_drain.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/row_renderer.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/hotkeys_and_input.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/primitives.rs',
];

function loadSettingsViewSources(repoRoot) {
  const splitParts = [];
  const missingCore = [];
  const coreFiles = [
    'src/ui_gpui/gpui_host/src/views/settings_view/mod.rs',
    'src/ui_gpui/gpui_host/src/views/settings_view/ipc_sync.rs',
    'src/ui_gpui/gpui_host/src/views/settings_view/state.rs',
    'src/ui_gpui/gpui_host/src/views/settings_view/async_drain.rs',
    'src/ui_gpui/gpui_host/src/views/settings_view/row_renderer.rs',
  ];
  const splitDirExists = fs.existsSync(
    path.join(repoRoot, 'src/ui_gpui/gpui_host/src/views/settings_view'),
  );
  if (splitDirExists) {
    for (const rel of SETTINGS_VIEW_SPLIT_FILES) {
      const content = readUtf8Safe(repoRoot, rel);
      if (content !== null) {
        splitParts.push(content);
      } else if (coreFiles.includes(rel)) {
        missingCore.push(rel);
      }
    }
    if (missingCore.length === 0 && splitParts.length > 0) {
      return { ok: true, sources: splitParts, missing: [] };
    }
    return { ok: false, sources: splitParts, missing: missingCore };
  }

  const legacy = readUtf8Safe(repoRoot, 'src/ui_gpui/gpui_host/src/views/settings_view.rs');
  if (legacy !== null) {
    return { ok: true, sources: [legacy], missing: [] };
  }
  return {
    ok: false,
    sources: [],
    missing: ['src/ui_gpui/gpui_host/src/views/settings_view/{mod.rs,ipc_sync.rs,...}'],
  };
}

function parseFetchDomainForPage(rawSettingsViewSources) {
  const rawList = Array.isArray(rawSettingsViewSources)
    ? rawSettingsViewSources
    : [rawSettingsViewSources];
  const clean = rawList
    .map((src) => maskRustCfgTestBlocks(stripCommentsKeepLines(src, 'rust')))
    .join('\n');
  const fnBlock = extractFunctionBody(clean, /\bfn\s+fetch_domain_for_page\s*\(/);
  if (!fnBlock) {
    return { ok: false, pageMap: new Map(), cleanSrc: clean };
  }

  const matchIdx = fnBlock.body.search(/\bmatch\s+page\s*\{/);
  if (matchIdx === -1) {
    return { ok: false, pageMap: new Map(), cleanSrc: clean };
  }
  const matchOpen = fnBlock.body.indexOf('{', matchIdx);
  const matchClose = findMatchingDelimiter(fnBlock.body, matchOpen, '{', '}');
  if (matchClose === -1) {
    return { ok: false, pageMap: new Map(), cleanSrc: clean };
  }

  const armsSrc = fnBlock.body.slice(matchOpen + 1, matchClose);
  const pageMap = new Map(); // page_id -> { cacheKeys: Set<string>, rpcMethods: Set<string> }

  let pos = 0;
  while (pos < armsSrc.length) {
    while (pos < armsSrc.length && /[\s,]/.test(armsSrc[pos])) pos += 1;
    if (pos >= armsSrc.length) break;

    const arrowIdx = armsSrc.indexOf('=>', pos);
    if (arrowIdx === -1) break;
    const pat = armsSrc.slice(pos, arrowIdx).trim();

    let bodyStart = arrowIdx + 2;
    while (bodyStart < armsSrc.length && /\s/.test(armsSrc[bodyStart])) bodyStart += 1;

    let armBody = '';
    let nextPos = armsSrc.length;
    if (armsSrc[bodyStart] === '{') {
      const bodyEnd = findMatchingDelimiter(armsSrc, bodyStart, '{', '}');
      if (bodyEnd === -1) break;
      armBody = armsSrc.slice(bodyStart + 1, bodyEnd);
      nextPos = bodyEnd + 1;
    } else {
      const commaIdx = armsSrc.indexOf(',', bodyStart);
      if (commaIdx === -1) {
        armBody = armsSrc.slice(bodyStart);
        nextPos = armsSrc.length;
      } else {
        armBody = armsSrc.slice(bodyStart, commaIdx);
        nextPos = commaIdx + 1;
      }
    }

    const pages = [];
    for (const pm of pat.matchAll(/"([^"]+)"/g)) {
      pages.push(pm[1]);
    }
    const cacheKeys = new Set();
    const rpcMethods = new Set();
    for (const fm of armBody.matchAll(/\bfetch_rpc_into\s*\(\s*"([^"]+)"\s*,\s*"([^"]+)"/g)) {
      cacheKeys.add(fm[1]);
      rpcMethods.add(fm[2]);
    }

    for (const p of pages) {
      if (!pageMap.has(p)) {
        pageMap.set(p, { cacheKeys: new Set(), rpcMethods: new Set() });
      }
      const entry = pageMap.get(p);
      for (const k of cacheKeys) entry.cacheKeys.add(k);
      for (const r of rpcMethods) entry.rpcMethods.add(r);
    }

    pos = nextPos;
  }

  return { ok: true, pageMap, cleanSrc: clean };
}

// ── 3. Rust ConfigDomainSyncBridge (crates/t3k-config/src/domain_sync.rs) 解析器 ──

function parseConfigDomainSyncBridge(rawBridgeSrc) {
  const clean = stripCommentsKeepLines(rawBridgeSrc, 'rust');
  const prefixToDomain = new Map();
  const bridgeDomains = new Set();
  const ignoredInternalPrefixes = new Set();

  const tableM =
    clean.match(/\bDOMAIN_PREFIX_TABLE[^=]*=\s*&\[([\s\S]*?)\]\s*;/) ||
    clean.match(/\bkDomainPrefixTable\s*=\s*\{\{([\s\S]*?)\}\}\s*;/);
  if (tableM) {
    for (const m of tableM[1].matchAll(/[({]\s*"([^"]+)"\s*,\s*"([^"]+)"\s*[)}]/g)) {
      prefixToDomain.set(m[1], m[2]);
      bridgeDomains.add(m[2]);
    }
  }

  const ignoredFn =
    extractFunctionBody(clean, /\bfn\s+is_ignored_internal_prefix\s*\(/) ||
    extractFunctionBody(clean, /\bisIgnoredInternalPrefix\s*\(/);
  if (ignoredFn) {
    for (const m of ignoredFn.body.matchAll(/"([A-Za-z0-9_]+)"/g)) {
      ignoredInternalPrefixes.add(m[1]);
    }
  }

  return {
    ok: Boolean(tableM) && prefixToDomain.size > 0,
    prefixToDomain,
    bridgeDomains,
    ignoredInternalPrefixes,
  };
}

// ── 4. settings_domain_sync.rs 解析器 ────────────────────────────────────────

function parseSettingsDomainSyncRs(rawSyncSrc) {
  const clean = maskRustCfgTestBlocks(stripCommentsKeepLines(rawSyncSrc, 'rust'));
  const normalizedDomains = new Set();
  const consumedDomains = new Set();
  const fetchDomains = new Set();
  const globalHydrationDomains = new Set();

  const normFn = extractFunctionBody(clean, /\bfn\s+normalize_sync_domain_name\s*\(/);
  if (normFn) {
    for (const m of normFn.body.matchAll(/Some\s*\(\s*"([^"]+)"\s*\)/g)) {
      normalizedDomains.add(m[1]);
    }
  }

  const consFn = extractFunctionBody(clean, /\bfn\s+pages_consuming_sync_domain\s*\(/);
  if (consFn) {
    for (const m of consFn.body.matchAll(/Some\s*\(\s*"([^"]+)"\s*\)/g)) {
      consumedDomains.add(m[1]);
    }
  }

  const fetchFn =
    extractFunctionBody(clean, /\bfn\s+fetch_sync_domain_read_only\s*\(/) ||
    extractFunctionBody(clean, /\bfn\s+invalidate_single_sync_domain\s*\(/);
  if (fetchFn) {
    for (const m of fetchFn.body.matchAll(/"([^"]+)"\s*=>/g)) {
      fetchDomains.add(m[1]);
    }
  }

  const globalHydM = clean.match(
    /\bconst\s+GLOBAL_QUERY_HYDRATION_DOMAINS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\]\s*;/,
  );
  if (globalHydM) {
    for (const m of globalHydM[1].matchAll(/"([^"]+)"/g)) {
      globalHydrationDomains.add(m[1]);
    }
  }

  const ensureFn = extractFunctionBody(
    clean,
    /\bfn\s+ensure_domains_hydrated_for_global_query\s*\(/,
  );
  const ensureFnValid = Boolean(
    ensureFn &&
      ensureFn.body.includes('GLOBAL_QUERY_HYDRATION_DOMAINS') &&
      (ensureFn.body.includes('fetch_sync_domain_read_only') ||
        ensureFn.body.includes('fetch_rpc_into')),
  );

  return {
    ok: Boolean(normFn && consFn && fetchFn),
    normalizedDomains,
    consumedDomains,
    fetchDomains,
    globalHydrationDomains,
    ensureFnValid,
  };
}

// ── 5. 纯 Rust 后端全仓扫描器（RPC 注册 + ConfigStore 前缀 + 简单字面量默认值） ──

function scanCppContracts(repoRoot) {
  const cratesRoot = path.join(repoRoot, 'crates');
  const allRustFiles = walkFilesByExt(cratesRoot, new Set(['.rs']));
  const prodRustFiles = allRustFiles.filter((absPath) => !isTestRustRelPath(toRelPosix(repoRoot, absPath)));

  const registeredRpcs = new Set();
  const configKeyUsages = []; // { rel, line, op, keyPath }
  const literalDefaultsByPath = new Map(); // keyPath -> [{ rel, line, type, lit, exemptReason }]

  const rustRpcConsts = new Map();
  const cleanFiles = [];
  for (const absPath of prodRustFiles) {
    const rel = toRelPosix(repoRoot, absPath);
    const raw = fs.readFileSync(absPath, 'utf8');
    const clean = stripRustCfgTestItems(stripCommentsKeepLines(raw, 'rust'));
    cleanFiles.push({ rel, clean });
    for (const m of clean.matchAll(/\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*&str\s*=\s*"([A-Za-z0-9_.-]+)"\s*;/g)) {
      rustRpcConsts.set(m[1], m[2]);
      if (m[2].includes('.')) {
        registeredRpcs.add(m[2]);
      }
    }
  }

  for (const { clean } of cleanFiles) {
    for (const m of clean.matchAll(/\bregister_host_fn\s*\(\s*"([^"]+)"/g)) {
      registeredRpcs.add(m[1]);
    }
    for (const m of clean.matchAll(/\bregister_domain_get_update\s*\(\s*[^,]+,\s*"([^"]+)"\s*,\s*"([^"]+)"/g)) {
      registeredRpcs.add(m[1]);
      registeredRpcs.add(m[2]);
    }
    for (const m of clean.matchAll(/\bregister_fn\s*\(\s*[^,]+,\s*"([^"]+)"/g)) {
      registeredRpcs.add(m[1]);
    }
    for (const m of clean.matchAll(/\bregister_fn\s*\(\s*[^,]+,\s*([A-Z][A-Z0-9_]*)\b/g)) {
      const resolved = rustRpcConsts.get(m[1]);
      if (resolved) registeredRpcs.add(resolved);
    }
  }

  // 预先按 file::keyPath 索引窄审计白名单
  const fallbackProbeMap = new Map();
  for (const spec of RUST_FALLBACK_PROBE_WHITELIST) {
    const key = `${spec.file}::${spec.keyPath}`;
    if (!fallbackProbeMap.has(key)) fallbackProbeMap.set(key, []);
    fallbackProbeMap.get(key).push(spec);
  }

  const migrationByFile = new Map();
  for (const spec of MIGRATION_PROBE_FUNCTIONS) {
    if (!migrationByFile.has(spec.file)) migrationByFile.set(spec.file, []);
    migrationByFile.get(spec.file).push(spec);
  }

  for (const { rel, clean } of cleanFiles) {
    if (
      !clean.includes('get_or') &&
      !clean.includes('get_value') &&
      !clean.includes('set_value') &&
      !clean.includes('has_key') &&
      !clean.includes('remove_key') &&
      !clean.includes('merge_patch')
    ) {
      continue;
    }
    const lineStarts = buildLineStarts(clean);

    // 收集本文件局部 `&str` 路径常量
    const localKeyConsts = new Map();
    for (const m of clean.matchAll(
      /\b(?:pub(?:\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*&str\s*=\s*"(\/[^"]+)"\s*;/g,
    )) {
      localKeyConsts.set(m[1], m[2]);
    }

    const migrationRanges = [];
    const fileMigSpecs = migrationByFile.get(rel);
    if (fileMigSpecs) {
      for (const spec of fileMigSpecs) {
        const rx = new RegExp(`\\bfn\\s+${spec.fnName}\\s*\\(`);
        const fnBody = extractFunctionBody(clean, rx);
        if (fnBody) {
          migrationRanges.push({
            start: fnBody.startOffset,
            end: fnBody.endOffset,
            spec,
          });
        }
      }
    }

    const callRe = /(?:\.|::)\s*(get_or|get_value|set_value|has_key|remove_key|merge_patch)\s*(?:::<([^>]+)>)?\s*\(/g;
    let m;
    while ((m = callRe.exec(clean)) !== null) {
      const op = m[1];
      const tplType = (m[2] || '').trim() || 'auto';
      const openParen = m.index + m[0].length - 1;
      const parsed = parseBalancedArgs(clean, openParen);
      if (!parsed || parsed.args.length === 0) continue;

      const line = lineNumberAt(lineStarts, m.index);

      if (op === 'merge_patch') {
        if (parsed.args.length >= 2) {
          const notifKey = unquoteStringLiteral(parsed.args[1]);
          if (notifKey && notifKey.startsWith('/')) {
            configKeyUsages.push({ rel, line, op, keyPath: notifKey });
          }
        }
        continue;
      }

      const rawArg0 = parsed.args[0].trim();
      let keyPath = null;
      const litKey = unquoteStringLiteral(rawArg0);
      if (litKey && litKey.startsWith('/')) {
        keyPath = litKey;
      } else if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(rawArg0) && localKeyConsts.has(rawArg0)) {
        keyPath = localKeyConsts.get(rawArg0);
      }

      if (!keyPath || keyPath === '/') continue;

      configKeyUsages.push({ rel, line, op, keyPath });

      if (op === 'get_or' && parsed.args.length >= 2) {
        const lit = parseSimpleRustLiteral(parsed.args[1]);
        if (!lit) continue;

        let exemptReason = null;
        for (const mr of migrationRanges) {
          if (m.index >= mr.start && m.index <= mr.end && mr.spec.paths.has(keyPath)) {
            if (!mr.spec.onlyValue || mr.spec.onlyValue === lit.display) {
              exemptReason = `[migration-probe:${mr.spec.fnName}] ${mr.spec.reason}`;
              break;
            }
          }
        }

        if (!exemptReason) {
          const specs = fallbackProbeMap.get(`${rel}::${keyPath}`);
          if (specs) {
            const hit = specs.find((s) => !s.allowedDisplays || s.allowedDisplays.has(lit.display));
            if (hit) {
              exemptReason = `[rust-probe] ${hit.reason}`;
            }
          }
        }

        if (!literalDefaultsByPath.has(keyPath)) {
          literalDefaultsByPath.set(keyPath, []);
        }
        literalDefaultsByPath.get(keyPath).push({
          rel,
          line,
          type: tplType,
          lit,
          exemptReason,
        });
      }
    }
  }

  return {
    scannedFiles: prodRustFiles.length,
    registeredRpcs,
    configKeyUsages,
    literalDefaultsByPath,
  };
}

// ── 6. GPUI 自定义视图引用扫描器（Rule S5b） ────────────────────────────────

function scanCustomViewReferences(repoRoot) {
  const viewsDir = path.join(repoRoot, 'src', 'ui_gpui', 'gpui_host', 'src', 'views');
  const files = walkFilesByExt(viewsDir, new Set(['.rs']));
  const settingIdRefs = []; // { rel, line, id, kind }
  const domainGetRefs = []; // { rel, line, key }
  const domainWriteKeys = new Set();

  for (const absPath of files) {
    const rel = toRelPosix(repoRoot, absPath);
    const raw = fs.readFileSync(absPath, 'utf8');
    const clean = maskRustCfgTestBlocks(stripCommentsKeepLines(raw, 'rust'));
    const lineStarts = buildLineStarts(clean);

    // 6a. 直接设置 ID 查询/渲染/开关辅助函数调用
    const idCallPatterns = [
      { kind: 'find_setting_by_id', re: /\bfind_setting_by_id\s*\(\s*"([^"]+)"\s*\)/g },
      { kind: 'render_setting_row_by_id', re: /\brender_setting_row_by_id\s*\(\s*"([^"]+)"/g },
      { kind: 'toggle_wm_schema_switch', re: /\btoggle_wm_schema_switch\s*\(\s*"([^"]+)"/g },
      { kind: 'cur_setting_str', re: /\bcur_setting_str\s*\(\s*"([^"]+)"\s*\)/g },
      { kind: 'setting_id_field', re: /\bsetting_id\s*:\s*"([^"]+)"/g },
    ];
    for (const pat of idCallPatterns) {
      for (const m of clean.matchAll(pat.re)) {
        settingIdRefs.push({
          rel,
          line: lineNumberAt(lineStarts, m.index),
          id: m[1],
          kind: pat.kind,
        });
      }
    }

    // 6b. 窗口管理自定义页的批量 Schema 规格数组（appearance_specs / build_rows）
    for (const m of clean.matchAll(/(?:\bappearance_specs\s*:[^=]+=\s*&\[|\bbuild_rows\s*\([^,]+,\s*&\[)/g)) {
      const openBracket = m.index + m[0].length - 1;
      const closeBracket = findMatchingDelimiter(clean, openBracket, '[', ']');
      if (closeBracket === -1) continue;
      const arrSlice = clean.slice(openBracket + 1, closeBracket);
      for (const tm of arrSlice.matchAll(/\(\s*"([^"]+)"\s*,\s*(?:true|false)\s*\)/g)) {
        settingIdRefs.push({
          rel,
          line: lineNumberAt(lineStarts, openBracket + 1 + tm.index),
          id: tm[1],
          kind: 'wm_row_spec',
        });
      }
    }

    // 6c. self.domains.get("...") 读键 vs fetch_rpc_into / domains.insert 写键
    for (const m of clean.matchAll(/\.domains\.get\s*\(\s*"([^"]+)"\s*\)/g)) {
      domainGetRefs.push({
        rel,
        line: lineNumberAt(lineStarts, m.index),
        key: m[1],
      });
    }
    for (const m of clean.matchAll(/\bfetch_rpc_into\s*\(\s*"([^"]+)"/g)) {
      domainWriteKeys.add(m[1]);
    }
    for (const m of clean.matchAll(/\.domains\.insert\s*\(\s*"([^"]+)"/g)) {
      domainWriteKeys.add(m[1]);
    }
  }

  return {
    scannedFiles: files.length,
    settingIdRefs,
    domainGetRefs,
    domainWriteKeys,
  };
}

// ── 6.5. Rule S6 后端枚举白名单 vs GPUI 设置页前端选项全覆盖解析器 ────────────

function extractQuotedStringsFromBlock(block) {
  const out = [];
  for (const m of block.matchAll(/"((?:[^"\\]|\\.)*)"/g)) {
    const val = unquoteStringLiteral(`"${m[1]}"`);
    if (val !== null) out.push(val);
  }
  return out;
}

function extractHandlerBody(cleanSrc, rpcName) {
  const escaped = rpcName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(`register[A-Za-z0-9_]*Handler\\s*\\(\\s*"${escaped}"`);
  const m = re.exec(cleanSrc);
  if (!m) return null;
  const braceStart = cleanSrc.indexOf('{', m.index + m[0].length);
  if (braceStart === -1) return null;
  const braceEnd = findMatchingDelimiter(cleanSrc, braceStart, '{', '}');
  if (braceEnd === -1) return null;
  return {
    body: cleanSrc.slice(braceStart + 1, braceEnd),
    startOffset: braceStart + 1,
    endOffset: braceEnd,
  };
}

/**
 * 从纯 Rust 后端源码自动抽取全部枚举型设置项的合法取值白名单（零手抄、真实解析源码）
 */
function extractBackendEnumContracts(repoRoot) {
  const contracts = []; // { key, source, line, values: Set<string> }
  const seenKeys = new Set();

  const addContract = (key, source, line, values) => {
    const arr = [...new Set(values)].filter((v) => typeof v === 'string' && v.length > 0);
    if (arr.length < 2 || seenKeys.has(key)) return;
    seenKeys.add(key);
    contracts.push({ key, source, line, values: new Set(arr) });
  };

  const readCleanRust = (rel) => {
    const raw = readUtf8Safe(repoRoot, rel);
    return raw ? stripRustCfgTestItems(stripCommentsKeepLines(raw, 'rust')) : null;
  };

  const extractImplBlock = (cleanSrc, typeName) => {
    const rx = new RegExp(`\\bimpl\\s+${typeName}\\s*\\{`);
    const m = rx.exec(cleanSrc);
    if (!m) return null;
    const openB = m.index + m[0].length - 1;
    const closeB = findMatchingDelimiter(cleanSrc, openB, '{', '}');
    if (closeB === -1) return null;
    return {
      body: cleanSrc.slice(openB + 1, closeB),
      startOffset: openB + 1,
    };
  };

  // 提取 match arm 右侧返回字符串 `=> "val"` 或 `"val".to_string()`
  const extractMatchRhsStrings = (body) => {
    const vals = [];
    for (const m of body.matchAll(/=>\s*(?:\{\s*)?(?:Some\s*\(\s*)?("(?:[^"\\]|\\.)*")/g)) {
      const s = unquoteStringLiteral(m[1]);
      if (s !== null) vals.push(s);
    }
    return vals;
  };

  // 1. recording.format & recording.encoderMode (crates/t3k-capture-record/src/encoder_policy.rs)
  const recRel = 'crates/t3k-capture-record/src/encoder_policy.rs';
  const recClean = readCleanRust(recRel);
  if (recClean) {
    const recLines = buildLineStarts(recClean);
    for (const [typeName, key] of [
      ['RecordFormat', 'recording.format'],
      ['RecordEncoderMode', 'recording.encoderMode'],
    ]) {
      const implB = extractImplBlock(recClean, typeName);
      if (!implB) continue;
      const fn = extractFunctionBody(implB.body, /\bfn\s+as_str\s*\(/);
      if (fn) {
        addContract(
          key,
          recRel,
          lineNumberAt(recLines, implB.startOffset + fn.startOffset),
          extractQuotedStringsFromBlock(fn.body),
        );
      }
    }
  }

  // 2. general.trayLeftClickAction & general.trayLeftClickFeature (crates/t3k-tray/src/click_policy.rs)
  const trayRel = 'crates/t3k-tray/src/click_policy.rs';
  const trayClean = readCleanRust(trayRel);
  if (trayClean) {
    const trayLines = buildLineStarts(trayClean);
    for (const [typeName, field] of [
      ['TrayLeftClickAction', 'trayLeftClickAction'],
      ['TrayLeftClickFeature', 'trayLeftClickFeature'],
    ]) {
      const implB = extractImplBlock(trayClean, typeName);
      if (!implB) continue;
      const fn = extractFunctionBody(implB.body, /\bfn\s+parse_or_default\s*\(/);
      if (fn) {
        addContract(
          `general.${field}`,
          trayRel,
          lineNumberAt(trayLines, implB.startOffset + fn.startOffset),
          extractQuotedStringsFromBlock(fn.body),
        );
      }
    }
  }

  // 3. general.seasonalDecorations & general.seasonalMotionMode (crates/t3k-graphics/src/seasonal.rs)
  const seaRel = 'crates/t3k-graphics/src/seasonal.rs';
  const seaClean = readCleanRust(seaRel);
  if (seaClean) {
    const seaLines = buildLineStarts(seaClean);
    const toSnake = (name) => name.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase();
    for (const [enumName, field] of [
      ['SeasonalDecorationsMode', 'seasonalDecorations'],
      ['SeasonalMotionMode', 'seasonalMotionMode'],
    ]) {
      const em = new RegExp(`\\bpub\\s+enum\\s+${enumName}\\s*\\{`).exec(seaClean);
      if (!em) continue;
      const openB = em.index + em[0].length - 1;
      const closeB = findMatchingDelimiter(seaClean, openB, '{', '}');
      if (closeB === -1) continue;
      const block = seaClean.slice(openB + 1, closeB);
      const variants = [...block.matchAll(/(?:^|\n)\s*(?:#\[[^\]]*\]\s*)*([A-Z][A-Za-z0-9]*)\s*,/g)].map(
        (m) => toSnake(m[1]),
      );
      addContract(`general.${field}`, seaRel, lineNumberAt(seaLines, em.index), variants);
    }
  }

  // 4. clipboard.{listDensity, hoverPreviewMode, windowPositionMode} (crates/t3k-clipboard/src/policy.rs)
  const clipRel = 'crates/t3k-clipboard/src/policy.rs';
  const clipClean = readCleanRust(clipRel);
  if (clipClean) {
    const clipLines = buildLineStarts(clipClean);
    for (const [fnName, field] of [
      ['normalize_list_density', 'listDensity'],
      ['normalize_hover_preview_mode', 'hoverPreviewMode'],
      ['normalize_window_position_mode', 'windowPositionMode'],
    ]) {
      const fn = extractFunctionBody(clipClean, new RegExp(`\\bfn\\s+${fnName}\\s*\\(`));
      if (fn) {
        addContract(
          `clipboard.${field}`,
          clipRel,
          lineNumberAt(clipLines, fn.startOffset),
          extractMatchRhsStrings(fn.body),
        );
      }
    }
  }

  // 5. dialog.ribbonPosition (crates/t3k-dialog/src/path_memory.rs)
  const dlgRel = 'crates/t3k-dialog/src/path_memory.rs';
  const dlgClean = readCleanRust(dlgRel);
  if (dlgClean) {
    const dlgLines = buildLineStarts(dlgClean);
    const fn = extractFunctionBody(dlgClean, /\bfn\s+sanitize_ribbon_position\s*\(/);
    if (fn) {
      addContract(
        'dialog.ribbonPosition',
        dlgRel,
        lineNumberAt(dlgLines, fn.startOffset),
        extractQuotedStringsFromBlock(fn.body),
      );
    }
  }

  // 6. keycast.{position, filterMode, keyAnimation} (crates/t3k-keycast/src/{constants.rs,style.rs})
  const kcConstRel = 'crates/t3k-keycast/src/constants.rs';
  const kcConstClean = readCleanRust(kcConstRel);
  if (kcConstClean) {
    const kcConstLines = buildLineStarts(kcConstClean);
    const m = kcConstClean.match(/\bCANONICAL_POSITIONS\s*:[^=]+=\s*\[([\s\S]*?)\]/);
    if (m) {
      addContract(
        'keycast.position',
        kcConstRel,
        lineNumberAt(kcConstLines, m.index),
        extractQuotedStringsFromBlock(m[1]),
      );
    }
  }
  const kcStyleRel = 'crates/t3k-keycast/src/style.rs';
  const kcStyleClean = readCleanRust(kcStyleRel);
  if (kcStyleClean) {
    const kcStyleLines = buildLineStarts(kcStyleClean);
    const fmFn = extractFunctionBody(kcStyleClean, /\bfn\s+is_valid_filter_mode\s*\(/);
    if (fmFn) {
      addContract(
        'keycast.filterMode',
        kcStyleRel,
        lineNumberAt(kcStyleLines, fmFn.startOffset),
        extractQuotedStringsFromBlock(fmFn.body),
      );
    }
    const animFn = extractFunctionBody(kcStyleClean, /\bfn\s+is_valid_key_anim\s*\(/);
    if (animFn) {
      const animVals = extractQuotedStringsFromBlock(animFn.body);
      const animLine = lineNumberAt(kcStyleLines, animFn.startOffset);
      addContract('keycast.firstKeyAnim', kcStyleRel, animLine, animVals);
      addContract('keycast.subsequentKeyAnim', kcStyleRel, animLine, animVals);
    }
  }

  // 7. gesture.{hudPosition, bypassModifier, targetMode, trailColorMode, injectedMousePolicy}
  const gstPolRel = 'crates/t3k-gesture/src/input_policy.rs';
  const gstPolClean = readCleanRust(gstPolRel);
  if (gstPolClean) {
    const gstPolLines = buildLineStarts(gstPolClean);
    for (const [typeName, field] of [
      ['GestureHudPosition', 'hudPosition'],
      ['GestureBypassModifier', 'bypassModifier'],
      ['GestureTargetMode', 'targetMode'],
    ]) {
      const implB = extractImplBlock(gstPolClean, typeName);
      if (!implB) continue;
      const fn = extractFunctionBody(implB.body, /\bfn\s+as_str\s*\(/);
      if (fn) {
        addContract(
          `gesture.${field}`,
          gstPolRel,
          lineNumberAt(gstPolLines, implB.startOffset + fn.startOffset),
          extractQuotedStringsFromBlock(fn.body),
        );
      }
    }
  }
  const gstModRel = 'crates/t3k-gesture/src/module.rs';
  const gstModClean = readCleanRust(gstModRel);
  if (gstModClean) {
    const gstModLines = buildLineStarts(gstModClean);
    const tcM = gstModClean.match(/s\.trail_color_mode\s*=\s*if\s+[^\{]+\{\s*"([^"]+)"\.to_string\(\)\s*\}\s*else\s*\{\s*"([^"]+)"\.to_string\(\)\s*\}/);
    if (tcM) {
      addContract('gesture.trailColorMode', gstModRel, lineNumberAt(gstModLines, tcM.index), [tcM[1], tcM[2]]);
    }
    const injM = gstModClean.match(/s\.injected_mouse_policy\s*=\s*match\s+[^{]+\{([\s\S]*?)\};/);
    if (injM) {
      addContract(
        'gesture.injectedMousePolicy',
        gstModRel,
        lineNumberAt(gstModLines, injM.index),
        extractMatchRhsStrings(injM[1]),
      );
    }
  }

  // 8. ocr.lineBreakMode (crates/t3k-ocr/src/policy/paragraph_merge.rs) & ocr.scriptMode (ocr_models_mgr.rs)
  const ocrLbRel = 'crates/t3k-ocr/src/policy/paragraph_merge.rs';
  const ocrLbClean = readCleanRust(ocrLbRel);
  if (ocrLbClean) {
    const ocrLbLines = buildLineStarts(ocrLbClean);
    const vals = [];
    let firstLine = 1;
    for (const m of ocrLbClean.matchAll(/\bpub\s+const\s+LINE_BREAK_MODE_(?!CONFIG_KEY)[A-Z0-9_]+\s*:\s*&str\s*=\s*"([^"]+)"/g)) {
      if (vals.length === 0) firstLine = lineNumberAt(ocrLbLines, m.index);
      vals.push(m[1]);
    }
    addContract('ocr.lineBreakMode', ocrLbRel, firstLine, vals);
  }
  const ocrScriptRel = 'crates/t3k-app/src/rpc_domains/ocr_models_mgr.rs';
  const ocrScriptClean = readCleanRust(ocrScriptRel);
  if (ocrScriptClean) {
    const ocrScriptLines = buildLineStarts(ocrScriptClean);
    const fn = extractFunctionBody(ocrScriptClean, /\bfn\s+normalize_script_mode\s*\(/);
    if (fn) {
      addContract(
        'ocr.scriptMode',
        ocrScriptRel,
        lineNumberAt(ocrScriptLines, fn.startOffset),
        extractMatchRhsStrings(fn.body),
      );
    }
  }

  // 9. translate.promptPreset (crates/t3k-translate/src/constants.rs)
  const trConstRel = 'crates/t3k-translate/src/constants.rs';
  const trConstClean = readCleanRust(trConstRel);
  if (trConstClean) {
    const trConstLines = buildLineStarts(trConstClean);
    const vals = [];
    let firstLine = 1;
    for (const m of trConstClean.matchAll(/\bpub\s+const\s+PROMPT_PRESET_[A-Z0-9_]+\s*:\s*&str\s*=\s*"([^"]+)"/g)) {
      if (vals.length === 0) firstLine = lineNumberAt(trConstLines, m.index);
      vals.push(m[1]);
    }
    addContract('translate.promptPreset', trConstRel, firstLine, vals);
  }

  // 10. window_manager.snapZones.triggerMode (crates/t3k-window-manager/src/core/config/mod.rs)
  const wkRel = 'crates/t3k-window-manager/src/core/config/mod.rs';
  const wkClean = readCleanRust(wkRel);
  if (wkClean) {
    const wkLines = buildLineStarts(wkClean);
    const implB = extractImplBlock(wkClean, 'SnapTriggerMode');
    if (implB) {
      const fn = extractFunctionBody(implB.body, /\bfn\s+from_str_value\s*\(/);
      if (fn) {
        const vals = extractQuotedStringsFromBlock(fn.body);
        vals.push('shift'); // default arm `_ => SnapTriggerMode::Shift`
        addContract(
          'window_manager.snapZones.triggerMode',
          wkRel,
          lineNumberAt(wkLines, implB.startOffset + fn.startOffset),
          vals,
        );
      }
    }
  }

  return contracts;
}

/**
 * 汇总前端 GPUI 设置页实际露出的枚举选项集合（schema.rs *_CHOICES + 自定义设置页卡片/分段器）
 */
function collectFrontendEnumOptions(repoRoot, schema) {
  const exposedByKey = new Map(); // "domain.field_path" -> { values: Set<string>, source: string }

  const registerExposed = (key, vals, source) => {
    if (!exposedByKey.has(key)) {
      exposedByKey.set(key, { values: new Set(), sources: new Set() });
    }
    const entry = exposedByKey.get(key);
    for (const v of vals) entry.values.add(v);
    entry.sources.add(source);
  };

  // A. schema.rs 驱动的全部 Choice 设置项
  for (const def of schema.settings) {
    if (def.kind !== 'Choice' || !def.domain || !def.field_path) continue;
    const vals = schema.choiceConsts.get(def.choicesConst);
    if (!vals || vals.length === 0) continue;
    const fullKey = `${def.domain}.${def.field_path}`;
    registerExposed(fullKey, vals, `schema.rs:${def.line} (${def.choicesConst})`);
    if (def.domain === 'window_manager' && def.field_path.startsWith('settings.')) {
      const stripped = `window_manager.${def.field_path.slice('settings.'.length)}`;
      registerExposed(stripped, vals, `schema.rs:${def.line} (${def.choicesConst})`);
    }
  }

  // B. 非 Schema 驱动的自定义 GPUI 设置页卡片 / 分段器
  const readCleanRust = (rel) => {
    const raw = readUtf8Safe(repoRoot, rel);
    return raw ? maskRustCfgTestBlocks(stripCommentsKeepLines(raw, 'rust')) : null;
  };

  // B1. general.theme (settings_system/general.rs::theme_cards)
  const genUiRel = 'src/ui_gpui/gpui_host/src/views/settings_system/general.rs';
  const genUi = readCleanRust(genUiRel);
  if (genUi) {
    const decl = genUi.match(/let\s+theme_cards\s*=\s*\[/);
    if (decl) {
      const openB = decl.index + decl[0].length - 1;
      const closeB = findMatchingDelimiter(genUi, openB, '[', ']');
      if (closeB !== -1) {
        const vals = [...genUi.slice(openB + 1, closeB).matchAll(/\(\s*"([^"]+)"\s*,/g)].map(
          (m) => m[1],
        );
        registerExposed('general.theme', vals, genUiRel);
      }
    }
  }

  // B2. general.surfaceMaterial (theme_bridge.rs::MATERIAL_PRESETS)
  const tbRel = 'src/ui_gpui/gpui_host/src/theme_bridge.rs';
  const tbSrc = readCleanRust(tbRel);
  if (tbSrc) {
    const decl = tbSrc.match(/pub\s+const\s+MATERIAL_PRESETS\s*:\s*&\[MaterialSpec\]\s*=\s*&\[/);
    if (decl) {
      const openB = decl.index + decl[0].length - 1;
      const closeB = findMatchingDelimiter(tbSrc, openB, '[', ']');
      if (closeB !== -1) {
        const vals = [...tbSrc.slice(openB + 1, closeB).matchAll(/\bid\s*:\s*"([^"]+)"/g)].map(
          (m) => m[1],
        );
        registerExposed('general.surfaceMaterial', vals, tbRel);
      }
    }
  }

  // B3. general.accentColor (crates/t3k-color/src/accents.rs::ACCENT_PRESETS)
  const accRel = 'crates/t3k-color/src/accents.rs';
  const accSrc = readCleanRust(accRel);
  if (accSrc) {
    const decl = accSrc.match(/pub\s+const\s+ACCENT_PRESETS\s*:\s*&\[AccentSpec\]\s*=\s*&\[/);
    if (decl) {
      const openB = decl.index + decl[0].length - 1;
      const closeB = findMatchingDelimiter(accSrc, openB, '[', ']');
      if (closeB !== -1) {
        const vals = [...accSrc.slice(openB + 1, closeB).matchAll(/\bid\s*:\s*"([^"]+)"/g)].map(
          (m) => m[1],
        );
        registerExposed('general.accentColor', vals, accRel);
      }
    }
  }

  // B4. general.gpuiMemoryPolicy (settings_system/performance.rs)
  const perfRel = 'src/ui_gpui/gpui_host/src/views/settings_system/performance.rs';
  const perfSrc = readCleanRust(perfRel);
  if (perfSrc) {
    const vals = [...perfSrc.matchAll(/"gpuiMemoryPolicy"\s*:\s*"([^"]+)"/g)].map((m) => m[1]);
    registerExposed('general.gpuiMemoryPolicy', vals, perfRel);
  }

  // B5. general.seasonalDecorations & general.seasonalMotionMode
  const seaUiRel = 'src/ui_gpui/gpui_host/src/views/settings_system/seasonal.rs';
  const seaUi = readCleanRust(seaUiRel);
  if (seaUi && seaUi.includes('"seasonalDecorations"')) {
    const m = seaUi.match(/let\s+next_mode\s*=\s*if\s+\*checked\s*\{\s*"([^"]+)"\s*\}\s*else\s*\{\s*"([^"]+)"\s*\}/);
    if (m) registerExposed('general.seasonalDecorations', [m[1], m[2]], seaUiRel);
  }
  const seaDecRel = 'src/ui_gpui/gpui_host/src/views/search/seasonal_decorations.rs';
  const seaDec = readCleanRust(seaDecRel);
  if (seaUi && seaUi.includes('"seasonalMotionMode"') && seaDec) {
    const implM = seaDec.match(/impl\s+SeasonalMotionMode\s*\{/);
    if (implM) {
      const openB = implM.index + implM[0].length - 1;
      const closeB = findMatchingDelimiter(seaDec, openB, '{', '}');
      if (closeB !== -1) {
        const fn = extractFunctionBody(seaDec.slice(openB + 1, closeB), /\bfn\s+as_str\s*\(/);
        if (fn) {
          registerExposed(
            'general.seasonalMotionMode',
            extractQuotedStringsFromBlock(fn.body),
            `${seaUiRel} + ${seaDecRel}`,
          );
        }
      }
    }
  }

  // B6. capture.pinZoomAnchorMode (settings_media/capture_pin_anchor.rs)
  const pinAnchorRel = 'src/ui_gpui/gpui_host/src/views/settings_media/capture_pin_anchor.rs';
  const pinAnchor = readCleanRust(pinAnchorRel);
  if (pinAnchor) {
    const decl = pinAnchor.match(/const\s+PIN_ZOOM_ANCHOR_OPTIONS[\s\S]*?=\s*&\[/);
    if (decl) {
      const openB = decl.index + decl[0].length - 1;
      const closeB = findMatchingDelimiter(pinAnchor, openB, '[', ']');
      if (closeB !== -1) {
        const vals = [...pinAnchor.slice(openB + 1, closeB).matchAll(/\(\s*"([^"]+)"/g)].map(
          (m) => m[1],
        );
        registerExposed('capture.pinZoomAnchorMode', vals, pinAnchorRel);
      }
    }
  }

  // B7. recording.encoderMode (settings_media/capture_recording_studio.rs)
  const recUiRel = 'src/ui_gpui/gpui_host/src/views/settings_media/capture_recording_studio.rs';
  const recUi = readCleanRust(recUiRel);
  if (recUi) {
    const encIdx = recUi.indexOf('"encoderMode": mode_id');
    if (encIdx !== -1) {
      // 从 "encoderMode": mode_id 往前在全文定位最近的 `].into_iter()` 对应数组字面量
      const before = recUi.slice(0, encIdx);
      const iterMatch = [...before.matchAll(/\]\s*\.into_iter\(\)/g)].pop();
      if (iterMatch) {
        const closeB = iterMatch.index;
        let depth = 0;
        let openB = -1;
        for (let i = closeB; i >= 0; i -= 1) {
          if (before[i] === ']') depth += 1;
          else if (before[i] === '[') {
            depth -= 1;
            if (depth === 0) {
              openB = i;
              break;
            }
          }
        }
        if (openB !== -1) {
          const vals = [...before.slice(openB + 1, closeB).matchAll(/\(\s*"([^"]+)"\s*,/g)].map(
            (m) => m[1],
          );
          registerExposed('recording.encoderMode', vals, recUiRel);
        }
      }
    }
  }

  // B8. keycast.position (settings_control/keycast.rs::KEYCAST_NINE_GRID_ROWS)
  const kcUiRel = 'src/ui_gpui/gpui_host/src/views/settings_control/keycast.rs';
  const kcUi = readCleanRust(kcUiRel);
  if (kcUi) {
    const decl = kcUi.match(/const\s+KEYCAST_NINE_GRID_ROWS[\s\S]*?=\s*\[/);
    if (decl) {
      const openB = decl.index + decl[0].length - 1;
      const closeB = findMatchingDelimiter(kcUi, openB, '[', ']');
      if (closeB !== -1) {
        const vals = [...kcUi.slice(openB + 1, closeB).matchAll(/\(\s*"([^"]+)"\s*,/g)].map(
          (m) => m[1],
        );
        registerExposed('keycast.position', vals, kcUiRel);
      }
    }
  }

  // B9. spotlight.doubleCtrlMode (settings_control/spotlight.rs)
  const spUiRel = 'src/ui_gpui/gpui_host/src/views/settings_control/spotlight.rs';
  const spUi = readCleanRust(spUiRel);
  if (spUi) {
    const decl = spUi.match(/let\s+mode_cards[\s\S]*?=\s*\[/);
    if (decl) {
      const openB = decl.index + decl[0].length - 1;
      const closeB = findMatchingDelimiter(spUi, openB, '[', ']');
      if (closeB !== -1) {
        const vals = [...spUi.slice(openB + 1, closeB).matchAll(/\(\s*"([^"]+)"\s*,/g)].map(
          (m) => m[1],
        );
        registerExposed('spotlight.doubleCtrlMode', vals, spUiRel);
      }
    }
  }

  return exposedByKey;
}

// ── 7. 6 重前后端设置契约审计主引擎 ──────────────────────────────────────────

function loadSchemaSources(repoRoot) {
  const schemaDirRel = 'src/ui_shared/settings_model/src/schema';
  const schemaDirAbs = path.join(repoRoot, schemaDirRel);
  if (fs.existsSync(schemaDirAbs) && fs.statSync(schemaDirAbs).isDirectory()) {
    const required = ['mod.rs', 'choices.rs', 'defs.rs'];
    const parts = [];
    const missing = [];
    for (const f of required) {
      const rel = `${schemaDirRel}/${f}`;
      const raw = readUtf8Safe(repoRoot, rel);
      if (raw == null) {
        missing.push(rel);
      } else {
        parts.push(`// === ${rel} ===\n${raw}`);
      }
    }
    if (missing.length > 0) {
      return { ok: false, raw: null, missing };
    }
    return { ok: true, raw: parts.join('\n'), missing: [] };
  }
  const legacyRel = 'src/ui_shared/settings_model/src/schema.rs';
  const legacyRaw = readUtf8Safe(repoRoot, legacyRel);
  if (legacyRaw == null) {
    return { ok: false, raw: null, missing: [`${schemaDirRel}/{mod,choices,defs}.rs`] };
  }
  return { ok: true, raw: legacyRaw, missing: [] };
}

export function runSettingsContractAudit(repoRoot = DEFAULT_REPO_ROOT) {
  const startMs = Date.now();
  const violationsByRule = {
    S1: [],
    S2: [],
    S3: [],
    S4: [],
    S5: [],
    S6: [],
  };

  const schemaRes = loadSchemaSources(repoRoot);
  const schemaRaw = schemaRes.raw;
  const settingsViewRes = loadSettingsViewSources(repoRoot);
  const bridgeRaw = readUtf8Safe(repoRoot, 'crates/t3k-config/src/domain_sync.rs');
  const domainSyncRaw = readUtf8Safe(repoRoot, 'src/ui_gpui/gpui_host/src/views/settings_domain_sync.rs');

  if (!schemaRes.ok) {
    violationsByRule.S1.push(`缺少单一事实源文件: ${schemaRes.missing.join(', ')}`);
  }
  if (!settingsViewRes.ok) {
    violationsByRule.S1.push(
      `缺少设置中心页面拉取文件: ${settingsViewRes.missing.join(', ')}`,
    );
  }
  if (!bridgeRaw) violationsByRule.S2.push('缺少 Rust 脏域同步桥: crates/t3k-config/src/domain_sync.rs');
  if (!domainSyncRaw) violationsByRule.S2.push('缺少 Rust 脏域消费路由: src/ui_gpui/gpui_host/src/views/settings_domain_sync.rs');

  if (!schemaRaw || !settingsViewRes.ok || !bridgeRaw || !domainSyncRaw) {
    const violations = Object.values(violationsByRule).flat();
    return { passed: false, elapsedMs: Date.now() - startMs, stats: {}, violationsByRule, violations };
  }

  const schema = parseSchemaRs(schemaRaw);
  for (const err of schema.parseErrors) {
    violationsByRule.S1.push(`schema.rs 解析失败: ${err}`);
  }
  if (schema.settings.length < 100) {
    violationsByRule.S1.push(
      `Fail-Closed 守卫触发：仅解析出 ${schema.settings.length} 条 SettingDef（预期 >= 100），请检查 schema.rs 语法变更`,
    );
  }

  const pageFetch = parseFetchDomainForPage(settingsViewRes.sources);
  if (!pageFetch.ok || pageFetch.pageMap.size < 10) {
    violationsByRule.S1.push(
      `Fail-Closed 守卫触发：settings_view/ipc_sync.rs::fetch_domain_for_page 解析异常（命中页数=${pageFetch.pageMap.size}）`,
    );
  }

  const bridge = parseConfigDomainSyncBridge(bridgeRaw);
  if (!bridge.ok || bridge.prefixToDomain.size < 20) {
    violationsByRule.S2.push(
      `Fail-Closed 守卫触发：ConfigDomainSyncBridge.cpp::kDomainPrefixTable 解析异常（映射数=${bridge.prefixToDomain.size}）`,
    );
  }

  const domainSync = parseSettingsDomainSyncRs(domainSyncRaw);
  if (!domainSync.ok || domainSync.normalizedDomains.size < 20) {
    violationsByRule.S2.push(
      `Fail-Closed 守卫触发：settings_domain_sync.rs 同步域路由解析异常（归一化域数=${domainSync.normalizedDomains.size}）`,
    );
  }

  const cpp = scanCppContracts(repoRoot);
  if (cpp.scannedFiles <= 500) {
    violationsByRule.S1.push(
      `Fail-Closed 守卫触发：crates/ 扫描生产 .rs 文件数异常偏低（${cpp.scannedFiles} <= 500）`,
    );
  }
  if (cpp.registeredRpcs.size < 50) {
    violationsByRule.S1.push(
      `Fail-Closed 守卫触发：crates/ 扫描到的注册 RPC 数量异常偏低（${cpp.registeredRpcs.size} < 50）`,
    );
  }

  const views = scanCustomViewReferences(repoRoot);
  if (views.scannedFiles === 0) {
    violationsByRule.S5.push(
      'Fail-Closed 守卫触发：GPUI views/ 扫描文件数为 0，请检查路径与目录配置',
    );
  }

  // ── Rule S1: Schema -> Page Fetch & RPC 注册闭环 ──────────────────────────
  const seenIds = new Map();
  const checkedGetRpcs = new Set();
  for (const def of schema.settings) {
    if (!def.id) {
      violationsByRule.S1.push(`schema.rs:${def.line} 存在空 SettingDef.id`);
      continue;
    }
    if (seenIds.has(def.id)) {
      violationsByRule.S1.push(
        `schema.rs:${def.line} 存在重复设置 ID "${def.id}"（首次定义于第 ${seenIds.get(def.id)} 行）`,
      );
    } else {
      seenIds.set(def.id, def.line);
    }

    if (def.domain === 'action') continue;

    // S1a: 验证所属 page_id 在 fetch_domain_for_page 中拉取了对应 domain（autoStart.set 除外）
    if (def.rpc_method !== 'autoStart.set') {
      const fetched = pageFetch.pageMap.get(def.page_id);
      const hasDomain =
        def.domain === 'hotkeys'
          ? Boolean(fetched && (fetched.cacheKeys.has('_hotkeys') || fetched.cacheKeys.has('hotkeys')))
          : Boolean(fetched && fetched.cacheKeys.has(def.domain));
      if (!hasDomain) {
        violationsByRule.S1.push(
          `schema.rs:${def.line} (${def.id}) 所属页面 "${def.page_id}" 未在 settings_view.rs::fetch_domain_for_page 中拉取域 "${def.domain}"`,
        );
      }
    }

    // S1b: 验证写回 rpc_method 在 C++ src/ 中存在真实 register*Handler(...) 注册
    if (!def.rpc_method) {
      violationsByRule.S1.push(`schema.rs:${def.line} (${def.id}) 缺少写回 rpc_method 声明`);
    } else if (!cpp.registeredRpcs.has(def.rpc_method)) {
      violationsByRule.S1.push(
        `schema.rs:${def.line} (${def.id}) 的写回 RPC "${def.rpc_method}" 未在 src/ 中找到 register*Handler 注册`,
      );
    }
  }

  // S1c: 同时验证 fetch_domain_for_page 拉取的只读 RPC 均存在真实 register*Handler 注册
  for (const [pageId, info] of pageFetch.pageMap.entries()) {
    for (const rpc of info.rpcMethods) {
      if (checkedGetRpcs.has(rpc)) continue;
      checkedGetRpcs.add(rpc);
      if (!cpp.registeredRpcs.has(rpc)) {
        violationsByRule.S1.push(
          `settings_view.rs::fetch_domain_for_page("${pageId}") 调用的拉取 RPC "${rpc}" 未在 src/ 中找到 register*Handler 注册`,
        );
      }
    }
  }

  // ── Rule S2: Schema 双向同步域闭环 ────────────────────────────────────────
  const schemaDomains = new Set(
    schema.settings.map((s) => s.domain).filter((d) => d && d !== 'action'),
  );
  for (const d of [...schemaDomains].sort()) {
    if (!bridge.bridgeDomains.has(d)) {
      violationsByRule.S2.push(
        `schema.rs 配置域 "${d}" 未注册于 src/core/config/ConfigDomainSyncBridge.cpp::kDomainPrefixTable`,
      );
    }
    if (!domainSync.normalizedDomains.has(d)) {
      violationsByRule.S2.push(
        `schema.rs 配置域 "${d}" 未注册于 src/ui_gpui/gpui_host/src/views/settings_domain_sync.rs::normalize_sync_domain_name`,
      );
    }
    if (!domainSync.consumedDomains.has(d)) {
      violationsByRule.S2.push(
        `schema.rs 配置域 "${d}" 未注册于 src/ui_gpui/gpui_host/src/views/settings_domain_sync.rs::pages_consuming_sync_domain`,
      );
    }
    if (!domainSync.fetchDomains.has(d)) {
      violationsByRule.S2.push(
        `schema.rs 配置域 "${d}" 未注册于 src/ui_gpui/gpui_host/src/views/settings_domain_sync.rs 只读刷新路由`,
      );
    }
    if (d !== 'hotkeys' && !domainSync.globalHydrationDomains.has(d)) {
      violationsByRule.S2.push(
        `schema.rs 配置域 "${d}" 未纳入 settings_domain_sync.rs::GLOBAL_QUERY_HYDRATION_DOMAINS（全局搜索/已修改筛选将显示假默认值）`,
      );
    }
  }
  for (const cppDom of [...bridge.bridgeDomains].sort()) {
    if (!domainSync.normalizedDomains.has(cppDom)) {
      violationsByRule.S2.push(
        `ConfigDomainSyncBridge.cpp 推送的脏域 "${cppDom}" 未被 settings_domain_sync.rs::normalize_sync_domain_name 识别`,
      );
    }
  }

  // ── Rule S3: C++ 配置前缀 -> 脏域桥零漏网 ─────────────────────────────────
  const unmappedPrefixes = new Map(); // prefix -> [{ rel, line, op, keyPath }]
  const mappedPrefixesSeen = new Set();
  let transientKeysSkipped = 0;

  for (const u of cpp.configKeyUsages) {
    if (TRANSIENT_OR_INTERNAL_KEY_PATTERNS.some((p) => p.pattern.test(u.keyPath))) {
      transientKeysSkipped += 1;
      continue;
    }
    const seg = u.keyPath.replace(/^\/+/, '').split('/')[0];
    if (!seg || seg === '*') continue;
    if (bridge.ignoredInternalPrefixes.has(seg)) continue;

    if (bridge.prefixToDomain.has(seg)) {
      mappedPrefixesSeen.add(seg);
      continue;
    }

    if (!unmappedPrefixes.has(seg)) unmappedPrefixes.set(seg, []);
    unmappedPrefixes.get(seg).push(u);
  }

  for (const [seg, usages] of [...unmappedPrefixes.entries()].sort()) {
    const sample = usages
      .slice(0, 4)
      .map((u) => `${u.rel}:${u.line} (${u.op} "${u.keyPath}")`)
      .join(', ');
    const more = usages.length > 4 ? ` 等共 ${usages.length} 处` : '';
    violationsByRule.S3.push(
      `Rust 业务配置根前缀 "/${seg}/..." 未映射到 crates/t3k-config/src/domain_sync.rs: ${sample}${more}`,
    );
  }
  if (mappedPrefixesSeen.size < 20) {
    violationsByRule.S3.push(
      `Fail-Closed 守卫触发：crates/ ConfigStore 实际命中映射前缀数异常偏低（${mappedPrefixesSeen.size} < 20），请检查 S3 扫描器`,
    );
  }

  // ── Rule S4: 前后端简单默认值一致性与同路径零分裂 ─────────────────────────
  const effectiveCppDefaults = new Map(); // keyPath -> [{ rel, line, type, lit }]
  let exemptProbesCount = 0;

  for (const [keyPath, entries] of [...cpp.literalDefaultsByPath.entries()].sort()) {
    const nonExempt = [];
    for (const e of entries) {
      if (e.exemptReason) {
        exemptProbesCount += 1;
      } else {
        nonExempt.push(e);
      }
    }
    if (nonExempt.length === 0) continue;
    effectiveCppDefaults.set(keyPath, nonExempt);

    // S4a: 同一 C++ 路径下多点读取简单字面量默认值必须一致
    const first = nonExempt[0];
    const hasConflict = nonExempt.some(
      (e) => !literalsEqual(first.lit, e.lit, { caseInsensitiveHex: true }),
    );
    if (hasConflict) {
      const detail = nonExempt
        .map((e) => `${e.rel}:${e.line} <${e.type}>=${e.lit.display}`)
        .join(' vs ');
      violationsByRule.S4.push(`[S4a 同路径默认值分裂] ${keyPath}: ${detail}`);
    }
  }

  // S4b: schema.rs default_json 与对应 C++ 路径字面量默认值一致性校验
  let schemaCppMatchedCount = 0;
  for (const def of schema.settings) {
    if (
      def.domain === 'action' ||
      def.domain === 'hotkeys' ||
      def.kind === 'PathPicker' ||
      def.kind === 'ActionRow' ||
      def.kind === 'HotkeyRow'
    ) {
      continue;
    }

    let parsedSchemaDefault;
    try {
      parsedSchemaDefault = JSON.parse(def.default_json);
    } catch {
      violationsByRule.S4.push(
        `[S4b 非法 default_json] schema.rs:${def.line} (${def.id}) default_json 无法解析为 JSON: ${def.default_json}`,
      );
      continue;
    }

    let schemaLit = null;
    if (typeof parsedSchemaDefault === 'boolean') {
      schemaLit = { kind: 'bool', value: parsedSchemaDefault, display: String(parsedSchemaDefault) };
    } else if (typeof parsedSchemaDefault === 'number') {
      schemaLit = { kind: 'number', value: parsedSchemaDefault, display: String(parsedSchemaDefault) };
    } else if (typeof parsedSchemaDefault === 'string') {
      schemaLit = { kind: 'string', value: parsedSchemaDefault, display: JSON.stringify(parsedSchemaDefault) };
    }
    if (!schemaLit) continue;

    const prefixes = DOMAIN_TO_CPP_PREFIXES[def.domain] || [def.domain];
    let fp = def.field_path;
    if (def.domain === 'window_manager' && fp.startsWith('settings.')) {
      fp = fp.slice('settings.'.length);
    }
    const segPath = fp.replace(/\./g, '/');

    let matchedAny = false;
    for (const pfx of prefixes) {
      const candPath = `/${pfx}/${segPath}`;
      const cppEntries = effectiveCppDefaults.get(candPath);
      if (!cppEntries || cppEntries.length === 0) continue;
      matchedAny = true;

      for (const ce of cppEntries) {
        if (!literalsEqual(schemaLit, ce.lit, { caseInsensitiveHex: true })) {
          violationsByRule.S4.push(
            `[S4b 前后端默认值漂移] schema.rs:${def.line} (${def.id}, default=${schemaLit.display}) != C++ ${ce.rel}:${ce.line} (${candPath}, default=${ce.lit.display})`,
          );
        }
      }
    }
    if (matchedAny) schemaCppMatchedCount += 1;
  }
  if (schemaCppMatchedCount < 10) {
    violationsByRule.S4.push(
      `Fail-Closed 守卫触发：schema.rs 与 crates/ ConfigStore 默认值直验命中数异常偏低（${schemaCppMatchedCount} < 10），请检查 S4 扫描器`,
    );
  }

  // ── Rule S5: Schema 依赖图完整 + 自定义页无悬空键 + 全局搜索水合防回退 ───
  const parentEdge = new Map();
  let depEdgeCount = 0;

  for (const def of schema.settings) {
    // S5a: page_id / tab_id 合法性
    if (!schema.pageIds.has(def.page_id)) {
      violationsByRule.S5.push(
        `[S5a 悬空页面引用] schema.rs:${def.line} (${def.id}) 引用了不存在的 page_id "${def.page_id}"`,
      );
    }
    if (def.tab_id) {
      const tabs = schema.pageTabs.get(def.page_id);
      if (!tabs || !tabs.has(def.tab_id)) {
        violationsByRule.S5.push(
          `[S5a 悬空页签引用] schema.rs:${def.line} (${def.id}) 引用了 "${def.page_id}" 下不存在的 tab_id "${def.tab_id}"`,
        );
      }
    }

    // S5a: .with_dep("target_id", ...) 存在性与无环检验
    for (const dep of def.deps) {
      depEdgeCount += 1;
      if (!dep.parentId || !seenIds.has(dep.parentId)) {
        violationsByRule.S5.push(
          `[S5a 悬空依赖目标] schema.rs:${dep.line} (${def.id}) .with_dep("${dep.parentId}") 指向不存在的设置 ID`,
        );
      } else if (dep.parentId === def.id) {
        violationsByRule.S5.push(
          `[S5a 自循环依赖] schema.rs:${dep.line} (${def.id}) .with_dep 指向自身`,
        );
      } else {
        parentEdge.set(def.id, dep.parentId);
      }
    }

    // S5a: .with_domain_dep("domain", "field_path", ...) 域存在性检验
    for (const ddep of def.domainDeps) {
      depEdgeCount += 1;
      if (!ddep.domain || !domainSync.normalizedDomains.has(ddep.domain)) {
        violationsByRule.S5.push(
          `[S5a 悬空域依赖] schema.rs:${ddep.line} (${def.id}) .with_domain_dep("${ddep.domain}", "${ddep.fieldPath}") 引用了未注册同步域`,
        );
      }
      if (!ddep.fieldPath) {
        violationsByRule.S5.push(
          `[S5a 空域字段路径] schema.rs:${ddep.line} (${def.id}) .with_domain_dep 缺少 field_path`,
        );
      }
    }
  }

  // 检测 .with_dep 依赖环路
  for (const startId of parentEdge.keys()) {
    const visited = new Set([startId]);
    let cur = parentEdge.get(startId);
    while (cur) {
      if (visited.has(cur)) {
        violationsByRule.S5.push(`[S5a 依赖环路] SETTINGS_SCHEMA 依赖链存在环路: ${[...visited, cur].join(' -> ')}`);
        break;
      }
      visited.add(cur);
      cur = parentEdge.get(cur);
    }
  }

  // S5b: 自定义页无悬空设置 ID 与域缓存键
  for (const ref of views.settingIdRefs) {
    if (!seenIds.has(ref.id)) {
      violationsByRule.S5.push(
        `[S5b 自定义页悬空设置 ID] ${ref.rel}:${ref.line} (${ref.kind}) 引用了 schema.rs 中不存在的 ID "${ref.id}"`,
      );
    }
  }
  for (const ref of views.domainGetRefs) {
    if (!views.domainWriteKeys.has(ref.key)) {
      violationsByRule.S5.push(
        `[S5b 自定义页悬空域键] ${ref.rel}:${ref.line} self.domains.get("${ref.key}") 在视图层无对应 fetch_rpc_into 或 domains.insert 写入源`,
      );
    }
  }

  // S5c: settings_view.rs 全局搜索/已修改筛选按需域水合防回退
  const renderFn = extractFunctionBody(pageFetch.cleanSrc, /\bfn\s+render\s*\(/);
  const hasRenderHydration = Boolean(
    renderFn &&
      /\bensure_domains_hydrated_for_global_query\s*\([^)]*modified_only[^)]*\)/.test(renderFn.body),
  );
  if (!hasRenderHydration) {
    violationsByRule.S5.push(
      '[S5c 全局搜索域水合缺失] settings_view.rs::render 未调用 ensure_domains_hydrated_for_global_query(..., self.modified_only, cx)（会导致搜索未访问页设置时显示假默认值）',
    );
  }
  const reopenFn = extractFunctionBody(
    pageFetch.cleanSrc,
    /\bfn\s+refresh_current_page_on_reopen\s*\(/,
  );
  if (
    !reopenFn ||
    !reopenFn.body.includes('clear_domain_hydration_flags') ||
    !reopenFn.body.includes('ensure_domains_hydrated_for_global_query')
  ) {
    violationsByRule.S5.push(
      '[S5c 重开窗域水合缺失] settings_view.rs::refresh_current_page_on_reopen 必须重置水合标记并按需补拉全局搜索/已修改域',
    );
  }
  const reloadFn = extractFunctionBody(
    pageFetch.cleanSrc,
    /\bfn\s+reload_all_domains_for_config_changed\s*\(/,
  );
  if (
    !reloadFn ||
    !reloadFn.body.includes('clear_domain_hydration_flags') ||
    !reloadFn.body.includes('ensure_domains_hydrated_for_global_query')
  ) {
    violationsByRule.S5.push(
      '[S5c 重载域水合缺失] settings_view.rs::reload_all_domains_for_config_changed 必须重置水合标记并按需补拉全局搜索/已修改域',
    );
  }
  if (!domainSync.ensureFnValid) {
    violationsByRule.S5.push(
      '[S5c 全局水合实现缺失] settings_domain_sync.rs 缺少基于 GLOBAL_QUERY_HYDRATION_DOMAINS 的 ensure_domains_hydrated_for_global_query 只读水合实现',
    );
  }

  // ── Rule S6: 后端枚举白名单 vs GPUI 设置页前端可选项全覆盖契约 ─────────────
  const backendEnums = extractBackendEnumContracts(repoRoot);
  const frontendEnums = collectFrontendEnumOptions(repoRoot, schema);
  let enumContractsVerified = 0;
  let enumValuesVerified = 0;

  if (backendEnums.length < 10 || frontendEnums.size < 35) {
    violationsByRule.S6.push(
      `Fail-Closed 守卫触发：枚举契约覆盖不足（backend=${backendEnums.length} < 10, frontend=${frontendEnums.size} < 35），请检查 Rule S6 解析器`,
    );
  }

  for (const contract of backendEnums) {
    if (Object.prototype.hasOwnProperty.call(ENUM_CONTRACT_NON_SETTINGS_PAGE_FIELDS, contract.key)) {
      continue;
    }
    const exposed = frontendEnums.get(contract.key);
    if (!exposed || exposed.values.size === 0) {
      violationsByRule.S6.push(
        `[S6 前端设置页未露出枚举项] ${contract.key} (${contract.source}:${contract.line}, 后端白名单=[${[...contract.values].join(', ')}]) 在 schema.rs 或 GPUI 设置页未找到对应选项控件`,
      );
      continue;
    }
    enumContractsVerified += 1;
    const allowedAliasSpec = ENUM_CONTRACT_ALLOWED_BACKEND_ALIASES[contract.key];
    const allowedAliases = allowedAliasSpec ? allowedAliasSpec.values : null;

    const missingInUi = [];
    for (const val of contract.values) {
      if (allowedAliases && allowedAliases.has(val)) continue;
      enumValuesVerified += 1;
      if (!exposed.values.has(val)) {
        missingInUi.push(val);
      }
    }
    if (missingInUi.length > 0) {
      violationsByRule.S6.push(
        `[S6 设置页遗漏后端合法枚举档位] ${contract.key} 后端 (${contract.source}:${contract.line}) 支持 [${missingInUi.join(', ')}]，` +
          `但 GPUI 设置页 (${[...exposed.sources].join(', ')}) 仅露出 [${[...exposed.values].join(', ')}]`,
      );
    }
  }
  if (enumContractsVerified < 10) {
    violationsByRule.S6.push(
      `Fail-Closed 守卫触发：Rule S6 实际校验通过枚举契约数不足（${enumContractsVerified} < 10）`,
    );
  }

  const violations = [
    ...violationsByRule.S1.map((m) => `[Rule-S1] ${m}`),
    ...violationsByRule.S2.map((m) => `[Rule-S2] ${m}`),
    ...violationsByRule.S3.map((m) => `[Rule-S3] ${m}`),
    ...violationsByRule.S4.map((m) => `[Rule-S4] ${m}`),
    ...violationsByRule.S5.map((m) => `[Rule-S5] ${m}`),
    ...violationsByRule.S6.map((m) => `[Rule-S6] ${m}`),
  ];

  const stats = {
    schemaSettings: schema.settings.length,
    schemaDomains: schemaDomains.size,
    pageFetchPages: pageFetch.pageMap.size,
    registeredRpcs: cpp.registeredRpcs.size,
    bridgePrefixes: bridge.prefixToDomain.size,
    bridgeDomains: bridge.bridgeDomains.size,
    cppMappedPrefixesSeen: mappedPrefixesSeen.size,
    transientKeysSkipped,
    cppLiteralPaths: effectiveCppDefaults.size,
    schemaCppMatchedCount,
    exemptProbesCount,
    depEdgeCount,
    customSettingRefs: views.settingIdRefs.length,
    customDomainRefs: views.domainGetRefs.length,
    enumContractsExtracted: backendEnums.length,
    enumContractsVerified,
    enumValuesVerified,
    cppFilesScanned: cpp.scannedFiles,
    viewFilesScanned: views.scannedFiles,
  };

  return {
    passed: violations.length === 0,
    elapsedMs: Date.now() - startMs,
    stats,
    violationsByRule,
    violations,
  };
}

function parseRootArg(argv) {
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--root' && argv[i + 1]) {
      return path.resolve(argv[i + 1]);
    }
  }
  return DEFAULT_REPO_ROOT;
}

function main() {
  const repoRoot = parseRootArg(process.argv.slice(2));
  const res = runSettingsContractAudit(repoRoot);

  if (!res.passed) {
    const counts = ['S1', 'S2', 'S3', 'S4', 'S5', 'S6']
      .map((r) => `${r}=${res.violationsByRule[r].length}`)
      .join(', ');
    console.error(
      `[ERROR] 前后端设置契约静态门禁未通过: 共检出 ${res.violations.length} 项违规 (${counts}, ${res.elapsedMs}ms):`,
    );
    for (const v of res.violations) {
      console.error(`  - ${v}`);
    }
    console.log(
      `[INFO] 扫描摘要: Schema=${res.stats.schemaSettings ?? 0} 项/${res.stats.schemaDomains ?? 0} 域, ` +
        `Rust RPC=${res.stats.registeredRpcs ?? 0}, 同步桥前缀=${res.stats.bridgePrefixes ?? 0}, ` +
        `Rust 字面量路径=${res.stats.cppLiteralPaths ?? 0} (Schema 对齐校验=${res.stats.schemaCppMatchedCount ?? 0}, 审计探针豁免=${res.stats.exemptProbesCount ?? 0}), ` +
        `依赖边=${res.stats.depEdgeCount ?? 0}, 自定义页设置引用=${res.stats.customSettingRefs ?? 0}, ` +
        `枚举全端覆盖=${res.stats.enumContractsVerified ?? 0} 项/${res.stats.enumValuesVerified ?? 0} 档位`,
    );
    process.exit(1);
  }

  console.log(
    `[OK] 前后端设置契约 6 重门禁全部通过 ` +
      `(Schema=${res.stats.schemaSettings} 项/${res.stats.schemaDomains} 域, ` +
      `PageFetch=${res.stats.pageFetchPages} 页, Rust RPC=${res.stats.registeredRpcs}, ` +
      `同步桥=${res.stats.bridgePrefixes} 前缀/${res.stats.bridgeDomains} 域, ` +
      `Rust 默认值路径=${res.stats.cppLiteralPaths}/前后端直验=${res.stats.schemaCppMatchedCount}, ` +
      `依赖边=${res.stats.depEdgeCount}, 自定义页引用=${res.stats.customSettingRefs} ID/${res.stats.customDomainRefs} 域键, ` +
      `枚举全端覆盖=${res.stats.enumContractsVerified} 项/${res.stats.enumValuesVerified} 档位, ` +
      `${res.elapsedMs}ms)`,
  );
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
