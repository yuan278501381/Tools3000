// ─────────────────────────────────────────────────────────────────────────────
// hotkeyConflictI18n.ts — 后端快捷键冲突/格式错误文案实时国际化映射
//
// 兜底翻译历史 C++ HotkeyManager / MessageBridge 返回的固定中文冲突与错误提示，
// 并实时翻译冲突目标中的内置快捷键名称，确保 16 语种下零中文泄漏。
// ─────────────────────────────────────────────────────────────────────────────

import type { TFunction } from 'i18next';
import { resolveHotkeyLabel } from '../config/hotkeyCatalog';

const LEGACY_HOTKEY_ERROR_MAP: Record<string, { key: string; fallback: string }> = {
  '\u65e0\u6548\u7684\u5feb\u6377\u952e\u683c\u5f0f': {
    key: 'hotkey.errInvalidFormat',
    fallback: 'Invalid shortcut format',
  },
  'invalid hotkey': {
    key: 'hotkey.errInvalidFormat',
    fallback: 'Invalid shortcut format',
  },
  'invalid shortcut format': {
    key: 'hotkey.errInvalidFormat',
    fallback: 'Invalid shortcut format',
  },
  '\u5feb\u6377\u952e\u5df2\u88ab\u5360\u7528': {
    key: 'hotkey.errOccupied',
    fallback: 'Shortcut is already in use',
  },
  'shortcut is already in use': {
    key: 'hotkey.errOccupied',
    fallback: 'Shortcut is already in use',
  },
  '\u5feb\u6377\u952e\u5df2\u88ab\u5176\u4ed6\u7a0b\u5e8f\u6216\u7cfb\u7edf\u5360\u7528': {
    key: 'hotkey.errOccupiedExternal',
    fallback: 'Shortcut is occupied by another app or the system',
  },
  '\u5df2\u88ab\u7b2c\u4e09\u65b9\u8f6f\u4ef6\u6216\u7cfb\u7edf\u5feb\u6377\u952e\u5360\u7528': {
    key: 'hotkey.errOccupiedExternal',
    fallback: 'Shortcut is occupied by another app or the system',
  },
  '\u5df2\u88ab\u7b2c\u4e09\u65b9\u5e94\u7528\u7a0b\u5e8f\u6216\u7cfb\u7edf\u5feb\u6377\u952e\u5360\u7528': {
    key: 'hotkey.errOccupiedExternal',
    fallback: 'Shortcut is occupied by another app or the system',
  },
  'shortcut is occupied by another app or the system': {
    key: 'hotkey.errOccupiedExternal',
    fallback: 'Shortcut is occupied by another app or the system',
  },
  '\u5b57\u6bcd\u4e0e\u7b26\u53f7\u952e\u8bf7\u642d\u914d ctrl\u3001alt \u6216 win \u4f7f\u7528': {
    key: 'hotkey.needModifier',
    fallback: 'Letters and symbols must be used with Ctrl, Alt, or Win',
  },
  'win+l \u4e3a\u7cfb\u7edf\u9501\u5c4f\u4fdd\u7559\u952e\uff0c\u4e0d\u53ef\u8986\u76d6': {
    key: 'hotkey.errWinLReserved',
    fallback: 'Win+L is reserved by Windows for locking the screen',
  },
  '\u65e0\u6cd5\u5728\u7a97\u53e3\u7ebf\u7a0b\u68c0\u67e5\u5feb\u6377\u952e\u51b2\u7a81': {
    key: 'hotkey.errCheckUnavailable',
    fallback: 'Unable to check shortcut conflict on the window thread',
  },
};

const INTERNAL_CONFLICT_PATTERN = /^\u4e0e(?:\u63d2\u4ef6\/\u529f\u80fd\s*)?\[([^\]]+)\]\s*\u51b2\u7a81$/;

function localizeTargetList(rawTargets: string, t: TFunction): string {
  return rawTargets
    .split(/[,，、;]+/)
    .map((part) => part.trim())
    .filter(Boolean)
    .map((name) => resolveHotkeyLabel(t, name))
    .join(', ');
}

export function localizeHotkeyConflictMessage(
  rawMessage: string | undefined,
  t: TFunction,
  conflictType?: string,
): string {
  const trimmed = (rawMessage ?? '').trim();
  if (trimmed) {
    const exact = LEGACY_HOTKEY_ERROR_MAP[trimmed.toLowerCase()];
    if (exact) {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      return String(t(exact.key as any, exact.fallback));
    }
    const internalMatch = INTERNAL_CONFLICT_PATTERN.exec(trimmed);
    if (internalMatch) {
      const target = localizeTargetList(internalMatch[1], t);
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      return String(t('hotkey.errConflictWith' as any, {
        target,
        defaultValue: `Conflicts with ${target}`,
      }));
    }
    return trimmed;
  }
  if (conflictType === 'invalid') {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    return String(t('hotkey.errInvalidFormat' as any, 'Invalid shortcut format'));
  }
  if (conflictType === 'internal') {
    return t('general.shortcutConflictInternal', 'Internal Conflict: duplicate with other plugin shortcut');
  }
  if (conflictType === 'external') {
    return t('general.shortcutConflictExternal', 'External Conflict: occupied by system or 3rd-party app');
  }
  return '';
}
