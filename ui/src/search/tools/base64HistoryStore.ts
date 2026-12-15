import {
  safeStorageGetItem,
  safeStorageGetJsonArray,
  safeStorageRemoveItem,
  safeStorageSetItem,
} from '../storageUtils';
import { buildJsonPreviewSnippet, formatByteSize, utf8ByteLength } from './jsonFormatterEngine';
import { decodeBase64Input } from './base64Engine';

export interface Base64HistoryEntry {
  id: string;
  base64: string;
  plainPreview: string;
  summary: string;
  byteSize: number;
  updatedAt: number;
  pinned: boolean;
}

export interface SaveBase64HistoryResult {
  entries: Base64HistoryEntry[];
  saved: boolean;
  skippedReason?: 'empty' | 'too_large';
}

export const BASE64_HISTORY_STORAGE_KEY = 'tools3000.search.base64Tool.history.v1';
export const BASE64_DRAFT_STORAGE_KEY = 'tools3000.search.base64Tool.draft.v1';

export const MAX_UNPINNED_BASE64_HISTORY = 20;
export const MAX_SINGLE_BASE64_HISTORY_BYTES = 256 * 1024; // 256 KB
export const MAX_TOTAL_BASE64_HISTORY_BYTES = 1500 * 1024; // 1.5 MB

function isBase64HistoryEntry(value: unknown): value is Base64HistoryEntry {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const c = value as Record<string, unknown>;
  return (
    typeof c.id === 'string' &&
    c.id.length > 0 &&
    typeof c.base64 === 'string' &&
    typeof c.plainPreview === 'string' &&
    typeof c.summary === 'string' &&
    typeof c.byteSize === 'number' &&
    Number.isFinite(c.byteSize) &&
    typeof c.updatedAt === 'number' &&
    Number.isFinite(c.updatedAt) &&
    typeof c.pinned === 'boolean'
  );
}

function sortEntries(entries: Base64HistoryEntry[]): Base64HistoryEntry[] {
  return [...entries].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    return b.updatedAt - a.updatedAt;
  });
}

function pruneEntries(entries: Base64HistoryEntry[]): Base64HistoryEntry[] {
  const sorted = sortEntries(entries);
  const pinned: Base64HistoryEntry[] = [];
  const unpinned: Base64HistoryEntry[] = [];

  for (const item of sorted) {
    if (item.pinned) {
      pinned.push(item);
    } else if (unpinned.length < MAX_UNPINNED_BASE64_HISTORY) {
      unpinned.push(item);
    }
  }

  let combined = [...pinned, ...unpinned];
  let totalBytes = combined.reduce((sum, item) => sum + item.byteSize, 0);

  while (totalBytes > MAX_TOTAL_BASE64_HISTORY_BYTES && combined.length > 1) {
    let victimIdx = -1;
    for (let i = combined.length - 1; i >= 0; i -= 1) {
      if (!combined[i].pinned) {
        victimIdx = i;
        break;
      }
    }
    if (victimIdx < 0) victimIdx = combined.length - 1;
    totalBytes -= combined[victimIdx].byteSize;
    combined = combined.filter((_, index) => index !== victimIdx);
  }

  return combined;
}

function persistEntries(entries: Base64HistoryEntry[]): Base64HistoryEntry[] {
  const pruned = pruneEntries(entries);
  safeStorageSetItem(BASE64_HISTORY_STORAGE_KEY, JSON.stringify(pruned));
  return pruned;
}

export function loadBase64History(): Base64HistoryEntry[] {
  const loaded = safeStorageGetJsonArray<Base64HistoryEntry>(
    BASE64_HISTORY_STORAGE_KEY,
    isBase64HistoryEntry,
    [],
  );
  return sortEntries(loaded);
}

export function saveBase64HistoryEntry(
  rawBase64: string,
  now = Date.now(),
): SaveBase64HistoryResult {
  const trimmed = rawBase64.trim();
  const current = loadBase64History();
  if (!trimmed) {
    return { entries: current, saved: false, skippedReason: 'empty' };
  }

  const byteSize = utf8ByteLength(trimmed);
  if (byteSize > MAX_SINGLE_BASE64_HISTORY_BYTES) {
    return { entries: current, saved: false, skippedReason: 'too_large' };
  }

  const decoded = decodeBase64Input(trimmed);
  const summary = decoded.ok
    ? decoded.magic
      ? `${decoded.magic.label} · ${formatByteSize(decoded.byteSize)}`
      : `${decoded.variant === 'url_safe' ? 'URL-Safe' : 'UTF-8'} · ${formatByteSize(decoded.byteSize)}`
    : `Base64 · ${formatByteSize(byteSize)}`;

  const plainPreview =
    decoded.ok && decoded.text
      ? buildJsonPreviewSnippet(decoded.text, 84)
      : buildJsonPreviewSnippet(trimmed, 84);

  const existing = current.find((item) => item.base64 === trimmed);
  const nextEntry: Base64HistoryEntry = existing
    ? {
        ...existing,
        plainPreview,
        summary,
        byteSize,
        updatedAt: now,
      }
    : {
        id: `b64-${now.toString(36)}-${Math.random().toString(36).slice(2, 7)}`,
        base64: trimmed,
        plainPreview,
        summary,
        byteSize,
        updatedAt: now,
        pinned: false,
      };

  const remaining = current.filter((item) => item.id !== nextEntry.id);
  const savedEntries = persistEntries([nextEntry, ...remaining]);
  return { entries: savedEntries, saved: true };
}

export function togglePinBase64HistoryEntry(id: string): Base64HistoryEntry[] {
  const current = loadBase64History();
  const updated = current.map((item) =>
    item.id === id ? { ...item, pinned: !item.pinned } : item,
  );
  return persistEntries(updated);
}

export function deleteBase64HistoryEntry(id: string): Base64HistoryEntry[] {
  const current = loadBase64History();
  const updated = current.filter((item) => item.id !== id);
  return persistEntries(updated);
}

export function clearUnpinnedBase64History(): Base64HistoryEntry[] {
  const current = loadBase64History();
  const kept = current.filter((item) => item.pinned);
  if (kept.length === 0) {
    safeStorageRemoveItem(BASE64_HISTORY_STORAGE_KEY);
    return [];
  }
  return persistEntries(kept);
}

export function loadBase64Draft(): string {
  const draft = safeStorageGetItem(BASE64_DRAFT_STORAGE_KEY);
  return typeof draft === 'string' ? draft : '';
}

export function saveBase64Draft(rawBase64: string): void {
  const trimmed = rawBase64.trim();
  if (!trimmed) {
    safeStorageRemoveItem(BASE64_DRAFT_STORAGE_KEY);
    return;
  }
  if (utf8ByteLength(trimmed) > MAX_SINGLE_BASE64_HISTORY_BYTES) {
    return;
  }
  safeStorageSetItem(BASE64_DRAFT_STORAGE_KEY, trimmed);
}
