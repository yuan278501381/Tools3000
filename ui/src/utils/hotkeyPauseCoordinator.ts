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
  /** 是否允许原生录键通道捕获单按 Win 键与 Ctrl+Shift+Esc / Alt+Tab 等系统动作组合键 */
  allowSystemCombos?: boolean;
}

let activePauseCount = 0;
let activeNativeCaptureCount = 0;
let activeSystemCombosCount = 0;
let backendPaused = false;
let backendNativeCapture = false;
let backendSystemCombos = false;

function buildPausePayload(nativeCapture: boolean, allowSystemCombos: boolean): Record<string, boolean> {
  if (nativeCapture && allowSystemCombos) {
    return { paused: true, nativeCapture: true, allowSystemCombos: true };
  }
  if (nativeCapture) {
    return { paused: true, nativeCapture: true };
  }
  return { paused: true };
}

export function acquireHotkeyPause(options?: HotkeyPauseOptions): void {
  const wantNative = Boolean(options?.nativeCapture);
  const wantSystemCombos = wantNative && Boolean(options?.allowSystemCombos);
  activePauseCount += 1;
  if (wantNative) {
    activeNativeCaptureCount += 1;
  }
  if (wantSystemCombos) {
    activeSystemCombosCount += 1;
  }
  const nextNative = activeNativeCaptureCount > 0;
  const nextSystemCombos = nextNative && activeSystemCombosCount > 0;
  if (!backendPaused || nextNative !== backendNativeCapture || nextSystemCombos !== backendSystemCombos) {
    backendPaused = true;
    backendNativeCapture = nextNative;
    backendSystemCombos = nextSystemCombos;
    void bridgeRequest('hotkey.setPaused', buildPausePayload(nextNative, nextSystemCombos)).catch(() => {});
  }
}

export function releaseHotkeyPause(options?: HotkeyPauseOptions): void {
  const hadNative = Boolean(options?.nativeCapture);
  const hadSystemCombos = hadNative && Boolean(options?.allowSystemCombos);
  if (hadNative && activeNativeCaptureCount > 0) {
    activeNativeCaptureCount -= 1;
  }
  if (hadSystemCombos && activeSystemCombosCount > 0) {
    activeSystemCombosCount -= 1;
  }
  if (activePauseCount <= 0) {
    activePauseCount = 0;
    activeNativeCaptureCount = 0;
    activeSystemCombosCount = 0;
    return;
  }
  activePauseCount -= 1;
  if (activePauseCount === 0) {
    activeNativeCaptureCount = 0;
    activeSystemCombosCount = 0;
    queueMicrotask(() => {
      if (activePauseCount === 0 && backendPaused) {
        backendPaused = false;
        backendNativeCapture = false;
        backendSystemCombos = false;
        void bridgeRequest('hotkey.setPaused', { paused: false }).catch(() => {});
      }
    });
    return;
  }
  const nextNative = activeNativeCaptureCount > 0;
  const nextSystemCombos = nextNative && activeSystemCombosCount > 0;
  if (backendPaused && (nextNative !== backendNativeCapture || nextSystemCombos !== backendSystemCombos)) {
    queueMicrotask(() => {
      const currentNative = activeNativeCaptureCount > 0;
      const currentSystemCombos = currentNative && activeSystemCombosCount > 0;
      if (
        activePauseCount > 0 &&
        backendPaused &&
        (currentNative !== backendNativeCapture || currentSystemCombos !== backendSystemCombos)
      ) {
        backendNativeCapture = currentNative;
        backendSystemCombos = currentSystemCombos;
        void bridgeRequest('hotkey.setPaused', buildPausePayload(currentNative, currentSystemCombos)).catch(() => {});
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
  activeSystemCombosCount = 0;
  backendPaused = false;
  backendNativeCapture = false;
  backendSystemCombos = false;
}
