import { describe, expect, it } from 'vitest';
import {
  buildRecordSearchPayload,
  buildRemoveSearchHistoryPayload,
  reconcileRemoteSearchHistory,
  type SearchHistoryRecord,
} from './searchUtils';

describe('search history protocol & reconciliation regression guards', () => {
  it('builds dual-key record/remove payloads containing both query and search fields', () => {
    expect(buildRecordSearchPayload('  测试.docx  ')).toEqual({
      query: '测试.docx',
      search: '测试.docx',
    });
    expect(buildRemoveSearchHistoryPayload('  测试.docx  ')).toEqual({
      search: '测试.docx',
      query: '测试.docx',
    });
  });

  it('preserves local cached history and queues backfill when migrating from empty remote history on first reconcile', () => {
    const localItems: SearchHistoryRecord[] = [
      { search: '测试.docx', searchCount: 2, lastSearchDate: 2000 },
      { search: '方案.pdf', searchCount: 1, lastSearchDate: 1000 },
    ];
    const result = reconcileRemoteSearchHistory(
      localItems,
      [],
      new Set<string>(),
      25,
      { allowEmptyRemoteMigration: true },
    );

    expect(result.merged.map((item) => item.search)).toEqual(['测试.docx', '方案.pdf']);
    expect(result.termsToBackfill).toEqual(['测试.docx', '方案.pdf']);
    expect(result.confirmedTerms).toEqual([]);
  });

  it('clears cleanly when remote is empty after explicit clear or post-reconcile with no unsynced items', () => {
    const localItems: SearchHistoryRecord[] = [
      { search: 'old-term', searchCount: 1, lastSearchDate: 1000 },
    ];
    const result = reconcileRemoteSearchHistory(
      localItems,
      [],
      new Set<string>(),
      25,
      { allowEmptyRemoteMigration: false },
    );

    expect(result.merged).toEqual([]);
    expect(result.termsToBackfill).toEqual([]);
  });

  it('preserves unsynced offline entries alongside authoritative remote history and confirms synced ones', () => {
    const localItems: SearchHistoryRecord[] = [
      { search: 'OfflineQuery', searchCount: 1, lastSearchDate: 3000 },
      { search: 'SyncedQuery', searchCount: 1, lastSearchDate: 2000 },
    ];
    const remoteItems: SearchHistoryRecord[] = [
      { search: 'SyncedQuery', searchCount: 3, lastSearchDate: 2500 },
      { search: 'RemoteOnly', searchCount: 2, lastSearchDate: 1500 },
    ];
    const unsynced = new Set<string>(['offlinequery', 'syncedquery']);

    const result = reconcileRemoteSearchHistory(localItems, remoteItems, unsynced, 25);

    expect(result.merged.map((item) => item.search)).toEqual([
      'OfflineQuery',
      'SyncedQuery',
      'RemoteOnly',
    ]);
    expect(result.confirmedTerms).toEqual(['syncedquery']);
    expect(result.termsToBackfill).toEqual(['OfflineQuery']);
  });
});
