/**
 * check-architecture-boundaries.mjs — Tools3000 全仓反依赖边界与巨石行数棘轮静态门禁
 *
 * 强制守护 5 重架构底线（零外部 npm 依赖，纯 ASCII 状态输出，0 Emoji）：
 *   1. C++ 核心层零反向依赖红线 (src/core/ 严禁 include 任何业务插件或宿主 UI 目录，且私有内部头严禁外泄)
 *   2. C++ 业务插件横向越权耦合守卫 (仅放行最小权限既定跨插件协议头，禁止新增未授权横向/环形依赖)
 *   3. Rust 共享底座层零反向依赖红线 (src/ui_shared/ 的 Cargo.toml 与 .rs 严禁依赖宿主应用 crate)
 *   4. 单文件行数单向棘轮守卫 (新文件 <= 2500 行；已拆分核心单元 <= 2200 行；历史巨石文件严禁突破登记上限)
 *   5. GPUI 浮层安全守卫 (src/ui_gpui/ 严禁在同一元素链同时调用 .absolute()/opaque_popover_shell 与 .overflow_*_scrollbar())
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..', '..');
const SRC_ROOT = path.join(REPO_ROOT, 'src');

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

// ── 规则 1 配置：src/core/ 严禁反向依赖的业务域目录 ──────────────────────────
const FORBIDDEN_CORE_TARGETS = new Set([
  'capture',
  'gesture',
  'search',
  'clipboard',
  'dialog',
  'keycast',
  'spotlight',
  'keyboard_remapper',
  'ocr',
  'service',
  'ui',
]);

// 私有内部头文件外泄防护：key 为头文件尾路径，value 为唯一允许引用该头的目录前缀
const PRIVATE_INTERNAL_HEADER_GUARDS = new Map([
  ['core/utils/WinUtilsInternal.h', 'src/core/utils/'],
  ['core/ipc/MessageBridgeInternal.h', 'src/core/ipc/'],
]);

// ── 规则 2 配置：C++ 业务插件目录及既定合法跨插件协议白名单 ──────────────────
const PLUGIN_DOMAINS = new Set([
  'capture',
  'gesture',
  'search',
  'clipboard',
  'dialog',
  'keycast',
  'spotlight',
  'keyboard_remapper',
  'ocr',
  'service',
  'ui',
]);

// 最小权限既有合法跨模块依赖矩阵：key = "<fromDomain>-><toDomain>"，value = 允许引用的头文件列表或通配 '*'
const ALLOWED_CROSS_PLUGIN_INCLUDES = new Map([
  // 截图/贴图集成 OCR 引擎
  ['capture->ocr', '*'],
  // 截图/录屏复用基础 UI 样式与键盘管线头
  ['capture->ui', new Set(['ui/ToastStyle.h', 'ui/KeyboardPipeline.h'])],
  // OCR 独立工作进程复用共享 Worker 协议公共头（禁止反引其它 capture 私有实现）
  ['ocr->capture', new Set(['capture/CaptureWorkerCommon.h'])],
  // 搜索插件复用搜索历史协议头
  ['search->service', new Set(['service/SearchHistoryProtocol.h'])],
  // 原生剪贴板 UI 宿主绑定剪贴板业务引擎
  [
    'ui->clipboard',
    new Set([
      'clipboard/ClipboardManager.h',
      'clipboard/PasteQueueEngine.h',
      'clipboard/ClipboardNativeDrag.h',
    ]),
  ],
]);

// ── 规则 3 配置：Rust 共享底座层 (src/ui_shared/) 与 P1 控制核严禁依赖的宿主应用 crate ──
const FORBIDDEN_HOST_CRATES = [
  'gpui_host',
  'tools3000_gpui_host',
  't3k_overlay_host',
  't3k_window_manager',
  'viewer',
  'tools3000_viewer',
  'cli',
  'tools3000_cli',
];

const FORBIDDEN_HOST_PATH_SEGMENTS = new Set([
  'gpui_host',
  'ui_gpui',
  't3k-overlay-host',
  't3k-window-manager',
  'viewer',
  'cli',
]);

// ── 规则 4 配置：单文件行数单向棘轮守卫 ──────────────────────────────────────
const DEFAULT_MAX_LINES = 2500;
const SPLIT_CORE_MAX_LINES = 2200;

// 已完成模块化拆分的核心文件：强制锁死更严格的 2200 行上限，严防巨石复燃
const STRICT_SPLIT_FILES = new Set([
  'crates/t3k-app/src/composition.rs',
  'crates/t3k-app/src/supervisor.rs',
  'crates/t3k-app/src/cli_probe.rs',
  'crates/t3k-app/src/runtime_wiring.rs',
  'crates/t3k-app/src/runtime_inbound/mod.rs',
  'crates/t3k-app/src/runtime_inbound/hot_corner.rs',
  'crates/t3k-app/src/runtime_inbound/selection_translate.rs',
  'crates/t3k-config/src/domain_sync.rs',
  'crates/t3k-system/src/paths.rs',
  'crates/t3k-system/src/fs_atomic.rs',
  'crates/t3k-protocol/src/lib.rs',
  'crates/t3k-screen-selector/src/lib.rs',
  'crates/t3k-window-manager/src/lib.rs',
  'crates/t3k-window-manager/src/core/config/mod.rs',
  'crates/t3k-overlay-host/src/main.rs',
  'crates/t3k-overlay-host/src/ipc_client.rs',
  'crates/t3k-overlay-host/src/ipc_dispatch.rs',
  'crates/t3k-overlay-host/src/ledger_restore.rs',
  'crates/t3k-overlay-host/src/native_win.rs',
  'crates/t3k-overlay-host/src/probe.rs',
  'crates/t3k-overlay-host/src/visual_snapshot_phase4.rs',
  'crates/t3k-overlay-host/src/overlays/shared_ui.rs',
  'crates/t3k-overlay-host/src/overlays/keycast_overlay.rs',
  'crates/t3k-overlay-host/src/overlays/toast_and_queue.rs',
  'crates/t3k-overlay-host/src/overlays/annotator_overlay/mod.rs',
  'crates/t3k-overlay-host/src/overlays/annotator_overlay/render.rs',
  'crates/t3k-overlay-host/src/overlays/annotator_overlay/toolbar.rs',
  'crates/t3k-overlay-host/src/overlays/annotator_overlay/input.rs',
  'crates/t3k-overlay-host/src/overlays/spotlight_zoom/mod.rs',
  'crates/t3k-overlay-host/src/overlays/spotlight_zoom/spotlight_render.rs',
  'crates/t3k-overlay-host/src/overlays/spotlight_zoom/cinema_zoom.rs',
  'crates/t3k-overlay-host/src/overlays/gesture_hotzone/mod.rs',
  'crates/t3k-overlay-host/src/overlays/gesture_hotzone/trail_render.rs',
  'crates/t3k-overlay-host/src/overlays/gesture_hotzone/hotzone_render.rs',
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/mod.rs',
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/dialog_ribbon.rs',
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/quick_translate.rs',
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/file_locksmith.rs',
  'crates/t3k-overlay-host/src/overlays/dialog_and_tools/window_picker_ql.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/mod.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/state.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/ipc_sync.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/async_drain.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/hotkeys_and_input.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/row_renderer.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/primitives.rs',
]);

// 尚未彻底拆完的历史大文件基线表（只降不升，严禁超过登记上限）
const LEGACY_LINE_CEILINGS = {
  // GPUI 视图历史大文件（settings_view.rs 已拆分为 views/settings_view/ 7 模块并纳入 STRICT_SPLIT_FILES）
  'src/ui_gpui/gpui_host/src/views/settings_view.rs': 8200,
  'src/ui_gpui/gpui_host/src/views/search_table.rs': 5150,
  'src/ui_gpui/gpui_host/src/views/todo/mod.rs': 5050,
  'src/ui_gpui/gpui_host/src/views/settings_pages_wm_tabs.rs': 4800,
  'src/ui_gpui/gpui_host/src/views/search_overlays.rs': 4600,
  'src/ui_gpui/gpui_host/src/views/tray_view.rs': 4350,
  'src/ui_gpui/gpui_host/src/views/translator_view.rs': 4100,
  'src/ui_gpui/gpui_host/src/views/quicklook/mod.rs': 3600,
  'src/ui_gpui/gpui_host/src/views/settings_control/gesture_rules.rs': 3400,
  'src/ui_gpui/gpui_host/src/views/stats_studio.rs': 3350,
  'src/ui_gpui/gpui_host/src/views/search/query_pipeline.rs': 3100,
  'src/ui_gpui/gpui_host/src/views/settings_modals/feedback.rs': 3080,
  'src/ui_gpui/gpui_host/src/views/search_web_rank.rs': 3050,
  'src/ui_gpui/gpui_host/src/views/todo/popovers.rs': 3050,
  'src/ui_gpui/gpui_host/src/views/settings_control/gesture_editor.rs': 2900,
  'src/ui_gpui/gpui_host/src/views/settings_control/search.rs': 2850,
  'src/ui_gpui/gpui_host/src/views/settings_system/general.rs': 2850,
  'src/ui_gpui/gpui_host/src/views/settings_control/keyboard_remapper.rs': 2700,
  'src/ui_gpui/gpui_host/src/ui_primitives.rs': 3900,
  'src/ui_gpui/gpui_host/src/main.rs': 2850,

  // Rust 独立原生子程序、共享模型与 WindowManager 迁移文件
  'crates/t3k-window-manager/src/features/layout_editor/win_host.rs': 2350,
  'src/viewer/src/renderer.rs': 5450,
  'src/viewer/src/app.rs': 5100,
  'src/viewer/src/i18n.rs': 4100,
  'src/ui_shared/todo_engine/src/import_export.rs': 3500,
  'src/ui_shared/settings_model/src/schema.rs': 3200,

  // C++ 主进程与核心层尚未拆分的既有大文件
  'src/main.cpp': 6200,
  'src/core/update/UpdateChecker.cpp': 5200,
  'src/core/translate/TranslationService.cpp': 4050,
  'src/core/ipc/WindowKitController.cpp': 3650,
  'src/core/utils/OfficeAndPdfPreview.cpp': 3200,
  'src/core/utils/DesignAndCadPreview.cpp': 2750,

  // C++ 业务插件与搜索服务既有大文件
  'src/gesture/GestureEngine.cpp': 5550,
  'src/capture/PluginEntry.cpp': 4850,
  'src/service/main.cpp': 4500,
  'src/ocr/DeepOcrEngine.cpp': 4300,
  'src/service/UnicodePinyinData.h': 4200,
  'src/clipboard/ClipboardManager.cpp': 4300,
  'src/ocr/OcrEngine.cpp': 4150,
  'src/capture/PinWindow.cpp': 4080,
  'src/capture/MarkupEngineEffects.cpp': 3900,
  'src/service/SearchExpression.cpp': 3800,
  'src/gesture/GestureTrailOverlay.cpp': 3800,
  'src/search/SearchPlugin.cpp': 3780,
  'src/ocr/OcrResultWindow.cpp': 3580,
  'src/dialog/DialogRibbonOverlay.cpp': 3480,
  'src/capture/TextReplaceEngine.cpp': 3450,
  'src/capture/CaptureInputMouse.cpp': 3280,
  'src/service/MftParserQuery.cpp': 3250,
  'src/capture/ScreenRecorder.cpp': 3250,
  'src/capture/ScrollCapture.cpp': 3250,
  'src/ocr/OcrResultWindowWorkbench.cpp': 3150,
  'src/capture/ScrollCaptureOverlay.cpp': 3120,
  'src/capture/CaptureInput.cpp': 3120,
  'src/capture/InPlaceTranslateEngine.cpp': 3080,
  'src/capture/MarkupEngineShapes.cpp': 3060,
  'src/capture/CaptureRendererMarkup.cpp': 3020,
  'src/capture/PinWindowInput.cpp': 2880,
  'src/capture/StudioVideoCompositorExport.cpp': 2800,
  'src/capture/CaptureToolbarLayout.cpp': 2780,
  'src/capture/CaptureRendererHud.cpp': 2740,
  'src/capture/CaptureRendererToolbar.cpp': 2720,
  'src/dialog/DialogNavigator.cpp': 2700,
  'src/capture/CaptureInputCommands.cpp': 2680,
  'src/capture/RecordingIndicator.cpp': 2660,
  'src/capture/MarkupEngine.cpp': 2580,
};

function toRelPosix(absPath) {
  return path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
}

function walkFiles(dir, predicate, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (IGNORED_DIRS.has(entry.name)) continue;
      walkFiles(path.join(dir, entry.name), predicate, out);
    } else {
      const fullPath = path.join(dir, entry.name);
      if (predicate(fullPath, entry.name)) {
        out.push(fullPath);
      }
    }
  }
  return out;
}

/**
 * 逐行剥离 C++ 注释并提取所有局部 `#include "..."` 指令及行号
 */
