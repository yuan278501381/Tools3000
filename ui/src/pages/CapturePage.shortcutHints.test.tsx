/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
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

describe('CapturePage shortcut hints toggle & opacity slider', () => {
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
          shortcutHintOpacity: 0.46,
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

  it('renders shortcut hint toggle and opacity slider (15%-90%, default 46%) and persists changes', async () => {
    render(<CapturePage />);

    const hintsToggle = await waitFor(() => {
      const el = document.getElementById('capture-shortcut-hints') as HTMLInputElement | null;
      expect(el).not.toBeNull();
      return el!;
    });
    expect(hintsToggle.checked).toBe(true);

    const opacitySlider = document.getElementById('capture-shortcut-hint-opacity') as HTMLInputElement | null;
    expect(opacitySlider).not.toBeNull();
    expect(opacitySlider!.type).toBe('range');
    expect(opacitySlider!.min).toBe('15');
    expect(opacitySlider!.max).toBe('90');
    expect(opacitySlider!.value).toBe('46');
    expect(opacitySlider!.disabled).toBe(false);
    expect(screen.getByText('46%')).toBeTruthy();

    fireEvent.change(opacitySlider!, { target: { value: '30' } });

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('capture.updateSettings', { shortcutHintOpacity: 0.3 });
      expect(screen.getByText('30%')).toBeTruthy();
    });

    fireEvent.click(hintsToggle);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('capture.updateSettings', { showShortcutHints: false });
      expect(opacitySlider!.disabled).toBe(true);
    });
  });

  it('indexes shortcut hint toggle and opacity settings in DEEP_SETTINGS_INDEX', () => {
    const toggleEntry = DEEP_SETTINGS_INDEX.find((e) => e.labelKey === 'capture.showShortcutHints');
    expect(toggleEntry).toBeDefined();
    expect(toggleEntry?.navId).toBe('capture');
    expect(toggleEntry?.keywords.toLowerCase()).toContain('shortcut hint');

    const opacityEntry = DEEP_SETTINGS_INDEX.find((e) => e.labelKey === 'capture.shortcutHintOpacity');
    expect(opacityEntry).toBeDefined();
    expect(opacityEntry?.navId).toBe('capture');
    expect(opacityEntry?.keywords.toLowerCase()).toContain('opacity');

    const soundEntry = DEEP_SETTINGS_INDEX.find((e) => e.id === 'cap-feedback-sound');
    expect(soundEntry).toBeDefined();
    expect(soundEntry?.navId).toBe('capture');
    expect(soundEntry?.labelKey).toBe('capture.feedbackSoundEnabled');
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
});
