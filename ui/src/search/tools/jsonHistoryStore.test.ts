// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  clearUnpinnedJsonHistory,
  deleteJsonHistoryEntry,
  loadJsonDraft,
  loadJsonHistory,
  MAX_SINGLE_HISTORY_ENTRY_BYTES,
  MAX_UNPINNED_HISTORY_ENTRIES,
  saveJsonDraft,
  saveJsonHistoryEntry,
  togglePinJsonHistoryEntry,
} from './jsonHistoryStore';

describe('jsonHistoryStore', () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it('saves, deduplicates, and sorts JSON history entries newest-first', () => {
    const first = saveJsonHistoryEntry('{"a":1}', 1000);
    expect(first.saved).toBe(true);
    expect(first.entries).toHaveLength(1);

    const second = saveJsonHistoryEntry('{"b":2}', 2000);
    expect(second.entries).toHaveLength(2);
    expect(second.entries[0].content).toBe('{"b":2}');

    // 重复保存第一条应去重并置顶
    const dedup = saveJsonHistoryEntry('{"a":1}', 3000);
    expect(dedup.entries).toHaveLength(2);
    expect(dedup.entries[0].content).toBe('{"a":1}');
    expect(dedup.entries[0].updatedAt).toBe(3000);
  });

  it('keeps pinned entries on top and preserves them when clearing unpinned history', () => {
    saveJsonHistoryEntry('{"first":1}', 1000);
    saveJsonHistoryEntry('{"second":2}', 2000);
    const list = loadJsonHistory();
    const olderId = list[1].id;

    const pinnedList = togglePinJsonHistoryEntry(olderId);
    expect(pinnedList[0].id).toBe(olderId);
    expect(pinnedList[0].pinned).toBe(true);

    const afterClear = clearUnpinnedJsonHistory();
    expect(afterClear).toHaveLength(1);
    expect(afterClear[0].id).toBe(olderId);

    const afterDelete = deleteJsonHistoryEntry(olderId);
    expect(afterDelete).toHaveLength(0);
  });

  it('caps unpinned entries and skips payloads larger than single-entry limit', () => {
    for (let i = 0; i < MAX_UNPINNED_HISTORY_ENTRIES + 5; i += 1) {
      saveJsonHistoryEntry(`{"idx":${i}}`, 1000 + i);
    }
    expect(loadJsonHistory()).toHaveLength(MAX_UNPINNED_HISTORY_ENTRIES);

    const oversized = `{"big":"${'x'.repeat(MAX_SINGLE_HISTORY_ENTRY_BYTES + 100)}"}`;
    const res = saveJsonHistoryEntry(oversized, 99999);
    expect(res.saved).toBe(false);
    expect(res.skippedReason).toBe('too_large');
  });

  it('persists and restores draft content across sessions', () => {
    saveJsonDraft('{"draft":true}');
    expect(loadJsonDraft()).toBe('{"draft":true}');

    saveJsonDraft('');
    expect(loadJsonDraft()).toBe('');
  });
});
