import { describe, expect, it } from 'vitest';
import {
  BUILTIN_CMD_DEPRECATED_RADIAL_MENU,
  BUILTIN_COMMAND_GROUPS,
  BUILTIN_COMMAND_KEYS,
  QUICK_REMAP_BUILTIN_COMMANDS,
  buildBuiltinCommandGroups,
  getBuiltinCommandCategory,
  getBuiltinCommandLabelKey,
  isWindowManagementCommandIndex,
  parseBuiltinCommandIndex,
} from './builtinCommands';

const LOCALE_MODULES = import.meta.glob<{ default: Record<string, unknown> }>(
  '../i18n/locales/*.json',
  { eager: true },
);

function loadAllLocales(): Array<{ file: string; data: Record<string, unknown> }> {
  return Object.entries(LOCALE_MODULES)
    .map(([p, mod]) => ({
      file: p.split('/').pop() ?? p,
      data: mod.default,
    }))
    .sort((a, b) => a.file.localeCompare(b.file));
}

function readNested(obj: Record<string, unknown>, path: string): unknown {
  return path.split('.').reduce<unknown>((acc, seg) => {
    if (acc && typeof acc === 'object' && seg in (acc as Record<string, unknown>)) {
      return (acc as Record<string, unknown>)[seg];
    }
    return undefined;
  }, obj);
}

describe('builtinCommands SSOT (#68/#74/#87)', () => {
  it('covers all 50 active built-in commands without duplicates and localizes all 51 keys across all available locales', () => {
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

    const locales = loadAllLocales();
    expect(locales.length).toBeGreaterThanOrEqual(8);
    for (const key of BUILTIN_COMMAND_KEYS) {
      for (const { file, data } of locales) {
        const val = readNested(data, key);
        expect(typeof val, `${file} missing ${key}`).toBe('string');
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

  it('builds grouped commands with legacy exclusion and never drops active or future indices', () => {
    const groups = buildBuiltinCommandGroups();
    const allIds = groups.flatMap((g) => g.indices);
    // 默认过滤废弃的 17 与重复旧槽位 6，剩余 49 项全部覆盖无遗漏
    expect(allIds.includes(BUILTIN_CMD_DEPRECATED_RADIAL_MENU)).toBe(false);
    expect(allIds.includes(6)).toBe(false);
    expect(allIds.includes(36)).toBe(true);
    expect(allIds.length).toBe(BUILTIN_COMMAND_KEYS.length - 2);
    expect(getBuiltinCommandCategory(36)).toBe('windowKit');
    expect(getBuiltinCommandCategory(3)).toBe('window');

    const withLegacy6 = buildBuiltinCommandGroups({ includeLegacyIndices: new Set([6]) });
    expect(withLegacy6.flatMap((g) => g.indices).includes(6)).toBe(true);
  });
});
