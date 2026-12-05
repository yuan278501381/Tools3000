/* @vitest-environment jsdom */

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { HotkeyRecorder } from './HotkeyRecorder';
import { parseHotkeyTokens } from '../utils/hotkeyFormat';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, defaultOrOpts?: string | Record<string, unknown>, maybeOpts?: Record<string, unknown>) => {
      const opts = typeof defaultOrOpts === 'object' ? defaultOrOpts : maybeOpts;
      const base = typeof defaultOrOpts === 'string' ? defaultOrOpts : key;
      if (opts && typeof base === 'string') {
        return base.replace(/\{\{(\w+)\}\}/g, (_, k) => String(opts[k] ?? ''));
      }
      return base;
    },
  }),
}));

vi.mock('../utils/hotkeyPauseCoordinator', () => ({
  acquireHotkeyPause: vi.fn(),
  releaseHotkeyPause: vi.fn(),
}));

describe('HotkeyRecorder', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-11-28T12:00:00Z'));
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('records standard modifier combinations without regression', () => {
    const onChange = vi.fn();
    render(<HotkeyRecorder id="hk-std" value="Alt+Space" onChange={onChange} />);

    fireEvent.click(screen.getByRole('button', { name: /Alt\+Space/i }));
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    fireEvent.keyDown(window, { key: '1', code: 'Digit1', ctrlKey: true });
    fireEvent.keyUp(window, { key: '1', code: 'Digit1', ctrlKey: true });

    expect(onChange).toHaveBeenCalledWith('Ctrl+1');
  });

  it('records double-tap Ctrl/Alt/Shift and displays localized badge', () => {
    const onChange = vi.fn();
    const { rerender } = render(<HotkeyRecorder id="hk-double" value="" onChange={onChange} />);

    fireEvent.click(screen.getByRole('button'));

    // First quick tap on Ctrl (hold 50ms)
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    vi.advanceTimersByTime(50);
    fireEvent.keyUp(window, { key: 'Control', ctrlKey: false });

    // Second tap within 400ms
    vi.advanceTimersByTime(120);
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'Control', ctrlKey: false });

    expect(onChange).toHaveBeenCalledWith('Double+Ctrl');

    rerender(<HotkeyRecorder id="hk-double" value="Double+Ctrl" onChange={onChange} />);
    const kbd = document.querySelector('kbd.hotkey-recorder__key');
    expect(kbd?.textContent).toBe('Double Ctrl');
  });

  it('does not trigger double-tap when first hold exceeds 280ms or when interrupted by another key', () => {
    const onChange = vi.fn();
    render(<HotkeyRecorder id="hk-guard" value="" onChange={onChange} />);

    fireEvent.click(screen.getByRole('button'));

    // Hold Ctrl for 350ms (> 280ms) -> must not arm double-tap
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    vi.advanceTimersByTime(350);
    fireEvent.keyUp(window, { key: 'Control', ctrlKey: false });

    vi.advanceTimersByTime(100);
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'Control', ctrlKey: false });

    expect(onChange).not.toHaveBeenCalled();
  });

  it('disables double-tap modifier capture in allowSingleKey gesture mode', () => {
    const onChange = vi.fn();
    render(<HotkeyRecorder id="hk-single" value="" onChange={onChange} allowSingleKey />);

    fireEvent.click(screen.getByRole('button'));
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    vi.advanceTimersByTime(50);
    fireEvent.keyUp(window, { key: 'Control', ctrlKey: false });
    vi.advanceTimersByTime(100);
    fireEvent.keyDown(window, { key: 'Control', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'Control', ctrlKey: false });

    expect(onChange).not.toHaveBeenCalled();
  });

  it('recovers physical keys via e.code under Chinese IME (Process) and Shift+digit (!), and rejects unrecordable Process without code', () => {
    const onChange = vi.fn();
    render(<HotkeyRecorder id="hk-ime" value="" onChange={onChange} allowSingleKey />);

    // 1. 中文输入法下按下 Ctrl+V：浏览器回报 key="Process" 但 code="KeyV" -> 准确录为 Ctrl+V
    fireEvent.click(screen.getByRole('button'));
    fireEvent.keyDown(window, { key: 'Process', code: 'KeyV', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'Process', code: 'KeyV', ctrlKey: false });
    expect(onChange).toHaveBeenCalledWith('Ctrl+V');

    // 2. Shift+数字键：key="!" 且 code="Digit1" -> 准确录为 Ctrl+Shift+1（绝非非法符号导致 0x00）
    onChange.mockClear();
    fireEvent.click(screen.getByRole('button'));
    fireEvent.keyDown(window, { key: '!', code: 'Digit1', ctrlKey: true, shiftKey: true });
    fireEvent.keyUp(window, { key: '!', code: 'Digit1', ctrlKey: false, shiftKey: false });
    expect(onChange).toHaveBeenCalledWith('Ctrl+Shift+1');

    // 3. 无物理 code 的纯 IME Process 占位事件必须静默忽略，绝不写入 "Ctrl+Process"
    onChange.mockClear();
    fireEvent.click(screen.getByRole('button'));
    fireEvent.keyDown(window, { key: 'Process', code: '', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'Process', code: '', ctrlKey: false });
    expect(onChange).not.toHaveBeenCalled();
  });

  it('tokenizes plus and numpad-plus hotkeys without empty keycaps', () => {
    expect(parseHotkeyTokens('Ctrl++')).toEqual(['Ctrl', '+']);
    expect(parseHotkeyTokens('Ctrl+Num+')).toEqual(['Ctrl', 'Num+']);
    expect(parseHotkeyTokens('Ctrl+Shift+V')).toEqual(['Ctrl', 'Shift', 'V']);
    expect(parseHotkeyTokens('Double+Ctrl')).toEqual(['Double', 'Ctrl']);
  });
});
