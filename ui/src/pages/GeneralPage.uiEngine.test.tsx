/* @vitest-environment jsdom */

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { toast } from 'sonner';
import { GeneralPage } from './GeneralPage';
import * as bridge from '../hooks/useBridge';

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>();
  return {
    ...actual,
    useTranslation: () => ({
      t: (key: string, fallbackOrOpts?: string | { defaultValue?: string }) => {
        if (typeof fallbackOrOpts === 'string') return fallbackOrOpts;
        if (fallbackOrOpts && typeof fallbackOrOpts.defaultValue === 'string') {
          return fallbackOrOpts.defaultValue;
        }
        return key;
      },
      i18n: {
        language: 'en',
        changeLanguage: vi.fn(),
      },
    }),
  };
});

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
    loading: vi.fn(),
  },
}));

const BASE_GENERAL_SETTINGS = {
  autoStart: false,
  runAsAdmin: true,
  minimizeToTray: true,
  checkUpdates: true,
  language: 'en',
  logLevel: 'info',
  theme: 'dark',
  accentColor: 'blue',
};

describe('GeneralPage UI Rendering Engine Switcher', () => {
  let bridgeSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    vi.spyOn(bridge, 'useBridgeEvent').mockImplementation(() => {});
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('renders engine switcher when uiEngine.get reports available.gpui=true and blocks duplicate clicks during switch', async () => {
    let resolveSet: ((value: unknown) => void) | null = null;
    bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation((method: string) => {
      if (method === 'general.getSettings') {
        return Promise.resolve(BASE_GENERAL_SETTINGS);
      }
      if (method === 'uiEngine.get') {
        return Promise.resolve({
          active: 'webview2',
          configured: 'webview2',
          envOverride: '',
          available: {
            webview2: true,
            slint: false,
            gpui: true,
          },
        });
      }
      if (method === 'uiEngine.set') {
        return new Promise((resolve) => {
          resolveSet = resolve;
        });
      }
      return Promise.resolve({ success: true });
    });

    await act(async () => {
      render(<GeneralPage />);
    });

    expect(bridgeSpy).toHaveBeenCalledWith('uiEngine.get');
    const switcher = document.getElementById('uiEngineSwitcher');
    expect(switcher).not.toBeNull();
    expect(switcher?.getAttribute('data-active-engine')).toBe('webview2');

    const activeBtn = screen.getByRole('button', { name: 'WebView2 Classic' });
    expect(activeBtn.getAttribute('aria-pressed')).toBe('true');

    const switchBtn = screen.getByRole('button', { name: 'Switch to GPUI 0.3 Native' });
    expect(switchBtn.hasAttribute('disabled')).toBe(false);

    // 首次点击进入 loading 态，阻断重复触发
    await act(async () => {
      fireEvent.click(switchBtn);
    });
    const switchingBtn = screen.getByRole('button', { name: 'Switching...' });
    expect(switchingBtn.hasAttribute('disabled')).toBe(true);
    expect(switchingBtn.getAttribute('aria-busy')).toBe('true');

    await act(async () => {
      fireEvent.click(switchingBtn);
    });

    const setCalls = bridgeSpy.mock.calls.filter((call: unknown[]) => call[0] === 'uiEngine.set');
    expect(setCalls).toHaveLength(1);
    expect(setCalls[0]).toEqual(['uiEngine.set', { engine: 'gpui', reopen: true }]);

    await act(async () => {
      resolveSet?.({ success: true, configured: 'gpui' });
    });

    expect(toast.success).toHaveBeenCalledWith('Seamlessly switching to GPUI 0.3 Native engine...');
  });

  it('hides engine switcher when GPUI host is unavailable', async () => {
    bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'general.getSettings') {
        return BASE_GENERAL_SETTINGS;
      }
      if (method === 'uiEngine.get') {
        return {
          active: 'webview2',
          configured: 'webview2',
          envOverride: '',
          available: {
            webview2: true,
            slint: false,
            gpui: false,
          },
        };
      }
      return { success: true };
    });

    await act(async () => {
      render(<GeneralPage />);
    });

    expect(document.getElementById('uiEngineSwitcher')).toBeNull();
  });

  it('supports flat gpuiAvailable payload and restores button with error toast when uiEngine.set fails', async () => {
    bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'general.getSettings') {
        return BASE_GENERAL_SETTINGS;
      }
      if (method === 'uiEngine.get') {
        return {
          engine: 'webview2',
          effectiveEngine: 'webview2',
          gpuiAvailable: true,
          slintAvailable: false,
        };
      }
      if (method === 'uiEngine.set') {
        return { success: false, error: 'gpui_host_missing' };
      }
      return { success: true };
    });

    await act(async () => {
      render(<GeneralPage />);
    });

    const switchBtn = screen.getByRole('button', { name: 'Switch to GPUI 0.3 Native' });
    await act(async () => {
      fireEvent.click(switchBtn);
    });

    expect(toast.error).toHaveBeenCalledWith(
      'Failed to switch interface rendering engine',
      expect.objectContaining({ description: 'gpui_host_missing' }),
    );
    expect(screen.getByRole('button', { name: 'Switch to GPUI 0.3 Native' }).hasAttribute('disabled')).toBe(false);
  });
});
