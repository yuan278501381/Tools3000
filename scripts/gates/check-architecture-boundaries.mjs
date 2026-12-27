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
  'host',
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

// ── 规则 2b 配置：Plugin_Capture 子域单向 DAG 与最小白名单矩阵 ─────────────────
const CAPTURE_SUBDOMAINS = new Set(['core', 'pin', 'recorder', 'editor']);

const ALLOWED_CAPTURE_SUBDOMAIN_DEPS = Object.freeze({
  core: {
    captureSubdomains: new Set(['core']),
    ocrAllow: new Set(['ocr/OcrEngine.h']),
    uiAllow: new Set(),
  },
  pin: {
    captureSubdomains: new Set(['pin', 'core']),
    ocrAllow: '*',
    uiAllow: new Set(),
  },
  recorder: {
    captureSubdomains: new Set(['recorder', 'core']),
    ocrAllow: new Set(),
    uiAllow: new Set(['ui/KeyboardPipeline.h']),
  },
  editor: {
    captureSubdomains: new Set(['editor', 'pin', 'core']),
    ocrAllow: '*',
    uiAllow: new Set(['ui/KeyboardPipeline.h', 'ui/ToastStyle.h']),
  },
});

// ── 规则 3 配置：Rust 共享底座层 (src/ui_shared/) 严禁依赖的宿主应用 crate ──
const FORBIDDEN_HOST_CRATES = [
  'gpui_host',
  'tools3000_gpui_host',
  'window_kit',
  'tools3000_window_kit',
  'viewer',
  'tools3000_viewer',
  'clipboard_ui',
  'tools3000_clipboard_ui',
  'cli',
  'tools3000_cli',
];

const FORBIDDEN_HOST_PATH_SEGMENTS = new Set([
  'gpui_host',
  'ui_gpui',
  'window_kit',
  'viewer',
  'clipboard_ui',
  'cli',
]);

// ── 规则 4 配置：单文件行数单向棘轮守卫 ──────────────────────────────────────
const DEFAULT_MAX_LINES = 2500;
const SPLIT_CORE_MAX_LINES = 2200;
const THIN_ENTRY_CEILINGS = {
  'src/main.cpp': 500,
  'src/capture/PluginEntry.cpp': 500,
};

// 已完成模块化拆分的核心文件：强制锁死更严格的 2200 行上限，严防巨石复燃
const STRICT_SPLIT_FILES = new Set([
  'src/core/hotkey/InputArbitrator.cpp',
  'src/core/utils/WinUtils.cpp',
  'src/core/utils/WinUtilsPaths.cpp',
  'src/core/utils/WinUtilsWindowDwm.cpp',
  'src/core/utils/WinUtilsProcessElevation.cpp',
  'src/core/utils/WinUtilsShell.cpp',
  'src/core/ipc/MessageBridge.cpp',
  'src/core/ipc/MessageBridgeConfigHandlers.cpp',
  'src/core/ipc/MessageBridgeBackupHandlers.cpp',
  'src/core/ipc/MessageBridgeSystemHandlers.cpp',
  'src/main.cpp',
  'src/host/HostRuntimeState.cpp',
  'src/host/HostCliAndSingleInstance.cpp',
  'src/host/ManagedChildRegistry.cpp',
  'src/host/HostIpcRouteCatalog.cpp',
  'src/host/HostStartupBootstrap.cpp',
  'src/host/HostMessageWindow.cpp',
  'src/host/HostForegroundAndShortcuts.cpp',
  'src/host/HostIpcRouter.cpp',
  'src/host/HostIpcSystemRoutes.cpp',
  'src/host/HostIpcQuickLookSearchRoutes.cpp',
  'src/host/HostIpcInputOverlayRoutes.cpp',
  'src/host/HostInputHookWiring.cpp',
  'src/host/HostSubsystemCommandAndSearchWiring.cpp',
  'src/host/HostSubsystemOverlayAndServiceWiring.cpp',
  'src/host/HostSubsystemLifecycle.cpp',
  'src/ui_gpui/gpui_host/src/views/settings_view/mod.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/state.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/primitives.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/ipc_sync.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/async_drain.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/hotkeys_and_input.rs',
  'src/ui_gpui/gpui_host/src/views/settings_view/row_renderer.rs',
  'src/capture/PluginEntry.cpp',
  'src/capture/CaptureCoreRegistrar.cpp',
  'src/capture/CapturePinRegistrar.cpp',
  'src/capture/CaptureRecorderRegistrar.cpp',
  'src/capture/CaptureEditorRegistrar.cpp',
  'src/capture/CaptureOcrRegistrar.cpp',
  'src/capture/core/CaptureState.h',
  'src/capture/core/CaptureDeliveryPolicy.h',
  'src/capture/core/CaptureRecordSetupModel.h',
  'src/capture/core/CaptureToolbarModel.h',
  'src/capture/core/CaptureSelectionGeometry.h',
  'src/capture/editor/CaptureToolbarCustomizer.h',
]);

