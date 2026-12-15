export type JsonIndentOption = 2 | 4 | 'tab';

export interface JsonErrorLocation {
  message: string;
  line: number | null;
  column: number | null;
  offset: number | null;
}

export interface JsonDetectionResult {
  kind: 'valid' | 'escaped_valid' | 'invalid_likely';
  /** 实际可解析或原始 JSON 文本 */
  raw: string;
  /** 若为转义 JSON 字符串（例如 "{\"a\":1}"），提供解包后的文本 */
  unescapedRaw?: string;
  parsed?: unknown;
  rootType?: 'object' | 'array';
  itemCount?: number;
  byteSize: number;
  error?: JsonErrorLocation;
}

export interface JsonFormatOptions {
  indent?: JsonIndentOption;
  sortKeys?: boolean;
}

export type JsonTokenType = 'key' | 'string' | 'number' | 'boolean' | 'null' | 'punctuation' | 'plain';

export interface JsonHighlightToken {
  type: JsonTokenType;
  text: string;
}

const MAX_AUTO_DETECT_LENGTH = 5 * 1024 * 1024; // 5 MB 硬保护，避免冻结主线程

export function formatByteSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function utf8ByteLength(text: string): number {
  if (typeof TextEncoder !== 'undefined') {
    return new TextEncoder().encode(text).length;
  }
  return text.length;
}

function offsetToLineCol(text: string, offset: number): { line: number; column: number } {
  const clamped = Math.max(0, Math.min(offset, text.length));
  let line = 1;
  let lastLineStart = 0;
  for (let i = 0; i < clamped; i += 1) {
    if (text.charCodeAt(i) === 10) {
      line += 1;
      lastLineStart = i + 1;
    }
  }
  return { line, column: clamped - lastLineStart + 1 };
}

export function parseJsonErrorLocation(raw: string, error: unknown): JsonErrorLocation {
  const message = error instanceof Error ? error.message : String(error);

  const lineColMatch = message.match(/line\s+(\d+)\s+column\s+(\d+)/i);
  if (lineColMatch) {
    const line = Number.parseInt(lineColMatch[1], 10);
    const column = Number.parseInt(lineColMatch[2], 10);
    return {
      message,
      line: Number.isFinite(line) ? line : null,
      column: Number.isFinite(column) ? column : null,
      offset: null,
    };
  }

  const posMatch = message.match(/position\s+(\d+)/i);
  if (posMatch) {
    const offset = Number.parseInt(posMatch[1], 10);
    if (Number.isFinite(offset)) {
      const loc = offsetToLineCol(raw, offset);
      return { message, line: loc.line, column: loc.column, offset };
    }
  }

  return { message, line: null, column: null, offset: null };
}

function isObjectOrArray(value: unknown): value is Record<string, unknown> | unknown[] {
  return value !== null && typeof value === 'object';
}

function countRootItems(value: Record<string, unknown> | unknown[]): {
  rootType: 'object' | 'array';
  itemCount: number;
} {
  if (Array.isArray(value)) {
    return { rootType: 'array', itemCount: value.length };
  }
  return { rootType: 'object', itemCount: Object.keys(value).length };
}

/**
 * 识别文本是否为 JSON（对象/数组、转义 JSON 字符串，或疑似语法错误的 JSON 片段）。
 * 故意忽略纯数字、布尔、普通单词等，防止干扰常规文件搜索与计算器。
 */
