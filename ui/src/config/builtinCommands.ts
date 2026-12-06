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

/** 英文同义词与拼音检索别名表（0 裸中文硬编码；中文界面自动同时匹配本地译名、英文名与拼音） */
export const BUILTIN_COMMAND_SEARCH_KEYWORDS: Readonly<Partial<Record<number, string>>> = {
  0: 'close exit window guanbi tuichu chuangkou',
  1: 'close tab guanbi biaoqianye',
  2: 'maximize restore full zuidahua huanyuan',
  3: 'minimize hide window zuixiaohua chuangkou',
  4: 'restore unminimize huanyuan huifu',
  5: 'desktop boss key xianshizhuomian laobanjian',
  7: 'task view overview renwushitu',
  8: 'lock screen suoping suoding',
  9: 'pause resume gesture zanting huifu shoushi',
  10: 'screenshot capture snip jietu jieping zhuatu',
  11: 'record video gif luping luzhi',
  12: 'reopen restore closed tab huifu guanbi biaoqianye',
  13: 'pin always on top topmost zhiding guding',
  14: 'opacity transparency alpha touming bantouming',
  15: 'web search google bing baidu huaci wangyesousuo',
  16: 'quick search everything miaosou sousuo wenjian',
  18: 'pin paste clipboard image tietu jiantieban',
  19: 'media next track song xiayiqu qiege',
  20: 'media prev previous track song shangyiqu qiege',
  21: 'media play pause music bofang zanting yinyue',
  22: 'volume up louder yinliang jia zengda',
  23: 'volume down quieter yinliang jian jiangdi',
  24: 'volume mute silent jingyin',
  25: 'prev virtual desktop shangyige xunizhuomian',
  26: 'next virtual desktop xiayige xunizhuomian',
  27: 'delete del shanchu',
  28: 'backspace back tuige shanchu',
  29: 'brightness up screen liangdu tiaoliang',
  30: 'brightness down screen liangdu tiaoan',
  31: 'translate ocr fanyi huacifanyi',
  32: 'snap zone next fenqu xiayige fenping',
  33: 'snap zone prev fenqu shangyige fenping',
  34: 'restore zone unsnap tuoli fenqu huifu',
  35: 'next monitor display screen xianshiqi kuaping',
  36: 'minimize to tray hide taskbar shouna zuixiaohuadaotuopan xitongtuopan yincang houtai',
  37: 'quick switch alt tab chuangkou qiehuan',
  38: 'layout editor snap zones buju bianjiqi fenping',
  39: 'apply layout snap zones qiehuan fenping buju',
  40: 'launch workspace gongzuoqu qidong',
  41: 'capture workspace snapshot gongzuoqu buhuo baipai',
  42: 'restore all tray unhide huanyuan quanbu tuopan shouna',
  43: 'rescue offscreen window zhaohui liping yuejie',
  44: 'app volume up yingyong yinliang jia',
  45: 'app volume down yingyong yinliang jian',
  46: 'app volume mute yingyong jingyin',
  47: 'start menu win kaishicaidan',
  48: 'scroll top home huidaodingbu dingbu gunding',
  49: 'scroll bottom end gundongdaodibu dibu gundi',
  50: 'disable gesture blacklist ignore dangqianyingyong jinyong miandarao heimingdan',
};

export interface ResolvedBuiltinCommandGroup {
  readonly category: BuiltinCommandCategory;
  readonly labelKey: string;
  readonly fallbackLabel: string;
  readonly indices: readonly number[];
}

export interface BuildBuiltinCommandGroupsOptions {
  /** 需要隐藏的命令下标（默认过滤已下线 17 与重复旧槽位 6） */
  readonly excludedIndices?: ReadonlySet<number>;
  /** 即使在 excludedIndices 中也强制保留的下标（用于老配置回显） */
  readonly includeLegacyIndices?: ReadonlySet<number>;
}

const DEFAULT_EXCLUDED_BUILTIN_INDICES: ReadonlySet<number> = new Set([
  BUILTIN_CMD_DEPRECATED_RADIAL_MENU,
  6,
]);

/**
 * 面向未来无限扩展的内置命令分组构建器 (OCP + 防漏显守卫):
 * 1. 按 SSOT BUILTIN_COMMAND_GROUPS 组织所有已知分组；
 * 2. 自动扫描 BUILTIN_COMMAND_KEYS 全量下标，未来新增的任何新内置命令即使尚未手动登记进某组，
 *    也会被自动兜底收入最后一个分组，100% 杜绝新命令从手势/触发角选择器中失踪。
 */
export function buildBuiltinCommandGroups(
  options?: BuildBuiltinCommandGroupsOptions,
): ResolvedBuiltinCommandGroup[] {
  const excluded = options?.excludedIndices ?? DEFAULT_EXCLUDED_BUILTIN_INDICES;
  const keepLegacy = options?.includeLegacyIndices;
  const shouldInclude = (idx: number): boolean => {
    if (idx < 0 || idx >= BUILTIN_COMMAND_KEYS.length) return false;
    if (keepLegacy?.has(idx)) return true;
    return !excluded.has(idx);
  };

  const assigned = new Set<number>();
  const groups: Array<{
    category: BuiltinCommandCategory;
    labelKey: string;
    fallbackLabel: string;
    indices: number[];
  }> = [];

  for (const grp of BUILTIN_COMMAND_GROUPS) {
    const filtered: number[] = [];
    for (const idx of grp.indices) {
      if (!shouldInclude(idx) || assigned.has(idx)) continue;
      assigned.add(idx);
      filtered.push(idx);
    }
    if (filtered.length > 0) {
      groups.push({
        category: grp.category,
        labelKey: grp.labelKey,
        fallbackLabel: grp.fallbackLabel,
        indices: filtered,
      });
    }
  }

  // 自动兜底：把未来追加到 BUILTIN_COMMAND_KEYS 但尚未显式编组的新命令自动收编，永不遗漏
  const ungrouped: number[] = [];
  for (let i = 0; i < BUILTIN_COMMAND_KEYS.length; i += 1) {
    if (shouldInclude(i) && !assigned.has(i)) {
      ungrouped.push(i);
    }
  }
  if (ungrouped.length > 0) {
    const systemGroup = groups.find((g) => g.category === 'system');
    if (systemGroup) {
      systemGroup.indices.push(...ungrouped);
    } else {
      groups.push({
        category: 'system',
        labelKey: 'keyboardRemapper.builtinGroupSystem',
        fallbackLabel: 'System & Desktop',
        indices: ungrouped,
      });
    }
  }

  return groups;
}

export function getBuiltinCommandCategory(raw: string | number | undefined | null): BuiltinCommandCategory | null {
  const idx = parseBuiltinCommandIndex(raw);
  if (idx === null) return null;
  for (const grp of BUILTIN_COMMAND_GROUPS) {
    if (grp.indices.includes(idx)) return grp.category;
  }
  return 'system';
}

export function isWindowManagementCommandIndex(raw: string | number | undefined | null): boolean {
  const idx = parseBuiltinCommandIndex(raw);
  return idx !== null && WINDOW_MANAGEMENT_COMMAND_SET.has(idx);
}
