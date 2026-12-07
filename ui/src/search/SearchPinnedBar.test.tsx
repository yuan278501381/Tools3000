/* @vitest-environment jsdom */

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SearchPinnedBar, SearchPinnedEditorModal } from './SearchPinnedBar';
import {
  buildSuggestedPinnedSearchName,
  findMatchingPinnedSearch,
  loadPinnedSearches,
  normalizePinnedSearches,
  PINNED_SEARCHES_STORAGE_KEY,
  removePinnedSearch,
  reorderPinnedSearches,
  savePinnedSearches,
  upsertPinnedSearch,
} from './pinnedSearchUtils';
import type { CategoryFilter, PinnedSearchItem } from './searchTypes';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (_key: string, defaultOrOpts?: string | { defaultValue?: string }) => {
      if (typeof defaultOrOpts === 'string') return defaultOrOpts;
      if (defaultOrOpts && typeof defaultOrOpts === 'object' && defaultOrOpts.defaultValue) {
        return defaultOrOpts.defaultValue;
      }
      return _key;
    },
  }),
}));

vi.mock('../hooks/useBridge', () => ({
  bridgeRequest: vi.fn().mockResolvedValue({ accepted: false }),
}));

const MOCK_CATEGORIES: CategoryFilter[] = [
  { id: 'all', label: 'All', prefix: '' },
  { id: 'doc', label: 'Documents', prefix: 'doc:' },
  { id: 'code', label: 'Code', prefix: 'code:' },
  { id: 'content', label: 'Content', prefix: 'content:' },
];

describe('pinnedSearchUtils pure persistence & ordering logic (#105)', () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it('supports create, update, remove, reorder, match detection, and storage round-trip', () => {
    let list: PinnedSearchItem[] = [];
    list = upsertPinnedSearch(list, {
      id: 'p1',
      name: 'Contracts',
      query: 'ext:pdf contract',
      folderScope: 'D:\\Work\\Contracts',
      category: 'doc',
      searchMode: 'name',
    });
    list = upsertPinnedSearch(list, {
      id: 'p2',
      name: 'SQL Search',
      query: 'SELECT',
      searchMode: 'content',
    });
    expect(list).toHaveLength(2);
    expect(list[0].name).toBe('Contracts');
    expect(list[1].searchMode).toBe('content');

    // 更新现有项
    list = upsertPinnedSearch(list, {
      id: 'p1',
      name: 'Contracts 2026',
      query: 'ext:docx;pdf contract',
      folderScope: 'D:\\Work\\Contracts',
      category: 'doc',
      searchMode: 'name',
    });
    expect(list).toHaveLength(2);
    expect(list[0].name).toBe('Contracts 2026');

    // 重排
    const reordered = reorderPinnedSearches(list, 0, 1);
    expect(reordered.map((x) => x.id)).toEqual(['p2', 'p1']);

    // 持久化往返 + 脏数据过滤
    savePinnedSearches(reordered);
    expect(loadPinnedSearches().map((x) => x.id)).toEqual(['p2', 'p1']);

    const sanitized = normalizePinnedSearches([
      { id: 'ok', name: 'Valid', query: '*.ts' },
      { id: 'empty', name: 'NoCondition', query: '' },
      { id: 'ok', name: 'Duplicate', query: '*.js' },
      null,
    ]);
    expect(sanitized).toHaveLength(1);
    expect(sanitized[0].id).toBe('ok');

    // 当前搜索匹配检测
    const matched = findMatchingPinnedSearch(reordered, {
      query: 'EXT:DOCX;PDF CONTRACT',
      folderScope: 'd:/work/contracts/',
      category: 'doc',
      searchMode: 'name',
    });
    expect(matched?.id).toBe('p1');

    // 删除
    const afterRemove = removePinnedSearch(reordered, 'p2');
    expect(afterRemove.map((x) => x.id)).toEqual(['p1']);

    // 名称智能建议
    expect(
      buildSuggestedPinnedSearchName({ query: '*.md', folderScope: 'D:\\Repo\\Docs' }),
    ).toBe('Docs · *.md');
    expect(window.localStorage.getItem(PINNED_SEARCHES_STORAGE_KEY)).toBeTruthy();
  });
});

