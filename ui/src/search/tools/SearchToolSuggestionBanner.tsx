import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, Binary, Braces, Check, CornerDownLeft } from 'lucide-react';
import type { SearchToolAction, SearchToolMatch } from './types';
import { BASE64_TOOL_PLUGIN_ID } from './base64Plugin';

export interface SearchToolSuggestionBannerProps {
  match: SearchToolMatch;
  isPrimaryAction: boolean;
  onExecuteAction: (match: SearchToolMatch, action: SearchToolAction) => void;
}

export const SearchToolSuggestionBanner: React.FC<SearchToolSuggestionBannerProps> = ({
  match,
  isPrimaryAction,
  onExecuteAction,
}) => {
  const { t } = useTranslation();
  const [completedActionId, setCompletedActionId] = useState<string | null>(null);

  useEffect(() => {
    if (!completedActionId) return undefined;
    const timer = window.setTimeout(() => setCompletedActionId(null), 1400);
    return () => window.clearTimeout(timer);
  }, [completedActionId]);

  const defaultAction =
    match.actions.find((action) => action.id === match.defaultActionId) ?? match.actions[0];

  const handleActionClick = (action: SearchToolAction) => {
    if (action.kind === 'instant') {
      setCompletedActionId(action.id);
    }
    onExecuteAction(match, action);
  };

  return (
    <div
      className={`search-tool-banner ${isPrimaryAction ? 'search-tool-banner--primary' : ''} ${
        match.isError ? 'search-tool-banner--error' : ''
      }`}
      role="region"
      aria-label={t(match.titleKey as never, match.titleFallback)}
      data-testid="search-tool-suggestion-banner"
    >
      <div
        className="search-tool-banner-main"
        role="button"
        tabIndex={0}
        onClick={() => defaultAction && handleActionClick(defaultAction)}
        onKeyDown={(e) => {
          if ((e.key === 'Enter' || e.key === ' ') && defaultAction) {
            e.preventDefault();
            handleActionClick(defaultAction);
          }
        }}
      >
        <div className="search-tool-banner-left">
          <span className="search-tool-banner-icon" aria-hidden="true">
            {match.isError ? (
              <AlertTriangle size={16} />
            ) : match.toolId === BASE64_TOOL_PLUGIN_ID ? (
              <Binary size={16} />
            ) : (
              <Braces size={16} />
            )}
          </span>
          <div className="search-tool-banner-meta">
            <div className="search-tool-banner-title-row">
              <span className="search-tool-banner-title">
                {t(match.titleKey as never, match.titleFallback)}
              </span>
              <span className="search-tool-banner-badge">
                {t(match.badgeKey as never, match.badgeFallback)}
              </span>
            </div>
            <span className="search-tool-banner-summary">
              {match.errorSummary || match.summary}
            </span>
          </div>
        </div>

        <div className="search-tool-banner-actions" onClick={(e) => e.stopPropagation()}>
          {match.actions.map((action) => {
            const isDefault = action.id === match.defaultActionId;
            const isDone = completedActionId === action.id;
            return (
              <button
                key={action.id}
                type="button"
                className={`search-tool-action-chip ${
                  isDefault ? 'search-tool-action-chip--primary' : ''
                } ${isDone ? 'search-tool-action-chip--done' : ''}`}
                onClick={() => handleActionClick(action)}
                data-testid={`search-tool-action-${action.id}`}
              >
                {isDone ? (
                  <Check size={13} aria-hidden="true" />
                ) : isDefault && isPrimaryAction ? (
                  <CornerDownLeft size={13} aria-hidden="true" />
                ) : null}
                <span>
                  {isDone
                    ? t('search.jsonToolCopied', 'Copied')
                    : t(action.labelKey as never, action.labelFallback)}
                </span>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
};
