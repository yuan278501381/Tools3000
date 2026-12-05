/* ─────────────────────────────────────────────────────────────────────────────
 * builtinCommands.ts — 全端内置命令单一事实源 (SSOT)
 *
 * 索引顺序与 C++ tools3000::core::BuiltinCommand (src/core/commands/BuiltinCommandBus.h)
 * 严格 1:1 对齐，供鼠标手势、屏幕触发角与统一键盘映射跨模块共享。
 * ───────────────────────────────────────────────────────────────────────────── */

export const BUILTIN_COMMAND_KEYS = [
  'gestureEditor.builtin.closeWindow', 'gestureEditor.builtin.closeTab',
  'gestureEditor.builtin.maximize', 'gestureEditor.builtin.minimize',
  'gestureEditor.builtin.restore', 'gestureEditor.builtin.showDesktop',
  'gestureEditor.builtin.switchDesktop', 'gestureEditor.builtin.taskView',
  'gestureEditor.builtin.lockScreen', 'gestureEditor.builtin.pauseGestures',
  'gestureEditor.builtin.screenshot', 'gestureEditor.builtin.record',
  'gestureEditor.builtin.restoreTab', 'gestureEditor.builtin.topmost',
  'gestureEditor.builtin.transparency', 'gestureEditor.builtin.webSearch',
  'gestureEditor.builtin.search', 'gestureEditor.builtin.radialMenu',
  'gestureEditor.builtin.pasteAsPin', 'gestureEditor.builtin.mediaNext',
  'gestureEditor.builtin.mediaPrev', 'gestureEditor.builtin.mediaPlayPause',
  'gestureEditor.builtin.volumeUp', 'gestureEditor.builtin.volumeDown',
  'gestureEditor.builtin.volumeMute', 'gestureEditor.builtin.prevDesktop',
  'gestureEditor.builtin.nextDesktop', 'gestureEditor.builtin.deleteKey',
  'gestureEditor.builtin.backspaceKey', 'gestureEditor.builtin.brightnessUp',
  'gestureEditor.builtin.brightnessDown', 'gestureEditor.builtin.quickTranslate',
  'gestureEditor.builtin.windowKitNextZone', 'gestureEditor.builtin.windowKitPrevZone',
  'gestureEditor.builtin.windowKitRestoreZone', 'gestureEditor.builtin.windowKitMoveNextMonitor',
  'gestureEditor.builtin.windowKitMinimizeToTray', 'gestureEditor.builtin.windowKitQuickSwitch',
  'gestureEditor.builtin.windowKitOpenLayoutEditor', 'gestureEditor.builtin.windowKitApplyLayout',
  'gestureEditor.builtin.windowKitLaunchWorkspace', 'gestureEditor.builtin.windowKitStartWorkspaceCapture',
  'gestureEditor.builtin.windowKitRestoreAllTray', 'gestureEditor.builtin.windowKitRescueOffscreen',
  'gestureEditor.builtin.appVolumeUp', 'gestureEditor.builtin.appVolumeDown',
  'gestureEditor.builtin.appVolumeMute', 'gestureEditor.builtin.showStartMenu',
  'gestureEditor.builtin.scrollToTop', 'gestureEditor.builtin.scrollToBottom',
  'gestureEditor.builtin.disableGesturesForCurrentApp',
] as const;

export type BuiltinCommandKey = (typeof BUILTIN_COMMAND_KEYS)[number];

export const BUILTIN_CMD_MINIMIZE_WINDOW = 3;
export const BUILTIN_CMD_TOGGLE_TOPMOST = 13;
export const BUILTIN_CMD_DEPRECATED_RADIAL_MENU = 17;
export const BUILTIN_CMD_APPLY_LAYOUT = 39;
export const BUILTIN_CMD_LAUNCH_WORKSPACE = 40;

export type BuiltinCommandCategory = 'window' | 'windowKit' | 'tools' | 'media' | 'system';

export interface BuiltinCommandCategoryGroup {
  category: BuiltinCommandCategory;
  labelKey: string;
  fallbackLabel: string;
  indices: readonly number[];
}

export const BUILTIN_COMMAND_GROUPS: readonly BuiltinCommandCategoryGroup[] = [
  {
    category: 'window',
    labelKey: 'keyboardRemapper.builtinGroupWindow',
    fallbackLabel: 'Window & Tabs',
    indices: [3, 2, 4, 0, 13, 14, 1, 12, 48, 49],
  },
  {
    category: 'windowKit',
    labelKey: 'keyboardRemapper.builtinGroupWindowKit',
    fallbackLabel: 'Window Manager (WindowKit)',
    indices: [36, 42, 32, 33, 34, 35, 37, 38, 39, 40, 41, 43],
  },
  {
    category: 'tools',
    labelKey: 'keyboardRemapper.builtinGroupTools',
    fallbackLabel: 'Tools3000 Actions',
    indices: [10, 11, 16, 18, 31, 15, 9, 50],
  },
  {
    category: 'media',
    labelKey: 'keyboardRemapper.builtinGroupMedia',
    fallbackLabel: 'Audio, Media & Brightness',
    indices: [44, 45, 46, 22, 23, 24, 21, 20, 19, 29, 30],
  },
  {
    category: 'system',
    labelKey: 'keyboardRemapper.builtinGroupSystem',
    fallbackLabel: 'System & Desktop',
    indices: [5, 7, 47, 25, 26, 6, 8, 27, 28],
  },
];

/** 键盘映射弹窗内一键高亮推荐的高频内置命令 */
export const QUICK_REMAP_BUILTIN_COMMANDS: readonly number[] = [
  3,   // MinimizeWindow
  36,  // WindowKitMinimizeToTray
  2,   // MaximizeWindow
  13,  // ToggleTopmost
  10,  // TakeScreenshot
  16,  // ToggleSearch
  44,  // AppVolumeUp
  45,  // AppVolumeDown
  46,  // AppVolumeMute
  48,  // ScrollToTop
  49,  // ScrollToBottom
];

const WINDOW_MANAGEMENT_COMMAND_SET = new Set<number>([
  0, 2, 3, 4, 13, 14, 32, 33, 34, 35, 36,
]);

export function parseBuiltinCommandIndex(raw: string | number | undefined | null): number | null {
  if (typeof raw === 'number') {
    if (!Number.isInteger(raw) || raw < 0 || raw >= BUILTIN_COMMAND_KEYS.length) return null;
    return raw;
  }
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const idx = Number.parseInt(trimmed, 10);
  if (idx < 0 || idx >= BUILTIN_COMMAND_KEYS.length) return null;
  return idx;
}

export function getBuiltinCommandLabelKey(raw: string | number | undefined | null): BuiltinCommandKey | null {
  const idx = parseBuiltinCommandIndex(raw);
  if (idx === null) return null;
  return BUILTIN_COMMAND_KEYS[idx];
}

export function isWindowManagementCommandIndex(raw: string | number | undefined | null): boolean {
  const idx = parseBuiltinCommandIndex(raw);
  return idx !== null && WINDOW_MANAGEMENT_COMMAND_SET.has(idx);
}