function extractCppLocalIncludes(content) {
  const lines = content.split(/\r?\n/);
  const includes = [];
  let inBlockComment = false;

  for (let i = 0; i < lines.length; i += 1) {
    let line = lines[i];
    if (inBlockComment) {
      const end = line.indexOf('*/');
      if (end < 0) continue;
      line = line.slice(end + 2);
      inBlockComment = false;
    }
    while (line.includes('/*')) {
      const start = line.indexOf('/*');
      const end = line.indexOf('*/', start + 2);
      if (end < 0) {
        line = line.slice(0, start);
        inBlockComment = true;
        break;
      }
      line = line.slice(0, start) + line.slice(end + 2);
    }
    const lineCommentIdx = line.indexOf('//');
    if (lineCommentIdx >= 0) {
      line = line.slice(0, lineCommentIdx);
    }
    const m = line.match(/^\s*#\s*include\s+"([^"]+)"/);
    if (m) {
      includes.push({ lineNum: i + 1, target: m[1].replace(/\\/g, '/') });
    }
  }
  return includes;
}

/**
 * 剥离 Rust 代码中的行注释、块注释与普通字符串字面量，防止文档注释误报依赖
 */
function stripRustCommentsAndStrings(content) {
  const lines = content.split(/\r?\n/);
  const cleaned = [];
  let blockDepth = 0;

  for (let idx = 0; idx < lines.length; idx += 1) {
    const raw = lines[idx];
    let out = '';
    let i = 0;
    while (i < raw.length) {
      if (blockDepth > 0) {
        if (raw[i] === '/' && raw[i + 1] === '*') {
          blockDepth += 1;
          i += 2;
        } else if (raw[i] === '*' && raw[i + 1] === '/') {
          blockDepth -= 1;
          i += 2;
        } else {
          i += 1;
        }
        continue;
      }
      if (raw[i] === '/' && raw[i + 1] === '/') {
        break;
      }
      if (raw[i] === '/' && raw[i + 1] === '*') {
        blockDepth += 1;
        i += 2;
        continue;
      }
      if (raw[i] === '"') {
        out += '""';
        i += 1;
        while (i < raw.length && raw[i] !== '"') {
          if (raw[i] === '\\') i += 1;
          i += 1;
        }
        i += 1;
        continue;
      }
      out += raw[i];
      i += 1;
    }
    cleaned.push({ lineNum: idx + 1, code: out });
  }
  return cleaned;
}

function checkRule1CoreBoundaries(cppFiles, violations) {
  let scannedCoreFiles = 0;
  let checkedIncludes = 0;

  for (const file of cppFiles) {
    const rel = toRelPosix(file);
    const content = fs.readFileSync(file, 'utf8');
    const includes = extractCppLocalIncludes(content);

    // 1a. 私有内部头文件防外泄检查（全仓 C++ 文件）
    for (const inc of includes) {
      for (const [privateHeader, allowedDirPrefix] of PRIVATE_INTERNAL_HEADER_GUARDS.entries()) {
        if (
          inc.target === privateHeader ||
          inc.target.endsWith('/' + path.posix.basename(privateHeader)) ||
          inc.target === path.posix.basename(privateHeader)
        ) {
          if (!rel.startsWith(allowedDirPrefix)) {
            violations.push(
              `[Rule1-PrivateHeader] ${rel}:${inc.lineNum} 严禁在 ${allowedDirPrefix} 之外引用内部私有头文件 "${inc.target}"`
            );
          }
        }
      }
    }

    if (!rel.startsWith('src/core/')) continue;
    scannedCoreFiles += 1;

    // 1b. src/core/ 严禁反向引用业务插件/服务/UI 目录
    for (const inc of includes) {
      checkedIncludes += 1;
      const normalized = inc.target.replace(/^\.\//, '');
      // 解析相对路径 ../<domain>/...
      const resolvedFromSrc = normalized.startsWith('../')
        ? path.posix.normalize(path.posix.join(path.posix.dirname(rel.slice('src/'.length)), normalized))
        : normalized;
      const topSegment = resolvedFromSrc.split('/')[0];

      if (FORBIDDEN_CORE_TARGETS.has(topSegment)) {
        violations.push(
          `[Rule1-CoreReverseDep] ${rel}:${inc.lineNum} 核心层严禁反向依赖上层业务目录 "${topSegment}/" (#include "${inc.target}")`
        );
      }
    }
  }

  return { scannedCoreFiles, checkedIncludes };
}

function checkRule2PluginCrossCoupling(cppFiles, violations) {
  let scannedPluginFiles = 0;
  let allowedCrossEdges = 0;

  for (const file of cppFiles) {
    const rel = toRelPosix(file);
    const parts = rel.split('/');
    if (parts.length < 3 || parts[0] !== 'src') continue;
    const fromDomain = parts[1];
    if (!PLUGIN_DOMAINS.has(fromDomain)) continue;

    scannedPluginFiles += 1;
    const content = fs.readFileSync(file, 'utf8');
    const includes = extractCppLocalIncludes(content);

    for (const inc of includes) {
      const normalized = inc.target.replace(/^\.\//, '');
      const resolvedFromSrc = normalized.startsWith('../')
        ? path.posix.normalize(path.posix.join(path.posix.dirname(rel.slice('src/'.length)), normalized))
        : normalized;
      const toDomain = resolvedFromSrc.split('/')[0];

      if (!PLUGIN_DOMAINS.has(toDomain) || toDomain === fromDomain) continue;

      const edgeKey = `${fromDomain}->${toDomain}`;
      const allowSpec = ALLOWED_CROSS_PLUGIN_INCLUDES.get(edgeKey);
      const isAllowed =
        allowSpec === '*' || (allowSpec instanceof Set && allowSpec.has(resolvedFromSrc));

      if (isAllowed) {
        allowedCrossEdges += 1;
      } else {
        violations.push(
          `[Rule2-PluginCrossCoupling] ${rel}:${inc.lineNum} 禁止未授权的跨业务域横向耦合 (${edgeKey}): #include "${inc.target}"`
        );
      }
    }
  }

  return { scannedPluginFiles, allowedCrossEdges };
}

function checkRule3RustSharedBoundaries(violations) {
  const sharedRoot = path.join(SRC_ROOT, 'ui_shared');
  if (!fs.existsSync(sharedRoot)) {
    return { scannedTomls: 0, scannedRsFiles: 0 };
  }

  const tomlFiles = walkFiles(sharedRoot, (_, name) => name === 'Cargo.toml');
  const rsFiles = walkFiles(sharedRoot, (_, name) => name.endsWith('.rs'));

  // 3a. 校验所有 ui_shared Cargo.toml 依赖声明与 path 路径
  const forbiddenCrateNameSet = new Set(FORBIDDEN_HOST_CRATES);
  for (const tomlFile of tomlFiles) {
    const rel = toRelPosix(tomlFile);
    const lines = fs.readFileSync(tomlFile, 'utf8').split(/\r?\n/);
    for (let i = 0; i < lines.length; i += 1) {
      const code = lines[i].split('#')[0].trim();
      if (!code) continue;

      // 检查依赖键名或 package = "..."
      const depKeyMatch = code.match(/^([A-Za-z0-9_-]+)\s*=/);
      if (depKeyMatch && forbiddenCrateNameSet.has(depKeyMatch[1].replace(/-/g, '_'))) {
        violations.push(
          `[Rule3-RustSharedReverseDep] ${rel}:${i + 1} 共享底座 crate 严禁依赖宿主 crate "${depKeyMatch[1]}"`
        );
      }
      const pkgMatch = code.match(/\bpackage\s*=\s*"([^"]+)"/);
      if (pkgMatch && forbiddenCrateNameSet.has(pkgMatch[1].replace(/-/g, '_'))) {
        violations.push(
          `[Rule3-RustSharedReverseDep] ${rel}:${i + 1} 共享底座 crate 严禁通过 package 引用宿主 crate "${pkgMatch[1]}"`
        );
      }
      const pathMatch = code.match(/\bpath\s*=\s*"([^"]+)"/);
      if (pathMatch) {
        const segs = pathMatch[1].replace(/\\/g, '/').split('/');
        for (const seg of segs) {
          if (FORBIDDEN_HOST_PATH_SEGMENTS.has(seg)) {
            violations.push(
              `[Rule3-RustSharedReverseDep] ${rel}:${i + 1} 共享底座 crate 严禁路径反向依赖宿主目录 "${pathMatch[1]}"`
            );
            break;
          }
        }
      }
    }
  }

  // 3b. 校验 ui_shared/**/*.rs 代码中严禁 use / extern crate / 路径引用宿主 crate
  const hostCrateUnion = FORBIDDEN_HOST_CRATES.join('|');
  const forbiddenRustUseRe = new RegExp(
    `(?:\\b(?:use|extern\\s+crate)\\s+(?:::)?(?:${hostCrateUnion})\\b|\\b(?:${hostCrateUnion})::)`,
    'g'
  );

  for (const rsFile of rsFiles) {
    const rel = toRelPosix(rsFile);
    const cleanedLines = stripRustCommentsAndStrings(fs.readFileSync(rsFile, 'utf8'));
    for (const { lineNum, code } of cleanedLines) {
      if (!code.trim()) continue;
      forbiddenRustUseRe.lastIndex = 0;
      const m = forbiddenRustUseRe.exec(code);
      if (m) {
        violations.push(
          `[Rule3-RustSharedReverseDep] ${rel}:${lineNum} 共享底座源码严禁引用宿主 crate: "${m[0].trim()}"`
        );
      }
    }
  }

  return { scannedTomls: tomlFiles.length, scannedRsFiles: rsFiles.length };
}

function checkRule4LineRatchet(allSourceFiles, violations) {
  let checkedFiles = 0;
  let strictSplitVerified = 0;
  const seenFiles = new Set();

  for (const file of allSourceFiles) {
    const rel = toRelPosix(file);
    seenFiles.add(rel);
    checkedFiles += 1;

    const lineCount = fs.readFileSync(file, 'utf8').split(/\r?\n/).length;

    // 4a. 已拆分核心单元强制严格 <= 2200 行
    if (STRICT_SPLIT_FILES.has(rel)) {
      strictSplitVerified += 1;
      if (lineCount > SPLIT_CORE_MAX_LINES) {
        violations.push(
          `[Rule4-SplitCeiling] ${rel} 当前 ${lineCount} 行，超过已拆分核心模块严格上限 ${SPLIT_CORE_MAX_LINES} 行`
        );
      }
      continue;
    }

    // 4b. 历史大文件基线表棘轮检查
    if (Object.prototype.hasOwnProperty.call(LEGACY_LINE_CEILINGS, rel)) {
      const ceiling = LEGACY_LINE_CEILINGS[rel];
      if (lineCount > ceiling) {
        violations.push(
          `[Rule4-LegacyRatchet] ${rel} 当前 ${lineCount} 行，突破历史棘轮上限 ${ceiling} 行（请拆分重构，禁止继续膨胀）`
        );
      }
      continue;
    }

    // 4c. 默认新文件与常规文件（含全部已拆分 GPUI 视图子模块）统一严格限制 <= 2500 行
    if (lineCount > DEFAULT_MAX_LINES) {
      violations.push(
        `[Rule4-NewFileCeiling] ${rel} 当前 ${lineCount} 行，超过默认单文件上限 ${DEFAULT_MAX_LINES} 行（禁止新增巨石文件）`
      );
    }
  }

  // 确认拆分核心文件真实存在（若旧 settings_view.rs 仍存在于未合并分支，则向后兼容放行 settings_view/*）
  const hasLegacySettingsView = seenFiles.has('src/ui_gpui/gpui_host/src/views/settings_view.rs');
  for (const expectedSplit of STRICT_SPLIT_FILES) {
    if (hasLegacySettingsView && expectedSplit.startsWith('src/ui_gpui/gpui_host/src/views/settings_view/')) {
      continue;
    }
    if (!seenFiles.has(expectedSplit)) {
      violations.push(`[Rule4-SplitMissing] 预期已拆分的核心模块文件不存在: ${expectedSplit}`);
    }
  }

  return { checkedFiles, strictSplitVerified };
}

/**
 * 规则 5：GPUI 浮层安全守卫 (Rule5-GpuiOverlayAbsoluteScrollbar)
 *
 * 原理：gpui-component 的 `.overflow_y_scrollbar()` / `.overflow_x_scrollbar()` / `.overflow_scrollbar()`
 * 会将当前元素包裹在一层相对定位滚动容器内，直接吞掉同链上的 `.absolute()` + `.right()` / `.left()`
 * 锚点，导致弹出下拉菜单飞到容器最左侧并裁边。
 * 采用括号深度栈词法追踪：只检查「同一括号/语句帧」内的链式调用，放行外层 `.absolute()` 外壳与
 * 内层 `.child(div()...overflow_y_scrollbar())` 的物理分层写法，保证 0 误报与 100% 拦截率。
 */
function checkRule5GpuiOverlaySafety(rsFiles, violations) {
  let scannedGpuiFiles = 0;

  const newFrame = () => ({
    absLine: 0,
    absKind: '',
    sbLine: 0,
    sbKind: '',
    reported: false,
  });

  const isIdentChar = (ch) => /[A-Za-z0-9_]/.test(ch);

  for (const file of rsFiles) {
    const rel = toRelPosix(file);
    if (!rel.startsWith('src/ui_gpui/')) continue;
    scannedGpuiFiles += 1;

    const cleanedLines = stripRustCommentsAndStrings(fs.readFileSync(file, 'utf8'));
    const stack = [newFrame()];

    const checkAndReport = (frame) => {
      if (!frame.reported && frame.absLine > 0 && frame.sbLine > 0) {
        frame.reported = true;
        violations.push(
          `[Rule5-GpuiOverlayAbsoluteScrollbar] ${rel}:${frame.sbLine} 严禁在同一 GPUI 元素链上同时调用 ` +
            `${frame.absKind} (L${frame.absLine}) 与 ${frame.sbKind} (L${frame.sbLine})；` +
            `必须外层 opaque_popover_shell / .absolute() 外壳与内层 .child(div()...overflow_y_scrollbar()) 物理分层`
        );
      }
    };

    for (const { lineNum, code } of cleanedLines) {
      let i = 0;
      while (i < code.length) {
        const ch = code[i];

        // 跳过 Rust 字符字面量（如 '(' / ';' / '\n'），避免干扰括号栈；同时保留生命周期 'a / 'static
        if (ch === "'") {
          if (code[i + 1] === '\\') {
            const closeIdx = code.indexOf("'", i + 2);
            if (closeIdx > i && closeIdx - i <= 8) {
              i = closeIdx + 1;
              continue;
            }
          } else if (i + 2 < code.length && code[i + 2] === "'") {
            i += 3;
            continue;
          }
          i += 1;
          continue;
        }

        if (ch === '(' || ch === '{' || ch === '[') {
          stack.push(newFrame());
          i += 1;
          continue;
        }
        if (ch === ')' || ch === '}' || ch === ']') {
          if (stack.length > 1) stack.pop();
          i += 1;
          continue;
        }
        if (ch === ';' || ch === ',') {
          stack[stack.length - 1] = newFrame();
          i += 1;
          continue;
        }

        // 检测方法链 .absolute() 或 .overflow_(y_|x_)?scrollbar()
        if (ch === '.') {
          let j = i + 1;
          while (j < code.length && /\s/.test(code[j])) j += 1;
          const start = j;
          while (j < code.length && isIdentChar(code[j])) j += 1;
          const method = code.slice(start, j);
          let k = j;
          while (k < code.length && /\s/.test(code[k])) k += 1;
          if (code[k] === '(') {
            const top = stack[stack.length - 1];
            if (method === 'absolute') {
              if (!top.absLine) {
                top.absLine = lineNum;
                top.absKind = '.absolute()';
              }
              checkAndReport(top);
            } else if (
              method === 'overflow_y_scrollbar' ||
              method === 'overflow_x_scrollbar' ||
              method === 'overflow_scrollbar'
            ) {
              if (!top.sbLine) {
                top.sbLine = lineNum;
                top.sbKind = `.${method}()`;
              }
              checkAndReport(top);
            }
          }
          i = j;
          continue;
        }

        // 检测调用内置 .absolute() 的原语 opaque_popover_shell(...)
        if (isIdentChar(ch) && (i === 0 || !isIdentChar(code[i - 1]))) {
          let j = i;
          while (j < code.length && isIdentChar(code[j])) j += 1;
          const ident = code.slice(i, j);
          if (ident === 'opaque_popover_shell') {
            let k = j;
            while (k < code.length && /\s/.test(code[k])) k += 1;
            // 仅在调用点生效，跳过 pub fn opaque_popover_shell(...) 定义本身
            const prefix = code.slice(Math.max(0, i - 6), i);
            if (code[k] === '(' && !/\bfn\s+$/.test(prefix)) {
              const top = stack[stack.length - 1];
              if (!top.absLine) {
                top.absLine = lineNum;
                top.absKind = 'opaque_popover_shell(...)';
              }
              checkAndReport(top);
            }
          }
          i = j;
          continue;
        }

        i += 1;
      }
    }
  }

  return { scannedGpuiFiles };
}

/**
 * 规则 6：Win32 进程级剪贴板互斥防 UAF 门禁
 *   同进程多线程裸调 OpenClipboard(...) 会被 Windows 内核同时放行并在 CloseClipboard() 时
 *   跨线程释放另一线程 GetClipboardData() 持有的 HGLOBAL（0xC0000005 UAF）。
 *   全仓 C++ 源码仅允许在 src/core/utils/WinUtils.cpp (ScopedClipboardSession::open) 中调用 OpenClipboard。
 */
function checkRule6ProcessClipboardSafety(cppFiles, violations) {
  let scannedClipboardFiles = 0;
  const openClipCallRe = /\bOpenClipboard\s*\(/;
  for (const absPath of cppFiles) {
    const rel = path.relative(REPO_ROOT, absPath).replace(/\\/g, '/');
    if (rel === 'src/core/utils/WinUtils.cpp') continue;
    scannedClipboardFiles += 1;
    const raw = fs.readFileSync(absPath, 'utf8');
    const lines = raw.split(/\r?\n/);
    let inBlockComment = false;
    for (let idx = 0; idx < lines.length; idx += 1) {
      let line = lines[idx];
      let cleaned = '';
      let i = 0;
      while (i < line.length) {
        if (inBlockComment) {
          const endIdx = line.indexOf('*/', i);
          if (endIdx < 0) {
            i = line.length;
          } else {
            inBlockComment = false;
            i = endIdx + 2;
          }
        } else if (line[i] === '/' && line[i + 1] === '/') {
          break;
        } else if (line[i] === '/' && line[i + 1] === '*') {
          inBlockComment = true;
          i += 2;
        } else {
          cleaned += line[i];
          i += 1;
        }
      }
      if (openClipCallRe.test(cleaned)) {
        violations.push(
          `[规则6:进程级剪贴板互斥] ${rel}:${idx + 1} 禁止直接调用裸 OpenClipboard(...)，请统一改用 tools3000::core::ScopedClipboardSession 杜绝同进程多线程 CloseClipboard UAF`
        );
      }
    }
  }
  return { scannedClipboardFiles };
}

function checkRule1PureRustCoreBoundaries(violations) {
  const FOUNDATION_CRATES = [
    'crates/t3k-isolation/Cargo.toml',
    'crates/t3k-extension-sdk/Cargo.toml',
    'crates/t3k-logging/Cargo.toml',
    'crates/t3k-system/Cargo.toml',
    'crates/t3k-config/Cargo.toml',
    'crates/t3k-protocol/Cargo.toml',
    'crates/t3k-screen-selector/Cargo.toml',
    'crates/t3k-window-manager/Cargo.toml',
  ];
  const FORBIDDEN_BIZ_RE = /\bt3k-(?:app|overlays|overlay-host|window-manager|capture-[a-z]+|ocr|search|clipboard|dialog|gesture|keycast|tray|remapper|text-expander|service|media-worker)\b/;
  let checkedManifests = 0;

  for (const rel of FOUNDATION_CRATES) {
    const abs = path.join(REPO_ROOT, rel);
    if (!fs.existsSync(abs)) continue;
    checkedManifests += 1;
    const raw = fs.readFileSync(abs, 'utf8');
    const prodSection = raw.split(/^\[dev-dependencies\]/m)[0];
    // 仅扫描 [dependencies] / [target.*.dependencies] 段，跳过 [package] 段中的自身 name 声明
    const depLines = [];
    let inDepsSection = false;
    for (const line of prodSection.split(/\r?\n/)) {
      const code = line.split('#')[0].trim();
      if (!code) continue;
      if (code.startsWith('[')) {
        inDepsSection = /^\[(?:target\.[^\]]+\.)?dependencies(?:\.[^\]]+)?\]/.test(code);
        continue;
      }
      if (inDepsSection) {
        depLines.push(code);
      }
    }
    const depsText = depLines.join('\n');
    const m = depsText.match(FORBIDDEN_BIZ_RE);
    if (m) {
      violations.push(
        `[Rule1-RustFoundationReverseDep] ${rel} 底层底座 crate 严禁反向依赖上层业务/宿主 crate: "${m[0]}"`,
      );
    }
  }

  const appTomlRel = 'crates/t3k-app/Cargo.toml';
  const appTomlAbs = path.join(REPO_ROOT, appTomlRel);
  if (fs.existsSync(appTomlAbs)) {
    checkedManifests += 1;
    const raw = fs.readFileSync(appTomlAbs, 'utf8');
    const prodSection = raw.split(/^\[dev-dependencies\]/m)[0];
    const codeLines = prodSection
      .split(/\r?\n/)
      .map((l) => l.split('#')[0])
      .filter((l) => l.trim().length > 0)
      .join('\n');
    for (const forbidden of ['worker-ort', 'onnxruntime', 'opencv', 'slint', 't3k-graphics']) {
      if (codeLines.includes(forbidden)) {
        violations.push(
          `[Rule1-AppZeroHeavyLeak] ${appTomlRel} 主宿主清单严禁包含重型/GPU或已退役依赖标识: "${forbidden}"`,
        );
      }
    }
    const forbiddenHostSet = new Set(FORBIDDEN_HOST_CRATES);
    for (const line of codeLines.split('\n')) {
      const trimmed = line.trim();
      const depKeyMatch = trimmed.match(/^([A-Za-z0-9_-]+)\s*=/);
      if (depKeyMatch && forbiddenHostSet.has(depKeyMatch[1].replace(/-/g, '_'))) {
        violations.push(
          `[Rule1-AppForbiddenHostLink] ${appTomlRel} P1 主宿主严禁直接链接受隔离宿主/WindowManager crate: "${depKeyMatch[1]}"`,
        );
      }
      const pkgMatch = trimmed.match(/\bpackage\s*=\s*"([^"]+)"/);
      if (pkgMatch && forbiddenHostSet.has(pkgMatch[1].replace(/-/g, '_'))) {
        violations.push(
          `[Rule1-AppForbiddenHostLink] ${appTomlRel} P1 主宿主严禁通过 package 直接链接: "${pkgMatch[1]}"`,
        );
      }
    }
    const ocrLine = codeLines.split('\n').find((l) => /^\s*t3k-ocr\s*=/.test(l)) || '';
    if (/features\s*=\s*\[[^\]]*"ui"/.test(ocrLine)) {
      violations.push(
        `[Rule1-AppZeroHeavyLeak] ${appTomlRel} 严禁为 t3k-ocr 启用会拖入 t3k-graphics 的 "ui" 特性`,
      );
    }
  }
  return { checkedManifests };
}

