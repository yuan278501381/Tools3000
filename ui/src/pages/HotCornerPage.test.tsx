// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { HotCornerPage } from './HotCornerPage';
import { BUILTIN_COMMAND_KEYS } from '../components/gestureModel';

const LOCALE_MODULES = import.meta.glob<{ default: Record<string, unknown> }>(
  '../i18n/locales/*.json',
  { eager: true },
);

function loadAllLocales(): Array<{ file: string; data: Record<string, unknown> }> {
  return Object.entries(LOCALE_MODULES)
    .map(([p, mod]) => ({
      file: p.split('/').pop() ?? p,
      data: mod.default,
    }))
    .sort((a, b) => a.file.localeCompare(b.file));
}

const mockBridgeRequest = vi.fn();

vi.mock('../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => mockBridgeRequest(...args),
  useBridgeEvent: vi.fn(),
}));

vi.mock('sonner', () => ({
  toast: {
    error: vi.fn(),
    success: vi.fn(),
  },
}));

vi.mock('react-i18next', () => ({
  initReactI18next: { type: '3rdParty', init: () => {} },
  useTranslation: () => ({
    t: (key: string) => key,
  }),
}));

describe('HotCornerPage Start Menu & Custom Shortcut Regression (Issue #57)', () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  beforeEach(() => {
    mockBridgeRequest.mockImplementation((method: string) => {
      if (method === 'hotcorner.getSettings') {
        return Promise.resolve({
          enabled: true,
          autoBypassFullscreen: true,
          delay: 300,
          corners: {
            topLeft: { actionType: 'hotkey', commandIndex: -1, keyStroke: 'Win+Tab' },
            topRight: { actionType: 'builtin', commandIndex: 47, keyStroke: '' },
            bottomLeft: { actionType: 'none', commandIndex: -1, keyStroke: '' },
            bottomRight: { actionType: 'none', commandIndex: -1, keyStroke: '' },
          },
        });
      }
      if (method === 'hotcorner.updateSettings') {
        return Promise.resolve({ success: true });
      }
      return Promise.resolve({ success: true });
    });
  });

  it('includes showStartMenu at BuiltinCommand index 47 and localizes all Issue #57 keys across all available locales', () => {
    expect(BUILTIN_COMMAND_KEYS[47]).toBe('gestureEditor.builtin.showStartMenu');
    const locales = loadAllLocales();
    expect(locales.length).toBeGreaterThanOrEqual(8);
    const hcKeys = [
      'customHotkey',
      'customHotkeyHint',
      'customHotkeyPlaceholder',
      'customHotkeySectionTitle',
      'customHotkeySectionDesc',
      'customHotkeyUnbound',
      'customHotkeyPresets',
      'presetFileExplorer',
      'presetTaskManager',
    ] as const;

    for (const { file, data } of locales) {
      const gestureEditor = data.gestureEditor as { builtin: Record<string, unknown> };
      const showStartMenu = gestureEditor.builtin.showStartMenu;
      expect(typeof showStartMenu, `${file} missing gestureEditor.builtin.showStartMenu`).toBe('string');
      expect((showStartMenu as string).trim().length).toBeGreaterThan(0);
      const hotcorner = data.hotcorner as Record<string, unknown>;
      for (const k of hcKeys) {
        const val = hotcorner[k];
        expect(typeof val, `${file} missing hotcorner.${k}`).toBe('string');
        expect((val as string).trim().length).toBeGreaterThan(0);
      }
    }
  });

  it('renders custom hotkey badge and applies quick preset chips via hotcorner.updateSettings', async () => {
    render(<HotCornerPage />);

    await waitFor(() => {
      expect(screen.getByText('hotcorner.customHotkeySectionTitle')).toBeTruthy();
    });

    // 左上角已绑定 Win+Tab 徽章显示
    expect(screen.getByRole('button', { name: 'Win+Tab' })).toBeTruthy();

    // 点击 Ctrl+Shift+Esc 预设芯片应提交 hotkey 更新
    const taskMgrPreset = screen.getByRole('button', { name: /hotcorner\.presetTaskManager/i });
    fireEvent.click(taskMgrPreset);

    await waitFor(() => {
      const updateCall = mockBridgeRequest.mock.calls.find(
        (call) => call[0] === 'hotcorner.updateSettings',
      );
      expect(updateCall).toBeTruthy();
      expect(updateCall?.[1]).toEqual({
        corners: {
          topLeft: { actionType: 'hotkey', commandIndex: -1, keyStroke: 'Ctrl+Shift+Escape' },
          topRight: { actionType: 'builtin', commandIndex: 47, keyStroke: '' },
          bottomLeft: { actionType: 'none', commandIndex: -1, keyStroke: '' },
          bottomRight: { actionType: 'none', commandIndex: -1, keyStroke: '' },
        },
      });
    });
  });
});
