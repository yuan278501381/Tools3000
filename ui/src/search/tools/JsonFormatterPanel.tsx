import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ArrowDownAZ,
  ArrowLeft,
  Braces,
  Check,
  ChevronDown,
  ChevronRight,
  Clock,
  Code2,
  Columns2,
  Copy,
  Eraser,
  FolderTree,
  Maximize2,
  Minimize2,
  Pin,
  PinOff,
  Quote,
  Search,
  Sparkles,
  Trash2,
  UnfoldHorizontal,
  X,
} from 'lucide-react';
import type { SearchToolPanelProps } from './types';
import {
  escapeJsonText,
  formatByteSize,
  formatJsonText,
  minifyJsonText,
  parseJsonForFormatting,
  sortJsonKeysDeep,
  summarizeJsonValue,
  tokenizeJsonLine,
  unescapeJsonText,
  utf8ByteLength,
  type JsonIndentOption,
} from './jsonFormatterEngine';
import {
  clearUnpinnedJsonHistory,
  deleteJsonHistoryEntry,
  loadJsonDraft,
  loadJsonHistory,
  saveJsonDraft,
  saveJsonHistoryEntry,
  togglePinJsonHistoryEntry,
  type JsonHistoryEntry,
} from './jsonHistoryStore';

type ViewMode = 'split' | 'code' | 'tree';

