/**
 * sync-native-zh-cn-catalog.mjs — 从 C++ 源码 SSOT 确定性生成 resources/locales/native/zh-CN.json
 *
 * 解决 GitHub Issue #534 根因：此前 UiI18n::loadNativeEntriesForExport(UiLanguage::ZhCN)
 * 借用 zh-TW.json 键集，把 ~1,850 个不含 "||" 的普通键写成了英文原键占位（如 "Inpaint": "Inpaint"）。
 * 本脚本与 scripts/gates/check-native-i18n.mjs 共享同一套 C++ 词条提取与复合键冲突检测逻辑，
 * 确定性生成与 14 套官方原生词典 100% 键位同构、值为纯正简体中文真值的 zh-CN.json。
 *
 * 用法：
 *   node scripts/sync-native-zh-cn-catalog.mjs           # 生成/同步写入 resources/locales/native/zh-CN.json
 *   node scripts/sync-native-zh-cn-catalog.mjs --check   # 只读校验磁盘 zh-CN.json 与源码 SSOT 是否 100% 一致
 */

import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_REPO_ROOT = path.resolve(__dirname, '..');

const HAN_RE = /[\u4e00-\u9fff]/;

/**
 * 冲突升级为复合键 (zh||en) 后，在 14 套原生词典中仍保留的无 "||" 默认兼容键对应的标准简体中文真值。
 */
const COMPAT_CONFLICT_ZH_CN = Object.freeze({
  'All': '全部',
  'Annotate': '标注',
  'Border': '边框',
  'Bottom': '尾部 End',
  'Canvas': '画布衬底',
  'Collage': '多区拼图',
  'Compact': '精简',
  'Copy': '复制',
  'Custom': '自定义',
  'Left': '左对齐',
  'Magnifier': '局部放大镜',
  'OCR': '识字',
  'Pan': '平移',
  'Paste': '粘贴',
  'Pin': '贴图',
  'Pin to Screen': '屏幕贴图',
  'Rectangle': '矩形框',
  'Replace': '替换',
  'Reset': '重置',
  'Right': '右对齐',
  'Shadow': '阴影',
  'Standard': '标准区块',
  'Top': '头部 Home',
  'Translate': '原位翻译',
});

/**
 * 14 套海外/繁体词典中保留的历史兼容旧键对应的精确简体中文真值（零模糊回退、零英文占位毒害）。
 */
