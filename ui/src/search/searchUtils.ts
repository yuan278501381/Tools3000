import {
  DEFAULT_VISIBLE_TABLE_COLUMNS,
  extractDriveLabel,
  extractFileExtension,
  extractFileStem,
  extractImmediateParentName,
  formatFileAttributesBitmask,
  isKnownTableColumnId,
  resolveColumnDefinition,
} from './columnCatalog';
import {
  DEFAULT_CUSTOM_CATEGORY_ORDER,
  DEFAULT_SEARCH_CATEGORY_ORDER,
  PINNED_SEARCH_CATEGORY_IDS,
  type SearchCategoryId,
} from './searchConstants';
import type {
  ColumnLayout,
  PropertyCacheMap,
  SearchResult,
  SortDirection,
  SortField,
  TableColumnId,
} from './searchTypes';

export interface TableColumnSpec {
  id: TableColumnId;
  minWidth: number;
  defaultWidth: number;
  maxWidth: number;
  isFlex: boolean;
  sortField: SortField | null;
  align: 'left' | 'right';
}

export const DEFAULT_TABLE_COLUMN_ORDER: readonly TableColumnId[] = [
  ...DEFAULT_VISIBLE_TABLE_COLUMNS,
];

/** 表格默认列迁移版本号：v2 起默认将「打开次数 (runCount)」纳入开箱可见列。 */
export const TABLE_COLUMN_SCHEMA_VERSION = 2;

/**
 * 老用户一次性无损列迁移：当旧版偏好尚未升级至 v2 且未包含 `runCount` 时，
 * 将 `runCount` 插入 `size` 之后（若无 `size` 则插在 `path` 或 `name` 之后），
 * 完整保留用户既有列顺序与自定义扩展列；已迁移至 v2 的用户显式隐藏则永久尊重。
 */
export function migrateTableColumnsToIncludeRunCount(
  rawVisible: readonly string[],
  rawOrder?: readonly string[] | null,
): { visible: TableColumnId[]; order: TableColumnId[] } {
  const cleanVisible = normalizeVisibleTableColumns(rawVisible);
  const insertAfterAnchor = (list: TableColumnId[]): TableColumnId[] => {
    if (list.includes('runCount')) return list;
    const next = [...list];
    const sizeIdx = next.indexOf('size');
    const pathIdx = next.indexOf('path');
    const nameIdx = next.indexOf('name');
    const anchor = sizeIdx >= 0 ? sizeIdx : pathIdx >= 0 ? pathIdx : nameIdx;
    next.splice(anchor + 1, 0, 'runCount');
    return next;
  };

  const nextVisible = insertAfterAnchor(cleanVisible);
  const baseOrder = Array.isArray(rawOrder) && rawOrder.length > 0
    ? rawOrder.filter((x): x is TableColumnId => typeof x === 'string' && isKnownTableColumnId(x))
    : [...nextVisible];
  const nextOrder = normalizeTableColumnOrder(insertAfterAnchor(baseOrder));
  return { visible: nextVisible, order: nextOrder };
}

export const TABLE_COLUMN_GAP_PX = 14;

/** 兼容旧引用：保留核心 5 列静态 spec，同时通过 `getTableColumnSpec(id)` 支持全系统任意列。 */
export const TABLE_COLUMN_SPECS: Readonly<Record<string, TableColumnSpec>> = {
  name: {
    id: 'name',
    minWidth: 120,
    defaultWidth: 320,
    maxWidth: 960,
    isFlex: true,
    sortField: 'name',
    align: 'left',
  },
  path: {
    id: 'path',
    minWidth: 140,
    defaultWidth: 460,
    maxWidth: 1600,
    isFlex: true,
    sortField: 'path',
    align: 'left',
  },
  size: {
    id: 'size',
    minWidth: 72,
    defaultWidth: 96,
    maxWidth: 280,
    isFlex: false,
    sortField: 'size',
    align: 'right',
  },
  modified: {
    id: 'modified',
    minWidth: 118,
    defaultWidth: 152,
    maxWidth: 320,
    isFlex: false,
    sortField: 'modified',
    align: 'left',
  },
  created: {
    id: 'created',
    minWidth: 118,
    defaultWidth: 152,
    maxWidth: 320,
    isFlex: false,
    sortField: 'created',
    align: 'left',
  },
};

export function getTableColumnSpec(id: TableColumnId): TableColumnSpec {
  const def = resolveColumnDefinition(id);
  return {
    id: def.id,
    minWidth: def.minWidth,
    defaultWidth: def.defaultWidth,
    maxWidth: def.maxWidth,
    isFlex: def.isFlex,
    sortField: def.id,
    align: def.align,
  };
}

export function clampTableColumnWidth(id: TableColumnId, width: number): number {
  const spec = getTableColumnSpec(id);
  const rounded = Math.round(width);
  return Math.min(spec.maxWidth, Math.max(spec.minWidth, rounded));
}

export function normalizeTableColumnOrder(rawOrder?: readonly string[] | null): TableColumnId[] {
  const result: TableColumnId[] = [];
  if (Array.isArray(rawOrder)) {
    for (const item of rawOrder) {
      if (typeof item === 'string' && isKnownTableColumnId(item) && !result.includes(item)) {
        result.push(item);
      }
    }
  }
  for (const fallback of DEFAULT_TABLE_COLUMN_ORDER) {
    if (!result.includes(fallback)) {
      result.push(fallback);
    }
  }
  return result;
}

export function normalizeVisibleTableColumns(rawVisible?: readonly string[] | null): TableColumnId[] {
  const result: TableColumnId[] = [];
  if (Array.isArray(rawVisible)) {
    for (const item of rawVisible) {
      if (typeof item === 'string' && isKnownTableColumnId(item) && !result.includes(item)) {
        result.push(item);
      }
    }
  }
  if (!result.includes('name')) {
    result.unshift('name');
  }
  return result;
}

export function sanitizeTableColumnWidths(
  rawWidths?: Record<string, unknown> | null,
): Partial<Record<TableColumnId, number>> {
  const clean: Partial<Record<TableColumnId, number>> = {};
  if (!rawWidths || typeof rawWidths !== 'object') {
    return clean;
  }
  for (const [id, val] of Object.entries(rawWidths)) {
    if (!isKnownTableColumnId(id)) continue;
    if (typeof val === 'number' && Number.isFinite(val) && val > 0) {
      clean[id] = clampTableColumnWidth(id, val);
    }
  }
  return clean;
}

export function getVisibleTableColumns(columns: ColumnLayout): TableColumnId[] {
  if (Array.isArray(columns.visibleTableColumns) && columns.visibleTableColumns.length > 0) {
    const visibleSet = new Set(normalizeVisibleTableColumns(columns.visibleTableColumns));
    const ordered = normalizeTableColumnOrder([
      ...(columns.tableOrder ?? []),
      ...Array.from(visibleSet),
    ]);
    return ordered.filter((id) => visibleSet.has(id));
  }

  const ordered = normalizeTableColumnOrder(columns.tableOrder);
  return ordered.filter((id) => {
    if (id === 'name') return true;
    if (id === 'path') return columns.path;
    if (id === 'size') return columns.size;
    if (id === 'modified') return columns.modified;
    if (id === 'created') return columns.created;
    return false;
  });
}

export function reorderTableColumns(
  currentOrder: readonly TableColumnId[],
  sourceId: TableColumnId,
  targetId: TableColumnId,
  side: 'before' | 'after',
): TableColumnId[] {
  const normalized: TableColumnId[] = [];
  for (const item of [...currentOrder, sourceId, targetId]) {
    if (typeof item === 'string' && isKnownTableColumnId(item) && !normalized.includes(item)) {
      normalized.push(item);
    }
  }
  if (sourceId === targetId) return normalized;

  const withoutSource = normalized.filter((id) => id !== sourceId);
  const targetIndex = withoutSource.indexOf(targetId);
  if (targetIndex < 0) return normalized;

  const insertIndex = side === 'after' ? targetIndex + 1 : targetIndex;
  const next = [...withoutSource];
  next.splice(insertIndex, 0, sourceId);

  const unchanged = next.every((id, idx) => id === normalized[idx]);
  return unchanged ? normalized : next;
}

