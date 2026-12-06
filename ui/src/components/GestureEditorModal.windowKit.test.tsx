// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { GestureEditorModal } from './GestureEditorModal';
import { BUILTIN_COMMAND_KEYS } from './gestureModel';
import { DEFAULT_WINDOW_MANAGER_SETTINGS, type WindowManagerResponse } from '../types/windowManager';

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

vi.mock('react-i18next', () => ({
  initReactI18next: { type: '3rdParty', init: () => {} },
  useTranslation: () => ({
    t: (key: string, opts?: string | Record<string, unknown>) => {
      if (typeof opts === 'string') return opts;
      if (opts && typeof opts === 'object' && 'count' in opts) {
        return `${String(opts.count)} apps`;
      }
      return key;
    },
  }),
}));

function readPath(obj: Record<string, unknown>, keyPath: string): unknown {
  return keyPath.split('.').reduce<unknown>((acc, seg) => {
    if (acc && typeof acc === 'object' && seg in (acc as Record<string, unknown>)) {
      return (acc as Record<string, unknown>)[seg];
    }
    return undefined;
  }, obj);
}

describe('GestureEditorModal WindowKit layout & workspace commands', () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    mockBridgeRequest.mockReset();
    const wmResp: WindowManagerResponse = {
      enabled: true,
      running: true,
      exeAvailable: true,
      settings: {
        ...DEFAULT_WINDOW_MANAGER_SETTINGS,
        snapZones: {
          ...DEFAULT_WINDOW_MANAGER_SETTINGS.snapZones,
          activeLayoutId: 'builtin-three-cols',
          layouts: [
            { id: 'builtin-two-cols', name: '双栏对半', type: 'grid', builtin: true },
            { id: 'builtin-three-cols', name: '三栏居中', type: 'grid', builtin: true },
          ],
        },
        workspaces: {
          ...DEFAULT_WINDOW_MANAGER_SETTINGS.workspaces,
          items: [
            {
              id: 'ws-dev-01',
              name: '研发工作区',
              apps: [
                {
                  exePath: 'C:\\Code.exe',
                  processName: 'Code.exe',
                  args: '',
                  monitorId: 'm1',
                },
              ],
            },
          ],
        },
      },
    };
    mockBridgeRequest.mockImplementation((method: string) => {
      if (method === 'windowManager.getSettings') return Promise.resolve(wmResp);
      return Promise.resolve({ ok: true });
    });
  });

  it('has all 6 new WindowKit builtin command keys localized across all available locales', () => {
    const newKeys = BUILTIN_COMMAND_KEYS.slice(38, 44);
    expect(newKeys).toEqual([
      'gestureEditor.builtin.windowKitOpenLayoutEditor',
      'gestureEditor.builtin.windowKitApplyLayout',
      'gestureEditor.builtin.windowKitLaunchWorkspace',
      'gestureEditor.builtin.windowKitStartWorkspaceCapture',
      'gestureEditor.builtin.windowKitRestoreAllTray',
      'gestureEditor.builtin.windowKitRescueOffscreen',
    ]);
    const locales = loadAllLocales();
    expect(locales.length).toBeGreaterThanOrEqual(8);
    for (const { file, data } of locales) {
      for (const k of newKeys) {
        const val = readPath(data, k);
        expect(typeof val, `${file} missing ${k}`).toBe('string');
        expect((val as string).trim().length).toBeGreaterThan(0);
      }
    }
  });

  it('persists builtinParam when saving a SnapZones layout gesture', async () => {
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        mapping={{
          id: 'g-layout',
          gestureCode: 'U-R',
          enabled: true,
          action: {
            type: 2,
            name: '切换三栏布局',
            builtinCmd: 39,
            builtinParam: 'builtin-three-cols',
          },
        }}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(mockBridgeRequest).toHaveBeenCalledWith('windowManager.getSettings', undefined, { silent: true });
    });

    const saveBtn = screen.getByRole('button', { name: 'common.save' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(false);
    fireEvent.click(saveBtn);

    expect(onSave).toHaveBeenCalledTimes(1);
    const saved = onSave.mock.calls[0][0];
    expect(saved.action.builtinCmd).toBe(39);
    expect(saved.action.builtinParam).toBe('builtin-three-cols');
  });

  it('blocks saving a launch-workspace gesture until a workspace target is chosen', async () => {
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        mapping={{
          id: 'g-ws-empty',
          gestureCode: 'D-U',
          enabled: true,
          action: {
            type: 2,
            name: '启动研发工作区',
            builtinCmd: 40,
            builtinParam: '',
          },
        }}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(mockBridgeRequest).toHaveBeenCalledWith('windowManager.getSettings', undefined, { silent: true });
    });

    const saveBtn = screen.getByRole('button', { name: 'common.save' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
  });

  it('respects persisted replaceSimilarTracks preference across modal mounts (Issue #56)', async () => {
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        mapping={{
          id: 'g-diag-ur',
          gestureCode: 'UR',
          enabled: true,
          action: {
            type: 0,
            name: 'Right Up',
            keyStroke: 'Ctrl+T',
          },
        }}
        replaceSimilarTracks={false}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    const checkbox = screen.getByRole('checkbox', {
      name: /replace all similar gesture tracks/i,
    }) as HTMLInputElement;
    expect(checkbox.checked).toBe(false);

    const saveBtn = screen.getByRole('button', { name: 'common.save' }) as HTMLButtonElement;
    fireEvent.click(saveBtn);

    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave.mock.calls[0][1]).toEqual({ replaceSimilarTracks: false });
  });

  it('displays localized preset name on open and preserves canonical raw name/description if unmodified', () => {
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        mapping={{
          id: 'g-preset-back',
          gestureCode: 'L',
          enabled: true,
          action: {
            type: 0,
            name: '后退',
            description: '网页/浏览器/文件管理器后退',
            keyStroke: 'Alt+Left',
          },
        }}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    const nameInput = screen.getByPlaceholderText('gestureEditor.actionNamePlaceholder') as HTMLInputElement;
    expect(nameInput.value).toBe('gesture.actions.back.name');

    const saveBtn = screen.getByRole('button', { name: 'common.save' }) as HTMLButtonElement;
    fireEvent.click(saveBtn);

    expect(onSave).toHaveBeenCalledTimes(1);
    const saved = onSave.mock.calls[0][0];
    expect(saved.action.name).toBe('后退');
    expect(saved.action.description).toBe('网页/浏览器/文件管理器后退');
  });

  it('persists ShellCommand (type 4) config and requires non-empty command only when hidden (Issue #98)', () => {
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        mapping={{
          id: 'g-shell-dr',
          gestureCode: 'D-R',
          enabled: true,
          action: {
            type: 4,
            name: 'Open Terminal Here',
            shellType: 'powershell',
            shellWorkingDirMode: 'context_window',
            shellWindowStyle: 'keep_open',
            shellCommand: '',
            shellUseWindowsTerminal: true,
            shellRunAsAdmin: false,
          },
        }}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    // keep_open 模式下允许留空命令直接打开当前目录终端
    const saveBtn = screen.getByRole('button', { name: 'common.save' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(false);
    fireEvent.click(saveBtn);

    expect(onSave).toHaveBeenCalledTimes(1);
    const saved = onSave.mock.calls[0][0];
    expect(saved.action.type).toBe(4);
    expect(saved.action.shellType).toBe('powershell');
    expect(saved.action.shellWorkingDirMode).toBe('context_window');
    expect(saved.action.shellWindowStyle).toBe('keep_open');
    expect(saved.action.shellUseWindowsTerminal).toBe(true);
    expect(saved.action.shellRunAsAdmin).toBe(false);
  });
});