const LEGACY_COMPAT_ZH_CN = Object.freeze({
  '+Img': '+选图',
  '1:1 Square': '1:1 正方形',
  '16:9 Widescreen': '16:9 宽屏',
  '4:3 Standard': '4:3 标准',
  '99 f · 3840 × 9999 px': '99 帧 · 3840 × 9999 px',
  'Add or drag marks from Annotations panel': '从左侧「标注」点击或拖入图标，名称与步骤序号将在此显示',
  'Auto scrolling': '正在自动滚动截取',
  'Best for large shots': '适合大图 / 整窗',
  'Bottom -{0}px': '裁底 {0}px',
  'Bottom crop · Jump down': '底部裁切 · 回到尾部',
  'Cancel and restore (Esc)': '取消并还原 (Esc)',
  'Capture Watermark: Off': '截图水印: 已关闭',
  'Capture Watermark: On': '截图水印: 已开启',
  'Click anywhere on track to add zoom': '点击此轨空白处直接插入自动运镜',
  'Click to show or hide · Drag to reorder': '点击显示或隐藏 · 拖动排序',
  'Click to toggle · Drag to reorder (or Alt+Drag on toolbar)': '点击切换显隐 · 拖动排序（也可按住 Alt 直接在工具栏拖动）',
  'Ctrl+click horizontal · Shift+click free pan': 'Ctrl+点击 水平 · Shift+点击 全向',
  'Customize Toolbar': '自定义工具栏',
  'Customize toolbar...': '自定义工具栏...',
  'Cycle stroke width (2 / 4 / 7 px)': '切换线宽 (2 / 4 / 7 px)',
  'Done · Copy & Save (Enter)': '完成 · 复制并保存 (Enter)',
  'Done & Copy (Enter)': '完成并复制 (Enter)',
  'Done & Save (Enter)': '完成并保存 (Enter)',
  'Edit Note (F2) · Used as export filename': '编辑备注 (F2) · 保存/拖出将优先按此命名',
  'Enter Save · Esc Cancel': 'Enter 保存 · Esc 取消',
  'Fast': '快速',
  'Find & Replace': '查找替换',
  'Finish annotation (Enter / E)': '完成标注 (Enter / E)',
  'Global border style is set to "None". Switch style in Settings to show borders.': '当前全局边框风格为「无边框」，请在设置中切换风格后开启边框',
  'Golden Ratio (1.618:1)': '黄金比例 (1.618:1)',
  'Hide this button': '隐藏此按钮',
  'Horizontal Scroll': '横向长截图',
  'Import Tools3000 Configuration': '导入 Tools3000 配置',
  'Inline Annotate · Work freely outside pin · Alt+Drag to move pin': '原地标注模式 · 鼠标移出可照常操作其他窗口 · Alt+拖移贴图',
  'Invalid shortcut format': '无效的快捷键格式',
  'Keep': '保留',
  'Letter and symbol keys must be combined with Ctrl, Alt, or Win': '字母与符号键必须搭配 Ctrl、Alt 或 Win 使用',
  'Limit reached · Enter to finish': '已达上限 · 按 Enter 完成',
  'Long Preview': '长图预览',
  'Maps / Canvas': '地图/画布',
  'Move back to the last view': '重叠不足 · 请移回上一处',
  'No Auto-Wheel': '防误缩放',
  'Omni-Directional Pan': '全向自由拼接',
  'Open full annotation studio (crop/loupe/spotlight)': '进入完整标注模式（裁切/放大镜/聚光灯）',
  'Pan freely · Enter to finish': '自由平移 · 按 Enter 完成',
  'Paste from clipboard': '粘贴 (浏览器配置文件中下右对应为粘贴)',
  'Paused · Click to resume': '已暂停 · 点击继续',
  'Pin Note (F2)': '贴图备注 (F2)',
  'Pin Note (F2) · Used as default export filename': '贴图备注 (F2) · 另存与拖出将优先使用此名',
  'Pin to Desktop': '贴图到桌面',
  'Pinned (Folded)': '贴图 (双击展开)',
  'Restore all toolbar buttons': '恢复全部工具栏按钮',
  'Restored adaptive window size': '已恢复自适应窗口尺寸',
  'ROI recognized & copied': '局部重识完成，已复制并附加',
  'Save As (Ctrl+S, Right-click Quick Save)': '另存为 (Ctrl+S, 右键快速保存)',
  'Scroll sideways · Enter to finish': '左右滚动 · 按 Enter 完成',
  'Scrolled too fast · Scroll up slightly to resume': '滚动过快 · 请略微上滚自动续接',
  'Slow': '慢速',
  'Smart Inpaint (I)': '智能消除 (I)',
  'Stopped · Wheel ready': '已暂停 · 可手滚补截',
  'Stroke Eraser': '局部橡皮擦',
  'Stroke Eraser · Erase pen and freehand strokes': '画笔局部橡皮擦 · 无损擦除涂鸦与自由涂抹路径',
  'Tools3000 - Gesture Paused': 'Tools3000 — 手势已暂停',
  'Tools3000 - Update {0} available': 'Tools3000 — 发现新版本 {0}，右键查看更新',
  'Tools3000 - Update {0} ready to install': 'Tools3000 — 新版本 {0} 已就绪，点击安装',
  'Tools3000 - Update available': 'Tools3000 — 发现新版本可更新',
  'Tools3000 - Update ready to install': 'Tools3000 — 新版本已下载就绪，点击安装',
  'Top crop · Jump up': '顶部裁切 · 回到头部',
  'Trim': '裁去',
  'Type Text': '输入文字',
  'Vertical Auto-Scroll': '纵向自动滚动',
  'Vertical Manual (Wheel / Keys)': '纵向手动（滚轮 / 方向键）',
  'Web / Docs': '网页/文档',
  'Wide Tables': '宽表格',
});

