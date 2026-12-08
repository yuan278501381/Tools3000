/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup, act } from '@testing-library/react';
import { HotkeysPage } from './HotkeysPage';
import { CapturePage } from './CapturePage';
import {
  DEFAULT_CAPTURE_ACTION_SHORTCUTS,
  detectCaptureContextConflicts,
  isCaptureShortcutsDefault,
} from '../config/captureShortcuts';

const bridgeRequestMock = vi.fn();
const eventListeners = new Map<string, Set<(data: unknown) => void>>();

vi.mock('../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
  useBridgeEvent: (event: string, cb: (data: unknown) => void) => {
    if (!eventListeners.has(event)) {
      eventListeners.set(event, new Set());
    }
    eventListeners.get(event)!.add(cb);
  },
}));

vi.mock('sonner', () => ({
  toast: {
    error: vi.fn(),
    success: vi.fn(),
    info: vi.fn(),
  },
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: string | { defaultValue?: string; [k: string]: unknown }, vars?: Record<string, unknown>) => {
      const interpolate = (tpl: string, ctx?: Record<string, unknown>) => {
        if (!ctx) return tpl;
        return tpl.replace(/\{\{(\w+)\}\}/g, (_, k: string) => String(ctx[k] ?? ''));
      };
      if (typeof opts === 'string') return interpolate(opts, vars);
      if (opts && typeof opts === 'object' && opts.defaultValue) return interpolate(opts.defaultValue, opts);
      return key;
    },
  }),
}));

vi.mock('../components/PinGroupSettingsCard', () => ({
  PinGroupSettingsCard: () => <div data-testid="pin-group-settings-stub" />,
}));

vi.mock('../components/CaptureRegionManagerCard', () => ({
  CaptureRegionManagerCard: () => <div data-testid="capture-region-manager-stub" />,
}));

describe('captureShortcuts policy & contextual conflict detection', () => {
  it('reports zero conflicts for default bindings and detects duplicates & reserved built-in overlaps', () => {
    expect(isCaptureShortcutsDefault(DEFAULT_CAPTURE_ACTION_SHORTCUTS)).toBe(true);
    expect(detectCaptureContextConflicts(DEFAULT_CAPTURE_ACTION_SHORTCUTS)).toEqual({});

    const dup = detectCaptureContextConflicts({
      shortcutPin: 'Alt+P',
      shortcutOcr: 'alt+p',
      shortcutTranslate: 'Ctrl+C',
      shortcutQrCode: 'Ctrl+Q',
      shortcutScrollCapture: '',
    });
    expect(dup.shortcutPin?.kind).toBe('duplicate');
    expect(dup.shortcutPin?.conflictWithKeys).toEqual(['shortcutOcr']);
    expect(dup.shortcutOcr?.kind).toBe('duplicate');
    expect(dup.shortcutTranslate?.kind).toBe('reserved');
    expect(dup.shortcutQrCode).toBeUndefined();
    expect(dup.shortcutScrollCapture).toBeUndefined();
  });
});

