/* ─────────────────────────────────────────────────────────────────────────────
 * CustomLanguagePackPanel — 统一单文件自定义语言包 (.t3klang.json) 管理面板
 *
 * 挂载于通用设置页语言设置行下方，默认以克制紧凑的可折叠形态呈现，
 * 展开后提供：一键导出基准/模板包、一键导入与错误体检清单、目录热重载与已安装包管理。
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useMemo, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  Languages,
  ChevronDown,
  ChevronUp,
  Download,
  Upload,
  FolderOpen,
  RefreshCw,
  CheckCircle2,
  AlertTriangle,
  Trash2,
  Check,
  Loader2,
  ArrowRightLeft,
  X,
  FileCode2,
} from 'lucide-react';
import { Button, CodeBadge, Select } from '../UIKit';
import {
  SUPPORTED_LANGUAGES,
  resolveOfficialLanguageCode,
  type AppLanguageCode,
} from '../../i18n/languages';
import {
  collectBaseUiEntriesForExport,
  exportCustomLanguagePack,
  extractCustomPackId,
  formatPackFileSize,
  importCustomLanguagePack,
  isCustomLanguagePreference,
  notifyCustomLanguagePacksChanged,
  openCustomLanguagePacksFolder,
  refreshActiveCustomLanguagePack,
  reloadCustomLanguagePacks,
  removeCustomLanguagePack,
  toCustomLanguagePreference,
  type CustomLanguagePackSummary,
} from '../../i18n/customPacks';
import './CustomLanguagePackPanel.css';

export interface CustomLanguagePackPanelProps {
  currentLanguagePreference: string;
  systemLanguage?: string;
  packs: CustomLanguagePackSummary[];
  packsDirectory?: string;
  loadingPacks?: boolean;
  onRefreshPacks: () => Promise<CustomLanguagePackSummary[]>;
  onActivateLanguagePreference: (nextPreference: string) => Promise<void>;
}

interface ExportFeedbackState {
  path: string;
  uiCount: number;
  nativeCount: number;
}

const EXPORT_MODES = [
  { id: 'current', labelKey: 'general.customLangPackModeCurrent', fallback: 'Refine Official Language' },
  { id: 'template', labelKey: 'general.customLangPackModeTemplate', fallback: 'New Language Template (English Base)' },
] as const;

type ExportMode = (typeof EXPORT_MODES)[number]['id'];

export const CustomLanguagePackPanel: FC<CustomLanguagePackPanelProps> = ({
  currentLanguagePreference,
  systemLanguage,
  packs,
  packsDirectory,
  loadingPacks = false,
  onRefreshPacks,
  onActivateLanguagePreference,
}) => {
  const { t } = useTranslation();

  const currentOfficialCode = useMemo<AppLanguageCode>(
    () => resolveOfficialLanguageCode(currentLanguagePreference, systemLanguage),
    [currentLanguagePreference, systemLanguage],
  );

  const [expanded, setExpanded] = useState(false);
  const [exportMode, setExportMode] = useState<ExportMode>('current');
  const [selectedBaseLangOverride, setSelectedBaseLangOverride] = useState<AppLanguageCode | null>(null);
  const [exporting, setExporting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [reloading, setReloading] = useState(false);
  const [busyPackId, setBusyPackId] = useState<string | null>(null);
  const [lastExport, setLastExport] = useState<ExportFeedbackState | null>(null);
  const [validationErrors, setValidationErrors] = useState<string[]>([]);
  const [validationWarnings, setValidationWarnings] = useState<string[]>([]);

  const exportBaseLang: AppLanguageCode =
    selectedBaseLangOverride ?? (exportMode === 'template' ? 'en-US' : currentOfficialCode);

  const activeCustomId = extractCustomPackId(currentLanguagePreference);

  const activePack = useMemo<CustomLanguagePackSummary | null>(() => {
    if (activeCustomId) {
      return packs.find((pack) => !pack.isOfficialOverride && pack.id === activeCustomId) ?? null;
    }
    return (
      packs.find(
        (pack) =>
          pack.isOfficialOverride &&
          (pack.officialTag === currentOfficialCode || pack.id === currentOfficialCode),
      ) ?? null
    );
  }, [activeCustomId, currentOfficialCode, packs]);

  const officialBaseOptions = useMemo(
    () =>
      SUPPORTED_LANGUAGES.map((lang) => ({
        value: lang.code,
        label: `${lang.nativeName} (${lang.code})`,
      })),
    [],
  );

  const handleExportModeChange = (nextMode: ExportMode) => {
    setExportMode(nextMode);
    setSelectedBaseLangOverride(null);
  };

  const handleExport = async () => {
    if (exporting) return;
    setExporting(true);
    setValidationErrors([]);
    try {
      const uiEntries = await collectBaseUiEntriesForExport(exportBaseLang);
      const res = await exportCustomLanguagePack({
        baseLang: exportBaseLang,
        mode: exportMode,
        uiEntries,
      });
      if (res?.cancelled) {
        return;
      }
      if (!res?.success) {
        const message = res?.error || t('general.customLangPackExportFailed', 'Failed to export language pack');
        setValidationErrors([message]);
        toast.error(t('general.customLangPackExportFailed', 'Failed to export language pack'), {
          description: res?.error,
        });
        return;
      }
      const uiCount = typeof res.uiCount === 'number' ? res.uiCount : Object.keys(uiEntries).length;
      const nativeCount = typeof res.nativeCount === 'number' ? res.nativeCount : 0;
      const exportedPath = res.path || '';
      setLastExport({ path: exportedPath, uiCount, nativeCount });
      toast.success(
        t('general.customLangPackExportSuccess', {
          uiCount,
          nativeCount,
          defaultValue: 'Exported {{uiCount}} UI strings and {{nativeCount}} native strings.',
        }),
      );
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setValidationErrors([message]);
      toast.error(t('general.customLangPackExportFailed', 'Failed to export language pack'), {
        description: message,
      });
    } finally {
      setExporting(false);
    }
  };

  const handleImport = async () => {
    if (importing) return;
    setImporting(true);
    setValidationErrors([]);
    setValidationWarnings([]);
    try {
      const res = await importCustomLanguagePack({ activate: true });
      if (res?.cancelled) {
        return;
      }
      const warnings = Array.isArray(res?.warnings) ? res.warnings.filter(Boolean) : [];
      if (warnings.length > 0) {
        setValidationWarnings(warnings);
      }

      if (!res?.success) {
        const collectedErrors: string[] = [];
        if (Array.isArray(res?.errors)) {
          for (const item of res.errors) {
            if (typeof item === 'string' && item.trim()) {
              collectedErrors.push(item.trim());
            }
          }
        }
        if (collectedErrors.length === 0) {
          collectedErrors.push(
            res?.error || t('general.customLangPackImportFailed', 'Language pack validation or import failed'),
          );
        }
        setValidationErrors(collectedErrors);
        toast.error(t('general.customLangPackImportFailed', 'Language pack validation or import failed'));
        return;
      }

      const updatedPacks = await onRefreshPacks();
      const importedPack = res.pack;
      let nextPreference = currentLanguagePreference;
      if (importedPack) {
        nextPreference = importedPack.isOfficialOverride
          ? (importedPack.officialTag || importedPack.id)
          : toCustomLanguagePreference(importedPack.id);
        await onActivateLanguagePreference(nextPreference);
      } else {
        await refreshActiveCustomLanguagePack(currentLanguagePreference, systemLanguage);
      }
      notifyCustomLanguagePacksChanged({
        packs: updatedPacks,
        activeLanguage: nextPreference,
      });
      toast.success(
        t('general.customLangPackImportSuccess', {
          name: importedPack?.nativeName || importedPack?.name || importedPack?.id || '',
          defaultValue: 'Imported and activated "{{name}}"',
        }),
      );
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setValidationErrors([message]);
      toast.error(t('general.customLangPackImportFailed', 'Language pack validation or import failed'), {
        description: message,
      });
    } finally {
      setImporting(false);
    }
  };

  const handleOpenFolder = async () => {
    try {
      const res = await openCustomLanguagePacksFolder();
      if (res && res.success === false) {
        toast.error(t('general.customLangPackOpenFolderFailed', 'Failed to open custom language packs folder'), {
          description: res.error,
        });
      }
    } catch (error) {
      toast.error(t('general.customLangPackOpenFolderFailed', 'Failed to open custom language packs folder'), {
        description: error instanceof Error ? error.message : String(error),
      });
    }
  };

  const handleReload = async () => {
    if (reloading) return;
    setReloading(true);
    setValidationErrors([]);
    try {
      const res = await reloadCustomLanguagePacks();
      if (res && res.success === false) {
        throw new Error(res.error || t('general.customLangPackReloadFailed', 'Failed to reload custom language packs'));
      }
      const updatedPacks = await onRefreshPacks();
      await refreshActiveCustomLanguagePack(currentLanguagePreference, systemLanguage);
      notifyCustomLanguagePacksChanged({ packs: updatedPacks });
      toast.success(
        t('general.customLangPackReloadSuccess', {
          count: updatedPacks.length,
          defaultValue: 'Reloaded {{count}} custom language pack(s)',
        }),
      );
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      toast.error(t('general.customLangPackReloadFailed', 'Failed to reload custom language packs'), {
        description: message,
      });
    } finally {
      setReloading(false);
    }
  };

  const isPackActive = (pack: CustomLanguagePackSummary): boolean => {
    if (pack.isOfficialOverride) {
      if (isCustomLanguagePreference(currentLanguagePreference)) return false;
      const targetTag = pack.officialTag || pack.id;
      return currentOfficialCode === targetTag;
    }
    return activeCustomId === pack.id;
  };

  const handleActivatePack = async (pack: CustomLanguagePackSummary) => {
    if (busyPackId) return;
    setBusyPackId(pack.id);
    try {
      const nextPref = pack.isOfficialOverride
        ? (pack.officialTag || pack.id)
        : toCustomLanguagePreference(pack.id);
      await onActivateLanguagePreference(nextPref);
      notifyCustomLanguagePacksChanged({ packs, activeLanguage: nextPref });
      toast.success(
        t('general.customLangPackActivateSuccess', {
          name: pack.nativeName || pack.name || pack.id,
          defaultValue: 'Switched language to "{{name}}"',
        }),
      );
    } catch (error) {
      toast.error(t('general.toastSaveFailed', 'Save failed'), {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setBusyPackId(null);
    }
  };

  const handleRemovePack = async (pack: CustomLanguagePackSummary) => {
    if (busyPackId) return;
    setBusyPackId(pack.id);
    const wasActive = isPackActive(pack);
    try {
      const res = await removeCustomLanguagePack(pack.id);
      if (!res?.success) {
        throw new Error(res?.error || t('general.customLangPackRemoveFailed', 'Failed to remove language pack'));
      }
      const updatedPacks = await onRefreshPacks();
      let nextLanguage: string | undefined;
      if (wasActive && !pack.isOfficialOverride) {
        nextLanguage = res.fallbackLanguage || 'auto';
        await onActivateLanguagePreference(nextLanguage);
      } else if (wasActive && pack.isOfficialOverride) {
        await refreshActiveCustomLanguagePack(currentLanguagePreference, systemLanguage);
      }
      notifyCustomLanguagePacksChanged({
        packs: updatedPacks,
        ...(nextLanguage ? { activeLanguage: nextLanguage } : {}),
      });
      toast.success(
        t('general.customLangPackRemoveSuccess', {
          name: pack.nativeName || pack.name || pack.id,
          defaultValue: 'Removed language pack "{{name}}"',
        }),
      );
    } catch (error) {
      toast.error(t('general.customLangPackRemoveFailed', 'Failed to remove language pack'), {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setBusyPackId(null);
    }
  };

  return (
    <div className="custom-lang-panel" data-testid="custom-lang-pack-panel">
      <div className="custom-lang-panel__trigger-row">
        <button
          type="button"
          className="custom-lang-panel__trigger"
          aria-expanded={expanded}
          onClick={() => setExpanded((prev) => !prev)}
          data-testid="custom-lang-pack-toggle"
        >
          <Languages size={15} strokeWidth={2.2} className="custom-lang-panel__trigger-icon" aria-hidden="true" />
          <span>
            {expanded
              ? t('general.customLangPackCollapse', 'Hide custom language pack manager')
              : t('general.customLangPackToggle', 'Custom Language Packs (.t3klang.json)')}
          </span>
          {packs.length > 0 && (
            <span className="custom-lang-panel__count-pill">
              {t('general.customLangPackCountBadge', {
                count: packs.length,
                defaultValue: '{{count}} installed',
              })}
            </span>
          )}
          {expanded ? (
            <ChevronUp size={15} strokeWidth={2.2} aria-hidden="true" />
          ) : (
            <ChevronDown size={15} strokeWidth={2.2} aria-hidden="true" />
          )}
        </button>

        {activePack && (
          <span className="custom-lang-panel__active-summary" data-testid="custom-lang-active-summary">
            <CheckCircle2 size={13} strokeWidth={2.2} aria-hidden="true" />
            <span>
              {t('general.customLangPackActivePill', {
                name: activePack.nativeName || activePack.name || activePack.id,
                defaultValue: 'Active: {{name}}',
              })}
            </span>
          </span>
        )}
      </div>

      {expanded && (
        <div className="custom-lang-panel__body" data-testid="custom-lang-pack-body">
          <p className="custom-lang-panel__intro">
            {t(
              'general.customLangPackIntro',
              'Export a single .t3klang.json file containing both UI and native strings to refine any official translation or translate a new language, then import for instant hot reload.',
            )}
          </p>

          {/* ── 1. 一键导出区 ─────────────────────────────────────────── */}
          <section className="custom-lang-panel__section" aria-label={t('general.customLangPackExportTitle', 'Export Language Pack')}>
            <div className="custom-lang-panel__section-head">
              <span className="custom-lang-panel__section-title">
                <FileCode2 size={15} strokeWidth={2.2} className="custom-lang-panel__section-icon" aria-hidden="true" />
                <span>{t('general.customLangPackExportTitle', 'Export Language Pack')}</span>
              </span>
            </div>

            <div className="custom-lang-panel__export-grid">
              <div className="custom-lang-panel__field">
                <span className="custom-lang-panel__field-label">
                  {t('general.customLangPackExportModeLabel', 'Export purpose')}
                </span>
                <div
                  className="custom-lang-panel__mode-switch"
                  role="radiogroup"
                  aria-label={t('general.customLangPackExportModeLabel', 'Export purpose')}
                >
                  {EXPORT_MODES.map((item) => {
                    const selected = exportMode === item.id;
                    const label = t(item.labelKey, item.fallback);
                    return (
                      <button
                        key={item.id}
                        type="button"
                        role="radio"
                        aria-checked={selected}
                        className={`custom-lang-panel__mode-btn ${selected ? 'is-active' : ''}`}
                        onClick={() => handleExportModeChange(item.id)}
                        data-testid={`custom-lang-export-mode-${item.id}`}
                        title={label}
                      >
                        {label}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="custom-lang-panel__export-row">
                <div className="custom-lang-panel__field custom-lang-panel__field--grow">
                  <span className="custom-lang-panel__field-label">
                    {t('general.customLangPackBaseLangLabel', 'Base language')}
                  </span>
                  <Select
                    id="custom-lang-export-base"
                    value={exportBaseLang}
                    onChange={(val) => setSelectedBaseLangOverride(val as AppLanguageCode)}
                    options={officialBaseOptions}
                    ariaLabel={t('general.customLangPackBaseLangLabel', 'Base language')}
                    maxHeight={260}
                  />
                </div>

                <Button
                  variant="secondary"
                  onClick={() => void handleExport()}
                  disabled={exporting}
                  data-testid="custom-lang-export-btn"
                >
                  {exporting ? (
                    <Loader2 size={14} strokeWidth={2.2} className="custom-lang-panel__spin" aria-hidden="true" />
                  ) : (
                    <Download size={14} strokeWidth={2.2} aria-hidden="true" />
                  )}
                  <span>
                    {exporting
                      ? t('general.customLangPackExporting', 'Exporting...')
                      : t('general.customLangPackExportBtn', 'Export .t3klang.json')}
                  </span>
                </Button>
              </div>
            </div>

            {lastExport && (
              <div className="custom-lang-panel__export-feedback" role="status" data-testid="custom-lang-export-feedback">
                <div className="custom-lang-panel__feedback-head">
                  <CheckCircle2 size={15} strokeWidth={2.2} className="custom-lang-panel__ok-icon" aria-hidden="true" />
                  <span>
                    {t('general.customLangPackExportSuccess', {
                      uiCount: lastExport.uiCount,
                      nativeCount: lastExport.nativeCount,
                      defaultValue: 'Exported {{uiCount}} UI strings and {{nativeCount}} native strings.',
                    })}
                  </span>
                </div>
                {lastExport.path && (
                  <CodeBadge title={lastExport.path}>{lastExport.path}</CodeBadge>
                )}
              </div>
            )}
          </section>

          {/* ── 2. 一键导入与目录热重载区 ────────────────────────────── */}
          <section className="custom-lang-panel__section" aria-label={t('general.customLangPackImportTitle', 'Import & Hot Reload')}>
            <div className="custom-lang-panel__section-head">
              <span className="custom-lang-panel__section-title">
                <Upload size={15} strokeWidth={2.2} className="custom-lang-panel__section-icon" aria-hidden="true" />
                <span>{t('general.customLangPackImportTitle', 'Import & Hot Reload')}</span>
              </span>
            </div>

            <div className="custom-lang-panel__action-bar">
              <Button
                variant="primary"
                size="sm"
                onClick={() => void handleImport()}
                disabled={importing}
                data-testid="custom-lang-import-btn"
              >
                {importing ? (
                  <Loader2 size={14} strokeWidth={2.2} className="custom-lang-panel__spin" aria-hidden="true" />
                ) : (
                  <Upload size={14} strokeWidth={2.2} aria-hidden="true" />
                )}
                <span>
                  {importing
                    ? t('general.customLangPackImporting', 'Importing...')
                    : t('general.customLangPackImportBtn', 'Import Language Pack...')}
                </span>
              </Button>

              <Button
                variant="secondary"
                size="sm"
                onClick={() => void handleOpenFolder()}
                data-testid="custom-lang-open-folder-btn"
              >
                <FolderOpen size={14} strokeWidth={2.2} aria-hidden="true" />
                <span>{t('general.customLangPackOpenFolderBtn', 'Open Packs Folder')}</span>
              </Button>

              <Button
                variant="ghost"
                size="sm"
                onClick={() => void handleReload()}
                disabled={reloading}
                data-testid="custom-lang-reload-btn"
              >
                <RefreshCw
                  size={14}
                  strokeWidth={2.2}
                  className={reloading ? 'custom-lang-panel__spin' : undefined}
                  aria-hidden="true"
                />
                <span>{t('general.customLangPackReloadBtn', 'Reload')}</span>
              </Button>
            </div>

            {validationErrors.length > 0 && (
              <div className="custom-lang-panel__alert custom-lang-panel__alert--error" role="alert" data-testid="custom-lang-errors">
                <div className="custom-lang-panel__alert-head">
                  <span className="custom-lang-panel__alert-title">
                    <AlertTriangle size={15} strokeWidth={2.2} aria-hidden="true" />
                    <span>
                      {t('general.customLangPackErrorsTitle', {
                        count: validationErrors.length,
                        defaultValue: 'Validation issues found ({{count}})',
                      })}
                    </span>
                  </span>
                  <button
                    type="button"
                    className="custom-lang-panel__alert-dismiss"
                    onClick={() => setValidationErrors([])}
                    aria-label={t('common.close', 'Close')}
                  >
                    <X size={14} strokeWidth={2.2} aria-hidden="true" />
                  </button>
                </div>
                <ul className="custom-lang-panel__alert-list">
                  {validationErrors.map((err, idx) => (
                    <li key={`${idx}-${err}`} className="custom-lang-panel__alert-item">
                      {err}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {validationWarnings.length > 0 && (
              <div className="custom-lang-panel__alert custom-lang-panel__alert--warning" role="status" data-testid="custom-lang-warnings">
                <div className="custom-lang-panel__alert-head">
                  <span className="custom-lang-panel__alert-title">
                    <AlertTriangle size={15} strokeWidth={2.2} aria-hidden="true" />
                    <span>
                      {t('general.customLangPackWarningsTitle', {
                        count: validationWarnings.length,
                        defaultValue: 'Imported with {{count}} notice(s)',
                      })}
                    </span>
                  </span>
                  <button
                    type="button"
                    className="custom-lang-panel__alert-dismiss"
                    onClick={() => setValidationWarnings([])}
                    aria-label={t('common.close', 'Close')}
                  >
                    <X size={14} strokeWidth={2.2} aria-hidden="true" />
                  </button>
                </div>
                <ul className="custom-lang-panel__alert-list">
                  {validationWarnings.map((warn, idx) => (
                    <li key={`${idx}-${warn}`} className="custom-lang-panel__alert-item">
                      {warn}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </section>

          {/* ── 3. 已安装自定义语言包列表 ────────────────────────────── */}
          <section className="custom-lang-panel__section" aria-label={t('general.customLangPackListTitle', 'Installed Custom Language Packs')}>
            <div className="custom-lang-panel__section-head">
              <span className="custom-lang-panel__section-title">
                <Languages size={15} strokeWidth={2.2} className="custom-lang-panel__section-icon" aria-hidden="true" />
                <span>{t('general.customLangPackListTitle', 'Installed Custom Language Packs')}</span>
              </span>
              {packsDirectory && (
                <CodeBadge variant="muted" title={packsDirectory}>
                  {packsDirectory}
                </CodeBadge>
              )}
            </div>

            {loadingPacks && packs.length === 0 ? (
              <p className="custom-lang-panel__empty-hint">
                {t('general.customLangPackLoading', 'Loading installed language packs...')}
              </p>
            ) : packs.length === 0 ? (
              <div className="custom-lang-panel__empty-box" data-testid="custom-lang-empty">
                {t(
                  'general.customLangPackListEmpty',
                  'No custom language packs installed yet. Export a template or import a .t3klang.json file to apply overrides instantly.',
                )}
              </div>
            ) : (
              <div className="custom-lang-panel__list" data-testid="custom-lang-list">
                {packs.map((pack) => {
                  const active = isPackActive(pack);
                  const isBusy = busyPackId === pack.id;
                  const displayName = pack.nativeName || pack.name || pack.id;
                  const secondaryName = pack.name && pack.name !== displayName ? pack.name : '';
                  return (
                    <div
                      key={pack.id}
                      className={`custom-lang-panel__pack-card ${active ? 'is-active' : ''}`}
                      data-testid={`custom-lang-pack-item-${pack.id}`}
                    >
                      <div className="custom-lang-panel__pack-main">
                        <div className="custom-lang-panel__pack-title-row">
                          <span className="custom-lang-panel__pack-name">{displayName}</span>
                          {secondaryName && (
                            <span className="custom-lang-panel__pack-subname">({secondaryName})</span>
                          )}
                          <CodeBadge variant={active ? 'primary' : 'default'}>{pack.id}</CodeBadge>
                        </div>

                        <div className="custom-lang-panel__pack-badges">
                          <span
                            className={`custom-lang-panel__badge ${
                              pack.isOfficialOverride
                                ? 'custom-lang-panel__badge--override'
                                : 'custom-lang-panel__badge--extension'
                            }`}
                          >
                            {pack.isOfficialOverride
                              ? t('general.customLangPackTypeOverride', 'Official Override')
                              : t('general.customLangPackTypeExtension', 'Extension Language')}
                          </span>

                          {pack.dir === 'rtl' && (
                            <span className="custom-lang-panel__badge custom-lang-panel__badge--rtl">
                              <ArrowRightLeft size={12} strokeWidth={2.2} aria-hidden="true" />
                              <span>{t('general.customLangPackRtlBadge', 'RTL Layout')}</span>
                            </span>
                          )}

                          {active && (
                            <span className="custom-lang-panel__badge custom-lang-panel__badge--active">
                              <CheckCircle2 size={12} strokeWidth={2.2} aria-hidden="true" />
                              <span>{t('general.customLangPackStatusActive', 'Active')}</span>
                            </span>
                          )}
                        </div>

                        <div className="custom-lang-panel__pack-meta">
                          <span className="custom-lang-panel__meta-stat">
                            {t('general.customLangPackCounts', {
                              uiCount: pack.uiCount,
                              nativeCount: pack.nativeCount,
                              defaultValue: '{{uiCount}} UI + {{nativeCount}} Native',
                            })}
                          </span>
                          <span className="custom-lang-panel__meta-sep" aria-hidden="true">/</span>
                          <span>
                            {t('general.customLangPackBaseMeta', {
                              base: pack.officialTag || pack.baseLocale,
                              defaultValue: 'Base: {{base}}',
                            })}
                          </span>
                          {pack.author && (
                            <>
                              <span className="custom-lang-panel__meta-sep" aria-hidden="true">/</span>
                              <span>
                                {t('general.customLangPackAuthorMeta', {
                                  author: pack.author,
                                  defaultValue: 'By {{author}}',
                                })}
                              </span>
                            </>
                          )}
                          {pack.fileName && (
                            <>
                              <span className="custom-lang-panel__meta-sep" aria-hidden="true">/</span>
                              <CodeBadge variant="muted" title={pack.fileName}>
                                {pack.fileName}
                              </CodeBadge>
                            </>
                          )}
                          {pack.fileSizeBytes > 0 && (
                            <span className="custom-lang-panel__meta-stat">
                              {formatPackFileSize(pack.fileSizeBytes)}
                            </span>
                          )}
                        </div>
                      </div>

                      <div className="custom-lang-panel__pack-actions">
                        <Button
                          variant={active ? 'ghost' : 'secondary'}
                          size="sm"
                          disabled={active || isBusy}
                          onClick={() => void handleActivatePack(pack)}
                          data-testid={`custom-lang-activate-${pack.id}`}
                        >
                          {isBusy ? (
                            <Loader2 size={13} strokeWidth={2.2} className="custom-lang-panel__spin" aria-hidden="true" />
                          ) : (
                            <Check size={13} strokeWidth={2.4} aria-hidden="true" />
                          )}
                          <span>
                            {active
                              ? t('general.customLangPackStatusActive', 'Active')
                              : t('general.customLangPackActivateBtn', 'Activate')}
                          </span>
                        </Button>

                        <Button
                          variant="danger"
                          size="sm"
                          disabled={isBusy}
                          onClick={() => void handleRemovePack(pack)}
                          data-testid={`custom-lang-remove-${pack.id}`}
                        >
                          <Trash2 size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.customLangPackRemoveBtn', 'Remove')}</span>
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      )}
    </div>
  );
};