export function walkCppFiles(dir, out = []) {
  for (const name of fs.readdirSync(dir)) {
    const full = path.join(dir, name);
    const st = fs.statSync(full);
    if (st.isDirectory()) walkCppFiles(full, out);
    else if (full.endsWith('.cpp') || full.endsWith('.h')) out.push(full);
  }
  return out;
}

export function unescapeCpp(s) {
  let out = '';
  for (let i = 0; i < s.length; i++) {
    if (s[i] === '\\' && i + 1 < s.length) {
      const nxt = s[i + 1];
      if (nxt === 'n') { out += '\n'; i++; }
      else if (nxt === 'r') { out += '\r'; i++; }
      else if (nxt === 't') { out += '\t'; i++; }
      else if (nxt === '"') { out += '"'; i++; }
      else if (nxt === '\\') { out += '\\'; i++; }
      else if (nxt === 'u' && i + 5 < s.length) {
        out += String.fromCharCode(parseInt(s.slice(i + 2, i + 6), 16));
        i += 5;
      } else {
        out += s.slice(i, i + 2);
        i++;
      }
    } else {
      out += s[i];
    }
  }
  return out;
}

/**
 * 与 check-native-i18n.mjs 共享的单一事实源 C++ 原生词条提取器（含双语数组表与复合键冲突检测）。
 */
