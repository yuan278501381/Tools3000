/**
 * check-asset-boundaries.mjs — Tools3000 双仓资产物理边界与防膨胀棘轮静态门禁
 *
 * 工程铁律（兼顾现在与未来 3~5 年演进）：
 *   - Tools3000 主仓库 = 纯源码 + 最小构建/运行必需嵌入物（Build-Time / Runtime Essential Only）；
 *   - tools3000-assets 独立资产仓（https://github.com/yuan278501381/tools3000-assets，
 *     线上域名 https://assets.tools3000.org/）= 全部展示媒体、文档截图/动图、音视频、重型测试样本与外置模型。
 *
 * 6 重自动阻断规则（仅扫描 git ls-files 追踪/暂存文件，< 150ms）：
 *   1. docs/images/** 严禁存在任何追踪文件（0 文件容忍）；
 *   2. README*.md / docs/** / docs/site/*.html / .github/workflows/pages.yml 严禁出现本地相对图片路径
 *      或指向主仓 raw.githubusercontent.com/.../docs/images 的回潮外链；
 *   3. 全仓严禁追踪视频/动图/音频/模型权重/原生二进制产物/压缩包/重型专业图像格式；
 *   4. 位图资产仅允许存在于显式白名单目录（resources/、src/<mod>/assets/、tests/fixtures/ocr/）；
 *   5. 存量目录总大小与文件数实行单向棘轮（tests/fixtures/ocr/ <= 8.70 MB 且 <= 36 文件；
 *      resources/ 二进制总预算 <= 10.00 MB；新增单文件 <= 512 KB）；
 *   6. 全仓任意追踪单文件严禁超过 2.00 MB。
 */
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
function resolveRepoRoot() {
  const idx = process.argv.indexOf('--root');
  if (idx !== -1 && process.argv[idx + 1]) {
    return path.resolve(process.argv[idx + 1]);
  }
  return path.resolve(SCRIPT_DIR, '..', '..');
}
const REPO_ROOT = resolveRepoRoot();

const ASSETS_REPO_HINT =
  '请将此类非构建必需媒体/重型样本推送至独立资产仓 https://github.com/yuan278501381/tools3000-assets ' +
  '并通过 https://assets.tools3000.org/ 引用。';

const KB = 1024;
const MB = 1024 * 1024;

// 全仓严禁追踪的重型媒体、模型、编译产物与压缩包扩展名
const FORBIDDEN_EXTENSIONS = new Set([
  // 视频与动图
  '.mp4', '.mkv', '.mov', '.avi', '.wmv', '.flv', '.webm', '.gif', '.webp',
  // 音频（.wav 单独校验，仅允许 resources/sounds/ 短音效）
  '.mp3', '.flac', '.ogg', '.m4a', '.aac',
  // AI 模型权重与大二进制依赖
  '.onnx', '.gguf', '.pt', '.pth', '.safetensors', '.tflite', '.ckpt',
  '.exe', '.dll', '.lib', '.pdb', '.so', '.dylib', '.msi', '.msix', '.appx',
  // 压缩包与镜像
  '.zip', '.7z', '.rar', '.tar', '.gz', '.bz2', '.xz', '.zst', '.iso', '.dmg',
  // 专业重型媒体/文档样本（应入 tools3000-assets/test-fixtures/ + manifest）
  '.pdf', '.psd', '.ai', '.raw', '.cr2', '.cr3', '.nef', '.arw', '.dng', '.orf', '.rw2',
  '.heic', '.heif', '.avif', '.exr', '.hdr',
]);

// 位图扩展名：仅允许出现在受控白名单目录
const RASTER_IMAGE_EXTENSIONS = new Set([
  '.png', '.jpg', '.jpeg', '.bmp', '.tif', '.tiff', '.tga', '.ico', '.icns',
]);

// 计入 resources/ 二进制预算棘轮的扩展名（排除纯文本 locales / 脚本 / SVG）
const RESOURCE_BINARY_EXTENSIONS = new Set([
  ...RASTER_IMAGE_EXTENSIONS,
  '.woff', '.woff2', '.ttf', '.otf', '.bin', '.wav', '.cur', '.ani',
]);

