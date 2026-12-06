import { describe, it, expect } from 'vitest';
import type { TFunction } from 'i18next';
import { getLocalizedGestureDesc, getLocalizedGestureName } from './gestureI18n';
import gestureI18nSource from './gestureI18n.ts?raw';
import { getLocalizedZoneLayoutName, getLocalizedZoneLayoutNameById } from './zoneLayoutI18n';
import { localizeHotkeyConflictMessage } from './hotkeyConflictI18n';

const createMockT = (prefix = 'T:'): TFunction =>
  ((key: string, opts?: string | Record<string, unknown>) => {
    if (opts && typeof opts === 'object' && 'target' in opts) {
      return `${prefix}${key}[${String(opts.target)}]`;
    }
    return `${prefix}${key}`;
  }) as unknown as TFunction;

describe('gestureI18n strict on-demand lazy loading & preset mapping', () => {
  it('never statically imports any locale JSON file', () => {
    const codeOnly = gestureI18nSource
      .replace(/\/\*[\s\S]*?\*\//g, '')
      .replace(/\/\/.*$/gm, '');
    expect(codeOnly).not.toMatch(/locales\/.*\.json/);
    expect(codeOnly).not.toMatch(/from\s+['"]\.\.\/i18n\/locales/);
  });

  it('maps built-in Chinese and English wheel/virtual-desktop/edge preset names and descriptions', () => {
    const t = createMockT();

    expect(getLocalizedGestureName('上一个虚拟桌面', t)).toBe('T:gesture.actions.prevVirtualDesktop.name');
    expect(getLocalizedGestureDesc('按住右键向上滚动滚轮切换至上一个虚拟桌面', t)).toBe(
      'T:gesture.actions.prevVirtualDesktop.desc',
    );
    expect(getLocalizedGestureName('下一个虚拟桌面', t)).toBe('T:gesture.actions.nextVirtualDesktop.name');
    expect(getLocalizedGestureDesc('按住右键向下滚动滚轮切换至下一个虚拟桌面', t)).toBe(
      'T:gesture.actions.nextVirtualDesktop.desc',
    );

    expect(getLocalizedGestureName('最大化/还原', t)).toBe('T:gesture.actions.maxRestore.name');
    expect(getLocalizedGestureDesc('最大化或还原当前窗口', t)).toBe('T:gesture.actions.maxRestore.desc');
    expect(getLocalizedGestureDesc('在屏幕右边缘向上滚动滚轮，独立调高当前应用音量', t)).toBe(
      'T:gesture.actions.appVolumeUp.desc',
    );
    expect(getLocalizedGestureDesc('画 T 形（←→↓）翻译当前选中或剪贴板中的文字', t)).toBe(
      'T:gesture.actions.quickTranslate.desc',
    );
    expect(getLocalizedGestureName('Show Desktop', t)).toBe('T:gesture.actions.showDesktop.name');
    expect(getLocalizedGestureDesc('一键最小化所有窗口显示桌面', t)).toBe(
      'T:gesture.actions.showDesktop.desc',
    );
    // Browser / Desktop / Taskbar profiles ZH & EN coverage
    expect(getLocalizedGestureName('新建标签页', t)).toBe('T:gesture.actions.newTab.name');
    expect(getLocalizedGestureName('New Tab', t)).toBe('T:gesture.actions.newTab.name');
    expect(getLocalizedGestureName('恢复关闭的标签页', t)).toBe('T:gesture.actions.reopenTab.name');
    expect(getLocalizedGestureName('Reopen Closed Tab', t)).toBe('T:gesture.actions.reopenTab.name');
    expect(getLocalizedGestureName('打开此电脑', t)).toBe('T:gesture.actions.openExplorer.name');
    expect(getLocalizedGestureName('Open File Explorer', t)).toBe('T:gesture.actions.openExplorer.name');
    expect(getLocalizedGestureName('增加音量', t)).toBe('T:gesture.actions.volumeUp.name');
    expect(getLocalizedGestureName('Volume Up', t)).toBe('T:gesture.actions.volumeUp.name');
    expect(getLocalizedGestureName('调高屏幕亮度', t)).toBe('T:gesture.actions.brightnessUp.name');
    expect(getLocalizedGestureName('Brightness Up', t)).toBe('T:gesture.actions.brightnessUp.name');
  });

  it('preserves user-defined custom gesture names and descriptions untouched', () => {
    const t = createMockT();
    expect(getLocalizedGestureName('My Custom Macro', t)).toBe('My Custom Macro');
    expect(getLocalizedGestureDesc('Launch custom workspace script', t)).toBe(
      'Launch custom workspace script',
    );
    expect(getLocalizedGestureDesc(undefined, t)).toBeUndefined();
    expect(getLocalizedGestureName('', t)).toBe('');
  });

  it('localizes built-in SnapZones layout template names while preserving user renames', () => {
    const t = createMockT();
    expect(getLocalizedZoneLayoutName({ id: 'template_columns', name: 'Columns' }, t)).toBe(
      'T:windowManager.templateColumns',
    );
    expect(getLocalizedZoneLayoutNameById('template_priority_grid', '优先网格', t)).toBe(
      'T:windowManager.templatePriorityGrid',
    );
    expect(getLocalizedZoneLayoutName({ id: 'template_grid', name: 'My Custom 4K Grid' }, t)).toBe(
      'My Custom 4K Grid',
    );
  });

  it('localizes legacy C++ hotkey conflict messages and target hotkey labels', () => {
    const t = createMockT();
    expect(localizeHotkeyConflictMessage('无效的快捷键格式', t)).toBe('T:hotkey.errInvalidFormat');
    expect(localizeHotkeyConflictMessage('快捷键已被其他程序或系统占用', t)).toBe(
      'T:hotkey.errOccupiedExternal',
    );
    expect(localizeHotkeyConflictMessage('Win+L 为系统锁屏保留键，不可覆盖', t)).toBe(
      'T:hotkey.errWinLReserved',
    );
    expect(localizeHotkeyConflictMessage('与插件/功能 [Toggle Search] 冲突', t)).toBe(
      'T:hotkey.errConflictWith[T:search.title]',
    );
    expect(localizeHotkeyConflictMessage('', t, 'external')).toBe('T:general.shortcutConflictExternal');
  });
});