export function collectRequiredNativePairs(repoRoot = DEFAULT_REPO_ROOT) {
  const srcDir = path.join(repoRoot, 'src');
  const pairs = new Map(); // `${zh}\0${en}` -> [zh, en]
  const addPair = (zh, en) => {
    if (!en) return;
    pairs.set(`${zh}\0${en}`, [zh, en]);
  };

  const reW = /tr(?:W|WCstr|WCstrFor|FmtW)\s*\((?:[^,()]+,\s*)?L"((?:[^"\\]|\\.)*)"\s*,\s*L"((?:[^"\\]|\\.)*)"/g;
  const reN = /tr(?:Utf8|Utf8Cstr|Utf8CstrFor|FmtUtf8)\s*\((?:[^,()]+,\s*)?"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"/g;

  for (const file of walkCppFiles(srcDir)) {
    if (path.basename(file).startsWith('UiI18n.')) continue;
    const txt = fs.readFileSync(file, 'utf8');
    let m;
    while ((m = reW.exec(txt)) !== null) addPair(unescapeCpp(m[1]), unescapeCpp(m[2]));
    while ((m = reN.exec(txt)) !== null) addPair(unescapeCpp(m[1]), unescapeCpp(m[2]));
  }

  const arraySources = [
    ['src/capture/editor/CaptureDropdownMenu.cpp', 'bgNames', 'bgNamesEn'],
    ['src/capture/editor/CaptureDropdownMenu.cpp', 'qNames', 'qNamesEn'],
    ['src/capture/editor/CaptureDropdownMenu.cpp', 'zNamesZh', 'zNamesEn'],
    ['src/capture/editor/CaptureDropdownMenu.cpp', 'stNamesZh', 'stNamesEn'],
    ['src/capture/editor/CaptureInputCommands.cpp', 'ratioNamesZh', 'ratioNamesEn'],
    ['src/capture/editor/CaptureInputKeyboard.cpp', 'bgNamesZh', 'bgNamesEn'],
    ['src/capture/recorder/StudioPreviewWindow.cpp', 'kZh', 'kEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'maskZh', 'maskEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'modeZh', 'modeEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'tokActZh', 'tokActEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'tokLblZh', 'tokLblEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'posZh', 'posEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'tabShortZh', 'tabShortEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'lblZh', 'lblEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'aspZh', 'aspEn'],
    ['src/capture/recorder/StudioPreviewWindowDrawers.cpp', 'catZh', 'catEn'],
  ];

  for (const [rel, aZh, aEn] of arraySources) {
    const txt = fs.readFileSync(path.join(repoRoot, rel), 'utf8');
    const zhBlocks = [...txt.matchAll(new RegExp(`\\b${aZh}\\s*\\[[^\\]]*\\]\\s*=\\s*\\{([^}]+)\\}`, 'gs'))];
    const enBlocks = [...txt.matchAll(new RegExp(`\\b${aEn}\\s*\\[[^\\]]*\\]\\s*=\\s*\\{([^}]+)\\}`, 'gs'))];
    const count = Math.min(zhBlocks.length, enBlocks.length);
    for (let i = 0; i < count; i++) {
      const zs = [...zhBlocks[i][1].matchAll(/L"((?:[^"\\]|\\.)*)"/g)].map((x) => unescapeCpp(x[1]));
      const es = [...enBlocks[i][1].matchAll(/L"((?:[^"\\]|\\.)*)"/g)].map((x) => unescapeCpp(x[1]));
      for (let j = 0; j < Math.min(zs.length, es.length); j++) {
        addPair(zs[j], es[j]);
      }
    }
  }

  const sbc = fs.readFileSync(path.join(repoRoot, 'src/capture/recorder/StudioBackdropCatalog.cpp'), 'utf8');
  for (const m of sbc.matchAll(/L"((?:[^"\\]|\\.)*)"\s*,\s*L"((?:[^"\\]|\\.)*)"/g)) {
    const z = unescapeCpp(m[1]);
    const e = unescapeCpp(m[2]);
    if (HAN_RE.test(z) && !HAN_RE.test(e)) {
      addPair(z, e);
    }
  }

  const enToZhs = new Map();
  for (const [z, e] of pairs.values()) {
    if (!enToZhs.has(e)) enToZhs.set(e, new Set());
    enToZhs.get(e).add(z);
  }
  const conflicts = new Set([...enToZhs.entries()].filter(([, s]) => s.size > 1).map(([e]) => e));

  const required = new Map();
  for (const [z, e] of pairs.values()) {
    const key = conflicts.has(e) ? `${z}||${e}` : e;
    required.set(key, { zh: z, en: e });
  }
  return { required, enToZhs };
}

/**
 * 辅助提取跨行 trW/BilingualPair/辅助包装函数中的中英源码对，供历史兼容键精确溯源简体中文。
 */
function collectBroadSourcePairs(repoRoot) {
  const srcDir = path.join(repoRoot, 'src');
  const broad = new Map(); // en -> zh (first deterministic sorted file hit)
  const files = walkCppFiles(srcDir)
    .filter((f) => !path.basename(f).startsWith('UiI18n.'))
    .sort((a, b) => a.localeCompare(b));

  const rePairW = /L"((?:[^"\\]|\\.)*)"\s*,\s*L"((?:[^"\\]|\\.)*)"/g;
  const rePairN = /"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"/g;

  for (const file of files) {
    const txt = fs.readFileSync(file, 'utf8');
    let m;
    while ((m = rePairW.exec(txt)) !== null) {
      const z = unescapeCpp(m[1]);
      const e = unescapeCpp(m[2]);
      if (e && HAN_RE.test(z) && !HAN_RE.test(e) && !broad.has(e)) {
        broad.set(e, z);
      }
    }
    while ((m = rePairN.exec(txt)) !== null) {
      const z = unescapeCpp(m[1]);
      const e = unescapeCpp(m[2]);
      if (e && HAN_RE.test(z) && !HAN_RE.test(e) && !broad.has(e)) {
        broad.set(e, z);
      }
    }
  }
  return broad;
}

/**
 * 确定性构建官方简体中文原生词典对象（与 zh-TW.json 100% 键位同构，0 英文原键占位毒害）。
 */
export function buildCanonicalZhCnCatalog(repoRoot = DEFAULT_REPO_ROOT) {
  const nativeDir = path.join(repoRoot, 'resources', 'locales', 'native');
  const zhTwPath = path.join(nativeDir, 'zh-TW.json');
  if (!fs.existsSync(zhTwPath)) {
    throw new Error(`缺失参考原生词典: ${zhTwPath}`);
  }
  const zhTw = JSON.parse(fs.readFileSync(zhTwPath, 'utf8'));
  const { required, enToZhs } = collectRequiredNativePairs(repoRoot);
  const broadPairs = collectBroadSourcePairs(repoRoot);

  // 合并键集合：覆盖 zh-TW.json 全量键与当前源码提取全量键（采用跨平台 100% 确定性码点排序）
  const allKeys = new Set([...Object.keys(zhTw), ...required.keys()]);
  const sortedKeys = [...allKeys].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));

  const unresolved = [];
  const catalog = {};

  for (const key of sortedKeys) {
    // 1. 第一优先：当前源码 SSOT 提取的精确简体中文真值
    if (required.has(key)) {
      catalog[key] = required.get(key).zh;
      continue;
    }

    // 2. 带 "||" 的复合兼容键：左侧即为源码简体中文
    const sepIdx = key.indexOf('||');
    if (sepIdx > 0) {
      catalog[key] = key.slice(0, sepIdx);
      continue;
    }

    // 3. 冲突升级前的无 "||" 默认兼容键
    if (Object.prototype.hasOwnProperty.call(COMPAT_CONFLICT_ZH_CN, key)) {
      catalog[key] = COMPAT_CONFLICT_ZH_CN[key];
      continue;
    }

    // 4. 跨行调用或辅助包装函数中的真实源码简体中文
    if (broadPairs.has(key)) {
      catalog[key] = broadPairs.get(key);
      continue;
    }

    // 5. 若存在于 enToZhs（冲突映射兜底）
    if (enToZhs.has(key)) {
      const candidates = [...enToZhs.get(key)].sort((a, b) => a.localeCompare(b, 'zh-CN'));
      catalog[key] = candidates[0];
      continue;
    }

    // 6. 历史兼容键显式简体中文真值表
    if (Object.prototype.hasOwnProperty.call(LEGACY_COMPAT_ZH_CN, key)) {
      catalog[key] = LEGACY_COMPAT_ZH_CN[key];
      continue;
    }

    // 7. 键本身已含汉字或与 zh-TW 恒等（纯数字/比例/单位/专有名词如 1:1、PNG、WebP）
    const twVal = zhTw[key];
    if (HAN_RE.test(key) || (typeof twVal === 'string' && twVal === key)) {
      catalog[key] = key;
      continue;
    }

    unresolved.push({ key, zhTw: twVal });
  }

  if (unresolved.length > 0) {
    const sample = unresolved
      .slice(0, 15)
      .map((item) => `  - ${JSON.stringify(item.key)} (zh-TW=${JSON.stringify(item.zhTw)})`)
      .join('\n');
    throw new Error(
      `发现 ${unresolved.length} 个无法从源码解析简体中文真值的兼容键（拒绝回退英文占位）：\n${sample}`,
    );
  }

  return {
    catalog,
    requiredCount: required.size,
    totalCount: sortedKeys.length,
  };
}

