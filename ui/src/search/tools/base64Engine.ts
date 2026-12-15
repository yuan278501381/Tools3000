import { buildJsonPreviewSnippet, detectJsonInput, formatByteSize } from './jsonFormatterEngine';

export type Base64Variant = 'standard' | 'url_safe';

export interface Base64MagicInfo {
  mime: string;
  label: string;
  ext: string;
  isImage: boolean;
}

export interface Base64DecodeSuccess {
  ok: true;
  bytes: Uint8Array;
  byteSize: number;
  variant: Base64Variant;
  isDataUri: boolean;
  mime: string | null;
  magic: Base64MagicInfo | null;
  text: string | null;
  isReadableText: boolean;
  isJsonText: boolean;
  dataUri: string | null;
}

export interface Base64DecodeFailure {
  ok: false;
  error: string;
}

export type Base64DecodeResult = Base64DecodeSuccess | Base64DecodeFailure;

export interface Base64DetectionResult {
  kind: 'data_uri' | 'text' | 'binary';
  raw: string;
  normalizedBase64: string;
  decoded: Base64DecodeSuccess;
}

export interface Base64EncodeOptions {
  variant?: Base64Variant;
  omitPadding?: boolean;
  withDataUriMime?: string | null;
}

const MAX_AUTO_DETECT_LENGTH = 5 * 1024 * 1024;
const DATA_URI_BASE64_REGEX = /^data:([a-zA-Z0-9!#$&^_.+-]+\/[a-zA-Z0-9!#$&^_.+-]+)(?:;[^,]*)?;base64,([\s\S]+)$/i;
const STRICT_BASE64_CHARS_REGEX = /^[A-Za-z0-9+/\-_]+={0,2}$/;
const PURE_HEX_REGEX = /^[0-9a-fA-F]+$/;
const PURE_ALPHA_WORD_REGEX = /^[A-Za-z]+$/;

function bytesToBinaryString(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  const parts: string[] = [];
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    parts.push(String.fromCharCode(...slice));
  }
  return parts.join('');
}

function binaryStringToBytes(binary: string): Uint8Array {
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i) & 0xff;
  }
  return bytes;
}

export function encodeBytesToBase64(bytes: Uint8Array, options: Base64EncodeOptions = {}): string {
  const base = btoa(bytesToBinaryString(bytes));
  let result = base;
  if (options.variant === 'url_safe') {
    result = result.replace(/\+/g, '-').replace(/\//g, '_');
  }
  if (options.omitPadding) {
    result = result.replace(/=+$/, '');
  }
  if (options.withDataUriMime) {
    return `data:${options.withDataUriMime};base64,${result}`;
  }
  return result;
}

export function encodeTextToBase64(text: string, options: Base64EncodeOptions = {}): string {
  const bytes = new TextEncoder().encode(text);
  return encodeBytesToBase64(bytes, options);
}

export function detectBinaryMagic(bytes: Uint8Array): Base64MagicInfo | null {
  if (bytes.length >= 8 &&
    bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47 &&
    bytes[4] === 0x0d && bytes[5] === 0x0a && bytes[6] === 0x1a && bytes[7] === 0x0a) {
    return { mime: 'image/png', label: 'PNG', ext: 'png', isImage: true };
  }
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return { mime: 'image/jpeg', label: 'JPEG', ext: 'jpg', isImage: true };
  }
  if (bytes.length >= 6 &&
    bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38 &&
    (bytes[4] === 0x37 || bytes[4] === 0x39) && bytes[5] === 0x61) {
    return { mime: 'image/gif', label: 'GIF', ext: 'gif', isImage: true };
  }
  if (bytes.length >= 12 &&
    bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46 &&
    bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50) {
    return { mime: 'image/webp', label: 'WebP', ext: 'webp', isImage: true };
  }
  if (bytes.length >= 4 &&
    bytes[0] === 0x25 && bytes[1] === 0x50 && bytes[2] === 0x44 && bytes[3] === 0x46) {
    return { mime: 'application/pdf', label: 'PDF', ext: 'pdf', isImage: false };
  }
  if (bytes.length >= 4 &&
    bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 0x03 && bytes[3] === 0x04) {
    return { mime: 'application/zip', label: 'ZIP', ext: 'zip', isImage: false };
  }
  return null;
}

