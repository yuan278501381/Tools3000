/* ─────────────────────────────────────────────────────────────────────────────
 * KeyboardRemapperPage.tsx — 统一键盘映射与分应用改键工作台
 *
 * 架构设计:
 *   1. 默认关闭（<1ns 无锁短路、0 后台线程），开启后以 256 位兴趣位图保障日常打字零损耗
 *   2. 三大统一规则页签（全局默认 + 按应用独立覆写）：
 *      - 单键映射 (Key -> Key / Combo / Program / Text / Disabled)
 *      - 快捷键映射 (Mods+Key -> Combo / Key / Program / Text / Disabled)
 *      - CapsLock 引导层 (长按 CapsLock + Key -> Key / Combo / Program / Text / Disabled，含 IJKL/Vim/ESDF 一键预设)
 *   3. 启动程序动作原生支持浏览可执行文件、自定义参数、工作目录、静默无黑框 (CREATE_NO_WINDOW)、
 *      管理员权限与一键「测试运行」即时反馈
 * ───────────────────────────────────────────────────────────────────────────── */

import { useCallback, useEffect, useMemo, useState, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import type { TFunction } from 'i18next';
import { toast } from 'sonner';
import {
  AppWindow,
  ArrowRight,
  Ban,
  Command,
  FolderOpen,
  Globe,
  Info,
  Keyboard,
  Loader2,
  Pencil,
  Play,
  Plus,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Terminal,
  Trash2,
  Type,
  X,
  Zap,
} from 'lucide-react';
import {
  Badge,
  Button,
  Card,
  CodeBadge,
  DisabledCascade,
  Field,
  Modal,
  PageSkeleton,
  Select,
  SettingGroup,
  SettingRow,
  TextInput,
  Toggle,
} from '../components/UIKit';
import { HotkeyRecorder } from '../components/HotkeyRecorder';
import { KeyboardRemapIcon } from '../components/icons/KeyboardRemapIcon';
import { RunningWindowPicker, type PickedWindowResult } from '../components/RunningWindowPicker';
import { HotkeyAppExclusionBar } from '../components/business/HotkeyAppExclusionBar';
import { normalizeProcessInput } from '../utils/processName';
import { getLocalizedZoneLayoutName, getLocalizedZoneLayoutNameById } from '../utils/zoneLayoutI18n';
import { bridgeRequest, useBridgeEvent } from '../hooks/useBridge';
import {
  DEFAULT_KEYBOARD_REMAPPER_SETTINGS,
  DEFAULT_PROGRAM_SPEC,
  type CapsLayerConfig,
  type CapsPresetId,
  type CapsTapAction,
  type KeyboardRemapperSettings,
  type RemapAppProfile,
  type RemapProgramSpec,
  type RemapRuleItem,
  type RemapRuleTab,
  type RemapTargetType,
} from '../types/keyboardRemapper';
import {
  BUILTIN_CMD_APPLY_LAYOUT,
  BUILTIN_CMD_LAUNCH_WORKSPACE,
  BUILTIN_CMD_MINIMIZE_WINDOW,
  BUILTIN_COMMAND_GROUPS,
  BUILTIN_COMMAND_KEYS,
  QUICK_REMAP_BUILTIN_COMMANDS,
  getBuiltinCommandLabelKey,
  isWindowManagementCommandIndex,
  parseBuiltinCommandIndex,
  type BuiltinCommandCategory,
} from '../config/builtinCommands';
import {
  type SnapZoneLayout,
  type WindowManagerResponse,
  type WorkspaceItem,
} from '../types/windowManager';
import './KeyboardRemapperPage.css';

interface PresetSpec {
  id: CapsPresetId;
  labelKey: string;
  fallbackLabel: string;
  hintKey: string;
  fallbackHint: string;
  keysBadge: string;
}

const CAPS_PRESETS: readonly PresetSpec[] = [
  {
    id: 'arrows_ijkl',
    labelKey: 'keyboardRemapper.presetIjklTitle',
    fallbackLabel: 'I / J / K / L Arrows',
    hintKey: 'keyboardRemapper.presetIjklDesc',
    fallbackHint: 'Right-hand inverted-T navigation with Home/End & Backspace',
    keysBadge: 'I / J / K / L',
  },
  {
    id: 'arrows_vim',
    labelKey: 'keyboardRemapper.presetVimTitle',
    fallbackLabel: 'Vim H / J / K / L',
    hintKey: 'keyboardRemapper.presetVimDesc',
    fallbackHint: 'Classic Vim home-row cursor movement everywhere',
    keysBadge: 'H / J / K / L',
  },
  {
    id: 'arrows_esdf',
    labelKey: 'keyboardRemapper.presetEsdfTitle',
    fallbackLabel: 'E / S / D / F Arrows',
    hintKey: 'keyboardRemapper.presetEsdfDesc',
    fallbackHint: 'Left-hand navigation while keeping right hand on the mouse',
    keysBadge: 'E / S / D / F',
  },
];

const QUICK_SINGLE_TRIGGERS = [
  'Esc', 'CapsLock', 'Insert', 'F1', 'F2', 'F3', 'F4', 'ScrollLock', 'PrintScreen', 'Pause', 'Apps', 'RAlt', 'RCtrl',
] as const;
const QUICK_CAPS_TRIGGERS = [
  'I', 'J', 'K', 'L', 'H', 'U', 'O', 'E', 'S', 'D', 'F', 'Space', 'Backspace',
] as const;
const QUICK_SHORTCUT_TRIGGERS = [
  'Ctrl+Q', 'Ctrl+Shift+S', 'Win+Alt+V', 'Alt+Q', 'Ctrl+Alt+T', 'Ctrl+Shift+V',
] as const;
const QUICK_TARGET_KEYS = [
  'Esc', 'Delete', 'Backspace', 'Enter', 'Tab', 'Up', 'Down', 'Left', 'Right', 'Home', 'End', 'PgUp', 'PgDn', 'F2', 'VolumeMute',
] as const;
const QUICK_TARGET_COMBOS = [
  'Ctrl+C', 'Ctrl+V', 'Ctrl+W', 'Ctrl+Z', 'Ctrl+Shift+Esc', 'Win+Tab', 'Win+Shift+V', 'Alt+Left', 'Alt+Right',
] as const;
const QUICK_PASSTHROUGH_SHORTCUTS = [
  'F1', 'Ctrl+Alt+A', 'Alt+Q', 'PrintScreen',
] as const;

interface BuiltinRemapLabelSpec {
  readonly key: string;
  readonly fallback: string;
  readonly defaultRaw: string;
}

const BUILTIN_REMAP_LABEL_SPECS: Readonly<Record<string, BuiltinRemapLabelSpec>> = {
  up: { key: 'keyboardRemapper.ruleLabelUp', fallback: 'Up', defaultRaw: 'up' },
  down: { key: 'keyboardRemapper.ruleLabelDown', fallback: 'Down', defaultRaw: 'down' },
  left: { key: 'keyboardRemapper.ruleLabelLeft', fallback: 'Left', defaultRaw: 'left' },
  right: { key: 'keyboardRemapper.ruleLabelRight', fallback: 'Right', defaultRaw: 'right' },
  home: { key: 'keyboardRemapper.ruleLabelHome', fallback: 'Home', defaultRaw: 'home' },
  end: { key: 'keyboardRemapper.ruleLabelEnd', fallback: 'End', defaultRaw: 'end' },
  backspace: { key: 'keyboardRemapper.ruleLabelBackspace', fallback: 'Backspace', defaultRaw: 'backspace' },
  delete: { key: 'keyboardRemapper.ruleLabelDelete', fallback: 'Delete', defaultRaw: 'delete' },
  pageUp: { key: 'keyboardRemapper.ruleLabelPageUp', fallback: 'Page Up', defaultRaw: 'page up' },
  pageDown: { key: 'keyboardRemapper.ruleLabelPageDown', fallback: 'Page Down', defaultRaw: 'page down' },
  undo: { key: 'keyboardRemapper.ruleLabelUndo', fallback: 'Undo', defaultRaw: 'undo' },
  nextWord: { key: 'keyboardRemapper.ruleLabelNextWord', fallback: 'Next Word', defaultRaw: 'next word' },
  prevWord: { key: 'keyboardRemapper.ruleLabelPrevWord', fallback: 'Prev Word', defaultRaw: 'prev word' },
  renameSymbol: { key: 'keyboardRemapper.ruleLabelRenameSymbol', fallback: 'Rename Symbol', defaultRaw: 'rename symbol' },
  selectNextOccurrence: {
    key: 'keyboardRemapper.ruleLabelSelectNextOccurrence',
    fallback: 'Select Next Occurrence',
    defaultRaw: 'select next occurrence',
  },
  searchWorkspace: {
    key: 'keyboardRemapper.ruleLabelSearchWorkspace',
    fallback: 'Search Workspace',
    defaultRaw: 'search workspace',
  },
};

const BUILTIN_REMAP_RULE_ID_TO_SPEC: Readonly<Record<string, BuiltinRemapLabelSpec>> = {
  'ijkl-i': BUILTIN_REMAP_LABEL_SPECS.up,
  'ijkl-k': BUILTIN_REMAP_LABEL_SPECS.down,
  'ijkl-j': BUILTIN_REMAP_LABEL_SPECS.left,
  'ijkl-l': BUILTIN_REMAP_LABEL_SPECS.right,
  'ijkl-u': BUILTIN_REMAP_LABEL_SPECS.home,
  'ijkl-o': BUILTIN_REMAP_LABEL_SPECS.end,
  'ijkl-h': BUILTIN_REMAP_LABEL_SPECS.backspace,
  'ijkl-semi': BUILTIN_REMAP_LABEL_SPECS.delete,
  'ijkl-p': BUILTIN_REMAP_LABEL_SPECS.pageUp,
  'ijkl-n': BUILTIN_REMAP_LABEL_SPECS.pageDown,
  'vim-h': BUILTIN_REMAP_LABEL_SPECS.left,
  'vim-j': BUILTIN_REMAP_LABEL_SPECS.down,
  'vim-k': BUILTIN_REMAP_LABEL_SPECS.up,
  'vim-l': BUILTIN_REMAP_LABEL_SPECS.right,
  'vim-0': BUILTIN_REMAP_LABEL_SPECS.home,
  'vim-4': BUILTIN_REMAP_LABEL_SPECS.end,
  'vim-x': BUILTIN_REMAP_LABEL_SPECS.delete,
  'vim-u': BUILTIN_REMAP_LABEL_SPECS.undo,
  'vim-w': BUILTIN_REMAP_LABEL_SPECS.nextWord,
  'vim-b': BUILTIN_REMAP_LABEL_SPECS.prevWord,
  'esdf-e': BUILTIN_REMAP_LABEL_SPECS.up,
  'esdf-d': BUILTIN_REMAP_LABEL_SPECS.down,
  'esdf-s': BUILTIN_REMAP_LABEL_SPECS.left,
  'esdf-f': BUILTIN_REMAP_LABEL_SPECS.right,
  'esdf-w': BUILTIN_REMAP_LABEL_SPECS.home,
  'esdf-r': BUILTIN_REMAP_LABEL_SPECS.end,
  'esdf-a': BUILTIN_REMAP_LABEL_SPECS.backspace,
  'esdf-g': BUILTIN_REMAP_LABEL_SPECS.delete,
  'vscode-r': BUILTIN_REMAP_LABEL_SPECS.renameSymbol,
  'vscode-d': BUILTIN_REMAP_LABEL_SPECS.selectNextOccurrence,
  'vscode-f': BUILTIN_REMAP_LABEL_SPECS.searchWorkspace,
};

function getLocalizedRemapRuleLabel(
  item: Pick<RemapRuleItem, 'id' | 'label'>,
  t: TFunction,
): string {
  const raw = (item.label ?? '').trim();
  const spec = BUILTIN_REMAP_RULE_ID_TO_SPEC[item.id];
  if (spec && (!raw || raw.toLowerCase() === spec.defaultRaw)) {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    return String(t(spec.key as any, spec.fallback));
  }
  return raw;
}

function normalizeProgram(raw: unknown, fallbackPath = ''): RemapProgramSpec {
  if (!raw || typeof raw !== 'object') {
    return { ...DEFAULT_PROGRAM_SPEC, path: fallbackPath };
  }
  const p = raw as Partial<RemapProgramSpec>;
  return {
    path: typeof p.path === 'string' ? p.path : fallbackPath,
    args: typeof p.args === 'string' ? p.args : '',
    workingDir: typeof p.workingDir === 'string' ? p.workingDir : '',
    hideWindow: p.hideWindow ?? true,
    runAsAdmin: Boolean(p.runAsAdmin),
  };
}

function normalizeRules(raw: unknown): RemapRuleItem[] {
  if (!Array.isArray(raw)) return [];
  const out: RemapRuleItem[] = [];
  for (let i = 0; i < raw.length; i++) {
    const item = raw[i];
    if (!item || typeof item !== 'object') continue;
    const obj = item as Partial<RemapRuleItem> & { key?: string };
    const trigger = typeof obj.trigger === 'string' ? obj.trigger : (typeof obj.key === 'string' ? obj.key : '');
    if (!trigger) continue;
    const rawType = obj.targetType as string | undefined;
    const targetType: RemapTargetType =
      rawType === 'key' ||
      rawType === 'combo' ||
      rawType === 'builtin' ||
      rawType === 'program' ||
      rawType === 'text' ||
      rawType === 'disabled'
        ? rawType
        : rawType === 'command'
          ? 'builtin'
          : 'key';
    const targetValue = typeof obj.targetValue === 'string'
      ? obj.targetValue
      : typeof obj.targetValue === 'number'
        ? String(obj.targetValue)
        : '';
    const rawCmdParam = typeof obj.commandParam === 'string' ? obj.commandParam : undefined;
    const rule: RemapRuleItem = {
      id: typeof obj.id === 'string' && obj.id ? obj.id : `rule-${i}`,
      trigger,
      targetType,
      targetValue,
      ...(rawCmdParam ? { commandParam: rawCmdParam } : {}),
      ...(obj.onlyWithoutModifiers ? { onlyWithoutModifiers: true } : {}),
      label: typeof obj.label === 'string' ? obj.label : undefined,
      enabled: obj.enabled ?? true,
    };
    if (targetType === 'program') {
      rule.program = normalizeProgram(obj.program, targetValue);
      if (!rule.targetValue) rule.targetValue = rule.program.path;
    }
    out.push(rule);
  }
  return out;
}

function normalizeRemapperSettings(raw: unknown): KeyboardRemapperSettings {
  if (!raw || typeof raw !== 'object') {
    return DEFAULT_KEYBOARD_REMAPPER_SETTINGS;
  }
  const obj = raw as Partial<KeyboardRemapperSettings>;
  const rawCaps = (obj.capsLayer && typeof obj.capsLayer === 'object')
    ? (obj.capsLayer as Partial<CapsLayerConfig>)
    : {};
  const tapAction: CapsTapAction =
    rawCaps.tapAction === 'esc' || rawCaps.tapAction === 'none' || rawCaps.tapAction === 'toggle_caps'
      ? rawCaps.tapAction
      : 'toggle_caps';

  const profiles: RemapAppProfile[] = Array.isArray(obj.appProfiles)
    ? (obj.appProfiles as unknown[])
        .filter((p): p is Partial<RemapAppProfile> => Boolean(p && typeof p === 'object'))
        .map((p, idx) => ({
          id: typeof p.id === 'string' && p.id ? p.id : `app-${idx}`,
          name: typeof p.name === 'string' && p.name ? p.name : (p.processName || 'App'),
          processName: typeof p.processName === 'string' ? p.processName : '',
          enabled: p.enabled ?? true,
          keyRules: normalizeRules(p.keyRules),
          shortcutRules: normalizeRules(p.shortcutRules),
          capsRules: normalizeRules(p.capsRules),
        }))
    : [];

  return {
    enabled: Boolean(obj.enabled),
    excludedApps: Array.isArray(obj.excludedApps)
      ? obj.excludedApps.filter((v): v is string => typeof v === 'string')
      : [],
    passthroughShortcuts: Array.isArray(obj.passthroughShortcuts)
      ? obj.passthroughShortcuts.filter((v): v is string => typeof v === 'string' && v.trim().length > 0)
      : [],
    keyRules: normalizeRules(obj.keyRules),
    shortcutRules: normalizeRules(obj.shortcutRules),
    capsLayer: {
      enabled: rawCaps.enabled ?? true,
      tapAction,
      shiftCapsTogglesNative: rawCaps.shiftCapsTogglesNative ?? true,
      rules: normalizeRules(rawCaps.rules),
    },
    appProfiles: profiles,
    circuitBreakerTripped: Boolean(obj.circuitBreakerTripped),
  };
}

function isProtectedShortcutString(raw: string): boolean {
  const parts = raw
    .split('+')
    .map((p) => p.trim().toLowerCase())
    .filter(Boolean);
  if (parts.length < 2) return false;
  const hasCtrl = parts.includes('ctrl') || parts.includes('control');
  const hasAlt = parts.includes('alt') || parts.includes('menu');
  const hasWin = parts.includes('win') || parts.includes('meta') || parts.includes('super');
  const key = parts[parts.length - 1];
  if (hasCtrl && hasAlt && (key === 'delete' || key === 'del')) return true;
  if (hasWin && key === 'l') return true;
  return false;
}

function hasModifierPrefix(raw: string): boolean {
  const parts = raw
    .split('+')
    .map((p) => p.trim().toLowerCase())
    .filter(Boolean);
  if (parts.length < 2) return false;
  return parts.some((p) => p === 'ctrl' || p === 'control' || p === 'alt' || p === 'menu' || p === 'shift' || p === 'win' || p === 'meta' || p === 'super');
}

interface RuleDraft {
  id: string;
  trigger: string;
  targetType: RemapTargetType;
  targetValue: string;
  commandParam: string;
  program: RemapProgramSpec;
  onlyWithoutModifiers: boolean;
  label: string;
  enabled: boolean;
}

function createEmptyRuleDraft(tab: RemapRuleTab): RuleDraft {
  return {
    id: '',
    trigger: '',
    targetType: tab === 'shortcut' ? 'combo' : 'key',
    targetValue: '',
    commandParam: '',
    program: { ...DEFAULT_PROGRAM_SPEC },
    onlyWithoutModifiers: false,
    label: '',
    enabled: true,
  };
}

export const KeyboardRemapperPage: FC = () => {
  const { t } = useTranslation();
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [applyingPreset, setApplyingPreset] = useState<CapsPresetId | null>(null);
  const [browsingProgram, setBrowsingProgram] = useState(false);
  const [testingProgram, setTestingProgram] = useState(false);
  const [settings, setSettings] = useState<KeyboardRemapperSettings>(DEFAULT_KEYBOARD_REMAPPER_SETTINGS);
  const [selectedScopeId, setSelectedScopeId] = useState<string>('global');
  const [activeTab, setActiveTab] = useState<RemapRuleTab>('key');

  // 添加应用配置弹窗状态
  const [addProfileOpen, setAddProfileOpen] = useState(false);
  const [profileNameDraft, setProfileNameDraft] = useState('');
  const [profileProcDraft, setProfileProcDraft] = useState('');

  // 添加 / 编辑统一映射规则弹窗状态
  const [ruleModalOpen, setRuleModalOpen] = useState(false);
  const [ruleDraft, setRuleDraft] = useState<RuleDraft>(() => createEmptyRuleDraft('key'));
  const [ruleError, setRuleError] = useState('');
  const [passthroughDraft, setPassthroughDraft] = useState('');
  const [builtinCategory, setBuiltinCategory] = useState<'all' | BuiltinCommandCategory>('all');
  const [wmLayouts, setWmLayouts] = useState<SnapZoneLayout[]>([]);
  const [wmWorkspaces, setWmWorkspaces] = useState<WorkspaceItem[]>([]);
  const [wmLoaded, setWmLoaded] = useState(false);

  useEffect(() => {
    if (!ruleModalOpen || ruleDraft.targetType !== 'builtin' || wmLoaded) return;
    let cancelled = false;
    void bridgeRequest<WindowManagerResponse>('windowKit.getSettings', undefined, { silent: true })
      .then((res) => {
        if (cancelled) return;
        const wmSettings = res && typeof res === 'object' ? res.settings : undefined;
        if (wmSettings && typeof wmSettings === 'object') {
          if (Array.isArray(wmSettings.snapZones?.layouts)) {
            setWmLayouts(wmSettings.snapZones.layouts);
          }
          if (Array.isArray(wmSettings.workspaces)) {
            setWmWorkspaces(wmSettings.workspaces);
          }
        }
      })
      .catch(() => {
        // 窗口管理数据加载失败静默降级，绝不阻断常规内置命令配置
      })
      .finally(() => {
        if (!cancelled) {
          setWmLoaded(true);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [ruleModalOpen, ruleDraft.targetType, wmLoaded]);

  const loadSettings = useCallback(async () => {
    try {
      const res = await bridgeRequest<KeyboardRemapperSettings>('keyboardRemapper.getSettings', undefined, { silent: true });
      if (res && typeof res === 'object') {
        setSettings(normalizeRemapperSettings(res));
      }
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadSettings();
  }, [loadSettings]);

  useBridgeEvent('keyboardRemapper:stateChanged', (raw: unknown) => {
    if (raw && typeof raw === 'object' && 'enabled' in raw) {
      setSettings(normalizeRemapperSettings(raw));
    } else {
      void loadSettings();
    }
  });

  const patchSettings = useCallback(
    async (patch: Partial<KeyboardRemapperSettings>, showToast = false) => {
      const prev = settings;
      const optimistic: KeyboardRemapperSettings = {
        ...settings,
        ...patch,
        capsLayer: patch.capsLayer ? { ...settings.capsLayer, ...patch.capsLayer } : settings.capsLayer,
      };
      setSettings(optimistic);
      setSaving(true);
      try {
        const res = await bridgeRequest<KeyboardRemapperSettings>(
          'keyboardRemapper.updateSettings',
          patch as Record<string, unknown>,
          { silent: true },
        );
        if (res && typeof res === 'object' && 'enabled' in res) {
          setSettings(normalizeRemapperSettings(res));
        }
        if (showToast) {
          toast.success(t('general.toastSaved', 'Settings saved'));
        }
      } catch (err) {
        setSettings(prev);
        toast.error(t('keyboardRemapper.saveFailed', 'Failed to save Keyboard Remapper settings'), {
          description: String(err),
        });
      } finally {
        setSaving(false);
      }
    },
    [settings, t],
  );

  const patchCapsLayer = (capsPatch: Partial<CapsLayerConfig>, showToast = false) => {
    void patchSettings({ capsLayer: { ...settings.capsLayer, ...capsPatch } }, showToast);
  };

  const handleApplyPreset = async (presetId: CapsPresetId) => {
    setApplyingPreset(presetId);
    try {
      const res = await bridgeRequest<KeyboardRemapperSettings>(
        'keyboardRemapper.applyPreset',
        { presetId },
        { silent: true },
      );
      if (res && typeof res === 'object' && 'capsLayer' in res) {
        setSettings(normalizeRemapperSettings(res));
      }
      setSelectedScopeId('global');
      setActiveTab('caps');
      toast.success(t('keyboardRemapper.presetAppliedToast', 'Preset applied to CapsLock Layer'));
    } catch (err) {
      toast.error(t('keyboardRemapper.presetApplyFailed', 'Failed to apply preset'), {
        description: String(err),
      });
    } finally {
      setApplyingPreset(null);
    }
  };

  const activeProfile: RemapAppProfile | null = useMemo(() => {
    if (selectedScopeId === 'global') return null;
    return settings.appProfiles.find((p) => p.id === selectedScopeId) ?? null;
  }, [selectedScopeId, settings.appProfiles]);

  const effectiveScopeId = activeProfile ? activeProfile.id : 'global';

  const currentKeyRules = activeProfile ? activeProfile.keyRules : settings.keyRules;
  const currentShortcutRules = activeProfile ? activeProfile.shortcutRules : settings.shortcutRules;
  const currentCapsRules = activeProfile ? activeProfile.capsRules : settings.capsLayer.rules;

  const currentRules: RemapRuleItem[] =
    activeTab === 'key'
      ? currentKeyRules
      : activeTab === 'shortcut'
        ? currentShortcutRules
        : currentCapsRules;

  const globalTotalRules =
    settings.keyRules.length + settings.shortcutRules.length + settings.capsLayer.rules.length;

  const hasCapsSingleKeyConflict = useMemo(() => {
    if (!settings.capsLayer.enabled) return false;
    return currentKeyRules.some(
      (r) => r.enabled && (r.trigger.toLowerCase() === 'capslock' || r.trigger.toLowerCase() === 'caps'),
    );
  }, [settings.capsLayer.enabled, currentKeyRules]);

  const updateCurrentRules = (nextRules: RemapRuleItem[]) => {
    if (activeProfile) {
      const nextProfiles = settings.appProfiles.map((p) => {
        if (p.id !== activeProfile.id) return p;
        if (activeTab === 'key') return { ...p, keyRules: nextRules };
        if (activeTab === 'shortcut') return { ...p, shortcutRules: nextRules };
        return { ...p, capsRules: nextRules };
      });
      void patchSettings({ appProfiles: nextProfiles });
    } else if (activeTab === 'key') {
      void patchSettings({ keyRules: nextRules });
    } else if (activeTab === 'shortcut') {
      void patchSettings({ shortcutRules: nextRules });
    } else {
      patchCapsLayer({ rules: nextRules });
    }
  };

  // ── 应用专属配置管理 ───────────────────────────────────────────────────────
  const handleWindowPick = (picked: PickedWindowResult) => {
    setProfileNameDraft(picked.name);
    setProfileProcDraft(picked.processName);
  };

  const handleConfirmAddProfile = () => {
    const normalizedProc = normalizeProcessInput(profileProcDraft);
    if (!normalizedProc) return;
    const existing = settings.appProfiles.find(
      (p) => p.processName.toLowerCase() === normalizedProc,
    );
    if (existing) {
      setSelectedScopeId(existing.id);
      setAddProfileOpen(false);
      return;
    }
    const created: RemapAppProfile = {
      id: `remap-app-${Date.now()}`,
      name: profileNameDraft.trim() || normalizedProc,
      processName: normalizedProc,
      enabled: true,
      keyRules: [],
      shortcutRules: [],
      capsRules: [],
    };
    void patchSettings({ appProfiles: [...settings.appProfiles, created] }, true);
    setSelectedScopeId(created.id);
    setProfileNameDraft('');
    setProfileProcDraft('');
    setAddProfileOpen(false);
  };

  const handleDeleteProfile = (profileId: string) => {
    const nextProfiles = settings.appProfiles.filter((p) => p.id !== profileId);
    void patchSettings({ appProfiles: nextProfiles });
    if (selectedScopeId === profileId) {
      setSelectedScopeId('global');
    }
  };

  const handleToggleProfileEnabled = (profile: RemapAppProfile, enabled: boolean) => {
    const nextProfiles = settings.appProfiles.map((p) =>
      p.id === profile.id ? { ...p, enabled } : p,
    );
    void patchSettings({ appProfiles: nextProfiles });
  };

  // ── 统一映射规则 CRUD ──────────────────────────────────────────────────────
  const openAddRule = () => {
    setRuleDraft(createEmptyRuleDraft(activeTab));
    setBuiltinCategory('all');
    setRuleError('');
    setRuleModalOpen(true);
  };

  const openEditRule = (item: RemapRuleItem) => {
    setRuleDraft({
      id: item.id,
      trigger: item.trigger,
      targetType: item.targetType,
      targetValue: item.targetValue,
      commandParam: item.commandParam ?? '',
      program: normalizeProgram(item.program, item.targetType === 'program' ? item.targetValue : ''),
      onlyWithoutModifiers: Boolean(item.onlyWithoutModifiers),
      label: item.label ?? '',
      enabled: item.enabled,
    });
    setBuiltinCategory('all');
    setRuleError('');
    setRuleModalOpen(true);
  };

  const handleBrowseProgram = async () => {
    if (browsingProgram) return;
    setBrowsingProgram(true);
    try {
      const res = await bridgeRequest<{ cancelled?: boolean; path?: string }>(
        'keyboardRemapper.browseProgram',
        undefined,
        { silent: true },
      );
      if (res && !res.cancelled && res.path) {
        setRuleDraft((prev) => ({
          ...prev,
          targetValue: res.path || prev.targetValue,
          program: { ...prev.program, path: res.path || prev.program.path },
        }));
        setRuleError('');
      }
    } finally {
      setBrowsingProgram(false);
    }
  };

  const handleTestProgram = async () => {
    if (testingProgram) return;
    const cleanPath = ruleDraft.program.path.trim();
    if (!cleanPath) {
      setRuleError(t('keyboardRemapper.errProgramPathRequired', 'Executable or script path cannot be empty'));
      return;
    }
    setTestingProgram(true);
    try {
      const res = await bridgeRequest<{ success?: boolean; pid?: number; error?: string }>(
        'keyboardRemapper.testLaunchProgram',
        { program: { ...ruleDraft.program, path: cleanPath } },
        { silent: true },
      );
      if (res?.success) {
        toast.success(
          t('keyboardRemapper.testLaunchSuccess', 'Launched successfully (PID {{pid}})', {
            pid: res.pid ?? 0,
          }),
        );
      } else {
        toast.error(t('keyboardRemapper.testLaunchFailed', 'Failed to launch program'), {
          description: res?.error || 'Unknown error',
        });
      }
    } catch (err) {
      toast.error(t('keyboardRemapper.testLaunchFailed', 'Failed to launch program'), {
        description: String(err),
      });
    } finally {
      setTestingProgram(false);
    }
  };

  const handleSaveRule = () => {
    const cleanTrigger = ruleDraft.trigger.trim();
    if (!cleanTrigger) {
      setRuleError(t('keyboardRemapper.errTriggerRequired', 'Trigger key or shortcut cannot be empty'));
      return;
    }
    if (activeTab === 'shortcut') {
      if (!hasModifierPrefix(cleanTrigger)) {
        setRuleError(
          t('keyboardRemapper.errShortcutModifierRequired', 'Shortcut trigger must include at least one modifier key (Ctrl / Alt / Shift / Win)'),
        );
        return;
      }
      if (isProtectedShortcutString(cleanTrigger)) {
        setRuleError(
          t('keyboardRemapper.errOsProtectedShortcut', 'Ctrl+Alt+Delete and Win+L are protected by Windows and cannot be remapped'),
        );
        return;
      }
    }

    let finalTargetValue = ruleDraft.targetValue.trim();
    let finalProgram: RemapProgramSpec | undefined;
    let finalCommandParam: string | undefined;

    if (ruleDraft.targetType === 'program') {
      const cleanPath = ruleDraft.program.path.trim();
      if (!cleanPath) {
        setRuleError(t('keyboardRemapper.errProgramPathRequired', 'Executable or script path cannot be empty'));
        return;
      }
      finalProgram = {
        path: cleanPath,
        args: ruleDraft.program.args,
        workingDir: ruleDraft.program.workingDir.trim(),
        hideWindow: ruleDraft.program.hideWindow,
        runAsAdmin: ruleDraft.program.runAsAdmin,
      };
      finalTargetValue = cleanPath;
    } else if (ruleDraft.targetType === 'builtin') {
      const cmdIdx = parseBuiltinCommandIndex(finalTargetValue);
      if (cmdIdx === null) {
        setRuleError(t('keyboardRemapper.errBuiltinRequired', 'Please select a built-in command'));
        return;
      }
      finalTargetValue = String(cmdIdx);
      if (cmdIdx === BUILTIN_CMD_APPLY_LAYOUT || cmdIdx === BUILTIN_CMD_LAUNCH_WORKSPACE) {
        const cleanParam = ruleDraft.commandParam.trim();
        if (!cleanParam) {
          setRuleError(t('gestureEditor.targetRequiredError', 'Please select a target layout or workspace'));
          return;
        }
        finalCommandParam = cleanParam;
      }
    } else if (ruleDraft.targetType === 'disabled') {
      finalTargetValue = '';
    } else if (!finalTargetValue) {
      setRuleError(t('keyboardRemapper.errTargetRequired', 'Target output cannot be empty'));
      return;
    }

    const dup = currentRules.some(
      (r) => r.id !== ruleDraft.id && r.trigger.toLowerCase() === cleanTrigger.toLowerCase(),
    );
    if (dup) {
      setRuleError(t('keyboardRemapper.errDuplicateTrigger', 'This trigger is already mapped in the current scope and tab'));
      return;
    }

    const normalizedTrigger =
      activeTab !== 'shortcut' && cleanTrigger.length === 1 ? cleanTrigger.toUpperCase() : cleanTrigger;

    const entry: RemapRuleItem = {
      id: ruleDraft.id || `${activeTab}-${Date.now()}`,
      trigger: normalizedTrigger,
      targetType: ruleDraft.targetType,
      targetValue: finalTargetValue,
      ...(finalCommandParam ? { commandParam: finalCommandParam } : {}),
      ...(finalProgram ? { program: finalProgram } : {}),
      ...(activeTab === 'key' && ruleDraft.targetType === 'key' && ruleDraft.onlyWithoutModifiers
        ? { onlyWithoutModifiers: true }
        : {}),
      label: ruleDraft.label.trim() || undefined,
      enabled: ruleDraft.enabled,
    };

    const nextRules = ruleDraft.id
      ? currentRules.map((r) => (r.id === ruleDraft.id ? entry : r))
      : [...currentRules, entry];

    updateCurrentRules(nextRules);
    setRuleModalOpen(false);
    toast.success(t('keyboardRemapper.ruleSavedToast', 'Mapping rule saved'));
  };

  const handleToggleRule = (item: RemapRuleItem, enabled: boolean) => {
    updateCurrentRules(currentRules.map((r) => (r.id === item.id ? { ...r, enabled } : r)));
  };

  const handleDeleteRule = (id: string) => {
    updateCurrentRules(currentRules.filter((r) => r.id !== id));
  };

  const handleAddPassthroughShortcut = (rawShortcut: string) => {
    const clean = rawShortcut.trim();
    if (!clean) return;
    const exists = settings.passthroughShortcuts.some(
      (s) => s.toLowerCase() === clean.toLowerCase(),
    );
    if (exists) {
      setPassthroughDraft('');
      return;
    }
    void patchSettings({
      passthroughShortcuts: [...settings.passthroughShortcuts, clean],
    });
    setPassthroughDraft('');
  };

  const handleRemovePassthroughShortcut = (target: string) => {
    void patchSettings({
      passthroughShortcuts: settings.passthroughShortcuts.filter(
        (s) => s.toLowerCase() !== target.toLowerCase(),
      ),
    });
  };

  const renderTargetBadgeText = (type: RemapTargetType): string => {
    switch (type) {
      case 'combo':
        return t('keyboardRemapper.typeCombo', 'Shortcut');
      case 'builtin':
        return t('keyboardRemapper.typeBuiltin', 'Built-in');
      case 'program':
        return t('keyboardRemapper.typeProgram', 'Run App');
      case 'text':
        return t('keyboardRemapper.typeText', 'Text');
      case 'disabled':
        return t('keyboardRemapper.typeDisabled', 'Disabled');
      default:
        return t('keyboardRemapper.typeKey', 'Key');
    }
  };

  const resolveBuiltinCommandDisplay = useCallback(
    (rawValue: string): string => {
      const labelKey = getBuiltinCommandLabelKey(rawValue);
      if (!labelKey) return rawValue;
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      return t(labelKey as any, rawValue);
    },
    [t],
  );

  const builtinSelectOptions = useMemo(() => {
    const groups =
      builtinCategory === 'all'
        ? BUILTIN_COMMAND_GROUPS
        : BUILTIN_COMMAND_GROUPS.filter((g) => g.category === builtinCategory);
    const out: { value: string; label: string }[] = [];
    for (const grp of groups) {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const groupTitle = t(grp.labelKey as any, grp.fallbackLabel);
      for (const idx of grp.indices) {
        const key = BUILTIN_COMMAND_KEYS[idx];
        if (!key) continue;
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        const name = t(key as any, String(idx));
        out.push({
          value: String(idx),
          label: builtinCategory === 'all' ? `[${groupTitle}] ${name}` : name,
        });
      }
    }
    return out;
  }, [builtinCategory, t]);

  const selectedBuiltinCmdIdx = useMemo(
    () => (ruleDraft.targetType === 'builtin' ? parseBuiltinCommandIndex(ruleDraft.targetValue) : null),
    [ruleDraft.targetType, ruleDraft.targetValue],
  );

  const isPlainEscWindowCmdDraft = useMemo(() => {
    if (activeTab !== 'key' || ruleDraft.targetType !== 'builtin') return false;
    const normTrigger = ruleDraft.trigger.trim().toLowerCase();
    return (
      (normTrigger === 'esc' || normTrigger === 'escape') &&
      isWindowManagementCommandIndex(selectedBuiltinCmdIdx)
    );
  }, [activeTab, ruleDraft.targetType, ruleDraft.trigger, selectedBuiltinCmdIdx]);

  if (loading) {
    return <PageSkeleton cards={3} rowsPerCard={3} />;
  }

  return (
    <div className="remap-page">
      {/* ── 1. 顶部总开关 Hero 卡片 ─────────────────────────────────────────── */}
      <Card className="remap-hero-card">
        <div className="remap-hero">
          <div className="remap-hero__info">
            <div className="remap-hero__title-row">
              <KeyboardRemapIcon size={20} className="remap-hero__icon" aria-hidden="true" />
              <h2 className="remap-hero__title">
                {t('keyboardRemapper.heroTitle', 'Keyboard Remapper')}
              </h2>
              <Badge
                variant={settings.enabled ? 'success' : 'muted'}
                text={
                  settings.enabled
                    ? t('keyboardRemapper.statusActive', 'Active')
                    : t('keyboardRemapper.statusDisabled', 'Disabled (Zero Hooks)')
                }
              />
            </div>
            <p className="remap-hero__desc">
              {t(
                'keyboardRemapper.heroDesc',
                'Remap single keys and shortcuts, silently launch programs or CLI commands with arguments, or use CapsLock as a home-row navigation layer — globally or per application.',
              )}
            </p>
          </div>
          <div className="remap-hero__switch">
            <Toggle
              id="keyboard-remapper-master-toggle"
              checked={settings.enabled}
              disabled={saving}
              onChange={(checked) => void patchSettings({ enabled: checked }, true)}
            />
          </div>
        </div>

        <div className="remap-notice" role="note">
          <ShieldAlert size={15} className="remap-notice__icon" aria-hidden="true" />
          <span>
            {t(
              'keyboardRemapper.safetyNotice',
              'Zero-overhead pass-through: unmapped keys bypass the engine in nanoseconds, and Windows-critical combos (Ctrl+Alt+Delete, Win+L) are always protected. Add games, remote desktops, or VMs to the exclusion list below if needed.',
            )}
          </span>
        </div>
      </Card>

      {/* ── 2. 主双栏作用域 + 三页签统一工作台 ──────────────────────────────── */}
      <DisabledCascade disabled={!settings.enabled} className="remap-cascade-stack">
        <SettingGroup
          title={t('keyboardRemapper.workspaceTitle', 'Scopes & Remapping Rules')}
          icon={<Keyboard size={16} aria-hidden="true" />}
        >
          <p className="remap-section-desc">
            {t(
              'keyboardRemapper.workspaceDesc',
              'Per-application profiles override Global rules whenever that process is focused. Switch tabs to manage Single Keys, Shortcuts, or the CapsLock Layer.',
            )}
          </p>

          <div className="remap-workspace">
            {/* 左侧作用域栏 */}
            <aside
              className="remap-scope-sidebar"
              aria-label={t('keyboardRemapper.scopesSidebarAria', 'Keyboard Remapper Scopes')}
            >
              <div className="remap-scope-section">
                <div className="remap-scope-section__header">
                  <span>{t('keyboardRemapper.globalScopeSection', 'Default Scope')}</span>
                </div>
                <button
                  type="button"
                  className={`remap-scope-item ${effectiveScopeId === 'global' ? 'is-active' : ''}`}
                  onClick={() => setSelectedScopeId('global')}
                >
                  <span className="remap-scope-item__icon" aria-hidden="true">
                    <Globe size={14} />
                  </span>
                  <span className="remap-scope-item__text">
                    <span className="remap-scope-item__title">
                      {t('keyboardRemapper.globalScopeTitle', 'Global Rules')}
                    </span>
                    <span className="remap-scope-item__sub">
                      {t('keyboardRemapper.ruleCountLabel', '{{count}} rule(s)', {
                        count: globalTotalRules,
                      })}
                    </span>
                  </span>
                </button>
              </div>

              <div className="remap-scope-section">
                <div className="remap-scope-section__header">
                  <span>{t('keyboardRemapper.perAppSection', 'App Profiles')}</span>
                  <button
                    type="button"
                    className="remap-scope-add-btn"
                    title={t('keyboardRemapper.addAppProfileBtn', 'Add App Profile')}
                    aria-label={t('keyboardRemapper.addAppProfileBtn', 'Add App Profile')}
                    onClick={() => {
                      setProfileNameDraft('');
                      setProfileProcDraft('');
                      setAddProfileOpen(true);
                    }}
                  >
                    <Plus size={14} aria-hidden="true" />
                  </button>
                </div>

                {settings.appProfiles.map((profile) => {
                  const isActive = effectiveScopeId === profile.id;
                  const count =
                    profile.keyRules.length + profile.shortcutRules.length + profile.capsRules.length;
                  return (
                    <div
                      key={profile.id}
                      role="button"
                      tabIndex={0}
                      className={`remap-scope-item ${isActive ? 'is-active' : ''}`}
                      onClick={() => setSelectedScopeId(profile.id)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault();
                          setSelectedScopeId(profile.id);
                        }
                      }}
                    >
                      <span className="remap-scope-item__icon" aria-hidden="true">
                        <AppWindow size={14} />
                      </span>
                      <span className="remap-scope-item__text">
                        <span className="remap-scope-item__title">{profile.name}</span>
                        <CodeBadge variant="muted" className="remap-scope-item__proc">
                          {profile.processName}
                        </CodeBadge>
                      </span>
                      <span className="remap-scope-item__count">{count}</span>
                      <button
                        type="button"
                        className="remap-scope-item__del"
                        aria-label={t('keyboardRemapper.deleteProfileAria', 'Delete {{name}}', {
                          name: profile.name,
                        })}
                        onClick={(e) => {
                          e.stopPropagation();
                          handleDeleteProfile(profile.id);
                        }}
                      >
                        <Trash2 size={13} aria-hidden="true" />
                      </button>
                    </div>
                  );
                })}

                <Button
                  variant="secondary"
                  size="sm"
                  className="remap-scope-add-full-btn"
                  onClick={() => {
                    setProfileNameDraft('');
                    setProfileProcDraft('');
                    setAddProfileOpen(true);
                  }}
                >
                  <Plus size={14} aria-hidden="true" />
                  <span>{t('keyboardRemapper.addAppProfileBtn', 'Add App Profile')}</span>
                </Button>
              </div>
            </aside>

            {/* 右侧三页签与规则详情工作区 */}
            <div className="remap-detail-pane">
              <Card>
                <div className="remap-detail-header">
                  <div className="remap-detail-header__info">
                    <div className="remap-detail-header__title-row">
                      {activeProfile ? (
                        <AppWindow size={16} aria-hidden="true" />
                      ) : (
                        <Globe size={16} aria-hidden="true" />
                      )}
                      <h3 className="remap-detail-header__title">
                        {activeProfile
                          ? activeProfile.name
                          : t('keyboardRemapper.globalScopeTitle', 'Global Rules')}
                      </h3>
                      {activeProfile && <CodeBadge>{activeProfile.processName}</CodeBadge>}
                    </div>
                    <p className="remap-detail-header__desc">
                      {activeProfile
                        ? t(
                            'keyboardRemapper.appScopeHint',
                            'Overrides Global Rules whenever this application is in the foreground.',
                          )
                        : t(
                            'keyboardRemapper.globalScopeHint',
                            'Applies system-wide unless overridden by an App Profile or excluded below.',
                          )}
                    </p>
                  </div>

                  <div className="remap-detail-header__actions">
                    {activeProfile && (
                      <Toggle
                        id={`remap-profile-toggle-${activeProfile.id}`}
                        checked={activeProfile.enabled}
                        onChange={(checked) => handleToggleProfileEnabled(activeProfile, checked)}
                      />
                    )}
                    <Button variant="primary" size="sm" onClick={openAddRule}>
                      <Plus size={14} aria-hidden="true" />
                      <span>{t('keyboardRemapper.addRuleBtn', 'Add Rule')}</span>
                    </Button>
                  </div>
                </div>

                {/* 三大分段页签 */}
                <div className="remap-tabs-bar" style={{ marginTop: '0.85rem' }}>
                  <div
                    className="remap-segmented"
                    role="tablist"
                    aria-label={t('keyboardRemapper.ruleTabsAria', 'Rule Categories')}
                  >
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === 'key'}
                      className={`remap-segmented__btn ${activeTab === 'key' ? 'is-active' : ''}`}
                      onClick={() => setActiveTab('key')}
                    >
                      <Keyboard size={14} aria-hidden="true" />
                      <span>{t('keyboardRemapper.tabSingleKeys', 'Single Keys')}</span>
                      <span className="remap-tab-count">{currentKeyRules.length}</span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === 'shortcut'}
                      className={`remap-segmented__btn ${activeTab === 'shortcut' ? 'is-active' : ''}`}
                      onClick={() => setActiveTab('shortcut')}
                    >
                      <Command size={14} aria-hidden="true" />
                      <span>{t('keyboardRemapper.tabShortcuts', 'Shortcuts')}</span>
                      <span className="remap-tab-count">{currentShortcutRules.length}</span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === 'caps'}
                      className={`remap-segmented__btn ${activeTab === 'caps' ? 'is-active' : ''}`}
                      onClick={() => setActiveTab('caps')}
                    >
                      <Sparkles size={14} aria-hidden="true" />
                      <span>{t('keyboardRemapper.tabCapsLayer', 'CapsLock Layer')}</span>
                      <span className="remap-tab-count">{currentCapsRules.length}</span>
                    </button>
                  </div>
                </div>

                {activeTab === 'key' && hasCapsSingleKeyConflict && (
                  <div className="remap-notice" role="note">
                    <Info size={15} className="remap-notice__icon" aria-hidden="true" />
                    <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: '0.5rem', flex: 1 }}>
                      <span>
                        {t(
                          'keyboardRemapper.capsConflictHint',
                          'CapsLock Layer is currently enabled and takes precedence over direct CapsLock single-key remaps.',
                        )}
                      </span>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => patchCapsLayer({ enabled: false }, true)}
                      >
                        {t('keyboardRemapper.disableCapsLayerBtn', 'Disable CapsLock Layer')}
                      </Button>
                    </div>
                  </div>
                )}
              </Card>

              {/* CapsLock 引导层专属配置与一键预设面板 */}
              {activeTab === 'caps' && (
                <Card>
                  <div className="remap-caps-config-card">
                    <SettingRow
                      label={t('keyboardRemapper.capsLayerEnableLabel', 'Enable CapsLock Leader Layer')}
                      description={t(
                        'keyboardRemapper.capsLayerEnableDesc',
                        'Hold CapsLock + another key to trigger the rules below; turn off if you prefer remapping CapsLock directly as a single key',
                      )}
                    >
                      <Toggle
                        id="remap-caps-layer-toggle"
                        checked={settings.capsLayer.enabled}
                        onChange={(checked) => patchCapsLayer({ enabled: checked })}
                      />
                    </SettingRow>

                    <DisabledCascade disabled={!settings.capsLayer.enabled}>
                      <SettingRow
                        label={t('keyboardRemapper.tapActionLabel', 'Quick Tap CapsLock Action')}
                        description={t(
                          'keyboardRemapper.tapActionDesc',
                          'Action triggered when CapsLock is tapped and released alone',
                        )}
                      >
                        <div
                          className="remap-segmented"
                          role="group"
                          aria-label={t('keyboardRemapper.tapActionLabel', 'Quick Tap CapsLock Action')}
                        >
                          {(
                            [
                              { id: 'toggle_caps', label: t('keyboardRemapper.tapKeepCaps', 'Keep CapsLock') },
                              { id: 'esc', label: t('keyboardRemapper.tapEsc', 'Send Esc') },
                              { id: 'none', label: t('keyboardRemapper.tapDisable', 'Disable') },
                            ] as const
                          ).map((opt) => (
                            <button
                              key={opt.id}
                              type="button"
                              className={`remap-segmented__btn ${settings.capsLayer.tapAction === opt.id ? 'is-active' : ''}`}
                              onClick={() => patchCapsLayer({ tapAction: opt.id })}
                            >
                              {opt.label}
                            </button>
                          ))}
                        </div>
                      </SettingRow>

                      <SettingRow
                        label={t('keyboardRemapper.shiftCapsLabel', 'Shift + CapsLock Toggles Native Uppercase')}
                        description={t(
                          'keyboardRemapper.shiftCapsDesc',
                          'Always keep Shift + CapsLock as a fallback to toggle native CapsLock',
                        )}
                      >
                        <Toggle
                          id="remap-shift-caps-native"
                          checked={settings.capsLayer.shiftCapsTogglesNative}
                          onChange={(checked) => patchCapsLayer({ shiftCapsTogglesNative: checked })}
                        />
                      </SettingRow>

                      {!activeProfile && (
                        <>
                          <div className="remap-presets-grid">
                            {CAPS_PRESETS.map((preset) => {
                              const isBusy = applyingPreset === preset.id;
                              return (
                                <button
                                  key={preset.id}
                                  type="button"
                                  className="remap-preset-card"
                                  disabled={applyingPreset !== null}
                                  onClick={() => void handleApplyPreset(preset.id)}
                                >
                                  <div className="remap-preset-card__top">
                                    <span className="remap-preset-card__title">
                                      {/* eslint-disable-next-line @typescript-eslint/no-explicit-any */}
                                      {t(preset.labelKey as any, preset.fallbackLabel)}
                                    </span>
                                    <CodeBadge variant="primary">
                                      {isBusy ? (
                                        <Loader2 size={12} className="remap-spin" aria-hidden="true" />
                                      ) : (
                                        `Caps + ${preset.keysBadge}`
                                      )}
                                    </CodeBadge>
                                  </div>
                                  <span className="remap-preset-card__desc">
                                    {/* eslint-disable-next-line @typescript-eslint/no-explicit-any */}
                                    {t(preset.hintKey as any, preset.fallbackHint)}
                                  </span>
                                </button>
                              );
                            })}
                          </div>

                          <div className="remap-info-banner" role="note">
                            <Info size={15} className="remap-info-banner__icon" aria-hidden="true" />
                            <span>
                              {t('keyboardRemapper.shiftCapsInfoPrefix', 'Fallback tip: press')}{' '}
                              <CodeBadge>Shift + CapsLock</CodeBadge>{' '}
                              {t('keyboardRemapper.shiftCapsInfoSuffix', 'anytime to toggle uppercase lock natively.')}
                            </span>
                          </div>
                        </>
                      )}
                    </DisabledCascade>
                  </div>
                </Card>
              )}

              {/* 规则列表卡片 */}
              <Card className="remap-rules-card">
                {currentRules.length === 0 ? (
                  <div className="remap-empty-state">
                    <Keyboard size={26} aria-hidden="true" />
                    <div className="remap-empty-state__title">
                      {t('keyboardRemapper.noRulesTitle', 'No Mapping Rules Configured')}
                    </div>
                    <p className="remap-empty-state__desc">
                      {activeTab === 'key'
                        ? t(
                            'keyboardRemapper.noSingleKeyRulesDesc',
                            'Map any single key (such as Insert, F1, CapsLock, or RAlt) to another key, a shortcut, or a silent CLI/program launch.',
                          )
                        : activeTab === 'shortcut'
                          ? t(
                              'keyboardRemapper.noShortcutRulesDesc',
                              'Remap combinations like Ctrl+Q -> Ctrl+W, Win+Alt+V -> Win+Shift+V, or bind shortcuts to run scripts and tools without console flicker.',
                            )
                          : t(
                              'keyboardRemapper.noCapsRulesDesc',
                              'Click a preset card above (I/J/K/L, Vim H/J/K/L, or E/S/D/F) or add a custom Caps+Key binding.',
                            )}
                    </p>
                  </div>
                ) : (
                  <div className="remap-rules-list" role="list">
                    {currentRules.map((item) => (
                      <div
                        key={item.id}
                        role="listitem"
                        className={`remap-rule-row ${item.enabled ? '' : 'is-muted'}`}
                      >
                        <div className="remap-rule-row__keys">
                          <CodeBadge variant="primary">
                            {activeTab === 'caps' ? `Caps + ${item.trigger}` : item.trigger}
                          </CodeBadge>
                          {activeTab === 'key' && item.onlyWithoutModifiers && (
                            <Badge
                              variant="muted"
                              // eslint-disable-next-line @typescript-eslint/no-explicit-any
                              text={String(t('keyboardRemapper.badgeSoloOnly' as any, 'Solo Only'))}
                            />
                          )}
                          <ArrowRight size={14} className="remap-rule-row__arrow" aria-hidden="true" />
                          <Badge variant="muted" text={renderTargetBadgeText(item.targetType)} />
                          {item.targetType === 'program' ? (
                            <span className="remap-rule-row__program">
                              <CodeBadge>{item.program?.path || item.targetValue}</CodeBadge>
                              {item.program?.args && (
                                <CodeBadge variant="muted">{item.program.args}</CodeBadge>
                              )}
                              {item.program?.hideWindow !== false && (
                                <Badge
                                  variant="muted"
                                  text={t('keyboardRemapper.badgeSilent', 'Silent')}
                                />
                              )}
                            </span>
                          ) : item.targetType === 'builtin' ? (
                            <span className="remap-rule-row__program">
                              <CodeBadge>{resolveBuiltinCommandDisplay(item.targetValue)}</CodeBadge>
                              {item.commandParam && (
                                <CodeBadge variant="muted">
                                  {parseBuiltinCommandIndex(item.targetValue) === BUILTIN_CMD_APPLY_LAYOUT
                                    ? getLocalizedZoneLayoutNameById(
                                        item.commandParam,
                                        wmLayouts.find((l) => l.id === item.commandParam)?.name,
                                        t,
                                      )
                                    : item.commandParam}
                                </CodeBadge>
                              )}
                            </span>
                          ) : item.targetType === 'disabled' ? (
                            <CodeBadge variant="muted">
                              {t('keyboardRemapper.disabledTargetDisplay', 'Swallowed')}
                            </CodeBadge>
                          ) : (
                            <CodeBadge>{item.targetValue}</CodeBadge>
                          )}
                        </div>

                        <div className="remap-rule-row__label">{getLocalizedRemapRuleLabel(item, t)}</div>

                        <div className="remap-rule-row__actions">
                          <Toggle
                            id={`remap-rule-${item.id}`}
                            size="sm"
                            checked={item.enabled}
                            onChange={(checked) => handleToggleRule(item, checked)}
                          />
                          <Button
                            variant="ghost"
                            size="sm"
                            ariaLabel={t('common.edit', 'Edit')}
                            title={t('common.edit', 'Edit')}
                            onClick={() => openEditRule(item)}
                          >
                            <Pencil size={13} aria-hidden="true" />
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            ariaLabel={t('common.delete', 'Delete')}
                            title={t('common.delete', 'Delete')}
                            onClick={() => handleDeleteRule(item.id)}
                          >
                            <Trash2 size={13} aria-hidden="true" />
                          </Button>
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </Card>
            </div>
          </div>
        </SettingGroup>

        {/* ── 3. 全局透传快捷键白名单（解决后台工具全局热键冲突，如 SnowShot） ── */}
        <SettingGroup
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          title={String(t('keyboardRemapper.passthroughShortcutsTitle' as any, 'Global Passthrough Shortcuts'))}
          icon={<ShieldCheck size={16} aria-hidden="true" />}
        >
          <Card>
            <SettingRow
              // eslint-disable-next-line @typescript-eslint/no-explicit-any
              label={String(t('keyboardRemapper.passthroughShortcutsLabel' as any, 'Bypass Remapping for Specific Shortcuts'))}
              description={String(
                t(
                  // eslint-disable-next-line @typescript-eslint/no-explicit-any
                  'keyboardRemapper.passthroughShortcutsDesc' as any,
                  'Physical keys or combinations listed here always pass through untouched regardless of the active foreground app — ideal for background screenshot or utility hotkeys (e.g. SnowShot).',
                ),
              )}
              layout="vertical"
            >
              <div className="remap-passthrough-box">
                <div className="remap-passthrough-input-row">
                  <div className="remap-passthrough-recorder">
                    <HotkeyRecorder
                      id="remap-passthrough-shortcut-recorder"
                      value={passthroughDraft}
                      onChange={setPassthroughDraft}
                      // eslint-disable-next-line @typescript-eslint/no-explicit-any
                      placeholder={String(t('keyboardRemapper.passthroughPlaceholder' as any, 'Click and press key or shortcut (e.g. F1, Ctrl+Alt+A)'))}
                      allowSingleKey
                      allowDoubleTapModifier={false}
                      nativeCapture
                      allowSystemCombos
                    />
                  </div>
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={!passthroughDraft.trim() || saving}
                    onClick={() => handleAddPassthroughShortcut(passthroughDraft)}
                  >
                    <Plus size={14} aria-hidden="true" />
                    <span>{t('common.add', 'Add')}</span>
                  </Button>
                </div>

                <div className="remap-quick-pills">
                  {QUICK_PASSTHROUGH_SHORTCUTS.map((sc) => {
                    const alreadyAdded = settings.passthroughShortcuts.some(
                      (item) => item.toLowerCase() === sc.toLowerCase(),
                    );
                    return (
                      <button
                        key={sc}
                        type="button"
                        className={`remap-quick-pill ${alreadyAdded ? 'is-active' : ''}`}
                        disabled={alreadyAdded || saving}
                        onClick={() => handleAddPassthroughShortcut(sc)}
                      >
                        + {sc}
                      </button>
                    );
                  })}
                </div>

                {settings.passthroughShortcuts.length === 0 ? (
                  <p className="remap-passthrough-empty">
                    {/* eslint-disable-next-line @typescript-eslint/no-explicit-any */}
                    {String(t('keyboardRemapper.noPassthroughShortcuts' as any, 'No passthrough shortcuts configured'))}
                  </p>
                ) : (
                  <div className="remap-passthrough-chips" role="list">
                    {settings.passthroughShortcuts.map((shortcut) => (
                      <span key={shortcut} role="listitem" className="remap-passthrough-chip">
                        <CodeBadge>{shortcut}</CodeBadge>
                        <button
                          type="button"
                          className="remap-passthrough-chip__remove"
                          // eslint-disable-next-line @typescript-eslint/no-explicit-any
                          aria-label={String(t('keyboardRemapper.removePassthroughAria' as any, 'Remove {{shortcut}}', { shortcut }))}
                          onClick={() => handleRemovePassthroughShortcut(shortcut)}
                        >
                          <X size={12} aria-hidden="true" />
                        </button>
                      </span>
                    ))}
                  </div>
                )}
              </div>
            </SettingRow>
          </Card>
        </SettingGroup>

        {/* ── 4. 排除避让应用 ──────────────────────────────────────────────── */}
        <SettingGroup
          title={t('keyboardRemapper.excludedAppsTitle', 'Excluded Applications')}
          icon={<ShieldAlert size={16} aria-hidden="true" />}
        >
          <Card>
            <SettingRow
              label={t('keyboardRemapper.excludedAppsRowLabel', 'Bypass Keyboard Remapper in Specific Apps')}
              description={t(
                'keyboardRemapper.excludedAppsRowDesc',
                'Pass raw keystrokes directly through in full-screen games, remote desktops, or virtual machines',
              )}
              layout="vertical"
            >
              <HotkeyAppExclusionBar
                apps={settings.excludedApps}
                onChange={(nextApps) => void patchSettings({ excludedApps: nextApps })}
                emptyText={t('keyboardRemapper.noExcludedApps', 'No excluded processes configured')}
                pickerTitle={t(
                  'keyboardRemapper.pickExcludedTitle',
                  'Pick Application to Bypass Keyboard Remapper',
                )}
              />
            </SettingRow>
          </Card>
        </SettingGroup>
      </DisabledCascade>

      {/* ── 添加应用配置弹窗 ─────────────────────────────────────────────────── */}
      {addProfileOpen && (
        <Modal
          open
          title={t('keyboardRemapper.addAppModalTitle', 'Add Application Profile')}
          onClose={() => setAddProfileOpen(false)}
          footer={
            <>
              <Button variant="ghost" onClick={() => setAddProfileOpen(false)}>
                {t('common.cancel', 'Cancel')}
              </Button>
              <Button
                variant="primary"
                disabled={!profileProcDraft.trim()}
                onClick={handleConfirmAddProfile}
              >
                {t('common.add', 'Add')}
              </Button>
            </>
          }
        >
          <div className="remap-modal-stack">
            <RunningWindowPicker
              targetKind="process"
              selectedProcess={profileProcDraft}
              selectedClass=""
              fallbackPickedLabel={profileNameDraft}
              onPick={handleWindowPick}
            />
            <Field label={t('keyboardRemapper.profileNameLabel', 'Profile Name')}>
              <TextInput
                value={profileNameDraft}
                onChange={setProfileNameDraft}
                placeholder={t('keyboardRemapper.profileNamePlaceholder', 'e.g. VS Code / Chrome / Terminal')}
              />
            </Field>
            <Field label={t('keyboardRemapper.profileProcessLabel', 'Process Name')}>
              <TextInput
                value={profileProcDraft}
                onChange={setProfileProcDraft}
                placeholder={t('keyboardRemapper.profileProcessPlaceholder', 'e.g. code.exe')}
              />
            </Field>
          </div>
        </Modal>
      )}

      {/* ── 统一多态规则编辑弹窗 ─────────────────────────────────────────────── */}
      {ruleModalOpen && (
        <Modal
          open
          title={
            ruleDraft.id
              ? t('keyboardRemapper.editRuleModalTitle', 'Edit Mapping Rule')
              : t('keyboardRemapper.addRuleModalTitle', 'Add Mapping Rule')
          }
          onClose={() => setRuleModalOpen(false)}
          footer={
            <>
              <Button variant="ghost" onClick={() => setRuleModalOpen(false)}>
                {t('common.cancel', 'Cancel')}
              </Button>
              <Button variant="primary" onClick={handleSaveRule}>
                {t('common.save', 'Save')}
              </Button>
            </>
          }
        >
          <div className="remap-modal-stack">
            {/* 触发源输入（随页签多态适配） */}
            <Field
              label={
                activeTab === 'shortcut'
                  ? t('keyboardRemapper.triggerShortcutLabel', 'Trigger Shortcut (Mods + Key)')
                  : activeTab === 'caps'
                    ? t('keyboardRemapper.triggerCapsKeyLabel', 'Trigger Key (CapsLock + Key)')
                    : t('keyboardRemapper.triggerSingleKeyLabel', 'Trigger Key')
              }
            >
              {activeTab === 'shortcut' ? (
                <>
                  <HotkeyRecorder
                    id="remap-trigger-shortcut-recorder"
                    value={ruleDraft.trigger}
                    onChange={(v) => {
                      setRuleDraft((prev) => ({ ...prev, trigger: v }));
                      setRuleError('');
                    }}
                    placeholder={t('keyboardRemapper.recordShortcutPlaceholder', 'Click and press shortcut (e.g. Ctrl+Q)')}
                    allowSingleKey={false}
                    allowDoubleTapModifier={false}
                    nativeCapture
                    allowSystemCombos
                  />
                  <div className="remap-quick-pills">
                    {QUICK_SHORTCUT_TRIGGERS.map((sc) => (
                      <button
                        key={sc}
                        type="button"
                        className={`remap-quick-pill ${ruleDraft.trigger.toLowerCase() === sc.toLowerCase() ? 'is-active' : ''}`}
                        onClick={() => {
                          setRuleDraft((prev) => ({ ...prev, trigger: sc }));
                          setRuleError('');
                        }}
                      >
                        {sc}
                      </button>
                    ))}
                  </div>
                </>
              ) : (
                <>
                  <TextInput
                    value={ruleDraft.trigger}
                    onChange={(v) => {
                      setRuleDraft((prev) => ({ ...prev, trigger: v }));
                      setRuleError('');
                    }}
                    placeholder={
                      activeTab === 'caps'
                        ? t('keyboardRemapper.triggerCapsPlaceholder', 'e.g. I, J, K, L, Space, Backspace')
                        : t('keyboardRemapper.triggerKeyPlaceholder', 'e.g. CapsLock, Insert, F1, RAlt')
                    }
                  />
                  <div className="remap-quick-pills">
                    {(activeTab === 'caps' ? QUICK_CAPS_TRIGGERS : QUICK_SINGLE_TRIGGERS).map((k) => (
                      <button
                        key={k}
                        type="button"
                        className={`remap-quick-pill ${ruleDraft.trigger.toLowerCase() === k.toLowerCase() ? 'is-active' : ''}`}
                        onClick={() => {
                          setRuleDraft((prev) => ({ ...prev, trigger: k }));
                          setRuleError('');
                        }}
                      >
                        {k}
                      </button>
                    ))}
                  </div>
                </>
              )}
            </Field>

            {/* 多态输出动作类型分段器 */}
            <Field label={t('keyboardRemapper.targetTypeLabel', 'Action Type')}>
              <div
                className="remap-segmented"
                role="group"
                aria-label={t('keyboardRemapper.targetTypeLabel', 'Action Type')}
              >
                {(
                  [
                    { id: 'key', label: t('keyboardRemapper.typeKey', 'Key'), icon: Keyboard },
                    { id: 'combo', label: t('keyboardRemapper.typeCombo', 'Shortcut'), icon: Command },
                    { id: 'builtin', label: t('keyboardRemapper.typeBuiltin', 'Built-in'), icon: Zap },
                    { id: 'program', label: t('keyboardRemapper.typeProgram', 'Run App'), icon: Terminal },
                    { id: 'text', label: t('keyboardRemapper.typeText', 'Text'), icon: Type },
                    { id: 'disabled', label: t('keyboardRemapper.typeDisabled', 'Disabled'), icon: Ban },
                  ] as const
                ).map((opt) => {
                  const IconComp = opt.icon;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      className={`remap-segmented__btn ${ruleDraft.targetType === opt.id ? 'is-active' : ''}`}
                      onClick={() => {
                        setRuleDraft((prev) => {
                          if (opt.id === 'builtin' && parseBuiltinCommandIndex(prev.targetValue) === null) {
                            return {
                              ...prev,
                              targetType: opt.id,
                              targetValue: String(BUILTIN_CMD_MINIMIZE_WINDOW),
                              commandParam: '',
                            };
                          }
                          return { ...prev, targetType: opt.id };
                        });
                        setRuleError('');
                      }}
                    >
                      <IconComp size={13} aria-hidden="true" />
                      <span>{opt.label}</span>
                    </button>
                  );
                })}
              </div>
            </Field>

            {/* 多态目标字段区 */}
            {ruleDraft.targetType === 'key' && (
              <Field label={t('keyboardRemapper.targetKeyLabel', 'Target Key')}>
                <TextInput
                  value={ruleDraft.targetValue}
                  onChange={(v) => {
                    setRuleDraft((prev) => ({ ...prev, targetValue: v }));
                    setRuleError('');
                  }}
                  placeholder={t('keyboardRemapper.targetKeyPlaceholder', 'e.g. Esc, Delete, Up, F2')}
                />
                <div className="remap-quick-pills">
                  {QUICK_TARGET_KEYS.map((k) => (
                    <button
                      key={k}
                      type="button"
                      className={`remap-quick-pill ${ruleDraft.targetValue.toLowerCase() === k.toLowerCase() ? 'is-active' : ''}`}
                      onClick={() => {
                        setRuleDraft((prev) => ({ ...prev, targetValue: k }));
                        setRuleError('');
                      }}
                    >
                      {k}
                    </button>
                  ))}
                </div>
                {activeTab === 'key' && (
                  <div className="remap-solo-option-box">
                    <label className="remap-program-toggle-item" htmlFor="remap-only-without-modifiers">
                      <Toggle
                        id="remap-only-without-modifiers"
                        size="sm"
                        checked={ruleDraft.onlyWithoutModifiers}
                        onChange={(checked) =>
                          setRuleDraft((prev) => ({ ...prev, onlyWithoutModifiers: checked }))
                        }
                      />
                      <span>
                        {/* eslint-disable-next-line @typescript-eslint/no-explicit-any */}
                        {String(t('keyboardRemapper.onlyWithoutModifiersLabel' as any, 'Only trigger without modifiers (pass combos through)'))}
                      </span>
                    </label>
                    <p className="remap-solo-option-desc">
                      {/* eslint-disable-next-line @typescript-eslint/no-explicit-any */}
                      {String(t('keyboardRemapper.onlyWithoutModifiersDesc' as any, 'When enabled, combinations like Ctrl/Alt/Shift + this key pass through untouched to avoid conflicting with external global hotkeys.'))}
                    </p>
                  </div>
                )}
              </Field>
            )}

            {ruleDraft.targetType === 'combo' && (
              <Field label={t('keyboardRemapper.targetComboLabel', 'Target Shortcut')}>
                <HotkeyRecorder
                  id="remap-target-combo-recorder"
                  value={ruleDraft.targetValue}
                  onChange={(v) => {
                    setRuleDraft((prev) => ({ ...prev, targetValue: v }));
                    setRuleError('');
                  }}
                  placeholder={t('keyboardRemapper.targetComboPlaceholder', 'Click and press target shortcut (e.g. Ctrl+W)')}
                  allowSingleKey={false}
                  allowDoubleTapModifier={false}
                  nativeCapture
                  allowSystemCombos
                />
                <div className="remap-quick-pills">
                  {QUICK_TARGET_COMBOS.map((c) => (
                    <button
                      key={c}
                      type="button"
                      className={`remap-quick-pill ${ruleDraft.targetValue.toLowerCase() === c.toLowerCase() ? 'is-active' : ''}`}
                      onClick={() => {
                        setRuleDraft((prev) => ({ ...prev, targetValue: c }));
                        setRuleError('');
                      }}
                    >
                      {c}
                    </button>
                  ))}
                </div>
              </Field>
            )}

            {ruleDraft.targetType === 'builtin' && (
              <div className="remap-program-box">
                <Field label={t('keyboardRemapper.targetBuiltinLabel', 'Built-in Command')}>
                  <div className="remap-builtin-cat-bar" role="group" aria-label={t('keyboardRemapper.builtinCategoryAria', 'Command Categories')}>
                    <button
                      type="button"
                      className={`remap-quick-pill remap-quick-pill--sans ${builtinCategory === 'all' ? 'is-active' : ''}`}
                      onClick={() => setBuiltinCategory('all')}
                    >
                      {t('keyboardRemapper.builtinCategoryAll', 'All')}
                    </button>
                    {BUILTIN_COMMAND_GROUPS.map((grp) => (
                      <button
                        key={grp.category}
                        type="button"
                        className={`remap-quick-pill remap-quick-pill--sans ${builtinCategory === grp.category ? 'is-active' : ''}`}
                        onClick={() => setBuiltinCategory(grp.category)}
                      >
                        {/* eslint-disable-next-line @typescript-eslint/no-explicit-any */}
                        {t(grp.labelKey as any, grp.fallbackLabel)}
                      </button>
                    ))}
                  </div>
                  <Select
                    id="remap-target-builtin-select"
                    value={selectedBuiltinCmdIdx !== null ? String(selectedBuiltinCmdIdx) : ''}
                    placeholder={t('keyboardRemapper.targetBuiltinPlaceholder', 'Select a built-in command...')}
                    options={builtinSelectOptions}
                    onChange={(val: string) => {
                      const nextIdx = parseBuiltinCommandIndex(val);
                      let nextParam = '';
                      if (nextIdx === BUILTIN_CMD_APPLY_LAYOUT) {
                        nextParam = wmLayouts[0]?.id ?? '';
                      } else if (nextIdx === BUILTIN_CMD_LAUNCH_WORKSPACE) {
                        nextParam = wmWorkspaces[0]?.id ?? '';
                      }
                      setRuleDraft((prev) => ({
                        ...prev,
                        targetValue: val,
                        commandParam: nextParam,
                      }));
                      setRuleError('');
                    }}
                    placement="auto"
                    portal
                  />
                  <div className="remap-quick-pills">
                    {QUICK_REMAP_BUILTIN_COMMANDS.map((cmdIdx) => {
                      const val = String(cmdIdx);
                      return (
                        <button
                          key={cmdIdx}
                          type="button"
                          className={`remap-quick-pill remap-quick-pill--sans ${selectedBuiltinCmdIdx === cmdIdx ? 'is-active' : ''}`}
                          onClick={() => {
                            setRuleDraft((prev) => ({
                              ...prev,
                              targetValue: val,
                              commandParam: '',
                            }));
                            setRuleError('');
                          }}
                        >
                          {resolveBuiltinCommandDisplay(val)}
                        </button>
                      );
                    })}
                  </div>
                </Field>

                {selectedBuiltinCmdIdx === BUILTIN_CMD_APPLY_LAYOUT && (
                  <Field
                    label={t('gestureEditor.targetLayoutLabel', 'Target SnapZones Layout')}
                    hint={t('gestureEditor.targetLayoutHint', 'Immediately activates this layout on the active monitor when triggered')}
                  >
                    <Select
                      id="remap-builtin-layout-select"
                      value={ruleDraft.commandParam}
                      placeholder={t('gestureEditor.targetLayoutPlaceholder', 'Select a SnapZones layout to apply')}
                      options={wmLayouts.map((layout) => ({
                        value: layout.id,
                        label: getLocalizedZoneLayoutName(layout, t),
                      }))}
                      onChange={(layoutId: string) => {
                        setRuleDraft((prev) => ({ ...prev, commandParam: layoutId }));
                        setRuleError('');
                      }}
                      disabled={wmLayouts.length === 0}
                      placement="auto"
                      portal
                    />
                  </Field>
                )}

                {selectedBuiltinCmdIdx === BUILTIN_CMD_LAUNCH_WORKSPACE && (
                  <Field
                    label={t('gestureEditor.targetWorkspaceLabel', 'Target Desktop Workspace')}
                    hint={
                      wmWorkspaces.length > 0
                        ? t('gestureEditor.targetWorkspaceHint', 'Launches or repositions all apps saved in this workspace snapshot')
                        : t('gestureEditor.noWorkspaceAvailableHint', 'No workspaces yet. Capture one first in Window Manager -> Workspaces')
                    }
                  >
                    <Select
                      id="remap-builtin-workspace-select"
                      value={ruleDraft.commandParam}
                      placeholder={t('gestureEditor.targetWorkspacePlaceholder', 'Select a workspace to launch')}
                      options={wmWorkspaces.map((ws) => ({
                        value: ws.id,
                        label: `${ws.name} (${t('gestureEditor.workspaceAppCountSuffix', { count: ws.apps.length })})`,
                      }))}
                      onChange={(wsId: string) => {
                        setRuleDraft((prev) => ({ ...prev, commandParam: wsId }));
                        setRuleError('');
                      }}
                      disabled={wmWorkspaces.length === 0}
                      placement="auto"
                      portal
                    />
                  </Field>
                )}

                {isPlainEscWindowCmdDraft && (
                  <div className="remap-info-banner" role="note" style={{ marginTop: 0 }}>
                    <Info size={15} className="remap-info-banner__icon" aria-hidden="true" />
                    <span>
                      {t(
                        'keyboardRemapper.escMenuPriorityHint',
                        'Smart guard active: when a context menu is open or screenshot capture is active, pressing Esc closes the menu or cancels capture first instead of minimizing the window.',
                      )}
                    </span>
                  </div>
                )}
              </div>
            )}

            {ruleDraft.targetType === 'program' && (
              <div className="remap-program-box">
                <Field label={t('keyboardRemapper.programPathLabel', 'Program or Script Path')}>
                  <div className="remap-path-row">
                    <TextInput
                      value={ruleDraft.program.path}
                      onChange={(v) => {
                        setRuleDraft((prev) => ({
                          ...prev,
                          targetValue: v,
                          program: { ...prev.program, path: v },
                        }));
                        setRuleError('');
                      }}
                      placeholder={t('keyboardRemapper.programPathPlaceholder', 'e.g. C:\\Windows\\nircmd.exe')}
                    />
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={browsingProgram}
                      onClick={() => void handleBrowseProgram()}
                    >
                      {browsingProgram ? (
                        <Loader2 size={14} className="remap-spin" aria-hidden="true" />
                      ) : (
                        <FolderOpen size={14} aria-hidden="true" />
                      )}
                      <span>{t('keyboardRemapper.browseBtn', 'Browse')}</span>
                    </Button>
                  </div>
                </Field>

                <Field label={t('keyboardRemapper.programArgsLabel', 'Command-Line Arguments (Optional)')}>
                  <TextInput
                    value={ruleDraft.program.args}
                    onChange={(v) =>
                      setRuleDraft((prev) => ({
                        ...prev,
                        program: { ...prev.program, args: v },
                      }))
                    }
                    placeholder={t('keyboardRemapper.programArgsPlaceholder', 'e.g. changesysvolume -2500')}
                  />
                </Field>

                <Field label={t('keyboardRemapper.programWorkDirLabel', 'Working Directory (Optional)')}>
                  <TextInput
                    value={ruleDraft.program.workingDir}
                    onChange={(v) =>
                      setRuleDraft((prev) => ({
                        ...prev,
                        program: { ...prev.program, workingDir: v },
                      }))
                    }
                    placeholder={t('keyboardRemapper.programWorkDirPlaceholder', 'Leave blank to use default directory')}
                  />
                </Field>

                <div className="remap-program-toggles">
                  <label className="remap-program-toggle-item" htmlFor="remap-prog-hide-window">
                    <Toggle
                      id="remap-prog-hide-window"
                      size="sm"
                      checked={ruleDraft.program.hideWindow}
                      onChange={(checked) =>
                        setRuleDraft((prev) => ({
                          ...prev,
                          program: { ...prev.program, hideWindow: checked },
                        }))
                      }
                    />
                    <span>{t('keyboardRemapper.programHideWindowLabel', 'Run silently (no console flash)')}</span>
                  </label>

                  <label className="remap-program-toggle-item" htmlFor="remap-prog-run-admin">
                    <Toggle
                      id="remap-prog-run-admin"
                      size="sm"
                      checked={ruleDraft.program.runAsAdmin}
                      onChange={(checked) =>
                        setRuleDraft((prev) => ({
                          ...prev,
                          program: { ...prev.program, runAsAdmin: checked },
                        }))
                      }
                    />
                    <span>{t('keyboardRemapper.programRunAdminLabel', 'Run as administrator')}</span>
                  </label>
                </div>

                <div className="remap-program-test-row">
                  <span className="remap-program-test-hint">
                    {t(
                      'keyboardRemapper.programTestHint',
                      'Supports environment variables like %WINDIR% and %USERPROFILE%.',
                    )}
                  </span>
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={testingProgram || !ruleDraft.program.path.trim()}
                    onClick={() => void handleTestProgram()}
                  >
                    {testingProgram ? (
                      <Loader2 size={13} className="remap-spin" aria-hidden="true" />
                    ) : (
                      <Play size={13} aria-hidden="true" />
                    )}
                    <span>{t('keyboardRemapper.testLaunchBtn', 'Test Run')}</span>
                  </Button>
                </div>
              </div>
            )}

            {ruleDraft.targetType === 'text' && (
              <Field label={t('keyboardRemapper.targetTextLabel', 'Text to Type')}>
                <TextInput
                  value={ruleDraft.targetValue}
                  onChange={(v) => {
                    setRuleDraft((prev) => ({ ...prev, targetValue: v }));
                    setRuleError('');
                  }}
                  placeholder={t('keyboardRemapper.targetTextPlaceholder', 'Enter text snippet to type...')}
                />
              </Field>
            )}

            {ruleDraft.targetType === 'disabled' && (
              <div className="remap-info-banner" role="note">
                <Ban size={15} className="remap-info-banner__icon" aria-hidden="true" />
                <span>
                  {t(
                    'keyboardRemapper.disabledTargetHint',
                    'Pressing this trigger will be silently swallowed with no output.',
                  )}
                </span>
              </div>
            )}

            <Field label={t('keyboardRemapper.ruleLabelField', 'Optional Note')}>
              <TextInput
                value={ruleDraft.label}
                onChange={(v) => setRuleDraft((prev) => ({ ...prev, label: v }))}
                placeholder={t('keyboardRemapper.ruleLabelPlaceholder', 'e.g. Volume Down, Close Tab, Cursor Up')}
              />
            </Field>

            {ruleError && (
              <div className="remap-inline-error" role="alert">
                {ruleError}
              </div>
            )}
          </div>
        </Modal>
      )}
    </div>
  );
};
