import type { SearchResult } from './searchTypes';
import { safeStorageGetJsonArray } from './storageUtils';

export interface LocalLaunch {
  name: string;
  keyword: string;
  path: string;
}

export const launchStorageKey = 'tools3000_search_local_launch';

export function isLocalLaunch(value: unknown): value is LocalLaunch {
  if (!value || typeof value !== 'object') return false;
  const item = value as Partial<LocalLaunch>;
  return typeof item.name === 'string' && !!item.name.trim()
    && typeof item.keyword === 'string' && !!item.keyword.trim()
    && typeof item.path === 'string' && /^[a-z]:\\[^:*?"<>|\r\n]+\.(exe|lnk)$/i.test(item.path);
}

export function loadLaunches() {
  return safeStorageGetJsonArray(launchStorageKey, isLocalLaunch, []);
}

export function matchLaunch(items: LocalLaunch[], query: string) {
  const keyword = query.trim().toLowerCase();
  return items.find(item => item.keyword.trim().toLowerCase() === keyword);
}

export function prioritizeLaunch(results: SearchResult[], launch?: LocalLaunch): SearchResult[] {
  if (!launch) return results;
  const path = launch.path.toLowerCase();
  return [
    { name: launch.name, path: launch.path, resultType: 'app', isDirectory: false, exactAliasMatch: true },
    ...results.filter(item => item.path.toLowerCase() !== path),
  ];
}
