/* @vitest-environment jsdom */

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CustomLanguagePackPanel } from './CustomLanguagePackPanel';
import { TitleBar } from '../TitleBar';
import { GeneralPage } from '../../pages/GeneralPage';
import * as bridge from '../../hooks/useBridge';
import {
  CUSTOM_LANG_PACKS_CHANGED_EVENT,
  type CustomLanguagePackSummary,
} from '../../i18n/customPacks';

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>();
  return {
    ...actual,
    useTranslation: () => ({
      t: (key: string, fallbackOrOpts?: string | Record<string, unknown>) => {
        if (typeof fallbackOrOpts === 'string') return fallbackOrOpts;
        if (fallbackOrOpts && typeof fallbackOrOpts.defaultValue === 'string') {
          let text = fallbackOrOpts.defaultValue;
          for (const [k, v] of Object.entries(fallbackOrOpts)) {
            if (k !== 'defaultValue') {
              text = text.replace(new RegExp(`\\{\\{\\s*${k}\\s*\\}\\}`, 'g'), String(v));
            }
          }
          return text;
        }
        return key;
      },
      i18n: {
        language: 'en',
        resolvedLanguage: 'en',
        changeLanguage: vi.fn().mockResolvedValue(undefined),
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

const SAMPLE_PACKS: CustomLanguagePackSummary[] = [
  {
    id: 'de-DE',
    name: 'German (Refined)',
    nativeName: 'Deutsch (Feinschliff)',
    dir: 'ltr',
    baseLocale: 'de-DE',
    author: 'community-de',
    fileName: 'de-DE.t3klang.json',
    fileSizeBytes: 15360,
    uiCount: 120,
    nativeCount: 24,
    isOfficialOverride: true,
    officialTag: 'de-DE',
  },
  {
    id: 'he-IL',
    name: 'Hebrew',
    nativeName: 'עברית',
    dir: 'rtl',
    baseLocale: 'en-US',
    author: 'community-il',
    fileName: 'he-IL.t3klang.json',
    fileSizeBytes: 24576,
    uiCount: 840,
    nativeCount: 95,
    isOfficialOverride: false,
  },
];

describe('CustomLanguagePackPanel & Language Selector Integration', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    vi.spyOn(bridge, 'useBridgeEvent').mockImplementation(() => {});
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('starts collapsed, expands on click, exports .t3klang.json with flattened UI entries, and displays path + counts', async () => {
    const bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'i18n.exportLanguagePack') {
        return {
          success: true,
          path: 'C:\\Users\\demo\\Desktop\\en-US.template.t3klang.json',
          uiCount: 1850,
          nativeCount: 210,
        };
      }
      return { success: true };
    });

    const onRefreshPacks = vi.fn().mockResolvedValue(SAMPLE_PACKS);
    const onActivate = vi.fn().mockResolvedValue(undefined);

    render(
      <CustomLanguagePackPanel
        currentLanguagePreference="de-DE"
        packs={SAMPLE_PACKS}
        packsDirectory="C:\\Users\\demo\\AppData\\Roaming\\Tools3000\\locales"
        onRefreshPacks={onRefreshPacks}
        onActivateLanguagePreference={onActivate}
      />,
    );

    // 默认折叠，且折叠条显示已安装数与当前生效覆盖包状态
    expect(screen.queryByTestId('custom-lang-pack-body')).toBeNull();
    expect(screen.getByTestId('custom-lang-active-summary').textContent).toContain('Deutsch (Feinschliff)');

    // 点击展开
    fireEvent.click(screen.getByTestId('custom-lang-pack-toggle'));
    expect(screen.getByTestId('custom-lang-pack-body')).not.toBeNull();

    // 切换至「全新语种模板（基于英文）」并点击导出
    fireEvent.click(screen.getByTestId('custom-lang-export-mode-template'));
    await act(async () => {
      fireEvent.click(screen.getByTestId('custom-lang-export-btn'));
    });

    await waitFor(() => {
      expect(screen.getByTestId('custom-lang-export-feedback')).not.toBeNull();
    });

    const exportCall = bridgeSpy.mock.calls.find(([method]) => method === 'i18n.exportLanguagePack');
    expect(exportCall).toBeDefined();
    const exportParams = exportCall?.[1] as { baseLang: string; mode: string; uiEntries: Record<string, string> };
    expect(exportParams.baseLang).toBe('en-US');
    expect(exportParams.mode).toBe('template');
    expect(exportParams.uiEntries['common.save']).toBe('Save');

    const feedback = screen.getByTestId('custom-lang-export-feedback');
    expect(feedback.textContent).toContain('1850');
    expect(feedback.textContent).toContain('210');
    expect(feedback.textContent).toContain('en-US.template.t3klang.json');
  });

  it('surfaces validation errors and placeholder mismatches clearly on failed import instead of swallowing them', async () => {
    vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'i18n.importLanguagePack') {
        return {
          success: false,
          errors: [
            'Placeholder mismatch in key "general.accentApplied": expected {{name}}',
            'Invalid meta.id format',
          ],
          error: 'Validation failed',
        };
      }
      return { success: true };
    });

    render(
      <CustomLanguagePackPanel
        currentLanguagePreference="en-US"
        packs={[]}
        onRefreshPacks={vi.fn().mockResolvedValue([])}
        onActivateLanguagePreference={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    fireEvent.click(screen.getByTestId('custom-lang-pack-toggle'));
    expect(screen.getByTestId('custom-lang-empty')).not.toBeNull();

    await act(async () => {
      fireEvent.click(screen.getByTestId('custom-lang-import-btn'));
    });

    const errorBox = screen.getByTestId('custom-lang-errors');
    expect(errorBox.textContent).toContain('general.accentApplied');
    expect(errorBox.textContent).toContain('Invalid meta.id format');
  });

  it('imports, activates, reloads, opens folder, and removes custom packs with fallback restoration', async () => {
    const newPack: CustomLanguagePackSummary = {
      id: 'uk-UA',
      name: 'Ukrainian',
      nativeName: 'Українська',
      dir: 'ltr',
      baseLocale: 'en-US',
      fileName: 'uk-UA.t3klang.json',
      fileSizeBytes: 18432,
      uiCount: 910,
      nativeCount: 80,
      isOfficialOverride: false,
    };

    const bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'i18n.importLanguagePack') {
        return {
          success: true,
          pack: newPack,
          warnings: ['Skipped 1 unknown key: legacy.unused'],
        };
      }
      if (method === 'i18n.openCustomPacksFolder') {
        return { success: true };
      }
      if (method === 'i18n.reloadCustomPacks') {
        return { success: true, packs: [...SAMPLE_PACKS, newPack] };
      }
      if (method === 'i18n.removeCustomPack') {
        return { success: true, fallbackLanguage: 'en-US' };
      }
      if (method === 'i18n.getCustomPackPayload') {
        return { success: true, found: false };
      }
      return { success: true };
    });

    const onRefreshPacks = vi.fn().mockResolvedValue([...SAMPLE_PACKS, newPack]);
    const onActivate = vi.fn().mockResolvedValue(undefined);
    const changedListener = vi.fn();
    window.addEventListener(CUSTOM_LANG_PACKS_CHANGED_EVENT, changedListener);

    render(
      <CustomLanguagePackPanel
        currentLanguagePreference="custom:he-IL"
        packs={SAMPLE_PACKS}
        onRefreshPacks={onRefreshPacks}
        onActivateLanguagePreference={onActivate}
      />,
    );

    fireEvent.click(screen.getByTestId('custom-lang-pack-toggle'));

    // 验证已安装包列表展示 RTL 徽章、类型胶囊和条数
    const hebrewItem = screen.getByTestId('custom-lang-pack-item-he-IL');
    expect(hebrewItem.textContent).toContain('עברית');
    expect(hebrewItem.textContent).toContain('RTL Layout');
    expect(hebrewItem.textContent).toContain('840 UI + 95 Native');

    // 导入成功并立即激活 custom:uk-UA，同时展示 warnings
    await act(async () => {
      fireEvent.click(screen.getByTestId('custom-lang-import-btn'));
    });
    expect(onActivate).toHaveBeenCalledWith('custom:uk-UA');
    expect(screen.getByTestId('custom-lang-warnings').textContent).toContain('legacy.unused');
    expect(changedListener).toHaveBeenCalled();

    // 打开目录与重载
    await act(async () => {
      fireEvent.click(screen.getByTestId('custom-lang-open-folder-btn'));
      fireEvent.click(screen.getByTestId('custom-lang-reload-btn'));
    });
    expect(bridgeSpy).toHaveBeenCalledWith('i18n.openCustomPacksFolder');
    expect(bridgeSpy).toHaveBeenCalledWith('i18n.reloadCustomPacks');

    // 激活官方覆盖包 de-DE
    onActivate.mockClear();
    await act(async () => {
      fireEvent.click(screen.getByTestId('custom-lang-activate-de-DE'));
    });
    expect(onActivate).toHaveBeenCalledWith('de-DE');

    // 移除当前激活的扩展语种 he-IL -> 回退至后端指定的 fallbackLanguage
    onActivate.mockClear();
    await act(async () => {
      fireEvent.click(screen.getByTestId('custom-lang-remove-he-IL'));
    });
    expect(bridgeSpy).toHaveBeenCalledWith('i18n.removeCustomPack', { id: 'he-IL' });
    expect(onActivate).toHaveBeenCalledWith('en-US');

    window.removeEventListener(CUSTOM_LANG_PACKS_CHANGED_EVENT, changedListener);
  });

  it('groups custom extension packs and badges overridden official languages in both TitleBar and GeneralPage dropdowns', async () => {
    vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'i18n.listCustomPacks') {
        return {
          success: true,
          directory: 'C:\\Users\\demo\\AppData\\Roaming\\Tools3000\\locales',
          packs: SAMPLE_PACKS,
        };
      }
      if (method === 'general.getSettings') {
        return {
          autoStart: false,
          runAsAdmin: false,
          minimizeToTray: true,
          checkUpdates: true,
          language: 'en-US',
          logLevel: 'info',
          theme: 'dark',
          accentColor: 'blue',
        };
      }
      if (method === 'window.isMaximized') {
        return { isMaximized: false };
      }
      if (method === 'i18n.getCustomPackPayload') {
        return { success: true, found: false };
      }
      return { success: true };
    });

    // 1. 验证 TitleBar 语言下拉菜单
    await act(async () => {
      render(<TitleBar />);
    });

    const langTrigger = screen.getByRole('button', { name: 'general.language' });
    await act(async () => {
      fireEvent.click(langTrigger);
    });

    await waitFor(() => {
      expect(screen.getByText('Custom Language Packs')).not.toBeNull();
    });
    expect(screen.getByText('עברית')).not.toBeNull();
    expect(screen.getByText('Overridden')).not.toBeNull();
    expect(screen.getByText('Custom · RTL')).not.toBeNull();

    cleanup();

    // 2. 验证 GeneralPage 语言 Select 下拉菜单与可折叠面板
    await act(async () => {
      render(<GeneralPage />);
    });

    await waitFor(() => {
      expect(screen.getByTestId('custom-lang-pack-panel')).not.toBeNull();
    });

    const selectBtn = document.getElementById('language') as HTMLButtonElement;
    expect(selectBtn).not.toBeNull();
    await act(async () => {
      fireEvent.click(selectBtn);
    });

    await waitFor(() => {
      expect(screen.getByText('Custom Language Packs')).not.toBeNull();
    });
    expect(screen.getByText('עברית')).not.toBeNull();
    expect(screen.getByText('Overridden')).not.toBeNull();
  });
});
