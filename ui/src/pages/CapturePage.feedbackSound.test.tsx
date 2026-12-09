/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { CapturePage } from './CapturePage';
import { DEEP_SETTINGS_INDEX } from '../config/settingsSearchIndex';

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

describe('CapturePage feedback sound & shortcut hint toggle', () => {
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
          showCrosshair: false,
          autoDetectWindow: true,
          showShortcutHints: true,
        };
      }
      if (method === 'recording.getSettings') {
        return { format: 'mp4_h264', fps: 30, bitrate: 8 };
      }
      if (method === 'hotkey.getAll') {
        return [];
      }
      if (method === 'recording.getCapabilities') {
        return { audioDevices: [] };
      }
      if (method === 'ocr.getSettings') {
        return { liveTextOnPin: true };
      }
      return { success: true };
    });
  });

  it('defaults capture feedback sound master switch to OFF while keeping sub-scenario defaults ready', async () => {
    render(<CapturePage />);

    const soundMasterToggle = await waitFor(() => {
      const el = document.getElementById('capture-feedback-sound-enabled') as HTMLInputElement | null;
      expect(el).not.toBeNull();
      return el!;
    });
    expect(soundMasterToggle.checked).toBe(false);

    fireEvent.click(soundMasterToggle);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('capture.updateSettings', {
        feedbackSoundEnabled: true,
      });
    });

    const onPin = document.getElementById('capture-feedback-sound-paste') as HTMLInputElement | null;
    const onCopy = document.getElementById('capture-feedback-sound-copy') as HTMLInputElement | null;
    const onSave = document.getElementById('capture-feedback-sound-save') as HTMLInputElement | null;
    const onQuickSave = document.getElementById('capture-feedback-sound-quick-save') as HTMLInputElement | null;
    expect(onPin?.checked).toBe(true);
    expect(onCopy?.checked).toBe(true);
    expect(onSave?.checked).toBe(true);
    expect(onQuickSave?.checked).toBe(true);
  });

  it('renders shortcut hints toggle without translucent opacity slider and indexes core capture settings', async () => {
    render(<CapturePage />);

    const hintsToggle = await waitFor(() => {
      const el = document.getElementById('capture-shortcut-hints') as HTMLInputElement | null;
      expect(el).not.toBeNull();
      return el!;
    });
    expect(hintsToggle.checked).toBe(true);
    expect(document.getElementById('capture-shortcut-hint-opacity')).toBeNull();

    fireEvent.click(hintsToggle);
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('capture.updateSettings', { showShortcutHints: false });
    });

    expect(DEEP_SETTINGS_INDEX.find((e) => e.id === 'cap-shortcut-hints')).toBeDefined();
    expect(DEEP_SETTINGS_INDEX.find((e) => e.id === 'cap-shortcut-hint-opacity')).toBeUndefined();
    expect(DEEP_SETTINGS_INDEX.find((e) => e.id === 'cap-feedback-sound')).toBeDefined();
  });
});
