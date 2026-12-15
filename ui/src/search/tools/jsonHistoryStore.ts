import {
  safeStorageGetItem,
  safeStorageGetJsonArray,
  safeStorageRemoveItem,
  safeStorageSetItem,
} from '../storageUtils';
import {
  buildJsonPreviewSnippet,
  formatByteSize,
  parseJsonForFormatting,
  summarizeJsonValue,
  utf8ByteLength,
} from './jsonFormatterEngine';

export interface JsonHistoryEntry {
  id: string;
  content: string;
  preview: string;
  summary: string;
  byteSize: number;
  updatedAt: number;
  pinned: boolean;
}

export interface SaveJsonHistoryResult {
  entries: JsonHistoryEntry[];
  saved: boolean;
  skippedReason?: 'empty' | 'too_large';
}

export const JSON_HISTORY_STORAGE_KEY = 'tools3000.search.jsonTool.history.v1';
export const JSON_DRAFT_STORAGE_KEY = 'tools3000.search.jsonTool.draft.v1';

export const MAX_UNPINNED_HISTORY_ENTRIES = 20;
export const MAX_SINGLE_HISTORY_ENTRY_BYTES = 256 * 1024; // 256 KB
export const MAX_TOTAL_HISTORY_BYTES = 1500 * 1024; // 1.5 MB

function isJsonHistoryEntry(value: unknown): value is JsonHistoryEntry {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const candidate = value as Record<string, unknown>;
  return (
    typeof candidate.id === 'string' &&
    candidate.id.length > 0 &&
    typeof candidate.content === 'string' &&
    typeof candidate.preview === 'string' &&
    typeof candidate.summary === 'string' &&
    typeof candidate.byteSize === 'number' &&
    Number.isFinite(candidate.byteSize) &&
    typeof candidate.updatedAt === 'number' &&
    Number.isFinite(candidate.updatedAt) &&
    typeof candidate.pinned === 'boolean'
  );
}

function sortHistoryEntries(entries: JsonHistoryEntry[]): JsonHistoryEntry[] {
  return [...entries].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    return b.updatedAt - a.updatedAt;
  });
}

function pruneHistoryEntries(entries: JsonHistoryEntry[]): JsonHistoryEntry[] {
  const sorted = sortHistoryEntries(entries);
  const pinned: JsonHistoryEntry[] = [];
  const unpinned: JsonHistoryEntry[] = [];

  for (const item of sorted) {
    if (item.pinned) {
      pinned.push(item);
    } else if (unpinned.length < MAX_UNPINNED_HISTORY_ENTRIES) {
      unpinned.push(item);
    }
  }

  let combined = [...pinned, ...unpinned];
  let totalBytes = combined.reduce((sum, item) => sum + item.byteSize, 0);

  // 超出总存储预算时优先淘汰最旧的非收藏项
  while (totalBytes > MAX_TOTAL_HISTORY_BYTES && combined.length > 1) {
    let victimIdx = -1;
    for (let i = combined.length - 1; i >= 0; i -= 1) {
      if (!combined[i].pinned) {
        victimIdx = i;
        break;
      }
    }
    if (victimIdx < 0) {
      victimIdx = combined.length - 1;
    }
    totalBytes -= combined[victimIdx].byteSize;
    combined = combined.filter((_, index) => index !== victimIdx);
  }

  return combined;
}

function persistHistory(entries: JsonHistoryEntry[]): JsonHistoryEntry[] {
  const pruned = pruneHistoryEntries(entries);
  safeStorageSetItem(JSON_HISTORY_STORAGE_KEY, JSON.stringify(pruned));
  return pruned;
}

export function loadJsonHistory(): JsonHistoryEntry[] {
  const loaded = safeStorageGetJsonArray<JsonHistoryEntry>(
    JSON_HISTORY_STORAGE_KEY,
    isJsonHistoryEntry,
    [],
  );
  return sortHistoryEntries(loaded);
}

export function saveJsonHistoryEntry(
  rawContent: string,
  now = Date.now(),
): SaveJsonHistoryResult {
  const trimmed = rawContent.trim();
  const current = loadJsonHistory();
  if (!trimmed) {
    return { entries: current, saved: false, skippedReason: 'empty' };
  }

  const byteSize = utf8ByteLength(trimmed);
  if (byteSize > MAX_SINGLE_HISTORY_ENTRY_BYTES) {
    return { entries: current, saved: false, skippedReason: 'too_large' };
  }

  const parsed = parseJsonForFormatting(trimmed);
  const summary = parsed.ok
    ? summarizeJsonValue(parsed.value, byteSize)
    : `Invalid JSON · ${formatByteSize(byteSize)}`;
  const preview = buildJsonPreviewSnippet(trimmed);

  const existing = current.find((item) => item.content === trimmed);
  const nextEntry: JsonHistoryEntry = existing
    ? {
        ...existing,
        preview,
        summary,
        byteSize,
        updatedAt: now,
      }
    : {
        id: `json-${now.toString(36)}-${Math.random().toString(36).slice(2, 7)}`,
        content: trimmed,
        preview,
        summary,
        byteSize,
        updatedAt: now,
        pinned: false,
      };

  const remaining = current.filter((item) => item.id !== nextEntry.id);
  const savedEntries = persistHistory([nextEntry, ...remaining]);
  return { entries: savedEntries, saved: true };
}

export function togglePinJsonHistoryEntry(id: string): JsonHistoryEntry[] {
  const current = loadJsonHistory();
  const updated = current.map((item) =>
    item.id === id ? { ...item, pinned: !item.pinned } : item,
  );
  return persistHistory(updated);
}

export function deleteJsonHistoryEntry(id: string): JsonHistoryEntry[] {
  const current = loadJsonHistory();
  const updated = current.filter((item) => item.id !== id);
  return persistHistory(updated);
}

export function clearUnpinnedJsonHistory(): JsonHistoryEntry[] {
  const current = loadJsonHistory();
  const kept = current.filter((item) => item.pinned);
  if (kept.length === 0) {
    safeStorageRemoveItem(JSON_HISTORY_STORAGE_KEY);
    return [];
  }
  return persistHistory(kept);
}

export function loadJsonDraft(): string {
  const draft = safeStorageGetItem(JSON_DRAFT_STORAGE_KEY);
  return typeof draft === 'string' ? draft : '';
}

export function saveJsonDraft(rawContent: string): void {
  const trimmed = rawContent.trim();
  if (!trimmed) {
    safeStorageRemoveItem(JSON_DRAFT_STORAGE_KEY);
    return;
  }
  if (utf8ByteLength(trimmed) > MAX_SINGLE_HISTORY_ENTRY_BYTES) {
    return;
  }
  safeStorageSetItem(JSON_DRAFT_STORAGE_KEY, trimmed);
}
