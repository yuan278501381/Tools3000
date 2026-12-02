/* ─────────────────────────────────────────────────────────────────────────────
 * settingsEscapePolicy.ts — 设置窗口分层 Escape 退出策略（单一事实源）
 *
 * 交互层级：
 *   1. 忽略修饰键、长按连发与 IME 组字态 Escape；
 *   2. 任何打开的弹窗/对话框/下拉菜单/快捷键录制态或同轮已被子组件消费的 Escape 绝不关窗；
 *   3. 焦点位于可编辑文本输入控件时，首次 Escape 仅失焦退出编辑态，防止误关丢失草稿；
 *   4. 其余常规浏览态下，单次 Escape 立即优雅关闭设置窗口（与右上角关闭按钮语义完全一致）。
 * ───────────────────────────────────────────────────────────────────────────── */

const EDITABLE_INPUT_TYPES = new Set([
  'text',
  'search',
  'url',
  'email',
  'password',
  'number',
  'tel',
]);

export const BLOCKING_SETTINGS_OVERLAY_SELECTOR = [
  '[role="dialog"]',
  '[role="alertdialog"]',
  '[aria-modal="true"]',
  '[role="listbox"]',
  '[role="menu"]',
  '.hotkey-recorder--recording',
].join(', ');

export type SettingsEscapeAction = 'ignore' | 'blur-editable' | 'close-window';

/** 判断键盘事件是否为纯净的单次非组字 Escape 按键 */
export function isEscapeKeyEvent(event: KeyboardEvent): boolean {
  if (event.key !== 'Escape') return false;
  if (event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return false;
  if (event.repeat) return false;
  if (event.isComposing || event.keyCode === 229) return false;
  return true;
}

/** 判断目标节点是否为可编辑文本输入控件（排除开关/滑块/单选框等非文本表单项） */
export function isEditableTextTarget(target: EventTarget | null): target is HTMLElement {
  if (!(target instanceof HTMLElement)) return false;
  if (target instanceof HTMLTextAreaElement) {
    return !target.readOnly && !target.disabled;
  }
  if (target instanceof HTMLInputElement) {
    if (target.readOnly || target.disabled) return false;
    const normalizedType = (target.type || 'text').toLowerCase();
    return EDITABLE_INPUT_TYPES.has(normalizedType);
  }
  if (target.isContentEditable) return true;
  const contentEditableAttr = target.getAttribute('contenteditable');
  return contentEditableAttr !== null && contentEditableAttr.toLowerCase() !== 'false';
}

/** 检测当前是否存在应先吸收 Escape 的模态浮层、下拉菜单或快捷键录制会话 */
export function hasBlockingSettingsOverlay(
  doc: Document,
  explicitModalOpen: boolean,
  hotkeyPauseCount: number,
): boolean {
  if (explicitModalOpen || hotkeyPauseCount > 0) {
    return true;
  }
  return doc.querySelector(BLOCKING_SETTINGS_OVERLAY_SELECTOR) !== null;
}

export interface EvaluateSettingsEscapeParams {
  defaultPrevented: boolean;
  blockedBeforeDispatch: boolean;
  activeElement: EventTarget | null;
}

/** 根据同步派发后的消费状态与前置上下文快照，裁决设置窗口 Escape 动作 */
export function evaluateSettingsEscapeAction({
  defaultPrevented,
  blockedBeforeDispatch,
  activeElement,
}: EvaluateSettingsEscapeParams): SettingsEscapeAction {
  if (defaultPrevented || blockedBeforeDispatch) {
    return 'ignore';
  }
  if (isEditableTextTarget(activeElement)) {
    return 'blur-editable';
  }
  return 'close-window';
}
