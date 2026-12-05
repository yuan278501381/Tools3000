import { describe, expect, it } from 'vitest';
import {
  BUILTIN_CMD_DEPRECATED_RADIAL_MENU,
  BUILTIN_COMMAND_GROUPS,
  BUILTIN_COMMAND_KEYS,
  QUICK_REMAP_BUILTIN_COMMANDS,
  getBuiltinCommandLabelKey,
  isWindowManagementCommandIndex,
  parseBuiltinCommandIndex,
} from './builtinCommands';
import zhLocale from '../i18n/locales/zh.json';
import zhTwLocale from '../i18n/locales/zh-TW.json';
import enLocale from '../i18n/locales/en.json';
import jaLocale from '../i18n/locales/ja.json';
import koLocale from '../i18n/locales/ko.json';
import ruLocale from '../i18n/locales/ru.json';
import ptBrLocale from '../i18n/locales/pt-BR.json';
import esLocale from '../i18n/locales/es.json';

function readNested(obj: Record<string, unknown>, path: string): unknown {
  return path.split('.').reduce<unknown>((acc, seg) => {
    if (acc && typeof acc === 'object' && seg in (acc as Record<string, unknown>)) {
      return (acc as Record<string, unknown>)[seg];
    }
    return undefined;
  }, obj);
}

describe('builtinCommands SSOT (#68/#74/#87)', () => {
  it('covers all 50 active built-in commands without duplicates and localizes all 51 keys across 8 locales', () => {
    expect(BUILTIN_COMMAND_KEYS.length).toBe(51);

    const seen = new Set<number>();
    for (const grp of BUILTIN_COMMAND_GROUPS) {
      for (const idx of grp.indices) {
        expect(idx).toBeGreaterThanOrEqual(0);
        expect(idx).toBeLessThan(BUILTIN_COMMAND_KEYS.length);
        expect(idx).not.toBe(BUILTIN_CMD_DEPRECATED_RADIAL_MENU);
        expect(seen.has(idx), `duplicate builtin command index ${idx}`).toBe(false);
        seen.add(idx);
      }
    }
    expect(seen.size).toBe(50);

    for (const quickIdx of QUICK_REMAP_BUILTIN_COMMANDS) {
      expect(seen.has(quickIdx)).toBe(true);
    }

    const locales = [zhLocale, zhTwLocale, enLocale, jaLocale, koLocale, ruLocale, ptBrLocale, esLocale] as unknown as Array<Record<string, unknown>>;
    for (const key of BUILTIN_COMMAND_KEYS) {
      for (const locale of locales) {
        const val = readNested(locale, key);
        expect(typeof val, `missing ${key}`).toBe('string');
        expect((val as string).trim().length).toBeGreaterThan(0);
      }
    }
  });

  it('parses valid command indices and identifies window-management commands for Esc menu guard', () => {
    expect(parseBuiltinCommandIndex('3')).toBe(3);
    expect(parseBuiltinCommandIndex(47)).toBe(47);
    expect(parseBuiltinCommandIndex('48')).toBe(48);
    expect(parseBuiltinCommandIndex('49')).toBe(49);
    expect(parseBuiltinCommandIndex('50')).toBe(50);
    expect(parseBuiltinCommandIndex('-1')).toBeNull();
    expect(parseBuiltinCommandIndex('51')).toBeNull();
    expect(parseBuiltinCommandIndex('abc')).toBeNull();

    expect(getBuiltinCommandLabelKey('3')).toBe('gestureEditor.builtin.minimize');
    expect(getBuiltinCommandLabelKey('36')).toBe('gestureEditor.builtin.windowKitMinimizeToTray');
    expect(getBuiltinCommandLabelKey('48')).toBe('gestureEditor.builtin.scrollToTop');
    expect(getBuiltinCommandLabelKey('49')).toBe('gestureEditor.builtin.scrollToBottom');
    expect(getBuiltinCommandLabelKey('50')).toBe('gestureEditor.builtin.disableGesturesForCurrentApp');
    expect(getBuiltinCommandLabelKey('999')).toBeNull();

    expect(isWindowManagementCommandIndex(3)).toBe(true);
    expect(isWindowManagementCommandIndex('36')).toBe(true);
    expect(isWindowManagementCommandIndex(10)).toBe(false);
  });
});
