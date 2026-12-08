import { useEffect, useMemo, useState, type FC, type ReactNode } from 'react';
import {
  ArrowUpRight,
  Cpu,
  Gauge,
  HardDrive,
  Image as ImageIcon,
  Layers,
  MemoryStick,
  Monitor,
  Power,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Badge, Button, Card, CodeBadge, SettingGroup } from '../components/UIKit';
import type { NavId } from '../config/routes';
import { emitDeepNavigation, type AnyPageSubTab } from '../config/settingsSearchIndex';
import { bridgeRequest } from '../hooks/useBridge';
import './PerformancePage.css';

export interface PerformancePageProps {
  onNavigate?: (nav: NavId) => void;
}

type PolicyMechanism =
  | 'on_demand'
  | 'budget_cap'
  | 'instant_release'
  | 'timed_reclaim'
  | 'kernel_guard';

type FilterMechanism = 'all' | PolicyMechanism;

type HardwareMemoryTier = 'constrained' | 'balanced' | 'high_capacity';
type HardwareStorageType = 'ssd' | 'hdd';
type HardwareOsGeneration = 'win11' | 'win10';
type HardwareGpuClass = 'discrete' | 'integrated' | 'software';

export interface ResourceProfileHardware {
  memoryTier: HardwareMemoryTier;
  totalMemoryGB: number;
  storageType: HardwareStorageType;
  appDataOnHdd: boolean;
  osGeneration: HardwareOsGeneration;
  osBuildNumber: number;
  isRemoteSession: boolean;
  gpuClass: HardwareGpuClass;
  dedicatedVramMB: number;
  reducedWebViewGpuEffects: boolean;
}

export interface ResourceProfileBudgets {
  pinHotPixelBudgetMB: number;
  pinWarmCompressIdleSec: number;
  pinAutoWarmupMaxMP: number;
  pinAutoWarmupMaxActivePins: number;
  captureHistoryMaxMemoryMB: number;
  inpaintCacheMaxMB: number;
  inpaintUseDirectMlGpu: boolean;
  inpaintMaxInferSide: number;
  inpaintIdleUnloadSec: number;
  ocrWorkerSoftTrimSec: number;
  ocrWorkerIdleExitSec: number;
  deepOcrIdleUnloadSec: number;
  settingsIdleDestroyMin: number;
  settingsIdleDestroySsdMin: number;
  settingsIdleDestroyHddMin: number;
  clipboardSuspendSec: number;
  clipboardIdleDestroyMin: number;
  clipboardThumbMaxEdgePx: number;
  quickLookSuspendSec: number;
  quickLookIdleDestroySec: number;
  searchSuspendSec: number;
  searchIdleDestroyMin: number;
  searchHistoryMaxRecords: number;
  traySuspendSec: number;
  trayIdleDestroyMin: number;
  webViewEnvZeroRefReleaseSec: number;
  webViewDiskCacheMaxMB: number;
  webViewMediaCacheMaxMB: number;
  preloadTrayOnStartup: boolean;
  preloadSearchOnStartup: boolean;
  overlayCompositorIdleReleaseSec: number;
  idleTrimCooldownSec: number;
  idlePrivateWsWatermarkMB: number;
  idleTotalWsWatermarkMB: number;
  statsSaveIntervalSec: number;
  hddPagefileGuardActive: boolean;
}

export interface ResourceProfileResponse {
  hardware: ResourceProfileHardware;
  budgets: ResourceProfileBudgets;
}

const DEFAULT_RESOURCE_PROFILE: ResourceProfileResponse = {
  hardware: {
    memoryTier: 'balanced',
    totalMemoryGB: 16,
    storageType: 'ssd',
    appDataOnHdd: false,
    osGeneration: 'win11',
    osBuildNumber: 22631,
    isRemoteSession: false,
    gpuClass: 'integrated',
    dedicatedVramMB: 0,
    reducedWebViewGpuEffects: false,
  },
  budgets: {
    pinHotPixelBudgetMB: 224,
    pinWarmCompressIdleSec: 30,
    pinAutoWarmupMaxMP: 3.8,
    pinAutoWarmupMaxActivePins: 6,
    captureHistoryMaxMemoryMB: 32,
    inpaintCacheMaxMB: 20,
    inpaintUseDirectMlGpu: true,
    inpaintMaxInferSide: 384,
    inpaintIdleUnloadSec: 60,
    ocrWorkerSoftTrimSec: 45,
    ocrWorkerIdleExitSec: 180,
    deepOcrIdleUnloadSec: 120,
    settingsIdleDestroyMin: 3,
    settingsIdleDestroySsdMin: 3,
    settingsIdleDestroyHddMin: 45,
    clipboardSuspendSec: 25,
    clipboardIdleDestroyMin: 5,
    clipboardThumbMaxEdgePx: 360,
    quickLookSuspendSec: 15,
    quickLookIdleDestroySec: 90,
    searchSuspendSec: 25,
    searchIdleDestroyMin: 10,
    searchHistoryMaxRecords: 1000,
    traySuspendSec: 30,
    trayIdleDestroyMin: 3,
    webViewEnvZeroRefReleaseSec: 60,
    webViewDiskCacheMaxMB: 32,
    webViewMediaCacheMaxMB: 16,
    preloadTrayOnStartup: false,
    preloadSearchOnStartup: false,
    overlayCompositorIdleReleaseSec: 25,
    idleTrimCooldownSec: 60,
    idlePrivateWsWatermarkMB: 14,
    idleTotalWsWatermarkMB: 24,
    statsSaveIntervalSec: 180,
    hddPagefileGuardActive: false,
  },
};

