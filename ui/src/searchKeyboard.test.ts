/* @vitest-environment jsdom */

import { cleanup, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useSearchKeyboard, type UseSearchKeyboardProps } from './search/useSearchKeyboard';
import type { SearchResult } from './search/searchTypes';

function createProps(overrides?: Partial<UseSearchKeyboardProps>): UseSearchKeyboardProps {
  const input = document.createElement('input');
  document.body.appendChild(input);
  const inputRef = { current: input };

  const results: SearchResult[] = [
    { name: 'file1.txt', path: 'C:\\file1.txt', isDirectory: false },
    { name: 'file2.txt', path: 'C:\\file2.txt', isDirectory: false },
  ];

  return {
    inputRef,
    isComposing: false,
    sortedResults: results,
    selectedIndex: 0,
    setSelectedIndex: vi.fn(),
    query: 'test',
    renameTarget: { visible: false, newName: '' },
    setRenameTarget: vi.fn(),
    contextMenu: { visible: false, x: 0, y: 0 },
    setContextMenu: vi.fn(),
    showSortMenu: false,
    setShowSortMenu: vi.fn(),
    showSyntaxHelp: false,
    setShowSyntaxHelp: vi.fn(),
    showViewSettings: false,
    setShowViewSettings: vi.fn(),
    hide: vi.fn(),
    rebuildIndex: vi.fn().mockResolvedValue(undefined),
    togglePin: vi.fn().mockResolvedValue(undefined),
    startRename: vi.fn(),
    handleSelectSort: vi.fn(),
    openResult: vi.fn().mockResolvedValue(undefined),
    openFolderResult: vi.fn().mockResolvedValue(undefined),
    showFileProperties: vi.fn().mockResolvedValue(undefined),
    copyPathResult: vi.fn(),
    exportResultsToCsv: vi.fn(),
    selectCategory: vi.fn(),
    categories: [],
    ...overrides,
  };
}

