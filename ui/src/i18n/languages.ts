/**
 * Tools3000 前端 16 语种单一事实源 (SSOT，严格对齐 i18n/languages.manifest.json)
 * 默认 "auto" 严格跟随操作系统显示语言（优先采用 C++ Win32 GetUserDefaultUILanguage
 * 探测的 systemLanguage，缺失时平滑回退至 navigator.language），并支持用户随时手动切换。
 */

export type AppLanguageCode =
  | 'zh-CN'
  | 'zh-TW'
  | 'en-US'
  | 'ja-JP'
  | 'ko-KR'
  | 'ru-RU'
  | 'pt-BR'
  | 'es-ES'
  | 'de-DE'
  | 'fr-FR'
  | 'pl-PL'
  | 'tr-TR'
  | 'vi-VN'
  | 'it-IT'
  | 'id-ID'
  | 'ar-SA';

export type CustomLanguagePreference = `custom:${string}`;

export type LanguagePreference = 'auto' | AppLanguageCode | CustomLanguagePreference;

export type LanguageDirection = 'ltr' | 'rtl';

export type I18nBundleCode =
  | 'zh'
  | 'zh-TW'
  | 'en'
  | 'ja'
  | 'ko'
  | 'ru'
  | 'pt-BR'
  | 'es'
  | 'de'
  | 'fr'
  | 'pl'
  | 'tr'
  | 'vi'
  | 'it'
  | 'id'
  | 'ar';

export interface LanguageOptionMeta {
  code: AppLanguageCode;
  bundle: I18nBundleCode;
  htmlLang: AppLanguageCode;
  dir: LanguageDirection;
  badge: string;
  /** 始终展示原生母语名，确保误切外语后可一键找回母语 */
  nativeName: string;
  labelKey: string;
}

export const SUPPORTED_LANGUAGES: readonly LanguageOptionMeta[] = [
  {
    code: 'zh-CN',
    bundle: 'zh',
    htmlLang: 'zh-CN',
    dir: 'ltr',
    badge: 'ZH',
    nativeName: '\u7B80\u4F53\u4E2D\u6587',
    labelKey: 'general.langZh',
  },
  {
    code: 'zh-TW',
    bundle: 'zh-TW',
    htmlLang: 'zh-TW',
    dir: 'ltr',
    badge: 'TW',
    nativeName: '\u7E41\u9AD4\u4E2D\u6587',
    labelKey: 'general.langZhTw',
  },
  {
    code: 'en-US',
    bundle: 'en',
    htmlLang: 'en-US',
    dir: 'ltr',
    badge: 'EN',
    nativeName: 'English',
    labelKey: 'general.langEn',
  },
  {
    code: 'ja-JP',
    bundle: 'ja',
    htmlLang: 'ja-JP',
    dir: 'ltr',
    badge: 'JA',
    nativeName: '\u65E5\u672C\u8A9E',
    labelKey: 'general.langJa',
  },
  {
    code: 'ko-KR',
    bundle: 'ko',
    htmlLang: 'ko-KR',
    dir: 'ltr',
    badge: 'KO',
    nativeName: '\uD55C\uAD6D\uC5B4',
    labelKey: 'general.langKo',
  },
  {
    code: 'ru-RU',
    bundle: 'ru',
    htmlLang: 'ru-RU',
    dir: 'ltr',
    badge: 'RU',
    nativeName: '\u0420\u0443\u0441\u0441\u043A\u0438\u0439',
    labelKey: 'general.langRu',
  },
  {
    code: 'pt-BR',
    bundle: 'pt-BR',
    htmlLang: 'pt-BR',
    dir: 'ltr',
    badge: 'PT',
    nativeName: 'Portugu\u00EAs (Brasil)',
    labelKey: 'general.langPtBr',
  },
  {
    code: 'es-ES',
    bundle: 'es',
    htmlLang: 'es-ES',
    dir: 'ltr',
    badge: 'ES',
    nativeName: 'Espa\u00F1ol',
    labelKey: 'general.langEs',
  },
  {
    code: 'de-DE',
    bundle: 'de',
    htmlLang: 'de-DE',
    dir: 'ltr',
    badge: 'DE',
    nativeName: 'Deutsch',
    labelKey: 'general.langDe',
  },
  {
    code: 'fr-FR',
    bundle: 'fr',
    htmlLang: 'fr-FR',
    dir: 'ltr',
    badge: 'FR',
    nativeName: 'Fran\u00E7ais',
    labelKey: 'general.langFr',
  },
  {
    code: 'pl-PL',
    bundle: 'pl',
    htmlLang: 'pl-PL',
    dir: 'ltr',
    badge: 'PL',
    nativeName: 'Polski',
    labelKey: 'general.langPl',
  },
  {
    code: 'tr-TR',
    bundle: 'tr',
    htmlLang: 'tr-TR',
    dir: 'ltr',
    badge: 'TR',
    nativeName: 'T\u00FCrk\u00E7e',
    labelKey: 'general.langTr',
  },
  {
    code: 'vi-VN',
    bundle: 'vi',
    htmlLang: 'vi-VN',
    dir: 'ltr',
    badge: 'VI',
    nativeName: 'Ti\u1EBFng Vi\u1EC7t',
    labelKey: 'general.langVi',
  },
  {
    code: 'it-IT',
    bundle: 'it',
    htmlLang: 'it-IT',
    dir: 'ltr',
    badge: 'IT',
    nativeName: 'Italiano',
    labelKey: 'general.langIt',
  },
  {
    code: 'id-ID',
    bundle: 'id',
    htmlLang: 'id-ID',
    dir: 'ltr',
    badge: 'ID',
    nativeName: 'Bahasa Indonesia',
    labelKey: 'general.langId',
  },
  {
    code: 'ar-SA',
    bundle: 'ar',
    htmlLang: 'ar-SA',
    dir: 'rtl',
    badge: 'AR',
    nativeName: '\u0627\u0644\u0639\u0631\u0628\u064A\u0629',
    labelKey: 'general.langAr',
  },
] as const;