function mergeResourceProfile(raw: unknown): ResourceProfileResponse {
  if (!raw || typeof raw !== 'object') return DEFAULT_RESOURCE_PROFILE;
  const obj = raw as Partial<ResourceProfileResponse>;
  return {
    hardware: {
      ...DEFAULT_RESOURCE_PROFILE.hardware,
      ...(obj.hardware && typeof obj.hardware === 'object' ? obj.hardware : {}),
    },
    budgets: {
      ...DEFAULT_RESOURCE_PROFILE.budgets,
      ...(obj.budgets && typeof obj.budgets === 'object' ? obj.budgets : {}),
    },
  };
}

interface LinkedGeneralSettings {
  autoReleaseSettingsMemory?: boolean;
}

interface LinkedSearchSettings {
  memoryMode?: string;
  idleTrimMinutes?: number;
  idleStopMinutes?: number;
  keepWindowResident?: boolean;
}

interface LinkedWindowManagerSettings {
  enabled?: boolean;
  running?: boolean;
  settings?: {
    features?: Record<string, boolean>;
  };
}

interface MemoryPolicyItem {
  id: string;
  title: string;
  desc: string;
  value: string;
  mechanism: PolicyMechanism;
  linkedSetting?: boolean;
  kernelLocked?: boolean;
  jumpTarget?: {
    navId: NavId;
    tabId?: AnyPageSubTab;
  };
}

interface MemoryPolicyLayer {
  id: string;
  title: string;
  icon: ReactNode;
  items: MemoryPolicyItem[];
}