function formatRelativeTime(timestamp: number): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (diffSec < 60) return 'just now';
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h`;
  return `${Math.floor(diffSec / 86400)}d`;
}

function buildJsonPath(parentPath: string, key: string | number): string {
  if (typeof key === 'number') {
    return `${parentPath}[${key}]`;
  }
  if (/^[A-Za-z_$][A-Za-z0-9_$]*$/.test(key)) {
    return `${parentPath}.${key}`;
  }
  return `${parentPath}[${JSON.stringify(key)}]`;
}

function nodeMatchesFilter(keyLabel: string | null, value: unknown, lowerFilter: string): boolean {
  if (!lowerFilter) return true;
  if (keyLabel !== null && keyLabel.toLowerCase().includes(lowerFilter)) {
    return true;
  }
  if (value === null) return 'null'.includes(lowerFilter);
  if (typeof value === 'string') return value.toLowerCase().includes(lowerFilter);
  if (typeof value === 'number' || typeof value === 'boolean') {
    return String(value).toLowerCase().includes(lowerFilter);
  }
  if (Array.isArray(value)) {
    return value.some((item, index) => nodeMatchesFilter(String(index), item, lowerFilter));
  }
  if (typeof value === 'object') {
    return Object.entries(value as Record<string, unknown>).some(([k, v]) =>
      nodeMatchesFilter(k, v, lowerFilter),
    );
  }
  return false;
}

interface TreeRevision {
  id: number;
  mode: 'default' | 'expand' | 'collapse';
}

interface JsonTreeNodeProps {
  nodeKey: string | number | null;
  value: unknown;
  path: string;
  depth: number;
  defaultExpandedDepth: number;
  treeRevision: TreeRevision;
  filterText: string;
  onCopyValue: (text: string, label: string) => void;
}

const JsonTreeNode: React.FC<JsonTreeNodeProps> = React.memo(
  ({
    nodeKey,
    value,
    path,
    depth,
    defaultExpandedDepth,
    treeRevision,
    filterText,
    onCopyValue,
  }) => {
    const { t } = useTranslation();
    const isExpandable = value !== null && typeof value === 'object';
    const [manualExpanded, setManualExpanded] = useState<{ revisionId: number; expanded: boolean } | null>(null);

    const defaultExpanded =
      treeRevision.mode === 'expand'
        ? true
        : treeRevision.mode === 'collapse'
        ? depth === 0
        : depth < defaultExpandedDepth;

    const expanded =
      manualExpanded && manualExpanded.revisionId === treeRevision.id
        ? manualExpanded.expanded
        : defaultExpanded;

    const lowerFilter = filterText.trim().toLowerCase();
    const keyDisplay = nodeKey === null ? null : typeof nodeKey === 'number' ? `[${nodeKey}]` : `"${nodeKey}"`;

    if (lowerFilter && !nodeMatchesFilter(nodeKey === null ? null : String(nodeKey), value, lowerFilter)) {
      return null;
    }

    if (!isExpandable) {
      let valueClass = 'json-tok-plain';
      let renderedValue = String(value);
      if (value === null) {
        valueClass = 'json-tok-null';
        renderedValue = 'null';
      } else if (typeof value === 'string') {
        valueClass = 'json-tok-string';
        renderedValue = JSON.stringify(value);
      } else if (typeof value === 'number') {
        valueClass = 'json-tok-number';
      } else if (typeof value === 'boolean') {
        valueClass = 'json-tok-boolean';
      }

      return (
        <div className="json-tree-row" style={{ paddingLeft: `${depth * 18 + 8}px` }}>
          <span className="json-tree-caret-spacer" aria-hidden="true" />
          {keyDisplay !== null && (
            <>
              <span className={typeof nodeKey === 'number' ? 'json-tree-index' : 'json-tok-key'}>
                {keyDisplay}
              </span>
              <span className="json-tok-punctuation">: </span>
            </>
          )}
          <span className={valueClass}>{renderedValue}</span>
          <span className="json-tree-row-actions">
            <button
              type="button"
              className="json-tree-mini-btn"
              onClick={() => onCopyValue(path, path)}
              title={t('search.jsonToolCopyPathTip', 'Copy JSONPath ({{path}})', { path })}
            >
              {t('search.jsonToolCopyPath', 'Path')}
            </button>
            <button
              type="button"
              className="json-tree-mini-btn"
              onClick={() =>
                onCopyValue(typeof value === 'string' ? value : JSON.stringify(value), path)
              }
              title={t('search.jsonToolCopyValueTip', 'Copy value')}
            >
              {t('search.jsonToolCopyShort', 'Copy')}
            </button>
          </span>
        </div>
      );
    }

    const isArray = Array.isArray(value);
    const entries: Array<[string | number, unknown]> = isArray
      ? value.map((item, index) => [index, item])
      : Object.entries(value as Record<string, unknown>);
    const openBracket = isArray ? '[' : '{';
    const closeBracket = isArray ? ']' : '}';
    const isExpandedEffective = Boolean(lowerFilter) || expanded;

    return (
      <div className="json-tree-branch">
        <div className="json-tree-row" style={{ paddingLeft: `${depth * 18 + 8}px` }}>
          <button
            type="button"
            className="json-tree-caret"
            onClick={() =>
              setManualExpanded({ revisionId: treeRevision.id, expanded: !expanded })
            }
            aria-expanded={isExpandedEffective}
            aria-label={
              isExpandedEffective
                ? t('search.jsonToolCollapseNode', 'Collapse node')
                : t('search.jsonToolExpandNode', 'Expand node')
            }
          >
            {isExpandedEffective ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          </button>
          {keyDisplay !== null && (
            <>
              <span className={typeof nodeKey === 'number' ? 'json-tree-index' : 'json-tok-key'}>
                {keyDisplay}
              </span>
              <span className="json-tok-punctuation">: </span>
            </>
          )}
          <span className="json-tok-punctuation">{openBracket}</span>
          {!isExpandedEffective && (
            <>
              <span className="json-tree-collapsed-meta">
                {isArray
                  ? t('search.jsonToolArrayItemsCount', '{{count}} items', { count: entries.length })
                  : t('search.jsonToolObjectKeysCount', '{{count}} keys', { count: entries.length })}
              </span>
              <span className="json-tok-punctuation">{closeBracket}</span>
            </>
          )}
          {isExpandedEffective && entries.length === 0 && (
            <span className="json-tok-punctuation">{closeBracket}</span>
          )}
          <span className="json-tree-row-actions">
            <button
              type="button"
              className="json-tree-mini-btn"
              onClick={() => onCopyValue(path, path)}
              title={t('search.jsonToolCopyPathTip', 'Copy JSONPath ({{path}})', { path })}
            >
              {t('search.jsonToolCopyPath', 'Path')}
            </button>
            <button
              type="button"
              className="json-tree-mini-btn"
              onClick={() => onCopyValue(JSON.stringify(value, null, 2), path)}
              title={t('search.jsonToolCopyValueTip', 'Copy value')}
            >
              {t('search.jsonToolCopyShort', 'Copy')}
            </button>
          </span>
        </div>

        {isExpandedEffective && entries.length > 0 && (
          <>
            {entries.map(([childKey, childVal]) => {
              const childPath = buildJsonPath(path, childKey);
              return (
                <JsonTreeNode
                  key={childPath}
                  nodeKey={childKey}
                  value={childVal}
                  path={childPath}
                  depth={depth + 1}
                  defaultExpandedDepth={defaultExpandedDepth}
                  treeRevision={treeRevision}
                  filterText={filterText}
                  onCopyValue={onCopyValue}
                />
              );
            })}
            <div className="json-tree-row json-tree-close-row" style={{ paddingLeft: `${depth * 18 + 26}px` }}>
              <span className="json-tok-punctuation">{closeBracket}</span>
            </div>
          </>
        )}
      </div>
    );
  },
);

JsonTreeNode.displayName = 'JsonTreeNode';

export const JsonFormatterPanel: React.FC<SearchToolPanelProps> = ({
  initialPayload,
  isMaximized,
  isPinned,
  onToggleMaximized,
  onTogglePin,
  onCopyText,
  onClose,
}) => {
  const { t } = useTranslation();

  const initialBootstrap = useMemo(() => {
    const trimmedInitial = initialPayload.trim();
    if (trimmedInitial) {
      const res = saveJsonHistoryEntry(trimmedInitial);
      saveJsonDraft(trimmedInitial);
      return {
        raw: trimmedInitial,
        entries: res.entries,
        skippedTooLarge: res.skippedReason === 'too_large',
      };
    }
    const existing = loadJsonHistory();
    const draft = loadJsonDraft();
    return {
      raw: draft || existing[0]?.content || '',
      entries: existing,
      skippedTooLarge: false,
    };
  }, [initialPayload]);

  const [historyEntries, setHistoryEntries] = useState<JsonHistoryEntry[]>(() => initialBootstrap.entries);
  const [rawInput, setRawInput] = useState<string>(() => initialBootstrap.raw);

  const [viewMode, setViewMode] = useState<ViewMode>('split');
  const [indent, setIndent] = useState<JsonIndentOption>(2);
  const [sortKeys, setSortKeys] = useState<boolean>(false);
  const [filterText, setFilterText] = useState<string>('');
  const [showHistory, setShowHistory] = useState<boolean>(false);
  const [historySearch, setHistorySearch] = useState<string>('');
  const [copiedFeedback, setCopiedFeedback] = useState<string | null>(null);
  const [historySkippedNotice, setHistorySkippedNotice] = useState<boolean>(
    () => initialBootstrap.skippedTooLarge,
  );
  const [treeRevision, setTreeRevision] = useState<TreeRevision>({ id: 0, mode: 'default' });

  const editorRef = useRef<HTMLTextAreaElement>(null);
  const feedbackTimerRef = useRef<number | null>(null);

  const flashFeedback = useCallback((label: string) => {
    setCopiedFeedback(label);
    if (feedbackTimerRef.current !== null) {
      window.clearTimeout(feedbackTimerRef.current);
    }
    feedbackTimerRef.current = window.setTimeout(() => {
      setCopiedFeedback(null);
      feedbackTimerRef.current = null;
    }, 1600);
  }, []);

  useEffect(() => {
    return () => {
      if (feedbackTimerRef.current !== null) {
        window.clearTimeout(feedbackTimerRef.current);
      }
    };
  }, []);

  // 编辑时防抖自动保存草稿与历史，防关闭丢失
  useEffect(() => {
    const timer = window.setTimeout(() => {
      saveJsonDraft(rawInput);
      const trimmed = rawInput.trim();
      if (!trimmed) {
        setHistorySkippedNotice(false);
        return;
      }
      const parsed = parseJsonForFormatting(trimmed);
      if (parsed.ok) {
        const res = saveJsonHistoryEntry(trimmed);
        setHistoryEntries(res.entries);
        setHistorySkippedNotice(res.skippedReason === 'too_large');
      }
    }, 450);
    return () => window.clearTimeout(timer);
  }, [rawInput]);

  const parsedResult = useMemo(() => parseJsonForFormatting(rawInput), [rawInput]);

  const effectiveParsedValue = useMemo(() => {
    if (!parsedResult.ok) return null;
    return sortKeys ? sortJsonKeysDeep(parsedResult.value) : parsedResult.value;
  }, [parsedResult, sortKeys]);

  const formattedCode = useMemo(() => {
    if (!parsedResult.ok) return '';
    const space = indent === 'tab' ? '\t' : indent;
    return JSON.stringify(effectiveParsedValue, null, space);
  }, [parsedResult, effectiveParsedValue, indent]);

  const byteSize = useMemo(() => utf8ByteLength(rawInput.trim()), [rawInput]);

  const statusSummary = useMemo(() => {
    if (!rawInput.trim()) {
      return t('search.jsonToolEmptyHint', 'Paste or type JSON to format');
    }
    if (!parsedResult.ok) {
      const { line, column } = parsedResult.error;
      if (line !== null && column !== null) {
        return t('search.jsonToolErrorAtLineCol', 'Syntax error at line {{line}}, col {{column}}', {
          line,
          column,
        });
      }
      return t('search.jsonToolSyntaxError', 'Invalid JSON syntax');
    }
    return summarizeJsonValue(parsedResult.value, byteSize);
  }, [rawInput, parsedResult, byteSize, t]);

  const highlightedLines = useMemo(() => {
    if (!formattedCode) return [];
    const lines = formattedCode.split('\n');
    const lowerFilter = filterText.trim().toLowerCase();
    return lines.map((line, index) => ({
      lineNumber: index + 1,
      tokens: tokenizeJsonLine(line),
      matched: Boolean(lowerFilter && line.toLowerCase().includes(lowerFilter)),
    }));
  }, [formattedCode, filterText]);

  const filteredHistory = useMemo(() => {
    const q = historySearch.trim().toLowerCase();
    if (!q) return historyEntries;
    return historyEntries.filter(
      (item) =>
        item.preview.toLowerCase().includes(q) ||
        item.summary.toLowerCase().includes(q) ||
        item.content.toLowerCase().includes(q),
    );
  }, [historyEntries, historySearch]);

  const persistNow = useCallback((content: string) => {
    saveJsonDraft(content);
    const res = saveJsonHistoryEntry(content);
    setHistoryEntries(res.entries);
    setHistorySkippedNotice(res.skippedReason === 'too_large');
  }, []);

  const handleFormatInPlace = useCallback(() => {
    const formatted = formatJsonText(rawInput, { indent, sortKeys });
    if (formatted.ok) {
      setRawInput(formatted.text);
      persistNow(formatted.text);
      flashFeedback(t('search.jsonToolFormatted', 'Formatted'));
    }
  }, [rawInput, indent, sortKeys, persistNow, flashFeedback, t]);

  const handleMinifyInPlace = useCallback(() => {
    const minified = minifyJsonText(rawInput);
    if (minified.ok) {
      setRawInput(minified.text);
      persistNow(minified.text);
      flashFeedback(t('search.jsonToolMinified', 'Minified'));
    }
  }, [rawInput, persistNow, flashFeedback, t]);

  const handleEscapeInPlace = useCallback(() => {
    const target = formattedCode || rawInput;
    if (!target.trim()) return;
    const escaped = escapeJsonText(target);
    setRawInput(escaped);
    persistNow(escaped);
    flashFeedback(t('search.jsonToolEscaped', 'Escaped'));
  }, [formattedCode, rawInput, persistNow, flashFeedback, t]);

  const handleUnescapeInPlace = useCallback(() => {
    const res = unescapeJsonText(rawInput);
    if (res.ok) {
      setRawInput(res.text);
      persistNow(res.text);
      flashFeedback(t('search.jsonToolUnescaped', 'Unescaped'));
    }
  }, [rawInput, persistNow, flashFeedback, t]);

  const handleCopyFormatted = useCallback(() => {
    const textToCopy = formattedCode || rawInput;
    if (!textToCopy.trim()) return;
    onCopyText(textToCopy);
    persistNow(rawInput);
    flashFeedback(t('search.jsonToolCopied', 'Copied'));
  }, [formattedCode, rawInput, onCopyText, persistNow, flashFeedback, t]);

  const handleCopyMinified = useCallback(() => {
    const minified = minifyJsonText(rawInput);
    if (!minified.ok) return;
    onCopyText(minified.text);
    persistNow(rawInput);
    flashFeedback(t('search.jsonToolCopiedMinified', 'Copied Minified'));
  }, [rawInput, onCopyText, persistNow, flashFeedback, t]);

  const handleTreeCopy = useCallback(
    (text: string) => {
      onCopyText(text);
      flashFeedback(t('search.jsonToolCopied', 'Copied'));
    },
    [onCopyText, flashFeedback, t],
  );

  const handleSelectHistory = useCallback(
    (entry: JsonHistoryEntry) => {
      const formatted = formatJsonText(entry.content, { indent, sortKeys });
      const nextText = formatted.ok ? formatted.text : entry.content;
      setRawInput(nextText);
      saveJsonDraft(nextText);
      setShowHistory(false);
      flashFeedback(t('search.jsonToolHistoryLoaded', 'Loaded from history'));
    },
    [indent, sortKeys, flashFeedback, t],
  );

  const handleTogglePinHistory = useCallback((id: string) => {
    setHistoryEntries(togglePinJsonHistoryEntry(id));
  }, []);

  const handleDeleteHistory = useCallback((id: string) => {
    setHistoryEntries(deleteJsonHistoryEntry(id));
  }, []);

  const handleClearUnpinnedHistory = useCallback(() => {
    setHistoryEntries(clearUnpinnedJsonHistory());
  }, []);

  const handleClearInput = useCallback(() => {
    setRawInput('');
    saveJsonDraft('');
    editorRef.current?.focus();
  }, []);

  const cycleIndent = useCallback(() => {
    setIndent((prev) => (prev === 2 ? 4 : prev === 4 ? 'tab' : 2));
  }, []);

  const indentLabel =
    indent === 'tab'
      ? t('search.jsonToolIndentTab', 'Tab')
      : t('search.jsonToolIndentSpaces', '{{count}} Spaces', { count: indent });

  return (
    <div
      className={`json-tool-panel ${isMaximized ? 'json-tool-panel--maximized' : ''}`}
      data-testid="json-formatter-panel"
    >
      {/* 顶部标题与窗口控制栏 */}
      <div className="json-tool-header">
        <div className="json-tool-header-left">
          <button
            type="button"
            className="json-tool-icon-btn json-tool-back-btn"
            onClick={onClose}
            title={t('search.jsonToolBackTip', 'Back to search (Esc)')}
            aria-label={t('search.jsonToolBackTip', 'Back to search (Esc)')}
          >
            <ArrowLeft size={15} aria-hidden="true" />
            <span>{t('search.jsonToolBack', 'Back')}</span>
          </button>

          <span className="json-tool-title-pill">
            <Braces size={14} aria-hidden="true" />
            <span>{t('search.jsonToolTitle', 'JSON Formatter')}</span>
          </span>

          <span
            className={`json-tool-status-badge ${
              !rawInput.trim()
                ? 'json-tool-status-badge--idle'
                : parsedResult.ok
                ? 'json-tool-status-badge--valid'
                : 'json-tool-status-badge--error'
            }`}
            data-testid="json-tool-status"
          >
            {!parsedResult.ok && rawInput.trim() && <AlertTriangle size={13} aria-hidden="true" />}
            <span>{statusSummary}</span>
          </span>

          {copiedFeedback && (
            <span className="json-tool-feedback-pill" role="status">
              <Check size={13} aria-hidden="true" />
              <span>{copiedFeedback}</span>
            </span>
          )}
        </div>

        <div className="json-tool-header-right">
          <button
            type="button"
            className={`json-tool-btn ${showHistory ? 'json-tool-btn--active' : ''}`}
            onClick={() => setShowHistory((prev) => !prev)}
            title={t('search.jsonToolHistoryTip', 'Toggle saved JSON history')}
            data-testid="json-tool-history-btn"
          >
            <Clock size={14} aria-hidden="true" />
            <span>{t('search.jsonToolHistory', 'History')}</span>
            <span className="json-tool-count-badge">{historyEntries.length}</span>
          </button>

          <button
            type="button"
            className={`json-tool-icon-btn ${isPinned ? 'json-tool-icon-btn--active' : ''}`}
            onClick={onTogglePin}
            title={
              isPinned
                ? t('search.unpinTitle', 'Unpin Always-on-Top (Ctrl+P)')
                : t('search.pinTitle', 'Keep Window Always on Top (Ctrl+P)')
            }
            aria-label={
              isPinned
                ? t('search.unpinTitle', 'Unpin Always-on-Top (Ctrl+P)')
                : t('search.pinTitle', 'Keep Window Always on Top (Ctrl+P)')
            }
          >
            {isPinned ? <Pin size={14} aria-hidden="true" /> : <PinOff size={14} aria-hidden="true" />}
          </button>

          <button
            type="button"
            className={`json-tool-btn ${isMaximized ? 'json-tool-btn--active' : ''}`}
            onClick={onToggleMaximized}
            title={
              isMaximized
                ? t('search.restoreWindowTitle', 'Restore Window (F11)')
                : t('search.maximizeWindowTitle', 'Maximize Window (F11)')
            }
            data-testid="json-tool-fullscreen-btn"
          >
            {isMaximized ? (
              <Minimize2 size={14} aria-hidden="true" />
            ) : (
              <Maximize2 size={14} aria-hidden="true" />
            )}
            <span>
              {isMaximized
                ? t('search.jsonToolRestore', 'Restore')
                : t('search.jsonToolFullscreen', 'Fullscreen')}
            </span>
          </button>
        </div>
      </div>

      {/* 操作工具栏 */}
      <div className="json-tool-toolbar">
        <div className="json-tool-segmented" role="tablist" aria-label={t('search.jsonToolViewModeAria', 'View mode')}>
          <button
            type="button"
            role="tab"
            aria-selected={viewMode === 'split'}
            className={`json-tool-seg-btn ${viewMode === 'split' ? 'json-tool-seg-btn--active' : ''}`}
            onClick={() => setViewMode('split')}
          >
            <Columns2 size={13} aria-hidden="true" />
            <span>{t('search.jsonToolModeSplit', 'Split')}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={viewMode === 'code'}
            className={`json-tool-seg-btn ${viewMode === 'code' ? 'json-tool-seg-btn--active' : ''}`}
            onClick={() => setViewMode('code')}
          >
            <Code2 size={13} aria-hidden="true" />
            <span>{t('search.jsonToolModeCode', 'Code')}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={viewMode === 'tree'}
            className={`json-tool-seg-btn ${viewMode === 'tree' ? 'json-tool-seg-btn--active' : ''}`}
            onClick={() => setViewMode('tree')}
          >
            <FolderTree size={13} aria-hidden="true" />
            <span>{t('search.jsonToolModeTree', 'Tree')}</span>
          </button>
        </div>

        <div className="json-tool-action-group">
          <button
            type="button"
            className="json-tool-btn"
            onClick={handleFormatInPlace}
            disabled={!parsedResult.ok}
            title={t('search.jsonToolBeautifyTip', 'Format JSON with selected indent')}
          >
            <Sparkles size={13} aria-hidden="true" />
            <span>{t('search.jsonToolBeautify', 'Format')}</span>
          </button>

          <button
            type="button"
            className="json-tool-btn"
            onClick={handleMinifyInPlace}
            disabled={!parsedResult.ok}
            title={t('search.jsonToolMinifyTip', 'Compress JSON into a single line')}
          >
            <UnfoldHorizontal size={13} aria-hidden="true" />
            <span>{t('search.jsonToolMinify', 'Minify')}</span>
          </button>

          <button
            type="button"
            className="json-tool-btn"
            onClick={cycleIndent}
            title={t('search.jsonToolIndentTip', 'Switch indentation (2 spaces / 4 spaces / Tab)')}
          >
            <span>{indentLabel}</span>
          </button>

          <button
            type="button"
            className={`json-tool-btn ${sortKeys ? 'json-tool-btn--active' : ''}`}
            onClick={() => setSortKeys((prev) => !prev)}
            title={t('search.jsonToolSortKeysTip', 'Sort object keys alphabetically')}
          >
            <ArrowDownAZ size={13} aria-hidden="true" />
            <span>{t('search.jsonToolSortKeys', 'Sort Keys')}</span>
          </button>

          <button
            type="button"
            className="json-tool-btn"
            onClick={handleEscapeInPlace}
            disabled={!rawInput.trim()}
            title={t('search.jsonToolEscapeTip', 'Escape JSON as string')}
          >
            <Quote size={13} aria-hidden="true" />
            <span>{t('search.jsonToolEscape', 'Escape')}</span>
          </button>

          <button
            type="button"
            className="json-tool-btn"
            onClick={handleUnescapeInPlace}
            disabled={!rawInput.trim()}
            title={t('search.jsonToolUnescapeTip', 'Unescape JSON string')}
          >
            <span>{t('search.jsonToolUnescape', 'Unescape')}</span>
          </button>
        </div>

        <div className="json-tool-right-actions">
          <div className="json-tool-filter-box">
            <Search size={13} aria-hidden="true" />
            <input
              type="text"
              className="json-tool-filter-input"
              value={filterText}
              onChange={(e) => setFilterText(e.target.value)}
              placeholder={t('search.jsonToolFilterPlaceholder', 'Filter key or value...')}
              aria-label={t('search.jsonToolFilterPlaceholder', 'Filter key or value...')}
            />
            {filterText && (
              <button
                type="button"
                className="json-tool-filter-clear"
                onClick={() => setFilterText('')}
                aria-label={t('search.clearQuery', 'Clear search query')}
              >
                <X size={12} aria-hidden="true" />
              </button>
            )}
          </div>

          <button
            type="button"
            className="json-tool-btn json-tool-btn--primary"
            onClick={handleCopyFormatted}
            disabled={!rawInput.trim()}
            data-testid="json-tool-copy-btn"
          >
            <Copy size={13} aria-hidden="true" />
            <span>{t('search.jsonToolCopy', 'Copy')}</span>
          </button>

          <button
            type="button"
            className="json-tool-btn"
            onClick={handleCopyMinified}
            disabled={!parsedResult.ok}
            title={t('search.jsonToolCopyMinifiedTip', 'Copy minified JSON to clipboard')}
          >
            <span>{t('search.jsonToolCopyMin', 'Copy Min')}</span>
          </button>

          <button
            type="button"
            className="json-tool-icon-btn"
            onClick={handleClearInput}
            disabled={!rawInput}
            title={t('search.jsonToolClearTip', 'Clear editor')}
            aria-label={t('search.jsonToolClearTip', 'Clear editor')}
          >
            <Eraser size={14} aria-hidden="true" />
          </button>
        </div>
      </div>

      {historySkippedNotice && (
        <div className="json-tool-notice-bar">
          <AlertTriangle size={13} aria-hidden="true" />
          <span>
            {t(
              'search.jsonToolHistoryTooLarge',
              'Payload exceeds 256 KB history limit; formatting works normally, but this item is not saved to history.',
            )}
          </span>
        </div>
      )}

      {/* 主体工作区 + 可选历史抽屉 */}
      <div className="json-tool-body">
        <div className={`json-tool-workspace json-tool-workspace--${viewMode}`}>
          {viewMode === 'split' && (
            <div className="json-tool-pane json-tool-pane--editor">
              <div className="json-tool-pane-bar">
                <span className="json-tool-pane-title">{t('search.jsonToolRawInput', 'Raw JSON Input')}</span>
                <span className="json-tool-pane-meta">{formatByteSize(byteSize)}</span>
              </div>
              <textarea
                ref={editorRef}
                className="json-tool-textarea"
                value={rawInput}
                onChange={(e) => setRawInput(e.target.value)}
                placeholder={t('search.jsonToolEditorPlaceholder', 'Paste or edit JSON here...')}
                spellCheck={false}
                data-testid="json-tool-textarea"
              />
            </div>
          )}

          <div className="json-tool-pane json-tool-pane--preview">
            <div className="json-tool-pane-bar">
              <span className="json-tool-pane-title">
                {viewMode === 'tree'
                  ? t('search.jsonToolTreePreview', 'Interactive Tree View')
                  : t('search.jsonToolFormattedPreview', 'Formatted Preview')}
              </span>
              {viewMode === 'tree' && parsedResult.ok && (
                <div className="json-tool-tree-controls">
                  <button
                    type="button"
                    className="json-tool-mini-action"
                    onClick={() => setTreeRevision((prev) => ({ id: prev.id + 1, mode: 'expand' }))}
                  >
                    {t('search.jsonToolExpandAll', 'Expand All')}
                  </button>
                  <button
                    type="button"
                    className="json-tool-mini-action"
                    onClick={() => setTreeRevision((prev) => ({ id: prev.id + 1, mode: 'collapse' }))}
                  >
                    {t('search.jsonToolCollapseAll', 'Collapse All')}
                  </button>
                </div>
              )}
            </div>

            {!rawInput.trim() ? (
              <div className="json-tool-empty-pane">
                <Braces size={28} aria-hidden="true" />
                <p>{t('search.jsonToolEmptyPrompt', 'Paste JSON anywhere here, or load a saved entry from History.')}</p>
              </div>
            ) : !parsedResult.ok ? (
              <div className="json-tool-error-pane" role="alert">
                <div className="json-tool-error-title">
                  <AlertTriangle size={16} aria-hidden="true" />
                  <span>{statusSummary}</span>
                </div>
                <pre className="json-tool-error-detail">{parsedResult.error.message}</pre>
                {viewMode !== 'split' && (
                  <button
                    type="button"
                    className="json-tool-btn json-tool-btn--primary"
                    onClick={() => setViewMode('split')}
                  >
                    {t('search.jsonToolSwitchToEdit', 'Switch to Split Editor to Fix')}
                  </button>
                )}
              </div>
            ) : viewMode === 'tree' ? (
              <div className="json-tool-tree-scroll" data-testid="json-tool-tree-view">
                <JsonTreeNode
                  nodeKey={null}
                  value={effectiveParsedValue}
                  path="$"
                  depth={0}
                  defaultExpandedDepth={3}
                  treeRevision={treeRevision}
                  filterText={filterText}
                  onCopyValue={handleTreeCopy}
                />
              </div>
            ) : (
              <div className="json-tool-code-scroll" data-testid="json-tool-code-view">
                {highlightedLines.map((line) => (
                  <div
                    key={line.lineNumber}
                    className={`json-code-line ${line.matched ? 'json-code-line--matched' : ''}`}
                  >
                    <span className="json-code-gutter">{line.lineNumber}</span>
                    <span className="json-code-content">
                      {line.tokens.map((tok, tokIdx) => (
                        <span key={tokIdx} className={`json-tok-${tok.type}`}>
                          {tok.text}
                        </span>
                      ))}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>

        {/* 历史记录侧边抽屉 */}
        {showHistory && (
          <aside className="json-tool-history-drawer" data-testid="json-tool-history-drawer">
            <div className="json-tool-history-head">
              <span className="json-tool-history-title">
                <Clock size={14} aria-hidden="true" />
                <span>{t('search.jsonToolHistoryTitle', 'JSON History')}</span>
              </span>
              <div className="json-tool-history-head-actions">
                {historyEntries.some((item) => !item.pinned) && (
                  <button
                    type="button"
                    className="json-tool-mini-action"
                    onClick={handleClearUnpinnedHistory}
                    title={t('search.jsonToolClearHistoryTip', 'Clear unpinned history')}
                  >
                    {t('search.jsonToolClearHistory', 'Clear')}
                  </button>
                )}
                <button
                  type="button"
                  className="json-tool-icon-btn"
                  onClick={() => setShowHistory(false)}
                  aria-label={t('search.close', 'Close')}
                >
                  <X size={14} aria-hidden="true" />
                </button>
              </div>
            </div>

            <div className="json-tool-history-search">
              <Search size={13} aria-hidden="true" />
              <input
                type="text"
                value={historySearch}
                onChange={(e) => setHistorySearch(e.target.value)}
                placeholder={t('search.jsonToolHistorySearch', 'Search history...')}
                aria-label={t('search.jsonToolHistorySearch', 'Search history...')}
              />
            </div>

            <div className="json-tool-history-list">
              {filteredHistory.length === 0 ? (
                <div className="json-tool-history-empty">
                  {t('search.jsonToolHistoryEmpty', 'No saved JSON history yet.')}
                </div>
              ) : (
                filteredHistory.map((item) => (
                  <div
                    key={item.id}
                    className={`json-tool-history-item ${item.pinned ? 'json-tool-history-item--pinned' : ''}`}
                    data-testid="json-tool-history-item"
                  >
                    <button
                      type="button"
                      className="json-tool-history-main"
                      onClick={() => handleSelectHistory(item)}
                    >
                      <div className="json-tool-history-meta-row">
                        <span className="json-tool-history-summary">{item.summary}</span>
                        <span className="json-tool-history-time">{formatRelativeTime(item.updatedAt)}</span>
                      </div>
                      <code className="json-tool-history-preview">{item.preview}</code>
                    </button>
                    <div className="json-tool-history-item-actions">
                      <button
                        type="button"
                        className={`json-tool-icon-btn ${item.pinned ? 'json-tool-icon-btn--active' : ''}`}
                        onClick={() => handleTogglePinHistory(item.id)}
                        title={
                          item.pinned
                            ? t('search.jsonToolUnpinHistory', 'Unpin item')
                            : t('search.jsonToolPinHistory', 'Pin item')
                        }
                        aria-label={
                          item.pinned
                            ? t('search.jsonToolUnpinHistory', 'Unpin item')
                            : t('search.jsonToolPinHistory', 'Pin item')
                        }
                      >
                        {item.pinned ? <Pin size={13} aria-hidden="true" /> : <PinOff size={13} aria-hidden="true" />}
                      </button>
                      <button
                        type="button"
                        className="json-tool-icon-btn"
                        onClick={() => handleDeleteHistory(item.id)}
                        title={t('search.jsonToolDeleteHistory', 'Delete item')}
                        aria-label={t('search.jsonToolDeleteHistory', 'Delete item')}
                      >
                        <Trash2 size={13} aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>
          </aside>
        )}
      </div>
    </div>
  );
};