let cachedOsSystemLanguage: AppLanguageCode | null = null;

export function resetDetectedSystemLanguageCache(): void {
  cachedOsSystemLanguage = null;
}

export function setDetectedSystemLanguage(raw?: unknown): void {
  if (typeof raw !== 'string' || !raw.trim()) return;
  const cleaned = raw.trim();
  const resolved = mapTagToAppLanguage(cleaned);
  cachedOsSystemLanguage = resolved;
  try {
    // 持久化原始系统语言标签（而非预映射后的兜底值），确保后续版本新增语种时无需清空缓存即可立即生效
    localStorage.setItem('tools3000:system-language', cleaned);
  } catch {
    // 忽略受限环境存储异常
  }
}

export function getDetectedSystemLanguage(): AppLanguageCode {
  if (cachedOsSystemLanguage) return cachedOsSystemLanguage;
  const navRaw = typeof navigator !== 'undefined' ? navigator.language : '';
  const navResolved = navRaw ? mapTagToAppLanguage(navRaw) : 'en-US';
  try {
    const stored = localStorage.getItem('tools3000:system-language');
    if (stored) {
      const storedResolved = mapTagToAppLanguage(stored);
      // 兼容旧版 8 语种升级：旧版曾将德/法/波/土/越/意/印尼/阿等未支持系统语种预折算并写入 'en-US'。
      // 若缓存仅为兜底值 'en-US' 而实时 navigator.language 已命中受支持的非英语语种，则优先采用实时语言。
      if (storedResolved === 'en-US' && navResolved !== 'en-US') {
        return navResolved;
      }
      return storedResolved;
    }
  } catch {
    // ignore
  }
  return navResolved;
}

