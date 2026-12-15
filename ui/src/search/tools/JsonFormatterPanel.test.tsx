// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { JsonFormatterPanel } from './JsonFormatterPanel';
import { SearchToolSuggestionBanner } from './SearchToolSuggestionBanner';
import { matchSearchTool } from './registry';
import { saveJsonHistoryEntry } from './jsonHistoryStore';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (_key: string, fallback?: string, vars?: Record<string, unknown>) => {
      if (typeof fallback !== 'string') return _key;
      if (!vars) return fallback;
      return fallback.replace(/\{\{(\w+)\}\}/g, (_m, k) => String(vars[k] ?? ''));
    },
  }),
}));

describe('Search tool plugin & JsonFormatterPanel', () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it('auto-detects pasted JSON and offers instant format & open actions', () => {
    const match = matchSearchTool({
      query: '',
      pastedPayload: '{"user":"alice","roles":["admin"]}',
    });
    expect(match).not.toBeNull();
    expect(match?.toolId).toBe('json-formatter');
    expect(match?.actions.map((a) => a.id)).toContain('open');
    expect(match?.actions.map((a) => a.id)).toContain('beautify-copy');
    expect(match?.actions.map((a) => a.id)).toContain('minify-copy');

    const onExecute = vi.fn();
    render(
      <SearchToolSuggestionBanner
        match={match!}
        isPrimaryAction={true}
        onExecuteAction={onExecute}
      />,
    );

    fireEvent.click(screen.getByTestId('search-tool-action-open'));
    expect(onExecute).toHaveBeenCalledWith(
      match,
      expect.objectContaining({ id: 'open', kind: 'open' }),
    );
  });

  it('restores saved history when reopened empty and allows switching fullscreen & views', () => {
    saveJsonHistoryEntry('{"saved":true,"count":42}', 1000);
    const onToggleMaximized = vi.fn();
    const onTogglePin = vi.fn();
    const onCopyText = vi.fn();
    const onClose = vi.fn();

    render(
      <JsonFormatterPanel
        initialPayload=""
        isMaximized={false}
        isPinned={false}
        onToggleMaximized={onToggleMaximized}
        onTogglePin={onTogglePin}
        onCopyText={onCopyText}
        onClose={onClose}
      />,
    );

    // 应自动恢复历史记录中的 JSON
    const editor = screen.getByTestId('json-tool-textarea') as HTMLTextAreaElement;
    expect(editor.value).toContain('"saved":true');

    // 点击全屏按钮触发工作区最大化
    fireEvent.click(screen.getByTestId('json-tool-fullscreen-btn'));
    expect(onToggleMaximized).toHaveBeenCalledTimes(1);

    // 打开历史抽屉并验证存在已保存条目
    fireEvent.click(screen.getByTestId('json-tool-history-btn'));
    expect(screen.getByTestId('json-tool-history-drawer')).toBeTruthy();
    expect(screen.getAllByTestId('json-tool-history-item')).toHaveLength(1);

    // 切换到树形视图
    fireEvent.click(screen.getByRole('tab', { name: /Tree/i }));
    expect(screen.getByTestId('json-tool-tree-view')).toBeTruthy();

    // 点击复制按钮
    fireEvent.click(screen.getByTestId('json-tool-copy-btn'));
    expect(onCopyText).toHaveBeenCalledTimes(1);
    expect(onCopyText.mock.calls[0][0]).toContain('"count": 42');
  });
});
