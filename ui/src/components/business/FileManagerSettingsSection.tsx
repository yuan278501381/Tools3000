/* ─────────────────────────────────────────────────────────────────────────────
 * FileManagerSettingsSection — 全域默认文件管理器策略配置区（Issue #42）
 *
 * 架构职责:
 *   - 单一事实源对接后端 FileManagerLauncher 策略引擎 (auto / preset / custom)
 *   - 自动识别系统默认第三方文件管理器（如 Arke / Files / OneCommander / DOpus 等）
 *   - 支持一键预设切换、自定义命令模板、浏览 .exe 及即时实机「测试打开」验证
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, useCallback, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import {
  FolderOpen,
  FolderSearch,
  Check,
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

interface FileManagerConfigPayload {
  success?: boolean;
  mode?: string;
  presetId?: string;
  customExePath?: string;
  customOpenFolderArgs?: string;
  customSelectFileArgs?: string;
  systemDefaultExePath?: string;
  systemDefaultPresetId?: string;
  detected?: DetectedFileManagerItem[];
}

interface FileManagerState {
  mode: FileManagerMode;
  presetId: string;
  customExePath: string;
  customOpenFolderArgs: string;
  customSelectFileArgs: string;
  systemDefaultExePath: string;
  systemDefaultPresetId: string;
  detected: DetectedFileManagerItem[];
}

const DEFAULT_STATE: FileManagerState = {
  mode: 'auto',
  presetId: 'explorer',
  customExePath: '',
  customOpenFolderArgs: '"{dir}"',
  customSelectFileArgs: '"{path}"',
  systemDefaultExePath: '',
  systemDefaultPresetId: 'explorer',
  detected: [],
};

function normalizeMode(raw?: string): FileManagerMode {
  if (raw === 'preset' || raw === 'custom') return raw;
  return 'auto';
}

function applyPayload(prev: FileManagerState, res: FileManagerConfigPayload | null | undefined): FileManagerState {
  if (!res || typeof res !== 'object') return prev;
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
    detected: Array.isArray(res.detected) ? res.detected : prev.detected,
  };
}

export const FileManagerSettingsSection: FC = () => {
  const { t } = useTranslation();
  const [state, setState] = useState<FileManagerState>(DEFAULT_STATE);
  const [customExeDraft, setCustomExeDraft] = useState('');
  const [customOpenArgsDraft, setCustomOpenArgsDraft] = useState('"{dir}"');
  const [customSelectArgsDraft, setCustomSelectArgsDraft] = useState('"{path}"');
  const [refreshing, setRefreshing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);

  const syncDraftsFromState = useCallback((next: FileManagerState) => {
    setCustomExeDraft(next.customExePath);
    setCustomOpenArgsDraft(next.customOpenFolderArgs || '"{dir}"');
    setCustomSelectArgsDraft(next.customSelectFileArgs || '"{path}"');
  }, []);

  const handleRefresh = useCallback(async () => {
    setRefreshing(true);
    try {
      const res = await bridgeRequest<FileManagerConfigPayload>(
        'general.getFileManagerConfig',
        undefined,
        { silent: true },
      );
      if (res && typeof res === 'object') {
        setState((prev) => {
          const next = applyPayload(prev, res);
          syncDraftsFromState(next);
          return next;
        });
      }
    } catch {
      // 静默兜底
    } finally {
      setRefreshing(false);
    }
  }, [syncDraftsFromState]);

  useEffect(() => {
    let cancelled = false;
    void bridgeRequest<FileManagerConfigPayload>('general.getFileManagerConfig', undefined, { silent: true })
      .then((res) => {
        if (cancelled || !res || typeof res !== 'object') return;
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

  const handleModeChange = (nextMode: FileManagerMode) => {
    setState((prev) => ({ ...prev, mode: nextMode }));
    void persistPatch({ mode: nextMode });
  };

  const handleSelectPreset = (item: DetectedFileManagerItem) => {
    if (!item.installed) return;
    setState((prev) => ({ ...prev, mode: 'preset', presetId: item.id }));
    void persistPatch({ mode: 'preset', presetId: item.id }, true);
  };

  const handleBrowseExe = async () => {
    try {
      const res = await bridgeRequest<{ accepted?: boolean; exePath?: string }>(
        'general.browseFileManagerExe',
        undefined,
        { silent: true },
      );
      if (res?.accepted && res.exePath) {
        setCustomExeDraft(res.exePath);
      }
    } catch {
      // 忽略取消或异常
    }
  };

  const handleSaveCustom = () => {
    const trimmedExe = customExeDraft.trim();
    if (!trimmedExe) {
      toast.error(t('general.fileManagerCustomExeRequired', 'Please select or enter a valid file manager executable path'));
      return;
    }
    void persistPatch(
      {
        mode: 'custom',
        customExePath: trimmedExe,
        customOpenFolderArgs: customOpenArgsDraft.trim() || '"{dir}"',
        customSelectFileArgs: customSelectArgsDraft.trim() || '"{path}"',
      },
      true,
    );
  };

  const handleTestOpen = async () => {
    if (testing) return;
    setTesting(true);
    try {
      const res = await bridgeRequest<{ success?: boolean; path?: string }>('general.testFileManager');
      if (res?.success) {
        toast.success(t('general.fileManagerTestSuccess', 'Opened test folder with the configured file manager'));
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

  const customDirty =
    customExeDraft.trim() !== state.customExePath.trim() ||
    (customOpenArgsDraft.trim() || '"{dir}"') !== (state.customOpenFolderArgs || '"{dir}"') ||
    (customSelectArgsDraft.trim() || '"{path}"') !== (state.customSelectFileArgs || '"{path}"');

  return (
    <div id="general-file-manager" className="general-fm">
      <SettingRow
        layout="vertical"
        label={t('general.fileManagerTitle', 'Default File Manager')}
        description={t(
          'general.fileManagerDesc',
          'Controls which file manager opens folders from Search, QuickLook, and Tools3000. Automatically adapts to Arke, Files, Directory Opus, Total Commander, and more without system error popups.',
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
              const active = state.mode === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  disabled={saving}
                  className={`general-fm__seg-btn${active ? ' is-active' : ''}`}
                  onClick={() => handleModeChange(opt.id)}
                >
                  {t(opt.labelKey, opt.fallback)}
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
        {state.mode === 'auto' && (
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

        {state.mode === 'preset' && (
          <div className="general-fm__preset-grid" role="radiogroup" aria-label={t('general.fileManagerModePreset', 'Installed Manager')}>
            {sortedDetected.map((item) => {
              const selected = state.presetId === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  disabled={!item.installed || saving}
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
        )}

        {state.mode === 'custom' && (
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
                disabled={saving || !customExeDraft.trim() || !customDirty}
                onClick={handleSaveCustom}
              >
                <Save size={14} aria-hidden="true" />
                <span>{t('general.fileManagerSaveCustomBtn', 'Save Command')}</span>
              </Button>
            </div>
          </div>
        )}
      </SubSettingGroup>
    </div>
  );
};