describe('useSearchKeyboard IME Composition Protection', () => {
  afterEach(() => {
    cleanup();
    document.body.innerHTML = '';
  });
  it('does NOT call hide() on Escape when isComposing is true', () => {
    const hide = vi.fn();
    const props = createProps({ isComposing: true, hide });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const event = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    result.current.handleUnifiedKeyDown(event);

    expect(hide).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
  });

  it('does NOT call hide() on Escape when event.isComposing is true', () => {
    const hide = vi.fn();
    const props = createProps({ isComposing: false, hide });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const event = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    Object.defineProperty(event, 'isComposing', { value: true });
    result.current.handleUnifiedKeyDown(event);

    expect(hide).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
  });

  it('does NOT call hide() on Escape when keyCode is 229 (IME Process)', () => {
    const hide = vi.fn();
    const props = createProps({ isComposing: false, hide });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const event = new KeyboardEvent('keydown', { key: 'Process', cancelable: true });
    Object.defineProperty(event, 'keyCode', { value: 229 });
    result.current.handleUnifiedKeyDown(event);

    expect(hide).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
  });

  it('does NOT move selection or prevent default on ArrowDown when isComposing is true', () => {
    const setSelectedIndex = vi.fn();
    const props = createProps({ isComposing: true, setSelectedIndex });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const event = new KeyboardEvent('keydown', { key: 'ArrowDown', cancelable: true });
    result.current.handleUnifiedKeyDown(event);

    expect(setSelectedIndex).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
  });

  it('calls hide() on Escape when NOT composing and no popup is visible', () => {
    const hide = vi.fn();
    const props = createProps({ isComposing: false, hide });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const event = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    result.current.handleUnifiedKeyDown(event);

    expect(hide).toHaveBeenCalledTimes(1);
    expect(event.defaultPrevented).toBe(true);
  });

  it('moves selection on ArrowDown when NOT composing', () => {
    const setSelectedIndex = vi.fn();
    const props = createProps({ isComposing: false, setSelectedIndex });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const event = new KeyboardEvent('keydown', { key: 'ArrowDown', cancelable: true });
    result.current.handleUnifiedKeyDown(event);

    expect(setSelectedIndex).toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(true);
  });

  it('triggers copyFileResult on Ctrl+C, copyPathResult on Ctrl+Shift+C, quickLookResult on default Alt+P, and leaves Alt+Space, Ctrl+Space & F3 free', () => {
    const copyFileResult = vi.fn();
    const copyPathResult = vi.fn();
    const quickLookResult = vi.fn();
    const props = createProps({ isComposing: false, copyFileResult, copyPathResult, quickLookResult });
    const { result } = renderHook(() => useSearchKeyboard(props));

    const copyFileEvent = new KeyboardEvent('keydown', { key: 'c', ctrlKey: true, cancelable: true });
    result.current.handleUnifiedKeyDown(copyFileEvent);
    expect(copyFileResult).toHaveBeenCalledTimes(1);
    expect(copyPathResult).not.toHaveBeenCalled();
    expect(copyFileEvent.defaultPrevented).toBe(true);

    const copyPathEvent = new KeyboardEvent('keydown', { key: 'C', ctrlKey: true, shiftKey: true, cancelable: true });
    result.current.handleUnifiedKeyDown(copyPathEvent);
    expect(copyPathResult).toHaveBeenCalledTimes(1);
    expect(copyPathEvent.defaultPrevented).toBe(true);

    const imeEvent = new KeyboardEvent('keydown', { key: ' ', code: 'Space', ctrlKey: true, cancelable: true });
    result.current.handleUnifiedKeyDown(imeEvent);
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(imeEvent.defaultPrevented).toBe(false);

    // 默认快捷键为 Alt+P，F3（Pin Paste）与 Alt+Space（Toggle Search 关闭搜索窗）均不被搜索窗抢占 (#105)
    const f3Event = new KeyboardEvent('keydown', { key: 'F3', cancelable: true });
    result.current.handleUnifiedKeyDown(f3Event);
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(f3Event.defaultPrevented).toBe(false);

    const altSpaceEvent = new KeyboardEvent('keydown', { key: ' ', code: 'Space', altKey: true, cancelable: true });
    result.current.handleUnifiedKeyDown(altSpaceEvent);
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(altSpaceEvent.defaultPrevented).toBe(false);

    const altPEvent = new KeyboardEvent('keydown', { key: 'p', code: 'KeyP', altKey: true, cancelable: true });
    result.current.handleUnifiedKeyDown(altPEvent);
    expect(quickLookResult).toHaveBeenCalledTimes(1);
    expect(altPEvent.defaultPrevented).toBe(true);
  });

  it('switches to content search on Enter only when not already in content search mode or syntax', () => {
    const contentCat = { id: 'content', label: 'Content', prefix: 'content:' };
    const selectCategory = vi.fn();

    // 1. Plain name query with empty results -> Enter switches to content category
    const plainProps = createProps({
      sortedResults: [],
      query: 'ext:docx 合同',
      activeCategory: 'doc',
      searchMode: 'name',
      categories: [contentCat],
      selectCategory,
    });
    const { result: plainHook } = renderHook(() => useSearchKeyboard(plainProps));
    plainHook.current.handleUnifiedKeyDown(new KeyboardEvent('keydown', { key: 'Enter', cancelable: true }));
    expect(selectCategory).toHaveBeenCalledTimes(1);
    expect(selectCategory).toHaveBeenCalledWith(contentCat);

    // 2. Mid-query explicit content syntax -> Enter must NOT re-trigger selectCategory
    selectCategory.mockClear();
    const midContentProps = createProps({
      sortedResults: [],
      query: 'ext:docx content:合同',
      activeCategory: 'content',
      searchMode: 'name',
      categories: [contentCat],
      selectCategory,
    });
    const { result: midHook } = renderHook(() => useSearchKeyboard(midContentProps));
    midHook.current.handleUnifiedKeyDown(new KeyboardEvent('keydown', { key: 'Enter', cancelable: true }));
    expect(selectCategory).not.toHaveBeenCalled();

    // 3. searchMode === 'content' -> Enter must NOT re-trigger selectCategory
    const modeContentProps = createProps({
      sortedResults: [],
      query: '合同',
      activeCategory: 'all',
      searchMode: 'content',
      categories: [contentCat],
      selectCategory,
    });
    const { result: modeHook } = renderHook(() => useSearchKeyboard(modeContentProps));
    modeHook.current.handleUnifiedKeyDown(new KeyboardEvent('keydown', { key: 'Enter', cancelable: true }));
    expect(selectCategory).not.toHaveBeenCalled();
  });

  it('preserves native Ctrl+C when text is selected inside search input, and copies file otherwise', () => {
    const copyFileResult = vi.fn();
    const copyPathResult = vi.fn();
    const props = createProps({ isComposing: false, copyFileResult, copyPathResult });
    const input = props.inputRef.current!;
    input.value = 'report 2026';
    input.focus();
    input.setSelectionRange(0, 6);

    renderHook(() => useSearchKeyboard(props));

    const selectedCopyEvent = new KeyboardEvent('keydown', { key: 'c', ctrlKey: true, bubbles: true, cancelable: true });
    input.dispatchEvent(selectedCopyEvent);
    expect(copyFileResult).not.toHaveBeenCalled();
    expect(copyPathResult).not.toHaveBeenCalled();
    expect(selectedCopyEvent.defaultPrevented).toBe(false);

    // Collapsed caret inside search input -> Ctrl+C copies selected file object (CF_HDROP)
    input.setSelectionRange(6, 6);
    const collapsedCopyEvent = new KeyboardEvent('keydown', { key: 'c', ctrlKey: true, bubbles: true, cancelable: true });
    input.dispatchEvent(collapsedCopyEvent);
    expect(copyFileResult).toHaveBeenCalledTimes(1);
    expect(copyPathResult).not.toHaveBeenCalled();
    expect(collapsedCopyEvent.defaultPrevented).toBe(true);
    input.remove();
  });

  it('triggers quickLookResult on plain Space only when search input is NOT focused', () => {
    const quickLookResult = vi.fn();
    const props = createProps({ isComposing: false, quickLookResult });
    const input = props.inputRef.current!;
    renderHook(() => useSearchKeyboard(props));

    // When input is focused, Space types normally and must NOT trigger QuickLook
    input.focus();
    const typingSpace = new KeyboardEvent('keydown', { key: ' ', code: 'Space', bubbles: true, cancelable: true });
    input.dispatchEvent(typingSpace);
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(typingSpace.defaultPrevented).toBe(false);

    // When focus is on the result list / body (outside input and buttons), plain Space triggers QuickLook
    input.blur();
    const listRow = document.createElement('li');
    document.body.appendChild(listRow);
    const listSpace = new KeyboardEvent('keydown', { key: ' ', code: 'Space', bubbles: true, cancelable: true });
    listRow.dispatchEvent(listSpace);
    expect(quickLookResult).toHaveBeenCalledTimes(1);
    expect(listSpace.defaultPrevented).toBe(true);
    listRow.remove();
    input.remove();
  });

  it('forwards non-toggling { toggle: false } option on tools3000:syncQuickLook so selection refresh never closes QuickLook', () => {
    const quickLookResult = vi.fn();
    const props = createProps({ isComposing: false, quickLookResult });
    renderHook(() => useSearchKeyboard(props));

    window.dispatchEvent(new Event('tools3000:syncQuickLook'));
    expect(quickLookResult).toHaveBeenCalledTimes(1);
    expect(quickLookResult).toHaveBeenCalledWith(props.sortedResults[0], { toggle: false });

    window.dispatchEvent(new Event('tools3000:triggerQuickLook'));
    expect(quickLookResult).toHaveBeenCalledTimes(2);
    expect(quickLookResult).toHaveBeenLastCalledWith(props.sortedResults[0]);
  });

  it('uses Alt+P as default previewShortcut without colliding with global Alt+Space Toggle Search or F3 Pin Paste (#105)', () => {
    const quickLookResult = vi.fn();
    const props = createProps({ isComposing: false, quickLookResult });
    renderHook(() => useSearchKeyboard(props));

    // 默认快捷键为 Alt+P，按 Alt+Space 必须放行给全局 Toggle Search 关闭搜索窗，按 F3 放行给 Pin Paste
    const f3Evt = new KeyboardEvent('keydown', { key: 'F3', code: 'F3', bubbles: true, cancelable: true });
    window.dispatchEvent(f3Evt);
    expect(quickLookResult).not.toHaveBeenCalled();

    const altSpaceEvt = new KeyboardEvent('keydown', {
      key: ' ',
      code: 'Space',
      altKey: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(altSpaceEvt);
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(altSpaceEvt.defaultPrevented).toBe(false);

    const altPEvt = new KeyboardEvent('keydown', {
      key: 'p',
      code: 'KeyP',
      altKey: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(altPEvt);
    expect(quickLookResult).toHaveBeenCalledTimes(1);
    expect(altPEvt.defaultPrevented).toBe(true);
  });

  it('triggers QuickLook using custom previewShortcut and releases default Alt+P when rebound or cleared', () => {
    const quickLookResult = vi.fn();
    const props = createProps({ isComposing: false, quickLookResult, previewShortcut: 'Alt+Q' });
    renderHook(() => useSearchKeyboard(props));

    // 改绑后默认 Alt+P 必须释放，不再被硬编码拦截
    const oldAltPEvt = new KeyboardEvent('keydown', {
      key: 'p',
      code: 'KeyP',
      altKey: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(oldAltPEvt);
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(oldAltPEvt.defaultPrevented).toBe(false);

    const altQEvt = new KeyboardEvent('keydown', { key: 'q', code: 'KeyQ', altKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(altQEvt);
    expect(quickLookResult).toHaveBeenCalledTimes(1);
    expect(altQEvt.defaultPrevented).toBe(true);
  });

  it('falls back to hide() on empty search window only when fallbackMinimizeIfEmpty is set', () => {
    const quickLookResult = vi.fn();
    const hide = vi.fn();
    const props = createProps({ isComposing: false, sortedResults: [], quickLookResult, hide });
    renderHook(() => useSearchKeyboard(props));

    // 不同键（如自定义 F3）无结果时绝不误关搜索窗
    window.dispatchEvent(new CustomEvent('tools3000:triggerQuickLook'));
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(hide).not.toHaveBeenCalled();

    // 同键（如默认 Alt+Space 与 Toggle Search 重合）且无结果时，平滑回退收起搜索窗
    window.dispatchEvent(
      new CustomEvent('tools3000:triggerQuickLook', { detail: { fallbackMinimizeIfEmpty: true } }),
    );
    expect(quickLookResult).not.toHaveBeenCalled();
    expect(hide).toHaveBeenCalledTimes(1);
  });
});
