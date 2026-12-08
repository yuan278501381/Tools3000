/* @vitest-environment jsdom */

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { PerformancePage, type ResourceProfileResponse } from './PerformancePage';
import * as bridge from '../hooks/useBridge';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown> | string) => {
      if (typeof opts === 'object' && opts !== null) {
        const entries = Object.entries(opts)
          .filter(([k]) => k !== 'defaultValue')
          .map(([k, v]) => `${k}=${String(v)}`);
        if (entries.length > 0) {
          return `${key}(${entries.join(',')})`;
        }
        if (typeof opts.defaultValue === 'string') return opts.defaultValue;
      }
      if (typeof opts === 'string') return opts;
      return key;
    },
    i18n: { language: 'zh-CN' },
  }),
}));

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
  },
}));

const HIGH_CAPACITY_SSD_PROFILE: ResourceProfileResponse = {
  hardware: {
    memoryTier: 'high_capacity',
    totalMemoryGB: 32,
    storageType: 'ssd',
    appDataOnHdd: false,
    osGeneration: 'win11',
    osBuildNumber: 26100,
    isRemoteSession: false,
    gpuClass: 'discrete',
    dedicatedVramMB: 8192,
    reducedWebViewGpuEffects: false,
  },
  budgets: {
    pinHotPixelBudgetMB: 384,
    pinWarmCompressIdleSec: 45,
    pinAutoWarmupMaxMP: 4.5,
    pinAutoWarmupMaxActivePins: 8,
    captureHistoryMaxMemoryMB: 48,
    inpaintCacheMaxMB: 36,
    inpaintUseDirectMlGpu: true,
    inpaintMaxInferSide: 512,
    inpaintIdleUnloadSec: 150,
    ocrWorkerSoftTrimSec: 45,
    ocrWorkerIdleExitSec: 240,
    deepOcrIdleUnloadSec: 120,
    settingsIdleDestroyMin: 3,
    settingsIdleDestroySsdMin: 3,
    settingsIdleDestroyHddMin: 45,
    clipboardSuspendSec: 25,
    clipboardIdleDestroyMin: 10,
    clipboardThumbMaxEdgePx: 360,
    quickLookSuspendSec: 15,
    quickLookIdleDestroySec: 90,
    searchSuspendSec: 25,
    searchIdleDestroyMin: 20,
    searchHistoryMaxRecords: 1000,
    traySuspendSec: 30,
    trayIdleDestroyMin: 5,
    webViewEnvZeroRefReleaseSec: 90,
    webViewDiskCacheMaxMB: 32,
    webViewMediaCacheMaxMB: 16,
    preloadTrayOnStartup: false,
    preloadSearchOnStartup: false,
    overlayCompositorIdleReleaseSec: 45,
    idleTrimCooldownSec: 90,
    idlePrivateWsWatermarkMB: 18,
    idleTotalWsWatermarkMB: 30,
    statsSaveIntervalSec: 180,
    hddPagefileGuardActive: false,
  },
};

const CONSTRAINED_HDD_WIN10_PROFILE: ResourceProfileResponse = {
  hardware: {
    memoryTier: 'constrained',
    totalMemoryGB: 8,
    storageType: 'hdd',
    appDataOnHdd: true,
    osGeneration: 'win10',
    osBuildNumber: 19045,
    isRemoteSession: false,
    gpuClass: 'software',
    dedicatedVramMB: 0,
    reducedWebViewGpuEffects: true,
  },
  budgets: {
    pinHotPixelBudgetMB: 96,
    pinWarmCompressIdleSec: 15,
    pinAutoWarmupMaxMP: 2.1,
    pinAutoWarmupMaxActivePins: 3,
    captureHistoryMaxMemoryMB: 16,
    inpaintCacheMaxMB: 8,
    inpaintUseDirectMlGpu: false,
    inpaintMaxInferSide: 256,
    inpaintIdleUnloadSec: 75,
    ocrWorkerSoftTrimSec: 45,
    ocrWorkerIdleExitSec: 60,
    deepOcrIdleUnloadSec: 120,
    settingsIdleDestroyMin: 45,
    settingsIdleDestroySsdMin: 3,
    settingsIdleDestroyHddMin: 45,
    clipboardSuspendSec: 25,
    clipboardIdleDestroyMin: 8,
    clipboardThumbMaxEdgePx: 360,
    quickLookSuspendSec: 15,
    quickLookIdleDestroySec: 90,
    searchSuspendSec: 25,
    searchIdleDestroyMin: 15,
    searchHistoryMaxRecords: 1000,
    traySuspendSec: 30,
    trayIdleDestroyMin: 5,
    webViewEnvZeroRefReleaseSec: 180,
    webViewDiskCacheMaxMB: 32,
    webViewMediaCacheMaxMB: 16,
    preloadTrayOnStartup: false,
    preloadSearchOnStartup: false,
    overlayCompositorIdleReleaseSec: 15,
    idleTrimCooldownSec: 120,
    idlePrivateWsWatermarkMB: 14,
    idleTotalWsWatermarkMB: 24,
    statsSaveIntervalSec: 300,
    hddPagefileGuardActive: true,
  },
};

