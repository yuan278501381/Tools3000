/* @vitest-environment jsdom */

import { beforeEach, describe, expect, it, vi } from 'vitest';
import { safeStorageGetItem, safeStorageSetItem } from './storageUtils';

describe('search/storageUtils (#59 zero redundant disk writes)', () => {
  beforeEach(() => {
    window.localStorage.clear();
    vi.restoreAllMocks();
  });

  it('skips localStorage.setItem when value is unchanged', () => {
    const setSpy = vi.spyOn(Storage.prototype, 'setItem');

    safeStorageSetItem('t3k.search.sort', 'relevance');
    expect(setSpy).toHaveBeenCalledTimes(1);
    expect(safeStorageGetItem('t3k.search.sort')).toBe('relevance');

    // 写入相同值：必须直接短路，避免触发 Chromium LevelDB 冗余写盘
    safeStorageSetItem('t3k.search.sort', 'relevance');
    safeStorageSetItem('t3k.search.sort', 'relevance');
    expect(setSpy).toHaveBeenCalledTimes(1);

    // 写入新值：正常更新落盘
    safeStorageSetItem('t3k.search.sort', 'modified');
    expect(setSpy).toHaveBeenCalledTimes(2);
    expect(safeStorageGetItem('t3k.search.sort')).toBe('modified');
  });
});
