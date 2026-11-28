/* @vitest-environment jsdom */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { FileManagerSettingsSection } from './FileManagerSettingsSection';

const bridgeRequestMock = vi.fn();

vi.mock('../../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
}));

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
  },
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, fallback?: string) => (typeof fallback === 'string' ? fallback : key),
  }),
}));

describe('FileManagerSettingsSection', () => {
  afterEach(() => cleanup());

  beforeEach(() => {
    bridgeRequestMock.mockReset();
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

    bridgeRequestMock.mockImplementation(async (method: string, params?: Record<string, unknown>) => {
      if (method === 'general.getFileManagerConfig') {
        return {
          success: true,
          mode: 'auto',
          presetId: 'explorer',
          customExePath: '',
          customOpenFolderArgs: '"{dir}"',
          customSelectFileArgs: '"{path}"',
          systemDefaultExePath: 'C:\\Users\\demo\\AppData\\Local\\Programs\\Arke\\Arke.exe',
          systemDefaultPresetId: 'arke',
          detected: baseDetected,
        };
      }
      if (method === 'general.updateFileManagerConfig') {
        return {
          success: true,
          mode: params?.mode ?? 'auto',
          presetId: params?.presetId ?? 'explorer',
          customExePath: params?.customExePath ?? '',
          customOpenFolderArgs: params?.customOpenFolderArgs ?? '"{dir}"',
          customSelectFileArgs: params?.customSelectFileArgs ?? '"{path}"',
          systemDefaultExePath: 'C:\\Users\\demo\\AppData\\Local\\Programs\\Arke\\Arke.exe',
          systemDefaultPresetId: 'arke',
          detected: baseDetected,
        };
      }
      if (method === 'general.testFileManager') {
        return { success: true, path: 'C:\\Users\\demo\\AppData\\Roaming\\Tools3000' };
      }
      return { success: true };
    });
  });

  it('displays detected system default Arke in auto mode and supports switching to preset, custom, and test open', async () => {
    render(<FileManagerSettingsSection />);

    await waitFor(() => {
      expect(screen.getByText('Arke')).toBeTruthy();
      expect(screen.getByText('C:\\Users\\demo\\AppData\\Local\\Programs\\Arke\\Arke.exe')).toBeTruthy();
    });

    // 切到预设模式并选择 Windows Explorer
    fireEvent.click(screen.getByRole('radio', { name: 'Installed Manager' }));
    await waitFor(() => {
      expect(screen.getByText('Windows Explorer')).toBeTruthy();
    });
    const dopusBtn = screen.getByRole('radio', { name: /Directory Opus/i }) as HTMLButtonElement;
    expect(dopusBtn.disabled).toBe(true);

    fireEvent.click(screen.getByRole('radio', { name: /Windows Explorer/i }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.updateFileManagerConfig', {
        mode: 'preset',
        presetId: 'explorer',
      });
    });

    // 切到自定义命令模式并保存
    fireEvent.click(screen.getByRole('radio', { name: 'Custom Command' }));
    const exeInput = await screen.findByLabelText('File Manager Executable (.exe)');
    fireEvent.change(exeInput, { target: { value: 'D:\\Tools\\CustomFM.exe' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Command' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.updateFileManagerConfig', {
        mode: 'custom',
        customExePath: 'D:\\Tools\\CustomFM.exe',
        customOpenFolderArgs: '"{dir}"',
        customSelectFileArgs: '"{path}"',
      });
    });

    // 点击测试打开
    fireEvent.click(screen.getByRole('button', { name: 'Test Open' }));
    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.testFileManager');
    });
  });
});