export interface TableLayoutMetrics {
  visibleCols: TableColumnId[];
  gridTemplateColumns: string;
  /** 所有可见列在不挤扁时的最小总像素宽（含列间距），用于多列启用时触发平滑横向滚动。 */
  minTableWidthPx: number;
}

/**
 * 表格视图（Table View）列轨道单一事实源 (SSOT)：
 * 表头与虚拟列表每一行的主信息层严格共享此 CSS Grid 列定义，保障 1px 不差的垂直对齐。
 */
export function buildTableLayoutMetrics(columns: ColumnLayout): TableLayoutMetrics {
  const visibleCols = getVisibleTableColumns(columns);
  const widths = columns.tableWidths ?? {};

  const flexCandidates = visibleCols.filter(
    (id) => getTableColumnSpec(id).isFlex && widths[id] === undefined,
  );

  let minWidthSum = 0;
  const tracks = visibleCols.map((id) => {
    const spec = getTableColumnSpec(id);
    const customWidth = widths[id];

    if (spec.isFlex) {
      if (customWidth !== undefined) {
        // 用户手动调整（或自适应拟合）列宽后必须严格遵守精确像素值，
        // 严禁再套用 minmax(px, 1fr) 强行撑宽导致在宽窗口下向左完全缩不动。
        const clamped = clampTableColumnWidth(id, customWidth);
        minWidthSum += clamped;
        return `${clamped}px`;
      }
      // 当可见列超过 5 列（开启了扩展属性列）时，保证名称与路径保留舒适底宽防止横向挤压
      const floorPx = visibleCols.length > 5
        ? Math.max(spec.minWidth, id === 'name' ? 200 : 220)
        : spec.minWidth;
      minWidthSum += floorPx;
      const weight = id === 'name'
        ? Math.max(10, columns.nameFlex || 35)
        : Math.max(10, columns.pathFlex || 45);
      return flexCandidates.length === 1
        ? `minmax(${floorPx}px, 1fr)`
        : `minmax(${floorPx}px, ${weight}fr)`;
    }

    const px = customWidth !== undefined
      ? clampTableColumnWidth(id, customWidth)
      : spec.defaultWidth;
    minWidthSum += px;
    return `${px}px`;
  });

  const gapTotal = Math.max(0, visibleCols.length - 1) * TABLE_COLUMN_GAP_PX;
  return {
    visibleCols,
    gridTemplateColumns: tracks.join(' '),
    minTableWidthPx: minWidthSum + gapTotal,
  };
}

export function buildTableGridTemplate(columns: ColumnLayout): string {
  return buildTableLayoutMetrics(columns).gridTemplateColumns;
}

/**
 * 估算一列内容的视觉像素宽度（用于表头右键“调整此列适应内容”与“调整全部列适应内容”）：
 * 使用 Canvas 2D `measureText`（不可用时按全角/半角字宽回退估算），兼顾中英文、等宽数字与图标留白。
 */
let cachedMeasureCtx: CanvasRenderingContext2D | null | undefined;
function measureTextVisualPx(text: string, isMono: boolean): number {
  if (!text) return 0;
  if (cachedMeasureCtx === undefined) {
    try {
      const canvas = document.createElement('canvas');
      cachedMeasureCtx = canvas.getContext('2d');
    } catch {
      cachedMeasureCtx = null;
    }
  }
  if (cachedMeasureCtx) {
    cachedMeasureCtx.font = isMono
      ? '500 12.5px "Cascadia Code", Consolas, monospace'
      : '550 13.5px "Noto Sans SC", "Segoe UI", sans-serif';
    return Math.ceil(cachedMeasureCtx.measureText(text).width);
  }
  let width = 0;
  for (let i = 0; i < text.length; i += 1) {
    width += text.charCodeAt(i) > 0x7f ? 13.5 : 7.6;
  }
  return Math.ceil(width);
}

export function estimateFittedColumnWidth(
  colId: TableColumnId,
  headerLabel: string,
  sampleValues: readonly string[],
): number {
  const def = resolveColumnDefinition(colId);
  const headerPx = measureTextVisualPx(headerLabel, false) + 36;
  const extraCellPadding = colId === 'name' ? 46 : 22;
  let maxPx = headerPx;

  const limit = Math.min(sampleValues.length, 120);
  for (let i = 0; i < limit; i += 1) {
    const val = sampleValues[i];
    if (!val) continue;
    const textPx = measureTextVisualPx(val, Boolean(def.isMono)) + extraCellPadding;
    if (textPx > maxPx) {
      maxPx = textPx;
    }
  }
  // 单列拟合上限避免超长路径一次撑破视口
  const fitCeiling = colId === 'path' ? 680 : colId === 'name' ? 520 : def.maxWidth;
  return clampTableColumnWidth(colId, Math.min(fitCeiling, maxPx));
}

/**
 * 为自适应列宽采样结果行：优先采集当前可见视口（含前后缓冲），
 * 不足上限时再从列表头部补齐，确保长列表滚动后列宽拟合精准贴合当前所见内容。
 */