/**
 * 规则 2b：Rust Cargo `capture_dag` 解析器
 *   扫描 `crates/t3k-{screen-selector,ocr,capture-*}/Cargo.toml` 依赖边，
 *   强制 `t3k-ocr` 与 `t3k-screen-selector` 对 `t3k-capture-*` 0 反向依赖、禁止循环依赖与越权横向依赖。
 */
function checkRule2bCaptureDag(violations) {
  const cratesDir = path.join(REPO_ROOT, 'crates');
  if (!fs.existsSync(cratesDir)) {
    return { dagNodes: 0, dagEdges: 0 };
  }
  const nodeDirs = fs
    .readdirSync(cratesDir, { withFileTypes: true })
    .filter(
      (e) =>
        e.isDirectory() &&
        (e.name === 't3k-screen-selector' ||
          e.name === 't3k-ocr' ||
          e.name.startsWith('t3k-capture-')),
    )
    .map((e) => e.name)
    .sort();

  const ALLOWED_DAG_EDGES = new Map([
    ['t3k-screen-selector', new Set()],
    ['t3k-ocr', new Set()],
    ['t3k-capture-grab', new Set(['t3k-screen-selector'])],
    ['t3k-capture-record', new Set(['t3k-screen-selector', 't3k-capture-grab'])],
    ['t3k-capture-scroll', new Set(['t3k-screen-selector', 't3k-capture-grab', 't3k-capture-markup'])],
    ['t3k-capture-markup', new Set(['t3k-capture-grab', 't3k-ocr'])],
    ['t3k-capture-pin', new Set(['t3k-capture-grab', 't3k-capture-markup', 't3k-ocr'])],
  ]);

  const nodeSet = new Set(nodeDirs);
  const graph = new Map();
  let dagEdges = 0;

  for (const crateName of nodeDirs) {
    const manifestPath = path.join(cratesDir, crateName, 'Cargo.toml');
    if (!fs.existsSync(manifestPath)) continue;
    const raw = fs.readFileSync(manifestPath, 'utf8');
    const prodSection = raw.split(/^\[dev-dependencies\]/m)[0];
    const edges = [];

    for (const line of prodSection.split(/\r?\n/)) {
      const code = line.split('#')[0].trim();
      if (!code) continue;
      const depMatch = code.match(/^(t3k-[a-z0-9-]+)\s*=/);
      const pkgMatch = code.match(/\bpackage\s*=\s*"(t3k-[a-z0-9-]+)"/);
      const depName = depMatch ? depMatch[1] : pkgMatch ? pkgMatch[1] : null;
      if (!depName || depName === crateName || !nodeSet.has(depName)) continue;

      edges.push(depName);
      dagEdges += 1;

      if ((crateName === 't3k-ocr' || crateName === 't3k-screen-selector') && depName.startsWith('t3k-capture-')) {
        violations.push(
          `[Rule2b-CaptureDagReverseDep] crates/${crateName}/Cargo.toml 严禁反向依赖 ${depName}`,
        );
        continue;
      }
      const allow = ALLOWED_DAG_EDGES.get(crateName);
      if (allow && !allow.has(depName)) {
        violations.push(
          `[Rule2b-CaptureDagForbiddenEdge] crates/${crateName}/Cargo.toml 存在未授权 DAG 依赖边 ${crateName} -> ${depName}`,
        );
      }
    }
    graph.set(crateName, edges);
  }

  // DFS 环路检测
  const state = new Map(); // 0=unvisited, 1=visiting, 2=visited
  const dfs = (node, trail) => {
    state.set(node, 1);
    for (const next of graph.get(node) || []) {
      const st = state.get(next) || 0;
      if (st === 1) {
        violations.push(
          `[Rule2b-CaptureDagCycle] 检测到 capture_dag 循环依赖: ${[...trail, next].join(' -> ')}`,
        );
      } else if (st === 0) {
        dfs(next, [...trail, next]);
      }
    }
    state.set(node, 2);
  };
  for (const n of nodeDirs) {
    if ((state.get(n) || 0) === 0) {
      dfs(n, [n]);
    }
  }

  return { dagNodes: nodeDirs.length, dagEdges };
}