export function detectJsonInput(raw: string): JsonDetectionResult | null {
  if (!raw || raw.length > MAX_AUTO_DETECT_LENGTH) return null;
  const trimmed = raw.trim();
  if (trimmed.length < 2) return null;

  const first = trimmed[0];
  const last = trimmed[trimmed.length - 1];
  const byteSize = utf8ByteLength(trimmed);

  // 1. 直接以 { 或 [ 开头
  if (first === '{' || first === '[') {
    try {
      const parsed: unknown = JSON.parse(trimmed);
      if (isObjectOrArray(parsed)) {
        const { rootType, itemCount } = countRootItems(parsed);
        return {
          kind: 'valid',
          raw: trimmed,
          parsed,
          rootType,
          itemCount,
          byteSize,
        };
      }
    } catch (err) {
      // 仅当明显像 JSON 结构体（含引号/冒号/逗号/换行或闭合括号）才作为疑似错误 JSON 提示
      const looksLikeStructuredJson =
        trimmed.length >= 6 &&
        (trimmed.includes('"') ||
          trimmed.includes(':') ||
          trimmed.includes('\n') ||
          (first === '{' && last === '}') ||
          (first === '[' && last === ']'));
      if (looksLikeStructuredJson) {
        return {
          kind: 'invalid_likely',
          raw: trimmed,
          byteSize,
          error: parseJsonErrorLocation(trimmed, err),
        };
      }
    }
    return null;
  }

  // 2. 转义包裹的 JSON 字符串，例如 "{\"name\":\"Tools3000\"}"
  if (first === '"' && last === '"' && trimmed.length >= 6 && (trimmed.includes('{') || trimmed.includes('['))) {
    try {
      const unwrapped: unknown = JSON.parse(trimmed);
      if (typeof unwrapped === 'string') {
        const innerTrimmed = unwrapped.trim();
        if (innerTrimmed.startsWith('{') || innerTrimmed.startsWith('[')) {
          const parsedInner: unknown = JSON.parse(innerTrimmed);
          if (isObjectOrArray(parsedInner)) {
            const { rootType, itemCount } = countRootItems(parsedInner);
            return {
              kind: 'escaped_valid',
              raw: trimmed,
              unescapedRaw: innerTrimmed,
              parsed: parsedInner,
              rootType,
              itemCount,
              byteSize,
            };
          }
        }
      }
    } catch {
      return null;
    }
  }

  return null;
}

export function sortJsonKeysDeep(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(sortJsonKeysDeep);
  }
  if (value !== null && typeof value === 'object') {
    const record = value as Record<string, unknown>;
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(record).sort((a, b) => a.localeCompare(b))) {
      sorted[key] = sortJsonKeysDeep(record[key]);
    }
    return sorted;
  }
  return value;
}

function resolveSpace(indent: JsonIndentOption | undefined): number | string {
  if (indent === 'tab') return '\t';
  if (indent === 4) return 4;
  return 2;
}

export function parseJsonForFormatting(raw: string): {
  ok: true;
  value: unknown;
  wasEscaped: boolean;
} | {
  ok: false;
  error: JsonErrorLocation;
} {
  const trimmed = raw.trim();
  if (!trimmed) {
    return {
      ok: false,
      error: { message: 'Empty input', line: null, column: null, offset: null },
    };
  }
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (typeof parsed === 'string') {
      const inner = parsed.trim();
      if (inner.startsWith('{') || inner.startsWith('[')) {
        try {
          const innerParsed: unknown = JSON.parse(inner);
          return { ok: true, value: innerParsed, wasEscaped: true };
        } catch {
          // 保持外层字符串
        }
      }
    }
    return { ok: true, value: parsed, wasEscaped: false };
  } catch (err) {
    return { ok: false, error: parseJsonErrorLocation(trimmed, err) };
  }
}

export function formatJsonText(
  raw: string,
  options: JsonFormatOptions = {},
): { ok: true; text: string; value: unknown } | { ok: false; error: JsonErrorLocation } {
  const parsed = parseJsonForFormatting(raw);
  if (!parsed.ok) return parsed;
  const target = options.sortKeys ? sortJsonKeysDeep(parsed.value) : parsed.value;
  return {
    ok: true,
    text: JSON.stringify(target, null, resolveSpace(options.indent)),
    value: target,
  };
}

export function minifyJsonText(
  raw: string,
): { ok: true; text: string } | { ok: false; error: JsonErrorLocation } {
  const parsed = parseJsonForFormatting(raw);
  if (!parsed.ok) return parsed;
  return { ok: true, text: JSON.stringify(parsed.value) };
}

