// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, act, fireEvent, cleanup } from '@testing-library/react';

const bridgeRequestMock = vi.fn();

vi.mock('./hooks/useBridge', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./hooks/useBridge')>();
  return {
    ...actual,
    bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
  };
});

const stableT = (key: string) => key;
const stableI18n = { language: 'zh', resolvedLanguage: 'zh', changeLanguage: vi.fn() };
const stableTranslation = { t: stableT, i18n: stableI18n };

vi.mock('react-i18next', () => ({
  useTranslation: () => stableTranslation,
  initReactI18next: { type: '3rdParty', init: vi.fn() },
}));

import SearchApp from './SearchApp';

describe('SearchApp Icon Coalescing & Visible-First Batching (#59)', () => {
  beforeEach(() => {
    bridgeRequestMock.mockReset();
    localStorage.clear();
    if (typeof globalThis.ResizeObserver === 'undefined') {
      class ResizeObserverStub {
        observe() {}
        unobserve() {}
        disconnect() {}
      }
      vi.stubGlobal('ResizeObserver', ResizeObserverStub);
    }
    if (typeof window.matchMedia !== 'function') {
      Object.defineProperty(window, 'matchMedia', {
        writable: true,
        value: vi.fn().mockImplementation((query: string) => ({
          matches: false,
          media: query,
          onchange: null,
          addListener: vi.fn(),
          removeListener: vi.fn(),
          addEventListener: vi.fn(),
          removeEventListener: vi.fn(),
          dispatchEvent: vi.fn(),
        })),
      });
    }
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('coalesces row icon requests into bounded <=24 search.batchGetIcons calls with zero per-row search.getFileIcon storms', async () => {
    const exeResults = Array.from({ length: 60 }, (_, idx) => ({
      name: `app_${idx}.exe`,
      path: `D:\\Tools\\app_${idx}.exe`,
      directory: 'D:\\Tools',
      extension: '.exe',
      isDirectory: false,
      size: 1024 * (idx + 1),
      modifiedTime: 0,
      score: 1000 - idx,
    }));

    const singleIconCalls: unknown[] = [];
    const batchIconCalls: Array<{ items: unknown[] }> = [];

    bridgeRequestMock.mockImplementation(async (method: string, params?: unknown) => {
      if (method === 'search.getFileIcon') {
        singleIconCalls.push(params);
        return { success: true, iconBase64: '' };
      }
      if (method === 'search.batchGetIcons') {
        const p = (params as { items?: unknown[] }) || { items: [] };
        batchIconCalls.push({ items: p.items || [] });
        const icons: Record<string, string> = {};
        for (const item of p.items || []) {
          const rec = item as { key?: string };
          if (rec.key) icons[rec.key] = 'data:image/png;base64,AA==';
        }
        return { success: true, icons, truncated: false };
      }
      if (method === 'search.query') {
        const p = (params as { queryId?: number }) || {};
        return {
          queryId: p.queryId,
          results: exeResults,
          totalIndexedFiles: 1000,
          available: true,
          status: 'ready',
          elapsedMs: 2,
        };
      }
      if (method === 'search.getSettings') {
        return {
          iconStyle: 'native',
          maxResults: 100,
          defaultCategory: 'all',
          liveRefreshEnabled: false,
        };
      }
      if (method === 'search.getDbStats') {
        return { success: true, indexing: false, totalRecords: 1000 };
      }
      if (method === 'search.getDrives') {
        return { drives: ['C', 'D'] };
      }
      if (method === 'search.getSearchHistory') {
        return { success: true, history: [] };
      }
      return { success: true };
    });

    const { container } = render(<SearchApp />);
    const input = container.querySelector('input[role="combobox"]') as HTMLInputElement | null;
    expect(input).not.toBeNull();

    await act(async () => {
      fireEvent.change(input!, { target: { value: 'app_' } });
    });
    // 等待搜索防抖 + 异步结果回写 + 16ms 图标微批聚合 flush
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 350));
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    const calledMethods = bridgeRequestMock.mock.calls.map((c) => c[0]);
    expect(calledMethods).toContain('search.query');
    // 严禁再并发打出 7+ 单条 search.getFileIcon 风暴
    expect(singleIconCalls.length).toBe(0);
    // 必须聚合为可视区优先的小批量 search.batchGetIcons，且单批条数严格 <= 24（而非旧版 100）
    expect(batchIconCalls.length).toBeGreaterThanOrEqual(1);
    for (const call of batchIconCalls) {
      expect(call.items.length).toBeLessThanOrEqual(24);
    }
  });
});
