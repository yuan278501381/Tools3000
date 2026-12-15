import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ArrowLeft,
  Binary,
  Braces,
  Check,
  Clock,
  Copy,
  Download,
  Eraser,
  Image as ImageIcon,
  Maximize2,
  Minimize2,
  Pin,
  PinOff,
  Search,
  Trash2,
  X,
} from 'lucide-react';
import type { SearchToolPanelProps } from './types';
import {
  decodeBase64Input,
  encodeBytesToBase64,
  encodeTextToBase64,
  type Base64Variant,
} from './base64Engine';
import {
  clearUnpinnedBase64History,
  deleteBase64HistoryEntry,
  loadBase64Draft,
  loadBase64History,
  saveBase64Draft,
  saveBase64HistoryEntry,
  togglePinBase64HistoryEntry,
  type Base64HistoryEntry,
} from './base64HistoryStore';
import { formatByteSize, utf8ByteLength } from './jsonFormatterEngine';
import { JSON_TOOL_PLUGIN_ID } from './jsonFormatterPlugin';

function formatRelativeTime(timestamp: number): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (diffSec < 60) return 'just now';
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h`;
  return `${Math.floor(diffSec / 86400)}d`;
}

export const Base64ToolPanel: React.FC<SearchToolPanelProps> = ({
  initialPayload,
  isMaximized,
  isPinned,
  onToggleMaximized,
  onTogglePin,
  onCopyText,
  onSwitchTool,
  onClose,
}) => {
  const { t } = useTranslation();

  // 支持两种初始载荷：
  // 1) "plain:<text>"（由 b64 <text> 快捷编码进入）
  // 2) 直接的 Base64 文本（粘贴识别进入）或空串（自动恢复草稿/历史）
  const bootstrap = useMemo(() => {
    const trimmed = initialPayload.trim();
    if (trimmed.startsWith('plain:')) {
      const plain = trimmed.slice('plain:'.length);
      const encoded = encodeTextToBase64(plain);
      const res = saveBase64HistoryEntry(encoded);
      saveBase64Draft(encoded);
      return {
        plainText: plain,
        base64Text: encoded,
        variant: 'standard' as Base64Variant,
        entries: res.entries,
        skippedTooLarge: res.skippedReason === 'too_large',
      };
    }

    if (trimmed) {
      const decoded = decodeBase64Input(trimmed);
      const res = saveBase64HistoryEntry(trimmed);
      saveBase64Draft(trimmed);
      return {
        plainText: decoded.ok && decoded.text ? decoded.text : '',
        base64Text: trimmed,
        variant: (decoded.ok ? decoded.variant : 'standard') as Base64Variant,
        entries: res.entries,
        skippedTooLarge: res.skippedReason === 'too_large',
      };
    }

    const existing = loadBase64History();
    const draft = loadBase64Draft() || existing[0]?.base64 || '';
    const decoded = draft ? decodeBase64Input(draft) : null;
    return {
      plainText: decoded && decoded.ok && decoded.text ? decoded.text : '',
      base64Text: draft,
      variant: (decoded && decoded.ok ? decoded.variant : 'standard') as Base64Variant,
      entries: existing,
      skippedTooLarge: false,
    };
  }, [initialPayload]);

  const [historyEntries, setHistoryEntries] = useState<Base64HistoryEntry[]>(() => bootstrap.entries);
  const [plainText, setPlainText] = useState<string>(() => bootstrap.plainText);
  const [base64Text, setBase64Text] = useState<string>(() => bootstrap.base64Text);
  const [variant, setVariant] = useState<Base64Variant>(() => bootstrap.variant);
  const [omitPadding, setOmitPadding] = useState<boolean>(false);
  const [showHistory, setShowHistory] = useState<boolean>(false);
  const [historySearch, setHistorySearch] = useState<string>('');
  const [copiedFeedback, setCopiedFeedback] = useState<string | null>(null);
  const [historySkippedNotice, setHistorySkippedNotice] = useState<boolean>(
    () => bootstrap.skippedTooLarge,
  );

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

  // 防抖持久化草稿与历史记录
  useEffect(() => {
    const timer = window.setTimeout(() => {
      const trimmed = base64Text.trim();
      saveBase64Draft(trimmed);
      if (!trimmed) {
        setHistorySkippedNotice(false);
        return;
      }
      const decoded = decodeBase64Input(trimmed);
      if (decoded.ok) {
        const res = saveBase64HistoryEntry(trimmed);
        setHistoryEntries(res.entries);
        setHistorySkippedNotice(res.skippedReason === 'too_large');
      }
    }, 450);
    return () => window.clearTimeout(timer);
  }, [base64Text]);

  const decodedResult = useMemo(() => {
    if (!base64Text.trim()) return null;
    return decodeBase64Input(base64Text);
  }, [base64Text]);

  const isImagePreview = Boolean(
    decodedResult && decodedResult.ok && decodedResult.dataUri && decodedResult.mime?.startsWith('image/'),
  );
  const isBinaryOnly = Boolean(
    decodedResult && decodedResult.ok && !decodedResult.isReadableText && !isImagePreview,
  );
  const canOpenInJson = Boolean(
    onSwitchTool && decodedResult && decodedResult.ok && decodedResult.isJsonText && decodedResult.text,
  );

  const statusSummary = useMemo(() => {
    if (!base64Text.trim()) {
      return t('search.base64ToolEmptyHint', 'Type plain text or paste Base64 to convert');
    }
    if (!decodedResult || !decodedResult.ok) {
      return t('search.base64ToolInvalid', 'Invalid Base64 input');
    }
    const size = formatByteSize(decodedResult.byteSize);
    if (decodedResult.magic) {
      return `${decodedResult.magic.label} · ${size}`;
    }
    const modeLabel = decodedResult.variant === 'url_safe' ? 'URL-Safe' : 'Standard';
    return `${modeLabel} · UTF-8 · ${size}`;
  }, [base64Text, decodedResult, t]);

  const filteredHistory = useMemo(() => {
    const q = historySearch.trim().toLowerCase();
    if (!q) return historyEntries;
    return historyEntries.filter(
      (item) =>
        item.plainPreview.toLowerCase().includes(q) ||
        item.summary.toLowerCase().includes(q) ||
        item.base64.toLowerCase().includes(q),
    );
  }, [historyEntries, historySearch]);

  const handlePlainChange = useCallback(
    (nextPlain: string) => {
      setPlainText(nextPlain);
      if (!nextPlain) {
        setBase64Text('');
        return;
      }
      const nextEncoded = encodeTextToBase64(nextPlain, { variant, omitPadding });
      setBase64Text(nextEncoded);
    },
    [variant, omitPadding],
  );

  const handleBase64Change = useCallback((nextBase64: string) => {
    setBase64Text(nextBase64);
    const trimmed = nextBase64.trim();
    if (!trimmed) {
      setPlainText('');
      return;
    }
    const decoded = decodeBase64Input(trimmed);
    if (decoded.ok && decoded.text !== null) {
      setPlainText(decoded.text);
    }
  }, []);

  const reencodeCurrent = useCallback(
    (nextVariant: Base64Variant, nextOmitPadding: boolean, withDataUri: boolean) => {
      if (decodedResult && decodedResult.ok) {
        const mime = withDataUri ? decodedResult.mime ?? 'text/plain;charset=utf-8' : null;
        const nextEncoded = encodeBytesToBase64(decodedResult.bytes, {
          variant: nextVariant,
          omitPadding: nextOmitPadding,
          withDataUriMime: mime,
        });
        setBase64Text(nextEncoded);
        return;
      }
      if (plainText) {
        const nextEncoded = encodeTextToBase64(plainText, {
          variant: nextVariant,
          omitPadding: nextOmitPadding,
          withDataUriMime: withDataUri ? 'text/plain;charset=utf-8' : null,
        });
        setBase64Text(nextEncoded);
      }
    },
    [decodedResult, plainText],
  );

  const handleToggleVariant = useCallback(
    (nextVariant: Base64Variant) => {
      setVariant(nextVariant);
      const keepUri = Boolean(decodedResult && decodedResult.ok && decodedResult.isDataUri);
      reencodeCurrent(nextVariant, omitPadding, keepUri);
    },
    [decodedResult, omitPadding, reencodeCurrent],
  );

  const handleToggleOmitPadding = useCallback(() => {
    const next = !omitPadding;
    setOmitPadding(next);
    const keepUri = Boolean(decodedResult && decodedResult.ok && decodedResult.isDataUri);
    reencodeCurrent(variant, next, keepUri);
  }, [omitPadding, decodedResult, variant, reencodeCurrent]);

  const handleToggleDataUri = useCallback(() => {
    const currentlyUri = Boolean(decodedResult && decodedResult.ok && decodedResult.isDataUri);
    reencodeCurrent(variant, omitPadding, !currentlyUri);
  }, [decodedResult, variant, omitPadding, reencodeCurrent]);

  const persistNow = useCallback((rawB64: string) => {
    const trimmed = rawB64.trim();
    if (!trimmed) return;
    saveBase64Draft(trimmed);
    const res = saveBase64HistoryEntry(trimmed);
    setHistoryEntries(res.entries);
    setHistorySkippedNotice(res.skippedReason === 'too_large');
  }, []);

  const handleCopyPlain = useCallback(() => {
    const target =
      decodedResult && decodedResult.ok && decodedResult.text !== null
        ? decodedResult.text
        : plainText;
    if (!target) return;
    onCopyText(target);
    persistNow(base64Text);
    flashFeedback(t('search.base64ToolCopiedDecoded', 'Copied Decoded'));
  }, [decodedResult, plainText, onCopyText, persistNow, base64Text, flashFeedback, t]);

  const handleCopyBase64 = useCallback(() => {
    const target = base64Text.trim();
    if (!target) return;
    onCopyText(target);
    persistNow(target);
    flashFeedback(t('search.base64ToolCopiedEncoded', 'Copied Base64'));
  }, [base64Text, onCopyText, persistNow, flashFeedback, t]);

  const handleDownloadBinary = useCallback(() => {
    if (!decodedResult || !decodedResult.ok) return;
    const mime = decodedResult.mime ?? 'application/octet-stream';
    const ext = decodedResult.magic?.ext ?? 'bin';
    const copyBytes = new Uint8Array(decodedResult.bytes);
    const blob = new Blob([copyBytes], { type: mime });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = `decoded.${ext}`;
    anchor.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    flashFeedback(t('search.base64ToolDownloaded', 'Downloaded'));
  }, [decodedResult, flashFeedback, t]);

  const handleClear = useCallback(() => {
    setPlainText('');
    setBase64Text('');
    saveBase64Draft('');
  }, []);

  const handleSelectHistory = useCallback(
    (entry: Base64HistoryEntry) => {
      setBase64Text(entry.base64);
      const decoded = decodeBase64Input(entry.base64);
      setPlainText(decoded.ok && decoded.text !== null ? decoded.text : '');
      if (decoded.ok) setVariant(decoded.variant);
      saveBase64Draft(entry.base64);
      setShowHistory(false);
      flashFeedback(t('search.jsonToolHistoryLoaded', 'Loaded from history'));
    },
    [flashFeedback, t],
  );

  const isDataUriActive = Boolean(decodedResult && decodedResult.ok && decodedResult.isDataUri);

  return (
    <div
      className={`json-tool-panel ${isMaximized ? 'json-tool-panel--maximized' : ''}`}
      data-testid="base64-tool-panel"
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
            <Binary size={14} aria-hidden="true" />
            <span>{t('search.base64ToolTitle', 'Base64 Encoder / Decoder')}</span>
          </span>

          <span
            className={`json-tool-status-badge ${
              !base64Text.trim()
                ? 'json-tool-status-badge--idle'
                : decodedResult?.ok
                ? 'json-tool-status-badge--valid'
                : 'json-tool-status-badge--error'
            }`}
            data-testid="base64-tool-status"
          >
            {base64Text.trim() && decodedResult && !decodedResult.ok && (
              <AlertTriangle size={13} aria-hidden="true" />
            )}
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
            title={t('search.base64ToolHistoryTip', 'Toggle saved Base64 history')}
            data-testid="base64-tool-history-btn"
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
            data-testid="base64-tool-fullscreen-btn"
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
        <div
          className="json-tool-segmented"
          role="tablist"
          aria-label={t('search.base64ToolVariantAria', 'Base64 variant')}
        >
          <button
            type="button"
            role="tab"
            aria-selected={variant === 'standard'}
            className={`json-tool-seg-btn ${variant === 'standard' ? 'json-tool-seg-btn--active' : ''}`}
            onClick={() => handleToggleVariant('standard')}
          >
            <span>{t('search.base64ToolVariantStandard', 'Standard (+/)')}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={variant === 'url_safe'}
            className={`json-tool-seg-btn ${variant === 'url_safe' ? 'json-tool-seg-btn--active' : ''}`}
            onClick={() => handleToggleVariant('url_safe')}
          >
            <span>{t('search.base64ToolVariantUrlSafe', 'URL-Safe (-_)')}</span>
          </button>
        </div>

        <div className="json-tool-action-group">
          <button
            type="button"
            className={`json-tool-btn ${omitPadding ? 'json-tool-btn--active' : ''}`}
            onClick={handleToggleOmitPadding}
            title={t('search.base64ToolOmitPaddingTip', 'Omit trailing = padding characters')}
          >
            <span>{t('search.base64ToolOmitPadding', 'No Padding')}</span>
          </button>

          <button
            type="button"
            className={`json-tool-btn ${isDataUriActive ? 'json-tool-btn--active' : ''}`}
            onClick={handleToggleDataUri}
            disabled={!base64Text.trim() && !plainText}
            title={t('search.base64ToolDataUriTip', 'Add or strip data:<mime>;base64, prefix')}
          >
            <span>{t('search.base64ToolDataUri', 'Data URI')}</span>
          </button>

          {canOpenInJson && decodedResult && decodedResult.ok && decodedResult.text && (
            <button
              type="button"
              className="json-tool-btn json-tool-btn--primary"
              onClick={() => onSwitchTool?.(JSON_TOOL_PLUGIN_ID, decodedResult.text!)}
              data-testid="base64-open-in-json-btn"
            >
              <Braces size={13} aria-hidden="true" />
              <span>{t('search.base64ToolOpenInJson', 'Open in JSON Formatter')}</span>
            </button>
          )}
        </div>

        <div className="json-tool-right-actions">
          <button
            type="button"
            className="json-tool-btn json-tool-btn--primary"
            onClick={handleCopyPlain}
            disabled={!plainText && !(decodedResult?.ok && decodedResult.text)}
            data-testid="base64-copy-decoded-btn"
          >
            <Copy size={13} aria-hidden="true" />
            <span>{t('search.base64ToolCopyDecoded', 'Copy Decoded')}</span>
          </button>

          <button
            type="button"
            className="json-tool-btn"
            onClick={handleCopyBase64}
            disabled={!base64Text.trim()}
            data-testid="base64-copy-encoded-btn"
          >
            <Copy size={13} aria-hidden="true" />
            <span>{t('search.base64ToolCopyEncoded', 'Copy Base64')}</span>
          </button>

          <button
            type="button"
            className="json-tool-icon-btn"
            onClick={handleClear}
            disabled={!plainText && !base64Text}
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

      {/* 双向分栏工作区 + 可选历史抽屉 */}
      <div className="json-tool-body">
        <div className="json-tool-workspace json-tool-workspace--split">
          {/* 左侧：明文 / 图片预览 */}
          <div className="json-tool-pane json-tool-pane--editor base64-pane-half">
            <div className="json-tool-pane-bar">
              <span className="json-tool-pane-title">
                {isImagePreview
                  ? t('search.base64ToolImagePreview', 'Decoded Image Preview')
                  : t('search.base64ToolPlainLabel', 'Plain Text (UTF-8)')}
              </span>
              <span className="json-tool-pane-meta">
                {decodedResult && decodedResult.ok
                  ? formatByteSize(decodedResult.byteSize)
                  : formatByteSize(utf8ByteLength(plainText))}
              </span>
            </div>

            {isImagePreview && decodedResult && decodedResult.ok && decodedResult.dataUri ? (
              <div className="base64-image-stage" data-testid="base64-image-preview">
                <img
                  src={decodedResult.dataUri}
                  alt={t('search.base64ToolImagePreview', 'Decoded Image Preview')}
                  className="base64-preview-img"
                />
                <div className="base64-image-actions">
                  <span className="json-tool-pane-meta">
                    {decodedResult.mime} · {formatByteSize(decodedResult.byteSize)}
                  </span>
                  <button
                    type="button"
                    className="json-tool-btn json-tool-btn--primary"
                    onClick={handleDownloadBinary}
                  >
                    <Download size={13} aria-hidden="true" />
                    <span>{t('search.base64ToolDownloadFile', 'Download File')}</span>
                  </button>
                </div>
              </div>
            ) : isBinaryOnly && decodedResult && decodedResult.ok ? (
              <div className="json-tool-empty-pane">
                <ImageIcon size={28} aria-hidden="true" />
                <p>
                  {t('search.base64ToolBinaryDesc', 'Decoded binary payload ({{type}}, {{size}})', {
                    type: decodedResult.magic?.label ?? decodedResult.mime ?? 'Binary',
                    size: formatByteSize(decodedResult.byteSize),
                  })}
                </p>
                <button
                  type="button"
                  className="json-tool-btn json-tool-btn--primary"
                  onClick={handleDownloadBinary}
                >
                  <Download size={13} aria-hidden="true" />
                  <span>{t('search.base64ToolDownloadFile', 'Download File')}</span>
                </button>
              </div>
            ) : (
              <textarea
                className="json-tool-textarea"
                value={plainText}
                onChange={(e) => handlePlainChange(e.target.value)}
                placeholder={t('search.base64ToolPlainPlaceholder', 'Type or paste plain text to encode into Base64...')}
                spellCheck={false}
                data-testid="base64-plain-textarea"
              />
            )}
          </div>

          {/* 右侧：Base64 密文 */}
          <div className="json-tool-pane json-tool-pane--preview">
            <div className="json-tool-pane-bar">
              <span className="json-tool-pane-title">
                {t('search.base64ToolEncodedLabel', 'Base64 Encoded')}
              </span>
              <span className="json-tool-pane-meta">
                {formatByteSize(utf8ByteLength(base64Text.trim()))}
              </span>
            </div>
            <textarea
              className="json-tool-textarea"
              value={base64Text}
              onChange={(e) => handleBase64Change(e.target.value)}
              placeholder={t('search.base64ToolEncodedPlaceholder', 'Paste Base64 or Data URI here to decode...')}
              spellCheck={false}
              data-testid="base64-encoded-textarea"
            />
          </div>
        </div>

        {/* 历史记录侧边抽屉 */}
        {showHistory && (
          <aside className="json-tool-history-drawer" data-testid="base64-tool-history-drawer">
            <div className="json-tool-history-head">
              <span className="json-tool-history-title">
                <Clock size={14} aria-hidden="true" />
                <span>{t('search.base64ToolHistoryTitle', 'Base64 History')}</span>
              </span>
              <div className="json-tool-history-head-actions">
                {historyEntries.some((item) => !item.pinned) && (
                  <button
                    type="button"
                    className="json-tool-mini-action"
                    onClick={() => setHistoryEntries(clearUnpinnedBase64History())}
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
                  {t('search.base64ToolHistoryEmpty', 'No saved Base64 history yet.')}
                </div>
              ) : (
                filteredHistory.map((item) => (
                  <div
                    key={item.id}
                    className={`json-tool-history-item ${item.pinned ? 'json-tool-history-item--pinned' : ''}`}
                    data-testid="base64-tool-history-item"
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
                      <code className="json-tool-history-preview">{item.plainPreview}</code>
                    </button>
                    <div className="json-tool-history-item-actions">
                      <button
                        type="button"
                        className={`json-tool-icon-btn ${item.pinned ? 'json-tool-icon-btn--active' : ''}`}
                        onClick={() => setHistoryEntries(togglePinBase64HistoryEntry(item.id))}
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
                        onClick={() => setHistoryEntries(deleteBase64HistoryEntry(item.id))}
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
