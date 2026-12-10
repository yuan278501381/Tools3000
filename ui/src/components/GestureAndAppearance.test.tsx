/* @vitest-environment jsdom */

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { GestureStrokePreview } from './GestureStrokePreview';
import { GestureDrawCanvas } from './GestureDrawCanvas';
import { GestureEditorModal } from './GestureEditorModal';
import { assembleGestureCode } from './gestureModel';
import { GeneralPage } from '../pages/GeneralPage';
import * as bridge from '../hooks/useBridge';

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>();
  return {
    ...actual,
    useTranslation: () => ({
      t: (key: string, fallbackOrOpts?: string | { defaultValue?: string }) => {
        if (typeof fallbackOrOpts === 'string') return fallbackOrOpts;
        if (fallbackOrOpts && typeof fallbackOrOpts.defaultValue === 'string') {
          return fallbackOrOpts.defaultValue;
        }
        return key;
      },
      i18n: {
        language: 'en',
        changeLanguage: vi.fn(),
      },
    }),
  };
});

vi.mock('sonner', () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
    loading: vi.fn(),
  },
}));

describe('U-06 GestureStrokePreview & GestureDrawCanvas Regression Suite', () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('renders dedicated vector wheel badge for WheelUp / TopEdge+WheelDown without fake polyline strokes', () => {
    const { container, rerender } = render(<GestureStrokePreview code="WheelUp" />);

    const wheelRoot = container.querySelector('[data-gesture-kind="wheel"]');
    expect(wheelRoot).not.toBeNull();
    expect(wheelRoot?.getAttribute('data-wheel-dir')).toBe('up');
    expect(wheelRoot?.getAttribute('data-gesture-edge')).toBe('none');
    expect(container.querySelector('.gesture-stroke-preview__stroke')).toBeNull();
    expect(container.querySelector('.gesture-stroke-preview__edge-pill')).toBeNull();

    rerender(<GestureStrokePreview code="TopEdge+WheelDown" />);
    const edgeWheelRoot = container.querySelector('[data-gesture-kind="wheel"]');
    expect(edgeWheelRoot).not.toBeNull();
    expect(edgeWheelRoot?.getAttribute('data-wheel-dir')).toBe('down');
    expect(edgeWheelRoot?.getAttribute('data-gesture-edge')).toBe('top');
    expect(container.querySelector('.gesture-stroke-preview__edge-pill')?.textContent).toContain('Top');
    expect(container.querySelector('.gesture-stroke-preview__stroke')).toBeNull();
  });

  it('renders directional strokes with edge pill and falls back cleanly on unknown tokens', () => {
    const { container, rerender } = render(<GestureStrokePreview code="RightEdge+X1+U-R" />);
    const strokeRoot = container.querySelector('[data-gesture-kind="stroke"]');
    expect(strokeRoot).not.toBeNull();
    expect(strokeRoot?.getAttribute('data-gesture-edge')).toBe('right');
    expect(container.querySelector('.gesture-stroke-preview__stroke')).not.toBeNull();
    expect(container.querySelector('.gesture-stroke-preview__edge-pill')?.textContent).toContain('Right');

    rerender(<GestureStrokePreview code="BogusToken" />);
    expect(container.querySelector('[data-gesture-kind="fallback"]')).not.toBeNull();
    expect(container.querySelector('.gesture-stroke-preview__stroke')).toBeNull();
  });

  it('records pure global gesture even when pointer starts within left 2.5% of canvas in default Global mode, and only emits Edge prefix when explicitly selected', () => {
    const onChange = vi.fn();
    const { container, rerender } = render(<GestureDrawCanvas value="" onChange={onChange} />);

    const globalPill = container.querySelector('[data-edge-option="none"]') as HTMLButtonElement;
    const leftEdgePill = container.querySelector('[data-edge-option="left"]') as HTMLButtonElement;
    const topEdgePill = container.querySelector('[data-edge-option="top"]') as HTMLButtonElement;
    const pad = container.querySelector('.gesture-draw-pad') as HTMLDivElement;

    expect(globalPill.getAttribute('aria-checked')).toBe('true');
    expect(pad.getAttribute('data-active-edge')).toBe('none');
    expect(container.querySelector('[data-testid^="edge-sensor-"]')).toBeNull();

    vi.spyOn(pad, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 400,
      bottom: 240,
      width: 400,
      height: 240,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    // 在画板最左侧 (x=10 -> 2.5%) 且靠顶部 (y=18 -> 7.5%) 按下右键向右划动
    fireEvent.pointerDown(pad, { clientX: 10, clientY: 18, button: 2, pointerId: 1 });
    fireEvent.pointerMove(pad, { clientX: 60, clientY: 19, button: 2, pointerId: 1 });
    fireEvent.pointerMove(pad, { clientX: 130, clientY: 20, button: 2, pointerId: 1 });
    fireEvent.pointerUp(pad, { clientX: 130, clientY: 20, button: 2, pointerId: 1 });

    // 默认 Global 模式下必须 100% 录为纯正 'R'，绝不静默篡改为 'LeftEdge+R' 或 'TopEdge+R'
    expect(onChange).toHaveBeenLastCalledWith('R');

    // 用户主动切换到 Left Edge 模式：渲染左侧高对比度虚线感应带并录制为 'LeftEdge+R'
    fireEvent.click(leftEdgePill);
    expect(leftEdgePill.getAttribute('aria-checked')).toBe('true');
    expect(screen.getByTestId('edge-sensor-left')).toBeDefined();

    fireEvent.pointerDown(pad, { clientX: 200, clientY: 120, button: 2, pointerId: 2 });
    fireEvent.pointerMove(pad, { clientX: 260, clientY: 120, button: 2, pointerId: 2 });
    fireEvent.pointerMove(pad, { clientX: 320, clientY: 120, button: 2, pointerId: 2 });
    fireEvent.pointerUp(pad, { clientX: 320, clientY: 120, button: 2, pointerId: 2 });

    expect(onChange).toHaveBeenLastCalledWith('LeftEdge+R');

    // 切换到 Top Edge 模式并滚动鼠标滚轮向下 -> 录制为 'TopEdge+WheelDown'
    rerender(<GestureDrawCanvas value="" onChange={onChange} />);
    fireEvent.click(topEdgePill);
    expect(screen.getByTestId('edge-sensor-top')).toBeDefined();
    fireEvent.wheel(pad, { deltaY: 100 });
    expect(onChange).toHaveBeenLastCalledWith('TopEdge+WheelDown');

    // 验证当外部传入无显式触发前缀的默认右键编码 (如 'D') 时，不被旧 triggerMode 污染为 Middle Click
    rerender(<GestureDrawCanvas value="" onChange={onChange} />);
    const middlePill = container.querySelector('[data-trigger-option="middle"]') as HTMLButtonElement;
    const rightPill = container.querySelector('[data-trigger-option="right"]') as HTMLButtonElement;
    fireEvent.click(middlePill);
    expect(middlePill.getAttribute('aria-checked')).toBe('true');

    rerender(<GestureDrawCanvas value="D" onChange={onChange} />);
    expect(rightPill.getAttribute('aria-checked')).toBe('true');
    expect(middlePill.getAttribute('aria-checked')).toBe('false');
  });

  it('keeps gestureCode empty without invalid-track errors when preselecting Top Edge + Middle Click in GestureEditorModal, then emits TopEdge+Middle+R on swipe', async () => {
    expect(assembleGestureCode({ edge: 'top', triggerButton: 'middle', bareCode: '' })).toBe('');

    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue({ success: true });
    const onSave = vi.fn();
    const onClose = vi.fn();

    render(<GestureEditorModal onSave={onSave} onClose={onClose} />);

    const topEdgePill = document.body.querySelector('[data-edge-option="top"]') as HTMLButtonElement;
    const middlePill = document.body.querySelector('[data-trigger-option="middle"]') as HTMLButtonElement;
    const pad = document.body.querySelector('.gesture-draw-pad') as HTMLDivElement;

    expect(topEdgePill).not.toBeNull();
    expect(middlePill).not.toBeNull();
    expect(pad).not.toBeNull();

    // Preselect Top Edge + Middle Click before drawing any stroke
    fireEvent.click(topEdgePill);
    fireEvent.click(middlePill);

    expect(topEdgePill.getAttribute('aria-checked')).toBe('true');
    expect(middlePill.getAttribute('aria-checked')).toBe('true');
    expect(document.body.textContent ?? '').not.toContain('Invalid gesture track');
    expect(document.body.textContent ?? '').not.toContain('gestureEditor.recognizedGesture');
    expect(document.body.querySelector('.gesture-draw-badge')).toBeNull();

    vi.spyOn(pad, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 400,
      bottom: 240,
      width: 400,
      height: 240,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    // Swipe right on canvas -> emits 'TopEdge+Middle+R' cleanly
    fireEvent.pointerDown(pad, { clientX: 60, clientY: 100, button: 1, pointerId: 11 });
    fireEvent.pointerMove(pad, { clientX: 130, clientY: 100, button: 1, pointerId: 11 });
    fireEvent.pointerMove(pad, { clientX: 210, clientY: 100, button: 1, pointerId: 11 });
    fireEvent.pointerUp(pad, { clientX: 210, clientY: 100, button: 1, pointerId: 11 });

    expect(document.body.textContent ?? '').toContain('gestureEditor.recognizedGesture');
    expect(document.body.querySelector('.gesture-draw-badge')).not.toBeNull();

    // Fill action name if empty; SendKeys without hotkey must stay blocked (Issue #78 0x00 prevention)
    const inputs = Array.from(document.body.querySelectorAll<HTMLInputElement>('input'));
    const nameInput = inputs[0];
    if (nameInput && !nameInput.value.trim()) {
      fireEvent.change(nameInput, { target: { value: 'Next Track' } });
    }

    const buttons = Array.from(document.body.querySelectorAll<HTMLButtonElement>('button'));
    const saveBtn = buttons.find((b) => b.textContent?.includes('common.save'));
    expect(saveBtn).toBeDefined();
    expect(saveBtn?.disabled).toBe(true);

    // Record a valid hotkey into HotkeyRecorder -> Save button unlocks and persists cleanly
    const hotkeyBtn = document.getElementById('gesture-hotkey-recorder') as HTMLButtonElement | null;
    expect(hotkeyBtn).not.toBeNull();
    fireEvent.click(hotkeyBtn!);
    fireEvent.keyDown(window, { key: 'ArrowRight', code: 'ArrowRight', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'ArrowRight', code: 'ArrowRight', ctrlKey: false });

    expect(saveBtn?.disabled).toBe(false);
    fireEvent.click(saveBtn!);

    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave.mock.calls[0]?.[0]?.gestureCode).toBe('TOPEDGE+MIDDLE+R');
    expect(onSave.mock.calls[0]?.[0]?.action?.keyStroke).toBe('Ctrl+Right');
  });

  it('clears stale preset description when customizing a gesture action and supports explicit custom descriptions (#150)', async () => {
    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue({ success: true });

    const presetMapping = {
      id: 'm_close_tab',
      gestureCode: 'D-R',
      enabled: true,
      action: {
        type: 0,
        name: '关闭标签页',
        description: '关闭当前标签页或文档',
        keyStroke: 'Ctrl+W',
      },
    };

    // Case 1: 修改手势名称或快捷键且未手动改说明 -> 自动清除旧预设说明，避免列表下方残留错位旧说明
    const onSave1 = vi.fn();
    const { unmount } = render(
      <GestureEditorModal initial={presetMapping} onSave={onSave1} onClose={vi.fn()} />,
    );

    const inputs1 = Array.from(document.body.querySelectorAll<HTMLInputElement>('input[type="text"], input:not([type])'));
    const nameInput1 = inputs1[0];
    const descInput1 = inputs1[1];
    expect(nameInput1).toBeDefined();
    expect(descInput1).toBeDefined();
    expect(descInput1.value).toBe('Close current tab or document');

    fireEvent.change(nameInput1, { target: { value: 'Save Document' } });
    expect(descInput1.value).toBe('');

    const saveBtn1 = Array.from(document.body.querySelectorAll<HTMLButtonElement>('button')).find(
      (b) => b.textContent?.includes('common.save'),
    );
    expect(saveBtn1).toBeDefined();
    fireEvent.click(saveBtn1!);

    expect(onSave1).toHaveBeenCalledTimes(1);
    expect(onSave1.mock.calls[0]?.[0]?.action?.name).toBe('Save Document');
    expect(onSave1.mock.calls[0]?.[0]?.action?.description).toBe('');
    unmount();

    // Case 1b: 不改名称，仅修改快捷键 -> 同样自动清空旧预设说明，防止错位
    const onSave1b = vi.fn();
    const view1b = render(
      <GestureEditorModal initial={presetMapping} onSave={onSave1b} onClose={vi.fn()} />,
    );
    const inputs1b = Array.from(document.body.querySelectorAll<HTMLInputElement>('input[type="text"], input:not([type])'));
    const descInput1b = inputs1b[1];
    expect(descInput1b.value).toBe('Close current tab or document');
    const hotkeyBtn1b = document.getElementById('gesture-hotkey-recorder') as HTMLButtonElement | null;
    expect(hotkeyBtn1b).not.toBeNull();
    fireEvent.click(hotkeyBtn1b!);
    fireEvent.keyDown(window, { key: 's', code: 'KeyS', ctrlKey: true });
    fireEvent.keyUp(window, { key: 's', code: 'KeyS', ctrlKey: false });
    expect(descInput1b.value).toBe('');
    const saveBtn1b = Array.from(document.body.querySelectorAll<HTMLButtonElement>('button')).find(
      (b) => b.textContent?.includes('common.save'),
    );
    fireEvent.click(saveBtn1b!);
    expect(onSave1b).toHaveBeenCalledTimes(1);
    expect(onSave1b.mock.calls[0]?.[0]?.action?.keyStroke).toBe('Ctrl+S');
    expect(onSave1b.mock.calls[0]?.[0]?.action?.description).toBe('');
    view1b.unmount();

    // Case 2: 仅改高级选项而不改动作/名称/说明 -> 完整保留原预设 raw description 以便切换语言实时翻译
    const onSave2 = vi.fn();
    const view2 = render(
      <GestureEditorModal initial={presetMapping} onSave={onSave2} onClose={vi.fn()} />,
    );
    const saveBtn2 = Array.from(document.body.querySelectorAll<HTMLButtonElement>('button')).find(
      (b) => b.textContent?.includes('common.save'),
    );
    fireEvent.click(saveBtn2!);
    expect(onSave2).toHaveBeenCalledTimes(1);
    expect(onSave2.mock.calls[0]?.[0]?.action?.name).toBe('关闭标签页');
    expect(onSave2.mock.calls[0]?.[0]?.action?.description).toBe('关闭当前标签页或文档');
    view2.unmount();

    // Case 3: 用户手动填写自定义说明后再改名称 -> 尊重用户手写说明，不误清空
    const onSave3 = vi.fn();
    const view3 = render(
      <GestureEditorModal initial={presetMapping} onSave={onSave3} onClose={vi.fn()} />,
    );
    const inputs3 = Array.from(document.body.querySelectorAll<HTMLInputElement>('input[type="text"], input:not([type])'));
    const nameInput3 = inputs3[0];
    const descInput3 = inputs3[1];
    fireEvent.change(descInput3, { target: { value: 'Trigger custom workflow' } });
    fireEvent.change(nameInput3, { target: { value: 'My Workflow' } });
    expect(descInput3.value).toBe('Trigger custom workflow');

    const saveBtn3 = Array.from(document.body.querySelectorAll<HTMLButtonElement>('button')).find(
      (b) => b.textContent?.includes('common.save'),
    );
    fireEvent.click(saveBtn3!);
    expect(onSave3).toHaveBeenCalledTimes(1);
    expect(onSave3.mock.calls[0]?.[0]?.action?.name).toBe('My Workflow');
    expect(onSave3.mock.calls[0]?.[0]?.action?.description).toBe('Trigger custom workflow');
    view3.unmount();
  });

  it('supports manual 8-direction builder (V shape DR-UR), live stroke preview, click-without-drag cleanup, blur modifier reset, and non-false-positive D vs DR-UR conflict check', () => {
    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue({ success: true });
    const onChange = vi.fn();
    const { container, rerender } = render(<GestureDrawCanvas value="" onChange={onChange} />);

    // 1. 手动点选 ↘ + ↗ 秒建 V 手势 DR-UR，再点退格回到 DR
    const drBtn = container.querySelector('[data-manual-dir="DR"]') as HTMLButtonElement;
    const urBtn = container.querySelector('[data-manual-dir="UR"]') as HTMLButtonElement;
    const backspaceBtn = container.querySelector('[data-testid="gesture-manual-backspace"]') as HTMLButtonElement;
    expect(drBtn).not.toBeNull();
    expect(urBtn).not.toBeNull();
    expect(backspaceBtn.disabled).toBe(true);

    fireEvent.click(drBtn);
    expect(onChange).toHaveBeenLastCalledWith('DR');
    rerender(<GestureDrawCanvas value="DR" onChange={onChange} />);
    fireEvent.click(urBtn);
    expect(onChange).toHaveBeenLastCalledWith('DR-UR');
    rerender(<GestureDrawCanvas value="DR-UR" onChange={onChange} />);
    fireEvent.click(backspaceBtn);
    expect(onChange).toHaveBeenLastCalledWith('DR');

    // 2. 按住 Alt 后失焦 blur，修饰键自动清零不卡死；原地单击不残留轨迹圆点
    rerender(<GestureDrawCanvas value="" onChange={onChange} />);
    const pad = container.querySelector('.gesture-draw-pad') as HTMLDivElement;
    vi.spyOn(pad, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 400,
      bottom: 240,
      width: 400,
      height: 240,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    fireEvent.keyDown(window, { key: 'Alt' });
    fireEvent(window, new Event('blur'));
    onChange.mockClear();

    fireEvent.pointerDown(pad, { clientX: 120, clientY: 120, button: 2, pointerId: 30 });
    fireEvent.pointerUp(pad, { clientX: 120, clientY: 120, button: 2, pointerId: 30 });
    expect(onChange).not.toHaveBeenCalled();
    expect(container.querySelector('.gesture-draw-svg')).toBeNull();

    // 3. 在画板自然划出 V 形：绘制中显示实时预览徽章，松手输出纯 DR-UR（无残留 Alt+ 前缀）
    fireEvent.pointerDown(pad, { clientX: 80, clientY: 50, button: 2, pointerId: 31 });
    fireEvent.pointerMove(pad, { clientX: 110, clientY: 100, button: 2, pointerId: 31 });
    fireEvent.pointerMove(pad, { clientX: 140, clientY: 150, button: 2, pointerId: 31 });
    expect(container.querySelector('[data-testid="gesture-live-badge"]')).not.toBeNull();
    fireEvent.pointerMove(pad, { clientX: 170, clientY: 100, button: 2, pointerId: 31 });
    fireEvent.pointerUp(pad, { clientX: 200, clientY: 50, button: 2, pointerId: 31 });
    expect(onChange).toHaveBeenLastCalledWith('DR-UR');

    // 4. GestureEditorModal 面对已有 D 手势新建 DR-UR 时绝不误报前缀冲突
    cleanup();
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        existingCodes={['D', 'R']}
        initial={{
          id: 'new-v',
          gestureCode: 'DR-UR',
          enabled: true,
          action: { type: 0, name: 'V Action', keyStroke: 'Ctrl+V' },
        }}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );
    expect(document.body.textContent ?? '').not.toContain('prefixConflict');
    expect(document.body.textContent ?? '').not.toContain('conflictWithPrefix');
  });

  it('records edge middle-click via direct middle click or quick preset chip on GestureDrawCanvas and saves cleanly in GestureEditorModal (Issue #133)', () => {
    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue({ success: true });
    const onChange = vi.fn();
    const { container, rerender } = render(<GestureDrawCanvas value="" onChange={onChange} />);

    const pad = container.querySelector('.gesture-draw-pad') as HTMLDivElement;
    vi.spyOn(pad, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 400,
      bottom: 240,
      width: 400,
      height: 240,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    // 1. 默认 Global 模式下原地轻点中键绝不录制
    fireEvent.pointerDown(pad, { clientX: 180, clientY: 120, button: 1, pointerId: 40 });
    fireEvent.pointerUp(pad, { clientX: 180, clientY: 120, button: 1, pointerId: 40 });
    expect(onChange).not.toHaveBeenCalled();

    // 2. 选定 Top Edge 后直接原地轻点物理中键 -> 录制成 'TopEdge+Middle+Click'
    const topEdgePill = container.querySelector('[data-edge-option="top"]') as HTMLButtonElement;
    fireEvent.click(topEdgePill);
    fireEvent.pointerDown(pad, { clientX: 180, clientY: 120, button: 1, pointerId: 41 });
    fireEvent.pointerUp(pad, { clientX: 182, clientY: 121, button: 1, pointerId: 41 });
    expect(onChange).toHaveBeenLastCalledWith('TopEdge+Middle+Click');

    // 3. 选定 Bottom Edge 且按住 Ctrl 原地轻点中键 -> 录制成 'BottomEdge+Ctrl+Middle+Click'
    onChange.mockClear();
    rerender(<GestureDrawCanvas value="" onChange={onChange} />);
    const bottomEdgePill = container.querySelector('[data-edge-option="bottom"]') as HTMLButtonElement;
    fireEvent.click(bottomEdgePill);
    fireEvent.pointerDown(pad, { clientX: 200, clientY: 120, button: 1, ctrlKey: true, pointerId: 42 });
    fireEvent.pointerUp(pad, { clientX: 200, clientY: 120, button: 1, ctrlKey: true, pointerId: 42 });
    expect(onChange).toHaveBeenLastCalledWith('BottomEdge+Ctrl+Middle+Click');

    // 4. 选定 Top Edge 原地轻点右键绝不录制非法 Click
    onChange.mockClear();
    rerender(<GestureDrawCanvas value="" onChange={onChange} />);
    fireEvent.click(topEdgePill);
    fireEvent.pointerDown(pad, { clientX: 180, clientY: 120, button: 2, pointerId: 43 });
    fireEvent.pointerUp(pad, { clientX: 180, clientY: 120, button: 2, pointerId: 43 });
    expect(onChange).not.toHaveBeenCalled();

    // 5. 选定 Left Edge 后点击预设条「中键单击」快捷胶囊 -> 一键填入 'LeftEdge+Middle+Click'
    const leftEdgePill = container.querySelector('[data-edge-option="left"]') as HTMLButtonElement;
    fireEvent.click(leftEdgePill);
    const presetBtn = container.querySelector('[data-preset-code="LeftEdge+Middle+Click"]') as HTMLButtonElement;
    expect(presetBtn).not.toBeNull();
    fireEvent.click(presetBtn);
    expect(onChange).toHaveBeenLastCalledWith('LeftEdge+Middle+Click');

    // 5.5 Issue #180 回归：GestureStrokePreview 渲染边缘中键单击必须输出专属矢量 click SVG 徽章，严禁退化为竖排文本 fallback
    cleanup();
    const { container: previewContainer } = render(
      <GestureStrokePreview code="TopEdge+Middle+Click" width={64} height={38} autoAnimate />,
    );
    const clickPreview = previewContainer.querySelector('[data-gesture-kind="click"]');
    expect(clickPreview).not.toBeNull();
    expect(clickPreview?.getAttribute('data-gesture-edge')).toBe('top');
    expect(clickPreview?.getAttribute('data-gesture-trigger')).toBe('middle');
    expect(previewContainer.querySelector('[data-gesture-kind="fallback"]')).toBeNull();
    expect(previewContainer.querySelector('svg.gesture-stroke-preview__svg')).not.toBeNull();

    // 6. GestureEditorModal 端到端校验：录制 RightEdge+Middle+Click 与 RightEdge+Middle+L 共存无前缀冲突，且保存通过
    cleanup();
    const onSave = vi.fn();
    render(
      <GestureEditorModal
        existingCodes={['RightEdge+Middle+L']}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    const modalRightEdge = document.body.querySelector('[data-edge-option="right"]') as HTMLButtonElement;
    const modalPad = document.body.querySelector('.gesture-draw-pad') as HTMLDivElement;
    vi.spyOn(modalPad, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 400,
      bottom: 240,
      width: 400,
      height: 240,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    fireEvent.click(modalRightEdge);
    fireEvent.pointerDown(modalPad, { clientX: 160, clientY: 100, button: 1, pointerId: 44 });
    fireEvent.pointerUp(modalPad, { clientX: 160, clientY: 100, button: 1, pointerId: 44 });

    expect(document.body.textContent ?? '').not.toContain('Invalid gesture track');
    expect(document.body.textContent ?? '').not.toContain('prefixConflict');

    const nameInput = document.body.querySelector<HTMLInputElement>('input');
    expect(nameInput).not.toBeNull();
    fireEvent.change(nameInput!, { target: { value: 'Mute On Right Edge' } });

    const hotkeyBtn = document.getElementById('gesture-hotkey-recorder') as HTMLButtonElement | null;
    expect(hotkeyBtn).not.toBeNull();
    fireEvent.click(hotkeyBtn!);
    fireEvent.keyDown(window, { key: 'm', code: 'KeyM', ctrlKey: true });
    fireEvent.keyUp(window, { key: 'm', code: 'KeyM', ctrlKey: false });

    const saveBtn = Array.from(document.body.querySelectorAll<HTMLButtonElement>('button')).find((b) =>
      b.textContent?.includes('common.save'),
    );
    expect(saveBtn).toBeDefined();
    expect(saveBtn?.disabled).toBe(false);
    fireEvent.click(saveBtn!);

    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave.mock.calls[0]?.[0]?.gestureCode).toBe('RIGHTEDGE+MIDDLE+CLICK');
  });
});

describe('V-01 GeneralPage Theme & Accent Broadcast Synchronization', () => {
  let bridgeSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.removeAttribute('data-accent');
    vi.spyOn(bridge, 'useBridgeEvent').mockImplementation(() => {});
    bridgeSpy = vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'general.getSettings') {
        return {
          autoStart: false,
          runAsAdmin: true,
          minimizeToTray: true,
          checkUpdates: true,
          language: 'en',
          logLevel: 'info',
          theme: 'dark',
          accentColor: 'cyan',
        };
      }
      if (method === 'hotkey.getAll') {
        return [];
      }
      if (method === 'general.updateSettings') {
        return { success: true };
      }
      return { success: true };
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('hydrates initial theme + accentColor into DOM/localStorage and persists paired { theme, accentColor } on accent or theme switch', async () => {
    await act(async () => {
      render(<GeneralPage />);
    });

    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
    expect(document.documentElement.getAttribute('data-accent')).toBe('cyan');
    expect(localStorage.getItem('tools3000:theme')).toBe('dark');
    expect(localStorage.getItem('tools3000:accent-color')).toBe('cyan');

    // 点击切换强调色为 violet
    const violetSwatch = screen.getByTitle('general.accentViolet');
    await act(async () => {
      fireEvent.click(violetSwatch);
    });

    expect(localStorage.getItem('tools3000:accent-color')).toBe('violet');
    expect(document.documentElement.getAttribute('data-accent')).toBe('violet');
    expect(bridgeSpy).toHaveBeenCalledWith('general.updateSettings', {
      theme: 'dark',
      accentColor: 'violet',
    });

    // 切换主题为 light，验证 DOM data-theme、localStorage 与成对 { theme, accentColor } 后端提交
    const themeSelectBtn = document.getElementById('theme') as HTMLButtonElement;
    expect(themeSelectBtn).not.toBeNull();
    await act(async () => {
      fireEvent.click(themeSelectBtn);
    });
    const lightOption = screen.getByText('general.themeLight');
    await act(async () => {
      fireEvent.click(lightOption);
    });

    expect(localStorage.getItem('tools3000:theme')).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(bridgeSpy).toHaveBeenCalledWith('general.updateSettings', {
      theme: 'light',
      accentColor: 'violet',
    });

    // 模拟后端拒绝下一次保存，验证本地 DOM 与 localStorage 自动回滚
    bridgeSpy.mockImplementationOnce(async () => ({ success: false, error: 'disk locked' }));
    const coralSwatch = screen.getByTitle('general.accentCoral');
    await act(async () => {
      fireEvent.click(coralSwatch);
    });

    expect(localStorage.getItem('tools3000:accent-color')).toBe('violet');
    expect(document.documentElement.getAttribute('data-accent')).toBe('violet');
  });

  it('switches interface font between isolated bundled Noto Sans SC and native Windows system font (#138)', async () => {
    await act(async () => {
      render(<GeneralPage />);
    });

    expect(document.documentElement.getAttribute('data-ui-font')).toBe('bundled');

    const systemFontBtn = screen.getByRole('radio', { name: 'System Default (Microsoft YaHei UI)' });
    await act(async () => {
      fireEvent.click(systemFontBtn);
    });

    expect(document.documentElement.getAttribute('data-ui-font')).toBe('system');
    expect(localStorage.getItem('tools3000:ui-font')).toBe('system');
    expect(bridgeSpy).toHaveBeenCalledWith('general.updateSettings', { fontFamily: 'system' });

    const bundledFontBtn = screen.getByRole('radio', { name: 'Built-in Noto Sans SC (Recommended)' });
    await act(async () => {
      fireEvent.click(bundledFontBtn);
    });

    expect(document.documentElement.getAttribute('data-ui-font')).toBe('bundled');
    expect(localStorage.getItem('tools3000:ui-font')).toBe('auto');
    expect(bridgeSpy).toHaveBeenCalledWith('general.updateSettings', { fontFamily: 'auto' });
  });
});