describe('PerformancePage (Hardware-Adaptive Memory Governance Matrix)', () => {
  let bridgeSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    vi.clearAllMocks();
    bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'perf.getResourceProfile') {
        return HIGH_CAPACITY_SSD_PROFILE;
      }
      if (method === 'general.getSettings') {
        return { autoReleaseSettingsMemory: false };
      }
      if (method === 'search.getSettings') {
        return { memoryMode: 'idle_stop', idleTrimMinutes: 5, idleStopMinutes: 45 };
      }
      if (method === 'windowManager.getSettings') {
        return {
          enabled: true,
          running: true,
          settings: { features: { snapZones: true } },
        };
      }
      return {};
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('renders hardware-adaptive profile and all 22 read-only policies across 6 layers without telemetry polling', async () => {
    const onNavigate = vi.fn();

    await act(async () => {
      render(<PerformancePage onNavigate={onNavigate} />);
    });

    // Pure read-only: no live switches, no polling metrics, no trim side effects
    expect(screen.queryByRole('switch')).toBeNull();
    expect(bridgeSpy).toHaveBeenCalledWith('perf.getResourceProfile', undefined, { silent: true });
    expect(bridgeSpy).not.toHaveBeenCalledWith('perf.getMetrics', expect.anything(), expect.anything());
    expect(bridgeSpy).not.toHaveBeenCalledWith('perf.trimMemory');

    // Hardware profile strip reflects 32GB SSD Win11 discrete GPU host
    expect(screen.getByText('performancePage.hwTierHighCapacity')).toBeDefined();
    expect(screen.getByText('performancePage.hwMemoryDetail(gb=32)')).toBeDefined();
    expect(screen.getByText('performancePage.hwStorageSsd')).toBeDefined();
    expect(screen.getByText('performancePage.hwOsWin11')).toBeDefined();
    expect(screen.getByText('performancePage.hwGpuDiscrete')).toBeDefined();
    expect(screen.getByText('performancePage.hwGpuNoteDirectMl(side=512)')).toBeDefined();

    // 3 core mental-model pillars with dynamic hardware budgets
    expect(screen.getByText('performancePage.pillarZeroIdleTitle')).toBeDefined();
    expect(
      screen.getByText('performancePage.pillarBoundedPeakDesc(pinCapMB=384,pinIdleSec=45,historyCapMB=48)'),
    ).toBeDefined();
    expect(screen.getByText('performancePage.pillarColdPathDesc(privMB=18)')).toBeDefined();

    // All 6 architectural layers rendered
    expect(screen.getByText('performancePage.layerIsolation')).toBeDefined();
    expect(screen.getByText('performancePage.layerMediaBudget')).toBeDefined();
    expect(screen.getByText('performancePage.layerWebView')).toBeDefined();
    expect(screen.getByText('performancePage.layerAiModels')).toBeDefined();
    expect(screen.getByText('performancePage.layerGpuOverlays')).toBeDefined();
    expect(screen.getByText('performancePage.layerKernelGuard')).toBeDefined();

    // Dynamic SSOT policy values rendered accurately
    expect(
      screen.getByText('performancePage.itemWebViewSharedEnvVal(releaseSec=90,diskMB=32,mediaMB=16)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemSearchWndVal(suspendSec=25,destroyMin=20)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemTrayWndVal(suspendSec=30,destroyMin=5)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemClipboardVal(suspendSec=25,destroyMin=10)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemQuickLookVal(suspendSec=15,destroySec=90)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemOcrWorkerValMin(softSec=45,exitMin=4)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemMiganValGpu(side=512,unloadSec=150,cacheMB=36)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemWatermarkGuardVal(cooldownSec=90,privMB=18,totalMB=30)'),
    ).toBeDefined();
    expect(screen.getByText('performancePage.itemHeapGuardVal(statsSec=180)')).toBeDefined();

    // Linked settings dynamically reflected in read-only badges
    expect(screen.getByText('performancePage.itemSettingsValDisabled')).toBeDefined();
    expect(screen.getByText('performancePage.itemSearchSvcValStop(minutes=45)')).toBeDefined();
    expect(screen.getByText('performancePage.itemWindowKitValActive')).toBeDefined();

    // Kernel-locked anti-thrash guard badges displayed (watermark + heap guard)
    expect(screen.getAllByText('performancePage.badgeKernelLocked').length).toBe(2);

    // Filter count total equals 22 policies
    const tabs = screen.getAllByRole('tab');
    expect(tabs[0].textContent).toContain('22');

    // Jump to linked settings
    const jumpBtns = screen.getAllByText('performancePage.jumpToSetting');
    expect(jumpBtns.length).toBeGreaterThanOrEqual(5);

    await act(async () => {
      fireEvent.click(jumpBtns[0]);
    });
    expect(onNavigate).toHaveBeenCalledWith('search');

    await act(async () => {
      fireEvent.click(jumpBtns[1]);
    });
    expect(onNavigate).toHaveBeenCalledWith('window_manager');
  });

  it('adapts all labels and guard badges for 8GB HDD Win10 software-GPU systems', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'perf.getResourceProfile') {
        return CONSTRAINED_HDD_WIN10_PROFILE;
      }
      if (method === 'general.getSettings') {
        return { autoReleaseSettingsMemory: true };
      }
      if (method === 'windowManager.getSettings') {
        return { enabled: false, running: false, settings: { features: {} } };
      }
      return {};
    });

    await act(async () => {
      render(<PerformancePage />);
    });

    // Constrained HDD Win10 hardware profile reflected
    expect(screen.getByText('performancePage.hwTierConstrained')).toBeDefined();
    expect(screen.getByText('performancePage.hwStorageHdd')).toBeDefined();
    expect(screen.getByText('performancePage.hwStorageHddGuard')).toBeDefined();
    expect(screen.getByText('performancePage.hwOsWin10')).toBeDefined();
    expect(screen.getByText('performancePage.hwOsReducedGpu')).toBeDefined();
    expect(screen.getByText('performancePage.hwGpuSoftware')).toBeDefined();
    expect(screen.getByText('performancePage.hwGpuNoteSafeCpu(side=256)')).toBeDefined();

    // HDD anti-paging, 45m settings destroy, CPU inpaint, and compact budgets rendered
    expect(screen.getByText('performancePage.itemHeapGuardValHdd(statsSec=300)')).toBeDefined();
    expect(
      screen.getByText('performancePage.itemSettingsValEnabled(activeMin=45,ssdMin=3,hddMin=45)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemMiganValCpu(side=256,unloadSec=75,cacheMB=8)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemPinPixelPoolVal(capMB=96,idleSec=15)'),
    ).toBeDefined();
    expect(
      screen.getByText('performancePage.itemGestureTrailVal(idleSec=15)'),
    ).toBeDefined();
    expect(screen.getByText('performancePage.itemWindowKitValOff')).toBeDefined();
  });

  it('filters policies accurately by governance mechanism tabs', async () => {
    await act(async () => {
      render(<PerformancePage />);
    });

    const tabs = screen.getAllByRole('tab');
    expect(tabs.length).toBe(6);

    // Filter to budget_cap policies
    await act(async () => {
      fireEvent.click(tabs[2]);
    });
    expect(screen.getByText('performancePage.itemPinPixelPoolTitle')).toBeDefined();
    expect(screen.getByText('performancePage.itemCaptureHistoryTitle')).toBeDefined();
    expect(screen.queryByText('performancePage.itemWebViewSharedEnvTitle')).toBeNull();
    expect(screen.queryByText('performancePage.itemHeapGuardTitle')).toBeNull();

    // Filter to timed_reclaim policies (includes shared env + tray + search)
    await act(async () => {
      fireEvent.click(tabs[4]);
    });
    expect(screen.getByText('performancePage.itemWebViewSharedEnvTitle')).toBeDefined();
    expect(screen.getByText('performancePage.itemTrayWndTitle')).toBeDefined();
    expect(screen.getByText('performancePage.itemSearchWndTitle')).toBeDefined();
    expect(screen.queryByText('performancePage.itemPinPixelPoolTitle')).toBeNull();

    // Filter back to all
    await act(async () => {
      fireEvent.click(tabs[0]);
    });
    expect(screen.getByText('performancePage.itemSettingsTitle')).toBeDefined();
    expect(screen.getByText('performancePage.itemWatermarkGuardTitle')).toBeDefined();
  });

  it('reflects always-resident search window residency policy dynamically (#131/#116)', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'perf.getResourceProfile') {
        return HIGH_CAPACITY_SSD_PROFILE;
      }
      if (method === 'general.getSettings') {
        return { autoReleaseSettingsMemory: true };
      }
      if (method === 'search.getSettings') {
        return {
          memoryMode: 'idle_trim',
          idleTrimMinutes: 2,
          idleStopMinutes: 30,
          keepWindowResident: true,
        };
      }
      if (method === 'windowManager.getSettings') {
        return { enabled: false, running: false };
      }
      return {};
    });

    await act(async () => {
      render(<PerformancePage />);
    });

    expect(
      screen.getByText('performancePage.itemSearchWndValResident(suspendSec=25)'),
    ).toBeDefined();
  });
});
