/* ─────────────────────────────────────────────────────────────────────────────
 * searchShortcuts.ts — 搜索窗口内上下文快捷键单一事实源 (SSOT)
 *
 * 与「全局快捷键 (hotkeyCatalog.ts)」严格分层隔离:
 *   - 仅在搜索窗口（或由搜索唤起的 QuickLook 预览窗）处于活跃状态期间生效；
 *   - 不注册 Windows 系统全局热键，绝不与其他软件产生全局冲突；
 *   - 默认值与 C++ src/search/SearchPlugin.cpp (/search/previewShortcut) 1:1 绝对一致。
 * ───────────────────────────────────────────────────────────────────────────── */

export const DEFAULT_SEARCH_PREVIEW_SHORTCUT = 'Alt+P';
export const LEGACY_DEFAULT_SEARCH_PREVIEW_SHORTCUT = 'Alt+Space';

/** 搜索窗口内固定的核心键位（用于上下文域内温和冲突提示） */
const SEARCH_FIXED_RESERVED_COMBOS: ReadonlySet<string> = new Set([
  'enter',
  'ctrl+enter',
  'esc',
  'escape',
  'ctrl+c',
  'ctrl+shift+c',
  'ctrl+e',
  'f5',
  'ctrl+r',
  'f2',
  'f11',
]);

export interface ParsedSearchShortcut {
  readonly ctrl: boolean;
  readonly alt: boolean;
  readonly shift: boolean;
  readonly meta: boolean;
  readonly key: string;
}

export function normalizeSearchShortcut(raw?: string | null): string {
  if (typeof raw !== 'string') return DEFAULT_SEARCH_PREVIEW_SHORTCUT;
  return raw.trim();
}

/**
 * 解析本地缓存的搜索预览快捷键：
 * 若旧版 localStorage 残留未标记自定义的历史默认 "Alt+Space"，冷启动首帧即平滑回落为 "Alt+P"，
 * 避免与全局 Toggle Search ("Alt+Space") 撞车；后端权威配置返回后再次同步覆写。
 */
export function resolveCachedSearchPreviewShortcut(
  cached: string | null,
  customizedFlag: string | null,
): string {
  if (cached === null) return DEFAULT_SEARCH_PREVIEW_SHORTCUT;
  const trimmed = cached.trim();
  if (
    customizedFlag !== 'true' &&
    trimmed.toLowerCase() === LEGACY_DEFAULT_SEARCH_PREVIEW_SHORTCUT.toLowerCase()
  ) {
    return DEFAULT_SEARCH_PREVIEW_SHORTCUT;
  }
  return trimmed;
}

export function isReservedSearchShortcut(shortcut?: string | null): boolean {
  const norm = (shortcut ?? '').trim().toLowerCase();
  if (!norm) return false;
  return SEARCH_FIXED_RESERVED_COMBOS.has(norm);
}

function normalizeEventKeyToken(event: Pick<KeyboardEvent, 'key' | 'code'>): string {
  const code = event.code || '';
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code.toUpperCase();
  if (code === 'Space' || event.key === ' ') return 'SPACE';
  if (/^Key([A-Z])$/.test(code)) return code.slice(3).toUpperCase();
  if (/^Digit([0-9])$/.test(code)) return code.slice(5);

  const key = (event.key || '').trim();
  if (!key) return '';
  if (/^f([1-9]|1[0-9]|2[0-4])$/i.test(key)) return key.toUpperCase();
  if (key.length === 1) return key.toUpperCase();
  const lower = key.toLowerCase();
  if (lower === 'escape' || lower === 'esc') return 'ESC';
  if (lower === 'enter' || lower === 'return') return 'ENTER';
  if (lower === 'tab') return 'TAB';
  if (lower === 'backspace') return 'BACKSPACE';
  if (lower === 'delete' || lower === 'del') return 'DELETE';
  if (lower === 'insert' || lower === 'ins') return 'INSERT';
  if (lower === 'home') return 'HOME';
  if (lower === 'end') return 'END';
  if (lower === 'pageup') return 'PAGEUP';
  if (lower === 'pagedown') return 'PAGEDOWN';
  return key.toUpperCase();
}

function normalizeConfigKeyToken(token: string): string {
  const t = token.trim();
  if (!t) return '';
  const lower = t.toLowerCase();
  if (lower === 'space' || lower === 'spacebar') return 'SPACE';
  if (lower === 'escape' || lower === 'esc') return 'ESC';
  if (lower === 'enter' || lower === 'return') return 'ENTER';
  if (lower === 'del' || lower === 'delete') return 'DELETE';
  if (lower === 'ins' || lower === 'insert') return 'INSERT';
  if (lower === 'pgup' || lower === 'pageup') return 'PAGEUP';
  if (lower === 'pgdn' || lower === 'pagedown') return 'PAGEDOWN';
  return t.toUpperCase();
}

export function parseSearchShortcut(shortcut?: string | null): ParsedSearchShortcut | null {
  const raw = (shortcut ?? '').trim();
  if (!raw) return null;

  let ctrl = false;
  let alt = false;
  let shift = false;
  let meta = false;
  let mainKey = '';

  for (const part of raw.split('+').map((p) => p.trim()).filter(Boolean)) {
    const lower = part.toLowerCase();
    if (lower === 'ctrl' || lower === 'control') {
      ctrl = true;
    } else if (lower === 'alt') {
      alt = true;
    } else if (lower === 'shift') {
      shift = true;
    } else if (lower === 'win' || lower === 'meta' || lower === 'super' || lower === 'cmd') {
      meta = true;
    } else {
      mainKey = normalizeConfigKeyToken(part);
    }
  }

  if (!mainKey) return null;
  // 严禁抢占系统输入法切换热键 Ctrl+Space
  if (ctrl && !alt && !shift && !meta && mainKey === 'SPACE') return null;

  return { ctrl, alt, shift, meta, key: mainKey };
}

export function matchesSearchShortcutEvent(
  event: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>,
  shortcut?: string | null,
): boolean {
  const parsed = parseSearchShortcut(shortcut);
  if (!parsed) return false;
  if (
    Boolean(event.ctrlKey) !== parsed.ctrl ||
    Boolean(event.altKey) !== parsed.alt ||
    Boolean(event.shiftKey) !== parsed.shift ||
    Boolean(event.metaKey) !== parsed.meta
  ) {
    return false;
  }
  return normalizeEventKeyToken(event) === parsed.key;
}
