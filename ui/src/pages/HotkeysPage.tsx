/* ─────────────────────────────────────────────────────────────────────────────
 * HotkeysPage — 全局快捷键一览独立管理页（系统总控固定第 3 菜单）
 *
 * 核心能力:
 *   1. 实时健康度概览（全部 / 生效中 / 仅录制态 / 内部冲突 / 外部冲突 / 未绑定）+ 一键复检；
 *   2. 页内即时过滤（按功能名称或快捷键组合快速检索）；
 *   3. 严格按 hotkeyCatalog 6 大业务域有序分组（含独立「窗口管理」分组）；
 *   4. 支持单条热键重绑、单热键专业软件自动让位弹窗与全局快捷键自动让位应用列表。
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, useCallback, useMemo, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Keyboard,
  RefreshCw,
  CheckCircle2,
  Layers,
  AlertTriangle,
  AlertOctagon,
  MinusCircle,
  Ban,
  Camera,
  RotateCcw,
  Search,
  X,
} from 'lucide-react';
import {
  Card,
  SettingRow,
  SettingGroup,
  Select,
  Button,
  Modal,
  PageSkeleton,
} from '../components/UIKit';
import { HotkeyAppExclusionBar } from '../components/business/HotkeyAppExclusionBar';
import { CaptureActionShortcutsRows } from '../components/business/CaptureActionShortcutsRows';
import { HotkeyRecorder } from '../components/HotkeyRecorder';
import { HotkeyStatusBadge, type HotkeyEntry } from '../components/HotkeyStatusBadge';
import { bridgeRequest, useBridgeEvent } from '../hooks/useBridge';
import { groupHotkeysByDomain, resolveHotkeyLabel, sortHotkeysByPriority } from '../config/hotkeyCatalog';
import { localizeHotkeyConflictMessage } from '../utils/hotkeyConflictI18n';
import {
  CAPTURE_ACTION_SHORTCUT_SPECS,
  DEFAULT_CAPTURE_ACTION_SHORTCUTS,
  isCaptureShortcutsDefault,
  type CaptureActionShortcutKey,
  type CaptureActionShortcutValues,
} from '../config/captureShortcuts';
import {
  DEFAULT_SEARCH_PREVIEW_SHORTCUT,
  isReservedSearchShortcut,
  normalizeSearchShortcut,
} from '../config/searchShortcuts';
import './HotkeysPage.css';

interface OperationResult {
  success: boolean;
  error?: string;
  shortcut?: string;
  overrideSystemHotkey?: boolean;
}

interface CaptureContextualSettings extends Partial<CaptureActionShortcutValues> {
  regionHistoryKey?: string;
}

const DEFAULT_REGION_HISTORY_KEY = 'R';

export const HotkeysPage: FC = () => {
  const { t } = useTranslation();
  const [loading, setLoading] = useState(true);
  const [refreshingHotkeys, setRefreshingHotkeys] = useState(false);
  const [hotkeys, setHotkeys] = useState<HotkeyEntry[]>([]);
  const [globalExcludedApps, setGlobalExcludedApps] = useState<string[]>([]);
  const [captureShortcuts, setCaptureShortcuts] = useState<CaptureActionShortcutValues>({
    ...DEFAULT_CAPTURE_ACTION_SHORTCUTS,
  });
  const [regionHistoryKey, setRegionHistoryKey] = useState<string>(DEFAULT_REGION_HISTORY_KEY);
  const [searchPreviewShortcut, setSearchPreviewShortcut] = useState<string>(DEFAULT_SEARCH_PREVIEW_SHORTCUT);
  const [editingExclusionHotkey, setEditingExclusionHotkey] = useState<HotkeyEntry | null>(null);
  const [filterText, setFilterText] = useState('');

  const applyCaptureSettingsSnapshot = useCallback((capData?: CaptureContextualSettings | null) => {
    if (!capData || typeof capData !== 'object') return;
    setCaptureShortcuts((prev) => ({
      shortcutPin: typeof capData.shortcutPin === 'string' ? capData.shortcutPin : prev.shortcutPin,
      shortcutOcr: typeof capData.shortcutOcr === 'string' ? capData.shortcutOcr : prev.shortcutOcr,
      shortcutTranslate:
        typeof capData.shortcutTranslate === 'string' ? capData.shortcutTranslate : prev.shortcutTranslate,
      shortcutQrCode:
        typeof capData.shortcutQrCode === 'string' ? capData.shortcutQrCode : prev.shortcutQrCode,
      shortcutScrollCapture:
        typeof capData.shortcutScrollCapture === 'string'
          ? capData.shortcutScrollCapture
          : prev.shortcutScrollCapture,
    }));
    if (typeof capData.regionHistoryKey === 'string') {
      setRegionHistoryKey(capData.regionHistoryKey);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      bridgeRequest<HotkeyEntry[]>('hotkey.getAll'),
      bridgeRequest<{ global?: string[] }>('hotkey.getExclusions').catch(() => ({ global: [] })),
      bridgeRequest<CaptureContextualSettings>('capture.getSettings').catch(() => null),
      bridgeRequest<{ previewShortcut?: string }>('search.getSettings').catch(() => null),
    ])
      .then(([hotkeyData, exclusionData, capData, searchData]) => {
        if (cancelled) return;
        setHotkeys(Array.isArray(hotkeyData) ? sortHotkeysByPriority(hotkeyData) : []);
        if (exclusionData && Array.isArray(exclusionData.global)) {
          setGlobalExcludedApps(exclusionData.global);
        }
        applyCaptureSettingsSnapshot(capData);
        if (searchData && typeof searchData.previewShortcut === 'string') {
          setSearchPreviewShortcut(normalizeSearchShortcut(searchData.previewShortcut));
        }
      })
      .catch((error) => {
        if (cancelled) return;
        console.error(error);
        toast.error(t('general.loadFailed'));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
    // 仅挂载时初始化拉取一次，避免切换语言更新 t 引用导致重复 IPC
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const reloadHotkeysSilently = useCallback(() => {
    void Promise.all([
      bridgeRequest<HotkeyEntry[]>('hotkey.getAll'),
      bridgeRequest<{ global?: string[] }>('hotkey.getExclusions').catch(() => ({ global: [] })),
      bridgeRequest<CaptureContextualSettings>('capture.getSettings').catch(() => null),
      bridgeRequest<{ previewShortcut?: string }>('search.getSettings').catch(() => null),
    ])
      .then(([hotkeyData, exclusionData, capData, searchData]) => {
        setHotkeys(Array.isArray(hotkeyData) ? sortHotkeysByPriority(hotkeyData) : []);
        if (exclusionData && Array.isArray(exclusionData.global)) {
          setGlobalExcludedApps(exclusionData.global);
        }
        applyCaptureSettingsSnapshot(capData);
        if (searchData && typeof searchData.previewShortcut === 'string') {
          setSearchPreviewShortcut(normalizeSearchShortcut(searchData.previewShortcut));
        }
      })
      .catch(() => {
        // 静默忽略热键列表热刷新偶发异常
      });
  }, [applyCaptureSettingsSnapshot]);

  useBridgeEvent('plugins:changed', reloadHotkeysSilently);
  useBridgeEvent('hotkeys:changed', reloadHotkeysSilently);
  useBridgeEvent('capture:shortcutsChanged', (rawData) => {
    if (rawData && typeof rawData === 'object') {
      applyCaptureSettingsSnapshot(rawData as CaptureContextualSettings);
    }
  });
  useBridgeEvent('search:settingsChanged', (rawData) => {
    if (rawData && typeof rawData === 'object' && typeof (rawData as { previewShortcut?: unknown }).previewShortcut === 'string') {
      setSearchPreviewShortcut(normalizeSearchShortcut((rawData as { previewShortcut: string }).previewShortcut));
    }
  });
  useBridgeEvent('windowManager:stateChanged', reloadHotkeysSilently);
  useBridgeEvent('dialog:configChanged', reloadHotkeysSilently);
  useBridgeEvent('spotlight:stateChanged', reloadHotkeysSilently);
  useBridgeEvent('clipboard:stateChanged', reloadHotkeysSilently);
  useBridgeEvent('search:stateChanged', reloadHotkeysSilently);
  useBridgeEvent('gesture:stateChanged', reloadHotkeysSilently);

  const updateCaptureActionShortcut = useCallback(
    async (key: CaptureActionShortcutKey, value: string) => {
      const previous = captureShortcuts[key];
      setCaptureShortcuts((prev) => ({ ...prev, [key]: value }));
      try {
        const res = await bridgeRequest<OperationResult>('capture.updateSettings', { [key]: value });
        if (!res || res.success === false) {
          throw new Error(res?.error || t('capture.saveFailed'));
        }
        const spec = CAPTURE_ACTION_SHORTCUT_SPECS.find((s) => s.key === key);
        const label = spec
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          ? String(t(spec.labelKey as any, { defaultValue: spec.defaultLabel }))
          : key;
        toast.success(`${label}: ${value || t('general.shortcutDisabled')}`);
      } catch (error) {
        setCaptureShortcuts((prev) => ({ ...prev, [key]: previous }));
        toast.error(t('capture.saveFailed'), { description: String(error) });
      }
    },
    [captureShortcuts, t],
  );

  const updateRegionHistoryKey = useCallback(
    async (nextKey: string) => {
      const previous = regionHistoryKey;
      setRegionHistoryKey(nextKey);
      try {
        const res = await bridgeRequest<OperationResult>('capture.updateSettings', { regionHistoryKey: nextKey });
        if (!res || res.success === false) {
          throw new Error(res?.error || t('capture.saveFailed'));
        }
        toast.success(
          `${t('capture.regionCycleKeyLabel')}: ${nextKey || t('general.shortcutDisabled')}`,
        );
      } catch (error) {
        setRegionHistoryKey(previous);
        toast.error(t('capture.saveFailed'), { description: String(error) });
      }
    },
    [regionHistoryKey, t],
  );

  const resetCaptureContextShortcuts = useCallback(async () => {
    const prevActions = captureShortcuts;
    const prevRegionKey = regionHistoryKey;
    setCaptureShortcuts({ ...DEFAULT_CAPTURE_ACTION_SHORTCUTS });
    setRegionHistoryKey(DEFAULT_REGION_HISTORY_KEY);
    try {
      const res = await bridgeRequest<OperationResult>('capture.updateSettings', {
        ...DEFAULT_CAPTURE_ACTION_SHORTCUTS,
        regionHistoryKey: DEFAULT_REGION_HISTORY_KEY,
      });
      if (!res || res.success === false) {
        throw new Error(res?.error || t('capture.saveFailed'));
      }
      toast.success(t('capture.resetActionShortcutsDone', 'In-capture shortcuts restored to defaults'));
    } catch (error) {
      setCaptureShortcuts(prevActions);
      setRegionHistoryKey(prevRegionKey);
      toast.error(t('capture.saveFailed'), { description: String(error) });
    }
  }, [captureShortcuts, regionHistoryKey, t]);

  const updateSearchPreviewShortcut = useCallback(
    async (value: string) => {
      const previous = searchPreviewShortcut;
      const normalized = value.trim();
      setSearchPreviewShortcut(normalized);
      try {
        const res = await bridgeRequest<OperationResult>('search.saveSettings', { previewShortcut: normalized });
        if (res && res.success === false) {
          throw new Error(res.error || t('hotkey.bindFailed'));
        }
        toast.success(
          `${t('searchPage.previewShortcutLabel', 'QuickLook Result Preview')}: ${normalized || t('general.shortcutDisabled')}`,
        );
      } catch (error) {
        setSearchPreviewShortcut(previous);
        toast.error(t('hotkey.bindFailed'), { description: String(error) });
      }
    },
    [searchPreviewShortcut, t],
  );

  const resetSearchContextShortcuts = useCallback(async () => {
    await updateSearchPreviewShortcut(DEFAULT_SEARCH_PREVIEW_SHORTCUT);
  }, [updateSearchPreviewShortcut]);

  const refreshHotkeys = useCallback(async () => {
    setRefreshingHotkeys(true);
    try {
      const data = await bridgeRequest<HotkeyEntry[]>('hotkey.getAll');
      setHotkeys(Array.isArray(data) ? sortHotkeysByPriority(data) : []);
      toast.success(t('general.recheckShortcuts'));
    } catch {
      toast.error(t('general.loadFailed'));
    } finally {
      setRefreshingHotkeys(false);
    }
  }, [t]);

  const rebindHotkey = async (entry: HotkeyEntry, shortcut: string) => {
    const previous = entry.shortcut;
    const previousRegistered = entry.registered;
    setHotkeys((items) =>
      items.map((item) => (item.name === entry.name ? { ...item, shortcut } : item)),
    );
    try {
      const result = await bridgeRequest<OperationResult & { conflictType?: string; conflictWith?: string }>('hotkey.rebind', {
        name: entry.name,
        hotkey: shortcut,
      });
      if (!result.success) {
        const msg = localizeHotkeyConflictMessage(result.conflictWith || result.error, t, result.conflictType);
        throw new Error(msg || t('hotkey.bindFailed'));
      }
      const applied = result.shortcut ?? shortcut;
      const refreshed = await bridgeRequest<HotkeyEntry[]>('hotkey.getAll');
      setHotkeys(Array.isArray(refreshed) ? sortHotkeysByPriority(refreshed) : []);
      const appliedDouble = /^Double\+(Ctrl|Alt|Shift)$/i.exec(applied);
      const displayApplied = appliedDouble
        ? t('hotkey.doubleTapDisplay', 'Double {{key}}', { key: appliedDouble[1] })
        : applied;
      const toastMsg = `${resolveHotkeyLabel(t, entry.name)}: ${displayApplied || t('general.shortcutDisabled')}`;
      if (result.overrideSystemHotkey) {
        toast.success(toastMsg, {
          description: t(
            'hotkey.systemOverrideHint',
            'Overridden system shortcut via low-level hook (Start Menu popup suppressed)',
          ),
        });
      } else {
        toast.success(toastMsg);
      }
    } catch (error) {
      setHotkeys((items) =>
        items.map((item) =>
          item.name === entry.name && item.shortcut === shortcut
            ? { ...item, shortcut: previous, registered: previousRegistered }
            : item,
        ),
      );
      toast.error(t('hotkey.bindFailed'), { description: String(error) });
    }
  };

  const handleSaveGlobalExclusions = async (nextApps: string[]) => {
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
  };

  const handleSavePerHotkeyExclusions = async (hotkeyName: string, nextApps: string[]) => {
    try {
      const res = await bridgeRequest<OperationResult>('hotkey.setHotkeyExclusions', {
        name: hotkeyName,
        apps: nextApps,
      });
      if (res && res.success === false) {
        throw new Error(res.error || t('hotkeyExclusion.saveFailed', 'Failed to save excluded apps'));
      }
      const refreshed = await bridgeRequest<HotkeyEntry[]>('hotkey.getAll');
      if (Array.isArray(refreshed)) {
        const sorted = sortHotkeysByPriority(refreshed);
        setHotkeys(sorted);
        const updated = sorted.find((item) => item.name === hotkeyName) ?? null;
        setEditingExclusionHotkey(updated);
      }
    } catch (error) {
      toast.error(t('hotkeyExclusion.saveFailed', 'Failed to save excluded apps'), {
        description: String(error),
      });
    }
  };

  const internalConflictsCount = hotkeys.filter((h) => h.conflictType === 'internal').length;
  const externalConflictsCount = hotkeys.filter(
    (h) => h.conflictType === 'external' || (h.registered === false && Boolean(h.shortcut) && h.armed !== false),
  ).length;
  const sessionOnlyCount = hotkeys.filter(
    (h) =>
      Boolean(h.shortcut) &&
      h.armed === false &&
      !h.conflict &&
      h.conflictType !== 'external' &&
      h.conflictType !== 'internal',
  ).length;
  const globalActiveCount = hotkeys.filter(
    (h) =>
      Boolean(h.shortcut) &&
      h.registered !== false &&
      h.armed !== false &&
      !h.conflict &&
      h.conflictType !== 'internal' &&
      h.conflictType !== 'external',
  ).length;
  const unboundCount = hotkeys.filter((h) => !h.shortcut).length;

  const filteredHotkeys = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return hotkeys;
    return hotkeys.filter((hk) => {
      const label = resolveHotkeyLabel(t, hk.name).toLowerCase();
      const rawShortcut = hk.shortcut || '';
      const shortcut = rawShortcut.toLowerCase();
      const doubleMatch = /^Double\+(Ctrl|Alt|Shift)$/i.exec(rawShortcut);
      const displayShortcut = doubleMatch
        ? t('hotkey.doubleTapDisplay', 'Double {{key}}', { key: doubleMatch[1] }).toLowerCase()
        : shortcut;
      const rawName = hk.name.toLowerCase();
      return label.includes(q) || shortcut.includes(q) || displayShortcut.includes(q) || rawName.includes(q);
    });
  }, [filterText, hotkeys, t]);

  const sections = useMemo(() => groupHotkeysByDomain(filteredHotkeys), [filteredHotkeys]);

  const filteredCaptureSpecs = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return CAPTURE_ACTION_SHORTCUT_SPECS;
    const scopeLabel = t('hotkeysPage.contextualScopeCapture', 'In-Capture Overlay').toLowerCase();
    return CAPTURE_ACTION_SHORTCUT_SPECS.filter((spec) => {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const label = String(t(spec.labelKey as any, { defaultValue: spec.defaultLabel })).toLowerCase();
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const desc = String(t(spec.descKey as any, { defaultValue: spec.defaultDesc })).toLowerCase();
      const val = (captureShortcuts[spec.key] || '').toLowerCase();
      return (
        label.includes(q) ||
        desc.includes(q) ||
        val.includes(q) ||
        scopeLabel.includes(q) ||
        spec.key.toLowerCase().includes(q)
      );
    });
  }, [captureShortcuts, filterText, t]);

  const showRegionHistoryRow = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return true;
    const label = t('capture.regionCycleKeyLabel').toLowerCase();
    const desc = t('capture.regionCycleKeyDesc').toLowerCase();
    const scopeLabel = t('hotkeysPage.contextualScopeCapture', 'In-Capture Overlay').toLowerCase();
    return (
      label.includes(q) ||
      desc.includes(q) ||
      regionHistoryKey.toLowerCase().includes(q) ||
      scopeLabel.includes(q)
    );
  }, [filterText, regionHistoryKey, t]);

  const showSearchPreviewRow = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return true;
    const label = t('searchPage.previewShortcutLabel', 'QuickLook Result Preview').toLowerCase();
    const desc = t(
      'searchPage.previewShortcutDesc',
      'Preview the currently selected file directly inside the search window (press again or Esc to close; Space also works when the result list is focused).',
    ).toLowerCase();
    const scopeLabel = t('hotkeysPage.contextualScopeSearch', 'In-Search Window').toLowerCase();
    return (
      label.includes(q) ||
      desc.includes(q) ||
      searchPreviewShortcut.toLowerCase().includes(q) ||
      scopeLabel.includes(q) ||
      'quicklook'.includes(q) ||
      'preview'.includes(q)
    );
  }, [filterText, searchPreviewShortcut, t]);

  const contextualCaptureTotalCount = CAPTURE_ACTION_SHORTCUT_SPECS.length + 1;
  const contextualSearchTotalCount = 1;
  const contextualTotalCount = contextualCaptureTotalCount + contextualSearchTotalCount;
  const contextualCaptureMatchedCount = filteredCaptureSpecs.length + (showRegionHistoryRow ? 1 : 0);
  const contextualSearchMatchedCount = showSearchPreviewRow ? 1 : 0;
  const contextualMatchedTotalCount = contextualCaptureMatchedCount + contextualSearchMatchedCount;
  const captureContextIsDefault =
    isCaptureShortcutsDefault(captureShortcuts) && regionHistoryKey === DEFAULT_REGION_HISTORY_KEY;
  const searchPreviewIsDefault = searchPreviewShortcut === DEFAULT_SEARCH_PREVIEW_SHORTCUT;
  const searchPreviewReserved = isReservedSearchShortcut(searchPreviewShortcut);

  if (loading) {
    return <PageSkeleton cards={2} rowsPerCard={6} />;
  }

  return (
    <div className="hotkeys-page" style={{ animation: 'fadeIn 0.25s ease' }}>
      <SettingGroup title={t('general.keyboardShortcuts')} icon={<Keyboard size={20} strokeWidth={2.5} />}>
        <Card>
          <div className="hotkeys-page__toolbar">
            <div className="hotkeys-page__health-bar">
              <div className="hotkeys-page__health-stats">
                <span className="hotkeys-page__stat-pill total">
                  <Keyboard size={12} aria-hidden="true" />{' '}
                  {t('general.hotkeysAllCount', 'All {{count}} items', { count: hotkeys.length })}
                </span>
                <span className="hotkeys-page__stat-pill ok">
                  <CheckCircle2 size={12} aria-hidden="true" />{' '}
                  {t('general.hotkeysActiveCount', 'Active {{count}} items', { count: globalActiveCount })}
                </span>
                {sessionOnlyCount > 0 && (
                  <span className="hotkeys-page__stat-pill session">
                    <Layers size={12} aria-hidden="true" />{' '}
                    {t('general.hotkeysSessionCount', 'Scoped {{count}} items', { count: sessionOnlyCount })}
                  </span>
                )}
                {internalConflictsCount > 0 && (
                  <span className="hotkeys-page__stat-pill warning">
                    <AlertTriangle size={12} aria-hidden="true" />{' '}
                    {t('general.hotkeysInternalConflictsCount', 'Internal Conflicts {{count}} items', {
                      count: internalConflictsCount,
                    })}
                  </span>
                )}
                {externalConflictsCount > 0 && (
                  <span className="hotkeys-page__stat-pill danger">
                    <AlertOctagon size={12} aria-hidden="true" />{' '}
                    {t('general.hotkeysExternalConflictsCount', 'External Conflicts {{count}} items', {
                      count: externalConflictsCount,
                    })}
                  </span>
                )}
                {unboundCount > 0 && (
                  <span className="hotkeys-page__stat-pill unbound">
                    <MinusCircle size={12} aria-hidden="true" />{' '}
                    {t('general.hotkeysUnboundCount', 'Unbound {{count}} items', { count: unboundCount })}
                  </span>
                )}
                <span className="hotkeys-page__stat-pill contextual">
                  <Layers size={12} aria-hidden="true" />{' '}
                  {t('hotkeysPage.contextualCountPill', 'In-Feature {{count}} items', {
                    count: contextualTotalCount,
                  })}
                </span>
              </div>
              <Button
                variant="ghost"
                className="hotkeys-page__recheck-btn"
                onClick={() => void refreshHotkeys()}
                disabled={refreshingHotkeys}
                title={t('general.recheckShortcuts')}
              >
                <RefreshCw size={12} className={refreshingHotkeys ? 'hotkeys-page__spin' : ''} aria-hidden="true" />
                <span>{t('general.recheckShortcuts')}</span>
              </Button>
            </div>

            {hotkeys.length > 0 && (
              <div className="hotkeys-page__search-box">
                <Search size={14} className="hotkeys-page__search-icon" aria-hidden="true" />
                <input
                  type="text"
                  className="hotkeys-page__search-input"
                  value={filterText}
                  onChange={(e) => setFilterText(e.target.value)}
                  placeholder={t('hotkeysPage.searchPlaceholder', 'Filter by feature name or shortcut (e.g. Win, F1, Screenshot)...')}
                  aria-label={t('hotkeysPage.searchPlaceholder', 'Filter by feature name or shortcut (e.g. Win, F1, Screenshot)...')}
                />
                {filterText && (
                  <button
                    type="button"
                    className="hotkeys-page__search-clear"
                    onClick={() => setFilterText('')}
                    aria-label={t('common.close')}
                  >
                    <X size={13} aria-hidden="true" />
                  </button>
                )}
              </div>
            )}
          </div>

          {hotkeys.length === 0 ? (
            <div className="hotkeys-page__empty">{t('general.noShortcuts')}</div>
          ) : sections.length === 0 ? (
            <div className="hotkeys-page__empty">
              {contextualMatchedTotalCount > 0
                ? t('hotkeysPage.noGlobalMatchOnlyContextual', 'No matching global shortcuts (see In-Feature Contextual Shortcuts below)')
                : t('hotkeysPage.noMatch', 'No matching shortcuts found')}
            </div>
          ) : (
            <div className="hotkeys-page__sections">
              {sections.map((section) => (
                <section
                  key={section.id}
                  className="hotkeys-page__section"
                  aria-label={String(t(section.titleKey as never, { defaultValue: section.defaultTitle }))}
                >
                  <div className="hotkeys-page__section-header">
                    <span className="hotkeys-page__section-title">
                      {String(t(section.titleKey as never, { defaultValue: section.defaultTitle }))}
                    </span>
                    <span className="hotkeys-page__section-count">{section.items.length}</span>
                  </div>
                  <div className="hotkeys-page__list">
                    {section.items.map((hk) => {
                      const isInternal = hk.conflictType === 'internal';
                      const isExternal =
                        hk.conflictType === 'external' ||
                        (hk.registered === false && Boolean(hk.shortcut) && hk.armed !== false);

                      return (
                        <div
                          key={hk.name}
                          className={`hotkeys-page__item ${isInternal ? 'is-internal' : ''} ${isExternal ? 'is-external' : ''}`}
                        >
                          <div className="hotkeys-page__info">
                            <div className="hotkeys-page__name-row">
                              <span className="hotkeys-page__name">{resolveHotkeyLabel(t, hk.name)}</span>
                              <HotkeyStatusBadge entry={hk} />
                            </div>
                          </div>
                          <div className="hotkeys-page__control">
                            <button
                              type="button"
                              className={`hotkeys-page__exclude-btn ${(hk.excludedApps?.length ?? 0) > 0 ? 'has-apps' : ''}`}
                              onClick={() => setEditingExclusionHotkey(hk)}
                              title={
                                (hk.excludedApps?.length ?? 0) > 0
                                  ? t('hotkeyExclusion.badgeTooltip', 'Disabled in: {{apps}}', {
                                      apps: hk.excludedApps!.join(', '),
                                    })
                                  : t('hotkeyExclusion.configurePerHotkeyTip', 'Exclude apps (avoid conflicts)')
                              }
                            >
                              <Ban size={13} aria-hidden="true" />
                              {(hk.excludedApps?.length ?? 0) > 0 && (
                                <span>
                                  {t('hotkeyExclusion.excludedCountBadge', 'Excluded {{count}}', {
                                    count: hk.excludedApps!.length,
                                  })}
                                </span>
                              )}
                            </button>
                            <HotkeyRecorder
                              id={`hotkeys-page-${hk.name.replace(/\s+/g, '-').toLowerCase()}`}
                              value={hk.shortcut}
                              ariaLabel={resolveHotkeyLabel(t, hk.name)}
                              onChange={(value) => void rebindHotkey(hk, value)}
                            />
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </section>
              ))}
            </div>
          )}
        </Card>
      </SettingGroup>

      <SettingGroup
        title={t('hotkeysPage.contextualShortcutsTitle', 'In-Feature Contextual Shortcuts')}
        icon={<Layers size={19} strokeWidth={2.3} />}
      >
        <Card>
          <div className="hotkeys-page__contextual-banner">
            <div className="hotkeys-page__contextual-banner-left">
              <span className="hotkeys-page__contextual-scope-tag">
                <Layers size={12} aria-hidden="true" />
                <span>{t('hotkeysPage.contextualScopeTag', 'Feature-Scoped')}</span>
              </span>
              <span className="hotkeys-page__contextual-banner-desc">
                {t(
                  'hotkeysPage.contextualShortcutsDesc',
                  'These shortcuts only work while their specific feature overlay is active. They never register system-wide global hotkeys and will not conflict with other apps.',
                )}
              </span>
            </div>
          </div>

          {contextualMatchedTotalCount === 0 ? (
            <div className="hotkeys-page__empty">
              {t('hotkeysPage.noMatch', 'No matching shortcuts found')}
            </div>
          ) : (
            <div className="hotkeys-page__sections">
              {contextualCaptureMatchedCount > 0 && (
                <section
                  className="hotkeys-page__section hotkeys-page__contextual-section"
                  aria-label={t('hotkeysPage.contextualScopeCapture', 'In-Capture Overlay')}
                >
                  <div className="hotkeys-page__contextual-section-header">
                    <div className="hotkeys-page__section-header">
                      <Camera size={14} className="hotkeys-page__contextual-section-icon" aria-hidden="true" />
                      <span className="hotkeys-page__section-title">
                        {t('hotkeysPage.contextualScopeCapture', 'In-Capture Overlay')}
                      </span>
                      <span className="hotkeys-page__section-count">{contextualCaptureMatchedCount}</span>
                    </div>
                    <Button
                      variant="ghost"
                      className="hotkeys-page__recheck-btn"
                      disabled={captureContextIsDefault}
                      onClick={() => void resetCaptureContextShortcuts()}
                    >
                      <RotateCcw size={12} aria-hidden="true" />
                      <span>{t('capture.resetActionShortcuts', 'Reset Defaults')}</span>
                    </Button>
                  </div>

                  {filteredCaptureSpecs.length > 0 && (
                    <CaptureActionShortcutsRows
                      idPrefix="hotkeys-page-capture-ctx"
                      values={captureShortcuts}
                      specs={filteredCaptureSpecs}
                      showScopeBanner={false}
                      onChange={(k, v) => void updateCaptureActionShortcut(k, v)}
                      onResetDefaults={() => void resetCaptureContextShortcuts()}
                    />
                  )}

                  {showRegionHistoryRow && (
                    <div className="hotkeys-page__contextual-region-row">
                      <div className="hotkeys-page__info">
                        <div className="hotkeys-page__name-row">
                          <span className="hotkeys-page__name">
                            {t('capture.regionCycleKeyLabel')}
                          </span>
                          <span className="hotkeys-page__contextual-item-badge">
                            <Layers size={11} aria-hidden="true" />
                            <span>{t('capture.contextScopeBadge', 'In-Capture Only')}</span>
                          </span>
                        </div>
                        <p className="hotkeys-page__contextual-item-desc">
                          {t('capture.regionCycleKeyDesc')}
                        </p>
                      </div>
                      <div className="hotkeys-page__control">
                        <Select
                          id="hotkeys-page-capture-region-key"
                          value={regionHistoryKey}
                          onChange={(next) => void updateRegionHistoryKey(next)}
                          options={[
                            { value: 'R', label: t('capture.regionKeyR') },
                            { value: '`', label: t('capture.regionKeyBackquote') },
                            { value: 'F2', label: t('capture.regionKeyF2') },
                            { value: 'F4', label: t('capture.regionKeyF4') },
                            { value: '', label: t('capture.regionKeyOff') },
                          ]}
                        />
                      </div>
                    </div>
                  )}
                </section>
              )}

              {showSearchPreviewRow && (
                <section
                  className="hotkeys-page__section hotkeys-page__contextual-section"
                  aria-label={t('hotkeysPage.contextualScopeSearch', 'In-Search Window')}
                >
                  <div className="hotkeys-page__contextual-section-header">
                    <div className="hotkeys-page__section-header">
                      <Search size={14} className="hotkeys-page__contextual-section-icon" aria-hidden="true" />
                      <span className="hotkeys-page__section-title">
                        {t('hotkeysPage.contextualScopeSearch', 'In-Search Window')}
                      </span>
                      <span className="hotkeys-page__section-count">{contextualSearchMatchedCount}</span>
                    </div>
                    <Button
                      variant="ghost"
                      className="hotkeys-page__recheck-btn"
                      disabled={searchPreviewIsDefault}
                      onClick={() => void resetSearchContextShortcuts()}
                    >
                      <RotateCcw size={12} aria-hidden="true" />
                      <span>{t('capture.resetActionShortcuts', 'Reset Defaults')}</span>
                    </Button>
                  </div>

                  <div className="hotkeys-page__contextual-region-row">
                    <div className="hotkeys-page__info">
                      <div className="hotkeys-page__name-row">
                        <span className="hotkeys-page__name">
                          {t('searchPage.previewShortcutLabel', 'QuickLook Result Preview')}
                        </span>
                        <span className="hotkeys-page__contextual-item-badge">
                          <Layers size={11} aria-hidden="true" />
                          <span>{t('searchPage.previewShortcutScopeBadge', 'In-Search Only')}</span>
                        </span>
                        {searchPreviewReserved && (
                          <span
                            className="hotkeys-page__contextual-item-badge"
                            title={t(
                              'searchPage.previewShortcutReservedHint',
                              'Overlaps with a built-in search window key (Enter / Ctrl+C / F5 / Esc)',
                            )}
                          >
                            <AlertTriangle size={11} aria-hidden="true" />
                            <span>{t('capture.actionShortcutBadgeOverlap', 'Overrides Built-in')}</span>
                          </span>
                        )}
                      </div>
                      <p className="hotkeys-page__contextual-item-desc">
                        {t(
                          'searchPage.previewShortcutDesc',
                          'Preview the currently selected file directly inside the search window (press again or Esc to close; Space also works when the result list is focused).',
                        )}
                      </p>
                    </div>
                    <div className="hotkeys-page__control">
                      <HotkeyRecorder
                        id="hotkeys-page-search-preview-shortcut"
                        value={searchPreviewShortcut}
                        ariaLabel={t('searchPage.previewShortcutLabel', 'QuickLook Result Preview')}
                        allowDoubleTapModifier={false}
                        placeholder={t('general.shortcutDisabled')}
                        onChange={(value) => void updateSearchPreviewShortcut(value)}
                      />
                    </div>
                  </div>
                </section>
              )}
            </div>
          )}
        </Card>
      </SettingGroup>

      <SettingGroup
        title={t('general.globalHotkeyExclusionsTitle', 'Global Excluded Apps')}
        icon={<Ban size={19} strokeWidth={2.3} />}
      >
        <Card>
          <SettingRow
            layout="vertical"
            label={t('general.globalHotkeyExclusionsTitle', 'Global Excluded Apps')}
            description={t(
              'general.globalHotkeyExclusionsDesc',
              'Pause all Tools3000 global shortcuts while using any listed app, and restore them automatically when you switch away.',
            )}
          >
            <HotkeyAppExclusionBar
              apps={globalExcludedApps}
              compact
              emptyText={t('hotkeyExclusion.emptyGlobal', 'No globally excluded apps yet.')}
              pickerTitle={t('hotkeyExclusion.pickerGlobalTitle', 'Pick App to Disable All Shortcuts In')}
              onChange={(nextApps) => void handleSaveGlobalExclusions(nextApps)}
            />
          </SettingRow>
        </Card>
      </SettingGroup>

      {editingExclusionHotkey && (
        <Modal
          open
          title={t('hotkeyExclusion.modalTitle', 'Excluded Apps — {{name}}', {
            name: resolveHotkeyLabel(t, editingExclusionHotkey.name),
          })}
          onClose={() => setEditingExclusionHotkey(null)}
          footer={
            <Button variant="primary" onClick={() => setEditingExclusionHotkey(null)}>
              {t('common.done', 'Done')}
            </Button>
          }
        >
          <p className="hotkeys-page__exclusion-modal-desc">
            {t(
              'hotkeyExclusion.modalDesc',
              'Pause this shortcut while using the listed apps to avoid conflicts (other shortcuts stay active).',
            )}
          </p>
          <HotkeyAppExclusionBar
            apps={editingExclusionHotkey.excludedApps ?? []}
            emptyText={t('hotkeyExclusion.emptyPerHotkey', 'Active in all apps; add apps where this shortcut should be disabled.')}
            pickerTitle={t('hotkeyExclusion.pickerPerHotkeyTitle', 'Pick App to Exclude for This Shortcut')}
            onChange={(nextApps) => void handleSavePerHotkeyExclusions(editingExclusionHotkey.name, nextApps)}
          />
        </Modal>
      )}
    </div>
  );
};