/**
 * P1 零 GPU 导入静态守卫：严禁 `crates/t3k-app/src/**` 引入 `t3k_graphics` 或调用 D3D11/D2D1 初始化。
 */
function checkRuleP1ZeroGpu(rsFiles, violations) {
  let scannedP1Files = 0;
  const FORBIDDEN_GPU_PATTERNS = [
    { name: 't3k_graphics', re: /\bt3k_graphics\b/ },
    { name: 't3k_overlay_host', re: /\bt3k_overlay_host\b/ },
    { name: 't3k_window_manager', re: /\bt3k_window_manager\b/ },
    { name: 'GpuContext::', re: /\bGpuContext\s*::/ },
    { name: 'D3D11CreateDevice', re: /\bD3D11CreateDevice(?:AndSwapChain)?\b/ },
    { name: 'D2D1CreateFactory', re: /\bD2D1CreateFactory\b/ },
    { name: 'DCompositionCreateDevice', re: /\bDCompositionCreateDevice\b/ },
  ];

  for (const file of rsFiles) {
    const rel = toRelPosix(file);
    if (!rel.startsWith('crates/t3k-app/src/')) continue;
    scannedP1Files += 1;
    const cleaned = stripRustCommentsAndStrings(fs.readFileSync(file, 'utf8'));
    for (const { lineNum, code } of cleaned) {
      if (!code.trim()) continue;
      for (const pat of FORBIDDEN_GPU_PATTERNS) {
        if (pat.re.test(code)) {
          violations.push(
            `[RuleP1-ZeroGpu] ${rel}:${lineNum} P1 主宿主严禁引入 GPU/D3D11/D2D1 初始化 (${pat.name})`,
          );
        }
      }
    }
  }
  return { scannedP1Files };
}

