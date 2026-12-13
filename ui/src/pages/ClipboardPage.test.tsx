/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup, act } from '@testing-library/react';
import { ClipboardPage } from './ClipboardPage';

const bridgeRequestMock = vi.fn();
const bridgeEventHandlers = new Map<string, (data: unknown) => void>();

vi.mock('../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
  useBridgeEvent: (event: string, cb: (data: unknown) => void) => {
    bridgeEventHandlers.set(event, cb);
  },
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: string | { defaultValue?: string }) => {
      if (typeof opts === 'string') return opts;
      if (opts && typeof opts === 'object' && opts.defaultValue) return opts.defaultValue;
      return key;
    },
  }),
}));

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
  },
}));

describe('ClipboardPage', () => {
  afterEach(() => cleanup());

  beforeEach(() => {
    bridgeRequestMock.mockReset();
    bridgeEventHandlers.clear();
    bridgeRequestMock.mockImplementation(async (method: string) => {
      if (method === 'clipboard.getSettings') {
        return {
          enabled: true,
          hotkey: 'Alt+V',
          maxItems: 5000,
          maxDays: 30,
          maxImageMb: 16,
          autoPaste: true,
          plainTextByDefault: false,
          captureImages: true,
          captureFiles: true,
          excludedApps: 'KeePass.exe,Bitwarden.exe',
        };
      }
      if (method === 'clipboard.getStats') {
        return {
          totalCount: 42,
          pinnedCount: 5,
          imageCount: 8,
          diskBytes: 1048576,
          dataDir: 'C:\\Users\\test\\AppData\\Local\\Tools3000\\clipboard',
        };
      }
      return { success: true, removed: 37 };
    });
  });

  it('loads persistent stats and invokes clearHistory keeping pinned items', async () => {
    render(<ClipboardPage />);

    await waitFor(() => {
      expect(screen.getByText('42')).toBeTruthy();
    });
    expect(screen.getByText('1.00 MB')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Clear Unpinned' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.clearHistory', { keepPinned: true });
    });
  });

  it('supports switching multi-monitor placement modes, capturing fixed position, locking bounds, and resetting defaults', async () => {
    render(<ClipboardPage />);

    await waitFor(() => {
      expect(screen.getByText('42')).toBeTruthy();
    });

    // 1. 切换至「固定位置与大小」模式
    const fixedRadio = screen.getByRole('radio', { name: /Fixed Position & Size/i });
    fireEvent.click(fixedRadio);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.updateSettings', {
        windowPositionMode: 'fixed',
      });
    });

    // 2. Fixed 模式下展开坐标微调与防误触锁定开关
    const lockToggle = document.getElementById('clipboard-lock-bounds-toggle') as HTMLInputElement;
    expect(lockToggle).toBeTruthy();
    fireEvent.click(lockToggle);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.updateSettings', {
        lockWindowBounds: true,
      });
    });

    // 3. 点击「捕获当前位置」与「重置默认」
    fireEvent.click(screen.getByRole('button', { name: 'Capture Current Position' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.captureFixedPlacement');
    });

    fireEvent.click(screen.getByRole('button', { name: 'Reset to Default' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.resetPlacement');
    });
  });

  it('exposes all 3 Paste Queue hotkey recorders (Paste Next, Copy Recording, Auto-Fill Tab) in settings', async () => {
    render(<ClipboardPage />);

    await waitFor(() => {
      expect(screen.getByText('42')).toBeTruthy();
    });

    expect(document.getElementById('clipboard-queue-paste-hotkey')).toBeTruthy();
    expect(document.getElementById('clipboard-queue-record-hotkey')).toBeTruthy();
    expect(document.getElementById('clipboard-queue-autofill-hotkey')).toBeTruthy();
  });

  it('supports switching three-tier list density and syncs live from clipboard:settingsChanged', async () => {
    render(<ClipboardPage />);

    await waitFor(() => {
      expect(screen.getByText('42')).toBeTruthy();
    });

    const compactRadio = screen.getByRole('radio', { name: /Compact/i });
    const standardRadio = screen.getByRole('radio', { name: /Standard/i });
    const comfortableRadio = screen.getByRole('radio', { name: /Comfortable/i });
    expect(comfortableRadio.getAttribute('aria-checked')).toBe('true');

    fireEvent.click(compactRadio);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.updateSettings', {
        listDensity: 'compact',
      });
    });
    expect(compactRadio.getAttribute('aria-checked')).toBe('true');

    // 模拟原生 Slint 面板点击密度切换按钮后广播的 clipboard:settingsChanged 事件
    const settingsChangedCb = bridgeEventHandlers.get('clipboard:settingsChanged');
    expect(settingsChangedCb).toBeTruthy();
    act(() => {
      settingsChangedCb?.({ listDensity: 'standard' });
    });
    expect(standardRadio.getAttribute('aria-checked')).toBe('true');
    expect(compactRadio.getAttribute('aria-checked')).toBe('false');
  });

  it('defaults autoFocusSearchOnShow to false and persists toggle changes (#146)', async () => {
    render(<ClipboardPage />);

    await waitFor(() => {
      expect(screen.getByText('42')).toBeTruthy();
    });

    const autoFocusToggle = document.getElementById(
      'clipboard-auto-focus-search-toggle',
    ) as HTMLInputElement | null;
    expect(autoFocusToggle).not.toBeNull();
    expect(autoFocusToggle!.checked).toBe(false);

    fireEvent.click(autoFocusToggle!);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('clipboard.updateSettings', {
        autoFocusSearchOnShow: true,
      });
    });
    expect(autoFocusToggle!.checked).toBe(true);

    const settingsChangedCb = bridgeEventHandlers.get('clipboard:settingsChanged');
    act(() => {
      settingsChangedCb?.({ autoFocusSearchOnShow: false });
    });
    expect(autoFocusToggle!.checked).toBe(false);
  });
});
