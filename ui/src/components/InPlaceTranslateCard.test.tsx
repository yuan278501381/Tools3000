/* @vitest-environment jsdom */

import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { cleanup, render, screen, fireEvent, waitFor } from '@testing-library/react';
import { InPlaceTranslateCard } from './InPlaceTranslateCard';

const bridgeRequestMock = vi.fn();

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { language: 'zh-CN' },
  }),
}));

vi.mock('../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
}));

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
  },
}));

describe('InPlaceTranslateCard', () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    bridgeRequestMock.mockReset();
    bridgeRequestMock.mockImplementation(async (method: string, params?: Record<string, unknown>) => {
      if (method === 'translate.getSettings') {
        return {
          provider: 'free_auto',
          targetLang: 'zh-Hans',
          secondaryTargetLang: 'en',
          freePrimary: 'edge',
          openaiBaseUrl: 'https://api.openai.com/v1',
          openaiModel: 'gpt-4o-mini',
          hasOpenaiApiKey: false,
          openaiApiKeyMasked: '',
          deeplEndpoint: '',
          hasDeeplApiKey: false,
          deeplApiKeyMasked: '',
          timeoutSec: 15,
        };
      }
      if (method === 'translate.updateSettings') {
        return {
          success: true,
          settings: {
            provider: (params?.provider as string) || 'openai',
            targetLang: 'zh-Hans',
            secondaryTargetLang: 'en',
            freePrimary: 'edge',
            openaiBaseUrl: (params?.openaiBaseUrl as string) || 'http://127.0.0.1:11434/v1',
            openaiModel: (params?.openaiModel as string) || 'qwen2.5:7b',
            hasOpenaiApiKey: Boolean(params?.openaiApiKey),
            openaiApiKeyMasked: params?.openaiApiKey ? 'sk-...1234' : '',
            deeplEndpoint: '',
            hasDeeplApiKey: false,
            deeplApiKeyMasked: '',
            timeoutSec: 15,
          },
        };
      }
      if (method === 'translate.testConnection') {
        return {
          success: true,
          providerUsed: 'edge_free',
          resolvedTargetLang: 'zh-Hans',
          elapsedMs: 142,
          sampleOutput: '你好，Tools3000！',
        };
      }
      return { success: true };
    });
  });

  it('defaults to Free AI mode hiding developer Base URL / API Key inputs and runs on-demand test', async () => {
    bridgeRequestMock.mockImplementation(async (method: string) => {
      if (method === 'translate.getSettings') {
        return {
          provider: 'openai',
          targetLang: 'zh-Hans',
          secondaryTargetLang: 'en',
          freePrimary: 'edge',
          openaiBaseUrl: 'https://index-translate.bilibili.com/v1',
          openaiModel: 'Index-Translate-9B',
          hasOpenaiApiKey: false,
          openaiApiKeyMasked: '',
          deeplEndpoint: '',
          hasDeeplApiKey: false,
          deeplApiKeyMasked: '',
          timeoutSec: 15,
        };
      }
      if (method === 'translate.testConnection') {
        return {
          success: true,
          providerUsed: 'index_translate',
          resolvedTargetLang: 'zh-Hans',
          elapsedMs: 218,
          sampleOutput: '你好，Tools3000！',
        };
      }
      return { success: true };
    });

    render(<InPlaceTranslateCard />);

    expect(await screen.findByText('translate.badgePublicFreeAi')).toBeTruthy();
    expect(await screen.findByText('translate.indexTranslateNotice')).toBeTruthy();
    // 渐进式披露：免费 AI 模式下严禁暴露 Base URL 与 API 密钥输入框
    expect(document.getElementById('translate-openai-base-url')).toBeNull();
    expect(document.getElementById('translate-openai-api-key')).toBeNull();

    const testBtn = await screen.findByRole('button', { name: /translate\.testConnectionBtn/i });
    fireEvent.click(testBtn);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'translate.testConnection',
        expect.objectContaining({
          provider: 'openai',
          openaiBaseUrl: 'https://index-translate.bilibili.com/v1',
          openaiModel: 'Index-Translate-9B',
        }),
      );
    });

    expect(await screen.findByText(/218 ms/)).toBeTruthy();
  });

  it('loads zero-config free dual engine settings and runs on-demand connection test', async () => {
    render(<InPlaceTranslateCard />);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('translate.getSettings', undefined, { silent: true });
    });

    expect(document.getElementById('translate-openai-base-url')).toBeNull();
    const testBtn = await screen.findByRole('button', { name: /translate\.testConnectionBtn/i });
    fireEvent.click(testBtn);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'translate.testConnection',
        expect.objectContaining({ provider: 'free_auto', targetLang: 'zh-Hans' }),
      );
    });

    expect(await screen.findByText(/142 ms/)).toBeTruthy();
    expect(await screen.findByText(/你好，Tools3000！/)).toBeTruthy();
  });

  it('reveals custom API panel and applies local Ollama offline preset', async () => {
    bridgeRequestMock.mockImplementation(async (method: string, params?: Record<string, unknown>) => {
      if (method === 'translate.getSettings') {
        return {
          provider: 'openai',
          targetLang: 'zh-Hans',
          secondaryTargetLang: 'en',
          freePrimary: 'edge',
          openaiBaseUrl: 'https://api.openai.com/v1',
          openaiModel: 'gpt-4o-mini',
          hasOpenaiApiKey: true,
          openaiApiKeyMasked: 'sk-...9876',
          deeplEndpoint: '',
          hasDeeplApiKey: false,
          deeplApiKeyMasked: '',
          timeoutSec: 15,
        };
      }
      if (method === 'translate.updateSettings') {
        return {
          success: true,
          settings: {
            provider: 'openai',
            targetLang: 'zh-Hans',
            secondaryTargetLang: 'en',
            freePrimary: 'edge',
            openaiBaseUrl: (params?.openaiBaseUrl as string) || 'http://127.0.0.1:11434/v1',
            openaiModel: (params?.openaiModel as string) || 'qwen2.5:7b',
            hasOpenaiApiKey: true,
            openaiApiKeyMasked: 'sk-...9876',
            deeplEndpoint: '',
            hasDeeplApiKey: false,
            deeplApiKeyMasked: '',
            timeoutSec: 15,
          },
        };
      }
      return { success: true };
    });

    render(<InPlaceTranslateCard />);

    expect(await screen.findByText('sk-...9876')).toBeTruthy();

    const ollamaBtn = await screen.findByRole('button', { name: /translate\.presetOllama/i });
    fireEvent.click(ollamaBtn);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'translate.updateSettings',
        expect.objectContaining({
          provider: 'openai',
          openaiBaseUrl: 'http://127.0.0.1:11434/v1',
          openaiModel: 'qwen2.5:7b',
        }),
      );
    });
  });

  it('switches from Custom API back to Free AI mode and toggles 2B/9B/35B models', async () => {
    bridgeRequestMock.mockImplementation(async (method: string, params?: Record<string, unknown>) => {
      if (method === 'translate.getSettings') {
        return {
          provider: 'openai',
          targetLang: 'zh-Hans',
          secondaryTargetLang: 'en',
          freePrimary: 'edge',
          openaiBaseUrl: 'https://api.openai.com/v1',
          openaiModel: 'gpt-4o-mini',
          hasOpenaiApiKey: true,
          openaiApiKeyMasked: 'sk-...9876',
          deeplEndpoint: '',
          hasDeeplApiKey: false,
          deeplApiKeyMasked: '',
          timeoutSec: 15,
        };
      }
      if (method === 'translate.updateSettings') {
        return {
          success: true,
          settings: {
            provider: 'openai',
            targetLang: 'zh-Hans',
            secondaryTargetLang: 'en',
            freePrimary: 'edge',
            openaiBaseUrl: (params?.openaiBaseUrl as string) || 'https://index-translate.bilibili.com/v1',
            openaiModel: (params?.openaiModel as string) || 'Index-Translate-9B',
            hasOpenaiApiKey: true,
            openaiApiKeyMasked: 'sk-...9876',
            deeplEndpoint: '',
            hasDeeplApiKey: false,
            deeplApiKeyMasked: '',
            timeoutSec: 15,
          },
        };
      }
      return { success: true };
    });

    render(<InPlaceTranslateCard />);

    const freeAiCard = await screen.findByRole('radio', { name: /translate\.modeFreeAiTitle/i });
    fireEvent.click(freeAiCard);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'translate.updateSettings',
        expect.objectContaining({
          provider: 'openai',
          openaiBaseUrl: 'https://index-translate.bilibili.com/v1',
          openaiModel: 'Index-Translate-9B',
        }),
      );
    });

    expect(await screen.findByText('translate.indexTranslateNotice')).toBeTruthy();

    const fastModelBtn = await screen.findByRole('button', { name: /translate\.indexModelFast/i });
    fireEvent.click(fastModelBtn);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'translate.updateSettings',
        expect.objectContaining({
          provider: 'openai',
          openaiBaseUrl: 'https://index-translate.bilibili.com/v1',
          openaiModel: 'Index-Translate-2B',
        }),
      );
    });
  });

  it('defaults screenshot translation presentation to ephemeral overlay decoupled from pins and saves user selection (#118/#139)', async () => {
    render(<InPlaceTranslateCard />);

    const selectTrigger = await waitFor(() => {
      const el = document.getElementById('translate-capture-presentation');
      expect(el).not.toBeNull();
      return el as HTMLButtonElement;
    });
    expect(selectTrigger.textContent).toContain('translate.presentationEphemeral');

    fireEvent.click(selectTrigger);
    const workbenchOpt = await screen.findByText('translate.presentationWorkbench');
    fireEvent.click(workbenchOpt);

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith(
        'translate.updateSettings',
        expect.objectContaining({
          capturePresentation: 'workbench',
        }),
      );
    });
  });
});