function tryDecodeStrictUtf8(bytes: Uint8Array): string | null {
  try {
    const decoder = new TextDecoder('utf-8', { fatal: true });
    return decoder.decode(bytes);
  } catch {
    return null;
  }
}

function isReadableDecodedText(text: string): boolean {
  if (!text) return false;
  let printableCount = 0;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    // 禁止 NUL 字节与替换字符
    if (code === 0 || code === 0xfffd) return false;
    // 允许常见空白（Tab/LF/CR）及可见字符（含多语种 Unicode）
    if (code === 9 || code === 10 || code === 13 || (code >= 32 && code !== 127)) {
      printableCount += 1;
    }
  }
  return printableCount / text.length >= 0.96;
}

export function decodeBase64Input(raw: string): Base64DecodeResult {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { ok: false, error: 'Empty Base64 input' };
  }

  let isDataUri = false;
  let declaredMime: string | null = null;
  let payload = trimmed;

  const dataUriMatch = DATA_URI_BASE64_REGEX.exec(trimmed);
  if (dataUriMatch) {
    isDataUri = true;
    declaredMime = dataUriMatch[1].toLowerCase();
    payload = dataUriMatch[2];
  }

  // 允许粘贴带换行的 MIME Base64
  const compact = payload.replace(/\s+/g, '');
  if (!compact || !STRICT_BASE64_CHARS_REGEX.test(compact)) {
    return { ok: false, error: 'Invalid Base64 characters' };
  }

  // 不能同时混用标准 (+/) 与 URL-safe (-_)
  const hasStdSpecial = compact.includes('+') || compact.includes('/');
  const hasUrlSpecial = compact.includes('-') || compact.includes('_');
  if (hasStdSpecial && hasUrlSpecial) {
    return { ok: false, error: 'Mixed standard and URL-safe Base64 characters' };
  }

  const variant: Base64Variant = hasUrlSpecial ? 'url_safe' : 'standard';

  // 长度 mod 4 === 1 在 Base64 协议上绝不可能合法
  if (compact.length % 4 === 1) {
    return { ok: false, error: 'Invalid Base64 length' };
  }

  let standard = compact.replace(/-/g, '+').replace(/_/g, '/');
  const mod = standard.length % 4;
  if (mod === 2) standard += '==';
  else if (mod === 3) standard += '=';

  try {
    const binary = atob(standard);
    const bytes = binaryStringToBytes(binary);
    let magic = detectBinaryMagic(bytes);
    const utf8 = tryDecodeStrictUtf8(bytes);
    const isReadable = utf8 !== null && isReadableDecodedText(utf8);

    // 探测 SVG 文本图片
    if (!magic && isReadable && utf8) {
      const trimmedUtf8 = utf8.trimStart();
      if (
        declaredMime === 'image/svg+xml' ||
        trimmedUtf8.startsWith('<svg') ||
        (trimmedUtf8.startsWith('<?xml') && trimmedUtf8.includes('<svg'))
      ) {
        magic = { mime: 'image/svg+xml', label: 'SVG', ext: 'svg', isImage: true };
      }
    }

    const effectiveMime = declaredMime ?? magic?.mime ?? null;
    const isImage = Boolean(magic?.isImage || (effectiveMime && effectiveMime.startsWith('image/')));
    const dataUri = isImage && effectiveMime ? `data:${effectiveMime};base64,${standard}` : null;

    const isJsonText = Boolean(
      isReadable && utf8 && !isImage && detectJsonInput(utf8)?.kind === 'valid',
    );

    return {
      ok: true,
      bytes,
      byteSize: bytes.length,
      variant,
      isDataUri,
      mime: effectiveMime,
      magic,
      text: isReadable ? utf8 : null,
      isReadableText: isReadable,
      isJsonText,
      dataUri,
    };
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : 'Failed to decode Base64',
    };
  }
}

/**
 * 高精度自动识别 Base64（严控误报：过滤普通单词、哈希串、路径与随机二进制噪声）。
 */
