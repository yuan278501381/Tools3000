/* ─────────────────────────────────────────────────────────────────────────────
 * PrivacyPingPreviewCard — 设置页「三槽物理脱钩请求明文」所见即所得预览面板
 *
 * 从 C++ 后端 general.getPrivacyPingPreview 实时读取本机 3 条脱钩请求明文、
 * 72h 稳态门控倒计时与本月上报状态，确保用户抓包核验与界面披露 1 字节不差。
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import {
  BarChart3,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  Eye,
  RefreshCw,
  Globe,
  Cpu,
  Layers,
  ShieldCheck,
  Clock,
  CheckCircle2,
  Ban,
} from 'lucide-react';
import { Button } from '../UIKit';
import { bridgeRequest, openExternalUrl } from '../../hooks/useBridge';
import './PrivacyPingPreviewCard.css';

const PUBLIC_STATS_BASE_URL = 'https://tools3000.org/stats.html';

export interface PrivacyPingPreviewPayload {
  checkUpdatesEnabled: boolean;
  anonymousPingEnabled: boolean;
  currentMonth: string;
  steadyStateMinHours: number;
  steadyStateReady: boolean;
  steadyStateRemainingHours: number;
  slots: {
    latest: {
      active: boolean;
      endpoint: string;
      url: string;
      parameterFree: boolean;
      sentDay: boolean;
      sentWeek: boolean;
      sentMonth: boolean;
    };
    env: {
      active: boolean;
      endpoint: string;
      url: string;
      sentThisMonth: boolean;
    };
    mod: {
      active: boolean;
      endpoint: string;
      url: string;
      sentThisMonth: boolean;
      waitingSteadyState: boolean;
      remainingHours: number;
    };
  };
}

export interface PrivacyPingPreviewCardProps {
  checkUpdates: boolean;
  anonymousUpdatePing: boolean;
  theme?: string;
  language?: string;
}

export const PrivacyPingPreviewCard: FC<PrivacyPingPreviewCardProps> = ({
  checkUpdates,
  anonymousUpdatePing,
  theme,
  language,
}) => {
  const { t, i18n } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(false);
  const [preview, setPreview] = useState<PrivacyPingPreviewPayload | null>(null);
  const [refreshTick, setRefreshTick] = useState(0);

  useEffect(() => {
    if (!expanded) return;
    let cancelled = false;
    const loadPreview = async () => {
      try {
        const data = await bridgeRequest<PrivacyPingPreviewPayload>('general.getPrivacyPingPreview');
        if (cancelled) return;
        if (data && data.slots && data.slots.latest && data.slots.env && data.slots.mod) {
          setPreview(data);
          setError(false);
        } else {
          setError(true);
        }
      } catch {
        if (!cancelled) {
          setError(true);
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    };
    void loadPreview();
    return () => {
      cancelled = true;
    };
  }, [expanded, checkUpdates, anonymousUpdatePing, theme, language, refreshTick]);

  const handleToggle = () => {
    const nextExpanded = !expanded;
    setExpanded(nextExpanded);
    if (nextExpanded) {
      setLoading(true);
      setError(false);
    }
  };

  const handleRefresh = () => {
    setLoading(true);
    setError(false);
    setRefreshTick((prev) => prev + 1);
  };

  const handleOpenPublicStats = () => {
    const activeLang = (language || i18n?.language || 'en').toLowerCase();
    const statsLang = activeLang.startsWith('zh') ? 'zh' : 'en';
    void openExternalUrl(`${PUBLIC_STATS_BASE_URL}?lang=${statsLang}`);
  };

  return (
    <div className="privacy-preview">
      <div className="privacy-preview__trigger-row">
        <div className="privacy-preview__actions">
          <button
            type="button"
            className="privacy-preview__trigger"
            aria-expanded={expanded}
            onClick={handleToggle}
            data-testid="privacy-preview-toggle"
          >
            <Eye size={15} strokeWidth={2.2} className="privacy-preview__trigger-icon" aria-hidden="true" />
            <span>
              {expanded
                ? t('general.privacyPreviewHide', 'Hide outgoing request preview')
                : t('general.privacyPreviewToggle', 'Inspect exact outgoing requests this month')}
            </span>
            {expanded ? (
              <ChevronUp size={15} strokeWidth={2.2} aria-hidden="true" />
            ) : (
              <ChevronDown size={15} strokeWidth={2.2} aria-hidden="true" />
            )}
          </button>

          <button
            type="button"
            className="privacy-preview__trigger"
            onClick={handleOpenPublicStats}
            data-testid="privacy-open-public-stats"
          >
            <BarChart3 size={15} strokeWidth={2.2} className="privacy-preview__trigger-icon" aria-hidden="true" />
            <span>{t('general.privacyOpenPublicStats', 'View Public Stats')}</span>
            <ExternalLink size={13} strokeWidth={2.2} className="privacy-preview__external-icon" aria-hidden="true" />
          </button>
        </div>

        {expanded && (
          <Button
            variant="ghost"
            size="sm"
            onClick={handleRefresh}
            disabled={loading}
          >
            <RefreshCw
              size={14}
              strokeWidth={2.2}
              className={loading ? 'privacy-preview__spin' : undefined}
              aria-hidden="true"
            />
            <span>{t('general.privacyPreviewRefresh', 'Refresh preview')}</span>
          </Button>
        )}
      </div>

      {expanded && (
        <div className="privacy-preview__panel" data-testid="privacy-preview-panel">
          {loading && !preview && (
            <p className="privacy-preview__status-msg">
              {t('general.privacyPreviewLoading', 'Reading exact decoupled requests for this device...')}
            </p>
          )}

          {error && !loading && (
            <p className="privacy-preview__status-msg">
              {t('general.privacyPreviewLoadFailed', 'Could not load request preview. Please try again.')}
            </p>
          )}

          {preview && (
            <>
              {!preview.checkUpdatesEnabled ? (
                <div className="privacy-preview__zero-banner" role="status">
                  <ShieldCheck size={16} strokeWidth={2.2} className="privacy-preview__zero-icon" aria-hidden="true" />
                  <span>
                    {t(
                      'general.privacyPreviewZeroTraffic',
                      'Automatic update checks are disabled. Tools3000 makes 100% zero background network requests.',
                    )}
                  </span>
                </div>
              ) : (
                <p className="privacy-preview__intro">
                  {t(
                    'general.privacyPreviewIntro',
                    'These three lightweight GET requests are physically decoupled with no shared identifiers. The server splits each into single-dimension integer counters and discards the raw request — 100% identical to packet capture.',
                  )}
                </p>
              )}

              <div className="privacy-preview__slots">
                {/* Slot 1: /v1/latest */}
                <div className={`privacy-preview__slot${!preview.slots.latest.active ? ' is-muted' : ''}`}>
                  <div className="privacy-preview__slot-head">
                    <span className="privacy-preview__slot-title">
                      <Globe size={15} strokeWidth={2.2} className="privacy-preview__slot-icon" aria-hidden="true" />
                      <span>{t('general.privacyPreviewSlotLatestTitle', 'Slot 1 · Update check & version count')}</span>
                    </span>
                    <div className="privacy-preview__badges">
                      {!preview.slots.latest.active ? (
                        <span className="privacy-preview__badge privacy-preview__badge--muted">
                          <Ban size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeMuted', 'Off (0 requests)')}</span>
                        </span>
                      ) : preview.slots.latest.parameterFree ? (
                        <span className="privacy-preview__badge privacy-preview__badge--ok">
                          <ShieldCheck size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeParamFree', 'Parameter-free update only')}</span>
                        </span>
                      ) : (
                        <span className="privacy-preview__badge privacy-preview__badge--active">
                          <CheckCircle2 size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeActive', 'Active')}</span>
                        </span>
                      )}
                    </div>
                  </div>
                  <p className="privacy-preview__slot-desc">
                    {t(
                      'general.privacyPreviewSlotLatestDesc',
                      'Sent during update checks; local daily/weekly/monthly flags prevent double-counting without any device ID.',
                    )}
                  </p>
                  {preview.slots.latest.active && preview.slots.latest.url ? (
                    <div className="privacy-preview__url-box" data-testid="privacy-preview-url-latest">
                      <span className="privacy-preview__url-method">GET</span>
                      {preview.slots.latest.url}
                    </div>
                  ) : (
                    <div className="privacy-preview__muted-hint">
                      {t('general.privacyPreviewMutedHint', 'Disabled — zero network requests will be sent for this slot.')}
                    </div>
                  )}
                </div>

                {/* Slot 2: /v1/env */}
                <div className={`privacy-preview__slot${!preview.slots.env.active ? ' is-muted' : ''}`}>
                  <div className="privacy-preview__slot-head">
                    <span className="privacy-preview__slot-title">
                      <Cpu size={15} strokeWidth={2.2} className="privacy-preview__slot-icon" aria-hidden="true" />
                      <span>{t('general.privacyPreviewSlotEnvTitle', 'Slot 2 · Static hardware buckets (once/month)')}</span>
                    </span>
                    <div className="privacy-preview__badges">
                      {!preview.slots.env.active ? (
                        <span className="privacy-preview__badge privacy-preview__badge--muted">
                          <Ban size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeMuted', 'Off (0 requests)')}</span>
                        </span>
                      ) : preview.slots.env.sentThisMonth ? (
                        <span className="privacy-preview__badge privacy-preview__badge--ok">
                          <CheckCircle2 size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeSentMonth', 'Counted this month')}</span>
                        </span>
                      ) : (
                        <span className="privacy-preview__badge privacy-preview__badge--active">
                          <CheckCircle2 size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeActive', 'Active')}</span>
                        </span>
                      )}
                    </div>
                  </div>
                  <p className="privacy-preview__slot-desc">
                    {t(
                      'general.privacyPreviewSlotEnvDesc',
                      'Strips app version, OS, language, and modules; sends only fixed-disk type, monitor count, DPI tier, RAM tier, theme, and elevation state.',
                    )}
                  </p>
                  {preview.slots.env.active && preview.slots.env.url ? (
                    <div className="privacy-preview__url-box" data-testid="privacy-preview-url-env">
                      <span className="privacy-preview__url-method">GET</span>
                      {preview.slots.env.url}
                    </div>
                  ) : (
                    <div className="privacy-preview__muted-hint" data-testid="privacy-preview-muted-env">
                      {t('general.privacyPreviewMutedHint', 'Disabled — zero network requests will be sent for this slot.')}
                    </div>
                  )}
                </div>

                {/* Slot 3: /v1/mod */}
                <div className={`privacy-preview__slot${!preview.slots.mod.active ? ' is-muted' : ''}`}>
                  <div className="privacy-preview__slot-head">
                    <span className="privacy-preview__slot-title">
                      <Layers size={15} strokeWidth={2.2} className="privacy-preview__slot-icon" aria-hidden="true" />
                      <span>{t('general.privacyPreviewSlotModTitle', 'Slot 3 · Steady-state modules & engines (after 72h, once/month)')}</span>
                    </span>
                    <div className="privacy-preview__badges">
                      {!preview.slots.mod.active ? (
                        <span className="privacy-preview__badge privacy-preview__badge--muted">
                          <Ban size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeMuted', 'Off (0 requests)')}</span>
                        </span>
                      ) : preview.slots.mod.waitingSteadyState ? (
                        <span className="privacy-preview__badge privacy-preview__badge--wait">
                          <Clock size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>
                            {t('general.privacyPreviewBadgeWaitingSteady', {
                              hours: preview.slots.mod.remainingHours,
                              defaultValue: 'Waiting ~{{hours}}h for 72h steady state',
                            })}
                          </span>
                        </span>
                      ) : preview.slots.mod.sentThisMonth ? (
                        <span className="privacy-preview__badge privacy-preview__badge--ok">
                          <CheckCircle2 size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeSentMonth', 'Counted this month')}</span>
                        </span>
                      ) : (
                        <span className="privacy-preview__badge privacy-preview__badge--active">
                          <CheckCircle2 size={13} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('general.privacyPreviewBadgeActive', 'Active')}</span>
                        </span>
                      )}
                    </div>
                  </div>
                  <p className="privacy-preview__slot-desc">
                    {t(
                      'general.privacyPreviewSlotModDesc',
                      'Strips app version and all hardware info; reads only local snapshot headers without ever starting the search service or loading OCR models.',
                    )}
                  </p>
                  {preview.slots.mod.active && preview.slots.mod.url ? (
                    <div className="privacy-preview__url-box" data-testid="privacy-preview-url-mod">
                      <span className="privacy-preview__url-method">GET</span>
                      {preview.slots.mod.url}
                    </div>
                  ) : (
                    <div className="privacy-preview__muted-hint" data-testid="privacy-preview-muted-mod">
                      {t('general.privacyPreviewMutedHint', 'Disabled — zero network requests will be sent for this slot.')}
                    </div>
                  )}
                </div>
              </div>

              <div className="privacy-preview__never">
                <span className="privacy-preview__never-title">
                  {t('general.privacyPreviewNeverTitle', '6 strict lines we never cross')}
                </span>
                <p className="privacy-preview__never-items">
                  {t(
                    'general.privacyPreviewNeverItems',
                    'Device IDs / MAC / serial numbers · Client IP addresses or access logs · Clipboard, file, OCR, or keystroke contents · Action counts or usage duration · Third-party plugins or custom scripts · Exact CPU/GPU/disk models or screen resolutions',
                  )}
                </p>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
};
