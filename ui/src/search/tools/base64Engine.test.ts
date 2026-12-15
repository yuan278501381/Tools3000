import { describe, expect, it } from 'vitest';
import {
  decodeBase64Input,
  detectBase64Input,
  encodeTextToBase64,
  isBase64ToolKeywordQuery,
  parseBase64QuickEncodeQuery,
} from './base64Engine';

// 1x1 透明 PNG
const TINY_PNG_BASE64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

describe('base64Engine', () => {
  it('encodes and decodes UTF-8 text including non-ASCII characters', () => {
    const sample = '{"app":"Tools3000","msg":"hello world"}';
    const encoded = encodeTextToBase64(sample);
    const decoded = decodeBase64Input(encoded);
    expect(decoded.ok).toBe(true);
    if (decoded.ok) {
      expect(decoded.text).toBe(sample);
      expect(decoded.isJsonText).toBe(true);
      expect(decoded.variant).toBe('standard');
    }
  });

  it('supports URL-Safe Base64 without padding', () => {
    const sample = 'https://tools3000.dev/?a=1&b=2/path+plus';
    const encoded = encodeTextToBase64(sample, { variant: 'url_safe', omitPadding: true });
    expect(encoded).not.toContain('=');
    const decoded = decodeBase64Input(encoded);
    expect(decoded.ok).toBe(true);
    if (decoded.ok) {
      expect(decoded.text).toBe(sample);
    }
  });

  it('detects Data URI and raw PNG Base64 images', () => {
    const rawDetect = detectBase64Input(TINY_PNG_BASE64);
    expect(rawDetect).not.toBeNull();
    expect(rawDetect?.decoded.magic?.label).toBe('PNG');
    expect(rawDetect?.decoded.dataUri).toContain('data:image/png;base64,');

    const uriDetect = detectBase64Input(`data:image/png;base64,${TINY_PNG_BASE64}`);
    expect(uriDetect?.kind).toBe('data_uri');
    expect(uriDetect?.decoded.mime).toBe('image/png');
  });

  it('prevents false positives on ordinary words, file paths, and hex hashes', () => {
    expect(detectBase64Input('application')).toBeNull();
    expect(detectBase64Input('dashboardcomponent')).toBeNull();
    expect(detectBase64Input('d41d8cd98f00b204e9800998ecf8427e')).toBeNull(); // MD5
    expect(detectBase64Input('C:\\Users\\Alice\\Documents\\notes.txt')).toBeNull();
    expect(detectBase64Input('src/search/tools/base64Engine.ts')).toBeNull();
  });

  it('parses b64 quick-encode queries and tool keywords', () => {
    expect(isBase64ToolKeywordQuery('base64')).toBe(true);
    expect(isBase64ToolKeywordQuery('b64')).toBe(true);
    expect(parseBase64QuickEncodeQuery('b64 hello tools3000')).toBe('hello tools3000');
    expect(parseBase64QuickEncodeQuery('base64 encode')).toBeNull();
  });
});
