// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { HotCornerPage } from './HotCornerPage';
import { BUILTIN_COMMAND_KEYS } from '../components/gestureModel';
import zhLocale from '../i18n/locales/zh.json';
import zhTwLocale from '../i18n/locales/zh-TW.json';
import enLocale from '../i18n/locales/en.json';
import jaLocale from '../i18n/locales/ja.json';
import koLocale from '../i18n/locales/ko.json';
import ruLocale from '../i18n/locales/ru.json';
import ptBrLocale from '../i18n/locales/pt-BR.json';
import esLocale from '../i18n/locales/es.json';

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

  it('includes showStartMenu at BuiltinCommand index 47 and localizes all Issue #57 keys across 8 locales', () => {
    expect(BUILTIN_COMMAND_KEYS[47]).toBe('gestureEditor.builtin.showStartMenu');
    const locales = [zhLocale, zhTwLocale, enLocale, jaLocale, koLocale, ruLocale, ptBrLocale, esLocale];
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

    for (const loc of locales) {
      expect(typeof loc.gestureEditor.builtin.showStartMenu).toBe('string');
      expect(loc.gestureEditor.builtin.showStartMenu.trim().length).toBeGreaterThan(0);
      for (const k of hcKeys) {
        const val = (loc.hotcorner as Record<string, unknown>)[k];
        expect(typeof val).toBe('string');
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
