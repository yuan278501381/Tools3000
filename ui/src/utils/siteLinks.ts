/* ─────────────────────────────────────────────────────────────────────────────
 * siteLinks.ts — 官网外链语言与主题自适应构造器 (Single Source of Truth)
 *
 * 职责:
 *   1. 统一管理 tools3000.org 公开页面地址（stats.html / compare.html / index.html）
 *   2. 正确解析实际展示语种（显式忽略 auto / system 哨兵值，杜绝默认配置被误判为 en）
 *   3. 实时透传当前浅色/深色主题（优先显式偏好 -> DOM data-theme -> 系统 prefers-color-scheme）
 * ───────────────────────────────────────────────────────────────────────────── */

import { findLanguageMeta } from '../i18n/languages';

export const PUBLIC_SITE_ORIGIN = 'https://tools3000.org';
export const PUBLIC_STATS_BASE_URL = `${PUBLIC_SITE_ORIGIN}/stats.html`;
export const COMPARE_HUB_BASE_URL = `${PUBLIC_SITE_ORIGIN}/compare.html`;

export type PublicSiteLang =
  | 'zh'
  | 'zh-tw'
  | 'en'
  | 'ja'
  | 'ko'
  | 'ru'
  | 'pt-br'
  | 'es'
  | 'de'
  | 'fr'
  | 'pl'
  | 'tr'
  | 'vi'
  | 'it'
  | 'id'
  | 'ar';
export type PublicSiteTheme = 'light' | 'dark';
export type PublicSitePage = 'stats.html' | 'compare.html' | 'index.html';

export interface PublicSiteUrlOptions {
  /** i18next 实际解析后的语种（如 i18n.resolvedLanguage ?? i18n.language） */
  resolvedI18nLang?: string;
  /** 用户设置中的原始语言偏好（可能为 'auto' / 'system' 或具体语种） */
  configuredLang?: string;
  /** 用户设置中的主题偏好（可能为 'light' / 'dark' / 'system'） */
  themePref?: string;
}

function normalizeConcreteLang(raw?: string | null): string | null {
  if (typeof raw !== 'string') return null;
  const normalized = raw.trim().toLowerCase();
  if (!normalized || normalized === 'auto' || normalized === 'system') {
    return null;
  }
  return normalized;
}

/**
 * 解析官网外链目标语言（全面支持 16 语种，严格对齐 docs/site/ SITE_LANGUAGES）。
 *
 * 优先级:
 *   1. 非 auto/system 的显式配置偏好 (configuredPref)
 *   2. i18n 运行时已解析语言 (resolvedI18nLang)
 *   3. DOM `<html lang="...">` 属性
 *   4. 浏览器 `navigator.language`
 */
export function resolvePublicSiteLang(
  resolvedI18nLang?: string,
  configuredPref?: string,
): PublicSiteLang {
  const candidates: Array<string | null> = [
    normalizeConcreteLang(configuredPref),
    normalizeConcreteLang(resolvedI18nLang),
    typeof document !== 'undefined' ? normalizeConcreteLang(document.documentElement?.lang) : null,
    typeof navigator !== 'undefined' ? normalizeConcreteLang(navigator.language) : null,
  ];

  const effective = candidates.find((item): item is string => item !== null) ?? 'en';
  return findLanguageMeta(effective).bundle.toLowerCase() as PublicSiteLang;
}

/**
 * 解析官网外链目标主题（'light' | 'dark'）。
 *
 * 优先级:
 *   1. 显式传入的 'light' / 'dark'
 *   2. App 已同步到 DOM 的 `<html data-theme="...">` 属性
 *   3. 系统媒体查询 `prefers-color-scheme: light` / `dark`
 */
export function resolvePublicSiteTheme(themePref?: string): PublicSiteTheme {
  const normalized = typeof themePref === 'string' ? themePref.trim().toLowerCase() : '';
  if (normalized === 'light' || normalized === 'dark') {
    return normalized;
  }

  if (typeof document !== 'undefined') {
    const domTheme = document.documentElement?.getAttribute('data-theme')?.trim().toLowerCase();
    if (domTheme === 'light' || domTheme === 'dark') {
      return domTheme;
    }
  }

  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    if (window.matchMedia('(prefers-color-scheme: light)').matches) {
      return 'light';
    }
    if (window.matchMedia('(prefers-color-scheme: dark)').matches) {
      return 'dark';
    }
  }

  return 'dark';
}

/**
 * 构造携带语言与主题查询参数的官网外链 URL。
 */
export function buildPublicSiteUrl(
  page: PublicSitePage,
  opts: PublicSiteUrlOptions = {},
): string {
  const lang = resolvePublicSiteLang(opts.resolvedI18nLang, opts.configuredLang);
  const theme = resolvePublicSiteTheme(opts.themePref);
  return `${PUBLIC_SITE_ORIGIN}/${page}?lang=${lang}&theme=${theme}`;
}