// 显式豁免的存量必需二进制（严格锁定单个文件上限，严禁静默膨胀）
const EXPLICIT_BINARY_ALLOWLIST = new Map([
  ['resources/fonts/noto-sans-sc-500.woff2', 1.20 * MB], // 方案 B 单字重思源黑体（1.11 MB）
  ['resources/opencc/t3k_opencc.bin', 550 * KB],         // OpenCC 简繁词典（507 KB）
]);

// 门禁体积棘轮上限（只降不增）
const LIMITS = Object.freeze({
  GLOBAL_MAX_FILE_BYTES: 2.00 * MB,
  DEFAULT_BINARY_MAX_BYTES: 512 * KB,
  SOUND_WAV_MAX_BYTES: 300 * KB,
  OCR_FIXTURE_TOTAL_BYTES: 8.70 * MB,
  OCR_FIXTURE_MAX_COUNT: 36,
  NEW_TEST_FIXTURE_MAX_BYTES: 200 * KB,
  RESOURCES_BINARY_TOTAL_BYTES: 10.00 * MB,
});

function listTrackedFiles() {
  const raw = execFileSync('git', ['ls-files', '-z'], {
    cwd: REPO_ROOT,
    encoding: 'buffer',
    maxBuffer: 32 * 1024 * 1024,
  });
  return raw
    .toString('utf8')
    .split('\0')
    .map((p) => p.replace(/\\/g, '/'))
    .filter(Boolean);
}

