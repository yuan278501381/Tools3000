/**
 * constants.mjs — CAT-TIA (Content-Addressed Test + True Compiler-Graph TIA) 引擎常量定义
 *
 * 严格遵循单一事实源 (SSOT) 与零硬编码原则：
 * 所有协议版本号、缓存策略、资源池类型、版本号剥离规则及全局安全失效触发器统一收敛于此。
 */

export const CACHE_SCHEMA_VERSION = 1;
export const ENGINE_VERSION = '1.0.0';

export const CACHE_DIR_NAME = '.tools3000-test-cache';
export const RECEIPTS_SUBDIR = 'receipts';
export const FILE_HASH_INDEX_NAME = 'file-hash-index.json';
export const TIA_GRAPH_SNAPSHOT_NAME = 'tia-graph.json';

/** 本地测试通过凭证默认有效期（7 天，超时自动失效复验防止外部系统环境漂移） */
export const DEFAULT_RECEIPT_TTL_MS = 7 * 24 * 60 * 60 * 1000;

/** 每个测试单元最多保留的历史 Digest 凭证数（自动 LRU 瘦身） */
export const MAX_RECEIPTS_PER_UNIT = 16;

/** 资源排他池分类：决定调度器的最大安全并发度 */
export const RESOURCE_POOL = Object.freeze({
  CPU_PARALLEL: 'cpu-parallel',           // 纯单测/静态检查/Rust：可多核高并发
  OCR_HEAVY: 'ocr-heavy',                 // 重型 ONNX/DirectML 推理：独占单槽避免线程争抢
  DESKTOP_EXCLUSIVE: 'desktop-exclusive', // 触碰全局剪贴板/顶层 Win32 窗口/桌面焦点的单测或 E2E：严格串行
});

/** 测试分层定义 */
export const TEST_TIER = Object.freeze({
  FAST: 'fast',         // L0/L1 纯算法与轻量单元验证 (< 5s)
  STANDARD: 'standard', // L1 领域单测/类型检查/Lint
  HEAVY: 'heavy',       // L2 重型模型推理 (ONNX DeepOcr)
  E2E: 'e2e',           // L2 真实操作系统进程级端到端门禁
});

/** 文件系统扫描全局忽略目录名 */
export const IGNORED_DIR_NAMES = new Set([
  '.git',
  'node_modules',
  'target',
  'build',
  'build-arm64',
  'build-x64',
  'dist',
  'deploy_dist',
  'deploy_dist_backup',
  'deploy_logs',
  'deploy_symbols',
  'Output',
  'release_assets',
  'coverage_report',
  'vcpkg_installed',
  'packages',
  CACHE_DIR_NAME,
  '.vs',
]);

/**
 * 任何改动都会触发全量 C++ / 全局保守失效的根配置文件（Fail-Closed 护栏）
 */
export const GLOBAL_CPP_ROOT_FILES = [
  'CMakeLists.txt',
  'vcpkg.json',
  'src/core/CorePch.h',
  'scripts/cat-tia/constants.mjs',
  'scripts/cat-tia/fingerprint.mjs',
  'scripts/cat-tia/discovery.mjs',
];

/**
 * 纯发版元数据文件：不携带任何业务逻辑，默认从版本无关测试指纹中剥离，
 * 彻底根除版本号自增引发的“伪变更雪崩 (Version-Bump Invalidation Storm)”。
 */
export const VERSION_ONLY_IGNORED_PATTERNS = [
  /^VERSION$/i,
  /^CHANGELOG\.md$/i,
  /^docs\/RELEASE_NOTES_v[\d.]+\.md$/i,
  /^docs\/site\/index\.html$/i,
  /^resources\/generated\/changelogData\.json$/i,
  /^bucket\/tools3000\.json$/i,
  /^packaging\/winget\//i,
  /^src\/viewer\/viewer\.(rc|manifest)$/i,
  /^src\/window_kit\/window_kit\.(rc|manifest)$/i,
  /^src\/clipboard_ui\/clipboard_ui\.rc$/i,
  /^\.agents\//i,
];

/**
 * 非业务文档/元文件：改动这些文件不会影响任何二进制逻辑测试，避免误触发 Unmapped File 保守失效
 */
export const NON_CODE_DOC_PATTERNS = [
  /^README.*\.md$/i,
  /^LICENSE/i,
  /^SECURITY\.md$/i,
  /^CONTRIBUTING\.md$/i,
  /^docs\//i,
  /^\.agents\//i,
  /^bucket\//i,
  /^packaging\/winget\//i,
  /^\.gitignore$/i,
  /^\.gitattributes$/i,
  /^\.vscode\//i,
];
