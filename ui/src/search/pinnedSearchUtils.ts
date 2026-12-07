/* ─────────────────────────────────────────────────────────────────────────────
 * pinnedSearchUtils.ts — 首页固定常用搜索数据契约、持久化与排序纯函数 (SSOT)
 *
 * 持久化双通道策略:
 *   1. localStorage (tools3000_search_pinned_searches): 0ms 首帧同步渲染零闪烁；
 *   2. persistUiPreferencesPatch({ pinnedSearches }): 落盘 /search/uiPreferences，
 *      随配置云同步/导入导出保留，且严格遵守 DEMAND_START 绝不唤醒搜索服务。
 * ───────────────────────────────────────────────────────────────────────────── */

import { DEFAULT_SEARCH_CATEGORY_ORDER } from './searchConstants';
import type { PinnedSearchItem } from './searchTypes';
import { extractFolderScopeLabel, normalizeFolderScopePath } from './searchUtils';
import { safeStorageGetItem, safeStorageSetItem } from './storageUtils';

export const PINNED_SEARCHES_STORAGE_KEY = 'tools3000_search_pinned_searches';
export const PINNED_SEARCHES_MAX_ITEMS = 24;

const VALID_CATEGORY_IDS = new Set<string>(DEFAULT_SEARCH_CATEGORY_ORDER);

export function createPinnedSearchId(): string {
  return `pin_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`;
}

export function sanitizePinnedSearchItem(raw: unknown): PinnedSearchItem | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return null;
  }
  const rec = raw as Record<string, unknown>;
  const id = typeof rec.id === 'string' ? rec.id.trim() : '';
  const name = typeof rec.name === 'string' ? rec.name.trim() : '';
  const query = typeof rec.query === 'string' ? rec.query.trim() : '';
  if (!id || !name) {
    return null;
  }

  const rawFolder = typeof rec.folderScope === 'string' ? rec.folderScope.trim() : '';
  const normalizedFolder = rawFolder ? (normalizeFolderScopePath(rawFolder) || rawFolder) : '';
  const rawCategory = typeof rec.category === 'string' ? rec.category.trim() : '';
  const category = rawCategory && VALID_CATEGORY_IDS.has(rawCategory) && rawCategory !== 'all'
    ? rawCategory
    : undefined;
  const searchMode =
    rec.searchMode === 'content' || rec.searchMode === 'name'
      ? rec.searchMode
      : undefined;

  if (!query && !normalizedFolder && !category) {
    return null;
  }

  const item: PinnedSearchItem = {
    id,
    name: name.slice(0, 64),
    query: query.slice(0, 512),
  };
  if (normalizedFolder) {
    item.folderScope = normalizedFolder.slice(0, 512);
  }
  if (category) {
    item.category = category;
  }
  if (searchMode) {
    item.searchMode = searchMode;
  }
  return item;
}

export function normalizePinnedSearches(raw: unknown): PinnedSearchItem[] {
  if (!Array.isArray(raw)) {
    return [];
  }
  const result: PinnedSearchItem[] = [];
  const seenIds = new Set<string>();
  for (const entry of raw) {
    const clean = sanitizePinnedSearchItem(entry);
    if (!clean || seenIds.has(clean.id)) continue;
    seenIds.add(clean.id);
    result.push(clean);
    if (result.length >= PINNED_SEARCHES_MAX_ITEMS) {
      break;
    }
  }
  return result;
}

export function loadPinnedSearches(): PinnedSearchItem[] {
  const raw = safeStorageGetItem(PINNED_SEARCHES_STORAGE_KEY);
  if (!raw) return [];
  try {
    return normalizePinnedSearches(JSON.parse(raw));
  } catch {
    return [];
  }
}

export function savePinnedSearches(items: readonly PinnedSearchItem[]): void {
  const clean = normalizePinnedSearches(items);
  safeStorageSetItem(PINNED_SEARCHES_STORAGE_KEY, JSON.stringify(clean));
}

export function upsertPinnedSearch(
  list: readonly PinnedSearchItem[],
  draft: Omit<PinnedSearchItem, 'id'> & { id?: string },
): PinnedSearchItem[] {
  const targetId = draft.id?.trim() || createPinnedSearchId();
  const sanitized = sanitizePinnedSearchItem({ ...draft, id: targetId });
  if (!sanitized) {
    return [...list];
  }
  const existingIdx = list.findIndex((item) => item.id === sanitized.id);
  if (existingIdx >= 0) {
    const next = [...list];
    next[existingIdx] = sanitized;
    return normalizePinnedSearches(next);
  }
  return normalizePinnedSearches([...list, sanitized]);
}

export function removePinnedSearch(
  list: readonly PinnedSearchItem[],
  id: string,
): PinnedSearchItem[] {
  return list.filter((item) => item.id !== id);
}

export function reorderPinnedSearches(
  list: readonly PinnedSearchItem[],
  fromIndex: number,
  toIndex: number,
): PinnedSearchItem[] {
  if (
    fromIndex === toIndex ||
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= list.length ||
    toIndex >= list.length
  ) {
    return [...list];
  }
  const next = [...list];
  const [moved] = next.splice(fromIndex, 1);
  next.splice(toIndex, 0, moved);
  return next;
}

export function findMatchingPinnedSearch(
  list: readonly PinnedSearchItem[],
  current: {
    query: string;
    folderScope?: string | null;
    category?: string | null;
    searchMode?: 'name' | 'content';
  },
): PinnedSearchItem | undefined {
  const curQuery = current.query.trim().toLowerCase();
  const curFolder = (current.folderScope ? (normalizeFolderScopePath(current.folderScope) || current.folderScope.trim()) : '').toLowerCase();
  const curCat = current.category && current.category !== 'all' ? current.category : '';
  const curMode = current.searchMode === 'content' || curCat === 'content' ? 'content' : 'name';

  return list.find((item) => {
    const itemQuery = item.query.trim().toLowerCase();
    const itemFolder = (item.folderScope ? (normalizeFolderScopePath(item.folderScope) || item.folderScope.trim()) : '').toLowerCase();
    const itemCat = item.category && item.category !== 'all' ? item.category : '';
    const itemMode = item.searchMode === 'content' || itemCat === 'content' ? 'content' : 'name';
    return (
      itemQuery === curQuery &&
      itemFolder === curFolder &&
      itemCat === curCat &&
      itemMode === curMode
    );
  });
}

export function buildSuggestedPinnedSearchName(params: {
  query: string;
  folderScope?: string | null;
  categoryLabel?: string;
}): string {
  const cleanQuery = params.query.trim();
  const folderLabel = params.folderScope ? extractFolderScopeLabel(params.folderScope) : '';
  if (cleanQuery && folderLabel) {
    return `${folderLabel} · ${cleanQuery}`.slice(0, 48);
  }
  if (cleanQuery) {
    return cleanQuery.slice(0, 48);
  }
  if (folderLabel) {
    return folderLabel.slice(0, 48);
  }
  return (params.categoryLabel || '').slice(0, 48);
}