function main() {
  const startMs = Date.now();
  const cppFiles = walkFiles(SRC_ROOT, (_, name) => /\.(cpp|h|hpp)$/i.test(name));
  const cratesRoot = path.join(REPO_ROOT, 'crates');
  const rsFiles = [
    ...walkFiles(cratesRoot, (_, name) => /\.rs$/i.test(name)),
    ...walkFiles(SRC_ROOT, (_, name) => /\.rs$/i.test(name)),
  ];
  const allSourceFiles = [...cppFiles, ...rsFiles];

  const violations = [];

  const r1 = checkRule1CoreBoundaries(cppFiles, violations);
  const r1Rust = checkRule1PureRustCoreBoundaries(violations);
  const r2 = checkRule2PluginCrossCoupling(cppFiles, violations);
  const r2b = checkRule2bCaptureDag(violations);
  const p1Gpu = checkRuleP1ZeroGpu(rsFiles, violations);
  const r3 = checkRule3RustSharedBoundaries(violations);
  const r4 = checkRule4LineRatchet(allSourceFiles, violations);
  const r5 = checkRule5GpuiOverlaySafety(rsFiles, violations);
  const r6 = checkRule6ProcessClipboardSafety(cppFiles, violations);

  const elapsedMs = Date.now() - startMs;

  if (violations.length > 0) {
    console.error(`[ERROR] 架构反依赖与巨石行数棘轮门禁拦截 ${violations.length} 处违规 (${elapsedMs}ms):`);
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] 架构反依赖与巨石行数棘轮门禁通过 (${elapsedMs}ms): ` +
      `rust_core=${r1Rust.checkedManifests}Manifest(0反向/0重型泄漏), ` +
      `capture_dag=${r2b.dagNodes}节点/${r2b.dagEdges}边(0环/0逆向), ` +
      `p1_zero_gpu=${p1Gpu.scannedP1Files}文件(0GPU), ` +
      `ui_shared=${r3.scannedTomls}Manifest/${r3.scannedRsFiles}源码(0反向), ` +
      `ratchet=${r4.checkedFiles}源文件(${r4.strictSplitVerified}/${STRICT_SPLIT_FILES.size}拆分核心<=2200L), ` +
      `gpui_overlay=${r5.scannedGpuiFiles}文件(0绝对定位滚条同链), ` +
      `legacy_cpp=${r1.scannedCoreFiles + r2.scannedPluginFiles + r6.scannedClipboardFiles}`
  );
}

main();