const PRIMARY_SUBTAG_TO_APP_LANG: Record<string, AppLanguageCode> = {
  ja: 'ja-JP',
  ko: 'ko-KR',
  ru: 'ru-RU',
  pt: 'pt-BR',
  es: 'es-ES',
  de: 'de-DE',
  fr: 'fr-FR',
  pl: 'pl-PL',
  tr: 'tr-TR',
  vi: 'vi-VN',
  it: 'it-IT',
  id: 'id-ID',
  in: 'id-ID', // Legacy ISO 639-1 code for Indonesian (Java/older Windows stacks)
  ar: 'ar-SA',
};

export function mapTagToAppLanguage(raw?: string | null): AppLanguageCode {
  const lower = (raw || '').trim().toLowerCase().replace(/_/g, '-');
  if (!lower) return 'en-US';
  const primary = lower.split('-')[0];
  if (primary === 'zh') {
    if (
      lower.includes('tw') ||
      lower.includes('hk') ||
      lower.includes('mo') ||
      lower.includes('hant')
    ) {
      return 'zh-TW';
    }
    return 'zh-CN';
  }
  return PRIMARY_SUBTAG_TO_APP_LANG[primary] ?? 'en-US';
}

export function normalizeLanguagePreference(raw?: unknown): LanguagePreference {
  if (typeof raw !== 'string') return 'auto';
  const trimmed = raw.trim();
  if (!trimmed) return 'auto';
  const lower = trimmed.toLowerCase().replace(/_/g, '-');
  if (lower === 'auto' || lower === 'system') return 'auto';
  if (lower.startsWith('custom:')) {
    const customId = trimmed.slice('custom:'.length).trim();
    if (customId) {
      return `custom:${customId}` as CustomLanguagePreference;
    }
    return 'auto';
  }
  return mapTagToAppLanguage(lower);
}

export function resolveOfficialLanguageCode(
  preference?: unknown,
  explicitSystemLang?: unknown,
): AppLanguageCode {
  if (typeof explicitSystemLang === 'string' && explicitSystemLang) {
    setDetectedSystemLanguage(explicitSystemLang);
  }
  const pref = normalizeLanguagePreference(preference);
  if (pref === 'auto') {
    return getDetectedSystemLanguage();
  }
  if (pref.startsWith('custom:')) {
    return mapTagToAppLanguage(pref.slice('custom:'.length));
  }
  return pref as AppLanguageCode;
}

export function findLanguageMeta(codeOrBundle?: string | null): LanguageOptionMeta {
  const cleaned = typeof codeOrBundle === 'string' && codeOrBundle.toLowerCase().startsWith('custom:')
    ? codeOrBundle.slice('custom:'.length)
    : codeOrBundle;
  const appCode = mapTagToAppLanguage(cleaned);
  return SUPPORTED_LANGUAGES.find((item) => item.code === appCode) ?? SUPPORTED_LANGUAGES[2];
}

export function isRtlLanguage(codeOrBundle?: string | null): boolean {
  return findLanguageMeta(codeOrBundle).dir === 'rtl';
}

export function resolveI18nBundle(
  preference?: unknown,
  explicitSystemLang?: unknown,
): I18nBundleCode {
  const effectiveCode = resolveOfficialLanguageCode(preference, explicitSystemLang);
  return findLanguageMeta(effectiveCode).bundle;
}

export interface HtmlLanguageAttributeOverrides {
  lang?: string;
  dir?: LanguageDirection;
}

export function applyHtmlLanguageAttribute(
  bundleOrCode?: string | null,
  overrides?: HtmlLanguageAttributeOverrides,
): void {
  if (typeof document === 'undefined') return;
  const meta = findLanguageMeta(bundleOrCode);
  const effectiveLang = overrides?.lang?.trim() || meta.htmlLang;
  const effectiveDir: LanguageDirection =
    overrides?.dir === 'rtl' || overrides?.dir === 'ltr' ? overrides.dir : meta.dir;
  document.documentElement.setAttribute('lang', effectiveLang);
  document.documentElement.setAttribute('dir', effectiveDir);
}