export function collectColumnFitSampleRows(
  results: readonly SearchResult[],
  visibleRange: { start: number; end: number },
  maxSamples = 120,
): SearchResult[] {
  if (results.length <= maxSamples) {
    return results.slice();
  }
  const sampled: SearchResult[] = [];
  const seenIndices = new Set<number>();

  const winStart = Math.max(0, Math.min(results.length - 1, visibleRange.start - 10));
  const winEnd = Math.min(results.length, Math.max(visibleRange.end + 10, winStart + 60));

  for (let i = winStart; i < winEnd && sampled.length < maxSamples; i += 1) {
    seenIndices.add(i);
    sampled.push(results[i]);
  }
  for (let i = 0; i < results.length && sampled.length < maxSamples; i += 1) {
    if (!seenIndices.has(i)) {
      sampled.push(results[i]);
    }
  }
  return sampled;
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const index = Math.floor(Math.log(bytes) / Math.log(1024));
  return `${(bytes / Math.pow(1024, index)).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

export function extractParentDirectoryPath(fullPath: string): string {
  if (!fullPath) return '';
  const clean = fullPath.replace(/[/\\]+$/, '');
  const lastSlash = Math.max(clean.lastIndexOf('/'), clean.lastIndexOf('\\'));
  if (lastSlash <= 0) return '';
  const parentPath = clean.slice(0, lastSlash);
  if (/^[a-zA-Z]:$/.test(parentPath)) {
    return `${parentPath}\\`;
  }
  return parentPath;
}

export function extractParentFolder(fullPath: string): string {
  if (!fullPath) return '';
  const clean = fullPath.replace(/[/\\]+$/, '');
  const lastSlash = Math.max(clean.lastIndexOf('/'), clean.lastIndexOf('\\'));
  if (lastSlash <= 0) return '';
  const parentPath = clean.slice(0, lastSlash);
  const secondLastSlash = Math.max(parentPath.lastIndexOf('/'), parentPath.lastIndexOf('\\'));
  const immediateParent = secondLastSlash >= 0 ? parentPath.slice(secondLastSlash + 1) : parentPath;

  const normalizedParentPath = `${parentPath.replace(/\//g, '\\').toLowerCase()}\\`;
  if (
    normalizedParentPath.includes('\\xwechat_files\\') ||
    normalizedParentPath.includes('\\xwechat\\') ||
    normalizedParentPath.includes('\\wechat files\\')
  ) {
    return immediateParent ? `WeChat\u00b7${immediateParent}` : 'WeChat';
  }
  if (normalizedParentPath.includes('\\wxwork\\') || normalizedParentPath.includes('\\wecom\\')) {
    return immediateParent ? `WeCom\u00b7${immediateParent}` : 'WeCom';
  }
  if (normalizedParentPath.includes('\\tencent files\\') || normalizedParentPath.includes('\\nt_qq\\')) {
    return immediateParent ? `QQ\u00b7${immediateParent}` : 'QQ';
  }
  return immediateParent;
}

/**
 * 自带文件实例级独立内嵌图标的 Windows 扩展名集合：
 * 这类文件在 Windows 资源管理器中每个文件显示各自内嵌的程序/快捷方式/光标图标，
 * 必须以具体文件路径作为缓存键提取真实图标，而非共用单一的扩展名默认白框图标。
 */
const PER_INSTANCE_ICON_EXTENSIONS = new Set([
  '.exe',
  '.lnk',
  '.ico',
  '.cur',
  '.ani',
  '.scr',
  '.cpl',
  '.msc',
  '.appref-ms',
  '.url',
]);

export interface NativeIconRequestSpec {
  cacheKey: string;
  extension: string;
  isDirectory: boolean;
  filePath?: string;
  resultType?: SearchResult['resultType'];
  browserSource?: string;
}

function extractExtensionLower(value: string): string {
  if (!value) return '';
  const clean = value.replace(/\//g, '\\');
  const slashIdx = clean.lastIndexOf('\\');
  const baseName = slashIdx >= 0 ? clean.slice(slashIdx + 1) : clean;
  const dotIdx = baseName.lastIndexOf('.');
  return dotIdx > 0 ? baseName.slice(dotIdx).toLowerCase() : '';
}

export function resolveNativeIconRequest(item: SearchResult): NativeIconRequestSpec {
  if (item.isDirectory) {
    return {
      cacheKey: '::dir::',
      extension: '',
      isDirectory: true,
    };
  }
  if (item.resultType === 'bookmark' && item.path) {
    let originKey = item.path.toLowerCase();
    try {
      const parsed = new URL(item.path);
      originKey = `${parsed.protocol}//${parsed.host}/`.toLowerCase();
    } catch {
      // 保留完整 URL 作为回退缓存键
    }
    const browserTag = (item.browserSource || '').toLowerCase();
    return {
      cacheKey: `bm:${browserTag}:${originKey}`,
      extension: '',
      isDirectory: false,
      filePath: item.path,
      resultType: 'bookmark',
      browserSource: item.browserSource,
    };
  }
  if (item.resultType === 'command' && item.path) {
    return {
      cacheKey: `cmd:${item.path.toLowerCase()}`,
      extension: '',
      isDirectory: false,
      filePath: item.path,
      resultType: 'command',
    };
  }

  const nameExt = extractExtensionLower(item.name);
  const pathExt = extractExtensionLower(item.path);
  const extension = nameExt || pathExt;

  if (item.resultType === 'app' && item.path) {
    const normalizedPath = item.path.replace(/\//g, '\\').toLowerCase();
    const isShellAppsUri = normalizedPath.startsWith('shell:appsfolder\\');
    const resolvedAppExt =
      !isShellAppsUri && extension && !extension.includes('!') && extension.length <= 12
        ? extension
        : '.exe';
    return {
      cacheKey: `path:${normalizedPath}`,
      extension: resolvedAppExt,
      isDirectory: false,
      filePath: item.path,
      resultType: 'app',
    };
  }
  if (item.path && PER_INSTANCE_ICON_EXTENSIONS.has(extension)) {
    const normalizedPath = item.path.replace(/\//g, '\\').toLowerCase();
    return {
      cacheKey: `path:${normalizedPath}`,
      extension,
      isDirectory: false,
      filePath: item.path,
    };
  }
  return {
    cacheKey: extension,
    extension,
    isDirectory: false,
  };
}

export function formatFileSize(bytes?: number, isDirectory?: boolean): string {
  if (isDirectory) return '';
  if (bytes === undefined || bytes === null || bytes === 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let size = bytes;
  let unitIndex = 0;
  while (size >= 1024 && unitIndex < units.length - 1) {
    size /= 1024;
    unitIndex += 1;
  }
  return `${size.toFixed(unitIndex === 0 ? 0 : 1)} ${units[unitIndex]}`;
}

export function formatWindowsTime(fileTime?: number | string): string {
  if (!fileTime) return '';
  const numericFileTime = typeof fileTime === 'string' ? parseInt(fileTime, 10) : fileTime;
  if (!numericFileTime) return '';
  const milliseconds = Math.floor((numericFileTime - 116444736000000000) / 10000);
  if (milliseconds <= 0) return '';
  const date = new Date(milliseconds);
  if (Number.isNaN(date.getTime())) return '';

  const pad = (value: number) => (value < 10 ? `0${value}` : String(value));
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function getPathShallowScore(fullPath: string): number {
  if (!fullPath) return 0;
  const clean = fullPath.replace(/\//g, '\\');
  let score = 0;
  if (clean.length >= 2 && clean[1] === ':' && clean[0].toUpperCase() !== 'C') {
    score += 100;
  }
  const slashCount = (clean.match(/\\/g) || []).length;
  score += Math.max(0, 20 - slashCount);
  return score;
}

type SortableCellValue =
  | { missing: true }
  | { missing: false; num: number; str?: string }
  | { missing: false; num?: undefined; str: string };

const MISSING_CELL_VALUE: SortableCellValue = { missing: true };

function extractSortableCellValue(
  item: SearchResult,
  sortField: SortField,
  propertyCache?: PropertyCacheMap,
): SortableCellValue {
  switch (sortField) {
    case 'modified': {
      const ts = Number(item.lastWriteTime);
      return Number.isFinite(ts) && ts > 0 ? { missing: false, num: ts } : MISSING_CELL_VALUE;
    }
    case 'created': {
      const ts = Number(item.creationTime);
      return Number.isFinite(ts) && ts > 0 ? { missing: false, num: ts } : MISSING_CELL_VALUE;
    }
    case 'accessed': {
      const nativeTs = Number(item.lastAccessTime);
      if (Number.isFinite(nativeTs) && nativeTs > 0) {
        return { missing: false, num: nativeTs };
      }
      const cached = propertyCache?.[item.path]?.accessed;
      if (typeof cached?.n === 'number' && Number.isFinite(cached.n) && cached.n > 0) {
        return { missing: false, num: cached.n, str: cached.d?.trim() || undefined };
      }
      const text = cached?.d?.trim() ?? '';
      return text && text !== '—' ? { missing: false, str: text } : MISSING_CELL_VALUE;
    }
    case 'size': {
      if (item.isDirectory) return MISSING_CELL_VALUE;
      if (item.size === undefined || item.size === null) return MISSING_CELL_VALUE;
      const bytes = Number(item.size);
      return Number.isFinite(bytes) && bytes >= 0 ? { missing: false, num: bytes } : MISSING_CELL_VALUE;
    }
    case 'name': {
      const name = item.name ?? '';
      return name.trim().length > 0 ? { missing: false, str: name } : MISSING_CELL_VALUE;
    }
    case 'path': {
      const dir = extractParentDirectoryPath(item.path) || item.path || '';
      return dir.trim().length > 0 ? { missing: false, str: dir } : MISSING_CELL_VALUE;
    }
    case 'ext': {
      const ext = extractFileExtension(item.name, item.isDirectory);
      return ext.length > 0 ? { missing: false, str: ext } : MISSING_CELL_VALUE;
    }
    case 'attributes': {
      const attr = (
        formatFileAttributesBitmask(item.attributes) ||
        propertyCache?.[item.path]?.attributes?.d?.trim() ||
        (item.isDirectory ? 'D' : '')
      );
      return attr.length > 0 && attr !== '—' ? { missing: false, str: attr } : MISSING_CELL_VALUE;
    }
    case 'runCount': {
      const runs = Number(item.runCount);
      return Number.isFinite(runs) && runs > 0 ? { missing: false, num: runs } : MISSING_CELL_VALUE;
    }
    case 'stem': {
      const stem = extractFileStem(item.name, item.isDirectory);
      return stem.length > 0 ? { missing: false, str: stem } : MISSING_CELL_VALUE;
    }
    case 'parentName': {
      const parent = extractImmediateParentName(item.path);
      return parent.length > 0 ? { missing: false, str: parent } : MISSING_CELL_VALUE;
    }
    case 'drive': {
      const drive = extractDriveLabel(item.path);
      return drive.length > 0 ? { missing: false, str: drive } : MISSING_CELL_VALUE;
    }
    case 'fullPathLength': {
      return item.path && item.path.length > 0 ? { missing: false, num: item.path.length } : MISSING_CELL_VALUE;
    }
    case 'nameLength': {
      return item.name && item.name.length > 0 ? { missing: false, num: item.name.length } : MISSING_CELL_VALUE;
    }
    default: {
      const cell = propertyCache?.[item.path]?.[sortField];
      if (!cell) return MISSING_CELL_VALUE;
      const hasNum = typeof cell.n === 'number' && Number.isFinite(cell.n);
      const rawText = typeof cell.d === 'string' ? cell.d.trim() : '';
      const hasStr = rawText.length > 0 && rawText !== '—';
      if (!hasNum && !hasStr) return MISSING_CELL_VALUE;
      if (hasNum) {
        return { missing: false, num: cell.n as number, str: hasStr ? rawText : undefined };
      }
      return { missing: false, str: rawText };
    }
  }
}

/**
 * 严格按指定表头列值比较两条记录：
 * - 缺失元数据（`—` / undefined / null / NaN / 空字符串）无论升序或降序一律沉底；
 * - 有效值严格按用户选定的升序/降序排列；
 * - 文本比较使用传入的 locale（回退为 'en'）+ 自然数字排序。
 */
export function compareByColumnField(
  left: SearchResult,
  right: SearchResult,
  sortField: SortField,
  sortDirection: SortDirection,
  propertyCache?: PropertyCacheMap,
  locale: string = 'en',
): number {
  const lVal = extractSortableCellValue(left, sortField, propertyCache);
  const rVal = extractSortableCellValue(right, sortField, propertyCache);

  if (lVal.missing && rVal.missing) return 0;
  if (lVal.missing) return 1;
  if (rVal.missing) return -1;

  let rawDiff: number;
  if (lVal.num !== undefined && rVal.num !== undefined) {
    rawDiff = lVal.num - rVal.num;
  } else {
    const lStr = lVal.str ?? (lVal.num !== undefined ? String(lVal.num) : '');
    const rStr = rVal.str ?? (rVal.num !== undefined ? String(rVal.num) : '');
    const useAsciiLocale = sortField === 'ext' || sortField === 'attributes' || sortField === 'drive';
    rawDiff = useAsciiLocale
      ? lStr.localeCompare(rStr, 'en', { sensitivity: 'base' })
      : lStr.localeCompare(rStr, locale, { numeric: true, sensitivity: 'base' });
  }

  if (rawDiff === 0) return 0;
  return sortDirection === 'asc' ? rawDiff : -rawDiff;
}

/**
 * 分层保护表头列排序引擎（对齐 Spotlight / Raycast / Listary）：
 * 1. 当处于混合结果视图（同时存在后端置顶推荐 `topHitPinned` 与普通文件主体）时，
 *    顶部高置信应用 / 系统命令 / 高相关书签始终锚定最上方不被列排序打散或沉底，
 *    下方文件列表主体 100% 严格按用户选定的表头列与升降序排列；
 * 2. 当处于纯单一类别视图（如纯文件 / 纯应用 / 纯书签）时，对整表执行完整列排序；
 * 3. 列值完全相等时，依次按 `matchRank` -> 浅路径 -> 本地化自然文件名 -> 完整路径决胜。
 */
export function getSortedResults(
  results: SearchResult[],
  sortField: SortField,
  sortDirection: SortDirection,
  propertyCache?: PropertyCacheMap,
  locale: string = 'en',
): SearchResult[] {
  if (sortField === 'relevance' || results.length <= 1) return results;
  const resolvedLocale = locale && locale.trim() ? locale : 'en';

  const compareItems = (left: SearchResult, right: SearchResult): number => {
    const columnComparison = compareByColumnField(
      left,
      right,
      sortField,
      sortDirection,
      propertyCache,
      resolvedLocale,
    );
    if (columnComparison !== 0) return columnComparison;

    const lHasRank = typeof left.matchRank === 'number' && Number.isFinite(left.matchRank);
    const rHasRank = typeof right.matchRank === 'number' && Number.isFinite(right.matchRank);
    if (lHasRank && rHasRank && left.matchRank !== right.matchRank) {
      return (left.matchRank as number) - (right.matchRank as number);
    }
    if (lHasRank !== rHasRank) {
      return lHasRank ? -1 : 1;
    }

    const shallowDiff = getPathShallowScore(right.path) - getPathShallowScore(left.path);
    if (shallowDiff !== 0) return shallowDiff;

    const nameDiff = left.name.localeCompare(right.name, resolvedLocale, {
      numeric: true,
      sensitivity: 'base',
    });
    if (nameDiff !== 0) return nameDiff;

    return left.path.localeCompare(right.path, resolvedLocale, {
      numeric: true,
      sensitivity: 'base',
    });
  };

  let pinnedCount = 0;
  for (const item of results) {
    if (item.topHitPinned) {
      pinnedCount += 1;
    }
  }

  // 只要包含后端融合标记的 topHitPinned 项（仅「全部」视图及 0ms 本地瞬搜通道会标注），
  // 顶栏高置信应用与精选书签始终锚定最上方并保持相关性/Frecency 顺序，防止 0ms 瞬搜到全盘补齐间顺序跳变；
  // 专用「应用」「书签」「文档」等单类视图不含 topHitPinned，整表 100% 自由按列排序。
  if (pinnedCount > 0) {
    const pinnedTopHits: SearchResult[] = [];
    const sortableBody: SearchResult[] = [];
    for (const item of results) {
      if (item.topHitPinned) {
        pinnedTopHits.push(item);
      } else {
        sortableBody.push(item);
      }
    }
    if (sortableBody.length > 1) {
      sortableBody.sort(compareItems);
    }
    return [...pinnedTopHits, ...sortableBody];
  }

  return [...results].sort(compareItems);
}

const EXPLICIT_SORT_ALIAS_MAP: Readonly<Record<string, { field: SortField; defaultDir: SortDirection }>> = {
  relevance: { field: 'relevance', defaultDir: 'desc' },
  smart: { field: 'relevance', defaultDir: 'desc' },
  date: { field: 'modified', defaultDir: 'desc' },
  mtime: { field: 'modified', defaultDir: 'desc' },
  time: { field: 'modified', defaultDir: 'desc' },
  modified: { field: 'modified', defaultDir: 'desc' },
  created: { field: 'created', defaultDir: 'desc' },
  accessed: { field: 'accessed', defaultDir: 'desc' },
  name: { field: 'name', defaultDir: 'asc' },
  size: { field: 'size', defaultDir: 'desc' },
  path: { field: 'path', defaultDir: 'asc' },
  ext: { field: 'ext', defaultDir: 'asc' },
};

/**
 * 精准解析独立 `sort:` 查询词元（仅匹配完整独立词元，避免粗糙子串 includes 误触发），
 * 支持可选方向后缀（如 `sort:size-asc`、`sort:modified-desc`）。
 */
export function parseExplicitSortDirective(
  query: string,
): { field: SortField; direction: SortDirection } | null {
  if (!query || !query.includes(':')) return null;
  const tokens = tokenizeQueryQuoteAware(query);
  let matched: { field: SortField; direction: SortDirection } | null = null;
  for (const token of tokens) {
    const match = token.match(/^sort:([a-z]+)(?:-(asc|desc))?$/i);
    if (!match) continue;
    const spec = EXPLICIT_SORT_ALIAS_MAP[match[1].toLowerCase()];
    if (!spec) continue;
    const explicitDir = match[2]?.toLowerCase() as SortDirection | undefined;
    matched = {
      field: spec.field,
      direction: explicitDir ?? spec.defaultDir,
    };
  }
  return matched;
}

const FILE_SCOPE_FILTER_PREFIXES = [
  'ext:',
  'file:',
  'folder:',
  'dir:',
  '\u6587\u4ef6\u5939:',
  'doc:',
  'docs:',
  'document:',
  '\u6587\u6863:',
  'pic:',
  'img:',
  'image:',
  '\u56fe\u7247:',
  'video:',
  'vid:',
  '\u89c6\u9891:',
  'audio:',
  '\u97f3\u9891:',
  'archive:',
  'zip:',
  '\u538b\u7f29\u5305:',
  'code:',
  '\u4ee3\u7801:',
  'path:',
  'parent:',
  'p:',
  'size:',
  'dm:',
  'date:',
  'datemodified:',
  'modified:',
  'dc:',
  'datecreated:',
  'created:',
  'exact:',
  'wfn:',
  'wholefilename:',
  'regex:',
  'r:',
  'case:',
  'nocase:',
  'pinyin:',
  'py:',
  'sort:',
  'orderby:',
  'bm:',
  'app:',
  'cmd:',
  'set:',
  'setting:',
  'settings:',
] as const;

/** 将已知算子后的全角冒号 `：`（U+FF1A）归一化为半角 `:`，用于前缀匹配与解析。 */
export function normalizeOperatorFullwidthColon(token: string): string {
  const fwIdx = token.indexOf('\uFF1A');
  if (fwIdx <= 0 || fwIdx > 16) return token;
  const asciiIdx = token.indexOf(':');
  if (asciiIdx >= 0 && asciiIdx < fwIdx) return token;
  return `${token.slice(0, fwIdx)}:${token.slice(fwIdx + 1)}`;
}

/**
 * 引号感知分词：使配对双引号内部的空格与竖线（如 `content:"hello world"`、`path:"C:\Program Files"`）
 * 保持在同一个词元内不被劈开，同时将未加引号的逻辑竖线 `|` 拆分为独立词元。
 */
export function tokenizeQueryQuoteAware(query: string): string[] {
  const tokens: string[] = [];
  const n = query.length;
  let i = 0;
  while (i < n) {
    while (i < n && /\s/.test(query[i])) i += 1;
    if (i >= n) break;

    if (query[i] === '|') {
      tokens.push('|');
      i += 1;
      continue;
    }

    const start = i;
    let inQuotes = false;
    while (i < n) {
      const ch = query[i];
      if (ch === '"') {
        inQuotes = !inQuotes;
        i += 1;
        continue;
      }
      if (!inQuotes && (/\s/.test(ch) || ch === '|')) {
        break;
      }
      i += 1;
    }
    if (i > start) {
      tokens.push(query.slice(start, i));
    }
  }
  return tokens;
}

export function stripOuterPairedQuotes(value: string): string {
  const trimmed = value.trim();
  if (trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

interface ContentPrefixMatch {
  isContent: boolean;
  negated: boolean;
  allowsSpaceValue: boolean;
  rawValue: string;
}

function matchContentPrefixToken(token: string): ContentPrefixMatch {
  const normalizedToken = normalizeOperatorFullwidthColon(token);
  const negated = normalizedToken.startsWith('!');
  const body = negated ? normalizedToken.slice(1) : normalizedToken;
  const lower = body.toLowerCase();

  if (lower.startsWith('content:')) {
    return {
      isContent: true,
      negated,
      allowsSpaceValue: true,
      rawValue: body.slice('content:'.length),
    };
  }
  if (body.startsWith('\u6587\u6863\u5185\u5bb9:')) {
    return {
      isContent: true,
      negated,
      allowsSpaceValue: true,
      rawValue: body.slice('\u6587\u6863\u5185\u5bb9:'.length),
    };
  }
  if (body.startsWith('\u5185\u5bb9:')) {
    return {
      isContent: true,
      negated,
      allowsSpaceValue: true,
      rawValue: body.slice('\u5185\u5bb9:'.length),
    };
  }
  if (lower.startsWith('c:') && body.length > 2 && body[2] !== '\\' && body[2] !== '/') {
    return {
      isContent: true,
      negated,
      allowsSpaceValue: false,
      rawValue: body.slice(2),
    };
  }
  return {
    isContent: false,
    negated,
    allowsSpaceValue: false,
    rawValue: '',
  };
}

/**
 * 判断一个词元是否属于文件范围限定器或逻辑修饰符（在切换全文搜索时应当原位保留，不冠以 `content:`）。
 */
export function isFileScopeFilterToken(token: string): boolean {
  if (!token) return false;
  if (token === '|') return true;
  if (token.startsWith('!')) return true;

  const isQuoted = token.startsWith('"') && token.endsWith('"') && token.length >= 2;
  if (!isQuoted && (token.includes('*') || token.includes('?'))) {
    return true;
  }

  // 盘符或路径词元，如 c:, D:, D:\Work, C:/repo, b:\foo, \src\
  if (/^[a-zA-Z]:[\\/]/.test(token) || /^[a-zA-Z]:$/.test(token)) {
    return true;
  }
  // 非盘符 `b:<kw>` 书签直搜前缀同样作为专用算子保留，不冠以 `content:`
  if (/^b:[^\\/]/i.test(token)) {
    return true;
  }
  if (!isQuoted && token.includes('\\')) {
    return true;
  }

  const normalizedToken = normalizeOperatorFullwidthColon(token);
  const lower = normalizedToken.toLowerCase();
  if (FILE_SCOPE_FILTER_PREFIXES.some((prefix) => lower.startsWith(prefix))) {
    return true;
  }
  return matchContentPrefixToken(normalizedToken).isContent;
}

/**
 * 识别查询串任意词元位置是否显式包含 `content:`、`内容:` 或非盘符路径简写 `c:xxx`。
 * 完美支持 `ext:docx content:合同`、`D:\Work 内容:预算`、`size:>10kb c:甲方` 等组合语法。
 */
export function hasContentSyntaxInQuery(query: string): boolean {
  const tokens = tokenizeQueryQuoteAware(query);
  for (const token of tokens) {
    if (matchContentPrefixToken(token).isContent) {
      return true;
    }
  }
  return false;
}

/**
 * 提取查询串中所有显式声明的全文检索词（支持 `content:"hello world"` 与 `content: 合同` 冒号后空格）。
 */
export function extractExplicitContentTerms(query: string): string[] {
  const tokens = tokenizeQueryQuoteAware(query);
  const terms: string[] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const match = matchContentPrefixToken(tokens[i]);
    if (!match.isContent) continue;

    let value = match.rawValue;
    if (!value && match.allowsSpaceValue && i + 1 < tokens.length) {
      const nextToken = tokens[i + 1];
      if (!isFileScopeFilterToken(nextToken)) {
        value = nextToken;
        i += 1;
      }
    }
    const unquoted = stripOuterPairedQuotes(value);
    if (unquoted.length > 0) {
      terms.push(unquoted);
    }
  }
  return terms;
}

/**
 * 判断查询串是否包含了显式内容搜索语法但尚未输入有效正文关键词（如 `content:` 或 `ext:docx content:`）。
 */
export function hasEmptyContentKeywordSyntax(query: string): boolean {
  const lowered = normalizeOperatorFullwidthColon(query.trim()).toLowerCase();
  if (
    lowered === 'content:' ||
    lowered === '\u5185\u5bb9:' ||
    lowered === '\u6587\u6863\u5185\u5bb9:' ||
    lowered === 'c:'
  ) {
    return true;
  }
  if (!hasContentSyntaxInQuery(query)) {
    return false;
  }
  return extractExplicitContentTerms(query).length === 0;
}

/**
 * 统一判断当前搜索上下文是否处于全文内容检索状态（涵盖分类胶囊、搜索模式 `content`/`both` 及任意位置显式语法）。
 */
export function isEffectiveContentSearch(input: {
  query: string;
  activeCategory?: string;
  searchMode?: string;
}): boolean {
  if (input.activeCategory === 'content') return true;
  if (input.searchMode === 'content' || input.searchMode === 'both') return true;
  return hasContentSyntaxInQuery(input.query);
}

/**
 * 智能将当前查询切换为显式全文内容检索：
 * - 若已含任意位置 `content:` / `内容:` / `c:xxx`，原样返回，绝不重复拼接损坏语法；
 * - 否则原位保留所有 `ext:`、盘符路径、大小/时间、通配符与排除项过滤词，仅对自由关键词冠以 `content:`；
 * - 若查询仅含文件过滤词而无自由词（如 `ext:docx D:\Work`），则在末尾追加 ` content:` 等待输入。
 */
export function buildSmartContentSearchQuery(query: string): string {
  const trimmed = query.trim();
  if (!trimmed) return 'content:';
  if (hasContentSyntaxInQuery(trimmed)) {
    return trimmed;
  }

  const tokens = tokenizeQueryQuoteAware(trimmed);
  let convertedFreeTokens = 0;
  const mapped = tokens.map((token) => {
    if (isFileScopeFilterToken(token)) {
      return token;
    }
    convertedFreeTokens += 1;
    return `content:${token}`;
  });

  const joined = mapped.join(' ');
  if (convertedFreeTokens === 0) {
    return `${joined} content:`;
  }
  return joined;
}

/**
 * 从查询串中无损剥离任意位置的显式 `content:` / `内容:` / `c:` 前缀，保留自由关键词与全部文件范围过滤条件。
 */
export function stripContentSyntaxFromQuery(query: string): string {
  const trimmed = query.trim();
  if (!trimmed) return '';

  const tokens = tokenizeQueryQuoteAware(trimmed);
  const output: string[] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    const match = matchContentPrefixToken(token);
    if (!match.isContent || match.negated) {
      output.push(token);
      continue;
    }

    if (!match.rawValue && match.allowsSpaceValue) {
      if (i + 1 < tokens.length && !isFileScopeFilterToken(tokens[i + 1])) {
        output.push(tokens[i + 1]);
        i += 1;
      }
      continue;
    }

    if (match.rawValue) {
      output.push(match.rawValue);
    }
  }
  return output.join(' ');
}

const FILTER_ONLY_KEYWORD_PREFIXES = new Set([
  'ext',
  'size',
  'len',
  'dm',
  'date',
  'datemodified',
  'modified',
  'dc',
  'datecreated',
  'created',
  'da',
  'dateaccessed',
  'accessed',
  'sort',
  'orderby',
  'attrib',
  'attributes',
  'type',
  'kind',
  'dupe',
  'parent',
  'p',
  'path',
  'infolder',
  'nosubfolders',
  'regex',
  'r',
  'pinyin',
  'py',
]);

const VALUE_BEARING_KEYWORD_PREFIXES = new Set([
  'content',
  '\u5185\u5bb9',
  '\u6587\u6863\u5185\u5bb9',
  'c',
  'doc',
  'docs',
  'document',
  '\u6587\u6863',
  'pic',
  'img',
  'image',
  '\u56fe\u7247',
  'video',
  'vid',
  '\u89c6\u9891',
  'audio',
  '\u97f3\u9891',
  'archive',
  'zip',
  '\u538b\u7f29\u5305',
  'code',
  '\u4ee3\u7801',
  'case',
  'cs',
  'nocase',
  'exact',
  'wfn',
  'wholefilename',
  'nopy',
  'file',
  'folder',
  'dir',
  '\u6587\u4ef6\u5939',
  'bm',
  'b',
  'app',
  'cmd',
  'set',
  'setting',
  'settings',
]);

const SEMANTIC_CATEGORY_BACKEND_PREFIX: Readonly<Record<string, string>> = {
  doc: 'doc:',
  image: 'pic:',
  video: 'video:',
  audio: 'audio:',
  archive: 'archive:',
  code: 'code:',
  folder: 'folder:',
  app: 'app:',
  bookmark: 'b:',
};

const LEGACY_EXT_CATEGORY_REGEX = /^ext:(?:doc;docx;xls;xlsx;ppt;pptx;pdf;txt;md|jpg;jpeg;png;webp;gif;bmp;svg|mp4;mkv;avi;mov;wmv;flv;webm|mp3;wav;flac;aac;m4a;ogg|zip;rar;7z;tar;gz|cpp;h;ts;tsx;js;py;rs;go;java;lua;json)(?:\s+|$)/i;

/**
 * 识别用户在输入框中手动键入的显式分类前缀或语义宏（支持全角冒号与中英文别名）。
 */
export function detectExplicitCategoryFromQuery(query: string): SearchCategoryId | null {
  if (hasContentSyntaxInQuery(query)) {
    return 'content';
  }
  const trimmed = normalizeOperatorFullwidthColon(query.trimStart());
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();

  if (lower.startsWith('bm:') || (lower.startsWith('b:') && trimmed[2] !== '\\' && trimmed[2] !== '/')) {
    return 'bookmark';
  }
  if (
    lower.startsWith('app:') ||
    lower.startsWith('cmd:') ||
    lower.startsWith('set:') ||
    lower.startsWith('setting:') ||
    lower.startsWith('settings:')
  ) {
    return 'app';
  }
  if (lower.startsWith('folder:') || lower.startsWith('dir:') || trimmed.startsWith('\u6587\u4ef6\u5939:')) {
    return 'folder';
  }
  if (
    lower.startsWith('doc:') ||
    lower.startsWith('docs:') ||
    lower.startsWith('document:') ||
    trimmed.startsWith('\u6587\u6863:') ||
    lower.startsWith('ext:doc') ||
    lower.startsWith('ext:pdf') ||
    lower.startsWith('ext:txt')
  ) {
    return 'doc';
  }
  if (
    lower.startsWith('pic:') ||
    lower.startsWith('img:') ||
    lower.startsWith('image:') ||
    trimmed.startsWith('\u56fe\u7247:') ||
    lower.startsWith('ext:jpg') ||
    lower.startsWith('ext:png')
  ) {
    return 'image';
  }
  if (
    lower.startsWith('video:') ||
    lower.startsWith('vid:') ||
    trimmed.startsWith('\u89c6\u9891:') ||
    lower.startsWith('ext:mp4') ||
    lower.startsWith('ext:mkv')
  ) {
    return 'video';
  }
  if (
    lower.startsWith('audio:') ||
    trimmed.startsWith('\u97f3\u9891:') ||
    lower.startsWith('ext:mp3') ||
    lower.startsWith('ext:wav')
  ) {
    return 'audio';
  }
  if (
    lower.startsWith('archive:') ||
    lower.startsWith('zip:') ||
    trimmed.startsWith('\u538b\u7f29\u5305:') ||
    lower.startsWith('ext:zip') ||
    lower.startsWith('ext:rar')
  ) {
    return 'archive';
  }
  if (
    lower.startsWith('code:') ||
    trimmed.startsWith('\u4ee3\u7801:') ||
    lower.startsWith('ext:cpp') ||
    lower.startsWith('ext:ts') ||
    lower.startsWith('ext:js')
  ) {
    return 'code';
  }
  return null;
}

/**
 * 剥离输入框首部旧版 `ext:...` 冗长串、语义分类宏或 `content:`/`app:`/`b:`/`folder:` 前缀，
 * 还原面向人类展示与二次编辑的纯净搜索词。
 */
export function stripCategoryScopePrefixFromQuery(query: string): string {
  let cleaned = stripContentSyntaxFromQuery(query).trimStart();
  if (!cleaned) return '';

  cleaned = cleaned.replace(LEGACY_EXT_CATEGORY_REGEX, '').trimStart();
  const normalized = normalizeOperatorFullwidthColon(cleaned);

  const macroMatch = normalized.match(
    /^(?:bm|app|cmd|settings|setting|set|folder|dir|\u6587\u4ef6\u5939|doc|docs|document|\u6587\u6863|pic|img|image|\u56fe\u7247|video|vid|\u89c6\u9891|audio|\u97f3\u9891|archive|zip|\u538b\u7f29\u5305|code|\u4ee3\u7801):/i,
  );
  if (macroMatch) {
    return normalized.slice(macroMatch[0].length).trimStart();
  }
  if (/^b:(?![\\/])/i.test(normalized)) {
    return normalized.slice(2).trimStart();
  }
  return cleaned;
}

/**
 * 将「输入框中的干净查询词」与「激活的语义作用域胶囊（含全文穿透子范围）」无损合成为发往后端引擎的查询串。
 * - 若用户已在输入框手敲对应前缀，绝不重复叠加；
 * - 若在 `app`/`bookmark` 作用域下且输入框为空，返回 `app:` / `b:` 立即拉出本地离线列表；
 * - 若在 `doc`/`image`/`video`/`audio`/`archive`/`code`/`folder` 下且输入框为空，返回空串（保持就绪态，不盲目扫全盘）。
 */
/** 规范化文件夹作用域路径（统一反斜杠，除盘符根目录 `C:\` 外去掉尾斜杠，剔除嵌入引号） */
export function normalizeFolderScopePath(raw?: string | null): string {
  if (typeof raw !== 'string') return '';
  let clean = raw.trim().replace(/^"+|"+$/g, '').replace(/\//g, '\\');
  if (!clean) return '';
  if (clean.startsWith('\\\\?\\')) {
    clean = clean.slice(4);
  }
  if (/^[a-zA-Z]:$/.test(clean)) {
    return `${clean[0].toUpperCase()}:\\`;
  }
  if (/^[a-zA-Z]:\\/.test(clean)) {
    clean = `${clean[0].toUpperCase()}${clean.slice(1)}`;
    while (clean.length > 3 && clean.endsWith('\\')) {
      clean = clean.slice(0, -1);
    }
    return clean.includes('"') ? '' : clean;
  }
  if (clean.startsWith('\\\\') && clean.length >= 5) {
    while (clean.length > 2 && clean.endsWith('\\')) {
      clean = clean.slice(0, -1);
    }
    return clean.includes('"') ? '' : clean;
  }
  return '';
}

/** 提取文件夹作用域胶囊显示名（如 `D:\Work\ProjectA` -> `ProjectA`，`C:\` -> `C:\`） */
export function extractFolderScopeLabel(scopePath: string): string {
  const clean = normalizeFolderScopePath(scopePath);
  if (!clean) return '';
  if (/^[A-Z]:\\$/.test(clean)) return clean;
  const lastSlash = clean.lastIndexOf('\\');
  return lastSlash >= 0 ? clean.slice(lastSlash + 1) || clean : clean;
}

/** 计算命中文件路径的父目录相对于当前文件夹作用域的简洁相对路径（直接子项返回 `.\`） */
export function formatRelativeDirectoryInScope(
  fullPath: string,
  scopePath?: string | null,
): string | null {
  const cleanScope = normalizeFolderScopePath(scopePath);
  if (!cleanScope || !fullPath) return null;
  const parentDir = extractParentDirectoryPath(fullPath);
  if (!parentDir) return null;
  const normParent = normalizeFolderScopePath(parentDir);
  if (!normParent) return null;
  const scopeLower = cleanScope.toLowerCase();
  const parentLower = normParent.toLowerCase();
  if (parentLower === scopeLower) {
    return '.\\';
  }
  const scopePrefix = scopeLower.endsWith('\\') ? scopeLower : `${scopeLower}\\`;
  if (parentLower.startsWith(scopePrefix)) {
    const rel = normParent.slice(scopePrefix.length);
    return rel ? `.\\${rel}` : '.\\';
  }
  return null;
}

/** 将文件夹作用域安全注入查询表达式，正确处理引号外 `|` OR 分支防范围逃逸 */
export function applyFolderScopeToQuery(baseQuery: string, scopePath: string): string {
  const cleanScope = normalizeFolderScopePath(scopePath);
  if (!cleanScope) return baseQuery;
  const scopePrefix = cleanScope.endsWith('\\') ? cleanScope : `${cleanScope}\\`;
  const scopeToken = `"${scopePrefix}"`;
  const trimmed = baseQuery.trim();
  if (!trimmed) {
    return scopeToken;
  }

  // 按引号外的顶层 `|` 拆分支，确保每个 OR 分支均严格受限于当前文件夹作用域
  const branches: string[] = [];
  let inQuotes = false;
  let start = 0;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === '"') {
      inQuotes = !inQuotes;
    } else if (ch === '|' && !inQuotes) {
      branches.push(trimmed.slice(start, i).trim());
      start = i + 1;
    }
  }
  branches.push(trimmed.slice(start).trim());

  if (branches.length <= 1) {
    return `${scopeToken} ${trimmed}`;
  }
  const scopedBranches = branches
    .filter((branch) => branch.length > 0)
    .map((branch) => `${scopeToken} ${branch}`);
  return scopedBranches.length > 0 ? scopedBranches.join(' | ') : scopeToken;
}

export function composeBackendSearchQuery(
  rawQuery: string,
  scopedCategory: string,
  contentSubScope?: string | null,
  folderScopePath?: string | null,
): string {
  const trimmed = rawQuery.trim();
  const cleanFolderScope = normalizeFolderScopePath(folderScopePath);

  if (scopedCategory === 'content') {
    if (!trimmed) return '';
    let composed = trimmed;
    if (contentSubScope && contentSubScope !== 'all' && contentSubScope !== 'content') {
      const subPrefix = SEMANTIC_CATEGORY_BACKEND_PREFIX[contentSubScope];
      if (subPrefix && !detectExplicitCategoryFromQuery(trimmed)) {
        composed = `${subPrefix} ${trimmed}`;
      }
    }
    return cleanFolderScope ? applyFolderScopeToQuery(composed, cleanFolderScope) : composed;
  }

  if (scopedCategory === 'app' || scopedCategory === 'bookmark') {
    const explicit = detectExplicitCategoryFromQuery(trimmed);
    if (explicit === scopedCategory) return trimmed;
    const prefix = SEMANTIC_CATEGORY_BACKEND_PREFIX[scopedCategory];
    return trimmed ? `${prefix}${trimmed}` : prefix;
  }

  const explicit = trimmed ? detectExplicitCategoryFromQuery(trimmed) : null;
  if (
    explicit === 'app' ||
    explicit === 'bookmark' ||
    /^(?:cmd|command|set|setting|settings)[:\uFF1A]/i.test(trimmed)
  ) {
    return trimmed;
  }

  if (!trimmed) {
    if (!cleanFolderScope) {
      return '';
    }
    const macroPrefix = SEMANTIC_CATEGORY_BACKEND_PREFIX[scopedCategory];
    const base = macroPrefix ? macroPrefix : '';
    return applyFolderScopeToQuery(base, cleanFolderScope);
  }

  const macroPrefix = SEMANTIC_CATEGORY_BACKEND_PREFIX[scopedCategory];
  const base = !macroPrefix || explicit ? trimmed : `${macroPrefix} ${trimmed}`;
  return cleanFolderScope ? applyFolderScopeToQuery(base, cleanFolderScope) : base;
}

/**
 * 从原始查询文本中提取用于行高亮的核心关键词列表，剔除 `!` 排除项与已知冒号算子。
 */
export function parseQueryKeywords(query: string): string[] {
  const trimmed = query.trim();
  if (!trimmed) return [];

  const pushCleanedWords = (rawSegment: string, target: string[]) => {
    const unquoted = stripOuterPairedQuotes(rawSegment);
    for (const part of unquoted.split(/\s+/)) {
      const clean = part.replace(/[*?"]/g, '').trim();
      if (clean.length > 0 && !target.includes(clean)) {
        target.push(clean);
      }
    }
  };

  const tokens = tokenizeQueryQuoteAware(trimmed);
  const keywords: string[] = [];

  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    if (!token || token === '|') continue;
    // 剔除所有 ! 排除项（含 !"quoted phrase"）及独立逻辑连接符
    if (token.startsWith('!')) continue;
    if (token === 'NOT' || token === 'OR' || token === 'AND') continue;
    // 跳过盘符或盘符路径限定词（如 c:, D:\Work）
    if (/^[a-zA-Z]:(?:[\\/].*)?$/.test(token)) continue;

    const normalizedTok = normalizeOperatorFullwidthColon(token);
    const colonPos = normalizedTok.indexOf(':');
    if (colonPos > 0) {
      const prefix = normalizedTok.slice(0, colonPos).toLowerCase();
      const rest = normalizedTok.slice(colonPos + 1);
      if (FILTER_ONLY_KEYWORD_PREFIXES.has(prefix)) {
        continue;
      }
      if (VALUE_BEARING_KEYWORD_PREFIXES.has(prefix)) {
        if (rest.length > 0) {
          pushCleanedWords(rest, keywords);
        }
        continue;
      }
    }

    pushCleanedWords(token, keywords);
  }
  return keywords;
}

const KNOWN_SEARCH_CATEGORY_SET = new Set<string>(DEFAULT_SEARCH_CATEGORY_ORDER);
const PINNED_SEARCH_CATEGORY_SET = new Set<string>(PINNED_SEARCH_CATEGORY_IDS);

export function isPinnedSearchCategory(id: string): boolean {
  return PINNED_SEARCH_CATEGORY_SET.has(id);
}

/**
 * 规范化搜索分类顺序：
 *   1. 固定核心分类（仅「全部」）永远锁死在最左首位；
 *   2. 其余合法可排序分类（含「文档内容」）严格保留用户偏好顺序并去重；
 *   3. 兼容旧版偏好（曾将 content 锁定未写入数组）：若旧自定义顺序不含 content，平滑将其置于首位（紧随 all）且支持继续自由拖动；
 *   4. 任何其他缺失的默认/未来新增分类自动按官方默认顺序补齐至末尾。
 */
export function normalizeSearchCategoryOrder(rawOrder?: readonly string[] | null): SearchCategoryId[] {
  const custom: SearchCategoryId[] = [];
  if (Array.isArray(rawOrder)) {
    for (const item of rawOrder) {
      if (
        typeof item === 'string' &&
        KNOWN_SEARCH_CATEGORY_SET.has(item) &&
        !PINNED_SEARCH_CATEGORY_SET.has(item) &&
        !custom.includes(item as SearchCategoryId)
      ) {
        custom.push(item as SearchCategoryId);
      }
    }
  }
  if (custom.length > 0 && !custom.includes('content')) {
    custom.unshift('content');
  }
  for (const fallback of DEFAULT_CUSTOM_CATEGORY_ORDER) {
    if (!custom.includes(fallback)) {
      custom.push(fallback);
    }
  }
  return [...PINNED_SEARCH_CATEGORY_IDS, ...custom];
}

/**
 * 在非固定分类区段内移动单个分类位置：
 *   - 源分类或目标分类若为固定核心分类（all / content），直接拒绝变更并返回规范化原序；
 *   - 位置未实际变化时返回同一数组引用，避免多余渲染与落盘。
 */
export function reorderSearchCategories(
  currentOrder: readonly SearchCategoryId[],
  sourceId: SearchCategoryId,
  targetId: SearchCategoryId,
  side: 'before' | 'after',
): SearchCategoryId[] {
  const normalized = normalizeSearchCategoryOrder(currentOrder);
  if (
    sourceId === targetId ||
    isPinnedSearchCategory(sourceId) ||
    isPinnedSearchCategory(targetId)
  ) {
    return normalized;
  }

  const customOnly = normalized.filter((id) => !isPinnedSearchCategory(id));
  const withoutSource = customOnly.filter((id) => id !== sourceId);
  const targetIdx = withoutSource.indexOf(targetId);
  if (targetIdx < 0) return normalized;

  const insertIdx = side === 'after' ? targetIdx + 1 : targetIdx;
  const nextCustom = [...withoutSource];
  nextCustom.splice(insertIdx, 0, sourceId);

  const nextFull: SearchCategoryId[] = [...PINNED_SEARCH_CATEGORY_IDS, ...nextCustom];
  const unchanged = nextFull.every((id, idx) => id === normalized[idx]);
  return unchanged ? normalized : nextFull;
}

export function isDefaultSearchCategoryOrder(order: readonly string[]): boolean {
  if (order.length !== DEFAULT_SEARCH_CATEGORY_ORDER.length) return false;
  return DEFAULT_SEARCH_CATEGORY_ORDER.every((id, idx) => order[idx] === id);
}

export interface SearchHistoryRecord {
  search: string;
  searchCount: number;
  lastSearchDate: number;
}

/**
 * 搜索历史写入请求载荷单一事实源：
 * 同时携带 `query`（后端主协议键）与 `search`（兼容键），彻底杜绝前后端字段名漂移。
 */
export function buildRecordSearchPayload(term: string): { query: string; search: string } {
  const trimmed = term.trim();
  return { query: trimmed, search: trimmed };
}

/**
 * 搜索历史删除请求载荷单一事实源：
 * 同时携带 `search`（后端主协议键）与 `query`（兼容键）。
 */
export function buildRemoveSearchHistoryPayload(term: string): { search: string; query: string } {
  const trimmed = term.trim();
  return { search: trimmed, query: trimmed };
}

export interface ReconcileSearchHistoryResult {
  merged: SearchHistoryRecord[];
  confirmedTerms: string[];
  termsToBackfill: string[];
}

/**
 * 合并服务端权威搜索历史与本地离线/待同步历史：
 * - 优先保留服务端权威记录（过滤空项并按大小写不敏感去重）；
 * - 若存在服务端离线期间本地新增且尚未确认落盘的条目（unsyncedTerms），
 *   或首次对账时服务端为空但本地残留升级前未落盘的历史（allowEmptyRemoteMigration），
 *   则保留这些条目并返回 `termsToBackfill` 供上层在服务在线时静默补同步；
 * - 已被服务端确认落盘的条目返回在 `confirmedTerms` 中，供调用方从待同步集合清理。
 */
export function reconcileRemoteSearchHistory(
  localItems: readonly SearchHistoryRecord[],
  remoteItems: readonly SearchHistoryRecord[],
  unsyncedLowerTerms: ReadonlySet<string>,
  maxItems: number,
  options?: { allowEmptyRemoteMigration?: boolean },
): ReconcileSearchHistoryResult {
  const normalizedRemote: SearchHistoryRecord[] = [];
  const seenLower = new Set<string>();
  const confirmedTerms: string[] = [];

  for (const raw of remoteItems) {
    if (typeof raw?.search !== 'string') continue;
    const trimmed = raw.search.trim();
    if (!trimmed) continue;
    const key = trimmed.toLowerCase();
    if (seenLower.has(key)) continue;
    seenLower.add(key);
    if (unsyncedLowerTerms.has(key)) {
      confirmedTerms.push(key);
    }
    normalizedRemote.push({
      search: trimmed,
      searchCount: typeof raw.searchCount === 'number' && Number.isFinite(raw.searchCount) && raw.searchCount > 0
        ? raw.searchCount
        : 1,
      lastSearchDate: typeof raw.lastSearchDate === 'number' && Number.isFinite(raw.lastSearchDate)
        ? raw.lastSearchDate
        : 0,
    });
    if (normalizedRemote.length >= maxItems) break;
  }

  const preserveAllLocalForMigration =
    Boolean(options?.allowEmptyRemoteMigration) &&
    normalizedRemote.length === 0 &&
    localItems.length > 0;

  const pendingLocal: SearchHistoryRecord[] = [];
  const termsToBackfill: string[] = [];
  for (const item of localItems) {
    if (typeof item?.search !== 'string') continue;
    const trimmed = item.search.trim();
    if (!trimmed) continue;
    const key = trimmed.toLowerCase();
    if (seenLower.has(key)) continue;
    if (!preserveAllLocalForMigration && !unsyncedLowerTerms.has(key)) {
      continue;
    }
    seenLower.add(key);
    pendingLocal.push({
      search: trimmed,
      searchCount: typeof item.searchCount === 'number' && Number.isFinite(item.searchCount) && item.searchCount > 0
        ? item.searchCount
        : 1,
      lastSearchDate: typeof item.lastSearchDate === 'number' && Number.isFinite(item.lastSearchDate)
        ? item.lastSearchDate
        : 0,
    });
    termsToBackfill.push(trimmed);
  }

  const merged = [...pendingLocal, ...normalizedRemote].slice(0, maxItems);
  return { merged, confirmedTerms, termsToBackfill };
}
