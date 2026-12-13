/* ─────────────────────────────────────────────────────────────────────────────
 * GeneralPage — 通用设置页
 *
 * 从 C++ ConfigManager 加载设置，修改后通过 IPC 实时保存。
 * 遵循由高频到低频再到危险收尾的 6 大正交分组信息架构（快捷键一览已独立为固定一级菜单）。
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, useCallback, useMemo, useRef, type FC } from 'react';
import {
  Card,
  Toggle,
  SettingRow,
  SettingGroup,
  SubSettingGroup,
  Select,
  Button,
  CodeBadge,
  ConfirmModal,
  PageSkeleton,
  type SelectOption,
} from '../components/UIKit';
import { CloudBackupCard } from '../components/business/CloudBackupCard';
import { CustomLanguagePackPanel } from '../components/business/CustomLanguagePackPanel';
import { FileManagerSettingsSection } from '../components/business/FileManagerSettingsSection';
import { HotkeyAppExclusionBar } from '../components/business/HotkeyAppExclusionBar';
import { PrivacyPingPreviewCard } from '../components/business/PrivacyPingPreviewCard';
import type { NavId } from '../config/routes';
import { bridgeRequest, useBridgeEvent } from '../hooks/useBridge';
import {
  applyLocalAppearance,
  isAccentColor,
  isThemePreference,
  isUiFontPreference,
  normalizeUiFontPreference,
  persistAppearanceToBackend,
  readStoredAccent,
  readStoredTheme,
  readStoredUiFont,
  type UiFontPreference,
} from '../hooks/useAppearance';
import {
  SUPPORTED_LANGUAGES,
  normalizeLanguagePreference,
  setDetectedSystemLanguage,
} from '../i18n/languages';
import {
  CUSTOM_LANG_PACKS_CHANGED_EVENT,
  extractCustomPackId,
  isCustomLanguagePreference,
  listCustomLanguagePacks,
  loadAndActivateLanguage,
  toCustomLanguagePreference,
  type CustomLanguagePackSummary,
  type CustomLanguagePacksChangedDetail,
} from '../i18n/customPacks';
import { toast } from 'sonner';
import { useTranslation } from 'react-i18next';
import {
  Settings,
  Zap,
  Globe,
  Database,
  Download,
  Upload,
  RotateCcw,
  Check,
  AlertTriangle,
  FolderOpen,
  Package,
  HardDrive,
  Sparkles,
  ShieldCheck,
  MemoryStick,
  ArrowUpRight,
  Cpu,
  Layers,
  Loader2,
} from 'lucide-react';
import './GeneralPage.css';

export interface GeneralPageProps {
  onNavigate?: (nav: NavId) => void;
  onOpenOnboarding?: () => void;
}

type TrayLeftClickAction = 'double_click' | 'open_settings' | 'open_menu' | 'trigger_feature';
type TrayLeftClickFeature =
  | 'screenshot'
  | 'recording'
  | 'ocr'
  | 'pin_paste'
  | 'clipboard'
  | 'search'
  | 'translate'
  | 'pause_gesture';

const TRAY_LEFT_CLICK_FEATURE_OPTIONS = [
  { value: 'screenshot', labelKey: 'general.trayFeatureScreenshot', fallback: 'Region Screenshot' },
  { value: 'recording', labelKey: 'general.trayFeatureRecording', fallback: 'Start / Stop Recording' },
  { value: 'ocr', labelKey: 'general.trayFeatureOcr', fallback: 'Offline OCR' },
  { value: 'pin_paste', labelKey: 'general.trayFeaturePinPaste', fallback: 'Pin Clipboard to Screen' },
  { value: 'clipboard', labelKey: 'general.trayFeatureClipboard', fallback: 'Clipboard History' },
  { value: 'search', labelKey: 'general.trayFeatureSearch', fallback: 'Quick Search' },
  { value: 'translate', labelKey: 'general.trayFeatureTranslate', fallback: 'Quick Translate' },
  { value: 'pause_gesture', labelKey: 'general.trayFeaturePauseGesture', fallback: 'Pause / Resume Gestures' },
] as const;

interface GeneralSettings {
  autoStart: boolean;
  runAsAdmin: boolean;
  elevated?: boolean;
  minimizeToTray: boolean;
  checkUpdates: boolean;
  autoDownloadUpdates?: boolean;
  anonymousUpdatePing?: boolean;
  showChangelogOnUpdate?: boolean;
  autoReleaseSettingsMemory?: boolean;
  fullscreenMode?: string;
  showOnboarding?: boolean;
  isPortableMode?: boolean;
  dataDirectory?: string;
  language: string;
  systemLanguage?: string;
  rawSystemLanguage?: string;
  resolvedLanguage?: string;
  logLevel: string;
  logRetentionDays?: number;
  theme: string;
  accentColor?: string;
  fontFamily?: UiFontPreference;
  trayIconTheme?: string;
  trayLeftClickAction?: TrayLeftClickAction;
  trayLeftClickFeature?: TrayLeftClickFeature;
}

interface OperationResult {
  success: boolean;
  cancelled?: boolean;
  error?: string;
}

interface UiEngineStatusPayload {
  active?: string;
  configured?: string;
  envOverride?: string;
  available?: {
    webview2?: boolean;
    slint?: boolean;
    gpui?: boolean;
  };
  engine?: string;
  effectiveEngine?: string;
  gpuiAvailable?: boolean;
  slintAvailable?: boolean;
}

interface UiEngineState {
  activeEngine: string;
  gpuiAvailable: boolean;
}

function parseUiEngineStatus(res: UiEngineStatusPayload | null | undefined): UiEngineState {
  if (!res || typeof res !== 'object') {
    return { activeEngine: 'webview2', gpuiAvailable: false };
  }
  const gpuiAvailable =
    typeof res.available?.gpui === 'boolean'
      ? res.available.gpui
      : Boolean(res.gpuiAvailable);
  const activeEngine =
    (typeof res.active === 'string' && res.active.trim()) ||
    (typeof res.effectiveEngine === 'string' && res.effectiveEngine.trim()) ||
    (typeof res.engine === 'string' && res.engine.trim()) ||
    'webview2';
  return { activeEngine, gpuiAvailable };
}

const ACCENT_PRESETS = [
  { id: 'blue',   labelKey: 'general.accentBlue',   color: '#3b82f6' },
  { id: 'cyan',   labelKey: 'general.accentCyan',   color: '#06b6d4' },
  { id: 'amber',  labelKey: 'general.accentAmber',  color: '#f59e0b' },
  { id: 'mint',   labelKey: 'general.accentMint',   color: '#10b981' },
  { id: 'coral',  labelKey: 'general.accentCoral',  color: '#f43f5e' },
  { id: 'violet', labelKey: 'general.accentViolet', color: '#8b5cf6' },
] as const;

export const GeneralPage: FC<GeneralPageProps> = ({ onNavigate, onOpenOnboarding }) => {
  const [settings, setSettings] = useState<GeneralSettings>({
    autoStart: false,
    runAsAdmin: true,
    elevated: false,
    minimizeToTray: true,
    checkUpdates: true,
    autoDownloadUpdates: true,
    anonymousUpdatePing: true,
    showChangelogOnUpdate: true,
    autoReleaseSettingsMemory: true,
    fullscreenMode: 'smart',
    language: 'auto',
    // TODO(pre-release): 缺陷排查收敛后正式发版前，切回 'info'
    logLevel: 'trace',
    logRetentionDays: 7,
    theme: readStoredTheme('dark'),
    accentColor: readStoredAccent('blue'),
    fontFamily: readStoredUiFont('auto'),
    trayIconTheme: 'system',
    trayLeftClickAction: 'double_click',
    trayLeftClickFeature: 'screenshot',
  });
  const [loading, setLoading] = useState(true);
  const [isRestartingElevated, setIsRestartingElevated] = useState(false);
  const [accent, setAccent] = useState<string>(() => readStoredAccent('blue'));
  const [customPacks, setCustomPacks] = useState<CustomLanguagePackSummary[]>([]);
  const [customPacksDir, setCustomPacksDir] = useState<string>('');
  const [loadingCustomPacks, setLoadingCustomPacks] = useState(false);
  const [globalExcludedApps, setGlobalExcludedApps] = useState<string[]>([]);
  const [uiEngineStatus, setUiEngineStatus] = useState<UiEngineState>({
    activeEngine: 'webview2',
    gpuiAvailable: false,
  });
  const [isSwitchingUiEngine, setIsSwitchingUiEngine] = useState(false);
  const uiEngineSwitchTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const { t } = useTranslation();

  const refreshGlobalExcludedApps = useCallback(async () => {
    try {
      const exclusionData = await bridgeRequest<{ global?: string[] }>('hotkey.getExclusions');
      if (exclusionData && Array.isArray(exclusionData.global)) {
        setGlobalExcludedApps(exclusionData.global);
      }
    } catch {
      // 静默兜底，避免影响初始化及单测环境
    }
  }, []);

  const handleSaveGlobalExclusions = useCallback(async (nextApps: string[]) => {
    const previous = globalExcludedApps;
    setGlobalExcludedApps(nextApps);
    try {
      const res = await bridgeRequest<OperationResult & { apps?: string[] }>('hotkey.setGlobalExclusions', {
        apps: nextApps,
      });
      if (res && res.success === false) {
        throw new Error(res.error || t('hotkeyExclusion.saveFailed', 'Failed to save excluded apps'));
      }
      if (res && Array.isArray(res.apps)) {
        setGlobalExcludedApps(res.apps);
      }
    } catch (error) {
      setGlobalExcludedApps(previous);
      toast.error(t('hotkeyExclusion.saveFailed', 'Failed to save excluded apps'), {
        description: String(error),
      });
    }
  }, [globalExcludedApps, t]);

  const refreshCustomPacks = useCallback(async (): Promise<CustomLanguagePackSummary[]> => {
    setLoadingCustomPacks(true);
    try {
      const res = await listCustomLanguagePacks();
      if (res && res.success) {
        const nextPacks = Array.isArray(res.packs) ? res.packs : [];
        setCustomPacks(nextPacks);
        if (typeof res.directory === 'string') {
          setCustomPacksDir(res.directory);
        }
        return nextPacks;
      }
      return [];
    } catch {
      return [];
    } finally {
      setLoadingCustomPacks(false);
    }
  }, []);

  const handleAccentChange = useCallback(async (id: string) => {
    if (!isAccentColor(id)) return;
    const previousAccent = accent;
    setAccent(id);
    setSettings(prev => ({ ...prev, accentColor: id }));
    applyLocalAppearance({ accentColor: id });

    try {
      const result = await persistAppearanceToBackend({
        theme: settings.theme,
        accentColor: id,
      });
      if (!result?.success) {
        throw new Error(result?.error || t('general.toastSaveFailed'));
      }
    } catch (error) {
      setAccent(curr => (curr === id ? previousAccent : curr));
      setSettings(prev => (prev.accentColor === id ? { ...prev, accentColor: previousAccent } : prev));
      applyLocalAppearance({ accentColor: previousAccent });
      toast.error(t('general.toastSaveFailed'), { description: String(error) });
    }
  }, [accent, settings.theme, t]);

  const applyLanguagePreference = useCallback(async (langValue?: string, systemLang?: string) => {
    if (systemLang) {
      setDetectedSystemLanguage(systemLang);
    }
    if (!langValue) return;
    const normalizedPref = normalizeLanguagePreference(langValue);
    try {
      localStorage.setItem('tools3000:language', normalizedPref);
    } catch (e) {
      void e;
    }
    await loadAndActivateLanguage(normalizedPref, systemLang);
    window.dispatchEvent(new CustomEvent('tools3000:language-changed', { detail: normalizedPref }));
  }, []);

  // 初始化获取设置、全局免打扰进程黑名单与已安装自定义语言包列表
  useEffect(() => {
    let cancelled = false;
    void bridgeRequest<{ global?: string[] }>('hotkey.getExclusions')
      .then((exclusionData) => {
        if (cancelled) return;
        if (exclusionData && Array.isArray(exclusionData.global)) {
          setGlobalExcludedApps(exclusionData.global);
        }
      })
      .catch(() => {
        // 静默兜底，避免影响 GeneralPage 初始化及单测环境
      });
    void listCustomLanguagePacks()
      .then((packRes) => {
        if (cancelled || !packRes || !packRes.success) return;
        setCustomPacks(Array.isArray(packRes.packs) ? packRes.packs : []);
        if (typeof packRes.directory === 'string') {
          setCustomPacksDir(packRes.directory);
        }
      })
      .catch(() => {
        // 忽略自定义语言包列表加载异常
      });
    void bridgeRequest<UiEngineStatusPayload>('uiEngine.get')
      .then((engineRes) => {
        if (cancelled) return;
        setUiEngineStatus(parseUiEngineStatus(engineRes));
      })
      .catch(() => {
        // 静默兜底，避免旧版宿主或单测环境影响设置页初始化
      });
    bridgeRequest<GeneralSettings>('general.getSettings')
      .then((res) => {
        if (cancelled) return;
        setSettings(prev => ({
          ...prev,
          ...res,
          fontFamily: normalizeUiFontPreference(res.fontFamily, 'auto'),
        }));
        if (isAccentColor(res.accentColor)) {
          setAccent(res.accentColor);
        }
        applyLocalAppearance(
          {
            theme: res.theme,
            accentColor: res.accentColor,
            fontFamily: normalizeUiFontPreference(res.fontFamily, 'auto'),
          },
          { dispatchEvents: false },
        );
        const osSystemLang = res.rawSystemLanguage || res.systemLanguage;
        if (osSystemLang) {
          setDetectedSystemLanguage(osSystemLang);
        }
        const normalizedLang = normalizeLanguagePreference(res.language);
        setSettings(prev => ({ ...prev, language: normalizedLang }));
        void loadAndActivateLanguage(normalizedLang, osSystemLang);
      })
      .catch((error) => {
        if (cancelled) return;
        console.error(error);
        toast.error(t('general.loadFailed'));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => { cancelled = true; };
    // i18n.changeLanguage 会换掉 t/i18n 引用；放进依赖会把 IPC 打成几百 Hz，卡死主线程钩子。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 监听后端 appearance:changed 事件与自定义语言包变更事件，保持页面双向数据同步
  useBridgeEvent('appearance:changed', (data: unknown) => {
    if (!data || typeof data !== 'object') return;
    const payload = data as { theme?: unknown; accentColor?: unknown; fontFamily?: unknown };
    if (isThemePreference(payload.theme)) {
      setSettings(prev => ({ ...prev, theme: payload.theme as string }));
    }
    if (isAccentColor(payload.accentColor)) {
      setAccent(payload.accentColor);
      setSettings(prev => ({ ...prev, accentColor: payload.accentColor as string }));
    }
    if (isUiFontPreference(payload.fontFamily)) {
      setSettings(prev => ({
        ...prev,
        fontFamily: normalizeUiFontPreference(payload.fontFamily, 'auto'),
      }));
    }
  });

  useBridgeEvent('i18n:customPacksChanged', () => {
    void refreshCustomPacks();
  });

  useBridgeEvent('hotkeys:changed', (data: unknown) => {
    if (
      data &&
      typeof data === 'object' &&
      Array.isArray((data as { globalExcludedApps?: unknown }).globalExcludedApps)
    ) {
      setGlobalExcludedApps((data as { globalExcludedApps: string[] }).globalExcludedApps);
      return;
    }
    void refreshGlobalExcludedApps();
  });

  useEffect(() => {
    const handleThemeEvent = (e: Event) => {
      const pref = (e as CustomEvent<string>).detail;
      if (isThemePreference(pref)) setSettings(prev => ({ ...prev, theme: pref }));
    };
    const handleLangEvent = (e: Event) => {
      const lang = (e as CustomEvent<string>).detail;
      if (lang) setSettings(prev => ({ ...prev, language: normalizeLanguagePreference(lang) }));
    };
    const handleCustomPacksChanged = (e: Event) => {
      const detail = (e as CustomEvent<CustomLanguagePacksChangedDetail>).detail;
      if (detail && Array.isArray(detail.packs)) {
        setCustomPacks(detail.packs);
      } else {
        void refreshCustomPacks();
      }
      if (detail?.activeLanguage) {
        setSettings(prev => ({ ...prev, language: normalizeLanguagePreference(detail.activeLanguage) }));
      }
    };
    const handleAccentEvent = (e: Event) => {
      const newAccent = (e as CustomEvent<string>).detail;
      if (isAccentColor(newAccent)) {
        setAccent(newAccent);
        setSettings(prev => ({ ...prev, accentColor: newAccent }));
      }
    };
    const handleChangelogPrefEvent = (e: Event) => {
      const enabled = (e as CustomEvent<boolean>).detail;
      if (typeof enabled === 'boolean') {
        setSettings(prev => ({ ...prev, showChangelogOnUpdate: enabled }));
      }
    };
    window.addEventListener('tools3000:theme-changed', handleThemeEvent);
    window.addEventListener('tools3000:language-changed', handleLangEvent);
    window.addEventListener(CUSTOM_LANG_PACKS_CHANGED_EVENT, handleCustomPacksChanged);
    window.addEventListener('tools3000:accent-changed', handleAccentEvent);
    window.addEventListener('tools3000:changelog-pref-changed', handleChangelogPrefEvent);
    const handleVisibilityChange = () => {
      if (document.visibilityState === 'visible') {
        setIsSwitchingUiEngine(false);
      }
    };
    document.addEventListener('visibilitychange', handleVisibilityChange);
    return () => {
      window.removeEventListener('tools3000:theme-changed', handleThemeEvent);
      window.removeEventListener('tools3000:language-changed', handleLangEvent);
      window.removeEventListener(CUSTOM_LANG_PACKS_CHANGED_EVENT, handleCustomPacksChanged);
      window.removeEventListener('tools3000:accent-changed', handleAccentEvent);
      window.removeEventListener('tools3000:changelog-pref-changed', handleChangelogPrefEvent);
      document.removeEventListener('visibilitychange', handleVisibilityChange);
      if (uiEngineSwitchTimerRef.current !== null) {
        clearTimeout(uiEngineSwitchTimerRef.current);
        uiEngineSwitchTimerRef.current = null;
      }
    };
  }, [refreshCustomPacks]);

  const handleSwitchToGpui = useCallback(async () => {
    if (isSwitchingUiEngine) return;
    setIsSwitchingUiEngine(true);
    try {
      const res = await bridgeRequest<OperationResult & { configured?: string }>('uiEngine.set', {
        engine: 'gpui',
        reopen: true,
      });
      if (!res || res.success === false) {
        throw new Error(res?.error || t('general.uiEngineSwitchFailed', 'Failed to switch interface rendering engine'));
      }
      toast.success(
        t('general.uiEngineSwitchingGpui', 'Seamlessly switching to GPUI 0.3 Native engine...'),
      );
      if (uiEngineSwitchTimerRef.current !== null) {
        clearTimeout(uiEngineSwitchTimerRef.current);
      }
      uiEngineSwitchTimerRef.current = setTimeout(() => {
        uiEngineSwitchTimerRef.current = null;
        setIsSwitchingUiEngine(false);
      }, 1200);
    } catch (error) {
      setIsSwitchingUiEngine(false);
      toast.error(
        t('general.uiEngineSwitchFailed', 'Failed to switch interface rendering engine'),
        { description: error instanceof Error ? error.message : String(error) },
      );
    }
  }, [isSwitchingUiEngine, t]);

  // 保存单个设置项
  const updateSetting = useCallback(async <K extends keyof GeneralSettings,>(key: K, value: GeneralSettings[K]) => {
    const previous = settings[key];
    setSettings(prev => ({ ...prev, [key]: value }));

    const applyLocalValue = async (localValue: GeneralSettings[K]) => {
      if (key === 'language') {
        await applyLanguagePreference(String(localValue));
      } else if (key === 'theme') {
        applyLocalAppearance({ theme: localValue });
      } else if (key === 'fontFamily') {
        applyLocalAppearance({ fontFamily: localValue });
      }
    };
    await applyLocalValue(value);

    try {
      const result = key === 'theme'
        ? await persistAppearanceToBackend({ theme: value, accentColor: accent })
        : await bridgeRequest<OperationResult>('general.updateSettings', { [key]: value });
      if (!result?.success) throw new Error(result?.error || t('general.toastSaveFailed'));
    } catch (error) {
      setSettings(prev => prev[key] === value ? { ...prev, [key]: previous } : prev);
      await applyLocalValue(previous);
      toast.error(t('general.toastSaveFailed'), { description: String(error) });
    }
  }, [accent, applyLanguagePreference, settings, t]);

  const handleToggleRunAsAdmin = async (checked: boolean) => {
    if (isRestartingElevated) return;
    const previous = settings.runAsAdmin;
    setSettings(prev => ({ ...prev, runAsAdmin: checked }));
    try {
      const persist = await bridgeRequest<OperationResult>('general.updateSettings', { runAsAdmin: checked });
      if (!persist.success) throw new Error(persist.error || t('general.toastSaveFailed'));

      if (checked && !settings.elevated) {
        setIsRestartingElevated(true);
        const result = await bridgeRequest<OperationResult & { alreadyElevated?: boolean }>(
          'app.restartElevated',
        );
        if (result.alreadyElevated) {
          setSettings(prev => ({ ...prev, elevated: true }));
          setIsRestartingElevated(false);
          return;
        }
        if (!result.success) {
          setIsRestartingElevated(false);
          toast.error(result.cancelled ? t('general.runAsAdminCancelled') : t('general.runAsAdminFailed'));
        }
        return;
      }

      if (!checked && settings.elevated) {
        setIsRestartingElevated(true);
        const result = await bridgeRequest<OperationResult>('app.restartDemoted');
        if (!result || !result.success) {
          setIsRestartingElevated(false);
          toast.info(result?.error || t('general.runAsAdminDemoteSaved'));
        }
        return;
      }
    } catch (error) {
      setSettings(prev => ({ ...prev, runAsAdmin: previous }));
      setIsRestartingElevated(false);
      toast.error(t('general.toastSaveFailed'), { description: String(error) });
    }
  };

  const handleReopenOnboarding = () => {
    if (onOpenOnboarding) {
      void bridgeRequest('general.updateSettings', { showOnboarding: true }, { silent: true }).catch(() => undefined);
      onOpenOnboarding();
    } else {
      void updateSetting('showOnboarding', true);
    }
  };

  // ── 数据管理操作 ─────────────────────────────────────────────────────────
  const handleExportConfig = async () => {
    try {
      const result = await bridgeRequest<OperationResult>('config.export');
      if (result.cancelled) return;
      if (!result.success) throw new Error(result.error || t('general.exportFailed'));
      toast.success(t('general.exportSuccess'));
    } catch (e) {
      toast.error(t('general.exportFailed'), { description: String(e) });
    }
  };

  const [confirmResetOpen, setConfirmResetOpen] = useState(false);

  const handleImportConfig = async () => {
    try {
      const result = await bridgeRequest<OperationResult>('config.import');
      if (result.cancelled) return;
      if (!result.success) throw new Error(result.error || t('general.importFailed'));
      toast.success(t('general.importSuccess'));
      const refreshed = await bridgeRequest<GeneralSettings>('general.getSettings');
      setSettings(prev => ({ ...prev, ...refreshed }));
      if (isAccentColor(refreshed.accentColor)) {
        setAccent(refreshed.accentColor);
      }
      applyLanguagePreference(refreshed.language, refreshed.rawSystemLanguage || refreshed.systemLanguage);
      applyLocalAppearance({ theme: refreshed.theme, accentColor: refreshed.accentColor, fontFamily: refreshed.fontFamily });
      void persistAppearanceToBackend({ theme: refreshed.theme, accentColor: refreshed.accentColor, fontFamily: refreshed.fontFamily });
      void refreshGlobalExcludedApps();
    } catch (e) {
      toast.error(t('general.importFailed'), { description: String(e) });
    }
  };

  const handleResetConfig = async () => {
    setConfirmResetOpen(false);
    try {
      const result = await bridgeRequest<OperationResult>('config.reset');
      if (!result.success) throw new Error(result.error || t('general.resetFailed'));
      toast.success(t('general.resetSuccess'));
      const res = await bridgeRequest<GeneralSettings>('general.getSettings');
      setSettings(prev => ({ ...prev, ...res }));
      if (isAccentColor(res.accentColor)) {
        setAccent(res.accentColor);
      }
      applyLanguagePreference(res.language, res.rawSystemLanguage || res.systemLanguage);
      applyLocalAppearance({ theme: res.theme, accentColor: res.accentColor, fontFamily: res.fontFamily });
      void persistAppearanceToBackend({ theme: res.theme, accentColor: res.accentColor, fontFamily: res.fontFamily });
      void refreshGlobalExcludedApps();
    } catch (e) {
      toast.error(t('general.resetFailed'), { description: String(e) });
    }
  };

  const refreshAllAfterRestore = useCallback(async () => {
    try {
      const res = await bridgeRequest<GeneralSettings>('general.getSettings');
      setSettings(prev => ({ ...prev, ...res }));
      if (isAccentColor(res.accentColor)) {
        setAccent(res.accentColor);
      }
      applyLanguagePreference(res.language, res.rawSystemLanguage || res.systemLanguage);
      applyLocalAppearance({ theme: res.theme, accentColor: res.accentColor, fontFamily: res.fontFamily });
      void persistAppearanceToBackend({ theme: res.theme, accentColor: res.accentColor, fontFamily: res.fontFamily });
      void refreshGlobalExcludedApps();
    } catch {
      // 忽略静默刷新异常
    }
  }, [applyLanguagePreference, refreshGlobalExcludedApps]);

  const normalizedSelectedLanguage = normalizeLanguagePreference(settings.language);

  const languageSelectOptions = useMemo<SelectOption[]>(() => {
    const overrideSet = new Set<string>();
    const extensionPacks: CustomLanguagePackSummary[] = [];
    for (const pack of customPacks) {
      if (pack.isOfficialOverride) {
        overrideSet.add(pack.officialTag || pack.id);
      } else {
        extensionPacks.push(pack);
      }
    }

    const options: SelectOption[] = [
      { value: 'auto', label: t('general.langAuto') },
      ...SUPPORTED_LANGUAGES.map((opt) => ({
        value: opt.code,
        label: opt.nativeName,
        ...(overrideSet.has(opt.code)
          ? { badge: t('general.customLangPackOverrideShort', 'Overridden') }
          : {}),
      })),
    ];

    const customGroupLabel = t('general.customLangPackGroupLabel', 'Custom Language Packs');
    for (const pack of extensionPacks) {
      options.push({
        value: toCustomLanguagePreference(pack.id),
        label: pack.nativeName || pack.name || pack.id,
        groupLabel: customGroupLabel,
        badge:
          pack.dir === 'rtl'
            ? t('general.customLangPackCustomRtlShort', 'Custom · RTL')
            : t('general.customLangPackCustomShort', 'Custom'),
      });
    }

    if (
      isCustomLanguagePreference(normalizedSelectedLanguage) &&
      !options.some((opt) => opt.value === normalizedSelectedLanguage)
    ) {
      const customId = extractCustomPackId(normalizedSelectedLanguage) || normalizedSelectedLanguage;
      options.push({
        value: normalizedSelectedLanguage,
        label: customId,
        groupLabel: customGroupLabel,
        badge: t('general.customLangPackCustomShort', 'Custom'),
      });
    }

    return options;
  }, [customPacks, normalizedSelectedLanguage, t]);

  if (loading) {
    return <PageSkeleton cards={3} rowsPerCard={4} />;
  }

  return (
    <div className="general-page" style={{ animation: 'fadeIn 0.3s ease' }}>
      {/* ── 1. 启动与运行权限 ───────────────────────────────────────── */}
      <SettingGroup title={t('general.startupAndPrivilege')} icon={<Zap size={20} strokeWidth={2.5} />}>
        <Card>
          <Toggle
            id="autoStart"
            label={t('general.autoStart')}
            description={t('general.autoStartDesc')}
            checked={settings.autoStart}
            onChange={(v) => updateSetting('autoStart', v)}
          />
          <Toggle
            id="runAsAdmin"
            label={t('general.runAsAdmin')}
            description={settings.elevated ? t('general.runAsAdminActive') : t('general.runAsAdminDesc')}
            checked={settings.runAsAdmin}
            onChange={handleToggleRunAsAdmin}
            disabled={isRestartingElevated}
          />
          <Toggle
            id="minimizeToTray"
            label={t('general.minimizeToTray')}
            description={t('general.minimizeToTrayDesc')}
            checked={settings.minimizeToTray}
            onChange={(v) => updateSetting('minimizeToTray', v)}
          />
          <SettingRow label={t('general.fullscreenMode')} description={t('general.fullscreenModeDesc')}>
            <Select
              id="fullscreenMode"
              value={settings.fullscreenMode || 'smart'}
              onChange={(v) => updateSetting('fullscreenMode', v)}
              options={[
                { value: 'smart', label: t('general.fullscreenModeSmart') },
                { value: 'strict_all', label: t('general.fullscreenModeStrictAll') },
                { value: 'gesture_only', label: t('general.fullscreenModeGestureOnly') },
                { value: 'off', label: t('general.fullscreenModeOff') },
              ]}
            />
          </SettingRow>
          <SubSettingGroup>
            <SettingRow
              layout="vertical"
              label={t('general.dndProcessBlacklistTitle', 'Do Not Disturb Process Blacklist')}
              description={t(
                'general.dndProcessBlacklistDesc',
                'Automatically pause global shortcuts, mouse gestures, key remapping, window management, and overlays while any listed app is active (supports .exe, .bin, etc.; synced with Global Excluded Apps).',
              )}
            >
              <HotkeyAppExclusionBar
                apps={globalExcludedApps}
                compact
                emptyText={t(
                  'general.dndProcessBlacklistEmpty',
                  'No Do Not Disturb apps yet. Add game or app processes (e.g. League of Legends.exe, game.bin) or pick a running window.',
                )}
                pickerTitle={t(
                  'general.dndProcessBlacklistPickerTitle',
                  'Pick App to Add to Do Not Disturb Blacklist',
                )}
                onChange={(nextApps) => void handleSaveGlobalExclusions(nextApps)}
              />
            </SettingRow>
          </SubSettingGroup>
          <FileManagerSettingsSection />
        </Card>
      </SettingGroup>

      {/* ── 2. 界面与语言 ───────────────────────────────────────────── */}
      <SettingGroup title={t('general.uiAndLang')} icon={<Globe size={20} strokeWidth={2.5} />}>
        <Card>
          <SettingRow label={t('general.language')} description={t('general.languageDesc')}>
            <Select
              id="language"
              value={normalizedSelectedLanguage}
              onChange={(v) => updateSetting('language', v)}
              maxHeight={340}
              options={languageSelectOptions}
            />
          </SettingRow>

          <CustomLanguagePackPanel
            currentLanguagePreference={normalizedSelectedLanguage}
            systemLanguage={settings.rawSystemLanguage || settings.systemLanguage}
            packs={customPacks}
            packsDirectory={customPacksDir}
            loadingPacks={loadingCustomPacks}
            onRefreshPacks={refreshCustomPacks}
            onActivateLanguagePreference={(nextPref) => updateSetting('language', nextPref)}
          />

          <SettingRow label={t('general.theme')} description={t('general.themeDesc')} layout="vertical">
            <div id="theme" className="general-theme-cards" role="radiogroup" aria-label={t('general.theme')}>
              {([
                { value: 'system', labelKey: 'general.themeSystem', previewClass: 'is-system' },
                { value: 'light',  labelKey: 'general.themeLight',  previewClass: 'is-light' },
                { value: 'dark',   labelKey: 'general.themeDark',   previewClass: 'is-dark' },
              ] as const).map((opt) => {
                const isSelected = (settings.theme || 'system') === opt.value;
                const renderWireframe = (surface: 'light' | 'dark', extraClass = '') => (
                  <span className={`general-theme-preview__scene general-theme-preview__scene--${surface} ${extraClass}`}>
                    <span className="general-theme-preview__sidebar">
                      <span className="general-theme-preview__brand-bar" />
                      <span className="general-theme-preview__nav-pill is-accent" />
                      <span className="general-theme-preview__nav-pill" />
                      <span className="general-theme-preview__nav-pill is-short" />
                    </span>
                    <span className="general-theme-preview__canvas">
                      <span className="general-theme-preview__heading" />
                      <span className="general-theme-preview__card">
                        <span className="general-theme-preview__line" />
                        <span className="general-theme-preview__toggle-dot" />
                      </span>
                      <span className="general-theme-preview__card is-short">
                        <span className="general-theme-preview__line is-muted" />
                      </span>
                    </span>
                  </span>
                );
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={isSelected}
                    className={`general-theme-card ${isSelected ? 'is-active' : ''}`}
                    onClick={() => updateSetting('theme', opt.value)}
                  >
                    <span className={`general-theme-preview ${opt.previewClass}`} aria-hidden="true">
                      {opt.value === 'system' ? (
                        <>
                          {renderWireframe('light')}
                          {renderWireframe('dark', 'general-theme-preview__scene--split-right')}
                          <span className="general-theme-preview__split-seam" />
                        </>
                      ) : (
                        renderWireframe(opt.value)
                      )}
                    </span>
                    <span className="general-theme-card__footer">
                      <span className="general-theme-card__label">{t(opt.labelKey)}</span>
                      <span className="general-theme-card__radio" aria-hidden="true">
                        {isSelected && <Check size={10} strokeWidth={3} />}
                      </span>
                    </span>
                  </button>
                );
              })}
            </div>
          </SettingRow>

          <SettingRow label={t('general.accentColor')} description={t('general.accentColorDesc')} layout="vertical">
            <div className="general-accent-swatches">
              {ACCENT_PRESETS.map((preset) => {
                const isSelected = accent === preset.id;
                const label = t(preset.labelKey);
                return (
                  <button
                    key={preset.id}
                    type="button"
                    aria-pressed={isSelected}
                    className={`general-accent-btn ${isSelected ? 'active' : ''}`}
                    onClick={() => handleAccentChange(preset.id)}
                    style={{ '--accent-dot-color': preset.color } as React.CSSProperties}
                    title={label}
                  >
                    <span
                      className="general-accent-dot"
                      style={{ backgroundColor: preset.color }}
                    >
                      {isSelected && <Check size={13} strokeWidth={2.9} className="general-accent-check" aria-hidden="true" />}
                    </span>
                    <span className="general-accent-label">{label}</span>
                  </button>
                );
              })}
            </div>
          </SettingRow>

          <SettingRow
            label={t('general.uiFontTitle', 'Interface Font')}
            description={t(
              'general.uiFontDesc',
              'Use the built-in crisp Noto Sans SC (isolated from broken local fonts) or switch to native Windows system fonts (Microsoft YaHei UI / Segoe UI).',
            )}
            layout="vertical"
          >
            <div id="uiFontFamily" className="general-segmented" role="radiogroup" aria-label={t('general.uiFontTitle', 'Interface Font')}>
              {([
                { value: 'auto', label: t('general.uiFontBundled', 'Built-in Noto Sans SC (Recommended)') },
                { value: 'system', label: t('general.uiFontSystem', 'System Default (Microsoft YaHei UI)') },
              ] as const).map((opt) => {
                const activeFont = normalizeUiFontPreference(settings.fontFamily, 'auto');
                const isSelected = activeFont === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={isSelected}
                    className={`general-segmented__btn ${isSelected ? 'is-active' : ''}`}
                    onClick={() => updateSetting('fontFamily', opt.value)}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </SettingRow>

          {uiEngineStatus.gpuiAvailable && (
            <SettingRow
              label={
                <span className="general-page__engine-label">
                  <Cpu size={15} strokeWidth={2.2} className="general-page__engine-icon" aria-hidden="true" />
                  <span>{t('general.uiEngineTitle', 'Interface Rendering Engine')}</span>
                </span>
              }
              description={t(
                'general.uiEngineDesc',
                'Currently running WebView2 Classic. Switch seamlessly to GPUI 0.3 Native without restarting Tools3000.',
              )}
            >
              <div
                id="uiEngineSwitcher"
                className="general-page__engine-switcher"
                role="group"
                aria-label={t('general.uiEngineTitle', 'Interface Rendering Engine')}
                data-active-engine={uiEngineStatus.activeEngine}
              >
                <button
                  type="button"
                  className="general-page__engine-btn is-active"
                  aria-pressed="true"
                  disabled={isSwitchingUiEngine}
                  title={t('general.uiEngineCurrentTip', 'Currently active rendering engine')}
                >
                  <Check size={14} strokeWidth={2.6} className="general-page__engine-check" aria-hidden="true" />
                  <span>{t('general.uiEngineWebView2', 'WebView2 Classic')}</span>
                </button>
                <button
                  type="button"
                  className="general-page__engine-btn is-switch"
                  aria-pressed="false"
                  aria-busy={isSwitchingUiEngine}
                  disabled={isSwitchingUiEngine}
                  onClick={() => void handleSwitchToGpui()}
                >
                  {isSwitchingUiEngine ? (
                    <Loader2 size={14} strokeWidth={2.4} className="uikit-spin-icon" aria-hidden="true" />
                  ) : (
                    <Layers size={14} strokeWidth={2.2} aria-hidden="true" />
                  )}
                  <span>
                    {isSwitchingUiEngine
                      ? t('general.uiEngineSwitchingBtn', 'Switching...')
                      : t('general.uiEngineSwitchToGpui', 'Switch to GPUI 0.3 Native')}
                  </span>
                </button>
              </div>
            </SettingRow>
          )}

          <SettingRow label={t('general.trayIconTheme')} description={t('general.trayIconThemeDesc')} layout="vertical">
            <div id="trayIconTheme" className="general-segmented" role="radiogroup" aria-label={t('general.trayIconTheme')}>
              {([
                { value: 'system', labelKey: 'general.trayIconThemeSystem' },
                { value: 'light',  labelKey: 'general.trayIconThemeLight' },
                { value: 'dark',   labelKey: 'general.trayIconThemeDark' },
                { value: 'color',  labelKey: 'general.trayIconThemeColor' },
              ] as const).map((opt) => {
                const isSelected = (settings.trayIconTheme || 'system') === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={isSelected}
                    title={t(opt.labelKey)}
                    className={`general-segmented__btn ${isSelected ? 'is-active' : ''}`}
                    onClick={() => updateSetting('trayIconTheme', opt.value)}
                  >
                    {t(opt.labelKey)}
                  </button>
                );
              })}
            </div>
          </SettingRow>

          <SettingRow
            label={t('general.trayLeftClickAction', 'Tray icon left-click')}
            description={t('general.trayLeftClickActionDesc', 'Choose what happens when clicking the system tray icon (also helps third-party docks that forward single clicks)')}
            layout="vertical"
          >
            <div id="trayLeftClickAction" className="general-segmented" role="radiogroup" aria-label={t('general.trayLeftClickAction', 'Tray icon left-click')}>
              {([
                { value: 'double_click', labelKey: 'general.trayLeftClickDoubleClick', fallback: 'Double-click to open' },
                { value: 'open_settings', labelKey: 'general.trayLeftClickOpenSettings', fallback: 'Single-click to open' },
                { value: 'open_menu', labelKey: 'general.trayLeftClickOpenMenu', fallback: 'Single-click to open menu' },
                { value: 'trigger_feature', labelKey: 'general.trayLeftClickTriggerFeature', fallback: 'Single-click to run feature' },
              ] as const).map((opt) => {
                const isSelected = (settings.trayLeftClickAction || 'double_click') === opt.value;
                const optLabel = t(opt.labelKey, opt.fallback);
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={isSelected}
                    title={optLabel}
                    className={`general-segmented__btn ${isSelected ? 'is-active' : ''}`}
                    onClick={() => updateSetting('trayLeftClickAction', opt.value)}
                  >
                    {optLabel}
                  </button>
                );
              })}
            </div>
          </SettingRow>
          {(settings.trayLeftClickAction || 'double_click') === 'trigger_feature' && (
            <SubSettingGroup>
              <SettingRow
                label={t('general.trayLeftClickFeature', 'Feature triggered on left-click')}
                description={t(
                  'general.trayLeftClickFeatureDesc',
                  'Runs immediately on left-click (right-click opens the tray menu, middle-click opens Settings)'
                )}
              >
                <Select
                  id="trayLeftClickFeature"
                  value={settings.trayLeftClickFeature || 'screenshot'}
                  onChange={(v) => updateSetting('trayLeftClickFeature', v as TrayLeftClickFeature)}
                  options={TRAY_LEFT_CLICK_FEATURE_OPTIONS.map((opt) => ({
                    value: opt.value,
                    label: t(opt.labelKey, opt.fallback),
                  }))}
                />
              </SettingRow>
            </SubSettingGroup>
          )}
        </Card>
      </SettingGroup>

      {/* ── 3. 版本更新与新手引导 ───────────────────────────────────── */}
      <SettingGroup title={t('general.updatesAndGuide')} icon={<Sparkles size={20} strokeWidth={2.5} />}>
        <Card>
          <Toggle
            id="checkUpdates"
            label={t('general.checkUpdates')}
            description={t('general.checkUpdatesDesc')}
            checked={settings.checkUpdates}
            onChange={(v) => updateSetting('checkUpdates', v)}
          />
          <SubSettingGroup disabled={!settings.checkUpdates}>
            <Toggle
              id="autoDownloadUpdates"
              label={t('general.autoDownloadUpdates', 'Auto-download updates')}
              description={t('general.autoDownloadUpdatesDesc', 'Automatically download and verify SHA-256 checksums in the background when a new version is found')}
              checked={settings.autoDownloadUpdates ?? true}
              onChange={(v) => updateSetting('autoDownloadUpdates', v)}
              disabled={!settings.checkUpdates}
            />
          </SubSettingGroup>
          <Toggle
            id="showChangelogOnUpdate"
            label={t('general.showChangelogOnUpdate')}
            description={t('general.showChangelogOnUpdateDesc')}
            checked={settings.showChangelogOnUpdate ?? true}
            onChange={(v) => {
              void updateSetting('showChangelogOnUpdate', v);
              window.dispatchEvent(new CustomEvent<boolean>('tools3000:changelog-pref-changed', { detail: v }));
            }}
          />
          <SettingRow label={t('general.reopenOnboardingLabel')} description={t('general.reopenOnboardingDesc')}>
            <Button variant="secondary" onClick={handleReopenOnboarding}>
              <Sparkles size={15} style={{ marginInlineEnd: 6 }} />
              {t('general.reopenOnboardingBtn')}
            </Button>
          </SettingRow>
        </Card>
      </SettingGroup>

      {/* ── 3.5 隐私与数据透明 ──────────────────────────────────────── */}
      <SettingGroup
        title={t('general.privacyGroup', 'Privacy & Data Transparency')}
        icon={<ShieldCheck size={20} strokeWidth={2.4} />}
      >
        <Card>
          <div className="general-page__privacy-banner" role="note">
            <ShieldCheck size={17} strokeWidth={2.2} className="general-page__privacy-icon" aria-hidden="true" />
            <span>
              {t(
                'general.privacyGuaranteeBanner',
                'Core features run 100% locally. No device IDs, no IP storage, and no clipboard, file, or keystroke telemetry are ever collected.',
              )}
            </span>
          </div>
          <Toggle
            id="anonymousUpdatePing"
            label={t('general.anonymousUpdatePing', 'Anonymous update count & coarse environment/module tiers')}
            description={t(
              'general.anonymousUpdatePingDesc',
              'Send 3 physically decoupled requests covering version/OS, monthly fixed-disk/monitor/RAM buckets, and 72h steady-state built-in module adoption — zero device IDs, zero IP storage, opt-out in one click',
            )}
            checked={settings.anonymousUpdatePing ?? true}
            onChange={(v) => updateSetting('anonymousUpdatePing', v)}
          />
          <PrivacyPingPreviewCard
            checkUpdates={settings.checkUpdates}
            anonymousUpdatePing={settings.anonymousUpdatePing ?? true}
            theme={settings.theme}
            language={settings.language}
          />
        </Card>
      </SettingGroup>

      {/* ── 4. 配置备份、同步与迁移 ─────────────────────────────────── */}
      <SettingGroup title={t('general.backupAndMigration')} icon={<Database size={20} strokeWidth={2.5} />}>
        <Card>
          <SettingRow
            label={t('general.portableMode')}
            description={t('general.portableModeDesc')}
            layout="vertical"
          >
            <div className="general-page__portable-bar">
              <span className={`general-page__mode-pill ${settings.isPortableMode ? 'is-portable' : ''}`}>
                {settings.isPortableMode ? (
                  <>
                    <Package size={13} strokeWidth={2} />
                    <span>{t('general.portableModeActive')}</span>
                  </>
                ) : (
                  <>
                    <HardDrive size={13} strokeWidth={2} />
                    <span>{t('general.portableModeStandard')}</span>
                  </>
                )}
              </span>
              {settings.dataDirectory && (
                <div className="general-page__data-dir-actions">
                  <CodeBadge title={settings.dataDirectory}>{settings.dataDirectory}</CodeBadge>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void bridgeRequest('system.openFolder', { path: settings.dataDirectory })}
                    title={t('general.openDataDirBtn')}
                  >
                    <FolderOpen size={14} />
                    <span>{t('general.openDataDirBtn')}</span>
                  </Button>
                </div>
              )}
            </div>
          </SettingRow>
        </Card>

        <CloudBackupCard onConfigRestored={() => void refreshAllAfterRestore()} />

        <Card>
          <SettingRow label={t('general.localConfigTransfer')} description={t('general.localConfigTransferDesc')}>
            <div className="general-page__inline-actions">
              <Button variant="secondary" onClick={handleExportConfig}>
                <Download size={15} />
                <span>{t('common.export')}</span>
              </Button>
              <Button variant="secondary" onClick={handleImportConfig}>
                <Upload size={15} />
                <span>{t('common.import')}</span>
              </Button>
            </div>
          </SettingRow>
        </Card>
      </SettingGroup>

      {/* ── 5. 诊断日志与排障 ───────────────────────────────────────── */}
      <SettingGroup title={t('general.diagnosticsAndLogs')} icon={<Settings size={20} strokeWidth={2.5} />}>
        <Card>
          <Toggle
            id="autoReleaseSettingsMemory"
            label={t('general.autoReleaseSettingsMemory')}
            description={t('general.autoReleaseSettingsMemoryDesc')}
            checked={settings.autoReleaseSettingsMemory ?? true}
            onChange={(v) => updateSetting('autoReleaseSettingsMemory', v)}
          />

          {onNavigate && (
            <SettingRow
              label={t('performancePage.lifecycleGroup')}
              description={t('performancePage.lifecycleSubtitle')}
            >
              <Button variant="secondary" onClick={() => onNavigate('performance')}>
                <MemoryStick size={15} />
                <span>{t('general.viewMemoryLifecycleBtn')}</span>
                <ArrowUpRight size={13} />
              </Button>
            </SettingRow>
          )}

          <SettingRow label={t('general.logLevel')} description={t('general.logLevelDesc')}>
            <Select
              id="log-level"
              value={settings.logLevel}
              onChange={(v) => updateSetting('logLevel', v)}
              options={[
                { value: 'trace', label: 'Trace' },
                { value: 'debug', label: 'Debug' },
                { value: 'info', label: 'Info' },
                { value: 'warn', label: 'Warning' },
                { value: 'error', label: 'Error' },
              ]}
            />
          </SettingRow>

          <SettingRow label={t('general.logRetentionDays')} description={t('general.logRetentionDaysDesc')}>
            <Select
              id="log-retention-days"
              value={String(settings.logRetentionDays ?? 7)}
              onChange={(v) => updateSetting('logRetentionDays', Number(v))}
              options={[
                { value: '3', label: t('general.retention3Days', '3 Days') },
                { value: '7', label: t('general.retention7Days', '7 Days (Recommended)') },
                { value: '14', label: t('general.retention14Days', '14 Days') },
                { value: '30', label: t('general.retention30Days', '30 Days') },
                { value: '0', label: t('general.retentionForever', 'Keep Forever') },
              ]}
            />
          </SettingRow>

          <SettingRow label={t('general.openLogDir', 'Log Directory')} description={t('general.openLogDirDesc', 'Open the folder containing diagnostic and troubleshooting logs')}>
            <Button
              variant="secondary"
              onClick={() => {
                void bridgeRequest('app.openLogDir');
              }}
            >
              <FolderOpen size={15} style={{ marginInlineEnd: 6 }} />
              {t('general.openLogDirBtn', 'Open Log Directory')}
            </Button>
          </SettingRow>

          <SettingRow label={t('general.exportLogs', 'Export Diagnostic Logs')} description={t('general.exportLogsDesc', 'Export all diagnostic logs and system environment reports as a file')}>
            <Button
              variant="secondary"
              onClick={async () => {
                try {
                  const res = await bridgeRequest<{ success: boolean; cancelled?: boolean; error?: string }>('app.exportLogs');
                  if (res.cancelled) return;
                  if (!res.success) throw new Error(res.error || t('general.exportFailed', 'Export failed'));
                  toast.success(t('general.exportLogsSuccess', 'Diagnostic logs exported and highlighted successfully'));
                } catch (e) {
                  toast.error(t('general.exportLogsFailed', 'Failed to export diagnostic logs'), { description: String(e) });
                }
              }}
            >
              <Download size={15} style={{ marginInlineEnd: 6 }} />
              {t('general.exportLogsBtn', 'Export Logs')}
            </Button>
          </SettingRow>
        </Card>
      </SettingGroup>

      {/* ── 6. 重置与恢复（沉底危险区防误触） ──────────────────────── */}
      <SettingGroup title={t('general.dangerZone')} icon={<AlertTriangle size={20} strokeWidth={2.5} />}>
        <Card className="general-page__danger-card">
          <SettingRow label={t('general.resetConfig')} description={t('general.resetConfigDesc')}>
            <Button variant="danger" onClick={() => setConfirmResetOpen(true)}>
              <RotateCcw size={16} />
              <span>{t('common.reset')}</span>
            </Button>
          </SettingRow>
        </Card>
      </SettingGroup>

      <ConfirmModal
        open={confirmResetOpen}
        title={t('general.resetConfig')}
        description={t('general.resetConfirmMsg')}
        confirmText={t('common.reset')}
        onConfirm={handleResetConfig}
        onClose={() => setConfirmResetOpen(false)}
      />
    </div>
  );
};
