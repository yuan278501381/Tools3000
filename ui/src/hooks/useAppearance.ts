import { useCallback, useLayoutEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { bridgeRequest, useBridgeEvent } from './useBridge';
import {
  setDetectedSystemLanguage,
} from '../i18n/languages';
import {
  CUSTOM_LANG_PACKS_CHANGED_EVENT,
  getExpectedLanguageDomState,
  loadAndActivateLanguage,
  refreshActiveCustomLanguagePack,
} from '../i18n/customPacks';

export type Theme = 'light' | 'dark';
export type ThemePreference = Theme | 'system';
export type AccentColorId = 'blue' | 'cyan' | 'amber' | 'mint' | 'coral' | 'violet';
export type UiFontPreference = 'auto' | 'system';

export interface AppearancePayload {
  theme?: unknown;
  accentColor?: unknown;
  fontFamily?: unknown;
  language?: unknown;
  systemLanguage?: unknown;
  rawSystemLanguage?: unknown;
  resolvedLanguage?: unknown;
  elevated?: boolean;
  customPacksReloaded?: boolean;
}

interface AppearanceUpdateResult {
  success?: boolean;
  error?: string;
}

const APPEARANCE_CHANNEL_NAME = 'tools3000_appearance';
const VALID_ACCENT_COLORS = new Set<string>(['blue', 'cyan', 'amber', 'mint', 'coral', 'violet']);

export const isThemePreference = (val: unknown): val is ThemePreference =>
  val === 'light' || val === 'dark' || val === 'system';

export const isAccentColor = (val: unknown): val is AccentColorId =>
  typeof val === 'string' && VALID_ACCENT_COLORS.has(val);

export const isUiFontPreference = (val: unknown): val is UiFontPreference =>
  val === 'auto' || val === 'system' || val === 'noto-sans-sc' || val === 'yahei';

export const normalizeUiFontPreference = (
  val: unknown,
  fallback: UiFontPreference = 'auto',
): UiFontPreference => {
  if (val === 'system' || val === 'yahei') return 'system';
  if (val === 'auto' || val === 'noto-sans-sc' || val === 'harmony-sans' || val === 'pingfang') {
    return 'auto';
  }
  return fallback;
};

export const toUiFontDomAttr = (pref: UiFontPreference): 'bundled' | 'system' =>
  pref === 'system' ? 'system' : 'bundled';

export const normalizeThemePreference = (
  val: unknown,
  fallback: ThemePreference = 'system',
): ThemePreference => (isThemePreference(val) ? val : fallback);

export const normalizeAccentColor = (
  val: unknown,
  fallback: AccentColorId = 'blue',
): AccentColorId => (isAccentColor(val) ? val : fallback);

const systemTheme = (): Theme =>
  typeof window !== 'undefined' && typeof window.matchMedia === 'function' &&
  window.matchMedia('(prefers-color-scheme: dark)').matches
    ? 'dark'
    : 'light';

const applyTheme = (preference: ThemePreference) => {
  const theme = preference === 'system' ? systemTheme() : preference;
  document.documentElement.setAttribute('data-theme', theme);
  document.documentElement.style.colorScheme = theme;
};

const applyAccent = (accent: string) => {
  const normalized = normalizeAccentColor(accent, 'blue');
  document.documentElement.setAttribute('data-accent', normalized);
};

const applyUiFont = (fontPref: unknown) => {
  const normalized = normalizeUiFontPreference(fontPref, 'auto');
  document.documentElement.setAttribute('data-ui-font', toUiFontDomAttr(normalized));
};

export const readStoredUiFont = (fallback: UiFontPreference = 'auto'): UiFontPreference => {
  try {
    const raw = localStorage.getItem('tools3000:ui-font');
    if (raw) return normalizeUiFontPreference(raw, fallback);
  } catch (e) {
    void e;
  }
  const domVal = typeof document !== 'undefined'
    ? document.documentElement.getAttribute('data-ui-font')
    : null;
  if (domVal === 'system') return 'system';
  return fallback;
};

export const readStoredTheme = (fallback: ThemePreference = 'system'): ThemePreference => {
  try {
    const raw = localStorage.getItem('tools3000:theme');
    if (isThemePreference(raw)) return raw;
  } catch (e) {
    void e;
  }
  return fallback;
};

export const readStoredAccent = (fallback: AccentColorId = 'blue'): AccentColorId => {
  try {
    const raw = localStorage.getItem('tools3000:accent-color');
    if (isAccentColor(raw)) return raw;
  } catch (e) {
    void e;
  }
  const domAccent = typeof document !== 'undefined'
    ? document.documentElement.getAttribute('data-accent')
    : null;
  return normalizeAccentColor(domAccent, fallback);
};

const persistSharedAppearance = (payload: AppearancePayload, forceBroadcast = false) => {
  let changed = false;
  try {
    if (isThemePreference(payload.theme)) {
      if (localStorage.getItem('tools3000:theme') !== payload.theme) {
        localStorage.setItem('tools3000:theme', payload.theme);
        changed = true;
      }
    }
    if (isAccentColor(payload.accentColor)) {
      if (localStorage.getItem('tools3000:accent-color') !== payload.accentColor) {
        localStorage.setItem('tools3000:accent-color', payload.accentColor);
        changed = true;
      }
    }
    if (isUiFontPreference(payload.fontFamily)) {
      const normalizedFont = normalizeUiFontPreference(payload.fontFamily, 'auto');
      if (localStorage.getItem('tools3000:ui-font') !== normalizedFont) {
        localStorage.setItem('tools3000:ui-font', normalizedFont);
        changed = true;
      }
    }
    if (typeof payload.language === 'string' && payload.language) {
      if (localStorage.getItem('tools3000:language') !== payload.language) {
        localStorage.setItem('tools3000:language', payload.language);
        changed = true;
      }
    }
  } catch (e) {
    void e;
  }

  // 仅当持久化外观状态真正发生变化（或显式要求跨窗广播）时才触发 BroadcastChannel，
  // 杜绝窗口启动/获焦拉取一致配置时无意义唤醒已 TrySuspend 休眠的后台 WebView2 进程。
  if (!changed && !forceBroadcast) {
    return;
  }

  try {
    if (typeof BroadcastChannel !== 'undefined') {
      const ch = new BroadcastChannel(APPEARANCE_CHANNEL_NAME);
      ch.postMessage(payload);
      ch.close();
    }
  } catch (e) {
    void e;
  }
};

/**
 * 立即同步本地存储、DOM (data-theme / colorScheme / data-accent / data-ui-font) 与跨组件/跨窗口事件。
 */
export function applyLocalAppearance(
  patch: { theme?: unknown; accentColor?: unknown; fontFamily?: unknown },
  options: { dispatchEvents?: boolean } = {},
): { theme: ThemePreference; accentColor: AccentColorId; fontFamily: UiFontPreference } {
  const dispatchEvents = options.dispatchEvents ?? true;
  const hasValidTheme = isThemePreference(patch.theme);
  const hasValidAccent = isAccentColor(patch.accentColor);
  const hasValidFont = isUiFontPreference(patch.fontFamily);

  const effectiveTheme = hasValidTheme ? (patch.theme as ThemePreference) : readStoredTheme('system');
  const effectiveAccent = hasValidAccent ? (patch.accentColor as AccentColorId) : readStoredAccent('blue');
  const effectiveFont = hasValidFont
    ? normalizeUiFontPreference(patch.fontFamily, 'auto')
    : readStoredUiFont('auto');

  if (hasValidTheme) {
    applyTheme(effectiveTheme);
  }
  if (hasValidAccent) {
    applyAccent(effectiveAccent);
  }
  if (hasValidFont) {
    applyUiFont(effectiveFont);
  }

  persistSharedAppearance({
    ...(hasValidTheme ? { theme: effectiveTheme } : {}),
    ...(hasValidAccent ? { accentColor: effectiveAccent } : {}),
    ...(hasValidFont ? { fontFamily: effectiveFont } : {}),
  });

  if (dispatchEvents && typeof window !== 'undefined') {
    if (hasValidTheme) {
      window.dispatchEvent(new CustomEvent('tools3000:theme-changed', { detail: effectiveTheme }));
    }
    if (hasValidAccent) {
      window.dispatchEvent(new CustomEvent('tools3000:accent-changed', { detail: effectiveAccent }));
    }
    if (hasValidFont) {
      window.dispatchEvent(new CustomEvent('tools3000:ui-font-changed', { detail: effectiveFont }));
    }
  }

  return { theme: effectiveTheme, accentColor: effectiveAccent, fontFamily: effectiveFont };
}

/**
 * 可靠地将最新成对的 { theme, accentColor } 提交至 C++ ConfigManager，
 * 确保后端发布的 ThemeChangedEvent 与 appearance:changed 始终同步携带最新双字段。
 */
export async function persistAppearanceToBackend(patch: {
  theme?: unknown;
  accentColor?: unknown;
  fontFamily?: unknown;
}): Promise<AppearanceUpdateResult> {
  const theme = isThemePreference(patch.theme)
    ? patch.theme
    : readStoredTheme('system');
  const accentColor = isAccentColor(patch.accentColor)
    ? patch.accentColor
    : readStoredAccent('blue');
  const payload: Record<string, unknown> = {
    theme,
    accentColor,
  };
  if (isUiFontPreference(patch.fontFamily)) {
    payload.fontFamily = normalizeUiFontPreference(patch.fontFamily, 'auto');
  }

  return bridgeRequest<AppearanceUpdateResult>('general.updateSettings', payload);
}

/** Keep auxiliary WebView surfaces aligned with the shared app appearance & typography. */
export function useAppearance(onSettingsHydrated?: (settings: AppearancePayload) => void) {
  const { i18n } = useTranslation();
  const preferenceRef = useRef<ThemePreference>('system');
  const langPrefRef = useRef<string>('');
  const lastAppliedSigRef = useRef<string>('');
  const lastBroadcastSigRef = useRef<string>('');
  const lastWakeFetchRef = useRef<number>(0);
  const onHydratedRef = useRef(onSettingsHydrated);
  useLayoutEffect(() => {
    onHydratedRef.current = onSettingsHydrated;
  }, [onSettingsHydrated]);

  const refreshAppliedSignature = useCallback(() => {
    const currentAccent = normalizeAccentColor(
      document.documentElement.getAttribute('data-accent'),
      'blue',
    );
    const currentFont = readStoredUiFont('auto');
    lastAppliedSigRef.current = `${preferenceRef.current}|${currentAccent}|${currentFont}|${langPrefRef.current}`;
  }, []);

  const syncLanguage = useCallback((lang?: unknown, systemLang?: unknown, forceRefresh = false) => {
    if (typeof systemLang === 'string' && systemLang) {
      setDetectedSystemLanguage(systemLang);
    }
    if (typeof lang !== 'string' || !lang) return;
    langPrefRef.current = lang;
    void loadAndActivateLanguage(lang, systemLang, {
      fetchOverlay: true,
      forceRefresh,
    });
  }, []);

  const applyPayload = useCallback((payload: AppearancePayload, broadcast = false) => {
    const nextTheme = isThemePreference(payload.theme) ? payload.theme : preferenceRef.current;
    const currentAccent = normalizeAccentColor(
      document.documentElement.getAttribute('data-accent'),
      'blue',
    );
    const nextAccent = isAccentColor(payload.accentColor)
      ? payload.accentColor
      : currentAccent;
    const currentFont = readStoredUiFont('auto');
    const nextFont = isUiFontPreference(payload.fontFamily)
      ? normalizeUiFontPreference(payload.fontFamily, 'auto')
      : currentFont;
    const nextLang = (typeof payload.language === 'string' && payload.language)
      ? payload.language
      : langPrefRef.current;
    const sig = `${nextTheme}|${nextAccent}|${nextFont}|${nextLang}`;

    const domThemeAttr = document.documentElement.getAttribute('data-theme');
    const domAccentAttr = document.documentElement.getAttribute('data-accent');
    const domFontAttr = document.documentElement.getAttribute('data-ui-font');
    const domLangAttr = document.documentElement.getAttribute('lang');
    const domDirAttr = document.documentElement.getAttribute('dir');
    const expectedDomTheme = nextTheme === 'system' ? systemTheme() : nextTheme;
    const expectedDomFont = toUiFontDomAttr(nextFont);
    const effectiveSystemLang =
      (typeof payload.rawSystemLanguage === 'string' && payload.rawSystemLanguage.trim())
        ? payload.rawSystemLanguage
        : payload.systemLanguage;
    const expectedLangDom = nextLang
      ? getExpectedLanguageDomState(nextLang, effectiveSystemLang)
      : null;
    const domOutOfSync =
      domThemeAttr !== expectedDomTheme ||
      domAccentAttr !== nextAccent ||
      domFontAttr !== expectedDomFont ||
      (expectedLangDom !== null &&
        (domLangAttr !== expectedLangDom.htmlLang ||
          domDirAttr !== expectedLangDom.dir ||
          i18n.language !== expectedLangDom.bundleKey));

    if (sig !== lastAppliedSigRef.current || domOutOfSync || payload.customPacksReloaded) {
      if (isThemePreference(payload.theme)) {
        preferenceRef.current = payload.theme;
      }
      applyTheme(preferenceRef.current);
      applyAccent(nextAccent);
      applyUiFont(nextFont);
      syncLanguage(nextLang || payload.language, effectiveSystemLang, Boolean(payload.customPacksReloaded));
      lastAppliedSigRef.current = sig;
    }

    if (broadcast && sig !== lastBroadcastSigRef.current) {
      lastBroadcastSigRef.current = sig;
      persistSharedAppearance({
        theme: nextTheme,
        accentColor: nextAccent,
        fontFamily: nextFont,
        ...(nextLang ? { language: nextLang } : {}),
      });
    }
  }, [i18n, syncLanguage]);

  const refreshFromBridge = useCallback(() => {
    void bridgeRequest<AppearancePayload>('general.getSettings')
      .then((settings) => {
        if (!settings || typeof settings !== 'object') return;
        applyPayload(settings, true);
        onHydratedRef.current?.(settings);
      })
      .catch(() => {
        // Cached or system appearance remains active as fallback.
      });
  }, [applyPayload]);

  useBridgeEvent('appearance:changed', (data: unknown) => {
    if (data && typeof data === 'object') {
      applyPayload(data as AppearancePayload, true);
    } else {
      refreshFromBridge();
    }
  });

  useBridgeEvent('config:changed', () => {
    refreshFromBridge();
  });

  useBridgeEvent('i18n:customPacksChanged', () => {
    void refreshActiveCustomLanguagePack(langPrefRef.current || undefined);
    if (typeof window !== 'undefined') {
      window.dispatchEvent(new CustomEvent(CUSTOM_LANG_PACKS_CHANGED_EVENT, { detail: {} }));
    }
  });

  useLayoutEffect(() => {
    const mediaQuery =
      typeof window !== 'undefined' && typeof window.matchMedia === 'function'
        ? window.matchMedia('(prefers-color-scheme: dark)')
        : null;
    const onSystemThemeChanged = () => {
      if (preferenceRef.current === 'system') {
        applyTheme('system');
        refreshAppliedSignature();
      }
    };

    const syncFromLocalStorage = () => {
      let storedAccent: AccentColorId = 'blue';
      let storedFont: UiFontPreference = 'auto';
      try {
        const storedTheme = localStorage.getItem('tools3000:theme');
        if (isThemePreference(storedTheme)) {
          preferenceRef.current = storedTheme;
        }
        const rawAccent = localStorage.getItem('tools3000:accent-color');
        if (isAccentColor(rawAccent)) {
          storedAccent = rawAccent;
        } else {
          storedAccent = readStoredAccent('blue');
        }
        storedFont = readStoredUiFont('auto');
        const storedLang = localStorage.getItem('tools3000:language');
        if (storedLang) syncLanguage(storedLang);
      } catch (e) {
        void e;
      }
      applyAccent(storedAccent);
      applyUiFont(storedFont);
      applyTheme(preferenceRef.current);
      refreshAppliedSignature();
    };

    syncFromLocalStorage();
    mediaQuery?.addEventListener('change', onSystemThemeChanged);

    let channel: BroadcastChannel | null = null;
    try {
      if (typeof BroadcastChannel !== 'undefined') {
        channel = new BroadcastChannel(APPEARANCE_CHANNEL_NAME);
        channel.onmessage = (ev: MessageEvent) => {
          if (ev.data && typeof ev.data === 'object') {
            applyPayload(ev.data as AppearancePayload, false);
          }
        };
      }
    } catch (e) {
      void e;
    }

    const onStorage = (e: StorageEvent) => {
      if (e.key === 'tools3000:theme' && isThemePreference(e.newValue)) {
        preferenceRef.current = e.newValue;
        applyTheme(e.newValue);
        refreshAppliedSignature();
      }
      if (e.key === 'tools3000:accent-color' && isAccentColor(e.newValue)) {
        applyAccent(e.newValue);
        refreshAppliedSignature();
      }
      if (e.key === 'tools3000:ui-font' && e.newValue) {
        applyUiFont(e.newValue);
        refreshAppliedSignature();
      }
      if (e.key === 'tools3000:language' && e.newValue) {
        syncLanguage(e.newValue);
        refreshAppliedSignature();
      }
    };

    const onAccentChanged = (e: Event) => {
      const customEvent = e as CustomEvent<string>;
      const candidate = customEvent.detail || localStorage.getItem('tools3000:accent-color');
      if (isAccentColor(candidate)) {
        applyAccent(candidate);
        refreshAppliedSignature();
        persistSharedAppearance({ accentColor: candidate });
      }
    };

    const onThemeChanged = (e: Event) => {
      const customEvent = e as CustomEvent<ThemePreference>;
      const candidate = customEvent.detail || localStorage.getItem('tools3000:theme');
      if (isThemePreference(candidate)) {
        preferenceRef.current = candidate;
        applyTheme(candidate);
        refreshAppliedSignature();
        persistSharedAppearance({ theme: candidate });
      }
    };

    const onUiFontChanged = (e: Event) => {
      const customEvent = e as CustomEvent<UiFontPreference>;
      const candidate = customEvent.detail || localStorage.getItem('tools3000:ui-font');
      if (isUiFontPreference(candidate)) {
        const normalized = normalizeUiFontPreference(candidate, 'auto');
        applyUiFont(normalized);
        refreshAppliedSignature();
        persistSharedAppearance({ fontFamily: normalized });
      }
    };

    const onLanguageChanged = (e: Event) => {
      const customEvent = e as CustomEvent<string>;
      const newLang = customEvent.detail || localStorage.getItem('tools3000:language');
      if (newLang) {
        syncLanguage(newLang);
        refreshAppliedSignature();
        persistSharedAppearance({ language: newLang });
      }
    };

    const onSurfaceWake = () => {
      if (document.hidden) return;
      syncFromLocalStorage();
      const now = Date.now();
      if (now - lastWakeFetchRef.current >= 1500) {
        lastWakeFetchRef.current = now;
        refreshFromBridge();
      }
    };

    window.addEventListener('storage', onStorage);
    window.addEventListener('tools3000:accent-changed', onAccentChanged);
    window.addEventListener('tools3000:theme-changed', onThemeChanged);
    window.addEventListener('tools3000:ui-font-changed', onUiFontChanged);
    window.addEventListener('tools3000:language-changed', onLanguageChanged);
    window.addEventListener('focus', onSurfaceWake);
    document.addEventListener('visibilitychange', onSurfaceWake);

    lastWakeFetchRef.current = Date.now();
    refreshFromBridge();

    return () => {
      mediaQuery?.removeEventListener('change', onSystemThemeChanged);
      window.removeEventListener('storage', onStorage);
      window.removeEventListener('tools3000:accent-changed', onAccentChanged);
      window.removeEventListener('tools3000:theme-changed', onThemeChanged);
      window.removeEventListener('tools3000:ui-font-changed', onUiFontChanged);
      window.removeEventListener('tools3000:language-changed', onLanguageChanged);
      window.removeEventListener('focus', onSurfaceWake);
      document.removeEventListener('visibilitychange', onSurfaceWake);
      if (channel) {
        channel.close();
      }
    };
  }, [applyPayload, refreshAppliedSignature, refreshFromBridge, syncLanguage]);
}
