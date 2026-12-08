/* @vitest-environment jsdom */

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import HistoryPage from './HistoryPage';
import { KeyStatsPage } from './KeyStatsPage';
import { DialogEnhancerPage } from './DialogEnhancerPage';
import { CapturePage } from './CapturePage';
import { GeneralPage } from './GeneralPage';
import { HotkeysPage } from './HotkeysPage';
import { SearchPage } from './SearchPage';
import * as bridge from '../hooks/useBridge';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { defaultValue?: string } | string) => {
      if (typeof options === 'string') return options;
      return key;
    },
    i18n: {
      language: 'zh-CN',
      changeLanguage: vi.fn(),
    },
  }),
}));

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
    loading: vi.fn(),
  },
}));

describe('Pages Usability & Regression Suite', () => {
  let bridgeSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(bridge, 'useBridgeEvent').mockImplementation(() => {});
    bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async () => ({}));
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('HistoryPage renders CodeBadge file name, locates file without triggering history.open, and supports manual refresh', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'history.getAll') {
        return [
          {
            index: 0,
            timestamp: '2026-10-14T18:30:00',
            width: 1920,
            height: 1080,
            filePath: 'C:\\Captures\\Tools3000_20261014_183000.png',
          },
        ];
      }
      if (method === 'history.open') {
        return { success: true };
      }
      if (method === 'system.openFolder') {
        return { success: true };
      }
      return {};
    });

    await act(async () => {
      render(<HistoryPage />);
    });

    expect(screen.getByText('Tools3000_20261014_183000.png')).toBeDefined();

    // Clicking the locate file button should only call system.openFolder, not history.open
    const locateBtn = screen.getByLabelText('history.openFolder');
    await act(async () => {
      fireEvent.click(locateBtn);
    });

    expect(bridgeSpy).toHaveBeenCalledWith('system.openFolder', {
      path: 'C:\\Captures\\Tools3000_20261014_183000.png',
    });
    expect(bridgeSpy).not.toHaveBeenCalledWith('history.open', expect.anything());

    // Clicking the refresh button calls history.getAll again
    const refreshBtn = screen.getByTitle('common.refresh');
    await act(async () => {
      fireEvent.click(refreshBtn);
    });
    expect(bridgeSpy).toHaveBeenCalledTimes(3);

    // Keyboard activation (Enter) on card calls history.open
    const card = screen.getByTitle('history.pinImage');
    await act(async () => {
      fireEvent.keyDown(card, { key: 'Enter' });
    });
    expect(bridgeSpy).toHaveBeenCalledWith('history.open', { index: 0 });
  });

  it('KeyStatsPage renders Today Keystrokes card, supports manual refresh, and resets today stats on confirmation', async () => {
    const now = new Date();
    const todayKey = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;

    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'stats.getHistory') {
        return {
          [todayKey]: {
            totalKeys: 1280,
            leftClicks: 300,
            rightClicks: 120,
            mouseDistance: 9600,
            keyMap: { 65: 50 },
          },
        };
      }
      if (method === 'stats.getTotal') {
        return { totalKeystrokes: 50000 };
      }
      if (method === 'stats.clearToday') {
        return { success: true };
      }
      return {};
    });

    await act(async () => {
      render(<KeyStatsPage />);
    });

    expect(screen.getByText('stats.totalKeys')).toBeDefined();
    expect(screen.getByText((1280).toLocaleString())).toBeDefined();
    expect(screen.getByText((420).toLocaleString())).toBeDefined();

    const clearBtn = screen.getByTitle('stats.clearToday');
    await act(async () => {
      fireEvent.click(clearBtn);
    });

    expect(bridgeSpy).not.toHaveBeenCalledWith('stats.clearToday');
    expect(screen.getByRole('dialog')).toBeDefined();

    const confirmBtn = screen.getByText('common.confirm');
    await act(async () => {
      fireEvent.click(confirmBtn);
    });

    expect(bridgeSpy).toHaveBeenCalledWith('stats.clearToday');
  });

  it('DialogEnhancerPage supports browsing folder to add favorite path', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'dialog.getSettings') {
        return {
          enabled: true,
          autoDetectOpenSave: true,
          showFloatingButton: true,
          rememberLastFolder: true,
          enableCtrlG: true,
          enableMiddleClick: true,
          syncExplorerPaths: true,
          recentFoldersLimit: 15,
          favorites: [],
          blacklist: [],
          appMemories: [],
        };
      }
      if (method === 'dialog.browseDirectory') {
        return 'D:\\Projects\\Tools3000';
      }
      if (method === 'dialog.addFavorite') {
        return { success: true };
      }
      return {};
    });

    await act(async () => {
      render(<DialogEnhancerPage />);
    });

    const browseBtn = screen.getByTitle('dialog.browseFolder');
    await act(async () => {
      fireEvent.click(browseBtn);
    });

    expect(bridgeSpy).toHaveBeenCalledWith('dialog.browseDirectory');
    expect(bridgeSpy).toHaveBeenCalledWith('dialog.addFavorite', { path: 'D:\\Projects\\Tools3000' });
    expect(screen.getByText('D:\\Projects\\Tools3000')).toBeDefined();
  });

  it('CapturePage displays Record Snapshot shortcut row, HotkeysPage lists & filters shortcuts, and GeneralPage opens data directory on button click', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'capture.getSettings') {
        return { format: 'png', quality: 90, saveToFile: true, copyToClipboard: true };
      }
      if (method === 'recording.getSettings') {
        return { format: 'mp4_h264', fps: 30, bitrate: 8 };
      }
      if (method === 'hotkey.getAll') {
        return [
          {
            name: 'Record Snapshot',
            shortcut: 'Ctrl+Shift+S',
            registered: true,
            conflictType: 'none',
            sessionScoped: true,
          },
          {
            name: 'WindowKit: Toggle Always on Top',
            shortcut: 'Ctrl+Win+T',
            registered: true,
            conflictType: 'none',
          },
        ];
      }
      if (method === 'hotkey.getExclusions') {
        return { global: [] };
      }
      if (method === 'general.getSettings') {
        return {
          startWithWindows: false,
          startMinimized: true,
          checkUpdates: true,
          language: 'zh-CN',
          theme: 'dark',
          logLevel: 'info',
          showTrayIcon: true,
          closeToTray: true,
          portableMode: true,
          dataDirectory: 'D:\\Portable\\Tools3000\\data',
        };
      }
      if (method === 'system.openFolder') {
        return { success: true };
      }
      return { audioDevices: [] };
    });

    await act(async () => {
      render(<CapturePage />);
    });

    expect(screen.getByText('recording.snapshotShortcut')).toBeDefined();

    cleanup();

    await act(async () => {
      render(<HotkeysPage />);
    });

    expect(screen.getByText('general.shortcutRecordSnapshot')).toBeDefined();
    expect(screen.getByText('windowManager.hkToggleAlwaysOnTop')).toBeDefined();

    const filterInput = screen.getByRole('textbox', { name: /Filter by feature/i });
    await act(async () => {
      fireEvent.change(filterInput, { target: { value: 'Ctrl+Win+T' } });
    });

    expect(screen.queryByText('general.shortcutRecordSnapshot')).toBeNull();
    expect(screen.getByText('windowManager.hkToggleAlwaysOnTop')).toBeDefined();

    cleanup();

    await act(async () => {
      render(<GeneralPage />);
    });

    expect(screen.getByText('D:\\Portable\\Tools3000\\data')).toBeDefined();

    const openDirBtn = screen.getByTitle('general.openDataDirBtn');
    await act(async () => {
      fireEvent.click(openDirBtn);
    });

    expect(bridgeSpy).toHaveBeenCalledWith('system.openFolder', {
      path: 'D:\\Portable\\Tools3000\\data',
    });
  });

  it('HistoryPage supports single-entry deletion with stable id + reindexed order and inline two-step clear confirmation', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'history.getAll') {
        return [
          {
            id: 102,
            index: 0,
            timestamp: '2026-10-15T09:00:00',
            width: 800,
            height: 600,
            filePath: 'C:\\Captures\\first.png',
          },
          {
            id: 101,
            index: 1,
            timestamp: '2026-10-15T08:55:00',
            width: 640,
            height: 480,
            filePath: 'C:\\Captures\\second.png',
          },
        ];
      }
      if (method === 'history.remove') {
        return { success: true, count: 1 };
      }
      if (method === 'history.clear') {
        return { success: true };
      }
      return {};
    });

    await act(async () => {
      render(<HistoryPage />);
    });

    expect(screen.getByText('first.png')).toBeDefined();
    expect(screen.getByText('second.png')).toBeDefined();

    // Delete the first item -> forwards stable id alongside index, and second item reindexes to 0
    const deleteBtns = screen.getAllByLabelText('Delete Capture');
    expect(deleteBtns.length).toBe(2);
    await act(async () => {
      fireEvent.click(deleteBtns[0]);
    });
    expect(bridgeSpy).toHaveBeenCalledWith('history.remove', { id: 102, index: 0 });
    expect(screen.queryByText('first.png')).toBeNull();
    expect(screen.getByText('second.png')).toBeDefined();

    // Two-step inline clear confirmation (Escape cancels, Confirm Clear executes)
    await act(async () => {
      fireEvent.click(screen.getByText('Clear All'));
    });
    expect(screen.getByText('Confirm Clear')).toBeDefined();
    expect(bridgeSpy).not.toHaveBeenCalledWith('history.clear', expect.anything());

    await act(async () => {
      fireEvent.keyDown(window, { key: 'Escape' });
    });
    expect(screen.queryByText('Confirm Clear')).toBeNull();

    await act(async () => {
      fireEvent.click(screen.getByText('Clear All'));
    });
    await act(async () => {
      fireEvent.click(screen.getByText('Confirm Clear'));
    });
    expect(bridgeSpy).toHaveBeenCalledWith('history.clear', {});
    expect(screen.getByText('No capture history found.')).toBeDefined();
  });

  it('CapturePage PinGroupSettingsCard renders all 12 preset swatches and reverts draft name on Escape without RPC commit', async () => {
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'capture.getSettings') {
        return { format: 'png', quality: 90, saveToFile: true, copyToClipboard: true };
      }
      if (method === 'recording.getSettings') {
        return { format: 'mp4_h264', fps: 30, bitrate: 8 };
      }
      if (method === 'hotkey.getAll') {
        return [];
      }
      return { audioDevices: [] };
    });

    await act(async () => {
      render(<CapturePage />);
    });

    const swatchGroups = document.querySelectorAll('.pin-group-row__swatches');
    expect(swatchGroups.length).toBeGreaterThan(0);
    expect(swatchGroups[0].querySelectorAll('.pin-group-swatch').length).toBe(12);

    const firstGroupInput = document.querySelector('.pin-group-row__input') as HTMLInputElement;
    expect(firstGroupInput).not.toBeNull();
    bridgeSpy.mockClear();

    firstGroupInput.focus();
    fireEvent.change(firstGroupInput, { target: { value: 'Temporary Draft' } });
    expect(firstGroupInput.value).toBe('Temporary Draft');

    fireEvent.keyDown(firstGroupInput, { key: 'Escape' });
    expect(firstGroupInput.value).toBe('');
    expect(bridgeSpy).not.toHaveBeenCalledWith(
      'capture.pinGroupControl',
      expect.objectContaining({ updateGroupMeta: expect.anything() }),
      expect.anything()
    );
  });

  it('SearchPage renders calm DEMAND_START standby state and wakes indexing daemon on button click (C-02)', async () => {
    let woken = false;
    bridgeSpy.mockImplementation(async (method: string) => {
      if (method === 'search.getSettings') {
        return { hotkey: 'Alt+Space', maxResults: 50, defaultCategory: 'all' };
      }
      if (method === 'hotkey.getAll') {
        return [];
      }
      if (method === 'search.getServiceStatus') {
        return { available: woken, pipeName: '\\\\.\\pipe\\Tools3000SearchPipe' };
      }
      if (method === 'search.windowShown') {
        return { success: true };
      }
      if (method === 'search.warmup') {
        woken = true;
        return { available: true, pipeName: '\\\\.\\pipe\\Tools3000SearchPipe' };
      }
      return {};
    });

    await act(async () => {
      render(<SearchPage />);
    });

    // Switch to Status & Index tab
    const statusTab = screen.getByText('Service & Index');
    await act(async () => {
      fireEvent.click(statusTab);
    });

    expect(screen.getByText('On-Demand Standby (Instant Wake on First Search)')).toBeDefined();
    const wakeBtn = screen.getByText('Wake Engine Now');
    await act(async () => {
      fireEvent.click(wakeBtn);
    });

    expect(bridgeSpy).toHaveBeenCalledWith('search.windowShown');
    expect(bridgeSpy).toHaveBeenCalledWith('search.warmup');
    expect(screen.getByText('Running: MFT + USN Real-Time Engine (System Service · Built-in)')).toBeDefined();
  });

  it('SearchPage honestly distinguishes directory_walk portable fallback, exposes one-time UAC service install, and toggles Everything IPC bridge (#140)', async () => {
    let ipcEnabled = false;
    bridgeSpy.mockImplementation(async (method: string, params?: Record<string, unknown>) => {
      if (method === 'search.getSettings') {
        return { hotkey: 'Alt+Space', maxResults: 50, defaultCategory: 'all', everythingIpcCompat: ipcEnabled };
      }
      if (method === 'hotkey.getAll') {
        return [];
      }
      if (method === 'search.getServiceStatus') {
        return {
          available: true,
          scmServiceInstalled: false,
          serviceRunMode: 'portable_user',
          indexBackend: 'directory_walk',
          mftDriveCount: 0,
          fallbackDriveCount: 2,
          pipeName: '\\\\.\\pipe\\Tools3000SearchPipe',
          everythingIpc: {
            enabled: ipcEnabled,
            active: ipcEnabled,
            conflictWithNativeEverything: false,
            handledQueries: 3,
          },
        };
      }
      if (method === 'search.saveSettings') {
        if (typeof params?.everythingIpcCompat === 'boolean') {
          ipcEnabled = params.everythingIpcCompat;
        }
        return { success: true };
      }
      if (method === 'search.installSystemService') {
        return { success: true, scmServiceInstalled: true };
      }
      return {};
    });

    await act(async () => {
      render(<SearchPage />);
    });

    // 1. 服务与索引标签：必须诚实标示标准用户目录遍历回退并提供单次提权安装系统服务按钮
    await act(async () => {
      fireEvent.click(screen.getByText('Service & Index'));
    });
    expect(screen.getByText('Running: Standard User Directory Walk (Portable Fallback)')).toBeDefined();
    const installBtn = screen.getByText('Install System MFT Service (One-Time UAC)');
    await act(async () => {
      fireEvent.click(installBtn);
    });
    expect(bridgeSpy).toHaveBeenCalledWith('search.installSystemService');

    // 2. CLI & 外部接口标签：Everything 1.4 IPC 兼容桥默认关闭，可开关且不唤醒索引服务
    await act(async () => {
      fireEvent.click(screen.getByText('CLI & AI Agent (MCP)'));
    });
    const ipcToggle = document.getElementById('search-everything-ipc-toggle') as HTMLInputElement;
    expect(ipcToggle).not.toBeNull();
    expect(ipcToggle.checked).toBe(false);
    await act(async () => {
      fireEvent.click(ipcToggle);
    });
    expect(bridgeSpy).toHaveBeenCalledWith('search.saveSettings', expect.objectContaining({ everythingIpcCompat: true }));
    expect(bridgeSpy).not.toHaveBeenCalledWith('search.warmup');
  });
});
