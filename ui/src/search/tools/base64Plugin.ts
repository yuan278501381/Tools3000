import type { SearchToolAction, SearchToolMatch, SearchToolPlugin } from './types';
import {
  detectBase64Input,
  encodeTextToBase64,
  isBase64ToolKeywordQuery,
  parseBase64QuickEncodeQuery,
  summarizeBase64Detection,
} from './base64Engine';
import { loadBase64History, saveBase64HistoryEntry } from './base64HistoryStore';
import { buildJsonPreviewSnippet, formatByteSize, utf8ByteLength } from './jsonFormatterEngine';
import { JSON_TOOL_PLUGIN_ID } from './jsonFormatterPlugin';
import { Base64ToolPanel } from './Base64ToolPanel';

export const BASE64_TOOL_PLUGIN_ID = 'base64-codec';

export const base64Plugin: SearchToolPlugin = {
  id: BASE64_TOOL_PLUGIN_ID,

  shouldCapturePaste(rawText: string): boolean {
    const trimmed = rawText.trim();
    if (!trimmed) return false;
    // 仅捕获明确识别为 Base64 且较长或包含换行的文本，避免拦截普通短查询
    const detected = detectBase64Input(trimmed);
    if (!detected) return false;
    return detected.kind === 'data_uri' || trimmed.length >= 40 || trimmed.includes('\n');
  },

  describeCapturedPaste(rawText: string): { label: string; sizeLabel: string } | null {
    const detected = detectBase64Input(rawText);
    if (!detected) return null;
    const isImage = Boolean(detected.decoded.magic?.isImage || detected.decoded.mime?.startsWith('image/'));
    return {
      label: isImage ? 'Base64 Image' : 'Base64',
      sizeLabel: formatByteSize(utf8ByteLength(rawText.trim())),
    };
  },

  match({ query, pastedPayload }): SearchToolMatch | null {
    const sourceText = pastedPayload && pastedPayload.trim().length > 0 ? pastedPayload : query;
    const detected = detectBase64Input(sourceText);

    if (detected) {
      const { decoded } = detected;
      const isImage = Boolean(decoded.magic?.isImage || decoded.mime?.startsWith('image/'));
      const actions: SearchToolAction[] = [
        {
          id: 'open',
          labelKey: 'search.base64ToolActionOpen',
          labelFallback: 'Open Base64 Tool',
          kind: 'open',
        },
      ];

      if (decoded.isReadableText && decoded.text !== null) {
        actions.push({
          id: 'decode-copy',
          labelKey: 'search.base64ToolActionDecodeCopy',
          labelFallback: 'Decode & Copy',
          kind: 'instant',
          execute: (payload) => {
            saveBase64HistoryEntry(payload);
            return { copyText: decoded.text! };
          },
        });
      } else if (decoded.dataUri) {
        actions.push({
          id: 'copy-data-uri',
          labelKey: 'search.base64ToolActionCopyDataUri',
          labelFallback: 'Copy Data URI',
          kind: 'instant',
          execute: (payload) => {
            saveBase64HistoryEntry(payload);
            return { copyText: decoded.dataUri! };
          },
        });
      }

      if (decoded.isJsonText && decoded.text) {
        actions.push({
          id: 'open-in-json',
          labelKey: 'search.base64ToolOpenInJson',
          labelFallback: 'Open in JSON Formatter',
          kind: 'open_tool',
          targetToolId: JSON_TOOL_PLUGIN_ID,
          targetPayload: decoded.text,
        });
      }

      return {
        toolId: BASE64_TOOL_PLUGIN_ID,
        badgeKey: isImage
          ? 'search.base64ToolBadgeImage'
          : decoded.variant === 'url_safe'
          ? 'search.base64ToolBadgeUrlSafe'
          : 'search.base64ToolBadgeDetected',
        badgeFallback: isImage
          ? 'Base64 Image'
          : decoded.variant === 'url_safe'
          ? 'URL-Safe Base64'
          : 'Base64 Detected',
        titleKey: 'search.base64ToolTitle',
        titleFallback: 'Base64 Encoder / Decoder',
        summary: summarizeBase64Detection(detected),
        confidence: 'exact',
        payload: detected.raw,
        actions,
        defaultActionId: 'open',
      };
    }

    // 快捷编码前缀：b64 <text> 或 base64 <text>
    const quickEncodeText = parseBase64QuickEncodeQuery(query);
    if (quickEncodeText) {
      const encoded = encodeTextToBase64(quickEncodeText);
      const actions: SearchToolAction[] = [
        {
          id: 'encode-copy',
          labelKey: 'search.base64ToolActionEncodeCopy',
          labelFallback: 'Encode & Copy',
          kind: 'instant',
          execute: () => {
            saveBase64HistoryEntry(encoded);
            return { copyText: encoded };
          },
        },
        {
          id: 'open',
          labelKey: 'search.base64ToolActionOpen',
          labelFallback: 'Open Base64 Tool',
          kind: 'open',
        },
      ];

      return {
        toolId: BASE64_TOOL_PLUGIN_ID,
        badgeKey: 'search.base64ToolBadgeEncode',
        badgeFallback: 'Base64 Encode',
        titleKey: 'search.base64ToolTitle',
        titleFallback: 'Base64 Encoder / Decoder',
        summary: buildJsonPreviewSnippet(encoded, 76),
        confidence: 'exact',
        payload: `plain:${quickEncodeText}`,
        actions,
        defaultActionId: 'encode-copy',
      };
    }

    // 关键词直接打开工作台
    if (isBase64ToolKeywordQuery(query)) {
      const historyCount = loadBase64History().length;
      return {
        toolId: BASE64_TOOL_PLUGIN_ID,
        badgeKey: 'search.jsonToolBadgeTool',
        badgeFallback: 'Tool Plugin',
        titleKey: 'search.base64ToolTitle',
        titleFallback: 'Base64 Encoder / Decoder',
        summary:
          historyCount > 0
            ? `${historyCount} saved`
            : 'Encode, decode, and preview Base64 text or images',
        confidence: 'keyword',
        payload: '',
        actions: [
          {
            id: 'open',
            labelKey: 'search.base64ToolActionOpen',
            labelFallback: 'Open Base64 Tool',
            kind: 'open',
          },
        ],
        defaultActionId: 'open',
      };
    }

    return null;
  },

  Panel: Base64ToolPanel,
};
