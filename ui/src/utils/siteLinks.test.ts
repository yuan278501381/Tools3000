/* @vitest-environment jsdom */

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  COMPARE_HUB_BASE_URL,
  PUBLIC_SITE_ORIGIN,
  PUBLIC_STATS_BASE_URL,
  buildPublicSiteUrl,
  resolvePublicSiteLang,
  resolvePublicSiteTheme,
} from './siteLinks';

describe('siteLinks SSOT helpers', () => {
  const originalMatchMedia = window.matchMedia;
  const originalDocLang = document.documentElement.lang;

  beforeEach(() => {
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.lang = '';
  });

  afterEach(() => {
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.lang = originalDocLang;
    Object.defineProperty(window, 'matchMedia', {
      configurable: true,
      writable: true,
      value: originalMatchMedia,
    });
    vi.restoreAllMocks();
  });

  it('exports canonical public site URL constants', () => {
    expect(PUBLIC_SITE_ORIGIN).toBe('https://tools3000.org');
    expect(PUBLIC_STATS_BASE_URL).toBe('https://tools3000.org/stats.html');
    expect(COMPARE_HUB_BASE_URL).toBe('https://tools3000.org/compare.html');
  });

  it('ignores auto/system sentinel values and resolves all 16 supported languages from resolvedI18nLang', () => {
    expect(resolvePublicSiteLang('zh-CN', 'auto')).toBe('zh');
    expect(resolvePublicSiteLang('zh-TW', 'system')).toBe('zh-tw');
    expect(resolvePublicSiteLang('zh-HK', '')).toBe('zh-tw');
    expect(resolvePublicSiteLang('zh', 'AUTO')).toBe('zh');
    expect(resolvePublicSiteLang('ja', 'auto')).toBe('ja');
    expect(resolvePublicSiteLang('de-DE', 'auto')).toBe('de');
    expect(resolvePublicSiteLang('ar-SA', 'system')).toBe('ar');
    expect(resolvePublicSiteLang('pt-BR', 'auto')).toBe('pt-br');
    expect(resolvePublicSiteLang('en-US', 'system')).toBe('en');
    expect(resolvePublicSiteLang('sv-SE', 'auto')).toBe('en');
  });

  it('prefers concrete configuredPref over resolvedI18nLang', () => {
    expect(resolvePublicSiteLang('en-US', 'zh-CN')).toBe('zh');
    expect(resolvePublicSiteLang('zh-CN', 'en')).toBe('en');
    expect(resolvePublicSiteLang('zh-CN', 'ja')).toBe('ja');
    expect(resolvePublicSiteLang('zh-CN', 'fr-FR')).toBe('fr');
  });

  it('falls back to document.documentElement.lang when both args are auto or empty', () => {
    document.documentElement.lang = 'zh-Hans-CN';
    expect(resolvePublicSiteLang(undefined, 'auto')).toBe('zh');

    document.documentElement.lang = 'en-US';
    expect(resolvePublicSiteLang(undefined, 'system')).toBe('en');
  });

  it('resolves theme from explicit pref, then DOM data-theme, then matchMedia', () => {
    document.documentElement.setAttribute('data-theme', 'dark');
    expect(resolvePublicSiteTheme('light')).toBe('light');
    expect(resolvePublicSiteTheme('dark')).toBe('dark');
    expect(resolvePublicSiteTheme('system')).toBe('dark');

    document.documentElement.setAttribute('data-theme', 'light');
    expect(resolvePublicSiteTheme('system')).toBe('light');
    expect(resolvePublicSiteTheme(undefined)).toBe('light');

    document.documentElement.removeAttribute('data-theme');
    Object.defineProperty(window, 'matchMedia', {
      configurable: true,
      writable: true,
      value: vi.fn((query: string) => ({
        matches: query === '(prefers-color-scheme: light)',
        media: query,
      })),
    });
    expect(resolvePublicSiteTheme('system')).toBe('light');

    Object.defineProperty(window, 'matchMedia', {
      configurable: true,
      writable: true,
      value: vi.fn((query: string) => ({
        matches: query === '(prefers-color-scheme: dark)',
        media: query,
      })),
    });
    expect(resolvePublicSiteTheme('system')).toBe('dark');
  });

  it('builds public site URLs carrying both lang and theme query parameters', () => {
    document.documentElement.setAttribute('data-theme', 'light');
    expect(
      buildPublicSiteUrl('stats.html', {
        resolvedI18nLang: 'zh-CN',
        configuredLang: 'auto',
        themePref: 'system',
      }),
    ).toBe('https://tools3000.org/stats.html?lang=zh&theme=light');

    expect(
      buildPublicSiteUrl('compare.html', {
        resolvedI18nLang: 'en-US',
        themePref: 'dark',
      }),
    ).toBe('https://tools3000.org/compare.html?lang=en&theme=dark');

    expect(
      buildPublicSiteUrl('index.html', {
        resolvedI18nLang: 'zh-TW',
        themePref: 'light',
      }),
    ).toBe('https://tools3000.org/index.html?lang=zh-tw&theme=light');

    expect(
      buildPublicSiteUrl('stats.html', {
        resolvedI18nLang: 'de-DE',
        themePref: 'dark',
      }),
    ).toBe('https://tools3000.org/stats.html?lang=de&theme=dark');
  });
});