function isAllowedRasterPath(relPath) {
  if (relPath.startsWith('resources/')) return true;
  if (/^src\/[^/]+\/assets\//i.test(relPath)) return true;
  if (relPath.startsWith('tests/fixtures/ocr/')) return true;
  return false;
}

function isDocMediaCheckTarget(relPath) {
  if (relPath === 'README.md') return true;
  if (relPath === 'docs/FEATURES.md') return true;
  if (relPath === 'docs/BENCHMARK_AND_COMPARISON.md') return true;
  if (relPath === '.github/workflows/pages.yml') return true;
  if (/^docs\/i18n\/.+\.md$/i.test(relPath)) return true;
  if (/^docs\/site\/.+\.html$/i.test(relPath)) return true;
  return false;
}

function scanDocMediaReferences(relPath, violations) {
  const absPath = path.join(REPO_ROOT, relPath);
  if (!fs.existsSync(absPath)) return;
  const content = fs.readFileSync(absPath, 'utf8');
  const lines = content.split(/\r?\n/);

  const forbiddenPatterns = [
    {
      re: /(?:src|content)\s*=\s*["'`]\s*(?:\.\.?\/)?(?:docs\/)?images\//i,
      reason: '检测到本地相对路径媒体引用（应改用 https://assets.tools3000.org/images/...）',
    },
    {
      re: /`\.\/images\//i,
      reason: '检测到 JS 模板字符串本地相对媒体路径（应改用 https://assets.tools3000.org/images/...）',
    },
    {
      re: /!\[[^\]]*\]\(\s*(?:\.\.?\/)?(?:docs\/)?images\//i,
      reason: '检测到 Markdown 本地相对路径图片链接（应改用 https://assets.tools3000.org/images/...）',
    },
    {
      re: /https?:\/\/tools3000\.org\/images\//i,
      reason: '检测到旧版主站 /images/ 媒体链接（应统一指向 https://assets.tools3000.org/images/...）',
    },
    {
      re: /https?:\/\/raw\.githubusercontent\.com\/yuan278501381\/Tools3000\/[^/\s"')]+\/docs\/images\//i,
      reason: '检测到指向主仓 docs/images 的 raw 链接（应指向 https://assets.tools3000.org/images/...）',
    },
  ];

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (relPath === '.github/workflows/pages.yml' && /docs\/images/i.test(line)) {
      violations.push(
        `${relPath}:${i + 1} — pages.yml 严禁再引用已外置的 docs/images 目录`
      );
      continue;
    }
    for (const rule of forbiddenPatterns) {
      if (rule.re.test(line)) {
        violations.push(`${relPath}:${i + 1} — ${rule.reason}`);
      }
    }
  }
}

function formatMB(bytes) {
  return `${(bytes / MB).toFixed(2)} MB`;
}

function formatKB(bytes) {
  return `${(bytes / KB).toFixed(1)} KB`;
}

function main() {
  const trackedFiles = listTrackedFiles();
  if (trackedFiles.length === 0) {
    console.error('[ERROR] [Fail-Closed] git ls-files 未返回任何受控文件，禁止空扫描放行！');
    process.exit(1);
  }
  const violations = [];

  let ocrFixtureCount = 0;
  let ocrFixtureBytes = 0;
  let resourcesBinaryCount = 0;
  let resourcesBinaryBytes = 0;

  for (const relPath of trackedFiles) {
    const absPath = path.join(REPO_ROOT, relPath);
    if (!fs.existsSync(absPath)) continue;
    const stat = fs.statSync(absPath);
    if (!stat.isFile()) continue;

    const ext = path.extname(relPath).toLowerCase();
    const size = stat.size;

    // 规则 1：docs/images/** 绝对 0 文件容忍
    if (relPath.startsWith('docs/images/')) {
      violations.push(
        `${relPath} (${formatKB(size)}) — 严禁在主仓 docs/images/ 下提交任何媒体文件。${ASSETS_REPO_HINT}`
      );
      continue;
    }

    // 规则 2：文档 / 官网 / Pages 工作流零本地媒体回潮
    if (isDocMediaCheckTarget(relPath)) {
      scanDocMediaReferences(relPath, violations);
    }

    // 规则 3：禁用扩展名全仓硬拦截
    if (FORBIDDEN_EXTENSIONS.has(ext)) {
      violations.push(
        `${relPath} (${formatKB(size)}) — 扩展名 ${ext} 属于禁入主仓的重型媒体/模型/产物/压缩包。${ASSETS_REPO_HINT}`
      );
      continue;
    }

    // 规则 3b：.wav 仅允许 resources/sounds/ 下的短音效
    if (ext === '.wav') {
      if (!relPath.startsWith('resources/sounds/')) {
        violations.push(
          `${relPath} (${formatKB(size)}) — .wav 音频仅允许存放于 resources/sounds/。${ASSETS_REPO_HINT}`
        );
      } else if (size > LIMITS.SOUND_WAV_MAX_BYTES) {
        violations.push(
          `${relPath} (${formatKB(size)}) — 音效超过上限 ${formatKB(LIMITS.SOUND_WAV_MAX_BYTES)}。`
        );
      }
    }

    // 规则 3c：.bin 仅允许显式豁免表中的运行时数据文件
    if (ext === '.bin' && !EXPLICIT_BINARY_ALLOWLIST.has(relPath)) {
      violations.push(
        `${relPath} (${formatKB(size)}) — 未登记的 .bin 二进制文件严禁进入主仓。${ASSETS_REPO_HINT}`
      );
    }

    // 规则 4：位图文件白名单路径 + 体积上限
    if (RASTER_IMAGE_EXTENSIONS.has(ext)) {
      if (!isAllowedRasterPath(relPath)) {
        violations.push(
          `${relPath} (${formatKB(size)}) — 位图文件仅允许存在于 resources/、src/<mod>/assets/ 或受控存量 tests/fixtures/ocr/。${ASSETS_REPO_HINT}`
        );
      } else if (!relPath.startsWith('tests/fixtures/ocr/')) {
        const cap = EXPLICIT_BINARY_ALLOWLIST.get(relPath) ?? LIMITS.DEFAULT_BINARY_MAX_BYTES;
        if (size > cap) {
          violations.push(
            `${relPath} (${formatKB(size)}) — 运行时图片资产超过单文件上限 ${formatKB(cap)}。${ASSETS_REPO_HINT}`
          );
        }
      }
    }

    // 显式豁免二进制单文件上限护栏
    if (EXPLICIT_BINARY_ALLOWLIST.has(relPath)) {
      const cap = EXPLICIT_BINARY_ALLOWLIST.get(relPath);
      if (size > cap) {
        violations.push(
          `${relPath} (${formatMB(size)}) — 超出白名单锁定上限 ${formatMB(cap)}。`
        );
      }
    }

    // 规则 5a：tests/fixtures/ 分层与棘轮护栏
    if (relPath.startsWith('tests/fixtures/ocr/')) {
      ocrFixtureCount += 1;
      ocrFixtureBytes += size;
    } else if (relPath.startsWith('tests/fixtures/') && size > LIMITS.NEW_TEST_FIXTURE_MAX_BYTES) {
      violations.push(
        `${relPath} (${formatKB(size)}) — 新增重型测试样本超过 ${formatKB(LIMITS.NEW_TEST_FIXTURE_MAX_BYTES)}，请放至 tools3000-assets/test-fixtures/ 并通过 Manifest 按需缓存拉取。`
      );
    }

    // 规则 5b：resources/ 二进制资产总预算棘轮
    if (relPath.startsWith('resources/') && RESOURCE_BINARY_EXTENSIONS.has(ext)) {
      resourcesBinaryCount += 1;
      resourcesBinaryBytes += size;
    }

    // 规则 6：全仓任意追踪单文件硬上限（防误提交大日志/大转储/大资产）
    if (size > LIMITS.GLOBAL_MAX_FILE_BYTES) {
      violations.push(
        `${relPath} (${formatMB(size)}) — 超过主仓全局单文件硬上限 ${formatMB(LIMITS.GLOBAL_MAX_FILE_BYTES)}。${ASSETS_REPO_HINT}`
      );
    }
  }

  if (ocrFixtureCount > LIMITS.OCR_FIXTURE_MAX_COUNT) {
    violations.push(
      `tests/fixtures/ocr/ 文件数 (${ocrFixtureCount}) 超出棘轮上限 (${LIMITS.OCR_FIXTURE_MAX_COUNT})；新增 OCR 测试样本请托管至 tools3000-assets/test-fixtures/。`
    );
  }
  if (ocrFixtureBytes > LIMITS.OCR_FIXTURE_TOTAL_BYTES) {
    violations.push(
      `tests/fixtures/ocr/ 总大小 (${formatMB(ocrFixtureBytes)}) 超出棘轮上限 (${formatMB(LIMITS.OCR_FIXTURE_TOTAL_BYTES)})；新增样本请托管至 tools3000-assets/test-fixtures/。`
    );
  }
  if (resourcesBinaryBytes > LIMITS.RESOURCES_BINARY_TOTAL_BYTES) {
    violations.push(
      `resources/ 二进制资产总大小 (${formatMB(resourcesBinaryBytes)}, ${resourcesBinaryCount} 个文件) 超出棘轮上限 (${formatMB(LIMITS.RESOURCES_BINARY_TOTAL_BYTES)})；新增高清壁纸/媒体包请外置按需下载。`
    );
  }

  if (violations.length > 0) {
    console.error(`[ERROR] 双仓资产边界门禁发现 ${violations.length} 项违规：`);
    for (const v of violations) {
      console.error(`  - ${v}`);
    }
    process.exit(1);
  }

  console.log(
    `[OK] 双仓资产边界门禁通过：docs/images=0，追踪文件=${trackedFiles.length}，` +
    `tests/fixtures/ocr=${ocrFixtureCount} 个 (${formatMB(ocrFixtureBytes)}/${formatMB(LIMITS.OCR_FIXTURE_TOTAL_BYTES)})，` +
    `resources 二进制=${resourcesBinaryCount} 个 (${formatMB(resourcesBinaryBytes)}/${formatMB(LIMITS.RESOURCES_BINARY_TOTAL_BYTES)})`
  );
}

main();