describe('SearchPinnedBar & SearchPinnedEditorModal UI workflows (#105)', () => {
  afterEach(() => {
    cleanup();
  });

  const sampleItems: PinnedSearchItem[] = [
    {
      id: 'pin_a',
      name: 'Quarterly Reports',
      query: 'ext:pdf report',
      folderScope: 'D:\\Finance\\2026',
      category: 'doc',
      searchMode: 'name',
    },
    {
      id: 'pin_b',
      name: 'TODO Comments',
      query: 'TODO',
      category: 'code',
      searchMode: 'content',
    },
  ];

  it('renders empty guidance with add button when no pinned searches exist', () => {
    const onAddNew = vi.fn();
    render(
      <SearchPinnedBar
        visible
        items={[]}
        categories={MOCK_CATEGORIES}
        onApply={vi.fn()}
        onAddNew={onAddNew}
        onEdit={vi.fn()}
        onRemove={vi.fn()}
        onReorder={vi.fn()}
      />,
    );

    expect(screen.getByText('Pinned Searches')).toBeTruthy();
    const addBtn = screen.getByRole('button', { name: 'Pin Search' });
    fireEvent.click(addBtn);
    expect(onAddNew).toHaveBeenCalledTimes(1);
  });

  it('applies, edits, removes, and reorders pinned searches via buttons and drag-and-drop', () => {
    const onApply = vi.fn();
    const onEdit = vi.fn();
    const onRemove = vi.fn();
    const onReorder = vi.fn();

    render(
      <SearchPinnedBar
        visible
        items={sampleItems}
        categories={MOCK_CATEGORIES}
        onApply={onApply}
        onAddNew={vi.fn()}
        onEdit={onEdit}
        onRemove={onRemove}
        onReorder={onReorder}
      />,
    );

    // 点击卡片立即还原并触发检索
    fireEvent.click(screen.getByText('Quarterly Reports'));
    expect(onApply).toHaveBeenCalledTimes(1);
    expect(onApply).toHaveBeenCalledWith(sampleItems[0]);

    // 点击下移按钮重排（不触发 onApply）
    const moveDownBtns = screen.getAllByRole('button', { name: 'Move down' });
    fireEvent.click(moveDownBtns[0]);
    expect(onReorder).toHaveBeenCalledWith(0, 1);
    expect(onApply).toHaveBeenCalledTimes(1);

    // 拖拽第二项到第一项
    const cards = screen.getAllByRole('listitem');
    const dataTransfer = {
      effectAllowed: 'move',
      dropEffect: 'move',
      setData: vi.fn(),
    };
    fireEvent.dragStart(cards[1], { dataTransfer });
    fireEvent.dragOver(cards[0], { dataTransfer });
    fireEvent.drop(cards[0], { dataTransfer });
    expect(onReorder).toHaveBeenLastCalledWith(1, 0);

    // 点击编辑与取消固定
    const editBtns = screen.getAllByRole('button', { name: 'Edit pinned search' });
    fireEvent.click(editBtns[1]);
    expect(onEdit).toHaveBeenCalledWith(sampleItems[1]);

    const unpinBtns = screen.getAllByRole('button', { name: 'Unpin' });
    fireEvent.click(unpinBtns[0]);
    expect(onRemove).toHaveBeenCalledWith('pin_a');
  });

  it('creates/edits pinned search in modal and guards backdrop drag-selection against accidental close', () => {
    const onClose = vi.fn();
    const onSave = vi.fn();

    const { container } = render(
      <SearchPinnedEditorModal
        open
        initialDraft={{
          name: 'Work Docs',
          query: 'ext:docx',
          folderScope: 'D:\\Work',
          category: 'doc',
          searchMode: 'name',
        }}
        categories={MOCK_CATEGORIES}
        onClose={onClose}
        onSave={onSave}
      />,
    );

    const backdrop = container.querySelector('.search-modal-overlay') as HTMLElement;
    const nameInput = screen.getByDisplayValue('Work Docs') as HTMLInputElement;

    // 在输入框按下拖到遮罩松手 -> 绝不误关弹窗
    fireEvent.mouseDown(nameInput);
    fireEvent.mouseUp(backdrop);
    fireEvent.click(backdrop);
    expect(onClose).not.toHaveBeenCalled();

    // 修改名称并切换为全文模式后提交保存
    fireEvent.change(nameInput, { target: { value: 'Work Full-Text' } });
    fireEvent.click(screen.getByRole('radio', { name: 'Full-Text' }));
    fireEvent.click(screen.getByRole('button', { name: 'Pin to Home' }));

    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledWith({
      name: 'Work Full-Text',
      query: 'ext:docx',
      folderScope: 'D:\\Work',
      category: 'doc',
      searchMode: 'content',
    });

    // 真实点击遮罩 -> 正常关闭
    fireEvent.mouseDown(backdrop);
    fireEvent.mouseUp(backdrop);
    fireEvent.click(backdrop);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