// 尚未彻底拆完的历史大文件基线表（只降不升，严禁超过登记上限）
const LEGACY_LINE_CEILINGS = {
  // GPUI 视图历史大文件与 7 个 2500~3400 行复杂子模块（其余 43 个拆分模块与全部新文件一律锁死 <= 2500 行）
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

  // Rust 独立原生子程序与共享模型
  'src/window_kit/src/main.rs': 6350,
  'src/viewer/src/renderer.rs': 5450,
  'src/viewer/src/app.rs': 5100,
  'src/window_kit/src/features/layout_editor.rs': 4950,
  'src/clipboard_ui/src/ui_runtime.rs': 4650,
  'src/viewer/src/i18n.rs': 4100,
  'src/window_kit/src/ui_slint/mod.rs': 3600,
  'src/ui_shared/todo_engine/src/import_export.rs': 3500,
  'src/window_kit/src/core/win_utils.rs': 3200,
  'src/ui_shared/settings_model/src/schema.rs': 3200,
  'src/window_kit/src/core/i18n.rs': 2850,
  'src/window_kit/src/core/project_resolver.rs': 2750,

  // C++ 主进程与核心层尚未拆分的既有大文件
  'src/core/update/UpdateChecker.cpp': 5200,
  'src/core/translate/TranslationService.cpp': 4050,
  'src/core/ipc/WindowKitController.cpp': 3650,
  'src/core/utils/OfficeAndPdfPreview.cpp': 3200,
  'src/core/utils/DesignAndCadPreview.cpp': 2750,

  // C++ 业务插件与搜索服务既有大文件
  'src/gesture/GestureEngine.cpp': 5550,
  'src/service/main.cpp': 4500,
  'src/ocr/DeepOcrEngine.cpp': 4300,
  'src/service/UnicodePinyinData.h': 4200,
  'src/clipboard/ClipboardManager.cpp': 4300,
  'src/ocr/OcrEngine.cpp': 4150,
  'src/capture/pin/PinWindow.cpp': 4080,
  'src/capture/core/MarkupEngineEffects.cpp': 3900,
  'src/service/SearchExpression.cpp': 3800,
  'src/gesture/GestureTrailOverlay.cpp': 3800,
  'src/search/SearchPlugin.cpp': 3780,
  'src/ocr/OcrResultWindow.cpp': 3580,
  'src/dialog/DialogRibbonOverlay.cpp': 3480,
  'src/capture/core/TextReplaceEngine.cpp': 3450,
  'src/capture/editor/CaptureInputMouse.cpp': 3280,
  'src/service/MftParserQuery.cpp': 3250,
  'src/capture/recorder/ScreenRecorder.cpp': 3250,
  'src/capture/editor/ScrollCapture.cpp': 3250,
  'src/ocr/OcrResultWindowWorkbench.cpp': 3150,
  'src/capture/editor/ScrollCaptureOverlay.cpp': 3120,
  'src/capture/editor/CaptureInput.cpp': 3120,
  'src/capture/core/InPlaceTranslateEngine.cpp': 3080,
  'src/capture/core/MarkupEngineShapes.cpp': 3060,
  'src/capture/editor/CaptureRendererMarkup.cpp': 3020,
  'src/capture/pin/PinWindowInput.cpp': 2880,
  'src/capture/recorder/StudioVideoCompositorExport.cpp': 2800,
  'src/capture/editor/CaptureToolbarLayout.cpp': 2780,
  'src/capture/editor/CaptureRendererHud.cpp': 2740,
  'src/capture/editor/CaptureRendererToolbar.cpp': 2720,
  'src/dialog/DialogNavigator.cpp': 2700,
  'src/capture/editor/CaptureInputCommands.cpp': 2680,
  'src/capture/recorder/RecordingIndicator.cpp': 2660,
  'src/capture/core/MarkupEngine.cpp': 2580,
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

      if (toDomain === 'host') {
        violations.push(
          `[Rule2-PluginReverseHostDep] ${rel}:${inc.lineNum} 业务插件域 (${fromDomain}) 严禁反向依赖宿主目录 "host/" (#include "${inc.target}")`
        );
        continue;
      }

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

function checkRule2bCaptureSubdomainDag(cppFiles, violations) {
  let scannedSubdomainFiles = 0;
  let checkedCaptureEdges = 0;

  for (const file of cppFiles) {
    const rel = toRelPosix(file);
    if (!rel.startsWith('src/capture/')) continue;
    const parts = rel.split('/');
    // 顶层装配壳 (src/capture/*.{h,cpp}) 作为组合根合法编排各子域
    if (parts.length < 4) continue;

    const fromSub = parts[2];
    if (!CAPTURE_SUBDOMAINS.has(fromSub)) {
      violations.push(
        `[Rule2b-CaptureSubdomainDag] ${rel} 位于未登记的 capture 子目录 "${fromSub}/"（仅允许 core/pin/recorder/editor）`
      );
      continue;
    }

    scannedSubdomainFiles += 1;
    const policy = ALLOWED_CAPTURE_SUBDOMAIN_DEPS[fromSub];
    const content = fs.readFileSync(file, 'utf8');
    const includes = extractCppLocalIncludes(content);

    for (const inc of includes) {
      const normalized = inc.target.replace(/^\.\//, '');
      const resolvedFromSrc = normalized.startsWith('../')
        ? path.posix.normalize(path.posix.join(path.posix.dirname(rel.slice('src/'.length)), normalized))
        : normalized;
      const topDomain = resolvedFromSrc.split('/')[0];

      if (topDomain === 'capture') {
        checkedCaptureEdges += 1;
        const toSub = resolvedFromSrc.split('/')[1] || '';
        if (!CAPTURE_SUBDOMAINS.has(toSub)) {
          violations.push(
            `[Rule2b-CaptureSubdomainDag] ${rel}:${inc.lineNum} 子域 (${fromSub}) 严禁反向依赖顶层组合根外壳 (#include "${inc.target}")`
          );
          continue;
        }
        if (!policy.captureSubdomains.has(toSub)) {
          violations.push(
            `[Rule2b-CaptureSubdomainDag] ${rel}:${inc.lineNum} 违反 Capture 单向 DAG (${fromSub} -> ${toSub}): #include "${inc.target}"`
          );
        }
        continue;
      }

      if (topDomain === 'ocr') {
        checkedCaptureEdges += 1;
        const ok = policy.ocrAllow === '*' || (policy.ocrAllow instanceof Set && policy.ocrAllow.has(resolvedFromSrc));
        if (!ok) {
          violations.push(
            `[Rule2b-CaptureSubdomainDag] ${rel}:${inc.lineNum} 子域 (${fromSub}) 禁止引用未授权 OCR 头 (#include "${inc.target}")`
          );
        }
        continue;
      }

      if (topDomain === 'ui') {
        checkedCaptureEdges += 1;
        if (!policy.uiAllow.has(resolvedFromSrc)) {
          violations.push(
            `[Rule2b-CaptureSubdomainDag] ${rel}:${inc.lineNum} 子域 (${fromSub}) 禁止引用未授权 UI 头 (#include "${inc.target}")`
          );
        }
      }
    }
  }

  return { scannedSubdomainFiles, checkedCaptureEdges };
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

    if (Object.prototype.hasOwnProperty.call(THIN_ENTRY_CEILINGS, rel)) {
      const thinCeiling = THIN_ENTRY_CEILINGS[rel];
      if (lineCount > thinCeiling) {
        violations.push(
          `[Rule4-ThinEntryCeiling] ${rel} 当前 ${lineCount} 行，超过薄入口严格上限 ${thinCeiling} 行（严禁将业务塞回入口文件）`
        );
      }
    }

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

  // 确认全部 9 个拆分核心文件真实存在
  for (const expectedSplit of STRICT_SPLIT_FILES) {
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

function main() {
  const startMs = Date.now();
  const cppFiles = walkFiles(SRC_ROOT, (_, name) => /\.(cpp|h|hpp)$/i.test(name));
  const rsFiles = walkFiles(SRC_ROOT, (_, name) => /\.rs$/i.test(name));
  const allSourceFiles = [...cppFiles, ...rsFiles];

  const violations = [];

  const r1 = checkRule1CoreBoundaries(cppFiles, violations);
  const r2 = checkRule2PluginCrossCoupling(cppFiles, violations);
  const r2b = checkRule2bCaptureSubdomainDag(cppFiles, violations);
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
      `core=${r1.scannedCoreFiles}文件/${r1.checkedIncludes}引用(0反向), ` +
      `plugins=${r2.scannedPluginFiles}文件(${r2.allowedCrossEdges}既有契约/0越权), ` +
      `capture_dag=${r2b.scannedSubdomainFiles}文件/${r2b.checkedCaptureEdges}边(0逆向), ` +
      `ui_shared=${r3.scannedTomls}Manifest/${r3.scannedRsFiles}源码(0反向), ` +
      `ratchet=${r4.checkedFiles}源文件(${r4.strictSplitVerified}/${STRICT_SPLIT_FILES.size}拆分核心<=2200L), ` +
      `gpui_overlay=${r5.scannedGpuiFiles}文件(0绝对定位滚条同链), ` +
      `clipboard_ssot=${r6.scannedClipboardFiles}文件(0裸OpenClipboard)`
  );
}

main();