describe('HotkeysPage & CapturePage contextual in-capture shortcuts', () => {
  afterEach(() => {
    cleanup();
    eventListeners.clear();
  });

  beforeEach(() => {
    bridgeRequestMock.mockReset();
    eventListeners.clear();
    bridgeRequestMock.mockImplementation(async (method: string) => {
      if (method === 'hotkey.getAll') {
        return [
          { name: 'Screenshot', shortcut: 'F1', registered: true, conflict: false, excludedApps: [] },
          { name: 'Pin Paste', shortcut: 'F3', registered: true, conflict: false, excludedApps: [] },
        ];
      }
      if (method === 'hotkey.getExclusions') {
        return { global: [] };
      }
      if (method === 'capture.getSettings') {
        return {
          format: 'png',
          quality: 90,
          saveToFile: true,
          copyToClipboard: true,
          showCrosshair: false,
          autoDetectWindow: true,
          showShortcutHints: true,
          regionHistoryLimit: 10,
          regionHistoryKey: 'R',
          regionHistoryCount: 0,
          shortcutPin: 'Alt+P',
          shortcutOcr: 'F4',
          shortcutTranslate: 'Ctrl+Shift+T',
          shortcutQrCode: 'Ctrl+Q',
          shortcutScrollCapture: 'Ctrl+L',
        };
      }
      if (method === 'recording.getSettings') {
        return { format: 'mp4_h264', fps: 30, bitrate: 8 };
      }
      if (method === 'recording.getCapabilities') {
        return { audioDevices: [] };
      }
      if (method === 'ocr.getSettings') {
        return { liveTextOnPin: true };
      }
      if (method === 'search.getSettings') {
        return { previewShortcut: 'Alt+P' };
      }
      return { success: true };
    });
  });

  it('displays contextual in-capture shortcuts separately from global hotkeys, supports filter, unbind, reset and live sync', async () => {
    render(<HotkeysPage />);

    await waitFor(() => {
      expect(screen.getByText('In-Feature Contextual Shortcuts')).toBeTruthy();
    });

    // 统计胶囊明确展示功能内 7 项（截图 6 项 + 搜索窗口内 1 项），且显示清晰的作用域隔离说明
    expect(screen.getByText('In-Feature 7 items')).toBeTruthy();
    expect(screen.getByText('Feature-Scoped')).toBeTruthy();
    expect(screen.getByText('In-Search Window')).toBeTruthy();
    expect(document.getElementById('hotkeys-page-capture-ctx-shortcutPin')?.textContent).toContain('Alt+P');
    expect(document.getElementById('hotkeys-page-capture-ctx-shortcutOcr')?.textContent).toContain('F4');
    expect(document.getElementById('hotkeys-page-capture-ctx-shortcutQrCode')?.textContent).toContain('Ctrl+Q');
    expect(document.getElementById('hotkeys-page-capture-ctx-shortcutScrollCapture')?.textContent).toContain('Ctrl+L');
    expect(document.getElementById('hotkeys-page-search-preview-shortcut')?.textContent).toContain('Alt+P');

    // 搜索仅存在于功能内快捷键的关键字时，精准定位功能内项且提示全局无匹配
    const searchInput = screen.getByPlaceholderText(/Filter by feature name/i);
    fireEvent.change(searchInput, { target: { value: 'Ctrl+L' } });
    await waitFor(() => {
      expect(screen.getByText('Scrolling Capture')).toBeTruthy();
      expect(screen.getByText('No matching global shortcuts (see In-Feature Contextual Shortcuts below)')).toBeTruthy();
    });
    fireEvent.change(searchInput, { target: { value: 'QuickLook' } });
    await waitFor(() => {
      expect(screen.getByText('QuickLook Result Preview')).toBeTruthy();
    });
    fireEvent.change(searchInput, { target: { value: '' } });

    // 点击截图分区的「恢复默认」应向 capture.updateSettings 发送默认 4 键与默认 regionHistoryKey
    const resetBtns = screen.getAllByRole('button', { name: 'Reset Defaults' });
    expect((resetBtns[0] as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(resetBtns[0]);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('capture.updateSettings', {
        ...DEFAULT_CAPTURE_ACTION_SHORTCUTS,
        regionHistoryKey: 'R',
      });
    });

    // 收到 capture:shortcutsChanged 与 search:settingsChanged 广播时实时刷新展示
    act(() => {
      for (const listener of eventListeners.get('capture:shortcutsChanged') ?? []) {
        listener({ shortcutScrollCapture: 'Alt+L' });
      }
      for (const listener of eventListeners.get('search:settingsChanged') ?? []) {
        listener({ previewShortcut: 'Alt+Q' });
      }
    });
    await waitFor(() => {
      expect(document.getElementById('hotkeys-page-capture-ctx-shortcutScrollCapture')?.textContent).toContain('Alt+L');
      expect(document.getElementById('hotkeys-page-search-preview-shortcut')?.textContent).toContain('Alt+Q');
    });

    // 搜索分区偏离默认值后，点击「恢复默认」应向 search.saveSettings 写回 Alt+P
    const searchResetBtns = screen.getAllByRole('button', { name: 'Reset Defaults' });
    expect((searchResetBtns[1] as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(searchResetBtns[1]);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('search.saveSettings', { previewShortcut: 'Alt+P' });
    });
  });

  it('renders In-Capture Action Shortcuts section in CapturePage screenshot tab and allows clearing to unbind', async () => {
    render(<CapturePage />);

    await waitFor(() => {
      expect(screen.getByText('In-Capture Action Shortcuts')).toBeTruthy();
    });

    const ocrRecorder = document.getElementById('capture-page-action-shortcutOcr');
    expect(ocrRecorder?.textContent).toContain('F4');

    const ocrWrap = ocrRecorder?.closest('.hotkey-recorder-wrap');
    const clearBtn = ocrWrap?.querySelector('.hotkey-recorder__clear') as HTMLButtonElement | null;
    expect(clearBtn).toBeTruthy();
    fireEvent.click(clearBtn!);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('capture.updateSettings', { shortcutOcr: '' });
    });
  });
});
