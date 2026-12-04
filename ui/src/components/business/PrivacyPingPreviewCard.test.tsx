/* @vitest-environment jsdom */
import { render, screen, fireEvent, waitFor, cleanup } from '@testing-library/react';
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { PrivacyPingPreviewCard, type PrivacyPingPreviewPayload } from './PrivacyPingPreviewCard';

const bridgeRequestMock = vi.fn();
const openExternalUrlMock = vi.fn();

vi.mock('../../hooks/useBridge', () => ({
  bridgeRequest: (...args: unknown[]) => bridgeRequestMock(...args),
  openExternalUrl: (...args: unknown[]) => openExternalUrlMock(...args),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: string | Record<string, unknown>) => {
      if (typeof opts === 'string') return opts;
      if (opts && typeof opts === 'object' && typeof opts.defaultValue === 'string') {
        return opts.defaultValue.replace(/\{\{(\w+)\}\}/g, (_m, k) => String(opts[k] ?? ''));
      }
      return key;
    },
    i18n: { language: 'zh-CN' },
  }),
}));

const ENABLED_PREVIEW: PrivacyPingPreviewPayload = {
  checkUpdatesEnabled: true,
  anonymousPingEnabled: true,
  currentMonth: '2026-12',
  steadyStateMinHours: 72,
  steadyStateReady: false,
  steadyStateRemainingHours: 48,
  slots: {
    latest: {
      active: true,
      endpoint: '/v1/latest',
      url: 'https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1',
      parameterFree: false,
      sentDay: false,
      sentWeek: false,
      sentMonth: false,
    },
    env: {
      active: true,
      endpoint: '/v1/env',
      url: 'https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1',
      sentThisMonth: false,
    },
    mod: {
      active: true,
      endpoint: '/v1/mod',
      url: 'https://api.tools3000.org/v1/mod?f=cap,clp,sch&ocr=winml_gpu&idx=500k_2m',
      sentThisMonth: false,
      waitingSteadyState: true,
      remainingHours: 48,
    },
  },
};

const OPTOUT_PREVIEW: PrivacyPingPreviewPayload = {
  checkUpdatesEnabled: true,
  anonymousPingEnabled: false,
  currentMonth: '2026-12',
  steadyStateMinHours: 72,
  steadyStateReady: true,
  steadyStateRemainingHours: 0,
  slots: {
    latest: {
      active: true,
      endpoint: '/v1/latest',
      url: 'https://api.tools3000.org/v1/latest',
      parameterFree: true,
      sentDay: false,
      sentWeek: false,
      sentMonth: false,
    },
    env: {
      active: false,
      endpoint: '/v1/env',
      url: '',
      sentThisMonth: false,
    },
    mod: {
      active: false,
      endpoint: '/v1/mod',
      url: '',
      sentThisMonth: false,
      waitingSteadyState: false,
      remainingHours: 0,
    },
  },
};

describe('PrivacyPingPreviewCard', () => {
  beforeEach(() => {
    bridgeRequestMock.mockReset();
    openExternalUrlMock.mockReset();
    openExternalUrlMock.mockResolvedValue(true);
  });

  afterEach(() => {
    cleanup();
  });

  it('stays collapsed initially without firing IPC until expanded, then displays all 3 decoupled URLs', async () => {
    bridgeRequestMock.mockResolvedValue(ENABLED_PREVIEW);

    render(<PrivacyPingPreviewCard checkUpdates anonymousUpdatePing />);

    expect(bridgeRequestMock).not.toHaveBeenCalled();
    expect(screen.queryByTestId('privacy-preview-panel')).toBeNull();

    fireEvent.click(screen.getByTestId('privacy-preview-toggle'));

    await waitFor(() => {
      expect(bridgeRequestMock).toHaveBeenCalledWith('general.getPrivacyPingPreview');
    });

    const latestBox = await screen.findByTestId('privacy-preview-url-latest');
    expect(latestBox.textContent).toContain(ENABLED_PREVIEW.slots.latest.url);
    expect(screen.getByTestId('privacy-preview-url-env').textContent).toContain(
      ENABLED_PREVIEW.slots.env.url,
    );
    expect(screen.getByTestId('privacy-preview-url-mod').textContent).toContain(
      ENABLED_PREVIEW.slots.mod.url,
    );
    expect(screen.getByText(/48/)).toBeTruthy();
  });

  it('refreshes live when anonymousUpdatePing is toggled off and mutes Slot 2 and Slot 3', async () => {
    bridgeRequestMock
      .mockResolvedValueOnce(ENABLED_PREVIEW)
      .mockResolvedValueOnce(OPTOUT_PREVIEW);

    const { rerender } = render(<PrivacyPingPreviewCard checkUpdates anonymousUpdatePing />);
    fireEvent.click(screen.getByTestId('privacy-preview-toggle'));

    await screen.findByTestId('privacy-preview-url-env');

    rerender(<PrivacyPingPreviewCard checkUpdates anonymousUpdatePing={false} />);

    await waitFor(() => {
      expect(screen.getByTestId('privacy-preview-url-latest').textContent).toContain(
        'https://api.tools3000.org/v1/latest',
      );
      expect(screen.getByTestId('privacy-preview-muted-env')).toBeTruthy();
      expect(screen.getByTestId('privacy-preview-muted-mod')).toBeTruthy();
    });
  });

  it('opens the public stats page with matching language and theme, including language="auto"', () => {
    document.documentElement.setAttribute('data-theme', 'light');
    const { rerender } = render(
      <PrivacyPingPreviewCard checkUpdates anonymousUpdatePing language="auto" theme="system" />,
    );
    fireEvent.click(screen.getByTestId('privacy-open-public-stats'));
    expect(openExternalUrlMock).toHaveBeenCalledWith('https://tools3000.org/stats.html?lang=zh&theme=light');

    rerender(<PrivacyPingPreviewCard checkUpdates anonymousUpdatePing language="zh-CN" theme="dark" />);
    fireEvent.click(screen.getByTestId('privacy-open-public-stats'));
    expect(openExternalUrlMock).toHaveBeenCalledWith('https://tools3000.org/stats.html?lang=zh&theme=dark');

    rerender(<PrivacyPingPreviewCard checkUpdates anonymousUpdatePing language="en" theme="light" />);
    fireEvent.click(screen.getByTestId('privacy-open-public-stats'));
    expect(openExternalUrlMock).toHaveBeenCalledWith('https://tools3000.org/stats.html?lang=en&theme=light');

    document.documentElement.removeAttribute('data-theme');
  });
});