export function detectBase64Input(raw: string): Base64DetectionResult | null {
  if (!raw || raw.length > MAX_AUTO_DETECT_LENGTH) return null;
  const trimmed = raw.trim();
  if (trimmed.length < 8) return null;

  // 1. 明确 Data URI（最高置信度）
  if (DATA_URI_BASE64_REGEX.test(trimmed)) {
    const decoded = decodeBase64Input(trimmed);
    if (!decoded.ok) return null;
    return {
      kind: 'data_uri',
      raw: trimmed,
      normalizedBase64: trimmed,
      decoded,
    };
  }

  // 排除显式文件路径/URL/多词句子
  if (/[\\:]/.test(trimmed)) return null;
  const compact = trimmed.replace(/\r?\n/g, '');
  if (/\s/.test(compact)) return null;
  if (!STRICT_BASE64_CHARS_REGEX.test(compact)) return null;

  const hasPadding = compact.endsWith('=');
  // 排除纯十六进制摘要（MD5/SHA1/SHA256）与纯字母单词
  if (!hasPadding) {
    if (compact.length < 16) return null;
    if (PURE_HEX_REGEX.test(compact) && (compact.length === 32 || compact.length === 40 || compact.length === 64)) {
      return null;
    }
    if (PURE_ALPHA_WORD_REGEX.test(compact)) {
      const hasUpper = /[A-Z]/.test(compact);
      const hasLower = /[a-z]/.test(compact);
      // 纯小写或纯大写长英文单词直接排除
      if (!hasUpper || !hasLower) return null;
    }
  } else if (compact.length % 4 !== 0) {
    return null;
  }

  // 避免把类似 "src/search/tools" 这种纯路径误判为 Base64
  if (compact.includes('/') && !hasPadding && !/[A-Z0-9+=_-]/.test(compact.replace(/\//g, ''))) {
    return null;
  }

  const decoded = decodeBase64Input(compact);
  if (!decoded.ok || decoded.byteSize === 0) return null;

  // 若解码出已知文件魔数（如 PNG/JPEG/PDF/ZIP）直接命中
  if (decoded.magic) {
    return {
      kind: 'binary',
      raw: trimmed,
      normalizedBase64: compact,
      decoded,
    };
  }

  // 否则必须解码为高可读 UTF-8 文本，且有一定熵/长度特征避免短词误伤
  if (!decoded.isReadableText || !decoded.text) return null;
  if (!hasPadding && decoded.text.trim().length < 6) return null;

  return {
    kind: 'text',
    raw: trimmed,
    normalizedBase64: compact,
    decoded,
  };
}

export function summarizeBase64Detection(detection: Base64DetectionResult): string {
  const { decoded } = detection;
  const size = formatByteSize(decoded.byteSize);
  if (decoded.magic?.isImage || (decoded.mime && decoded.mime.startsWith('image/'))) {
    const label = decoded.magic?.label ?? decoded.mime?.replace('image/', '').toUpperCase() ?? 'IMAGE';
    return `${label} · ${size}`;
  }
  if (decoded.magic) {
    return `${decoded.magic.label} · ${size}`;
  }
  if (decoded.text) {
    const snippet = buildJsonPreviewSnippet(decoded.text, 72);
    return `${snippet} · ${size}`;
  }
  return `${size}`;
}

export function isBase64ToolKeywordQuery(query: string): boolean {
  const normalized = query.trim().toLowerCase();
  return (
    normalized === 'base64' ||
    normalized === 'b64' ||
    normalized === 'base64 encode' ||
    normalized === 'base64 decode' ||
    normalized === 'base64\u7f16\u7801' ||
    normalized === 'base64\u89e3\u7801' ||
    normalized === 'base64\u7f16\u89e3\u7801'
  );
}

/**
 * 解析 "b64 <text>" 或 "base64 <text>" 快捷编码指令。
 */
export function parseBase64QuickEncodeQuery(query: string): string | null {
  const match = /^(?:b64|base64)\s+([\s\S]+)$/i.exec(query.trim());
  if (!match) return null;
  const arg = match[1].trim();
  if (!arg) return null;
  // 排除纯命令词 "base64 encode" / "base64 decode"
  const lower = arg.toLowerCase();
  if (lower === 'encode' || lower === 'decode') return null;
  return arg;
}
