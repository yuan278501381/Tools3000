/* ─────────────────────────────────────────────────────────────────────────────
 * hotkeyPauseCoordinator — 全局快捷键录制静音锁引用计数协调器
 *
 * 设计目标:
 *   - 解决用户从快捷键录入框 A 直接点击录入框 B 时，A 的 blur / mousedown-outside
 *     异步发送 `hotkey.setPaused({ paused: false })` 覆盖 B 的静音锁的问题。
 *   - 计数从 0 -> 1 且后端尚未静音时立即发送 `hotkey.setPaused({ paused: true })`；
 *   - 计数归 0 时通过微任务队列确认同一事件周期内无新录入框接管且仍为 0，才发送
 *     `hotkey.setPaused({ paused: false })`。
 * ───────────────────────────────────────────────────────────────────────────── */

import { bridgeRequest } from '../hooks/useBridge';

export interface HotkeyPauseOptions {
  /** 是否同步开启底层 WH_KEYBOARD_LL 原生录键通道（用于捕获 Win+V / Win+E / Win+Shift+S 等系统保留键） */
  nativeCapture?: boolean;
}

let activePauseCount = 0;
let activeNativeCaptureCount = 0;
let backendPaused = false;
let backendNativeCapture = false;

export function acquireHotkeyPause(options?: HotkeyPauseOptions): void {
  const wantNative = Boolean(options?.nativeCapture);
  activePauseCount += 1;
  if (wantNative) {
    activeNativeCaptureCount += 1;
  }
  const nextNative = activeNativeCaptureCount > 0;
  if (!backendPaused || nextNative !== backendNativeCapture) {
    backendPaused = true;
    backendNativeCapture = nextNative;
    const payload = nextNative ? { paused: true, nativeCapture: true } : { paused: true };
    void bridgeRequest('hotkey.setPaused', payload).catch(() => {});
  }
}

export function releaseHotkeyPause(options?: HotkeyPauseOptions): void {
  const hadNative = Boolean(options?.nativeCapture);
  if (hadNative && activeNativeCaptureCount > 0) {
    activeNativeCaptureCount -= 1;
  }
  if (activePauseCount <= 0) {
    activePauseCount = 0;
    activeNativeCaptureCount = 0;
    return;
  }
  activePauseCount -= 1;
  if (activePauseCount === 0) {
    activeNativeCaptureCount = 0;
    queueMicrotask(() => {
      if (activePauseCount === 0 && backendPaused) {
        backendPaused = false;
        backendNativeCapture = false;
        void bridgeRequest('hotkey.setPaused', { paused: false }).catch(() => {});
      }
    });
    return;
  }
  const nextNative = activeNativeCaptureCount > 0;
  if (backendPaused && nextNative !== backendNativeCapture) {
    queueMicrotask(() => {
      const currentNative = activeNativeCaptureCount > 0;
      if (activePauseCount > 0 && backendPaused && currentNative !== backendNativeCapture) {
        backendNativeCapture = currentNative;
        const payload = currentNative ? { paused: true, nativeCapture: true } : { paused: true };
        void bridgeRequest('hotkey.setPaused', payload).catch(() => {});
      }
    });
  }
}

export function getHotkeyPauseRefCount(): number {
  return activePauseCount;
}

/** 仅供单元测试隔离重置协调器内部状态 */
export function resetHotkeyPauseCoordinatorForTest(): void {
  activePauseCount = 0;
  activeNativeCaptureCount = 0;
  backendPaused = false;
  backendNativeCapture = false;
}
