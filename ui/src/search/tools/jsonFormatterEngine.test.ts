import { describe, expect, it } from 'vitest';
import {
  detectJsonInput,
  escapeJsonText,
  formatJsonText,
  isJsonToolKeywordQuery,
  minifyJsonText,
  tokenizeJsonLine,
  unescapeJsonText,
} from './jsonFormatterEngine';

describe('jsonFormatterEngine', () => {
  it('detects valid JSON object and array payloads', () => {
    const obj = detectJsonInput('{"name":"Tools3000","count":3}');
    expect(obj).not.toBeNull();
    expect(obj?.kind).toBe('valid');
    expect(obj?.rootType).toBe('object');
    expect(obj?.itemCount).toBe(2);

    const arr = detectJsonInput('[1, 2, {"ok": true}]');
    expect(arr?.kind).toBe('valid');
    expect(arr?.rootType).toBe('array');
    expect(arr?.itemCount).toBe(3);
  });

  it('detects escaped JSON strings and provides unescaped content', () => {
    const escaped = JSON.stringify('{"env":"prod","port":8080}');
    const detected = detectJsonInput(escaped);
    expect(detected?.kind).toBe('escaped_valid');
    expect(detected?.unescapedRaw).toBe('{"env":"prod","port":8080}');
    expect(detected?.itemCount).toBe(2);
  });

  it('detects likely invalid JSON and extracts syntax error info', () => {
    const broken = '{\n  "name": "Tools3000",\n  "broken": \n}';
    const detected = detectJsonInput(broken);
    expect(detected?.kind).toBe('invalid_likely');
    expect(detected?.error?.message).toBeTruthy();
  });

  it('ignores normal search queries, plain numbers, and words', () => {
    expect(detectJsonInput('README.md')).toBeNull();
    expect(detectJsonInput('12345')).toBeNull();
    expect(detectJsonInput('true')).toBeNull();
    expect(detectJsonInput('"hello world"')).toBeNull();
    expect(detectJsonInput('{a}')).toBeNull();
  });

  it('formats JSON with custom indent and recursive key sorting', () => {
    const raw = '{"z":1,"a":{"d":4,"b":2}}';
    const formatted = formatJsonText(raw, { indent: 2, sortKeys: true });
    expect(formatted.ok).toBe(true);
    if (formatted.ok) {
      expect(formatted.text).toBe('{\n  "a": {\n    "b": 2,\n    "d": 4\n  },\n  "z": 1\n}');
    }

    const tabbed = formatJsonText(raw, { indent: 'tab' });
    expect(tabbed.ok).toBe(true);
    if (tabbed.ok) {
      expect(tabbed.text).toContain('\t"z": 1');
    }
  });

  it('minifies, escapes, and unescapes JSON cleanly', () => {
    const pretty = '{\n  "k": "v",\n  "arr": [1, 2]\n}';
    const minified = minifyJsonText(pretty);
    expect(minified.ok).toBe(true);
    if (minified.ok) {
      expect(minified.text).toBe('{"k":"v","arr":[1,2]}');
      const escaped = escapeJsonText(minified.text);
      expect(escaped).toBe('"{\\"k\\":\\"v\\",\\"arr\\":[1,2]}"');
      const unescaped = unescapeJsonText(escaped);
      expect(unescaped.ok).toBe(true);
      if (unescaped.ok) {
        expect(unescaped.text).toBe(minified.text);
      }
    }
  });

  it('tokenizes JSON lines for syntax highlighting', () => {
    const tokens = tokenizeJsonLine('  "active": true,');
    expect(tokens.some((tok) => tok.type === 'key' && tok.text === '"active"')).toBe(true);
    expect(tokens.some((tok) => tok.type === 'boolean' && tok.text === 'true')).toBe(true);
  });

  it('matches explicit json tool keywords', () => {
    expect(isJsonToolKeywordQuery('json')).toBe(true);
    expect(isJsonToolKeywordQuery('JSON Formatter')).toBe(true);
    expect(isJsonToolKeywordQuery('package.json')).toBe(false);
  });
});
