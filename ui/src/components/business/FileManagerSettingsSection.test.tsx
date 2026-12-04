/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { FileManagerSettingsSection } from './FileManagerSettingsSection';

const bridgeRequestMock = vi.fn();
const toastMock = {
  success: vi.fn(),
  error: vi.fn(),
  info: vi.fn(),
};

vi.mock('../../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
}));

vi.mock('sonner', () => ({
  toast: {
    success: (...args: unknown[]) => toastMock.success(...args),
    error: (...args: unknown[]) => toastMock.error(...args),
    info: (...args: unknown[]) => toastMock.info(...args),
  },
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, fallbackOrOpts?: string | { defaultValue?: string; name?: string; count?: number }) => {
      if (typeof fallbackOrOpts === 'string') return fallbackOrOpts;
      if (fallbackOrOpts && typeof fallbackOrOpts === 'object' && typeof fallbackOrOpts.defaultValue === 'string') {
        return fallbackOrOpts.defaultValue
          .replace('{{name}}', String(fallbackOrOpts.name ?? ''))
          .replace('{{count}}', String(fallbackOrOpts.count ?? ''));
      }
      return key;
    },
  }),
}));

describe('FileManagerSettingsSection', () => {
  afterEach(() => cleanup());

  const baseDetected = [
    {
      id: 'arke',
      name: 'Arke',
      exePath: 'C:\\Users\\demo\\AppData\\Local\\Programs\\Arke\\Arke.exe',
      openFolderArgs: '"{dir}"',
      selectFileArgs: '"{dir}"',
      installed: true,
      isSystemDefault: true,
    },
    {
      id: 'rustyfiles',
      name: 'RustyFiles',
      exePath: '',
      openFolderArgs: '"{dir}"',
      selectFileArgs: '/select,"{path}"',
      installed: false,
      isSystemDefault: false,
    },
    {
      id: 'explorer',
      name: 'Windows Explorer',
      exePath: 'C:\\Windows\\explorer.exe',
      openFolderArgs: '"{dir}"',
      selectFileArgs: '/select,"{path}"',
      installed: true,
      isSystemDefault: false,
    },
    {
      id: 'dopus',
      name: 'Directory Opus',
      exePath: '',
      openFolderArgs: '/acmd Go "{dir}" NEWTAB=findexisting',
      selectFileArgs: '/acmd Go "{path}" NEWTAB=findexisting',
      installed: false,
      isSystemDefault: false,
    },
  ];

  beforeEach(() => {
    bridgeRequestMock.mockReset();
    toastMock.success.mockReset();
    toastMock.error.mockReset();
    toastMock.info.mockReset();

    let serverState = {
      mode: 'auto',
      presetId: 'explorer',
      customExePath: '',
      customOpenFolderArgs: '"{dir}"',
      customSelectFileArgs: '"{path}"',
    };

    const buildPayload = () => ({
      success: true,
      ...serverState,
      systemDefaultExePath: 'C:\\Users\\demo\\AppData\\Local\\Programs\\Arke\\Arke.exe',
      systemDefaultPresetId: 'arke',
      effective:
        serverState.mode === 'custom'
          ? {
              configuredMode: 'custom',
              resolvedId: 'custom',
              displayName: serverState.customExePath.toLowerCase().includes('rustyfiles')
                ? 'RustyFiles'
                : 'CustomFM',
              exePath: serverState.customExePath,
              valid: Boolean(serverState.customExePath),
              fallbackToExplorer: !serverState.customExePath,
              fallbackReason: serverState.customExePath ? '' : 'custom_exe_empty',
            }
          : serverState.mode === 'preset'
            ? {
                configuredMode: 'preset',
                resolvedId: serverState.presetId,
                displayName: serverState.presetId === 'explorer' ? 'Windows Explorer' : 'Arke',
                exePath: serverState.presetId === 'explorer' ? 'C:\\Windows\\explorer.exe' : 'C:\\Apps\\Arke.exe',
                valid: true,
                fallbackToExplorer: false,
                fallbackReason: '',
              }
            : {
                configuredMode: 'auto',
                resolvedId: 'arke',
                displayName: 'Arke',
                exePath: 'C:\\Users\\demo\\AppData\\Local\\Programs\\Arke\\Arke.exe',
                valid: true,
                fallbackToExplorer: false,
                fallbackReason: '',
              },
      detected: baseDetected,
    });

    bridgeRequestMock.mockImplementation(async (method: string, params?: Record<string, unknown>) => {
      if (method === 'general.getFileManagerConfig') {
        return buildPayload();
      }
      if (method === 'general.updateFileManagerConfig') {
        serverState = {
          mode: (params?.mode as string) ?? serverState.mode,
          presetId: (params?.presetId as string) ?? serverState.presetId,
          customExePath: (params?.customExePath as string) ?? serverState.customExePath,
          customOpenFolderArgs: (params?.customOpenFolderArgs as string) ?? serverState.customOpenFolderArgs,
          customSelectFileArgs: (params?.customSelectFileArgs as string) ?? serverState.customSelectFileArgs,
        };
        return buildPayload();
      }
      if (method === 'general.browseFileManagerExe') {
        return {
          accepted: true,
          exePath: '"C:\\Users\\demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe"',
        };
      }
      if (method === 'general.testFileManager') {
        return {
          success: true,
          path: 'C:\\Users\\demo\\AppData\\Roaming\\Tools3000',
          displayName: 'RustyFiles',
        };
      }
      return { success: true };
    });
  });

  it('prevents accidental mode overwrite when merely browsing tabs and auto-fills preset args on browse', async () => {
    render(<FileManagerSettingsSection />);

    await waitFor(() => {
      expect(screen.getAllByText('Arke').length).toBeGreaterThan(0);
    });

    // 切到自定义命令页签不应立即写入 mode='custom'
    fireEvent.click(screen.getByRole('radio', { name: 'Custom Command' }));
    expect(bridgeRequestMock).not.toHaveBeenCalledWith('general.updateFileManagerConfig', expect.anything());

    // 点击「浏览...」选择带引号的 rustyfiles.exe，自动去引号并套用预设推荐参数
    fireEvent.click(screen.getByRole('button', { name: 'Browse...' }));
    await waitFor(() => {
      const exeInput = screen.getByLabelText('File Manager Executable (.exe)') as HTMLInputElement;
      expect(exeInput.value).toBe('C:\\Users\\demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe');
      const selectInput = screen.getByLabelText('Select File Arguments') as HTMLInputElement;
      expect(selectInput.value).toBe('/select,"{path}"');
    });

    // 点击「Save & Enable」落盘自定义命令
    fireEvent.click(screen.getByRole('button', { name: 'Save & Enable' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.updateFileManagerConfig', {
        mode: 'custom',
        customExePath: 'C:\\Users\\demo\\AppData\\Local\\rustyfiles\\current\\rustyfiles.exe',
        customOpenFolderArgs: '"{dir}"',
        customSelectFileArgs: '/select,"{path}"',
      });
    });

    // 关键回归（Issue #62）：保存自定义后，再点「Installed Manager」仅仅浏览列表，严禁静默覆盖已保存的 custom 模式！
    bridgeRequestMock.mockClear();
    fireEvent.click(screen.getByRole('radio', { name: 'Installed Manager' }));
    await waitFor(() => {
      expect(screen.getByText('Windows Explorer')).toBeTruthy();
    });
    expect(bridgeRequestMock).not.toHaveBeenCalledWith('general.updateFileManagerConfig', expect.anything());
    // 顶部生效条依然保持自定义 RustyFiles
    expect(screen.getByRole('status').textContent).toContain('RustyFiles');

    const dopusBtn = screen.getByRole('radio', { name: /Directory Opus/i }) as HTMLButtonElement;
    expect(dopusBtn.disabled).toBe(true);

    // 显式点击某张已安装卡片后，才真正切换为 preset 模式
    fireEvent.click(screen.getByRole('radio', { name: /Windows Explorer/i }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.updateFileManagerConfig', {
        mode: 'preset',
        presetId: 'explorer',
      });
    });

    // 点击「Re-detect」应透传 forceRefresh: true 绕过 60s 缓存
    fireEvent.click(screen.getByRole('button', { name: 'Re-detect' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'general.getFileManagerConfig',
        { forceRefresh: true },
        { silent: true },
      );
    });

    // 点击「Test Open」弹出包含管理器名称的反馈
    fireEvent.click(screen.getByRole('button', { name: 'Test Open' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.testFileManager');
      expect(toastMock.success).toHaveBeenCalledWith('Opened test folder with RustyFiles');
    });
  });

  it('surfaces explicit fallback warning and error toast when configured custom exe is missing', async () => {
    bridgeRequestMock.mockImplementation(async (method: string) => {
      if (method === 'general.getFileManagerConfig') {
        return {
          success: true,
          mode: 'custom',
          presetId: 'explorer',
          customExePath: 'Z:\\Missing\\rustyfiles.exe',
          customOpenFolderArgs: '"{dir}"',
          customSelectFileArgs: '/select,"{path}"',
          systemDefaultExePath: '',
          systemDefaultPresetId: 'explorer',
          effective: {
            configuredMode: 'custom',
            resolvedId: 'explorer',
            displayName: 'Windows Explorer',
            exePath: 'Z:\\Missing\\rustyfiles.exe',
            valid: false,
            fallbackToExplorer: true,
            fallbackReason: 'custom_exe_not_found',
          },
          detected: baseDetected,
        };
      }
      if (method === 'general.testFileManager') {
        return {
          success: false,
          errorCode: 'CUSTOM_EXE_NOT_FOUND',
        };
      }
      return { success: true };
    });

    render(<FileManagerSettingsSection />);
    await waitFor(() => {
      const status = screen.getByRole('status');
      expect(status.textContent).toContain('Fallback to Windows Explorer');
      expect(status.textContent).toContain('Configured executable was not found');
    });

    fireEvent.click(screen.getByRole('button', { name: 'Test Open' }));
    await waitFor(() => {
      expect(toastMock.error).toHaveBeenCalledWith(
        'Test failed: configured executable not found; please verify the path',
      );
    });
  });
});
