// @vitest-environment jsdom
import { describe, it, expect, beforeEach, vi } from 'vitest';
import languagesManifest from '../../../i18n/languages.manifest.json';
import {
  SUPPORTED_LANGUAGES,
  applyHtmlLanguageAttribute,
  findLanguageMeta,
  getDetectedSystemLanguage,
  isRtlLanguage,
  mapTagToAppLanguage,
  normalizeLanguagePreference,
  resetDetectedSystemLanguageCache,
  resolveI18nBundle,
  setDetectedSystemLanguage,
} from './languages';

describe('i18n 16-language SSOT resolution & RTL directionality', () => {
  beforeEach(() => {
    localStorage.clear();
    resetDetectedSystemLanguageCache();
    document.documentElement.removeAttribute('lang');
    document.documentElement.removeAttribute('dir');
    vi.restoreAllMocks();
  });

  it('registers all 16 target languages with distinct codes, bundles, badges, native endonyms, and RTL flags', () => {
    expect(SUPPORTED_LANGUAGES.map((l) => l.code)).toEqual([
      'zh-CN',
      'zh-TW',
      'en-US',
      'ja-JP',
      'ko-KR',
      'ru-RU',
      'pt-BR',
      'es-ES',
      'de-DE',
      'fr-FR',
      'pl-PL',
      'tr-TR',
      'vi-VN',
      'it-IT',
      'id-ID',
      'ar-SA',
    ]);
    expect(SUPPORTED_LANGUAGES.length).toBe(16);
    expect(new Set(SUPPORTED_LANGUAGES.map((l) => l.bundle)).size).toBe(16);
    expect(new Set(SUPPORTED_LANGUAGES.map((l) => l.badge)).size).toBe(16);
    expect(SUPPORTED_LANGUAGES.every((l) => l.nativeName.length > 0)).toBe(true);
    expect(SUPPORTED_LANGUAGES.filter((l) => l.dir === 'rtl').map((l) => l.code)).toEqual(['ar-SA']);
    expect(SUPPORTED_LANGUAGES.filter((l) => l.dir === 'ltr').length).toBe(15);
  });

  it('maps OS locale tags accurately across all 16 languages including legacy Indonesian alias and English fallback', () => {
    expect(mapTagToAppLanguage('zh-CN')).toBe('zh-CN');
    expect(mapTagToAppLanguage('zh-SG')).toBe('zh-CN');
    expect(mapTagToAppLanguage('zh-Hans-CN')).toBe('zh-CN');
    expect(mapTagToAppLanguage('zh-TW')).toBe('zh-TW');
    expect(mapTagToAppLanguage('zh-HK')).toBe('zh-TW');
    expect(mapTagToAppLanguage('zh-MO')).toBe('zh-TW');
    expect(mapTagToAppLanguage('zh-Hant')).toBe('zh-TW');
    expect(mapTagToAppLanguage('ja')).toBe('ja-JP');
    expect(mapTagToAppLanguage('ja-JP')).toBe('ja-JP');
    expect(mapTagToAppLanguage('ko')).toBe('ko-KR');
    expect(mapTagToAppLanguage('ko-KR')).toBe('ko-KR');
    expect(mapTagToAppLanguage('ru')).toBe('ru-RU');
    expect(mapTagToAppLanguage('ru-RU')).toBe('ru-RU');
    expect(mapTagToAppLanguage('pt-BR')).toBe('pt-BR');
    expect(mapTagToAppLanguage('pt-PT')).toBe('pt-BR');
    expect(mapTagToAppLanguage('es-ES')).toBe('es-ES');
    expect(mapTagToAppLanguage('es-MX')).toBe('es-ES');
    expect(mapTagToAppLanguage('de-DE')).toBe('de-DE');
    expect(mapTagToAppLanguage('de-AT')).toBe('de-DE');
    expect(mapTagToAppLanguage('fr-FR')).toBe('fr-FR');
    expect(mapTagToAppLanguage('fr-CA')).toBe('fr-FR');
    expect(mapTagToAppLanguage('pl-PL')).toBe('pl-PL');
    expect(mapTagToAppLanguage('tr-TR')).toBe('tr-TR');
    expect(mapTagToAppLanguage('vi-VN')).toBe('vi-VN');
    expect(mapTagToAppLanguage('it-IT')).toBe('it-IT');
    expect(mapTagToAppLanguage('id-ID')).toBe('id-ID');
    expect(mapTagToAppLanguage('in')).toBe('id-ID');
    expect(mapTagToAppLanguage('in-ID')).toBe('id-ID');
    expect(mapTagToAppLanguage('ar')).toBe('ar-SA');
    expect(mapTagToAppLanguage('ar-SA')).toBe('ar-SA');
    expect(mapTagToAppLanguage('ar-EG')).toBe('ar-SA');
    expect(mapTagToAppLanguage('sv-SE')).toBe('en-US');
    expect(mapTagToAppLanguage('')).toBe('en-US');
  });

  it('defaults to follow-system ("auto") and respects manual override across all 16 languages', () => {
    expect(normalizeLanguagePreference(undefined)).toBe('auto');
    expect(normalizeLanguagePreference('')).toBe('auto');
    expect(normalizeLanguagePreference('auto')).toBe('auto');
    expect(normalizeLanguagePreference('system')).toBe('auto');
    expect(normalizeLanguagePreference('ja-JP')).toBe('ja-JP');
    expect(normalizeLanguagePreference('ar-SA')).toBe('ar-SA');

    setDetectedSystemLanguage('ja-JP');
    expect(getDetectedSystemLanguage()).toBe('ja-JP');
    expect(resolveI18nBundle('auto')).toBe('ja');

    // Manual override beats system language
    expect(resolveI18nBundle('ru-RU')).toBe('ru');
    expect(resolveI18nBundle('zh-TW')).toBe('zh-TW');
    expect(resolveI18nBundle('pt-BR')).toBe('pt-BR');
    expect(resolveI18nBundle('es-ES')).toBe('es');
    expect(resolveI18nBundle('ko-KR')).toBe('ko');
    expect(resolveI18nBundle('en-US')).toBe('en');
    expect(resolveI18nBundle('zh-CN')).toBe('zh');
    expect(resolveI18nBundle('de-DE')).toBe('de');
    expect(resolveI18nBundle('fr-FR')).toBe('fr');
    expect(resolveI18nBundle('pl-PL')).toBe('pl');
    expect(resolveI18nBundle('tr-TR')).toBe('tr');
    expect(resolveI18nBundle('vi-VN')).toBe('vi');
    expect(resolveI18nBundle('it-IT')).toBe('it');
    expect(resolveI18nBundle('id-ID')).toBe('id');
    expect(resolveI18nBundle('ar-SA')).toBe('ar');
  });

  it('updates document.documentElement lang and dir attributes cleanly for LTR and Arabic RTL', () => {
    expect(isRtlLanguage('ar')).toBe(true);
    expect(isRtlLanguage('ar-SA')).toBe(true);
    expect(isRtlLanguage('ar-EG')).toBe(true);
    expect(isRtlLanguage('en-US')).toBe(false);
    expect(isRtlLanguage('zh-CN')).toBe(false);
    expect(isRtlLanguage('de-DE')).toBe(false);

    applyHtmlLanguageAttribute('ar-SA');
    expect(document.documentElement.getAttribute('lang')).toBe('ar-SA');
    expect(document.documentElement.getAttribute('dir')).toBe('rtl');

    applyHtmlLanguageAttribute('ja');
    expect(document.documentElement.getAttribute('lang')).toBe('ja-JP');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');

    applyHtmlLanguageAttribute('zh-TW');
    expect(document.documentElement.getAttribute('lang')).toBe('zh-TW');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');

    applyHtmlLanguageAttribute('ko');
    expect(document.documentElement.getAttribute('lang')).toBe('ko-KR');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');

    applyHtmlLanguageAttribute('in-ID');
    expect(document.documentElement.getAttribute('lang')).toBe('id-ID');
    expect(document.documentElement.getAttribute('dir')).toBe('ltr');

    expect(findLanguageMeta('ru').htmlLang).toBe('ru-RU');
    expect(findLanguageMeta('ar').dir).toBe('rtl');
  });

  it('prevents stale en-US cached fallback from shadowing newly supported live OS languages on upgrade', () => {
    localStorage.setItem('tools3000:system-language', 'en-US');
    vi.spyOn(navigator, 'language', 'get').mockReturnValue('de-DE');

    expect(getDetectedSystemLanguage()).toBe('de-DE');
    expect(resolveI18nBundle('auto')).toBe('de');

    // Storing raw regional tag preserves future language expansion without losing raw locale
    setDetectedSystemLanguage('fr-CA');
    expect(localStorage.getItem('tools3000:system-language')).toBe('fr-CA');
    expect(getDetectedSystemLanguage()).toBe('fr-FR');
    expect(resolveI18nBundle('auto')).toBe('fr');
  });

  it('stays 100% aligned with root i18n/languages.manifest.json single source of truth', () => {
    const manifest = languagesManifest;

    expect(SUPPORTED_LANGUAGES.length).toBe(manifest.languages.length);
    for (let i = 0; i < manifest.languages.length; i++) {
      const m = manifest.languages[i];
      const s = SUPPORTED_LANGUAGES[i];
      expect(s.code).toBe(m.code);
      expect(s.bundle).toBe(m.bundle);
      expect(s.htmlLang).toBe(m.htmlLang);
      expect(s.dir).toBe(m.dir);
      expect(s.badge).toBe(m.badge);
      expect(s.nativeName).toBe(m.nativeName);
      expect(s.labelKey).toBe(m.labelKey);
    }
  });
});