export function escapeJsonText(raw: string): string {
  return JSON.stringify(raw);
}

export function unescapeJsonText(
  raw: string,
): { ok: true; text: string } | { ok: false; error: JsonErrorLocation } {
  const trimmed = raw.trim();
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (typeof parsed === 'string') {
      return { ok: true, text: parsed };
    }
    // 若本身不是引号包裹的字符串，尝试按 JSON 字符串内容解包
    const wrapped: unknown = JSON.parse(`"${trimmed.replace(/^"|"$/g, '')}"`);
    if (typeof wrapped === 'string') {
      return { ok: true, text: wrapped };
    }
    return {
      ok: false,
      error: { message: 'Input is not an escaped JSON string', line: null, column: null, offset: null },
    };
  } catch (err) {
    return { ok: false, error: parseJsonErrorLocation(trimmed, err) };
  }
}

export function summarizeJsonValue(value: unknown, byteSize: number): string {
  const size = formatByteSize(byteSize);
  if (Array.isArray(value)) {
    return `[ ${value.length} items ] · ${size}`;
  }
  if (value !== null && typeof value === 'object') {
    const keys = Object.keys(value as Record<string, unknown>);
    return `{ ${keys.length} keys } · ${size}`;
  }
  return `${typeof value} · ${size}`;
}

export function buildJsonPreviewSnippet(raw: string, maxLength = 88): string {
  const compact = raw.replace(/\s+/g, ' ').trim();
  if (compact.length <= maxLength) return compact;
  return `${compact.slice(0, maxLength - 1)}…`;
}

const JSON_TOKEN_REGEX =
  /("(?:\\u[a-fA-F0-9]{4}|\\[^u]|[^\\"])*"(\s*:)?|\b(?:true|false|null)\b|-?\d+(?:\.\d*)?(?:[eE][+-]?\d+)?|[{}[\],:])/g;

export function tokenizeJsonLine(line: string): JsonHighlightToken[] {
  const tokens: JsonHighlightToken[] = [];
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  JSON_TOKEN_REGEX.lastIndex = 0;

  while ((match = JSON_TOKEN_REGEX.exec(line)) !== null) {
    if (match.index > lastIndex) {
      tokens.push({ type: 'plain', text: line.slice(lastIndex, match.index) });
    }
    const matchedText = match[0];
    if (matchedText.startsWith('"')) {
      if (match[2]) {
        const colonIndex = matchedText.lastIndexOf(':');
        tokens.push({ type: 'key', text: matchedText.slice(0, colonIndex) });
        tokens.push({ type: 'punctuation', text: matchedText.slice(colonIndex) });
      } else {
        tokens.push({ type: 'string', text: matchedText });
      }
    } else if (matchedText === 'true' || matchedText === 'false') {
      tokens.push({ type: 'boolean', text: matchedText });
    } else if (matchedText === 'null') {
      tokens.push({ type: 'null', text: matchedText });
    } else if (/^[{}[\],:]$/.test(matchedText)) {
      tokens.push({ type: 'punctuation', text: matchedText });
    } else {
      tokens.push({ type: 'number', text: matchedText });
    }
    lastIndex = match.index + matchedText.length;
  }

  if (lastIndex < line.length) {
    tokens.push({ type: 'plain', text: line.slice(lastIndex) });
  }

  return tokens;
}

export function isJsonToolKeywordQuery(query: string): boolean {
  const normalized = query.trim().toLowerCase();
  return (
    normalized === 'json' ||
    normalized === 'jsonformat' ||
    normalized === 'json format' ||
    normalized === 'jsonformatter' ||
    normalized === 'json formatter' ||
    normalized === 'format json' ||
    normalized === 'json\u683c\u5f0f\u5316' ||
    normalized === '\u683c\u5f0f\u5316json'
  );
}
