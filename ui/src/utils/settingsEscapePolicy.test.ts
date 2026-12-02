// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  evaluateSettingsEscapeAction,
  hasBlockingSettingsOverlay,
  isEditableTextTarget,
  isEscapeKeyEvent,
} from './settingsEscapePolicy';
import {
  acquireHotkeyPause,
  getHotkeyPauseRefCount,
  releaseHotkeyPause,
} from './hotkeyPauseCoordinator';

function dispatchKeyDown(target: EventTarget, init: KeyboardEventInit & { keyCode?: number }): KeyboardEvent {
  const event = new KeyboardEvent('keydown', {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  if (typeof init.keyCode === 'number') {
    Object.defineProperty(event, 'keyCode', { value: init.keyCode });
  }
  target.dispatchEvent(event);
  return event;
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

describe('settingsEscapePolicy', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    while (getHotkeyPauseRefCount() > 0) {
      releaseHotkeyPause();
    }
  });

  it('accepts only plain non-repeating, non-IME Escape key events', () => {
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape' }))).toBe(true);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Enter' }))).toBe(false);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape', ctrlKey: true }))).toBe(false);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape', altKey: true }))).toBe(false);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape', shiftKey: true }))).toBe(false);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape', metaKey: true }))).toBe(false);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape', repeat: true }))).toBe(false);
    expect(isEscapeKeyEvent(new KeyboardEvent('keydown', { key: 'Escape', isComposing: true }))).toBe(false);

    const imeProcess = new KeyboardEvent('keydown', { key: 'Escape' });
    Object.defineProperty(imeProcess, 'keyCode', { value: 229 });
    expect(isEscapeKeyEvent(imeProcess)).toBe(false);
  });

  it('identifies editable text inputs while excluding non-text controls', () => {
    const textInput = document.createElement('input');
    textInput.type = 'text';
    expect(isEditableTextTarget(textInput)).toBe(true);

    const searchInput = document.createElement('input');
    searchInput.type = 'search';
    expect(isEditableTextTarget(searchInput)).toBe(true);

    const numberInput = document.createElement('input');
    numberInput.type = 'number';
    expect(isEditableTextTarget(numberInput)).toBe(true);

    const readonlyInput = document.createElement('input');
    readonlyInput.type = 'text';
    readonlyInput.readOnly = true;
    expect(isEditableTextTarget(readonlyInput)).toBe(false);

    const checkbox = document.createElement('input');
    checkbox.type = 'checkbox';
    expect(isEditableTextTarget(checkbox)).toBe(false);

    const range = document.createElement('input');
    range.type = 'range';
    expect(isEditableTextTarget(range)).toBe(false);

    const textarea = document.createElement('textarea');
    expect(isEditableTextTarget(textarea)).toBe(true);

    const editableDiv = document.createElement('div');
    editableDiv.setAttribute('contenteditable', 'true');
    expect(isEditableTextTarget(editableDiv)).toBe(true);

    const button = document.createElement('button');
    expect(isEditableTextTarget(button)).toBe(false);
  });

  it('detects explicit modals, hotkey recording locks, and open overlay DOM roles', () => {
    expect(hasBlockingSettingsOverlay(document, false, 0)).toBe(false);
    expect(hasBlockingSettingsOverlay(document, true, 0)).toBe(true);
    expect(hasBlockingSettingsOverlay(document, false, 1)).toBe(true);

    const menu = document.createElement('div');
    menu.setAttribute('role', 'menu');
    document.body.appendChild(menu);
    expect(hasBlockingSettingsOverlay(document, false, 0)).toBe(true);
    menu.remove();

    const listbox = document.createElement('div');
    listbox.setAttribute('role', 'listbox');
    document.body.appendChild(listbox);
    expect(hasBlockingSettingsOverlay(document, false, 0)).toBe(true);
    listbox.remove();

    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    document.body.appendChild(dialog);
    expect(hasBlockingSettingsOverlay(document, false, 0)).toBe(true);
    dialog.remove();

    const recorder = document.createElement('div');
    recorder.className = 'hotkey-recorder--recording';
    document.body.appendChild(recorder);
    expect(hasBlockingSettingsOverlay(document, false, 0)).toBe(true);
  });

  it('closes settings on Escape in normal browsing, blurs text input first, and yields to child listeners registered later', async () => {
    const closeWindow = vi.fn();

    const onAppEscape = (e: KeyboardEvent) => {
      if (!isEscapeKeyEvent(e)) return;
      const blockedBeforeDispatch = hasBlockingSettingsOverlay(document, false, getHotkeyPauseRefCount());
      const activeEl = document.activeElement;
      queueMicrotask(() => {
        const action = evaluateSettingsEscapeAction({
          defaultPrevented: e.defaultPrevented,
          blockedBeforeDispatch,
          activeElement: activeEl,
        });
        if (action === 'blur-editable' && activeEl instanceof HTMLElement) {
          activeEl.blur();
          return;
        }
        if (action === 'close-window') {
          closeWindow();
        }
      });
    };

    window.addEventListener('keydown', onAppEscape);

    try {
      // 1. 子组件后挂载的 window keydown 消费 Escape（如 HistoryPage 二次确认态），绝不误关设置窗
      let childActive = true;
      const onChildEscape = (e: KeyboardEvent) => {
        if (childActive && e.key === 'Escape') {
          e.preventDefault();
          childActive = false;
        }
      };
      window.addEventListener('keydown', onChildEscape);
      dispatchKeyDown(window, { key: 'Escape' });
      await flushMicrotasks();
      expect(childActive).toBe(false);
      expect(closeWindow).not.toHaveBeenCalled();
      window.removeEventListener('keydown', onChildEscape);

      // 2. 快捷键录制态（hotkeyPauseRefCount > 0）绝不误关设置窗
      acquireHotkeyPause();
      dispatchKeyDown(window, { key: 'Escape' });
      await flushMicrotasks();
      expect(closeWindow).not.toHaveBeenCalled();
      releaseHotkeyPause();

      // 3. 焦点在普通文本输入框时，首次 Escape 仅失焦，二次 Escape 关闭设置窗
      const input = document.createElement('input');
      input.type = 'text';
      document.body.appendChild(input);
      input.focus();
      expect(document.activeElement).toBe(input);

      dispatchKeyDown(input, { key: 'Escape' });
      await flushMicrotasks();
      expect(document.activeElement).not.toBe(input);
      expect(closeWindow).not.toHaveBeenCalled();

      dispatchKeyDown(window, { key: 'Escape' });
      await flushMicrotasks();
      expect(closeWindow).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', onAppEscape);
    }
  });
});
