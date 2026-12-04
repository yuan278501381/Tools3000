/* ─────────────────────────────────────────────────────────────────────────────
 * FileManagerSettingsSection — 全域默认文件管理器策略配置区（Issue #42 / #62）
 *
 * 架构职责:
 *   - 单一事实源对接后端 FileManagerLauncher 策略引擎 (auto / preset / custom)
 *   - 「浏览页签」与「当前生效策略」严格解耦：切页查看已安装列表或编辑自定义命令时
 *     绝不静默覆写当前已生效的配置，并在顶部实时展示当前生效管理器及失效回退诊断
 *   - 支持多源自动强制重探、一键预设切换、浏览 .exe 自动匹配推荐参数及实机「测试打开」
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, useCallback, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  FolderOpen,
  FolderSearch,
  Check,
  CheckCircle2,
  AlertTriangle,
  Play,
  RefreshCw,
  Save,
  Sparkles,
} from 'lucide-react';
import {
  SettingRow,
  SubSettingGroup,
  Button,
  TextInput,
  CodeBadge,
} from '../UIKit';
import { bridgeRequest } from '../../hooks/useBridge';
import './FileManagerSettingsSection.css';

type FileManagerMode = 'auto' | 'preset' | 'custom';

interface DetectedFileManagerItem {
  id: string;
  name: string;
  exePath: string;
  openFolderArgs: string;
  selectFileArgs: string;
  installed: boolean;
  isSystemDefault: boolean;
}

interface EffectiveFileManagerPayload {
  configuredMode?: string;
  resolvedId?: string;
  displayName?: string;
  exePath?: string;
  valid?: boolean;
  fallbackToExplorer?: boolean;
  fallbackReason?: string;
}

interface FileManagerConfigPayload {
  success?: boolean;
  mode?: string;
  presetId?: string;
  customExePath?: string;
  customOpenFolderArgs?: string;
  customSelectFileArgs?: string;
  systemDefaultExePath?: string;
  systemDefaultPresetId?: string;
  effective?: EffectiveFileManagerPayload;
  detected?: DetectedFileManagerItem[];
}

interface EffectiveFileManagerState {
  configuredMode: FileManagerMode;
  resolvedId: string;
  displayName: string;
  exePath: string;
  valid: boolean;
  fallbackToExplorer: boolean;
  fallbackReason: string;
}

interface FileManagerState {
  mode: FileManagerMode;
  presetId: string;
  customExePath: string;
  customOpenFolderArgs: string;
  customSelectFileArgs: string;
  systemDefaultExePath: string;
  systemDefaultPresetId: string;
  effective: EffectiveFileManagerState | null;
  detected: DetectedFileManagerItem[];
}

interface TestFileManagerResponse {
  success?: boolean;
  path?: string;
  resolvedId?: string;
  displayName?: string;
  exePath?: string;
  args?: string;
  errorCode?: string;
}

const DEFAULT_OPEN_ARGS = '"{dir}"';
const DEFAULT_SELECT_ARGS = '"{path}"';

/** 仅用于从用户手动浏览选中的 exe 文件名反查后端已下发预设的参数模板（SSOT 仍在后端） */
const KNOWN_EXE_BASENAME_TO_PRESET_ID: Readonly<Record<string, string>> = {
  'rustyfiles.exe': 'rustyfiles',
  'arke.exe': 'arke',
  'files.exe': 'files',
  'files-dev.exe': 'files',
  'dopusrt.exe': 'dopus',
  'dopus.exe': 'dopus',
  'totalcmd64.exe': 'totalcmd',
  'totalcmd.exe': 'totalcmd',
  'onecommander.exe': 'onecommander',
  'xyplorer.exe': 'xyplorer',
  'q-dir_x64.exe': 'qdir',
  'q-dir.exe': 'qdir',
  'doublecmd.exe': 'doublecmd',
  'freecommander.exe': 'freecommander',
  'multicommander.exe': 'multicommander',
  'explorer++.exe': 'explorerpp',
  'fpilot.exe': 'filepilot',
};