function isDirectExecution() {
  if (!process.argv[1]) return false;
  return path.resolve(process.argv[1]) === path.resolve(__filename);
}

if (isDirectExecution()) {
  const checkOnly = process.argv.includes('--check');
  const outPath = path.join(DEFAULT_REPO_ROOT, 'resources', 'locales', 'native', 'zh-CN.json');

  let result;
  try {
    result = buildCanonicalZhCnCatalog(DEFAULT_REPO_ROOT);
  } catch (err) {
    console.error(`[ERROR] ${err.message}`);
    process.exit(1);
  }

  const serialized = `${JSON.stringify(result.catalog, null, 2)}\n`;

  if (checkOnly) {
    if (!fs.existsSync(outPath)) {
      console.error(`[ERROR] 缺失官方简体中文原生词典: ${outPath}`);
      console.error('[INFO] 请运行: node scripts/sync-native-zh-cn-catalog.mjs');
      process.exit(1);
    }
    const existing = fs.readFileSync(outPath, 'utf8');
    if (existing !== serialized) {
      console.error('[ERROR] resources/locales/native/zh-CN.json 与源码 SSOT 不同步！');
      console.error('[INFO] 请运行: node scripts/sync-native-zh-cn-catalog.mjs');
      process.exit(1);
    }
    console.log(
      `[OK] zh-CN.json 与源码 SSOT 100% 同步（源码活跃 ${result.requiredCount} 条，全量 ${result.totalCount} 条）。`,
    );
    process.exit(0);
  }

  fs.writeFileSync(outPath, serialized, 'utf8');
  console.log(
    `[OK] 已生成官方简体中文原生词典: ${path.relative(DEFAULT_REPO_ROOT, outPath)}（源码活跃 ${result.requiredCount} 条，全量 ${result.totalCount} 条）`,
  );
}