export const PerformancePage: FC<PerformancePageProps> = ({ onNavigate }) => {
  const { t } = useTranslation();
  const [activeFilter, setActiveFilter] = useState<FilterMechanism>('all');
  const [resourceProfile, setResourceProfile] = useState<ResourceProfileResponse>(DEFAULT_RESOURCE_PROFILE);
  const [autoReleaseSettingsMemory, setAutoReleaseSettingsMemory] = useState<boolean>(true);
  const [searchPolicy, setSearchPolicy] = useState<{
    memoryMode: string;
    idleTrimMinutes: number;
    idleStopMinutes: number;
    keepWindowResident: boolean;
  }>({
    memoryMode: 'idle_trim',
    idleTrimMinutes: 2,
    idleStopMinutes: 30,
    keepWindowResident: false,
  });
  const [windowKitActive, setWindowKitActive] = useState<boolean>(false);

  // 初始化一次性并行拉取真实硬件画像与关联设置（纯只读映射，零后台轮询、零副作用）
  useEffect(() => {
    let cancelled = false;

    void Promise.allSettled([
      bridgeRequest<ResourceProfileResponse>('perf.getResourceProfile', undefined, { silent: true }),
      bridgeRequest<LinkedGeneralSettings>('general.getSettings', undefined, { silent: true }),
      bridgeRequest<LinkedSearchSettings>('search.getSettings', undefined, { silent: true }),
      bridgeRequest<LinkedWindowManagerSettings>('windowManager.getSettings', undefined, { silent: true }),
    ]).then(([profileRes, genRes, searchRes, wmRes]) => {
      if (cancelled) return;
      if (profileRes.status === 'fulfilled' && profileRes.value && typeof profileRes.value === 'object') {
        setResourceProfile(mergeResourceProfile(profileRes.value));
      }
      if (genRes.status === 'fulfilled' && genRes.value && typeof genRes.value === 'object') {
        setAutoReleaseSettingsMemory(genRes.value.autoReleaseSettingsMemory !== false);
      }
      if (searchRes.status === 'fulfilled' && searchRes.value && typeof searchRes.value === 'object') {
        setSearchPolicy((prev) => ({
          memoryMode: typeof searchRes.value.memoryMode === 'string' ? searchRes.value.memoryMode : prev.memoryMode,
          idleTrimMinutes:
            typeof searchRes.value.idleTrimMinutes === 'number' && searchRes.value.idleTrimMinutes > 0
              ? searchRes.value.idleTrimMinutes
              : prev.idleTrimMinutes,
          idleStopMinutes:
            typeof searchRes.value.idleStopMinutes === 'number' && searchRes.value.idleStopMinutes > 0
              ? searchRes.value.idleStopMinutes
              : prev.idleStopMinutes,
          keepWindowResident:
            typeof searchRes.value.keepWindowResident === 'boolean'
              ? searchRes.value.keepWindowResident
              : prev.keepWindowResident,
        }));
      }
      if (wmRes.status === 'fulfilled' && wmRes.value && typeof wmRes.value === 'object') {
        const enabled = Boolean(wmRes.value.enabled);
        const running = Boolean(wmRes.value.running);
        const featureValues = wmRes.value.settings?.features
          ? Object.values(wmRes.value.settings.features)
          : [];
        const hasAnyFeature = featureValues.some(Boolean);
        setWindowKitActive(running || (enabled && hasAnyFeature));
      }
    });

    return () => {
      cancelled = true;
    };
  }, []);

  const { hardware, budgets } = resourceProfile;

  const searchServiceScheduleText = useMemo((): string => {
    const mode = searchPolicy.memoryMode;
    if (mode === 'full_resident' || mode === 'resident' || mode === 'full') {
      return t('performancePage.itemSearchSvcValResident');
    }
    if (mode === 'idle_stop' || mode === 'stop') {
      return t('performancePage.itemSearchSvcValStop', { minutes: searchPolicy.idleStopMinutes });
    }
    return t('performancePage.itemSearchSvcValTrim', { minutes: searchPolicy.idleTrimMinutes });
  }, [searchPolicy.idleStopMinutes, searchPolicy.idleTrimMinutes, searchPolicy.memoryMode, t]);

  const ocrExitScheduleText = useMemo((): string => {
    const exitSec = budgets.ocrWorkerIdleExitSec;
    if (exitSec >= 60 && exitSec % 60 === 0) {
      return t('performancePage.itemOcrWorkerValMin', {
        softSec: budgets.ocrWorkerSoftTrimSec,
        exitMin: exitSec / 60,
      });
    }
    return t('performancePage.itemOcrWorkerValSec', {
      softSec: budgets.ocrWorkerSoftTrimSec,
      exitSec,
    });
  }, [budgets.ocrWorkerIdleExitSec, budgets.ocrWorkerSoftTrimSec, t]);

  const hardwareCards = useMemo(() => {
    const tierLabel =
      hardware.memoryTier === 'constrained'
        ? t('performancePage.hwTierConstrained')
        : hardware.memoryTier === 'high_capacity'
          ? t('performancePage.hwTierHighCapacity')
          : t('performancePage.hwTierBalanced');

    const storagePrimary =
      hardware.storageType === 'hdd'
        ? t('performancePage.hwStorageHdd')
        : hardware.appDataOnHdd
          ? t('performancePage.hwStorageHybrid')
          : t('performancePage.hwStorageSsd');

    const storageNote = budgets.hddPagefileGuardActive
      ? t('performancePage.hwStorageHddGuard')
      : hardware.appDataOnHdd
        ? t('performancePage.hwStorageHybridNote')
        : t('performancePage.hwStorageSsdNote');

    const osPrimary = hardware.isRemoteSession
      ? t('performancePage.hwOsRdp')
      : hardware.osGeneration === 'win11'
        ? t('performancePage.hwOsWin11')
        : t('performancePage.hwOsWin10');

    const osNote = hardware.reducedWebViewGpuEffects
      ? t('performancePage.hwOsReducedGpu')
      : t('performancePage.hwOsStandardGpu');

    const gpuPrimary =
      hardware.gpuClass === 'discrete'
        ? t('performancePage.hwGpuDiscrete')
        : hardware.gpuClass === 'integrated'
          ? t('performancePage.hwGpuIntegrated')
          : t('performancePage.hwGpuSoftware');

    const gpuNote = budgets.inpaintUseDirectMlGpu
      ? t('performancePage.hwGpuNoteDirectMl', { side: budgets.inpaintMaxInferSide })
      : t('performancePage.hwGpuNoteSafeCpu', { side: budgets.inpaintMaxInferSide });

    return [
      {
        id: 'hw-memory',
        icon: <MemoryStick size={14} className="perf-hw-card__icon" aria-hidden="true" />,
        label: t('performancePage.hwLabelMemory'),
        value: tierLabel,
        note: t('performancePage.hwMemoryDetail', { gb: hardware.totalMemoryGB }),
        accent: hardware.memoryTier === 'constrained' ? 'warning' : 'primary',
      },
      {
        id: 'hw-storage',
        icon: <HardDrive size={14} className="perf-hw-card__icon" aria-hidden="true" />,
        label: t('performancePage.hwLabelStorage'),
        value: storagePrimary,
        note: storageNote,
        accent: budgets.hddPagefileGuardActive ? 'warning' : 'normal',
      },
      {
        id: 'hw-os',
        icon: <Monitor size={14} className="perf-hw-card__icon" aria-hidden="true" />,
        label: t('performancePage.hwLabelOs'),
        value: osPrimary,
        note: osNote,
        accent: hardware.reducedWebViewGpuEffects ? 'info' : 'normal',
      },
      {
        id: 'hw-gpu',
        icon: <Cpu size={14} className="perf-hw-card__icon" aria-hidden="true" />,
        label: t('performancePage.hwLabelGpu'),
        value: gpuPrimary,
        note: gpuNote,
        accent: 'normal',
      },
    ];
  }, [budgets.hddPagefileGuardActive, budgets.inpaintMaxInferSide, budgets.inpaintUseDirectMlGpu, hardware, t]);

  const handleJump = (target: { navId: NavId; tabId?: AnyPageSubTab }) => {
    if (target.tabId) {
      emitDeepNavigation({ navId: target.navId, tabId: target.tabId });
    }
    onNavigate?.(target.navId);
  };

  const layers = useMemo<MemoryPolicyLayer[]>(() => [
    {
      id: 'isolation',
      title: t('performancePage.layerIsolation'),
      icon: <HardDrive size={14} className="perf-layer__icon" aria-hidden="true" />,
      items: [
        {
          id: 'search-svc',
          title: t('performancePage.itemSearchSvcTitle'),
          desc: t('performancePage.itemSearchSvcDesc', {
            maxRecords: budgets.searchHistoryMaxRecords,
          }),
          value: searchServiceScheduleText,
          mechanism: 'on_demand',
          linkedSetting: true,
          jumpTarget: { navId: 'search', tabId: 'status' },
        },
        {
          id: 'window-kit',
          title: t('performancePage.itemWindowKitTitle'),
          desc: t('performancePage.itemWindowKitDesc'),
          value: windowKitActive
            ? t('performancePage.itemWindowKitValActive')
            : t('performancePage.itemWindowKitValOff'),
          mechanism: 'on_demand',
          linkedSetting: true,
          jumpTarget: { navId: 'window_manager' },
        },
        {
          id: 'short-workers',
          title: t('performancePage.itemShortWorkersTitle'),
          desc: t('performancePage.itemShortWorkersDesc'),
          value: t('performancePage.itemShortWorkersVal'),
          mechanism: 'instant_release',
        },
        {
          id: 'modular-plugins',
          title: t('performancePage.itemModularPluginsTitle'),
          desc: t('performancePage.itemModularPluginsDesc'),
          value: t('performancePage.itemModularPluginsVal'),
          mechanism: 'on_demand',
          jumpTarget: { navId: 'plugins' },
        },
      ],
    },
    {
      id: 'media-budget',
      title: t('performancePage.layerMediaBudget'),
      icon: <ImageIcon size={14} className="perf-layer__icon" aria-hidden="true" />,
      items: [
        {
          id: 'pin-pixel-pool',
          title: t('performancePage.itemPinPixelPoolTitle'),
          desc: t('performancePage.itemPinPixelPoolDesc', {
            capMB: budgets.pinHotPixelBudgetMB,
            idleSec: budgets.pinWarmCompressIdleSec,
          }),
          value: t('performancePage.itemPinPixelPoolVal', {
            capMB: budgets.pinHotPixelBudgetMB,
            idleSec: budgets.pinWarmCompressIdleSec,
          }),
          mechanism: 'budget_cap',
          jumpTarget: { navId: 'capture', tabId: 'pin_region' },
        },
        {
          id: 'pin-ocr-queue',
          title: t('performancePage.itemPinOcrQueueTitle'),
          desc: t('performancePage.itemPinOcrQueueDesc', {
            maxMP: budgets.pinAutoWarmupMaxMP,
            maxPins: budgets.pinAutoWarmupMaxActivePins,
          }),
          value: t('performancePage.itemPinOcrQueueVal', {
            maxMP: budgets.pinAutoWarmupMaxMP,
            maxPins: budgets.pinAutoWarmupMaxActivePins,
          }),
          mechanism: 'budget_cap',
          jumpTarget: { navId: 'capture', tabId: 'pin_region' },
        },
        {
          id: 'capture-history',
          title: t('performancePage.itemCaptureHistoryTitle'),
          desc: t('performancePage.itemCaptureHistoryDesc', {
            capMB: budgets.captureHistoryMaxMemoryMB,
          }),
          value: t('performancePage.itemCaptureHistoryVal', {
            capMB: budgets.captureHistoryMaxMemoryMB,
          }),
          mechanism: 'budget_cap',
          jumpTarget: { navId: 'history' },
        },
        {
          id: 'clipboard-store',
          title: t('performancePage.itemClipboardStoreTitle'),
          desc: t('performancePage.itemClipboardStoreDesc', {
            thumbPx: budgets.clipboardThumbMaxEdgePx,
          }),
          value: t('performancePage.itemClipboardStoreVal', {
            thumbPx: budgets.clipboardThumbMaxEdgePx,
          }),
          mechanism: 'budget_cap',
          jumpTarget: { navId: 'clipboard' },
        },
      ],
    },
    {
      id: 'webview',
      title: t('performancePage.layerWebView'),
      icon: <Layers size={14} className="perf-layer__icon" aria-hidden="true" />,
      items: [
        {
          id: 'webview-shared-env',
          title: t('performancePage.itemWebViewSharedEnvTitle'),
          desc: t('performancePage.itemWebViewSharedEnvDesc', {
            releaseSec: budgets.webViewEnvZeroRefReleaseSec,
            diskMB: budgets.webViewDiskCacheMaxMB,
            mediaMB: budgets.webViewMediaCacheMaxMB,
          }),
          value: t('performancePage.itemWebViewSharedEnvVal', {
            releaseSec: budgets.webViewEnvZeroRefReleaseSec,
            diskMB: budgets.webViewDiskCacheMaxMB,
            mediaMB: budgets.webViewMediaCacheMaxMB,
          }),
          mechanism: 'timed_reclaim',
        },
        {
          id: 'settings-wnd',
          title: t('performancePage.itemSettingsTitle'),
          desc: t('performancePage.itemSettingsDesc', {
            ssdMin: budgets.settingsIdleDestroySsdMin,
            hddMin: budgets.settingsIdleDestroyHddMin,
          }),
          value: autoReleaseSettingsMemory
            ? t('performancePage.itemSettingsValEnabled', {
                activeMin: budgets.settingsIdleDestroyMin,
                ssdMin: budgets.settingsIdleDestroySsdMin,
                hddMin: budgets.settingsIdleDestroyHddMin,
              })
            : t('performancePage.itemSettingsValDisabled'),
          mechanism: 'timed_reclaim',
          linkedSetting: true,
          jumpTarget: { navId: 'general' },
        },
        {
          id: 'search-wnd',
          title: t('performancePage.itemSearchWndTitle'),
          desc: t('performancePage.itemSearchWndDesc', {
            suspendSec: budgets.searchSuspendSec,
            destroyMin: budgets.searchIdleDestroyMin,
          }),
          value: searchPolicy.keepWindowResident
            ? t('performancePage.itemSearchWndValResident', {
                suspendSec: budgets.searchSuspendSec,
              })
            : t('performancePage.itemSearchWndVal', {
                suspendSec: budgets.searchSuspendSec,
                destroyMin: budgets.searchIdleDestroyMin,
              }),
          mechanism: 'timed_reclaim',
          linkedSetting: true,
          jumpTarget: { navId: 'search' },
        },
        {
          id: 'tray-wnd',
          title: t('performancePage.itemTrayWndTitle'),
          desc: t('performancePage.itemTrayWndDesc', {
            suspendSec: budgets.traySuspendSec,
            destroyMin: budgets.trayIdleDestroyMin,
          }),
          value: t('performancePage.itemTrayWndVal', {
            suspendSec: budgets.traySuspendSec,
            destroyMin: budgets.trayIdleDestroyMin,
          }),
          mechanism: 'timed_reclaim',
        },
        {
          id: 'clipboard-wnd',
          title: t('performancePage.itemClipboardTitle'),
          desc: t('performancePage.itemClipboardDesc', {
            suspendSec: budgets.clipboardSuspendSec,
            destroyMin: budgets.clipboardIdleDestroyMin,
          }),
          value: t('performancePage.itemClipboardVal', {
            suspendSec: budgets.clipboardSuspendSec,
            destroyMin: budgets.clipboardIdleDestroyMin,
          }),
          mechanism: 'timed_reclaim',
          jumpTarget: { navId: 'clipboard' },
        },
        {
          id: 'quicklook-wnd',
          title: t('performancePage.itemQuickLookTitle'),
          desc: t('performancePage.itemQuickLookDesc', {
            suspendSec: budgets.quickLookSuspendSec,
            destroySec: budgets.quickLookIdleDestroySec,
          }),
          value: t('performancePage.itemQuickLookVal', {
            suspendSec: budgets.quickLookSuspendSec,
            destroySec: budgets.quickLookIdleDestroySec,
          }),
          mechanism: 'timed_reclaim',
          jumpTarget: { navId: 'plugins' },
        },
      ],
    },
    {
      id: 'ai-models',
      title: t('performancePage.layerAiModels'),
      icon: <Cpu size={14} className="perf-layer__icon" aria-hidden="true" />,
      items: [
        {
          id: 'ocr-worker',
          title: t('performancePage.itemOcrWorkerTitle'),
          desc: t('performancePage.itemOcrWorkerDesc', {
            softSec: budgets.ocrWorkerSoftTrimSec,
          }),
          value: ocrExitScheduleText,
          mechanism: 'timed_reclaim',
          jumpTarget: { navId: 'ocr', tabId: 'models' },
        },
        {
          id: 'deep-ocr',
          title: t('performancePage.itemDeepOcrTitle'),
          desc: t('performancePage.itemDeepOcrDesc', {
            unloadSec: budgets.deepOcrIdleUnloadSec,
          }),
          value: t('performancePage.itemDeepOcrVal', {
            unloadSec: budgets.deepOcrIdleUnloadSec,
          }),
          mechanism: 'timed_reclaim',
        },
        {
          id: 'migan',
          title: t('performancePage.itemMiganTitle'),
          desc: t('performancePage.itemMiganDesc', {
            unloadSec: budgets.inpaintIdleUnloadSec,
            cacheMB: budgets.inpaintCacheMaxMB,
          }),
          value: budgets.inpaintUseDirectMlGpu
            ? t('performancePage.itemMiganValGpu', {
                side: budgets.inpaintMaxInferSide,
                unloadSec: budgets.inpaintIdleUnloadSec,
                cacheMB: budgets.inpaintCacheMaxMB,
              })
            : t('performancePage.itemMiganValCpu', {
                side: budgets.inpaintMaxInferSide,
                unloadSec: budgets.inpaintIdleUnloadSec,
                cacheMB: budgets.inpaintCacheMaxMB,
              }),
          mechanism: 'timed_reclaim',
        },
      ],
    },
    {
      id: 'gpu-overlays',
      title: t('performancePage.layerGpuOverlays'),
      icon: <Sparkles size={14} className="perf-layer__icon" aria-hidden="true" />,
      items: [
        {
          id: 'gesture-trail',
          title: t('performancePage.itemGestureTrailTitle'),
          desc: t('performancePage.itemGestureTrailDesc', {
            idleSec: budgets.overlayCompositorIdleReleaseSec,
          }),
          value: t('performancePage.itemGestureTrailVal', {
            idleSec: budgets.overlayCompositorIdleReleaseSec,
          }),
          mechanism: 'timed_reclaim',
          jumpTarget: { navId: 'gesture', tabId: 'appearance' },
        },
        {
          id: 'mouse-dcomp',
          title: t('performancePage.itemMouseDcompTitle'),
          desc: t('performancePage.itemMouseDcompDesc', {
            idleSec: budgets.overlayCompositorIdleReleaseSec,
          }),
          value: t('performancePage.itemMouseDcompVal', {
            idleSec: budgets.overlayCompositorIdleReleaseSec,
          }),
          mechanism: 'timed_reclaim',
          jumpTarget: { navId: 'spotlight' },
        },
        {
          id: 'instant-overlays',
          title: t('performancePage.itemInstantOverlaysTitle'),
          desc: t('performancePage.itemInstantOverlaysDesc'),
          value: t('performancePage.itemInstantOverlaysVal'),
          mechanism: 'instant_release',
        },
      ],
    },
    {
      id: 'kernel-guard',
      title: t('performancePage.layerKernelGuard'),
      icon: <ShieldAlert size={14} className="perf-layer__icon" aria-hidden="true" />,
      items: [
        {
          id: 'watermark-guard',
          title: t('performancePage.itemWatermarkGuardTitle'),
          desc: t('performancePage.itemWatermarkGuardDesc', {
            privMB: budgets.idlePrivateWsWatermarkMB,
            totalMB: budgets.idleTotalWsWatermarkMB,
          }),
          value: t('performancePage.itemWatermarkGuardVal', {
            cooldownSec: budgets.idleTrimCooldownSec,
            privMB: budgets.idlePrivateWsWatermarkMB,
            totalMB: budgets.idleTotalWsWatermarkMB,
          }),
          mechanism: 'kernel_guard',
          kernelLocked: true,
        },
        {
          id: 'heap-guard',
          title: t('performancePage.itemHeapGuardTitle'),
          desc: t('performancePage.itemHeapGuardDesc', {
            statsSec: budgets.statsSaveIntervalSec,
          }),
          value: budgets.hddPagefileGuardActive
            ? t('performancePage.itemHeapGuardValHdd', {
                statsSec: budgets.statsSaveIntervalSec,
              })
            : t('performancePage.itemHeapGuardVal', {
                statsSec: budgets.statsSaveIntervalSec,
              }),
          mechanism: 'kernel_guard',
          kernelLocked: true,
        },
      ],
    },
  ], [autoReleaseSettingsMemory, budgets, ocrExitScheduleText, searchPolicy.keepWindowResident, searchServiceScheduleText, t, windowKitActive]);

  const mechanismCounts = useMemo(() => {
    const counts: Record<FilterMechanism, number> = {
      all: 0,
      on_demand: 0,
      budget_cap: 0,
      instant_release: 0,
      timed_reclaim: 0,
      kernel_guard: 0,
    };
    for (const layer of layers) {
      for (const item of layer.items) {
        counts.all += 1;
        counts[item.mechanism] += 1;
      }
    }
    return counts;
  }, [layers]);

  const mechanismLabels = useMemo<Record<PolicyMechanism, string>>(() => ({
    on_demand: t('performancePage.mechOnDemand'),
    budget_cap: t('performancePage.mechBudgetCap'),
    instant_release: t('performancePage.mechInstantRelease'),
    timed_reclaim: t('performancePage.mechTimedReclaim'),
    kernel_guard: t('performancePage.mechKernelGuard'),
  }), [t]);

  const filterOptions = useMemo<Array<{ id: FilterMechanism; label: string }>>(() => [
    { id: 'all', label: t('performancePage.filterAll') },
    { id: 'on_demand', label: t('performancePage.mechOnDemand') },
    { id: 'budget_cap', label: t('performancePage.mechBudgetCap') },
    { id: 'instant_release', label: t('performancePage.mechInstantRelease') },
    { id: 'timed_reclaim', label: t('performancePage.mechTimedReclaim') },
    { id: 'kernel_guard', label: t('performancePage.mechKernelGuard') },
  ], [t]);

  const visibleLayers = useMemo(() => {
    if (activeFilter === 'all') return layers;
    return layers
      .map((layer) => ({
        ...layer,
        items: layer.items.filter((item) => item.mechanism === activeFilter),
      }))
      .filter((layer) => layer.items.length > 0);
  }, [activeFilter, layers]);

  const pillars = useMemo(() => [
    {
      id: 'zero-idle',
      icon: <Power size={15} className="perf-pillar__icon" aria-hidden="true" />,
      title: t('performancePage.pillarZeroIdleTitle'),
      desc: t('performancePage.pillarZeroIdleDesc'),
    },
    {
      id: 'bounded-peak',
      icon: <Gauge size={15} className="perf-pillar__icon" aria-hidden="true" />,
      title: t('performancePage.pillarBoundedPeakTitle'),
      desc: t('performancePage.pillarBoundedPeakDesc', {
        pinCapMB: budgets.pinHotPixelBudgetMB,
        pinIdleSec: budgets.pinWarmCompressIdleSec,
        historyCapMB: budgets.captureHistoryMaxMemoryMB,
      }),
    },
    {
      id: 'cold-path',
      icon: <ShieldCheck size={15} className="perf-pillar__icon" aria-hidden="true" />,
      title: t('performancePage.pillarColdPathTitle'),
      desc: t('performancePage.pillarColdPathDesc', {
        privMB: budgets.idlePrivateWsWatermarkMB,
      }),
    },
  ], [budgets.captureHistoryMaxMemoryMB, budgets.idlePrivateWsWatermarkMB, budgets.pinHotPixelBudgetMB, budgets.pinWarmCompressIdleSec, t]);

  return (
    <div className="perf-page">
      {/* 全链路内存治理与跨硬件自适应透明总览（纯只读透明看板，零后台轮询） */}
      <SettingGroup title={t('performancePage.lifecycleGroup')} icon={<Cpu size={20} strokeWidth={2.2} />}>
        <Card
          subtitle={t('performancePage.lifecycleSubtitle')}
          headerAction={<Badge text={t('performancePage.badgeReadonly')} variant="muted" />}
        >
          <div className="perf-lifecycle">
            {/* 本机跨硬件自适应档案横幅（SSOT 实时映射当前设备档位） */}
            <div className="perf-hw-section" aria-label={t('performancePage.hwSectionAria')}>
              <div className="perf-hw-section__header">
                <span className="perf-hw-section__title">{t('performancePage.hwSectionTitle')}</span>
                <span className="perf-hw-section__hint">{t('performancePage.hwSectionHint')}</span>
              </div>
              <div className="perf-hw-grid">
                {hardwareCards.map((card) => (
                  <div
                    key={card.id}
                    className={`perf-hw-card perf-hw-card--${card.accent}`}
                  >
                    <div className="perf-hw-card__label-row">
                      {card.icon}
                      <span className="perf-hw-card__label">{card.label}</span>
                    </div>
                    <span className="perf-hw-card__value">{card.value}</span>
                    <span className="perf-hw-card__note">{card.note}</span>
                  </div>
                ))}
              </div>
            </div>

            {/* 顶部 3 项核心内存预期摘要 */}
            <div className="perf-pillars" aria-label={t('performancePage.pillarsAria')}>
              {pillars.map((pillar) => (
                <div key={pillar.id} className="perf-pillar">
                  <div className="perf-pillar__head">
                    {pillar.icon}
                    <span className="perf-pillar__title">{pillar.title}</span>
                  </div>
                  <p className="perf-pillar__desc">{pillar.desc}</p>
                </div>
              ))}
            </div>

            {/* 策略机制筛选药丸条 */}
            <div
              className="perf-filter-bar"
              role="tablist"
              aria-label={t('performancePage.filterAria')}
            >
              {filterOptions.map((option) => {
                const selected = activeFilter === option.id;
                return (
                  <button
                    key={option.id}
                    type="button"
                    role="tab"
                    aria-selected={selected}
                    className={`perf-filter-pill ${selected ? 'perf-filter-pill--active' : ''}`}
                    onClick={() => setActiveFilter(option.id)}
                  >
                    <span>{option.label}</span>
                    <span className="perf-filter-pill__count">{mechanismCounts[option.id]}</span>
                  </button>
                );
              })}
            </div>

            {/* 6 大架构层级全透明内存治理清单 */}
            {visibleLayers.map((layer) => (
              <div key={layer.id} className="perf-layer">
                <div className="perf-layer__header">
                  {layer.icon}
                  <h3 className="perf-layer__title">{layer.title}</h3>
                  <span className="perf-layer__count">{layer.items.length}</span>
                </div>
                <div className="perf-layer__list">
                  {layer.items.map((item) => (
                    <div
                      key={item.id}
                      className={`perf-schedule-row ${
                        item.kernelLocked ? 'perf-schedule-row--kernel-guard' : ''
                      }`}
                    >
                      <div className="perf-schedule-row__info">
                        <div className="perf-schedule-row__head">
                          <span className="perf-schedule-row__title">{item.title}</span>
                          <span
                            className={`perf-mech-tag perf-mech-tag--${item.mechanism}`}
                          >
                            {mechanismLabels[item.mechanism]}
                          </span>
                        </div>
                        <span className="perf-schedule-row__desc">{item.desc}</span>
                      </div>
                      <div className="perf-schedule-row__meta">
                        {item.linkedSetting && (
                          <Badge text={t('performancePage.badgeLinkedSetting')} variant="primary" />
                        )}
                        {item.kernelLocked && (
                          <Badge text={t('performancePage.badgeKernelLocked')} variant="warning" />
                        )}
                        <CodeBadge>{item.value}</CodeBadge>
                        {onNavigate && item.jumpTarget && (
                          <Button
                            variant="ghost"
                            size="sm"
                            className="perf-schedule-row__jump"
                            onClick={() => handleJump(item.jumpTarget!)}
                          >
                            <span>{t('performancePage.jumpToSetting')}</span>
                            <ArrowUpRight size={13} aria-hidden="true" />
                          </Button>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </Card>
      </SettingGroup>
    </div>
  );
};