const DEFAULT_STATE: FileManagerState = {
  mode: 'auto',
  presetId: 'explorer',
  customExePath: '',
  customOpenFolderArgs: DEFAULT_OPEN_ARGS,
  customSelectFileArgs: DEFAULT_SELECT_ARGS,
  systemDefaultExePath: '',
  systemDefaultPresetId: 'explorer',
  effective: null,
  detected: [],
};

function normalizeMode(raw?: string): FileManagerMode {
  if (raw === 'preset' || raw === 'custom') return raw;
  return 'auto';
}

function sanitizeExePathInput(raw: string): string {
  let s = raw.trim();
  while (
    s.length >= 2 &&
    ((s.startsWith('"') && s.endsWith('"')) || (s.startsWith("'") && s.endsWith("'")))
  ) {
    s = s.slice(1, -1).trim();
  }
  return s;
}

function extractExeBasenameLower(rawPath: string): string {
  const clean = sanitizeExePathInput(rawPath);
  if (!clean) return '';
  const normalized = clean.replace(/\//g, '\\');
  const idx = normalized.lastIndexOf('\\');
  return (idx >= 0 ? normalized.slice(idx + 1) : normalized).toLowerCase();
}

function deriveEffectiveFallback(state: FileManagerState): EffectiveFileManagerState {
  if (state.effective) return state.effective;
  if (state.mode === 'custom') {
    const clean = sanitizeExePathInput(state.customExePath);
    if (!clean) {
      return {
        configuredMode: 'custom',
        resolvedId: 'explorer',
        displayName: 'Windows Explorer',
        exePath: '',
        valid: false,
        fallbackToExplorer: true,
        fallbackReason: 'custom_exe_empty',
      };
    }
    const base = extractExeBasenameLower(clean);
    const stem = base.replace(/\.exe$/i, '') || clean;
    return {
      configuredMode: 'custom',
      resolvedId: 'custom',
      displayName: stem,
      exePath: clean,
      valid: true,
      fallbackToExplorer: false,
      fallbackReason: '',
    };
  }
  if (state.mode === 'preset') {
    const found = state.detected.find((d) => d.id === state.presetId);
    if (found && found.installed) {
      return {
        configuredMode: 'preset',
        resolvedId: found.id,
        displayName: found.name,
        exePath: found.exePath,
        valid: true,
        fallbackToExplorer: false,
        fallbackReason: '',
      };
    }
    return {
      configuredMode: 'preset',
      resolvedId: 'explorer',
      displayName: 'Windows Explorer',
      exePath: '',
      valid: state.presetId === 'explorer',
      fallbackToExplorer: state.presetId !== 'explorer',
      fallbackReason: state.presetId === 'explorer' ? '' : 'preset_not_installed',
    };
  }
  const sysEntry = state.detected.find((d) => d.isSystemDefault);
  return {
    configuredMode: 'auto',
    resolvedId: sysEntry?.id ?? state.systemDefaultPresetId ?? 'explorer',
    displayName: sysEntry?.name ?? 'Windows Explorer',
    exePath: state.systemDefaultExePath,
    valid: true,
    fallbackToExplorer: false,
    fallbackReason: '',
  };
}

function applyPayload(
  prev: FileManagerState,
  res: FileManagerConfigPayload | null | undefined,
): FileManagerState {
  if (!res || typeof res !== 'object') return prev;
  const eff = res.effective && typeof res.effective === 'object'
    ? {
        configuredMode: normalizeMode(res.effective.configuredMode ?? res.mode ?? prev.mode),
        resolvedId: typeof res.effective.resolvedId === 'string' && res.effective.resolvedId
          ? res.effective.resolvedId
          : 'explorer',
        displayName: typeof res.effective.displayName === 'string' && res.effective.displayName
          ? res.effective.displayName
          : 'Windows Explorer',
        exePath: typeof res.effective.exePath === 'string' ? res.effective.exePath : '',
        valid: res.effective.valid !== false,
        fallbackToExplorer: Boolean(res.effective.fallbackToExplorer),
        fallbackReason: typeof res.effective.fallbackReason === 'string' ? res.effective.fallbackReason : '',
      }
    : null;

  return {
    mode: normalizeMode(res.mode ?? prev.mode),
    presetId: typeof res.presetId === 'string' && res.presetId ? res.presetId : prev.presetId,
    customExePath: typeof res.customExePath === 'string' ? res.customExePath : prev.customExePath,
    customOpenFolderArgs:
      typeof res.customOpenFolderArgs === 'string' && res.customOpenFolderArgs
        ? res.customOpenFolderArgs
        : prev.customOpenFolderArgs,
    customSelectFileArgs:
      typeof res.customSelectFileArgs === 'string' && res.customSelectFileArgs
        ? res.customSelectFileArgs
        : prev.customSelectFileArgs,
    systemDefaultExePath:
      typeof res.systemDefaultExePath === 'string' ? res.systemDefaultExePath : prev.systemDefaultExePath,
    systemDefaultPresetId:
      typeof res.systemDefaultPresetId === 'string' && res.systemDefaultPresetId
        ? res.systemDefaultPresetId
        : prev.systemDefaultPresetId,
    effective: eff,
    detected: Array.isArray(res.detected) ? res.detected : prev.detected,
  };
}

export const FileManagerSettingsSection: FC = () => {
  const { t } = useTranslation();
  const [state, setState] = useState<FileManagerState>(DEFAULT_STATE);
  const [activeTab, setActiveTab] = useState<FileManagerMode>('auto');
  const [customExeDraft, setCustomExeDraft] = useState('');
  const [customOpenArgsDraft, setCustomOpenArgsDraft] = useState(DEFAULT_OPEN_ARGS);
  const [customSelectArgsDraft, setCustomSelectArgsDraft] = useState(DEFAULT_SELECT_ARGS);
  const [refreshing, setRefreshing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);

  const syncDraftsFromState = useCallback((next: FileManagerState) => {
    setCustomExeDraft(next.customExePath);
    setCustomOpenArgsDraft(next.customOpenFolderArgs || DEFAULT_OPEN_ARGS);
    setCustomSelectArgsDraft(next.customSelectFileArgs || DEFAULT_SELECT_ARGS);
  }, []);

  const handleRefresh = useCallback(async () => {
    setRefreshing(true);
    try {
      const res = await bridgeRequest<FileManagerConfigPayload>(
        'general.getFileManagerConfig',
        { forceRefresh: true },
        { silent: true },
      );
      if (res && typeof res === 'object') {
        let installedCount = 0;
        setState((prev) => {
          const next = applyPayload(prev, res);
          installedCount = next.detected.filter((d) => d.installed).length;
          return next;
        });
        toast.info(
          t('general.fileManagerRefreshDone', {
            count: installedCount,
            defaultValue: 'Re-detection complete: {{count}} available file manager(s) found',
          }),
        );
      }
    } catch {
      // 静默兜底
    } finally {
      setRefreshing(false);
    }
  }, [t]);

  useEffect(() => {
    let cancelled = false;
    void bridgeRequest<FileManagerConfigPayload>('general.getFileManagerConfig', undefined, { silent: true })
      .then((res) => {
        if (cancelled || !res || typeof res !== 'object') return;
        const nextMode = normalizeMode(res.mode);
        setActiveTab(nextMode);
        setState((prev) => {
          const next = applyPayload(prev, res);
          syncDraftsFromState(next);
          return next;
        });
      })
      .catch(() => {
        // 静默兜底，避免影响 GeneralPage 初始化及单测环境
      });
    return () => {
      cancelled = true;
    };
  }, [syncDraftsFromState]);

  const persistPatch = useCallback(async (patch: Partial<FileManagerConfigPayload>, showSavedToast = false) => {
    setSaving(true);
    try {
      const res = await bridgeRequest<FileManagerConfigPayload>('general.updateFileManagerConfig', patch);
      if (res && res.success === false) {
        throw new Error(t('general.toastSaveFailed'));
      }
      if (res && typeof res === 'object') {
        const nextMode = normalizeMode(res.mode);
        setActiveTab(nextMode);
        setState((prev) => {
          const next = applyPayload(prev, res);
          syncDraftsFromState(next);
          return next;
        });
      }
      if (showSavedToast) {
        toast.success(t('general.fileManagerSavedToast', 'Default file manager settings saved'));
      }
    } catch (error) {
      toast.error(t('general.toastSaveFailed'), { description: String(error) });
    } finally {
      setSaving(false);
    }
  }, [syncDraftsFromState, t]);

  /**
   * 关键防误覆策略：
   * - 切到「跟随系统」无需额外参数，立即保存生效；
   * - 切到「指定已安装管理器」或「自定义命令模板」仅切换当前浏览面板，
   *   绝不在用户尚未点击具体管理器卡片或尚未点「保存并启用」前偷偷覆盖原有生效配置！
   */
  const handleTabChange = (nextTab: FileManagerMode) => {
    setActiveTab(nextTab);
    if (nextTab === 'auto' && state.mode !== 'auto') {
      void persistPatch({ mode: 'auto' }, true);
    }
  };

  const handleSelectPreset = (item: DetectedFileManagerItem) => {
    if (!item.installed) return;
    setActiveTab('preset');
    setState((prev) => ({ ...prev, mode: 'preset', presetId: item.id }));
    void persistPatch({ mode: 'preset', presetId: item.id }, true);
  };

  const maybeApplyRecommendedArgsForExe = useCallback((exePath: string) => {
    const basename = extractExeBasenameLower(exePath);
    const matchedPresetId = KNOWN_EXE_BASENAME_TO_PRESET_ID[basename];
    if (!matchedPresetId) return;
    const presetItem = state.detected.find((item) => item.id === matchedPresetId);
    if (!presetItem) return;

    const openIsDefault =
      !customOpenArgsDraft.trim() || customOpenArgsDraft.trim() === DEFAULT_OPEN_ARGS;
    const selectIsDefault =
      !customSelectArgsDraft.trim() || customSelectArgsDraft.trim() === DEFAULT_SELECT_ARGS;

    const nextOpen = openIsDefault && presetItem.openFolderArgs ? presetItem.openFolderArgs : customOpenArgsDraft;
    const nextSelect =
      selectIsDefault && presetItem.selectFileArgs ? presetItem.selectFileArgs : customSelectArgsDraft;

    if (nextOpen !== customOpenArgsDraft || nextSelect !== customSelectArgsDraft) {
      setCustomOpenArgsDraft(nextOpen);
      setCustomSelectArgsDraft(nextSelect);
      toast.info(
        t('general.fileManagerPresetArgsApplied', {
          name: presetItem.name,
          defaultValue: 'Recognized {{name}} and applied its recommended argument templates',
        }),
      );
    }
  }, [customOpenArgsDraft, customSelectArgsDraft, state.detected, t]);

  const handleBrowseExe = async () => {
    try {
      const res = await bridgeRequest<{ accepted?: boolean; exePath?: string }>(
        'general.browseFileManagerExe',
        undefined,
        { silent: true },
      );
      if (res?.accepted && res.exePath) {
        const cleanExe = sanitizeExePathInput(res.exePath);
        setCustomExeDraft(cleanExe);
        maybeApplyRecommendedArgsForExe(cleanExe);
      }
    } catch {
      // 忽略取消或异常
    }
  };

  const handleSaveCustom = () => {
    const trimmedExe = sanitizeExePathInput(customExeDraft);
    if (!trimmedExe) {
      toast.error(t('general.fileManagerCustomExeRequired', 'Please select or enter a valid file manager executable path'));
      return;
    }
    setCustomExeDraft(trimmedExe);
    void persistPatch(
      {
        mode: 'custom',
        customExePath: trimmedExe,
        customOpenFolderArgs: customOpenArgsDraft.trim() || DEFAULT_OPEN_ARGS,
        customSelectFileArgs: customSelectArgsDraft.trim() || DEFAULT_SELECT_ARGS,
      },
      true,
    );
  };

  const handleTestOpen = async () => {
    if (testing) return;
    setTesting(true);
    try {
      const res = await bridgeRequest<TestFileManagerResponse>('general.testFileManager');
      if (res?.success) {
        if (res.displayName) {
          toast.success(
            t('general.fileManagerTestSuccessNamed', {
              name: res.displayName,
              defaultValue: 'Opened test folder with {{name}}',
            }),
          );
        } else {
          toast.success(t('general.fileManagerTestSuccess', 'Opened test folder with the configured file manager'));
        }
      } else if (res?.errorCode === 'CUSTOM_EXE_NOT_FOUND') {
        toast.error(
          t(
            'general.fileManagerTestFailedNotFound',
            'Test failed: configured executable not found; please verify the path',
          ),
        );
      } else if (res?.errorCode === 'CUSTOM_EXE_EMPTY') {
        toast.error(
          t(
            'general.fileManagerTestFailedEmpty',
            'Test failed: please configure and save a valid file manager executable path first',
          ),
        );
      } else {
        toast.error(t('general.fileManagerTestFailed', 'Failed to open test folder; please verify executable path and arguments'));
      }
    } catch (error) {
      toast.error(t('general.fileManagerTestFailed', 'Failed to open test folder; please verify executable path and arguments'), {
        description: String(error),
      });
    } finally {
      setTesting(false);
    }
  };

  const systemDefaultEntry = state.detected.find((item) => item.isSystemDefault);
  const systemDefaultName =
    systemDefaultEntry?.name ??
    (state.systemDefaultPresetId === 'system_third_party'
      ? t('general.fileManagerSystemThirdParty', 'System Third-Party File Manager')
      : 'Windows Explorer');

  const sortedDetected = [...state.detected].sort((a, b) => {
    if (a.isSystemDefault !== b.isSystemDefault) return a.isSystemDefault ? -1 : 1;
    if (a.installed !== b.installed) return a.installed ? -1 : 1;
    if (a.id === 'explorer' && b.id !== 'explorer') return 1;
    if (b.id === 'explorer' && a.id !== 'explorer') return -1;
    return a.name.localeCompare(b.name);
  });

  const cleanCustomDraft = sanitizeExePathInput(customExeDraft);
  const customDirty =
    cleanCustomDraft !== sanitizeExePathInput(state.customExePath) ||
    (customOpenArgsDraft.trim() || DEFAULT_OPEN_ARGS) !== (state.customOpenFolderArgs || DEFAULT_OPEN_ARGS) ||
    (customSelectArgsDraft.trim() || DEFAULT_SELECT_ARGS) !== (state.customSelectFileArgs || DEFAULT_SELECT_ARGS);
  const canSaveCustom = !saving && Boolean(cleanCustomDraft) && (customDirty || state.mode !== 'custom');

  const effectiveInfo = deriveEffectiveFallback(state);
  const effectiveModeLabel =
    effectiveInfo.configuredMode === 'custom'
      ? t('general.fileManagerStatusModeCustom', 'Custom Command')
      : effectiveInfo.configuredMode === 'preset'
        ? t('general.fileManagerStatusModePreset', 'Installed Manager')
        : t('general.fileManagerStatusModeAuto', 'System Default');

  const fallbackReasonText =
    effectiveInfo.fallbackReason === 'custom_exe_not_found'
      ? t(
          'general.fileManagerReasonCustomNotFound',
          'Configured executable was not found; automatically falling back to Windows Explorer.',
        )
      : effectiveInfo.fallbackReason === 'custom_exe_empty'
        ? t(
            'general.fileManagerReasonCustomEmpty',
            'No executable path configured; currently using Windows Explorer.',
          )
        : effectiveInfo.fallbackReason === 'preset_not_installed'
          ? t(
              'general.fileManagerReasonPresetMissing',
              'Selected file manager was not detected on this system; automatically falling back to Windows Explorer.',
            )
          : '';

  return (
    <div id="general-file-manager" className="general-fm">
      <SettingRow
        layout="vertical"
        label={t('general.fileManagerTitle', 'Default File Manager')}
        description={t(
          'general.fileManagerDesc',
          'Controls which file manager opens folders from Search, QuickLook, and Tools3000. Automatically adapts to RustyFiles, Arke, Files, Directory Opus, Total Commander, and more without system error popups.',
        )}
      >
        <div className="general-fm__toolbar">
          <div
            className="general-fm__segmented"
            role="radiogroup"
            aria-label={t('general.fileManagerTitle', 'Default File Manager')}
          >
            {([
              { id: 'auto', labelKey: 'general.fileManagerModeAuto', fallback: 'Follow System (Smart)' },
              { id: 'preset', labelKey: 'general.fileManagerModePreset', fallback: 'Installed Manager' },
              { id: 'custom', labelKey: 'general.fileManagerModeCustom', fallback: 'Custom Command' },
            ] as const).map((opt) => {
              const viewing = activeTab === opt.id;
              const isEffectiveMode = state.mode === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  role="radio"
                  aria-checked={viewing}
                  disabled={saving}
                  className={`general-fm__seg-btn${viewing ? ' is-active' : ''}`}
                  onClick={() => handleTabChange(opt.id)}
                >
                  <span className="general-fm__seg-label">{t(opt.labelKey, opt.fallback)}</span>
                  {isEffectiveMode && (
                    <span
                      className={`general-fm__seg-dot${effectiveInfo.valid ? '' : ' is-warn'}`}
                      aria-hidden="true"
                    />
                  )}
                </button>
              );
            })}
          </div>

          <div className="general-fm__actions">
            <Button
              variant="ghost"
              size="sm"
              disabled={refreshing}
              onClick={() => void handleRefresh()}
              title={t('general.fileManagerRefreshBtn', 'Re-detect')}
            >
              <RefreshCw size={14} className={refreshing ? 'general-fm__spin' : ''} aria-hidden="true" />
              <span>{t('general.fileManagerRefreshBtn', 'Re-detect')}</span>
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={testing}
              onClick={() => void handleTestOpen()}
            >
              <Play size={14} aria-hidden="true" />
              <span>{t('general.fileManagerTestBtn', 'Test Open')}</span>
            </Button>
          </div>
        </div>
      </SettingRow>

      <SubSettingGroup>
        <div
          className={`general-fm__status-bar${effectiveInfo.valid ? '' : ' is-warning'}`}
          role="status"
          aria-live="polite"
        >
          <div className="general-fm__status-main">
            <span className={`general-fm__status-pill${effectiveInfo.valid ? ' is-ok' : ' is-warn'}`}>
              {effectiveInfo.valid ? (
                <CheckCircle2 size={13} aria-hidden="true" />
              ) : (
                <AlertTriangle size={13} aria-hidden="true" />
              )}
              <span>
                {effectiveInfo.valid
                  ? t('general.fileManagerStatusActive', 'Active')
                  : t('general.fileManagerStatusFallback', 'Fallback to Windows Explorer')}
              </span>
            </span>
            <span className="general-fm__status-mode">{effectiveModeLabel}</span>
            <span className="general-fm__status-name">{effectiveInfo.displayName}</span>
            {effectiveInfo.exePath && (
              <span className="general-fm__status-path">
                <CodeBadge title={effectiveInfo.exePath}>{effectiveInfo.exePath}</CodeBadge>
              </span>
            )}
          </div>
          {!effectiveInfo.valid && fallbackReasonText && (
            <p className="general-fm__status-reason">{fallbackReasonText}</p>
          )}
        </div>

        {activeTab === 'auto' && (
          <div className="general-fm__auto-panel">
            <div className="general-fm__auto-header">
              <span className="general-fm__auto-pill">
                <Sparkles size={13} aria-hidden="true" />
                <span>{t('general.fileManagerDetectedSystem', 'Detected system default')}</span>
              </span>
              <span className="general-fm__auto-name">{systemDefaultName}</span>
            </div>
            {state.systemDefaultExePath && (
              <div className="general-fm__auto-path">
                <CodeBadge title={state.systemDefaultExePath}>{state.systemDefaultExePath}</CodeBadge>
              </div>
            )}
            <p className="general-fm__helper">
              {t(
                'general.fileManagerAutoHint',
                'Automatically resolves your system default file manager and launches it silently at standard desktop privilege, eliminating Class Not Registered popups when running Tools3000 elevated.',
              )}
            </p>
          </div>
        )}

        {activeTab === 'preset' && (
          <div className="general-fm__preset-wrap">
            <p className="general-fm__helper">
              {t(
                'general.fileManagerPresetHint',
                'Click any installed file manager below to activate it. If your tool is not listed, switch to Custom Command.',
              )}
            </p>
            <div
              className="general-fm__preset-grid"
              role="radiogroup"
              aria-label={t('general.fileManagerModePreset', 'Installed Manager')}
            >
              {sortedDetected.map((item) => {
                const selected = state.mode === 'preset' && state.presetId === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    disabled={!item.installed || saving}
                    title={item.exePath || undefined}
                    className={`general-fm__preset-card${selected ? ' is-active' : ''}${!item.installed ? ' is-missing' : ''}`}
                    onClick={() => handleSelectPreset(item)}
                  >
                    <div className="general-fm__preset-top">
                      <span className="general-fm__preset-name">
                        <FolderOpen size={14} aria-hidden="true" />
                        <span>{item.name}</span>
                      </span>
                      {selected && (
                        <span className="general-fm__preset-check" aria-hidden="true">
                          <Check size={12} strokeWidth={2.8} />
                        </span>
                      )}
                    </div>
                    <div className="general-fm__preset-meta">
                      {selected && (
                        <span className="general-fm__badge general-fm__badge--active">
                          {t('general.fileManagerActiveBadge', 'Active')}
                        </span>
                      )}
                      {item.isSystemDefault && (
                        <span className="general-fm__badge general-fm__badge--primary">
                          {t('general.fileManagerPresetSystemDefault', 'System Default')}
                        </span>
                      )}
                      <span
                        className={`general-fm__badge ${
                          item.installed ? 'general-fm__badge--ok' : 'general-fm__badge--muted'
                        }`}
                      >
                        {item.installed
                          ? t('general.fileManagerPresetInstalled', 'Installed')
                          : t('general.fileManagerPresetNotFound', 'Not detected')}
                      </span>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>
        )}

        {activeTab === 'custom' && (
          <div className="general-fm__custom-form">
            <div className="general-fm__field">
              <label className="general-fm__label" htmlFor="general-fm-custom-exe">
                {t('general.fileManagerCustomExeLabel', 'File Manager Executable (.exe)')}
              </label>
              <div className="general-fm__exe-row">
                <div className="general-fm__exe-input">
                  <TextInput
                    id="general-fm-custom-exe"
                    value={customExeDraft}
                    onChange={setCustomExeDraft}
                    placeholder={t('general.fileManagerCustomExePlaceholder', 'C:\\Program Files\\Arke\\Arke.exe')}
                  />
                </div>
                <Button variant="secondary" onClick={() => void handleBrowseExe()}>
                  <FolderSearch size={14} aria-hidden="true" />
                  <span>{t('general.fileManagerBrowseBtn', 'Browse...')}</span>
                </Button>
              </div>
            </div>

            <div className="general-fm__args-grid">
              <div className="general-fm__field">
                <label className="general-fm__label" htmlFor="general-fm-open-args">
                  {t('general.fileManagerOpenArgsLabel', 'Open Folder Arguments')}
                </label>
                <TextInput
                  id="general-fm-open-args"
                  value={customOpenArgsDraft}
                  onChange={setCustomOpenArgsDraft}
                  placeholder='"{dir}"'
                />
              </div>

              <div className="general-fm__field">
                <label className="general-fm__label" htmlFor="general-fm-select-args">
                  {t('general.fileManagerSelectArgsLabel', 'Select File Arguments')}
                </label>
                <TextInput
                  id="general-fm-select-args"
                  value={customSelectArgsDraft}
                  onChange={setCustomSelectArgsDraft}
                  placeholder='"{path}"'
                />
              </div>
            </div>

            <div className="general-fm__custom-footer">
              <div className="general-fm__placeholders">
                <CodeBadge>{'{path}'}</CodeBadge>
                <CodeBadge>{'{dir}'}</CodeBadge>
                <CodeBadge>{'{name}'}</CodeBadge>
                <span className="general-fm__helper">
                  {t('general.fileManagerPlaceholdersHint', 'Full file path, parent folder, or file name')}
                </span>
              </div>
              <Button
                variant="primary"
                size="sm"
                disabled={!canSaveCustom}
                onClick={handleSaveCustom}
              >
                <Save size={14} aria-hidden="true" />
                <span>
                  {state.mode === 'custom'
                    ? t('general.fileManagerSaveCustomBtn', 'Save Command')
                    : t('general.fileManagerSaveAndEnableBtn', 'Save & Enable')}
                </span>
              </Button>
            </div>
          </div>
        )}
      </SubSettingGroup>
    </div>
  );
};
