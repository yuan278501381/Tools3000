/* ─────────────────────────────────────────────────────────────────────────────
 * CapturePage — 截图录屏设置页 (顶栏 4 页签分流 + SubSettingGroup 父子从属缩进架构)
 *
 * 从 C++ ConfigManager 加载截图/录屏设置，修改后实时 IPC 保存。
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, useCallback, type FC } from 'react';
import {
  Card,
  Toggle,
  SettingRow,
  SettingGroup,
  SubSettingGroup,
  Tabs,
  TextInput,
  Select,
  Button,
  Modal,
  CodeBadge,
  PageSkeleton,
  type TabItem,
} from '../components/UIKit';
import {
  consumePendingDeepNavigation,
  type CapturePageSubTab,
  type DeepNavigationPayload,
} from '../config/settingsSearchIndex';
import { bridgeRequest, useBridgeEvent } from '../hooks/useBridge';
import { localizeHotkeyConflictMessage } from '../utils/hotkeyConflictI18n';
import { useTranslation } from 'react-i18next';
import {
  AppWindow,
  Ban,
  Camera,
  Video,
  Palette,
  FolderOpen,
  Sparkles,
  ShieldCheck,
  Crop,
  Crosshair,
  Keyboard,
  Mic,
  MousePointerClick,
  Monitor,
  ScanText,
  VolumeX,
  Zap,
} from 'lucide-react';
import { HotkeyRecorder } from '../components/HotkeyRecorder';
import { HotkeyStatusBadge, type HotkeyEntry } from '../components/HotkeyStatusBadge';
import { HotkeyAppExclusionBar } from '../components/business/HotkeyAppExclusionBar';
import { resolveHotkeyLabel } from '../config/hotkeyCatalog';
import { toast } from 'sonner';
import { PinGroupSettingsCard } from '../components/PinGroupSettingsCard';
import { CaptureRegionManagerCard } from '../components/CaptureRegionManagerCard';
import { CaptureActionShortcutsRows } from '../components/business/CaptureActionShortcutsRows';
import {
  DEFAULT_CAPTURE_ACTION_SHORTCUTS,
  type CaptureActionShortcutKey,
  type CaptureActionShortcutValues,
} from '../config/captureShortcuts';
import './CapturePage.css';

interface CaptureSettings {
  format: string;
  quality: number;
  saveToFile: boolean;
  copyToClipboard: boolean;
  includeCursor?: boolean;
  showCrosshair: boolean;
  autoDetectWindow: boolean;
  showShortcutHints: boolean;
  shortcutHintOpacity?: number;
  autoBypassFullscreen?: boolean;
  // 截图流程音效（贴图/复制/保存/快速保存）
  feedbackSoundEnabled?: boolean;
  feedbackSoundPaste?: boolean;
  feedbackSoundCopy?: boolean;
  feedbackSoundSave?: boolean;
  feedbackSoundQuickSave?: boolean;
  beautyShellEnabled?: boolean;
  beautyShellStyle?: 'canvas' | 'macos_window';
  beautyShellMacTheme?: 'auto' | 'light' | 'dark';
  beautyShellTheme?: string;
  beautyShellPadding?: number;
  beautyShellRadius?: number;
  watermarkEnabled?: boolean;
  watermarkMode?: number;
  watermarkImagePath?: string;
  watermarkText?: string;
  watermarkAnchor?: number;
  watermarkScale?: number;
  watermarkOpacity?: number;
  watermarkPolicyForced?: boolean;
  shortcut?: string;
  saveDirectory?: string;
  regionHistoryLimit?: number;
  regionHistoryKey?: string;
  regionHistoryCount?: number;
  shortcutPin?: string;
  shortcutOcr?: string;
  shortcutTranslate?: string;
  shortcutQrCode?: string;
  shortcutScrollCapture?: string;
  pinDoubleClickAction?: 'edit' | 'fold' | 'close';
  pinMiddleClickAction?: 'reset_scale' | 'close' | 'fold';
  pinMiddleClickClose?: boolean;
  pinInteractionMode?: 'text_first' | 'drag_first';
  pinToolbarShowAnnotate?: boolean;
  pinToolbarShowOcr?: boolean;
  pinToolbarShowTranslate?: boolean;
  pinShowBorder?: boolean;
  pinBorderStyle?: 'soft_glow' | 'vivid_glow' | 'shadow_only';
  contextMenuPinImage?: boolean;
}

interface RecordingSettings {
  format: string;
  fps: number;
  bitrate: number;
  saveDirectory?: string;
  includeCursor: boolean;
  showClickEffects: boolean;
  showClickZoom?: boolean;
  includeKeycast?: boolean;
  captureSystemAudio: boolean;
  captureMicrophone: boolean;
  systemAudioDeviceId: string;
  microphoneDeviceId: string;
  systemAudioVolume: number;
  microphoneVolume: number;
  countdownSeconds: number;
  gifShowProgressBar?: boolean;
  gifLoopCount?: number;
  voiceEnhance?: boolean;
  hideIndicatorInCapture?: boolean;
  hideDesktopIcons?: boolean;
  hideTaskbar?: boolean;
  typingAutoZoom?: boolean;
  studioMode?: boolean;
  studioAutoZoom?: boolean;
  studioZoomMode?: number;
  studioZoomFactor?: number;
  studioZoomPacing?: number;
  studioZoomSensitivity?: number;
  studioFocusSpotlightDim?: number;
  studioLockCameraHold?: boolean;
  studioMotionBlur?: boolean;
  studioSmoothCursor?: boolean;
  studioCursorScale?: number;
  studioClickStyle?: number;
  studioAutoFrame?: boolean;
  studioTheme?: string;
  studioAutoCaptions?: boolean;
  studioExportFormat?: number;
  studioExportResolution?: number;
  studioExportAutoClose?: boolean;
  studioWatermarkEnabled?: boolean;
  studioWatermarkMode?: number;
  studioWatermarkImagePath?: string;
  studioWatermarkText?: string;
  studioWatermarkAnchor?: number;
  studioWatermarkScale?: number;
  studioWatermarkOpacity?: number;
  studioWatermarkPolicyForced?: boolean;
}

interface AudioDeviceInfo {
  id: string;
  name: string;
  systemAudio: boolean;
  defaultDevice: boolean;
}

interface RecordingCapabilities { audioDevices: AudioDeviceInfo[] }

interface OperationResult {
  success: boolean;
  error?: string;
  shortcut?: string;
  conflictType?: string;
  conflictWith?: string;
}

const VALID_CAPTURE_TABS: ReadonlySet<string> = new Set<CapturePageSubTab>([
  'screenshot',
  'pin_region',
  'recording',
  'studio',
]);

function resolveCaptureTab(raw?: string): CapturePageSubTab | null {
  return raw && VALID_CAPTURE_TABS.has(raw) ? (raw as CapturePageSubTab) : null;
}

const LEGACY_BEAUTY_THEME_MAP: Record<string, string> = {
  studio_slate: 'aurora_purple',
  paper_chalk: 'sunrise_coral',
  silk_mist: 'emerald_sea',
  midnight_graphite: 'obsidian_dark',
  pure_minimal: 'minimal_light',
};

function normalizeBeautyShellTheme(raw?: string): string {
  if (!raw) return 'sunrise_coral';
  return LEGACY_BEAUTY_THEME_MAP[raw] ?? raw;
}

const BEAUTY_SHELL_PADDING_PRESETS = [-1, 12, 20, 32, 48, 64] as const;
const BEAUTY_SHELL_RADIUS_PRESETS = [0, 8, 10, 12, 16, 24, 32] as const;
const RECORDING_BITRATE_PRESETS = [4, 8, 16, 32] as const;
const WATERMARK_SCALE_PRESETS = [0.6, 0.8, 1.0, 1.25, 1.5, 2.0] as const;
const WATERMARK_OPACITY_PRESETS = [0.08, 0.12, 0.16, 0.25, 0.4, 0.65, 0.85, 1.0] as const;

export const CapturePage: FC = () => {
  const { t } = useTranslation();
  const [activeTab, setActiveTab] = useState<CapturePageSubTab>(
    () => resolveCaptureTab(consumePendingDeepNavigation('capture')?.tabId) ?? 'screenshot',
  );
  const [capture, setCapture] = useState<CaptureSettings>({
    format: 'png', quality: 90, saveToFile: true, copyToClipboard: true,
    includeCursor: false,
    showCrosshair: false, autoDetectWindow: true, showShortcutHints: true,
    shortcutHintOpacity: 0.46,
    feedbackSoundEnabled: false, feedbackSoundPaste: true, feedbackSoundCopy: true,
    feedbackSoundSave: true, feedbackSoundQuickSave: true,
    autoBypassFullscreen: true,
    beautyShellEnabled: false, beautyShellStyle: 'canvas', beautyShellMacTheme: 'auto',
    beautyShellTheme: 'sunrise_coral', beautyShellPadding: -1, beautyShellRadius: 12,
    watermarkEnabled: false, watermarkMode: 2, watermarkImagePath: '',
    watermarkText: '{user} · {host} · {date} {time}',
    watermarkAnchor: 3, watermarkScale: 1.0, watermarkOpacity: 0.16,
    watermarkPolicyForced: false,
    regionHistoryLimit: 10, regionHistoryKey: 'R', regionHistoryCount: 0,
    ...DEFAULT_CAPTURE_ACTION_SHORTCUTS,
    pinDoubleClickAction: 'edit',
    pinMiddleClickAction: 'reset_scale',
    pinMiddleClickClose: false,
    pinInteractionMode: 'text_first',
    pinToolbarShowAnnotate: true,
    pinToolbarShowOcr: true,
    pinToolbarShowTranslate: true,
    pinShowBorder: true,
    pinBorderStyle: 'soft_glow',
    contextMenuPinImage: false,
  });
  const [recording, setRecording] = useState<RecordingSettings>({
    format: 'mp4_h264', fps: 30, bitrate: 8, includeCursor: true, showClickEffects: false,
    showClickZoom: true, includeKeycast: true,
    captureSystemAudio: true, captureMicrophone: false,
    systemAudioDeviceId: '', microphoneDeviceId: '',
    systemAudioVolume: 100, microphoneVolume: 100,
    countdownSeconds: 3,
    gifShowProgressBar: false,
    gifLoopCount: 0,
    voiceEnhance: true, hideIndicatorInCapture: true,
    hideDesktopIcons: false, hideTaskbar: false, typingAutoZoom: false,
    studioMode: true, studioAutoZoom: true, studioZoomMode: 1, studioZoomFactor: 1.32,
    studioZoomPacing: 0.32, studioZoomSensitivity: 0.32, studioFocusSpotlightDim: 0.18,
    studioLockCameraHold: true,
    studioMotionBlur: false,
    studioSmoothCursor: true, studioCursorScale: 1.35, studioClickStyle: 0,
    studioAutoFrame: true, studioTheme: 'mesh_champagne_gold', studioAutoCaptions: false,
    studioExportFormat: 0, studioExportResolution: 3, studioExportAutoClose: false,
    studioWatermarkEnabled: false, studioWatermarkMode: 0, studioWatermarkImagePath: '',
    studioWatermarkText: '{user} · {date} {time}', studioWatermarkAnchor: 3,
    studioWatermarkScale: 1.0, studioWatermarkOpacity: 0.88, studioWatermarkPolicyForced: false,
  });
  const [audioDevices, setAudioDevices] = useState<AudioDeviceInfo[]>([]);
  const [loading, setLoading] = useState(true);
  const [hotkeys, setHotkeys] = useState<HotkeyEntry[]>([]);
  const [screenshotHotkey, setScreenshotHotkey] = useState('F1');
  const [repeatCaptureHotkey, setRepeatCaptureHotkey] = useState('Shift+F1');
  const [pinPasteHotkey, setPinPasteHotkey] = useState('F3');
  const [pinHideAllHotkey, setPinHideAllHotkey] = useState('Ctrl+Alt+Shift+H');
  const [pinToggleHotkey, setPinToggleHotkey] = useState('Ctrl+Alt+Shift+X');
  const [pinArrangeHotkey, setPinArrangeHotkey] = useState('Ctrl+Alt+Shift+G');
  const [recordHotkey, setRecordHotkey] = useState('Ctrl+Shift+R');
  const [quickFullscreenRecordHotkey, setQuickFullscreenRecordHotkey] = useState('');
  const [recordPauseHotkey, setRecordPauseHotkey] = useState('Ctrl+Shift+P');
  const [recordSnapshotHotkey, setRecordSnapshotHotkey] = useState('Ctrl+Shift+S');
  const [editingExclusionHotkey, setEditingExclusionHotkey] = useState<HotkeyEntry | null>(null);
  const [liveTextOnPin, setLiveTextOnPin] = useState(true);

  useEffect(() => {
    const onDeepNavigate = (e: Event) => {
      const detail = (e as CustomEvent<DeepNavigationPayload>).detail;
      if (detail?.navId === 'capture' && detail.tabId) {
        consumePendingDeepNavigation('capture');
        const nextTab = resolveCaptureTab(detail.tabId);
        if (nextTab) {
          setActiveTab(nextTab);
        }
      }
    };
    window.addEventListener('tools3000:navigate-deep', onDeepNavigate);
    return () => window.removeEventListener('tools3000:navigate-deep', onDeepNavigate);
  }, []);

  const getHotkey = (name: string) => hotkeys.find(h => h.name === name);

  const syncSettingsSilently = useCallback(() => {
    Promise.all([
      bridgeRequest<CaptureSettings>('capture.getSettings'),
      bridgeRequest<RecordingSettings>('recording.getSettings'),
      bridgeRequest<{ liveTextOnPin?: boolean }>('ocr.getSettings').catch(() => ({ liveTextOnPin: undefined })),
    ]).then(([capData, recData, ocrData]) => {
      setCapture(prev => ({
        ...prev,
        ...capData,
        beautyShellTheme: normalizeBeautyShellTheme(capData.beautyShellTheme ?? prev.beautyShellTheme),
      }));
      setRecording(prev => ({ ...prev, ...recData }));
      if (typeof ocrData?.liveTextOnPin === 'boolean') {
        setLiveTextOnPin(ocrData.liveTextOnPin);
      }
    }).catch(() => { /* silent background sync */ });
  }, []);

  useEffect(() => {
    Promise.all([
      bridgeRequest<CaptureSettings>('capture.getSettings'),
      bridgeRequest<RecordingSettings>('recording.getSettings'),
      bridgeRequest<HotkeyEntry[]>('hotkey.getAll'),
      bridgeRequest<RecordingCapabilities>('recording.getCapabilities')
        .catch(() => ({ audioDevices: [] })),
      bridgeRequest<{ liveTextOnPin?: boolean }>('ocr.getSettings')
        .catch(() => ({ liveTextOnPin: true })),
    ]).then(([capData, recData, hotkeyData, capabilities, ocrData]) => {
      setCapture(prev => ({
        ...prev,
        ...capData,
        beautyShellTheme: normalizeBeautyShellTheme(capData.beautyShellTheme ?? prev.beautyShellTheme),
      }));
      setRecording(prev => ({ ...prev, ...recData }));
      if (typeof ocrData?.liveTextOnPin === 'boolean') {
        setLiveTextOnPin(ocrData.liveTextOnPin);
      }
      const hkList = Array.isArray(hotkeyData) ? hotkeyData : [];
      setHotkeys(hkList);
      setScreenshotHotkey(hkList.find(item => item.name === 'Screenshot')?.shortcut ?? 'F1');
      setRepeatCaptureHotkey(hkList.find(item => item.name === 'Repeat Last Capture')?.shortcut ?? 'Shift+F1');
      setPinPasteHotkey(hkList.find(item => item.name === 'Pin Paste')?.shortcut ?? 'F3');
      setPinHideAllHotkey(hkList.find(item => item.name === 'Pin Hide All')?.shortcut ?? 'Ctrl+Alt+Shift+H');
      setPinToggleHotkey(hkList.find(item => item.name === 'Pin Toggle')?.shortcut ?? 'Ctrl+Alt+Shift+X');
      setPinArrangeHotkey(hkList.find(item => item.name === 'Pin Arrange')?.shortcut ?? 'Ctrl+Alt+Shift+G');
      setRecordHotkey(hkList.find(item => item.name === 'Record')?.shortcut ?? 'Ctrl+Shift+R');
      setQuickFullscreenRecordHotkey(hkList.find(item => item.name === 'Quick Fullscreen Record')?.shortcut ?? '');
      setRecordPauseHotkey(hkList.find(item => item.name === 'Record Pause')?.shortcut ?? 'Ctrl+Shift+P');
      setRecordSnapshotHotkey(hkList.find(item => item.name === 'Record Snapshot')?.shortcut ?? 'Ctrl+Shift+S');
      setAudioDevices(capabilities.audioDevices || []);
    }).catch((error) => {
      console.error(error);
      toast.error(t('capture.loadFailed'));
    }).finally(() => setLoading(false));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const onFocus = () => syncSettingsSilently();
    const onVisibility = () => {
      if (document.visibilityState === 'visible') {
        syncSettingsSilently();
      }
    };
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [syncSettingsSilently]);

  const updateLiveTextOnPin = useCallback((enabled: boolean) => {
    setLiveTextOnPin(enabled);
    bridgeRequest<OperationResult>('ocr.updateSettings', { liveTextOnPin: enabled })
      .then(result => { if (!result.success) throw new Error(result.error || 'update failed'); })
      .catch(async (error) => {
        toast.error(t('capture.saveFailed'), { description: String(error) });
        try {
          const latest = await bridgeRequest<{ liveTextOnPin?: boolean }>('ocr.getSettings');
          if (typeof latest?.liveTextOnPin === 'boolean') {
            setLiveTextOnPin(latest.liveTextOnPin);
          }
        } catch { /* keep usable */ }
      });
  }, [t]);

  const updateCapture = useCallback((key: keyof CaptureSettings, value: unknown) => {
    setCapture(prev => ({ ...prev, [key]: value }));
    bridgeRequest<OperationResult>('capture.updateSettings', { [key]: value })
      .then(result => { if (!result.success) throw new Error(result.error || 'update failed'); })
      .catch(async (error) => {
        toast.error(t('capture.saveFailed'), { description: String(error) });
        try {
          const latest = await bridgeRequest<CaptureSettings>('capture.getSettings');
          setCapture({
            ...latest,
            beautyShellTheme: normalizeBeautyShellTheme(latest.beautyShellTheme),
          });
        } catch { /* keep usable */ }
      });
  }, [t]);

  useBridgeEvent('capture:shortcutsChanged', (rawData) => {
    const payload = rawData && typeof rawData === 'object' ? (rawData as Partial<CaptureSettings>) : null;
    if (!payload) return;
    setCapture((prev) => ({
      ...prev,
      ...(typeof payload.shortcutPin === 'string' ? { shortcutPin: payload.shortcutPin } : {}),
      ...(typeof payload.shortcutOcr === 'string' ? { shortcutOcr: payload.shortcutOcr } : {}),
      ...(typeof payload.shortcutTranslate === 'string' ? { shortcutTranslate: payload.shortcutTranslate } : {}),
      ...(typeof payload.shortcutQrCode === 'string' ? { shortcutQrCode: payload.shortcutQrCode } : {}),
      ...(typeof payload.shortcutScrollCapture === 'string'
        ? { shortcutScrollCapture: payload.shortcutScrollCapture }
        : {}),
      ...(typeof payload.regionHistoryKey === 'string' ? { regionHistoryKey: payload.regionHistoryKey } : {}),
    }));
  });

  const captureActionShortcutValues: CaptureActionShortcutValues = {
    shortcutPin: capture.shortcutPin ?? DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutPin,
    shortcutOcr: capture.shortcutOcr ?? DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutOcr,
    shortcutTranslate: capture.shortcutTranslate ?? DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutTranslate,
    shortcutQrCode: capture.shortcutQrCode ?? DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutQrCode,
    shortcutScrollCapture: capture.shortcutScrollCapture ?? DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutScrollCapture,
  };

  const updateCaptureActionShortcut = useCallback(
    (key: CaptureActionShortcutKey, value: string) => {
      updateCapture(key, value);
    },
    [updateCapture],
  );

  const resetCaptureActionShortcuts = useCallback(() => {
    setCapture((prev) => ({ ...prev, ...DEFAULT_CAPTURE_ACTION_SHORTCUTS }));
    bridgeRequest<OperationResult>('capture.updateSettings', { ...DEFAULT_CAPTURE_ACTION_SHORTCUTS })
      .then((result) => {
        if (!result.success) throw new Error(result.error || 'update failed');
        toast.success(t('capture.resetActionShortcutsDone', 'In-capture shortcuts restored to defaults'));
      })
      .catch(async (error) => {
        toast.error(t('capture.saveFailed'), { description: String(error) });
        try {
          const latest = await bridgeRequest<CaptureSettings>('capture.getSettings');
          setCapture((prev) => ({
            ...prev,
            ...latest,
            beautyShellTheme: normalizeBeautyShellTheme(latest.beautyShellTheme),
          }));
        } catch { /* keep usable */ }
      });
  }, [t]);

  const updateRecording = useCallback((key: keyof RecordingSettings, value: unknown) => {
    setRecording(prev => ({ ...prev, [key]: value }));
    bridgeRequest<OperationResult>('recording.updateSettings', { [key]: value })
      .then(result => { if (!result.success) throw new Error(result.error || 'update failed'); })
      .catch(async (error) => {
        toast.error(t('capture.saveFailed'), { description: String(error) });
        try { setRecording(await bridgeRequest<RecordingSettings>('recording.getSettings')); } catch { /* keep usable */ }
      });
  }, [t]);

  const updateRecordingPatch = useCallback((patch: Partial<RecordingSettings>) => {
    setRecording(prev => ({ ...prev, ...patch }));
    bridgeRequest<OperationResult>('recording.updateSettings', patch)
      .then(result => { if (!result.success) throw new Error(result.error || 'update failed'); })
      .catch(async (error) => {
        toast.error(t('capture.saveFailed'), { description: String(error) });
        try { setRecording(await bridgeRequest<RecordingSettings>('recording.getSettings')); } catch { /* keep usable */ }
      });
  }, [t]);

  const syncHotkeysFromBackend = useCallback(async () => {
    try {
      const refreshed = await bridgeRequest<HotkeyEntry[]>('hotkey.getAll', undefined, { silent: true });
      if (!Array.isArray(refreshed)) return;
      setHotkeys(refreshed);
      const findKey = (targetName: string, fallback: string) => {
        const hit = refreshed.find(item => item.name === targetName);
        return hit ? hit.shortcut : fallback;
      };
      setScreenshotHotkey(findKey('Screenshot', 'F1'));
      setRepeatCaptureHotkey(findKey('Repeat Last Capture', 'Shift+F1'));
      setPinPasteHotkey(findKey('Pin Paste', 'F3'));
      setPinHideAllHotkey(findKey('Pin Hide All', 'Ctrl+Alt+Shift+H'));
      setPinToggleHotkey(findKey('Pin Toggle', 'Ctrl+Alt+Shift+X'));
      setPinArrangeHotkey(findKey('Pin Arrange', 'Ctrl+Alt+Shift+G'));
      setRecordHotkey(findKey('Record', 'Ctrl+Shift+R'));
      setQuickFullscreenRecordHotkey(findKey('Quick Fullscreen Record', ''));
      setRecordPauseHotkey(findKey('Record Pause', 'Ctrl+Shift+P'));
      setRecordSnapshotHotkey(findKey('Record Snapshot', 'Ctrl+Shift+S'));
      setEditingExclusionHotkey(prev => (prev ? refreshed.find(item => item.name === prev.name) ?? null : null));
    } catch {
      /* silent background sync */
    }
  }, []);

  useBridgeEvent('hotkeys:changed', () => {
    void syncHotkeysFromBackend();
  });

  const rebindHotkey = async (
    name:
      | 'Screenshot'
      | 'Repeat Last Capture'
      | 'Pin Paste'
      | 'Pin Hide All'
      | 'Pin Toggle'
      | 'Pin Arrange'
      | 'Record'
      | 'Quick Fullscreen Record'
      | 'Record Pause'
      | 'Record Snapshot',
    value: string,
  ) => {
    try {
      const result = await bridgeRequest<OperationResult & { conflictType?: string; conflictWith?: string }>('hotkey.rebind', { name, hotkey: value });
      if (!result.success) {
        const msg = localizeHotkeyConflictMessage(result.conflictWith || result.error, t, result.conflictType);
        throw new Error(msg || t('hotkey.bindFailed'));
      }
      if (name === 'Screenshot') setScreenshotHotkey(result.shortcut ?? value);
      else if (name === 'Repeat Last Capture') setRepeatCaptureHotkey(result.shortcut ?? value);
      else if (name === 'Pin Paste') setPinPasteHotkey(result.shortcut ?? value);
      else if (name === 'Pin Hide All') setPinHideAllHotkey(result.shortcut ?? value);
      else if (name === 'Pin Toggle') setPinToggleHotkey(result.shortcut ?? value);
      else if (name === 'Pin Arrange') setPinArrangeHotkey(result.shortcut ?? value);
      else if (name === 'Record') setRecordHotkey(result.shortcut ?? value);
      else if (name === 'Quick Fullscreen Record') setQuickFullscreenRecordHotkey(result.shortcut ?? value);
      else if (name === 'Record Pause') setRecordPauseHotkey(result.shortcut ?? value);
      else setRecordSnapshotHotkey(result.shortcut ?? value);

      // 同步刷新全局热键状态以更新冲突徽章
      await syncHotkeysFromBackend();
    } catch (error) {
      toast.error(t('hotkey.bindFailed'), { description: String(error) });
      await syncHotkeysFromBackend();
    }
  };

  const handleSavePerHotkeyExclusions = async (hotkeyName: string, nextApps: string[]) => {
    try {
      const res = await bridgeRequest<OperationResult>('hotkey.setHotkeyExclusions', {
        name: hotkeyName,
        apps: nextApps,
      });
      if (!res?.success) {
        throw new Error(res?.error || t('hotkeyExclusion.saveFailed', 'Failed to save excluded apps'));
      }
      await syncHotkeysFromBackend();
    } catch (error) {
      toast.error(t('hotkeyExclusion.saveFailed', 'Failed to save excluded apps'), {
        description: String(error),
      });
      await syncHotkeysFromBackend();
    }
  };

  const renderExclusionButton = (hotkeyName: string) => {
    const entry = getHotkey(hotkeyName);
    if (!entry) return null;
    const count = entry.excludedApps?.length ?? 0;
    return (
      <button
        type="button"
        className={`capture-page__exclude-btn ${count > 0 ? 'has-apps' : ''}`}
        onClick={() => setEditingExclusionHotkey(entry)}
        title={
          count > 0
            ? t('hotkeyExclusion.badgeTooltip', 'Disabled in: {{apps}}', {
                apps: entry.excludedApps!.join(', '),
              })
            : t('hotkeyExclusion.configurePerHotkeyTip', 'Exclude apps (avoid conflicts)')
        }
        aria-label={t('hotkeyExclusion.configurePerHotkeyTip', 'Exclude apps (avoid conflicts)')}
      >
        <Ban size={13} aria-hidden="true" />
        {count > 0 && (
          <span>
            {t('hotkeyExclusion.excludedCountBadge', 'Excluded {{count}}', { count })}
          </span>
        )}
      </button>
    );
  };

  const handleBrowseDir = async () => {
    try {
      const dir = await bridgeRequest<string | null>('capture.browseDirectory');
      if (dir) updateCapture('saveDirectory', dir);
    } catch (error) {
      toast.error(t('capture.browseFailed'), { description: String(error) });
    }
  };

  const handleBrowseRecordingDir = async () => {
    try {
      const dir = await bridgeRequest<string | null>('capture.browseDirectory');
      if (dir) updateRecording('saveDirectory', dir);
    } catch (error) {
      toast.error(t('capture.browseFailed'), { description: String(error) });
    }
  };

  const handleOpenSaveFolder = async (dirPath: string | undefined, kind: 'capture' | 'recording') => {
    try {
      const res = await bridgeRequest<{ success?: boolean; error?: string }>('capture.openSaveDirectory', {
        path: dirPath?.trim() || '',
        kind,
      });
      if (!res?.success) {
        throw new Error(res?.error || t('capture.openFolderFailed'));
      }
    } catch (error) {
      toast.error(t('capture.openFolderFailed'), { description: String(error) });
    }
  };

  const handleTryCapture = async () => {
    try {
      const result = await bridgeRequest<OperationResult>('capture.triggerScreenshot');
      if (!result.success) throw new Error(result.error || t('capture.startFailed'));
    } catch (error) {
      toast.error(t('capture.startFailed'), { description: String(error) });
    }
  };

  const handleStartRecordingOverlay = async (mode: 'region' | 'window' | 'fullscreen') => {
    try {
      const result = await bridgeRequest<OperationResult>('recording.startOverlay', { mode });
      if (!result.success) {
        if (result.error === 'recording_already_active') {
          toast.info(t('recording.alreadyActiveHint', 'A screen recording is already in progress. Stop it first before starting a new one.'));
          return;
        }
        throw new Error(result.error || t('recording.startFailed', 'Failed to start screen recording'));
      }
    } catch (error) {
      toast.error(t('recording.startFailed', 'Failed to start screen recording'), { description: String(error) });
    }
  };

  const handlePickWatermarkImage = async () => {
    try {
      const res = await bridgeRequest<{ success?: boolean; path?: string; cancelled?: boolean; error?: string }>(
        'capture.pickWatermarkImage',
      );
      if (res?.cancelled) return;
      if (!res?.success || !res.path) {
        throw new Error(res?.error || t('capture.browseFailed'));
      }
      updateCapture('watermarkImagePath', res.path);
    } catch (error) {
      toast.error(t('capture.browseFailed'), { description: String(error) });
    }
  };

  const handleWatermarkModeChange = (rawMode: string) => {
    const nextMode = parseInt(rawMode, 10);
    const curOpacity = capture.watermarkOpacity ?? 0.16;
    let nextOpacity = curOpacity;
    if (nextMode === 2 && curOpacity > 0.40) {
      nextOpacity = 0.16;
    } else if (nextMode !== 2 && curOpacity < 0.30) {
      nextOpacity = 0.85;
    }
    setCapture(prev => ({ ...prev, watermarkMode: nextMode, watermarkOpacity: nextOpacity }));
    void bridgeRequest<OperationResult>('capture.updateSettings', {
      watermarkMode: nextMode,
      watermarkOpacity: nextOpacity,
    }).catch(() => { /* synced via focus fallback */ });
  };

  const appendWatermarkToken = (current: string, token: string): string => {
    const cur = current.trimEnd();
    if (token === '\\n') {
      return cur.length > 0 ? `${cur}\\n` : '\\n';
    }
    if (cur.length === 0) return token;
    if (cur.endsWith('\\n') || cur.endsWith('\n')) {
      return `${cur}${token}`;
    }
    if (cur.endsWith('{date}') && token === '{time}') {
      return `${cur} ${token}`;
    }
    return `${cur} · ${token}`;
  };

  const handleInsertWatermarkToken = (token: string) => {
    updateCapture('watermarkText', appendWatermarkToken(capture.watermarkText ?? '', token));
  };

  const handleApplyDualLineWatermarkPreset = () => {
    updateCapture('watermarkText', '{user}\\n{date} {time}');
  };

  const handlePickStudioWatermarkImage = async () => {
    try {
      const res = await bridgeRequest<{ success?: boolean; path?: string; cancelled?: boolean; error?: string }>(
        'capture.pickWatermarkImage',
      );
      if (res?.cancelled) return;
      if (!res?.success || !res.path) {
        throw new Error(res?.error || t('capture.browseFailed'));
      }
      updateRecording('studioWatermarkImagePath', res.path);
    } catch (error) {
      toast.error(t('capture.browseFailed'), { description: String(error) });
    }
  };

  const handleStudioWatermarkModeChange = (rawMode: string) => {
    const nextMode = parseInt(rawMode, 10);
    const curOpacity = recording.studioWatermarkOpacity ?? 0.88;
    let nextOpacity = curOpacity;
    if (nextMode === 2 && curOpacity > 0.40) {
      nextOpacity = 0.16;
    } else if (nextMode !== 2 && curOpacity < 0.30) {
      nextOpacity = 0.88;
    }
    setRecording(prev => ({ ...prev, studioWatermarkMode: nextMode, studioWatermarkOpacity: nextOpacity }));
    void bridgeRequest<OperationResult>('recording.updateSettings', {
      studioWatermarkMode: nextMode,
      studioWatermarkOpacity: nextOpacity,
    }).catch(() => { /* synced via focus fallback */ });
  };

  const handleInsertStudioWatermarkToken = (token: string) => {
    updateRecording('studioWatermarkText', appendWatermarkToken(recording.studioWatermarkText ?? '', token));
  };

  const handleApplyDualLineStudioWatermarkPreset = () => {
    updateRecording('studioWatermarkText', '{user}\\n{date} {time}');
  };

  const handleSyncStudioWatermarkFromCapture = () => {
    const patch = {
      studioWatermarkEnabled: true,
      studioWatermarkMode: capture.watermarkMode ?? 2,
      studioWatermarkImagePath: capture.watermarkImagePath ?? '',
      studioWatermarkText: capture.watermarkText ?? '{user} · {host} · {date} {time}',
      studioWatermarkAnchor: Math.min(4, Math.max(0, capture.watermarkAnchor ?? 3)),
      studioWatermarkScale: capture.watermarkScale ?? 1.0,
      studioWatermarkOpacity: capture.watermarkOpacity ?? 0.16,
    };
    setRecording(prev => ({ ...prev, ...patch }));
    bridgeRequest<OperationResult>('recording.updateSettings', patch)
      .then(res => {
        if (!res.success) throw new Error(res.error || 'sync failed');
        toast.success(t('recording.studioWatermarkSyncedToast'));
      })
      .catch(err => toast.error(t('capture.saveFailed'), { description: String(err) }));
  };

  const watermarkScaleOptions = (current: number) => {
    const rounded = Math.round(current * 100) / 100;
    const values: number[] = [...WATERMARK_SCALE_PRESETS];
    if (!values.some(v => Math.abs(v - rounded) < 0.02)) {
      values.push(rounded);
      values.sort((a, b) => a - b);
    }
    return values.map(v => ({
      value: String(v),
      label: `${Math.round(v * 100)}%`,
    }));
  };

  const watermarkOpacityOptions = (current: number) => {
    const rounded = Math.round(current * 100) / 100;
    const values: number[] = [...WATERMARK_OPACITY_PRESETS];
    if (!values.some(v => Math.abs(v - rounded) < 0.02)) {
      values.push(rounded);
      values.sort((a, b) => a - b);
    }
    return values.map(v => ({
      value: String(v),
      label: `${Math.round(v * 100)}%`,
    }));
  };

  const audioDeviceOptions = (systemAudio: boolean, selectedId: string) => {
    const devices = audioDevices.filter(device => device.systemAudio === systemAudio);
    const options = [
      { value: '', label: t('recording.defaultAudioDevice') },
      ...devices.map(device => ({
        value: device.id,
        label: device.defaultDevice
          ? `${device.name} · ${t('recording.currentDefault')}` : device.name,
      })),
    ];
    if (selectedId && !devices.some(device => device.id === selectedId)) {
      options.push({ value: selectedId, label: t('recording.unavailableAudioDevice') });
    }
    return options;
  };

  const audioVolumeOptions = (current: number) => {
    const values = [0, 25, 50, 75, 100, 125, 150, 200];
    if (!values.includes(current)) values.push(current);
    return values.sort((left, right) => left - right)
      .map(value => ({ value: String(value), label: `${value}%` }));
  };

  const bitrateOptions = (current: number) => {
    const presetLabels: Record<number, string> = {
      4: t('recording.bitrate4'),
      8: t('recording.bitrate8'),
      16: t('recording.bitrate16'),
      32: t('recording.bitrate32'),
    };
    const values: number[] = [...RECORDING_BITRATE_PRESETS];
    if (current > 0 && !values.includes(current)) {
      values.push(current);
      values.sort((a, b) => a - b);
    }
    return values.map((val) => ({
      value: String(val),
      label: presetLabels[val] ?? `${val} Mbps`,
    }));
  };

  if (loading) {
    return <PageSkeleton cards={3} rowsPerCard={4} />;
  }

  const tabs: TabItem<CapturePageSubTab>[] = [
    { id: 'screenshot', label: t('capture.tabScreenshot'), icon: <Camera size={15} /> },
    { id: 'pin_region', label: t('capture.tabPinRegion'), icon: <Crop size={15} /> },
    { id: 'recording', label: t('capture.tabRecording'), icon: <Video size={15} /> },
    { id: 'studio', label: t('capture.tabStudioWatermark'), icon: <Sparkles size={15} /> },
  ];

  const watermarkTokenEntries = [
    ['{user}', t('capture.watermarkTokenUser')],
    ['{host}', t('capture.watermarkTokenHost')],
    ['{ip}', t('capture.watermarkTokenIp')],
    ['{date}', t('capture.watermarkTokenDate')],
    ['{time}', t('capture.watermarkTokenTime')],
    ['\\n', t('capture.watermarkTokenNewline')],
  ] as const;

  return (
    <div className="capture-page">
      <Tabs
        tabs={tabs}
        activeId={activeTab}
        onChange={setActiveTab}
        className="capture-page__tabs"
        ariaLabel={t('capture.title')}
      />

      {/* ── 1. 截图与标注 (默认首屏) ─────────────────────────────────── */}
      <div
        className="capture-page__panel"
        role="tabpanel"
        hidden={activeTab !== 'screenshot'}
      >
        <SettingGroup title={t('capture.groupTrigger')} icon={<Zap size={18} />}>
          <Card>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('capture.shortcut')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Screenshot')} />
                </div>
              }
              description={t('capture.shortcutDesc')}
            >
              <div className="capture-page__inline-actions">
                {renderExclusionButton('Screenshot')}
                <HotkeyRecorder
                  id="capture-shortcut"
                  value={screenshotHotkey}
                  onChange={(v) => void rebindHotkey('Screenshot', v)}
                />
                <Button variant="ghost" onClick={() => void handleTryCapture()}>
                  {t('capture.tryCapture')}
                </Button>
              </div>
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('capture.repeatLastCaptureShortcut')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Repeat Last Capture')} />
                </div>
              }
              description={t('capture.repeatLastCaptureShortcutDesc')}
            >
              <HotkeyRecorder
                id="capture-repeat-shortcut"
                value={repeatCaptureHotkey}
                onChange={(v) => void rebindHotkey('Repeat Last Capture', v)}
              />
            </SettingRow>
            <Toggle
              id="capture-auto-bypass"
              label={t('capture.autoBypassFullscreen')}
              description={t('capture.autoBypassFullscreenDesc')}
              checked={capture.autoBypassFullscreen ?? true}
              onChange={(v) => updateCapture('autoBypassFullscreen', v)}
            />
          </Card>
        </SettingGroup>

        <SettingGroup
          title={t('capture.groupInCaptureShortcuts', 'In-Capture Action Shortcuts')}
          icon={<Keyboard size={18} />}
        >
          <Card>
            <CaptureActionShortcutsRows
              idPrefix="capture-page-action"
              values={captureActionShortcutValues}
              onChange={updateCaptureActionShortcut}
              onResetDefaults={resetCaptureActionShortcuts}
            />
          </Card>
        </SettingGroup>

        <SettingGroup title={t('capture.groupOutput')} icon={<FolderOpen size={18} />}>
          <Card>
            <Toggle
              id="capture-copy-clipboard"
              label={t('capture.copyToClipboard')}
              description={t('capture.copyToClipboardDesc')}
              checked={capture.copyToClipboard}
              onChange={(v) => updateCapture('copyToClipboard', v)}
            />
            <Toggle
              id="capture-feedback-sound-enabled"
              label={t('capture.feedbackSoundEnabled')}
              description={t('capture.feedbackSoundEnabledDesc')}
              checked={capture.feedbackSoundEnabled ?? false}
              onChange={(v) => updateCapture('feedbackSoundEnabled', v)}
            />
            <SubSettingGroup disabled={!capture.feedbackSoundEnabled}>
              <Toggle
                id="capture-feedback-sound-paste"
                label={t('capture.feedbackSoundPaste')}
                description={t('capture.feedbackSoundPasteDesc')}
                checked={capture.feedbackSoundPaste ?? true}
                onChange={(v) => updateCapture('feedbackSoundPaste', v)}
              />
              <Toggle
                id="capture-feedback-sound-copy"
                label={t('capture.feedbackSoundCopy')}
                description={t('capture.feedbackSoundCopyDesc')}
                checked={capture.feedbackSoundCopy ?? true}
                onChange={(v) => updateCapture('feedbackSoundCopy', v)}
              />
              <Toggle
                id="capture-feedback-sound-save"
                label={t('capture.feedbackSoundSave')}
                description={t('capture.feedbackSoundSaveDesc')}
                checked={capture.feedbackSoundSave ?? true}
                onChange={(v) => updateCapture('feedbackSoundSave', v)}
              />
              <Toggle
                id="capture-feedback-sound-quick-save"
                label={t('capture.feedbackSoundQuickSave')}
                description={t('capture.feedbackSoundQuickSaveDesc')}
                checked={capture.feedbackSoundQuickSave ?? true}
                onChange={(v) => updateCapture('feedbackSoundQuickSave', v)}
              />
            </SubSettingGroup>
            <Toggle
              id="capture-auto-save"
              label={t('capture.saveToFile')}
              description={t('capture.saveToFileDesc')}
              checked={capture.saveToFile}
              onChange={(v) => updateCapture('saveToFile', v)}
            />
            <SubSettingGroup disabled={!capture.saveToFile}>
              <SettingRow label={t('capture.saveDir')} description={t('capture.saveDirDesc')}>
                <div className="capture-page__inline-actions">
                  <div className="capture-page__dir-input">
                    <TextInput
                      id="saveDir"
                      value={capture.saveDirectory || ''}
                      placeholder={t('capture.saveDirPlaceholder')}
                      readOnly
                      onChange={() => {}}
                    />
                  </div>
                  <Button variant="ghost" onClick={handleBrowseDir}>{t('capture.browse')}</Button>
                  <Button
                    id="open-capture-save-dir"
                    variant="ghost"
                    title={t('capture.openFolder')}
                    onClick={() => void handleOpenSaveFolder(capture.saveDirectory, 'capture')}
                  >
                    <FolderOpen size={14} aria-hidden="true" />
                    <span>{t('capture.openFolder')}</span>
                  </Button>
                </div>
              </SettingRow>
              <SettingRow label={t('capture.imageFormat')} description={t('capture.imageFormatDesc')}>
                <Select
                  id="capture-format"
                  value={capture.format}
                  disabled={!capture.saveToFile}
                  onChange={(v) => updateCapture('format', v)}
                  options={[
                    { value: 'png', label: t('capture.formatPng') },
                    { value: 'jpg', label: t('capture.formatJpg') },
                    { value: 'webp', label: t('capture.formatWebp') },
                    { value: 'bmp', label: t('capture.formatBmp') },
                  ]}
                />
              </SettingRow>
              {(capture.format === 'jpg' || capture.format === 'jpeg' || capture.format === 'webp') && (
                <SettingRow label={t('capture.quality')} description={t('capture.qualityDesc')}>
                  <Select
                    id="capture-quality"
                    value={String(capture.quality)}
                    disabled={!capture.saveToFile}
                    onChange={(v) => updateCapture('quality', parseInt(v, 10))}
                    options={[75, 85, 90, 95, 100].map((value) => ({
                      value: String(value), label: `${value}%`,
                    }))}
                  />
                </SettingRow>
              )}
            </SubSettingGroup>
          </Card>
        </SettingGroup>

        <SettingGroup title={t('capture.groupAssist')} icon={<Crosshair size={18} />}>
          <Card>
            <Toggle
              id="capture-shortcut-hints"
              label={t('capture.showShortcutHints')}
              description={t('capture.showShortcutHintsDesc')}
              checked={capture.showShortcutHints}
              onChange={(v) => updateCapture('showShortcutHints', v)}
            />
            <SubSettingGroup disabled={!capture.showShortcutHints}>
              <SettingRow
                label={t('capture.shortcutHintOpacity')}
                description={t('capture.shortcutHintOpacityDesc')}
              >
                <div className="capture-page__range-control">
                  <input
                    id="capture-shortcut-hint-opacity"
                    type="range"
                    min={15}
                    max={90}
                    step={1}
                    value={Math.round(Math.min(0.9, Math.max(0.15, capture.shortcutHintOpacity ?? 0.46)) * 100)}
                    disabled={!capture.showShortcutHints}
                    aria-label={t('capture.shortcutHintOpacity')}
                    className="capture-page__range-slider"
                    onChange={(e) => {
                      const nextOpacity = Math.round(Number(e.target.value)) / 100;
                      updateCapture('shortcutHintOpacity', nextOpacity);
                    }}
                  />
                  <CodeBadge>{Math.round(Math.min(0.9, Math.max(0.15, capture.shortcutHintOpacity ?? 0.46)) * 100)}%</CodeBadge>
                </div>
              </SettingRow>
            </SubSettingGroup>
            <Toggle
              id="capture-detect-window"
              label={t('capture.autoDetectWindow')}
              description={t('capture.autoDetectWindowDesc')}
              checked={capture.autoDetectWindow}
              onChange={(v) => updateCapture('autoDetectWindow', v)}
            />
            <Toggle
              id="capture-crosshair"
              label={t('capture.showCrosshair')}
              description={t('capture.showCrosshairDesc')}
              checked={capture.showCrosshair}
              onChange={(v) => updateCapture('showCrosshair', v)}
            />
            <Toggle
              id="capture-include-cursor"
              label={t('capture.includeCursor')}
              description={t('capture.includeCursorDesc')}
              checked={capture.includeCursor ?? false}
              onChange={(v) => updateCapture('includeCursor', v)}
            />
          </Card>
        </SettingGroup>

        <SettingGroup title={t('capture.beautyShellTitle')} icon={<Palette size={18} />}>
          <Card>
            <Toggle
              id="capture-beauty-enabled"
              label={t('capture.beautyShellDefault')}
              description={t('capture.beautyShellDefaultDesc')}
              checked={capture.beautyShellEnabled ?? false}
              onChange={(v) => updateCapture('beautyShellEnabled', v)}
            />
            {capture.beautyShellEnabled && (
              <SubSettingGroup>
                <SettingRow label={t('capture.beautyShellStyle')} description={t('capture.beautyShellStyleDesc')}>
                  <Select
                    id="capture-beauty-style"
                    value={capture.beautyShellStyle ?? 'canvas'}
                    onChange={(v) => updateCapture('beautyShellStyle', v as 'canvas' | 'macos_window')}
                    options={[
                      { value: 'canvas', label: t('capture.beautyStyleCanvas') },
                      { value: 'macos_window', label: t('capture.beautyStyleMacOsWindow') },
                    ]}
                  />
                </SettingRow>
                {(capture.beautyShellStyle ?? 'canvas') === 'macos_window' ? (
                  <SettingRow label={t('capture.beautyShellMacTheme')} description={t('capture.beautyShellMacThemeDesc')}>
                    <Select
                      id="capture-beauty-mac-theme"
                      value={capture.beautyShellMacTheme ?? 'auto'}
                      onChange={(v) => updateCapture('beautyShellMacTheme', v as 'auto' | 'light' | 'dark')}
                      options={[
                        { value: 'auto', label: t('capture.macBarAuto') },
                        { value: 'light', label: t('capture.macBarLight') },
                        { value: 'dark', label: t('capture.macBarDark') },
                      ]}
                    />
                  </SettingRow>
                ) : (
                  <>
                    <SettingRow label={t('capture.beautyShellTheme')} description={t('capture.beautyShellThemeDesc')}>
                      <Select
                        id="capture-beauty-theme"
                        value={normalizeBeautyShellTheme(capture.beautyShellTheme)}
                        onChange={(v) => updateCapture('beautyShellTheme', v)}
                        options={[
                          { value: 'sunrise_coral', label: t('capture.themeSunriseCoral') },
                          { value: 'aurora_purple', label: t('capture.themeAuroraPurple') },
                          { value: 'emerald_sea', label: t('capture.themeEmeraldSea') },
                          { value: 'obsidian_dark', label: t('capture.themeObsidianDark') },
                          { value: 'minimal_light', label: t('capture.themeMinimalLight') },
                          { value: 'airy_glacier', label: t('capture.themeAiryGlacier') },
                          { value: 'dusk_mountains', label: t('capture.themeDuskMountains') },
                          { value: 'misty_lake_dawn', label: t('capture.themeMistyLakeDawn') },
                        ]}
                      />
                    </SettingRow>
                    <SettingRow label={t('capture.beautyShellPadding')} description={t('capture.beautyShellPaddingDesc')}>
                      <Select
                        id="capture-beauty-padding"
                        value={String(capture.beautyShellPadding ?? -1)}
                        onChange={(v) => updateCapture('beautyShellPadding', parseInt(v, 10))}
                        options={BEAUTY_SHELL_PADDING_PRESETS.map((px) => ({
                          value: String(px),
                          label: px === -1 ? t('capture.beautyShellPaddingAuto') : `${px} px`,
                        }))}
                      />
                    </SettingRow>
                  </>
                )}
                <SettingRow label={t('capture.beautyShellRadius')} description={t('capture.beautyShellRadiusDesc')}>
                  <Select
                    id="capture-beauty-radius"
                    value={String(capture.beautyShellRadius ?? 12)}
                    onChange={(v) => updateCapture('beautyShellRadius', parseInt(v, 10))}
                    options={BEAUTY_SHELL_RADIUS_PRESETS.map((px) => ({
                      value: String(px),
                      label: `${px} px`,
                    }))}
                  />
                </SettingRow>
              </SubSettingGroup>
            )}
          </Card>
        </SettingGroup>
      </div>

      {/* ── 2. 贴图与固定选区 ────────────────────────────────────────── */}
      <div
        className="capture-page__panel"
        role="tabpanel"
        hidden={activeTab !== 'pin_region'}
      >
        <SettingGroup title={t('capture.pinSmartOcrGroupTitle')} icon={<ScanText size={18} />}>
          <Card>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('general.shortcutPinPaste', 'Paste Clipboard as Pin')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Pin Paste')} />
                </div>
              }
              description={t(
                'capture.pinPasteShortcutDesc',
                'Pin clipboard images, text, or recent screenshots onto the screen (customizable, clearable, or excluded per app)',
              )}
            >
              <div className="capture-page__inline-actions">
                {renderExclusionButton('Pin Paste')}
                <HotkeyRecorder
                  id="capture-pin-paste-shortcut"
                  value={pinPasteHotkey}
                  ariaLabel={t('general.shortcutPinPaste', 'Paste Clipboard as Pin')}
                  onChange={(v) => void rebindHotkey('Pin Paste', v)}
                />
              </div>
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('general.shortcutPinHideAll', 'Hide / Show All Pins')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Pin Hide All')} />
                </div>
              }
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinHideAllShortcutDesc' as any, 'Hide all screen pins at once and press again to restore them (e.g. bind to Ctrl+Q)'),
              )}
            >
              <div className="capture-page__inline-actions">
                {renderExclusionButton('Pin Hide All')}
                <HotkeyRecorder
                  id="capture-pin-hide-all-shortcut"
                  value={pinHideAllHotkey}
                  ariaLabel={t('general.shortcutPinHideAll', 'Hide / Show All Pins')}
                  onChange={(v) => void rebindHotkey('Pin Hide All', v)}
                />
              </div>
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('general.shortcutPinToggle', 'Toggle Pin Click-Through')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Pin Toggle')} />
                </div>
              }
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinToggleShortcutDesc' as any, 'Toggle click-through mode on the pin under the cursor so clicks pass through to windows underneath'),
              )}
            >
              <div className="capture-page__inline-actions">
                {renderExclusionButton('Pin Toggle')}
                <HotkeyRecorder
                  id="capture-pin-toggle-shortcut"
                  value={pinToggleHotkey}
                  ariaLabel={t('general.shortcutPinToggle', 'Toggle Pin Click-Through')}
                  onChange={(v) => void rebindHotkey('Pin Toggle', v)}
                />
              </div>
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('general.shortcutPinArrange', 'Arrange All Pins')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Pin Arrange')} />
                </div>
              }
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinArrangeShortcutDesc' as any, 'Neatly arrange all active screen pins into an organized layout'),
              )}
            >
              <div className="capture-page__inline-actions">
                {renderExclusionButton('Pin Arrange')}
                <HotkeyRecorder
                  id="capture-pin-arrange-shortcut"
                  value={pinArrangeHotkey}
                  ariaLabel={t('general.shortcutPinArrange', 'Arrange All Pins')}
                  onChange={(v) => void rebindHotkey('Pin Arrange', v)}
                />
              </div>
            </SettingRow>
            <Toggle
              id="capture-pin-auto-ocr"
              label={t('capture.pinAutoOcrTitle')}
              description={t('capture.pinAutoOcrDesc')}
              checked={liveTextOnPin}
              onChange={(v) => updateLiveTextOnPin(v)}
            />
            <SettingRow
              label={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinInteractionModeTitle' as any, 'Pin Text & Drag Interaction Mode'),
              )}
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinInteractionModeDesc' as any, 'Choose the default left-drag behavior when a pin contains recognized text'),
              )}
            >
              <Select
                id="capture-pin-interaction-mode"
                value={capture.pinInteractionMode ?? 'text_first'}
                onChange={(v) => updateCapture('pinInteractionMode', v as 'text_first' | 'drag_first')}
                options={[
                  {
                    value: 'text_first',
                    // eslint-disable-next-line @typescript-eslint/no-explicit-any
                    label: String(t('capture.pinInteractionTextFirst' as any, 'Text Selection First (Default): Drag text to select, hold Space to move pin')),
                  },
                  {
                    value: 'drag_first',
                    // eslint-disable-next-line @typescript-eslint/no-explicit-any
                    label: String(t('capture.pinInteractionDragFirst' as any, 'Drag First: Drag anywhere to move pin, hold Alt or right-click to select text')),
                  },
                ]}
              />
            </SettingRow>
            <Toggle
              id="capture-pin-show-border"
              label={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinShowBorderTitle' as any, 'Show Pin Border'),
              )}
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinShowBorderDesc' as any, 'Draw a subtle border around pinned images (when off, only click-through pins keep a cyan indicator)'),
              )}
              checked={capture.pinShowBorder ?? true}
              onChange={(v) => updateCapture('pinShowBorder', v)}
            />
            {(capture.pinShowBorder ?? true) && (
              <SettingRow
                label={t('capture.pinBorderStyleTitle', 'Pin Border Appearance')}
                description={t(
                  'capture.pinBorderStyleDesc',
                  'Choose how pinned images stand out from the background (all border & shadow layers remain automatically invisible to screenshots)',
                )}
              >
                <Select
                  id="capture-pin-border-style"
                  value={capture.pinBorderStyle || 'soft_glow'}
                  onChange={(v) => updateCapture('pinBorderStyle', v as 'soft_glow' | 'vivid_glow' | 'shadow_only')}
                  options={[
                    {
                      value: 'soft_glow',
                      label: t('capture.pinBorderStyleSoftGlow', 'Soft Shadow + Focus Glow (Recommended)'),
                    },
                    {
                      value: 'vivid_glow',
                      label: t('capture.pinBorderStyleVividGlow', 'Always-On Soft Accent Glow'),
                    },
                    {
                      value: 'shadow_only',
                      label: t('capture.pinBorderStyleShadowOnly', 'Pure 360° Elevation Shadow'),
                    },
                  ]}
                />
              </SettingRow>
            )}
            <SettingRow
              label={t('capture.pinDoubleClickActionTitle', 'Double-Click Pin Action')}
              description={t('capture.pinDoubleClickActionDesc', 'Choose what happens when double-clicking a desktop pin (when set to Close or Fold, you can still drag-select OCR text with the left mouse button)')}
            >
              <Select
                id="capture-pin-dblclick-action"
                value={capture.pinDoubleClickAction ?? 'edit'}
                onChange={(v) => updateCapture('pinDoubleClickAction', v as 'edit' | 'fold' | 'close')}
                options={[
                  { value: 'edit', label: t('capture.pinActionEdit', 'Enter Markup Editor (Default)') },
                  { value: 'fold', label: t('capture.pinActionFold', 'Fold / Unfold Pin') },
                  { value: 'close', label: t('capture.pinActionClose', 'Close Pin') },
                ]}
              />
            </SettingRow>
            <SettingRow
              label={t('capture.pinMiddleClickActionTitle', 'Middle-Click Pin Action')}
              description={t('capture.pinMiddleClickActionDesc', 'Choose what happens when middle-clicking a desktop pin (protected against accidental close while editing in-place text)')}
            >
              <Select
                id="capture-pin-midclick-action"
                value={capture.pinMiddleClickAction ?? 'reset_scale'}
                onChange={(v) => {
                  const next = v as 'reset_scale' | 'close' | 'fold';
                  setCapture(prev => ({
                    ...prev,
                    pinMiddleClickAction: next,
                    pinMiddleClickClose: next === 'close',
                  }));
                  updateCapture('pinMiddleClickAction', next);
                }}
                options={[
                  { value: 'reset_scale', label: t('capture.pinActionResetScale', 'Reset to 1:1 Size (Default)') },
                  { value: 'close', label: t('capture.pinActionClose', 'Close Pin') },
                  { value: 'fold', label: t('capture.pinActionFold', 'Fold / Unfold Pin') },
                ]}
              />
            </SettingRow>
          </Card>
        </SettingGroup>

        <SettingGroup
          title={String(
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
            t('capture.pinToolbarButtonsTitle' as any, 'Hover Toolbar & Explorer Integration'),
          )}
          icon={<Sparkles size={18} />}
        >
          <Card>
            <Toggle
              id="capture-pin-toolbar-annotate"
              label={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinToolbarShowAnnotateTitle' as any, 'Show Edit / Markup Button'),
              )}
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinToolbarButtonsDesc' as any, 'Choose which quick-action buttons appear on the pin hover toolbar'),
              )}
              checked={capture.pinToolbarShowAnnotate ?? true}
              onChange={(v) => updateCapture('pinToolbarShowAnnotate', v)}
            />
            <Toggle
              id="capture-pin-toolbar-ocr"
              label={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinToolbarShowOcrTitle' as any, 'Show Extract Text (OCR) Button'),
              )}
              checked={capture.pinToolbarShowOcr ?? true}
              onChange={(v) => updateCapture('pinToolbarShowOcr', v)}
            />
            <Toggle
              id="capture-pin-toolbar-translate"
              label={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.pinToolbarShowTranslateTitle' as any, 'Show Translate In-Place Button'),
              )}
              checked={capture.pinToolbarShowTranslate ?? true}
              onChange={(v) => updateCapture('pinToolbarShowTranslate', v)}
            />
            <Toggle
              id="capture-context-menu-pin-image"
              label={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.contextMenuPinImageTitle' as any, 'Explorer Right-Click "Pin Image to Screen"'),
              )}
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('capture.contextMenuPinImageDesc' as any, 'Add a "Pin Image to Screen" action to image files in Windows Explorer (per-user HKCU, instant effect)'),
              )}
              checked={capture.contextMenuPinImage ?? false}
              onChange={(v) => updateCapture('contextMenuPinImage', v)}
            />
          </Card>
        </SettingGroup>

        <CaptureRegionManagerCard
          repeatCaptureHotkey={repeatCaptureHotkey}
          repeatCaptureHotkeyEntry={getHotkey('Repeat Last Capture')}
          onRebindRepeatCaptureHotkey={(v) => void rebindHotkey('Repeat Last Capture', v)}
          regionHistoryLimit={capture.regionHistoryLimit ?? 10}
          regionHistoryKey={capture.regionHistoryKey ?? 'R'}
          onUpdateRegionHistoryLimit={(limit) => updateCapture('regionHistoryLimit', limit)}
          onUpdateRegionHistoryKey={(keyName) => updateCapture('regionHistoryKey', keyName)}
        />

        <PinGroupSettingsCard />
      </div>

      {/* ── 3. 屏幕录制 ──────────────────────────────────────────────── */}
      <div
        className="capture-page__panel"
        role="tabpanel"
        hidden={activeTab !== 'recording'}
      >
        <SettingGroup title={t('recording.groupShortcutsAndFormat')} icon={<Video size={18} />}>
          <Card>
            <SettingRow
              label={t('recording.quickStartLabel', 'Quick Start Recording Mode')}
              description={t(
                'recording.quickStartDesc',
                'Choose Region, occlusion-proof Window (WGC), or Fullscreen directly. The same mode bar also appears at the top of the recording overlay.',
              )}
            >
              <div className="capture-page__inline-actions capture-page__record-modes">
                <Button
                  id="recording-start-region"
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleStartRecordingOverlay('region')}
                >
                  <Crop size={14} aria-hidden="true" />
                  <span>{t('recording.modeRegion', 'Region')}</span>
                </Button>
                <Button
                  id="recording-start-window"
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleStartRecordingOverlay('window')}
                >
                  <AppWindow size={14} aria-hidden="true" />
                  <span>{t('recording.modeWindow', 'Window (WGC)')}</span>
                </Button>
                <Button
                  id="recording-start-fullscreen"
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleStartRecordingOverlay('fullscreen')}
                >
                  <Monitor size={14} aria-hidden="true" />
                  <span>{t('recording.modeFullscreen', 'Fullscreen')}</span>
                </Button>
              </div>
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('recording.shortcut')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Record')} />
                </div>
              }
              description={t('recording.shortcutDesc')}
            >
              <HotkeyRecorder
                id="recording-shortcut"
                value={recordHotkey}
                onChange={(v) => void rebindHotkey('Record', v)}
              />
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>
                    {String(
                      // eslint-disable-next-line @typescript-eslint/no-explicit-any
                      t('general.shortcutQuickFullscreenRecord' as any, 'Quick Fullscreen Record'),
                    )}
                  </span>
                  <HotkeyStatusBadge entry={getHotkey('Quick Fullscreen Record')} />
                </div>
              }
              description={String(
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                t('recording.quickFullscreenShortcutDesc' as any, 'Skip the selection overlay and immediately start or stop fullscreen recording on the cursor\'s monitor (unbound by default)'),
              )}
            >
              <div className="capture-page__inline-actions">
                {renderExclusionButton('Quick Fullscreen Record')}
                <HotkeyRecorder
                  id="recording-quick-fullscreen-shortcut"
                  value={quickFullscreenRecordHotkey}
                  ariaLabel={String(
                    // eslint-disable-next-line @typescript-eslint/no-explicit-any
                    t('general.shortcutQuickFullscreenRecord' as any, 'Quick Fullscreen Record'),
                  )}
                  placeholder={t('capture.actionShortcutUnboundPlaceholder', 'Unbound (click to set)')}
                  onChange={(v) => void rebindHotkey('Quick Fullscreen Record', v)}
                />
              </div>
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('recording.pauseShortcut')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Record Pause')} />
                </div>
              }
              description={t('recording.pauseShortcutDesc')}
            >
              <HotkeyRecorder
                id="recording-pause-shortcut"
                value={recordPauseHotkey}
                onChange={(v) => void rebindHotkey('Record Pause', v)}
              />
            </SettingRow>
            <SettingRow
              label={
                <div className="capture-page__inline-label">
                  <span>{t('recording.snapshotShortcut')}</span>
                  <HotkeyStatusBadge entry={getHotkey('Record Snapshot')} />
                </div>
              }
              description={t('recording.snapshotShortcutDesc')}
            >
              <HotkeyRecorder
                id="recording-snapshot-shortcut"
                value={recordSnapshotHotkey}
                onChange={(v) => void rebindHotkey('Record Snapshot', v)}
              />
            </SettingRow>
            <SettingRow label={t('recording.saveDir')} description={t('recording.saveDirDesc')}>
              <div className="capture-page__inline-actions">
                <div className="capture-page__dir-input">
                  <TextInput
                    id="recordSaveDir"
                    value={recording.saveDirectory || ''}
                    placeholder={t('recording.saveDirPlaceholder')}
                    readOnly
                    onChange={() => {}}
                  />
                </div>
                <Button variant="ghost" onClick={handleBrowseRecordingDir}>{t('capture.browse')}</Button>
                <Button
                  id="open-recording-save-dir"
                  variant="ghost"
                  title={t('capture.openFolder')}
                  onClick={() => void handleOpenSaveFolder(recording.saveDirectory, 'recording')}
                >
                  <FolderOpen size={14} aria-hidden="true" />
                  <span>{t('capture.openFolder')}</span>
                </Button>
              </div>
            </SettingRow>
            <SettingRow label={t('recording.format')} description={t('recording.formatDesc')}>
              <Select
                id="record-format"
                value={recording.format}
                onChange={(v) => updateRecording('format', v)}
                options={[
                  { value: 'mp4_h264', label: t('recording.formatMp4H264') },
                  { value: 'mp4_h265', label: t('recording.formatMp4H265') },
                  { value: 'gif', label: t('recording.formatGif') },
                  { value: 'webm_vp9', label: t('recording.formatWebmVp9') },
                ]}
              />
            </SettingRow>
            <SettingRow label={t('recording.fps')} description={t('recording.fpsDesc')}>
              <Select
                id="record-fps"
                value={String(recording.fps)}
                onChange={(v) => updateRecording('fps', parseInt(v, 10))}
                options={[
                  { value: '15', label: t('recording.fps15') },
                  { value: '30', label: t('recording.fps30') },
                  { value: '60', label: t('recording.fps60') },
                ]}
              />
            </SettingRow>
            <SettingRow label={t('recording.bitrate')} description={t('recording.bitrateDesc')}>
              <Select
                id="record-bitrate"
                value={String(recording.bitrate)}
                onChange={(v) => updateRecording('bitrate', parseInt(v, 10))}
                options={bitrateOptions(recording.bitrate)}
              />
            </SettingRow>
            <SettingRow label={t('recording.countdown')} description={t('recording.countdownDesc')}>
              <Select
                id="record-countdown"
                value={String(recording.countdownSeconds)}
                onChange={(v) => updateRecording('countdownSeconds', parseInt(v, 10))}
                options={[
                  { value: '0', label: t('recording.countdownOff') },
                  { value: '3', label: t('recording.countdownSeconds', { count: 3 }) },
                  { value: '5', label: t('recording.countdownSeconds', { count: 5 }) },
                  { value: '10', label: t('recording.countdownSeconds', { count: 10 }) },
                ]}
              />
            </SettingRow>
            <SettingRow
              label={t('recording.gifLoopMode', 'GIF playback loop')}
              description={t('recording.gifLoopModeDesc', 'Control whether exported GIFs loop continuously or play once and stop')}
            >
              <Select
                id="record-gif-loop"
                value={String((recording.gifLoopCount ?? 0) < 0 ? -1 : 0)}
                onChange={(v) => updateRecording('gifLoopCount', parseInt(v, 10))}
                options={[
                  { value: '0', label: t('recording.gifLoopInfinite', 'Loop continuously') },
                  { value: '-1', label: t('recording.gifLoopOnce', 'Play once (no loop)') },
                ]}
              />
            </SettingRow>
            <Toggle
              id="record-gif-progress-bar"
              label={t('recording.gifShowProgressBar', 'Show progress bar on GIF')}
              description={t('recording.gifShowProgressBarDesc', 'Draw a crisp bottom progress bar on exported GIFs so viewers can tell where playback starts and ends')}
              checked={recording.gifShowProgressBar ?? false}
              onChange={(v) => updateRecording('gifShowProgressBar', v)}
            />
          </Card>
        </SettingGroup>

        <SettingGroup title={t('recording.groupAudio')} icon={<Mic size={18} />}>
          <Card>
            {recording.format === 'gif' ? (
              <div className="capture-page__gif-audio-notice">
                <VolumeX size={16} className="capture-page__gif-audio-notice-icon" aria-hidden="true" />
                <span>{t('recording.gifNoAudioHint')}</span>
              </div>
            ) : (
              <>
                <Toggle
                  id="record-system-audio"
                  label={t('recording.captureSystemAudio')}
                  description={t('recording.captureSystemAudioDesc')}
                  checked={recording.captureSystemAudio}
                  onChange={(v) => updateRecording('captureSystemAudio', v)}
                />
                {recording.captureSystemAudio && (
                  <SubSettingGroup>
                    <SettingRow
                      label={t('recording.systemAudioDevice')}
                      description={t('recording.systemAudioDeviceDesc')}
                    >
                      <Select
                        id="record-system-audio-device"
                        value={recording.systemAudioDeviceId}
                        onChange={(v) => updateRecording('systemAudioDeviceId', v)}
                        options={audioDeviceOptions(true, recording.systemAudioDeviceId)}
                      />
                    </SettingRow>
                    <SettingRow
                      label={t('recording.systemAudioVolume')}
                      description={t('recording.audioVolumeDesc')}
                    >
                      <Select
                        id="record-system-audio-volume"
                        value={String(recording.systemAudioVolume)}
                        onChange={(v) => updateRecording('systemAudioVolume', parseInt(v, 10))}
                        options={audioVolumeOptions(recording.systemAudioVolume)}
                      />
                    </SettingRow>
                  </SubSettingGroup>
                )}

                <Toggle
                  id="record-microphone"
                  label={t('recording.captureMicrophone')}
                  description={t('recording.captureMicrophoneDesc')}
                  checked={recording.captureMicrophone}
                  onChange={(v) => updateRecording('captureMicrophone', v)}
                />
                {recording.captureMicrophone && (
                  <SubSettingGroup>
                    <SettingRow
                      label={t('recording.microphoneDevice')}
                      description={t('recording.microphoneDeviceDesc')}
                    >
                      <Select
                        id="record-microphone-device"
                        value={recording.microphoneDeviceId}
                        onChange={(v) => updateRecording('microphoneDeviceId', v)}
                        options={audioDeviceOptions(false, recording.microphoneDeviceId)}
                      />
                    </SettingRow>
                    <SettingRow
                      label={t('recording.microphoneVolume')}
                      description={t('recording.audioVolumeDesc')}
                    >
                      <Select
                        id="record-microphone-volume"
                        value={String(recording.microphoneVolume)}
                        onChange={(v) => updateRecording('microphoneVolume', parseInt(v, 10))}
                        options={audioVolumeOptions(recording.microphoneVolume)}
                      />
                    </SettingRow>
                    <Toggle
                      id="record-voice-enhance"
                      label={t('recording.voiceEnhance')}
                      description={t('recording.voiceEnhanceDesc')}
                      checked={recording.voiceEnhance ?? true}
                      onChange={(v) => updateRecording('voiceEnhance', v)}
                    />
                  </SubSettingGroup>
                )}
              </>
            )}
          </Card>
        </SettingGroup>

        <SettingGroup title={t('recording.groupCursorAndOsd')} icon={<MousePointerClick size={18} />}>
          <Card>
            <Toggle
              id="record-include-cursor"
              label={t('recording.includeCursor')}
              description={t('recording.includeCursorDesc')}
              checked={recording.includeCursor}
              onChange={(v) => updateRecording('includeCursor', v)}
            />
            <SubSettingGroup disabled={!recording.includeCursor}>
              <Toggle
                id="record-click-effects"
                label={t('recording.showClickEffects')}
                description={t('recording.showClickEffectsDesc')}
                checked={recording.showClickEffects}
                disabled={!recording.includeCursor}
                onChange={(v) => updateRecording('showClickEffects', v)}
              />
              {(!(recording.studioMode ?? true) || recording.format === 'gif') && (
                <Toggle
                  id="record-click-zoom"
                  label={t('recording.showClickZoom')}
                  description={t('recording.showClickZoomDesc')}
                  checked={recording.showClickZoom ?? true}
                  disabled={!recording.includeCursor}
                  onChange={(v) => updateRecording('showClickZoom', v)}
                />
              )}
            </SubSettingGroup>
            <Toggle
              id="record-include-keycast"
              label={t('recording.includeKeycast')}
              description={t('recording.includeKeycastDesc')}
              checked={recording.includeKeycast ?? true}
              onChange={(v) => updateRecording('includeKeycast', v)}
            />
          </Card>
        </SettingGroup>

        <SettingGroup title={t('recording.groupCleanDesktop')} icon={<Monitor size={18} />}>
          <Card>
            <Toggle
              id="record-hide-indicator"
              label={t('recording.hideIndicatorInCapture')}
              description={t('recording.hideIndicatorInCaptureDesc')}
              checked={recording.hideIndicatorInCapture ?? true}
              onChange={(v) => updateRecording('hideIndicatorInCapture', v)}
            />
            <Toggle
              id="record-hide-desktop-icons"
              label={t('recording.hideDesktopIcons')}
              description={t('recording.hideDesktopIconsDesc')}
              checked={recording.hideDesktopIcons ?? false}
              onChange={(v) => updateRecording('hideDesktopIcons', v)}
            />
            <Toggle
              id="record-hide-taskbar"
              label={t('recording.hideTaskbar')}
              description={t('recording.hideTaskbarDesc')}
              checked={recording.hideTaskbar ?? false}
              onChange={(v) => updateRecording('hideTaskbar', v)}
            />
          </Card>
        </SettingGroup>
      </div>

      {/* ── 4. 演播室与水印 ──────────────────────────────────────────── */}
      <div
        className="capture-page__panel"
        role="tabpanel"
        hidden={activeTab !== 'studio'}
      >
        <SettingGroup title={t('recording.studioGroupTitle')} icon={<Sparkles size={18} />}>
          <Card>
            <Toggle
              id="record-studio-mode"
              label={t('recording.studioMode')}
              description={
                recording.format === 'gif'
                  ? t('recording.studioGifHintDesc')
                  : t('recording.studioModeDesc')
              }
              checked={recording.studioMode ?? true}
              disabled={recording.format === 'gif'}
              onChange={(v) => updateRecording('studioMode', v)}
            />
            {(recording.studioMode ?? true) && recording.format !== 'gif' && (
              <SubSettingGroup>
                <Toggle
                  id="record-studio-auto-zoom"
                  label={t('recording.studioAutoZoom')}
                  description={t('recording.studioAutoZoomDesc')}
                  checked={recording.studioAutoZoom ?? true}
                  onChange={(v) => updateRecording('studioAutoZoom', v)}
                />
                {(recording.studioAutoZoom ?? true) && (
                  <SubSettingGroup>
                    <SettingRow label={t('recording.studioZoomMode')} description={t('recording.studioZoomModeDesc')}>
                      <Select
                        id="record-studio-zoom-mode"
                        value={String(recording.studioZoomMode === 2 ? 2 : 1)}
                        onChange={(v) => updateRecording('studioZoomMode', parseInt(v, 10))}
                        options={[
                          { value: '1', label: t('recording.studioZoomMode2D') },
                          { value: '2', label: t('recording.studioZoomMode3D') },
                        ]}
                      />
                    </SettingRow>
                    <SettingRow label={t('recording.studioZoomPreset')} description={t('recording.studioZoomPresetDesc')}>
                      {(() => {
                        const presets = [
                          {
                            id: 'gentle',
                            label: t('recording.studioZoomPresetGentle'),
                            patch: {
                              studioZoomFactor: 1.32,
                              studioZoomPacing: 0.32,
                              studioZoomSensitivity: 0.32,
                              studioFocusSpotlightDim: 0.18,
                              studioLockCameraHold: true,
                            },
                          },
                          {
                            id: 'balanced',
                            label: t('recording.studioZoomPresetBalanced'),
                            patch: {
                              studioZoomFactor: 1.60,
                              studioZoomPacing: 0.55,
                              studioZoomSensitivity: 0.60,
                              studioFocusSpotlightDim: 0.10,
                              studioLockCameraHold: true,
                            },
                          },
                          {
                            id: 'dynamic',
                            label: t('recording.studioZoomPresetDynamic'),
                            patch: {
                              studioZoomFactor: 1.95,
                              studioZoomPacing: 0.82,
                              studioZoomSensitivity: 0.88,
                              studioFocusSpotlightDim: 0.0,
                              studioLockCameraHold: false,
                            },
                          },
                        ];
                        const curZoom = recording.studioZoomFactor ?? 1.32;
                        const curPacing = recording.studioZoomPacing ?? 0.32;
                        const curSens = recording.studioZoomSensitivity ?? 0.32;
                        const curDim = recording.studioFocusSpotlightDim ?? 0.18;
                        const curLock = recording.studioLockCameraHold ?? true;
                        return (
                          <div className="uikit-segmented" role="group" aria-label={t('recording.studioZoomPreset')}>
                            {presets.map((p) => {
                              const active =
                                Math.abs(curZoom - p.patch.studioZoomFactor) <= 0.045 &&
                                Math.abs(curPacing - p.patch.studioZoomPacing) <= 0.045 &&
                                Math.abs(curSens - p.patch.studioZoomSensitivity) <= 0.045 &&
                                Math.abs(curDim - p.patch.studioFocusSpotlightDim) <= 0.035 &&
                                curLock === p.patch.studioLockCameraHold;
                              return (
                                <button
                                  key={p.id}
                                  type="button"
                                  className={`uikit-segmented__btn${active ? ' uikit-segmented__btn--active' : ''}`}
                                  aria-pressed={active}
                                  onClick={() => updateRecordingPatch(p.patch)}
                                >
                                  {p.label}
                                </button>
                              );
                            })}
                          </div>
                        );
                      })()}
                    </SettingRow>
                    <Toggle
                      id="record-typing-auto-zoom"
                      label={t('recording.typingAutoZoom')}
                      description={t('recording.typingAutoZoomDesc')}
                      checked={recording.typingAutoZoom ?? false}
                      onChange={(v) => updateRecording('typingAutoZoom', v)}
                    />
                  </SubSettingGroup>
                )}
                <Toggle
                  id="record-studio-smooth-cursor"
                  label={t('recording.studioSmoothCursor')}
                  description={t('recording.studioSmoothCursorDesc')}
                  checked={recording.studioSmoothCursor ?? true}
                  onChange={(v) => updateRecording('studioSmoothCursor', v)}
                />
                <Toggle
                  id="record-studio-auto-frame"
                  label={t('recording.studioAutoFrame')}
                  description={t('recording.studioAutoFrameDesc')}
                  checked={recording.studioAutoFrame ?? true}
                  onChange={(v) => updateRecording('studioAutoFrame', v)}
                />
                <Toggle
                  id="record-studio-captions"
                  label={t('recording.studioAutoCaptions')}
                  description={
                    recording.captureMicrophone
                      ? t('recording.studioAutoCaptionsDesc')
                      : t('capture.subtitleNeedsMicHint')
                  }
                  checked={Boolean(recording.captureMicrophone && (recording.studioAutoCaptions ?? false))}
                  disabled={!recording.captureMicrophone}
                  onChange={(v) => updateRecording('studioAutoCaptions', v)}
                />
              </SubSettingGroup>
            )}
          </Card>
        </SettingGroup>

        <SettingGroup title={t('capture.watermarkSectionTitle')} icon={<ShieldCheck size={18} />}>
          <Card>
            <Toggle
              id="capture-watermark-enabled"
              label={t('capture.watermarkEnable')}
              description={
                capture.watermarkPolicyForced
                  ? t('capture.watermarkPolicyLockedDesc')
                  : t('capture.watermarkEnableDesc')
              }
              checked={Boolean(capture.watermarkEnabled || capture.watermarkPolicyForced)}
              disabled={Boolean(capture.watermarkPolicyForced)}
              onChange={(v) => updateCapture('watermarkEnabled', v)}
            />
            {(capture.watermarkEnabled || capture.watermarkPolicyForced) && (
              <SubSettingGroup>
                <SettingRow label={t('capture.watermarkMode')} description={t('capture.watermarkModeDesc')}>
                  <Select
                    id="capture-watermark-mode"
                    value={String(capture.watermarkMode ?? 2)}
                    disabled={Boolean(capture.watermarkPolicyForced)}
                    onChange={handleWatermarkModeChange}
                    options={[
                      { value: '2', label: t('capture.watermarkModeTiled') },
                      { value: '0', label: t('capture.watermarkModeImage') },
                      { value: '1', label: t('capture.watermarkModeCornerText') },
                    ]}
                  />
                </SettingRow>
                {(capture.watermarkMode ?? 2) === 0 ? (
                  <SettingRow label={t('capture.watermarkImage')} description={t('capture.watermarkImageDesc')}>
                    <div className="capture-page__inline-actions">
                      <TextInput
                        id="capture-watermark-image-path"
                        value={capture.watermarkImagePath || ''}
                        placeholder={t('capture.watermarkImagePlaceholder')}
                        readOnly
                        onChange={() => {}}
                      />
                      <Button
                        variant="ghost"
                        disabled={Boolean(capture.watermarkPolicyForced)}
                        onClick={() => void handlePickWatermarkImage()}
                      >
                        {t('capture.watermarkPickImage')}
                      </Button>
                    </div>
                  </SettingRow>
                ) : (
                  <SettingRow
                    label={t('capture.watermarkText')}
                    description={t('capture.watermarkTextDesc')}
                    layout="vertical"
                  >
                    <div className="capture-page__watermark-stack">
                      <TextInput
                        id="capture-watermark-text"
                        value={capture.watermarkText ?? ''}
                        disabled={Boolean(capture.watermarkPolicyForced)}
                        onChange={(v) => updateCapture('watermarkText', v)}
                      />
                      <div className="capture-page__token-bar">
                        {watermarkTokenEntries.map(([tok, label]) => (
                          <button
                            key={tok}
                            type="button"
                            className="uikit-token-chip"
                            disabled={Boolean(capture.watermarkPolicyForced)}
                            onClick={() => handleInsertWatermarkToken(tok)}
                          >
                            <span>{label}</span>
                            <span className="uikit-token-chip__code">{tok}</span>
                          </button>
                        ))}
                        <Button
                          variant="secondary"
                          disabled={Boolean(capture.watermarkPolicyForced)}
                          onClick={handleApplyDualLineWatermarkPreset}
                        >
                          <span>{t('capture.watermarkPresetDualLine')}</span>
                        </Button>
                      </div>
                    </div>
                  </SettingRow>
                )}
                {(capture.watermarkMode ?? 2) !== 2 && (
                  <SettingRow label={t('capture.watermarkAnchor')} description={t('capture.watermarkAnchorDesc')}>
                    <Select
                      id="capture-watermark-anchor"
                      value={String(Math.min(4, Math.max(0, capture.watermarkAnchor ?? 3)))}
                      disabled={Boolean(capture.watermarkPolicyForced)}
                      onChange={(v) => updateCapture('watermarkAnchor', parseInt(v, 10))}
                      options={[
                        { value: '0', label: t('capture.watermarkAnchorTopLeft') },
                        { value: '1', label: t('capture.watermarkAnchorTopRight') },
                        { value: '2', label: t('capture.watermarkAnchorBottomLeft') },
                        { value: '3', label: t('capture.watermarkAnchorBottomRight') },
                        { value: '4', label: t('capture.watermarkAnchorCenter') },
                      ]}
                    />
                  </SettingRow>
                )}
                <SettingRow label={t('capture.watermarkScale')} description={t('capture.watermarkScaleDesc')}>
                  <Select
                    id="capture-watermark-scale"
                    value={String(Math.round((capture.watermarkScale ?? 1.0) * 100) / 100)}
                    disabled={Boolean(capture.watermarkPolicyForced)}
                    onChange={(v) => updateCapture('watermarkScale', parseFloat(v))}
                    options={watermarkScaleOptions(capture.watermarkScale ?? 1.0)}
                  />
                </SettingRow>
                <SettingRow label={t('capture.watermarkOpacity')} description={t('capture.watermarkOpacityDesc')}>
                  <Select
                    id="capture-watermark-opacity"
                    value={String(Math.round((capture.watermarkOpacity ?? 0.16) * 100) / 100)}
                    disabled={Boolean(capture.watermarkPolicyForced)}
                    onChange={(v) => updateCapture('watermarkOpacity', parseFloat(v))}
                    options={watermarkOpacityOptions(capture.watermarkOpacity ?? 0.16)}
                  />
                </SettingRow>
              </SubSettingGroup>
            )}
          </Card>

          <Card>
            <Toggle
              id="record-studio-watermark-enabled"
              label={t('recording.studioWatermarkEnable')}
              description={
                recording.studioWatermarkPolicyForced
                  ? t('capture.watermarkPolicyLockedDesc')
                  : t('recording.studioWatermarkEnableDesc')
              }
              checked={Boolean(recording.studioWatermarkEnabled || recording.studioWatermarkPolicyForced)}
              disabled={Boolean(recording.studioWatermarkPolicyForced)}
              onChange={(v) => updateRecording('studioWatermarkEnabled', v)}
            />
            {(recording.studioWatermarkEnabled || recording.studioWatermarkPolicyForced) && (
              <SubSettingGroup>
                <SettingRow label={t('capture.watermarkMode')} description={t('capture.watermarkModeDesc')}>
                  <div className="capture-page__inline-actions">
                    <Select
                      id="record-studio-watermark-mode"
                      value={String(recording.studioWatermarkMode ?? 0)}
                      disabled={Boolean(recording.studioWatermarkPolicyForced)}
                      onChange={handleStudioWatermarkModeChange}
                      options={[
                        { value: '0', label: t('capture.watermarkModeImage') },
                        { value: '1', label: t('capture.watermarkModeCornerText') },
                        { value: '2', label: t('capture.watermarkModeTiled') },
                      ]}
                    />
                    {!recording.studioWatermarkPolicyForced && (
                      <Button variant="ghost" onClick={handleSyncStudioWatermarkFromCapture}>
                        {t('recording.studioWatermarkSyncBtn')}
                      </Button>
                    )}
                  </div>
                </SettingRow>
                {(recording.studioWatermarkMode ?? 0) === 0 ? (
                  <SettingRow label={t('capture.watermarkImage')} description={t('capture.watermarkImageDesc')}>
                    <div className="capture-page__inline-actions">
                      <TextInput
                        id="record-studio-watermark-image"
                        value={recording.studioWatermarkImagePath || ''}
                        placeholder={t('capture.watermarkImagePlaceholder')}
                        readOnly
                        onChange={() => {}}
                      />
                      <Button
                        variant="ghost"
                        disabled={Boolean(recording.studioWatermarkPolicyForced)}
                        onClick={() => void handlePickStudioWatermarkImage()}
                      >
                        {t('capture.watermarkPickImage')}
                      </Button>
                    </div>
                  </SettingRow>
                ) : (
                  <SettingRow
                    label={t('capture.watermarkText')}
                    description={t('capture.watermarkTextDesc')}
                    layout="vertical"
                  >
                    <div className="capture-page__watermark-stack">
                      <TextInput
                        id="record-studio-watermark-text"
                        value={recording.studioWatermarkText ?? ''}
                        disabled={Boolean(recording.studioWatermarkPolicyForced)}
                        onChange={(v) => updateRecording('studioWatermarkText', v)}
                      />
                      <div className="capture-page__token-bar">
                        {watermarkTokenEntries.map(([tok, label]) => (
                          <button
                            key={tok}
                            type="button"
                            className="uikit-token-chip"
                            disabled={Boolean(recording.studioWatermarkPolicyForced)}
                            onClick={() => handleInsertStudioWatermarkToken(tok)}
                          >
                            <span>{label}</span>
                            <span className="uikit-token-chip__code">{tok}</span>
                          </button>
                        ))}
                        <Button
                          variant="secondary"
                          disabled={Boolean(recording.studioWatermarkPolicyForced)}
                          onClick={handleApplyDualLineStudioWatermarkPreset}
                        >
                          <span>{t('capture.watermarkPresetDualLine')}</span>
                        </Button>
                      </div>
                    </div>
                  </SettingRow>
                )}
                {(recording.studioWatermarkMode ?? 0) !== 2 && (
                  <SettingRow label={t('capture.watermarkAnchor')} description={t('capture.watermarkAnchorDesc')}>
                    <Select
                      id="record-studio-watermark-anchor"
                      value={String(Math.min(5, Math.max(0, recording.studioWatermarkAnchor ?? 3)))}
                      disabled={Boolean(recording.studioWatermarkPolicyForced)}
                      onChange={(v) => updateRecording('studioWatermarkAnchor', parseInt(v, 10))}
                      options={[
                        { value: '0', label: t('capture.watermarkAnchorTopLeft') },
                        { value: '1', label: t('capture.watermarkAnchorTopRight') },
                        { value: '2', label: t('capture.watermarkAnchorBottomLeft') },
                        { value: '3', label: t('capture.watermarkAnchorBottomRight') },
                        { value: '4', label: t('capture.watermarkAnchorCenter') },
                        { value: '5', label: t('recording.studioWatermarkAnchorCustom') },
                      ]}
                    />
                  </SettingRow>
                )}
                <SettingRow label={t('capture.watermarkScale')} description={t('capture.watermarkScaleDesc')}>
                  <Select
                    id="record-studio-watermark-scale"
                    value={String(Math.round((recording.studioWatermarkScale ?? 1.0) * 100) / 100)}
                    disabled={Boolean(recording.studioWatermarkPolicyForced)}
                    onChange={(v) => updateRecording('studioWatermarkScale', parseFloat(v))}
                    options={watermarkScaleOptions(recording.studioWatermarkScale ?? 1.0)}
                  />
                </SettingRow>
                <SettingRow label={t('capture.watermarkOpacity')} description={t('capture.watermarkOpacityDesc')}>
                  <Select
                    id="record-studio-watermark-opacity"
                    value={String(Math.round((recording.studioWatermarkOpacity ?? 0.88) * 100) / 100)}
                    disabled={Boolean(recording.studioWatermarkPolicyForced)}
                    onChange={(v) => updateRecording('studioWatermarkOpacity', parseFloat(v))}
                    options={watermarkOpacityOptions(recording.studioWatermarkOpacity ?? 0.88)}
                  />
                </SettingRow>
              </SubSettingGroup>
            )}
          </Card>
        </SettingGroup>
      </div>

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
          <p className="capture-page__exclusion-modal-desc">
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
