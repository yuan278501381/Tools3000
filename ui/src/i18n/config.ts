import i18n, { type BackendModule } from 'i18next';
import { initReactI18next } from 'react-i18next';
import LanguageDetector from 'i18next-browser-languagedetector';
import {
  applyHtmlLanguageAttribute,
  resolveI18nBundle,
} from './languages';
import {
  applyCustomLanguageOverlay,
  baseResourceCache,
  extractCustomPackId,
  getActiveMergedResource,
  getActiveOverlayState,
  getExpectedLanguageDomState,
  isCustomLanguagePreference,
  loadAndActivateLanguage,
  loadLocaleBundle,
  readCachedCustomPackMeta,
  refreshActiveCustomLanguagePack,
  resetCustomLanguageOverlayState,
  restoreOfficialBaseLanguage,
  type ActiveLanguageOverlayState,
  type ApplyCustomLanguageOverlayOptions,
  type LanguageActivationResult,
  type LoadAndActivateLanguageOptions,
} from './customPacks';

export {
  applyCustomLanguageOverlay,
  baseResourceCache,
  getActiveOverlayState,
  getExpectedLanguageDomState,
  loadAndActivateLanguage,
  loadLocaleBundle,
  refreshActiveCustomLanguagePack,
  resetCustomLanguageOverlayState,
  restoreOfficialBaseLanguage,
  type ActiveLanguageOverlayState,
  type ApplyCustomLanguageOverlayOptions,
  type LanguageActivationResult,
  type LoadAndActivateLanguageOptions,
};

const dynamicLocaleBackend: BackendModule = {
  type: 'backend',
  init() {
    // 无需外部配置，直接复用打包期静态可分析的 import.meta.glob 懒加载映射
  },
  read(language, _namespace, callback) {
    const activeMerged = getActiveMergedResource(language);
    if (activeMerged) {
      callback(null, activeMerged);
      return;
    }
    let targetLang = language;
    if (isCustomLanguagePreference(language)) {
      const overlay = getActiveOverlayState(language);
      if (overlay) {
        targetLang = overlay.baseBundle;
      } else {
        const cached = readCachedCustomPackMeta();
        if (cached && cached.id === extractCustomPackId(language)) {
          targetLang = cached.baseLocale;
        }
      }
    }
    loadLocaleBundle(targetLang)
      .then((res) => callback(null, res))
      .catch((err) => callback(err as Error, false));
  },
};

const storedInitialPreference = (() => {
  try {
    return localStorage.getItem('tools3000:language') || 'auto';
  } catch {
    return 'auto';
  }
})();

const initialCachedCustomMeta = isCustomLanguagePreference(storedInitialPreference)
  ? readCachedCustomPackMeta()
  : null;

const initialBundle =
  initialCachedCustomMeta &&
  initialCachedCustomMeta.id === extractCustomPackId(storedInitialPreference)
    ? resolveI18nBundle(initialCachedCustomMeta.baseLocale)
    : resolveI18nBundle(storedInitialPreference);

export const i18nReady: Promise<unknown> = i18n
  .use(dynamicLocaleBackend)
  .use(LanguageDetector)
  .use(initReactI18next)
  .init({
    lng: initialBundle,
    // 全 16 语种字典由 CI 门禁强制 100% 键同构；关闭默认 fallbackLng 避免非英语用户
    // 每个 WebView2 进程首屏白白多读多解析一份 en.json，若主包异常加载失败则由 loadOfficialBaseBundle 透明兜底 en。
    fallbackLng: false,
    load: 'currentOnly',
    interpolation: {
      escapeValue: false, // react already safes from xss
    },
    react: {
      useSuspense: false,
    },
    detection: {
      order: ['navigator', 'htmlTag', 'path', 'subdomain'],
      caches: [], // C++ ConfigManager 是多语言偏好的单一事实源
    },
  });

if (
  initialCachedCustomMeta &&
  initialCachedCustomMeta.id === extractCustomPackId(storedInitialPreference)
) {
  applyHtmlLanguageAttribute(initialBundle, {
    lang: initialCachedCustomMeta.id,
    dir: initialCachedCustomMeta.dir,
  });
} else {
  applyHtmlLanguageAttribute(i18n.resolvedLanguage || initialBundle);
}

i18n.on('languageChanged', (lng) => {
  const overlay = getActiveOverlayState(lng);
  if (overlay) {
    applyHtmlLanguageAttribute(overlay.baseBundle, {
      lang: overlay.htmlLang,
      dir: overlay.dir,
    });
    return;
  }
  applyHtmlLanguageAttribute(lng);
});

export default i18n;
