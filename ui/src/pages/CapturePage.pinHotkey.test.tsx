/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { CapturePage } from './CapturePage';

const bridgeRequestMock = vi.fn();

vi.mock('../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
  useBridgeEvent: () => {},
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

describe('CapturePage Pin Paste hotkey & exclusion entry', () => {
  afterEach(() => cleanup());

  beforeEach(() => {
    bridgeRequestMock.mockReset();
    bridgeRequestMock.mockImplementation(async (method: string) => {
      if (method === 'capture.getSettings') {
        return {
          format: 'png',
          quality: 90,
          saveToFile: true,
          copyToClipboard: true,
          includeCursor: false,
        };
      }
      if (method === 'recording.getSettings') {
        return { format: 'mp4_h264', fps: 30, bitrate: 8 };
      }
      if (method === 'hotkey.getAll') {
        return [
          { name: 'Screenshot', shortcut: 'F1', registered: true, conflict: false, excludedApps: [] },
          { name: 'Repeat Last Capture', shortcut: 'Shift+F1', registered: true, conflict: false, excludedApps: [] },
          { name: 'Pin Paste', shortcut: 'F3', registered: true, conflict: false, excludedApps: ['code.exe'] },
          { name: 'Record', shortcut: 'Ctrl+Shift+R', registered: true, conflict: false, excludedApps: [] },
          { name: 'Record Pause', shortcut: 'Ctrl+Shift+P', registered: true, conflict: false, excludedApps: [] },
          { name: 'Record Snapshot', shortcut: 'Ctrl+Shift+S', registered: true, conflict: false, excludedApps: [] },
        ];
      }
      if (method === 'recording.getCapabilities') {
        return { audioDevices: [] };
      }
      if (method === 'ocr.getSettings') {
        return { liveTextOnPin: true };
      }
      if (method === 'hotkey.setHotkeyExclusions') {
        return { success: true };
      }
      return { success: true };
    });
  });

  it('exposes Pin Paste hotkey recorder and per-app exclusion button in pin_region tab', async () => {
    render(<CapturePage />);

    await waitFor(() => {
      expect(screen.getByRole('tab', { name: 'capture.tabPinRegion' })).toBeTruthy();
    });

    fireEvent.click(screen.getByRole('tab', { name: 'capture.tabPinRegion' }));

    await waitFor(() => {
      expect(screen.getByText('Paste Clipboard as Pin')).toBeTruthy();
      const recorder = document.getElementById('capture-pin-paste-shortcut');
      expect(recorder?.textContent).toContain('F3');
      expect(screen.getByText('Excluded 1')).toBeTruthy();
    });

    const excludeBtn = screen.getByTitle('Disabled in: code.exe');
    fireEvent.click(excludeBtn);

    await waitFor(() => {
      expect(screen.getByText('code.exe')).toBeTruthy();
    });
  });
});
