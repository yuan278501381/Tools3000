// @vitest-environment jsdom
import { describe, it, expect, beforeEach, vi } from 'vitest';
import * as bridge from '../hooks/useBridge';
import i18n, {
  applyCustomLanguageOverlay,
  baseResourceCache,
  getActiveOverlayState,
  getExpectedLanguageDomState,
  i18nReady,
  loadAndActivateLanguage,
  refreshActiveCustomLanguagePack,
  resetCustomLanguageOverlayState,
  restoreOfficialBaseLanguage,
} from './config';
import {
  clearOfficialBaseBundleCache,
  collectBaseUiEntriesForExport,
  extractCustomPackId,
  flattenLocaleTree,
  isCustomLanguagePreference,
  mergeFlatOrNestedOverrides,
  toCustomLanguagePreference,
  validateUiPlaceholdersLocally,
  writeCachedCustomPackMeta,
} from './customPacks';
import {
  normalizeLanguagePreference,
  resetDetectedSystemLanguageCache,
  setDetectedSystemLanguage,
} from './languages';

describe('Custom Language Pack Core Engine (.t3klang.json)', () => {
  beforeEach(async () => {
    vi.restoreAllMocks();
    localStorage.clear();
    resetDetectedSystemLanguageCache();
    resetCustomLanguageOverlayState();
    clearOfficialBaseBundleCache();
    writeCachedCustomPackMeta(null);
    document.documentElement.removeAttribute('lang');
    document.documentElement.removeAttribute('dir');
    await i18nReady;
  });

  it('parses, normalizes, and round-trips custom:<id> language preferences accurately', () => {
    expect(isCustomLanguagePreference('custom:uk-UA')).toBe(true);
    expect(isCustomLanguagePreference('CUSTOM:he-IL')).toBe(true);
    expect(isCustomLanguagePreference('custom:')).toBe(false);
    expect(isCustomLanguagePreference('custom:   ')).toBe(false);
    expect(isCustomLanguagePreference('de-DE')).toBe(false);
    expect(isCustomLanguagePreference(null)).toBe(false);

    expect(extractCustomPackId('custom:uk-UA')).toBe('uk-UA');
    expect(extractCustomPackId('  custom:he-IL  ')).toBe('he-IL');
    expect(extractCustomPackId('en-US')).toBeNull();

    expect(toCustomLanguagePreference('uk-UA')).toBe('custom:uk-UA');
    expect(toCustomLanguagePreference('custom:uk-UA')).toBe('custom:uk-UA');

    expect(normalizeLanguagePreference('custom:uk-UA')).toBe('custom:uk-UA');
    expect(normalizeLanguagePreference('custom:')).toBe('auto');
    expect(normalizeLanguagePreference('de-DE')).toBe('de-DE');
  });

  it('flattens nested locale trees into lexicographically sorted dot-key records and ignores prototype keys', () => {
    const nested = {
      z: { b: 'Last', a: 'BeforeLast' },
      common: {
        save: 'Save',
        cancel: 'Cancel',
        nested: { deep: 'Deep Value' },
        ignoredNum: 42,
        ignoredArr: ['x'],
      },
    };
    const flat = flattenLocaleTree(nested);
    expect(Object.keys(flat)).toEqual([
      'common.cancel',
      'common.nested.deep',
      'common.save',
      'z.a',
      'z.b',
    ]);
    expect(flat['common.save']).toBe('Save');
    expect(flat['common.nested.deep']).toBe('Deep Value');
  });

  it('merges flat, nested, and mixed overrides immutably while ignoring empty values and keeping all base keys', () => {
    const base = {
      common: {
        save: 'Save',
        cancel: 'Cancel',
        reset: 'Reset',
      },
      general: {
        language: 'Language',
        nested: { title: 'Original Title', sub: 'Original Sub' },
      },
    };
    const baseSnapshot = JSON.stringify(base);

    const overrides = {
      'common.save': 'Speichern (Feinschliff)',
      'common.cancel': '',
      'common.reset': '   ',
      general: {
        language: 'Anzeigesprache',
        nested: {
          title: 'Neuer Titel',
        },
      },
      'customExtra.greeting': 'Hallo',
    };

    const merged = mergeFlatOrNestedOverrides(base, overrides);

    // 验证合并结果同时支持扁平、嵌套与混合写法，空串/纯空白被忽略，基线未覆盖键全部保留
    expect((merged.common as Record<string, unknown>).save).toBe('Speichern (Feinschliff)');
    expect((merged.common as Record<string, unknown>).cancel).toBe('Cancel');
    expect((merged.common as Record<string, unknown>).reset).toBe('Reset');
    expect((merged.general as Record<string, unknown>).language).toBe('Anzeigesprache');
    expect(((merged.general as Record<string, unknown>).nested as Record<string, unknown>).title).toBe('Neuer Titel');
    expect(((merged.general as Record<string, unknown>).nested as Record<string, unknown>).sub).toBe('Original Sub');
    expect((merged.customExtra as Record<string, unknown>).greeting).toBe('Hallo');

    // 验证不可变性：原始基线对象与子对象完全未被污染，且无原型污染
    expect(JSON.stringify(base)).toBe(baseSnapshot);
    expect(merged.common).not.toBe(base.common);
    expect((merged.general as Record<string, unknown>).nested).not.toBe(base.general.nested);

    const pollutedAttempt = JSON.parse('{"__proto__.polluted":"yes","constructor.prototype.hacked":"yes"}');
    mergeFlatOrNestedOverrides(base, pollutedAttempt);
    expect(({} as Record<string, unknown>).polluted).toBeUndefined();
    expect(({} as Record<string, unknown>).hacked).toBeUndefined();
  });

  it('validates {{placeholder}} parity locally and permits reordered placeholders across languages', () => {
    const baseFlat = {
      'a.greeting': 'Hello {{user}}, you have {{count}} messages',
      'b.simple': 'No placeholders here',
      'c.export': 'Exported {{uiCount}} UI and {{nativeCount}} native',
    };

    const overrideFlat = {
      // 合法：调整语序但占位符集合完全一致
      'a.greeting': '您有 {{count}} 条消息，你好 {{ user }}',
      // 错误：多出了不存在的占位符
      'b.simple': 'Unexpected {{extra}}',
      // 错误：遗漏了 nativeCount 且拼错了 uiCount
      'c.export': 'Exported {{uiCnt}} UI only',
      // 忽略空值和未知键
      'unknown.extra': 'Has {{anything}}',
    };

    const mismatches = validateUiPlaceholdersLocally(baseFlat, overrideFlat);
    expect(mismatches).toEqual([
      { key: 'b.simple', expected: [], actual: ['extra'] },
      { key: 'c.export', expected: ['nativeCount', 'uiCount'], actual: ['uiCnt'] },
    ]);
  });

  it('lazily loads official locale chunks on demand for export without polluting baseResourceCache', async () => {
    const entries = await collectBaseUiEntriesForExport('de-DE');
    expect(entries['common.save']).toBeTruthy();
    expect(entries['general.language']).toBeTruthy();
    expect(baseResourceCache.has('de')).toBe(true);
    // 导出结果排序稳定
    const keys = Object.keys(entries);
    expect(keys).toEqual([...keys].sort());
  });

  it('applies official override packs and restores pristine official baseline in 0ms upon removal', async () => {
    // 1. 先加载德语官方原版
    const officialRes = await loadAndActivateLanguage('de-DE', undefined, { fetchOverlay: false });
    expect(officialRes?.bundleKey).toBe('de');
    const originalSave = i18n.t('common.save');
    expect(originalSave).toBeTruthy();

    // 2. 模拟后端存在德语精校覆盖包
    vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method, params) => {
      if (method === 'i18n.getCustomPackPayload' && params?.id === 'de-DE') {
        return {
          success: true,
          found: true,
          meta: {
            id: 'de-DE',
            name: 'German Refined',
            nativeName: 'Deutsch (Feinschliff)',
            dir: 'ltr',
            baseLocale: 'de-DE',
            fileName: 'de-DE.t3klang.json',
            fileSizeBytes: 1024,
            uiCount: 2,
            nativeCount: 0,
            isOfficialOverride: true,
            officialTag: 'de-DE',
          },
          ui: {
            'common.save': 'Sichern (Benutzerdefiniert)',
            'customInjected.onlyInPack': 'Temp Override Value',
          },
        };
      }
      return { success: true, found: false };
    });

    const overlaid = await loadAndActivateLanguage('de-DE');
    expect(overlaid?.hasOverlay).toBe(true);
    expect(i18n.t('common.save')).toBe('Sichern (Benutzerdefiniert)');
    expect(i18n.t('customInjected.onlyInPack' as never)).toBe('Temp Override Value');
    expect(document.documentElement.getAttribute('lang')).toBe('de-DE');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');

    // 验证不可变原始快照未被覆盖污染
    const cachedBaseCommon = baseResourceCache.get('de')?.common as Record<string, unknown>;
    expect(cachedBaseCommon.save).toBe(originalSave);

    // 3. 模拟移除覆盖包后触发热刷新，验证 0ms 彻底还原官方原版并清除注入键
    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue({ success: true, found: false });
    const restored = await refreshActiveCustomLanguagePack('de-DE');
    expect(restored?.hasOverlay).toBe(false);
    expect(i18n.t('common.save')).toBe(originalSave);
    expect(i18n.exists('customInjected.onlyInPack' as never)).toBe(false);
    expect(getActiveOverlayState('de')).toBeNull();
  });

  it('activates custom RTL extension language pack, applies dir="rtl" & html lang, and reverts cleanly to LTR', async () => {
    vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method, params) => {
      if (method === 'i18n.getCustomPackPayload' && params?.id === 'he-IL') {
        return {
          success: true,
          found: true,
          meta: {
            id: 'he-IL',
            name: 'Hebrew',
            nativeName: 'עברית',
            dir: 'rtl',
            baseLocale: 'en-US',
            fileName: 'he-IL.t3klang.json',
            fileSizeBytes: 2048,
            uiCount: 2,
            nativeCount: 5,
            isOfficialOverride: false,
          },
          ui: {
            common: {
              save: 'שמור',
            },
            'general.language': 'שפת ממשק',
          },
        };
      }
      return { success: true, found: false };
    });

    const result = await loadAndActivateLanguage('custom:he-IL');
    expect(result).not.toBeNull();
    expect(result?.bundleKey).toBe('custom:he-IL');
    expect(result?.dir).toBe('rtl');
    expect(result?.htmlLang).toBe('he-IL');

    expect(i18n.language).toBe('custom:he-IL');
    expect(document.documentElement.getAttribute('dir')).toBe('rtl');
    expect(document.documentElement.getAttribute('lang')).toBe('he-IL');
    expect(i18n.t('common.save')).toBe('שמור');
    expect(i18n.t('general.language')).toBe('שפת ממשק');
    // 未覆盖键透明回退到 baseLocale (en-US)
    expect(i18n.t('common.cancel')).toBe('Cancel');

    const domState = getExpectedLanguageDomState('custom:he-IL');
    expect(domState).toEqual({
      bundleKey: 'custom:he-IL',
      htmlLang: 'he-IL',
      dir: 'rtl',
    });

    // 切回官方英语 LTR，确认 dir 立即切回 ltr
    await restoreOfficialBaseLanguage('en-US', true);
    expect(i18n.language).toBe('en');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');
    expect(document.documentElement.getAttribute('lang')).toBe('en-US');
    expect(i18n.t('common.save')).toBe('Save');
  });

  it('falls back safely to system official language when a missing custom:<id> pack is requested', async () => {
    setDetectedSystemLanguage('ja-JP');
    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue({ success: true, found: false });

    const res = await loadAndActivateLanguage('custom:non-existent-lang');
    expect(res?.bundleKey).toBe('ja');
    expect(document.documentElement.getAttribute('lang')).toBe('ja-JP');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');
  });

  it('supports direct applyCustomLanguageOverlay helper for flat and nested patches', async () => {
    const res = await applyCustomLanguageOverlay({
      bundleKey: 'custom:uk-UA',
      baseBundle: 'en',
      uiOverrides: { 'common.save': 'Зберегти' },
      meta: {
        id: 'uk-UA',
        name: 'Ukrainian',
        nativeName: 'Українська',
        dir: 'ltr',
        baseLocale: 'en-US',
      },
      activate: true,
    });
    expect(res.bundleKey).toBe('custom:uk-UA');
    expect(i18n.t('common.save')).toBe('Зберегти');
    expect(document.documentElement.getAttribute('lang')).toBe('uk-UA');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');
  });
});
