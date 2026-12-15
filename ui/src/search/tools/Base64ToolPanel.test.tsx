// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { Base64ToolPanel } from './Base64ToolPanel';
import { encodeTextToBase64 } from './base64Engine';
import { saveBase64HistoryEntry } from './base64HistoryStore';
import { matchSearchTool } from './registry';
import { JSON_TOOL_PLUGIN_ID } from './jsonFormatterPlugin';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (_key: string, fallback?: string, vars?: Record<string, unknown>) => {
      if (typeof fallback !== 'string') return _key;
      if (!vars) return fallback;
      return fallback.replace(/\{\{(\w+)\}\}/g, (_m, k) => String(vars[k] ?? ''));
    },
  }),
}));

describe('Base64 plugin & Base64ToolPanel', () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it('auto-detects Base64-encoded JSON and offers JSON Formatter handoff', () => {
    const encodedJson = encodeTextToBase64('{"service":"tools3000","ok":true}');
    const match = matchSearchTool({ query: '', pastedPayload: encodedJson });
    expect(match).not.toBeNull();
    expect(match?.toolId).toBe('base64-codec');
    expect(match?.actions.map((a) => a.id)).toContain('decode-copy');
    expect(match?.actions.map((a) => a.id)).toContain('open-in-json');
  });

  it('supports bidirectional editing, history restore, fullscreen, and JSON handoff', () => {
    const encodedJson = encodeTextToBase64('{"hello":"world"}');
    saveBase64HistoryEntry(encodedJson, 1000);

    const onToggleMaximized = vi.fn();
    const onTogglePin = vi.fn();
    const onCopyText = vi.fn();
    const onSwitchTool = vi.fn();
    const onClose = vi.fn();

    render(
      <Base64ToolPanel
        initialPayload=""
        isMaximized={false}
        isPinned={false}
        onToggleMaximized={onToggleMaximized}
        onTogglePin={onTogglePin}
        onCopyText={onCopyText}
        onSwitchTool={onSwitchTool}
        onClose={onClose}
      />,
    );

    // 自动恢复历史记录
    const plain = screen.getByTestId('base64-plain-textarea') as HTMLTextAreaElement;
    expect(plain.value).toBe('{"hello":"world"}');

    // 支持一键跳转至 JSON 格式化工具
    fireEvent.click(screen.getByTestId('base64-open-in-json-btn'));
    expect(onSwitchTool).toHaveBeenCalledWith(JSON_TOOL_PLUGIN_ID, '{"hello":"world"}');

    // 修改明文实时同步 Base64
    fireEvent.change(plain, { target: { value: 'Tools3000' } });
    const encoded = screen.getByTestId('base64-encoded-textarea') as HTMLTextAreaElement;
    expect(encoded.value).toBe(encodeTextToBase64('Tools3000'));

    // 打开历史抽屉 & 点击全屏按钮
    fireEvent.click(screen.getByTestId('base64-tool-history-btn'));
    expect(screen.getByTestId('base64-tool-history-drawer')).toBeTruthy();

    fireEvent.click(screen.getByTestId('base64-tool-fullscreen-btn'));
    expect(onToggleMaximized).toHaveBeenCalledTimes(1);
  });
});
