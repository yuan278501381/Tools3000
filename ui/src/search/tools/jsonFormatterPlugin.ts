import type { SearchToolAction, SearchToolMatch, SearchToolPlugin } from './types';
import {
  detectJsonInput,
  formatByteSize,
  formatJsonText,
  isJsonToolKeywordQuery,
  minifyJsonText,
  summarizeJsonValue,
  unescapeJsonText,
} from './jsonFormatterEngine';
import { loadJsonHistory, saveJsonHistoryEntry } from './jsonHistoryStore';
import { JsonFormatterPanel } from './JsonFormatterPanel';

export const JSON_TOOL_PLUGIN_ID = 'json-formatter';

function buildActions(options: { canInstantTransform: boolean; isEscaped: boolean }): SearchToolAction[] {
  const actions: SearchToolAction[] = [
    {
      id: 'open',
      labelKey: 'search.jsonToolActionOpen',
      labelFallback: 'Open Formatter',
      kind: 'open',
    },
  ];

  if (options.canInstantTransform) {
    actions.push(
      {
        id: 'beautify-copy',
        labelKey: 'search.jsonToolActionBeautifyCopy',
        labelFallback: 'Format & Copy',
        kind: 'instant',
        execute: (payload) => {
          const res = formatJsonText(payload, { indent: 2 });
          if (!res.ok) return null;
          saveJsonHistoryEntry(payload);
          return { copyText: res.text };
        },
      },
      {
        id: 'minify-copy',
        labelKey: 'search.jsonToolActionMinifyCopy',
        labelFallback: 'Minify & Copy',
        kind: 'instant',
        execute: (payload) => {
          const res = minifyJsonText(payload);
          if (!res.ok) return null;
          saveJsonHistoryEntry(payload);
          return { copyText: res.text };
        },
      },
    );
  }

  if (options.isEscaped) {
    actions.push({
      id: 'unescape-copy',
      labelKey: 'search.jsonToolActionUnescapeCopy',
      labelFallback: 'Unescape & Copy',
      kind: 'instant',
      execute: (payload) => {
        const res = unescapeJsonText(payload);
        if (!res.ok) return null;
        saveJsonHistoryEntry(res.text);
        return { copyText: res.text };
      },
    });
  }

  return actions;
}

export const jsonFormatterPlugin: SearchToolPlugin = {
  id: JSON_TOOL_PLUGIN_ID,

  shouldCapturePaste(rawText: string): boolean {
    const trimmed = rawText.trim();
    if (!trimmed) return false;
    // 多行或较长 JSON 优先以载荷胶囊形式接管，防止单行 input 吞换行或卡顿
    const detected = detectJsonInput(trimmed);
    return detected !== null;
  },

  describeCapturedPaste(rawText: string): { label: string; sizeLabel: string } | null {
    const detected = detectJsonInput(rawText);
    if (!detected) return null;
    return {
      label: detected.kind === 'invalid_likely' ? 'JSON?' : 'JSON',
      sizeLabel: formatByteSize(detected.byteSize),
    };
  },

  match({ query, pastedPayload }): SearchToolMatch | null {
    const sourceText = pastedPayload && pastedPayload.trim().length > 0 ? pastedPayload : query;
    const detected = detectJsonInput(sourceText);

    if (detected) {
      if (detected.kind === 'valid' || detected.kind === 'escaped_valid') {
        const summary = summarizeJsonValue(detected.parsed, detected.byteSize);
        return {
          toolId: JSON_TOOL_PLUGIN_ID,
          badgeKey:
            detected.kind === 'escaped_valid'
              ? 'search.jsonToolBadgeEscaped'
              : 'search.jsonToolBadgeDetected',
          badgeFallback: detected.kind === 'escaped_valid' ? 'Escaped JSON' : 'JSON Detected',
          titleKey: 'search.jsonToolTitle',
          titleFallback: 'JSON Formatter',
          summary,
          confidence: 'exact',
          payload: detected.unescapedRaw ?? detected.raw,
          actions: buildActions({
            canInstantTransform: true,
            isEscaped: detected.kind === 'escaped_valid',
          }),
          defaultActionId: 'open',
        };
      }

      const loc = detected.error;
      const errorSummary =
        loc && loc.line !== null && loc.column !== null
          ? `Line ${loc.line}, Col ${loc.column} · ${formatByteSize(detected.byteSize)}`
          : `Syntax issue · ${formatByteSize(detected.byteSize)}`;

      return {
        toolId: JSON_TOOL_PLUGIN_ID,
        badgeKey: 'search.jsonToolBadgeInvalid',
        badgeFallback: 'JSON Error',
        titleKey: 'search.jsonToolTitle',
        titleFallback: 'JSON Formatter',
        summary: errorSummary,
        errorSummary,
        isError: true,
        confidence: 'likely',
        payload: detected.raw,
        actions: buildActions({ canInstantTransform: false, isEscaped: false }),
        defaultActionId: 'open',
      };
    }

    if (isJsonToolKeywordQuery(query)) {
      const historyCount = loadJsonHistory().length;
      return {
        toolId: JSON_TOOL_PLUGIN_ID,
        badgeKey: 'search.jsonToolBadgeTool',
        badgeFallback: 'Tool Plugin',
        titleKey: 'search.jsonToolTitle',
        titleFallback: 'JSON Formatter',
        summary:
          historyCount > 0
            ? `${historyCount} saved`
            : 'Format, validate, minify, and inspect JSON',
        confidence: 'keyword',
        payload: '',
        actions: buildActions({ canInstantTransform: false, isEscaped: false }),
        defaultActionId: 'open',
      };
    }

    return null;
  },

  Panel: JsonFormatterPanel,
};
