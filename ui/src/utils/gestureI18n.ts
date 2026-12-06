// ─────────────────────────────────────────────────────────────────────────────
// gestureI18n.ts — 前端手势预设动作名称与描述实时国际化映射中枢 (单一事实源 · 零全量字典静态导入)
//
// 严格遵循按需懒加载架构：禁止静态导入 locales/*.json，仅内嵌轻量预设反查表 (~3 KB)，
// 完整覆盖 GestureProfile.cpp 全局/浏览器/桌面/任务栏/滚轮/边缘预设，实时经由 i18next t() 翻译。
// ─────────────────────────────────────────────────────────────────────────────

import type { TFunction } from 'i18next';

interface GesturePresetEntry {
  readonly enName: string;
  readonly enDesc: string;
  readonly names: readonly string[];
  readonly descs: readonly string[];
}

const GESTURE_PRESET_TABLE: Record<string, GesturePresetEntry> = {
  prevTrack: {
    enName: 'Previous Track',
    enDesc: 'Previous media track (Middle drag left)',
    names: ['\u4e0a\u4e00\u66f2', 'Previous Track'],
    descs: [
      '\u5168\u5c40\u591a\u5a92\u4f53\u4e0a\u4e00\u66f2 (\u9f20\u6807\u4e2d\u952e\u5411\u5de6\u6ed1\u52a8)',
      'Previous media track (Middle drag left)',
      'Global media previous track (middle button swipe left)',
    ],
  },
  nextTrack: {
    enName: 'Next Track',
    enDesc: 'Next media track (Middle drag right)',
    names: ['\u4e0b\u4e00\u66f2', 'Next Track'],
    descs: [
      '\u5168\u5c40\u591a\u5a92\u4f53\u4e0b\u4e00\u66f2 (\u9f20\u6807\u4e2d\u952e\u5411\u53f3\u6ed1\u52a8)',
      'Next media track (Middle drag right)',
      'Global media next track (middle button swipe right)',
    ],
  },
  maxRestore: {
    enName: 'Maximize / Restore',
    enDesc: 'Maximize or restore current window',
    names: ['\u6700\u5927\u5316/\u8fd8\u539f', '\u6700\u5927\u5316 / \u8fd8\u539f', 'Maximize / Restore'],
    descs: [
      '\u6700\u5927\u5316\u6216\u8fd8\u539f\u5f53\u524d\u7a97\u53e3',
      'Maximize or restore current window',
      'Maximize or restore active window',
    ],
  },
  minimize: {
    enName: 'Minimize',
    enDesc: 'Minimize current window',
    names: ['\u6700\u5c0f\u5316', 'Minimize'],
    descs: [
      '\u6700\u5c0f\u5316\u5f53\u524d\u7a97\u53e3',
      'Minimize current window',
      'Minimize active window',
    ],
  },
  closeTab: {
    enName: 'Close Tab',
    enDesc: 'Close current tab or document',
    names: ['\u5173\u95ed\u6807\u7b7e\u9875', 'Close Tab'],
    descs: [
      '\u5173\u95ed\u5f53\u524d\u6807\u7b7e\u9875\u6216\u6587\u6863',
      'Close current tab or document',
      'Close active tab or document',
    ],
  },
  reopenTab: {
    enName: 'Reopen Closed Tab',
    enDesc: 'Reopen recently closed tab (Chrome/Edge)',
    names: ['\u6062\u590d\u5173\u95ed\u7684\u6807\u7b7e\u9875', 'Reopen Closed Tab', 'Restore Closed Tab'],
    descs: [
      '\u91cd\u65b0\u6253\u5f00\u6700\u8fd1\u5173\u95ed\u7684\u6807\u7b7e\u9875 (\u5982 Chrome/Edge \u6062\u590d\u6807\u7b7e)',
      'Reopen recently closed tab (Chrome/Edge)',
      'Reopen recently closed tab',
    ],
  },
  reopenTabBrowser: {
    enName: 'Reopen Closed Tab',
    enDesc: 'Reopen recently closed tab (Browser profile)',
    names: ['\u6062\u590d\u5173\u95ed\u7684\u6807\u7b7e\u9875', 'Reopen Closed Tab', 'Restore Closed Tab'],
    descs: [
      '\u6062\u590d\u6700\u8fd1\u5173\u95ed\u7684\u6807\u7b7e\u9875 (\u6d4f\u89c8\u5668\u4e13\u7528)',
      'Reopen recently closed tab (Browser profile)',
      'Restore recently closed browser tab',
    ],
  },
  paste: {
    enName: 'Paste',
    enDesc: 'Paste content (Browser profile drag down-right)',
    names: ['\u7c98\u8d34', 'Paste'],
    descs: [
      '\u7c98\u8d34 (\u6d4f\u89c8\u5668 Profile \u4e2d\u4e0b\u53f3\u6620\u5c04\u4e3a\u7c98\u8d34)',
      'Paste content (Browser profile drag down-right)',
      'Paste from clipboard',
    ],
  },
  closeWindow: {
    enName: 'Close Window',
    enDesc: 'Close active window or application',
    names: ['\u5173\u95ed\u7a97\u53e3', 'Close Window'],
    descs: [
      '\u5173\u95ed\u5f53\u524d\u6d3b\u52a8\u7a97\u53e3\u6216\u5e94\u7528\u7a0b\u5e8f',
      'Close active window or application',
    ],
  },
  nextTab: {
    enName: 'Next Tab',
    enDesc: 'Switch to next tab',
    names: ['\u4e0b\u4e00\u4e2a\u6807\u7b7e\u9875', 'Next Tab'],
    descs: ['\u5207\u6362\u5230\u4e0b\u4e00\u4e2a\u6807\u7b7e\u9875', 'Switch to next tab'],
  },
  prevTab: {
    enName: 'Previous Tab',
    enDesc: 'Switch to previous tab',
    names: ['\u4e0a\u4e00\u4e2a\u6807\u7b7e\u9875', 'Previous Tab'],
    descs: ['\u5207\u6362\u5230\u4e0a\u4e00\u4e2a\u6807\u7b7e\u9875', 'Switch to previous tab'],
  },
  refresh: {
    enName: 'Refresh',
    enDesc: 'Refresh page',
    names: ['\u5237\u65b0', 'Refresh'],
    descs: ['\u5237\u65b0\u9875\u9762', 'Refresh page', 'Refresh current view'],
  },
  newTab: {
    enName: 'New Tab',
    enDesc: 'Open new tab',
    names: ['\u65b0\u5efa\u6807\u7b7e\u9875', 'New Tab'],
    descs: ['\u65b0\u5efa\u6807\u7b7e\u9875', 'Open new tab'],
  },
  showDesktop: {
    enName: 'Show Desktop',
    enDesc: 'Show / hide desktop',
    names: ['\u663e\u793a\u684c\u9762', 'Show Desktop'],
    descs: [
      '\u4e00\u952e\u663e\u793a/\u9690\u85cf\u684c\u9762',
      'Show / hide desktop',
      'Show or hide desktop',
      '\u4e00\u952e\u6700\u5c0f\u5316\u6240\u6709\u7a97\u53e3\u663e\u793a\u684c\u9762',
      'Minimize all windows to show desktop',
      '\u5feb\u901f\u663e\u793a\u684c\u9762\u6216\u8fd8\u539f',
      'Show or restore desktop',
    ],
  },
  taskView: {
    enName: 'Task View',
    enDesc: 'Open Windows Task View',
    names: ['\u4efb\u52a1\u89c6\u56fe', 'Task View'],
    descs: [
      '\u6253\u5f00 Windows \u4efb\u52a1\u89c6\u56fe',
      'Open Windows Task View',
      '\u547c\u51fa Windows \u4efb\u52a1\u89c6\u56fe / \u65f6\u95f4\u7ebf',
    ],
  },
  screenshot: {
    enName: 'Screenshot',
    enDesc: 'Trigger screenshot tool',
    names: ['\u5c4f\u5e55\u622a\u56fe', 'Screenshot', 'Take Screenshot'],
    descs: [
      '\u5524\u8d77\u5c4f\u5e55\u622a\u56fe\u5de5\u5177',
      'Trigger screenshot tool',
      '\u5524\u8d77 Tools3000 \u5c4f\u5e55\u622a\u56fe',
      'Trigger Tools3000 screenshot',
    ],
  },
  cut: {
    enName: 'Cut',
    enDesc: 'Cut selected content',
    names: ['\u526a\u5207', 'Cut'],
    descs: ['\u526a\u5207\u9009\u4e2d\u5185\u5bb9', 'Cut selected content'],
  },
  selectAll: {
    enName: 'Select All',
    enDesc: 'Select all content',
    names: ['\u5168\u9009', 'Select All'],
    descs: ['\u5168\u9009\u5f53\u524d\u5185\u5bb9', 'Select all content'],
  },
  undo: {
    enName: 'Undo',
    enDesc: 'Undo last action',
    names: ['\u64a4\u9500', 'Undo'],
    descs: ['\u64a4\u9500\u4e0a\u4e00\u6b65\u64cd\u4f5c', 'Undo last action'],
  },
  forceRefresh: {
    enName: 'Force Refresh',
    enDesc: 'Force refresh bypassing cache',
    names: ['\u5f3a\u5236\u5237\u65b0', 'Force Refresh', 'Hard Refresh'],
    descs: [
      '\u5f3a\u5236\u5237\u65b0\u5ffd\u7565\u7f13\u5b58',
      'Force refresh bypassing cache',
      'Hard refresh bypassing cache',
    ],
  },
  taskManager: {
    enName: 'Task Manager',
    enDesc: 'Open Windows Task Manager',
    names: ['\u4efb\u52a1\u7ba1\u7406\u5668', 'Task Manager'],
    descs: ['\u6253\u5f00 Windows \u4efb\u52a1\u7ba1\u7406\u5668', 'Open Windows Task Manager'],
  },
  refreshDesktop: {
    enName: 'Refresh Desktop',
    enDesc: 'Refresh desktop icons and layout',
    names: ['\u5237\u65b0\u684c\u9762', 'Refresh Desktop'],
    descs: ['\u5237\u65b0\u684c\u9762\u56fe\u6807\u4e0e\u6392\u5217', 'Refresh desktop icons and layout'],
  },
  openExplorer: {
    enName: 'Open This PC',
    enDesc: 'Quickly open Windows File Explorer',
    names: ['\u6253\u5f00\u6b64\u7535\u8111', 'Open This PC', 'Open File Explorer'],
    descs: [
      '\u5feb\u901f\u6253\u5f00 Windows \u8d44\u6e90\u7ba1\u7406\u5668',
      'Quickly open Windows File Explorer',
      'Open Windows File Explorer',
    ],
  },
  toggleSearch: {
    enName: 'Toggle Search',
    enDesc: 'Toggle Tools3000 search window',
    names: ['\u5168\u5c40\u79d2\u641c', 'Toggle Search', 'Instant Search'],
    descs: [
      '\u547c\u51fa Tools3000 \u6587\u4ef6\u4e0e\u5185\u5bb9\u641c\u7d22',
      'Toggle Tools3000 search window',
      'Open Tools3000 instant file & content search',
    ],
  },
  prevVirtualDesktop: {
    enName: 'Previous Virtual Desktop',
    enDesc: 'Switch to previous virtual desktop',
    names: ['\u4e0a\u4e00\u4e2a\u865a\u62df\u684c\u9762', 'Previous Virtual Desktop'],
    descs: [
      '\u5207\u6362\u5230\u5de6\u4fa7\u865a\u62df\u684c\u9762',
      'Switch to previous virtual desktop',
      '\u6309\u4f4f\u53f3\u952e\u5411\u4e0a\u6eda\u52a8\u6eda\u8f6e\u5207\u6362\u81f3\u4e0a\u4e00\u4e2a\u865a\u62df\u684c\u9762',
      'Hold right button and scroll up to switch to previous virtual desktop',
      '\u5411\u5de6\u6ed1\u52a8\u5207\u6362\u81f3\u4e0a\u4e00\u4e2a\u865a\u62df\u684c\u9762',
    ],
  },
  nextVirtualDesktop: {
    enName: 'Next Virtual Desktop',
    enDesc: 'Switch to next virtual desktop',
    names: ['\u4e0b\u4e00\u4e2a\u865a\u62df\u684c\u9762', 'Next Virtual Desktop'],
    descs: [
      '\u5207\u6362\u5230\u53f3\u4fa7\u865a\u62df\u684c\u9762',
      'Switch to next virtual desktop',
      '\u6309\u4f4f\u53f3\u952e\u5411\u4e0b\u6eda\u52a8\u6eda\u8f6e\u5207\u6362\u81f3\u4e0b\u4e00\u4e2a\u865a\u62df\u684c\u9762',
      'Hold right button and scroll down to switch to next virtual desktop',
      '\u5411\u53f3\u6ed1\u52a8\u5207\u6362\u81f3\u4e0b\u4e00\u4e2a\u865a\u62df\u684c\u9762',
    ],
  },
  back: {
    enName: 'Back',
    enDesc: 'Navigate back in browser or File Explorer',
    names: ['\u540e\u9000', 'Back'],
    descs: [
      '\u7f51\u9875/\u6d4f\u89c8\u5668/\u6587\u4ef6\u7ba1\u7406\u5668\u540e\u9000',
      'Navigate back in browser or File Explorer',
      'Navigate back in browser or file explorer',
    ],
  },
  forward: {
    enName: 'Forward',
    enDesc: 'Navigate forward in browser or File Explorer',
    names: ['\u524d\u8fdb', 'Forward'],
    descs: [
      '\u7f51\u9875/\u6d4f\u89c8\u5668/\u6587\u4ef6\u7ba1\u7406\u5668\u524d\u8fdb',
      'Navigate forward in browser or File Explorer',
      'Navigate forward in browser or file explorer',
    ],
  },
  volumeUp: {
    enName: 'Volume Up',
    enDesc: 'Increase master volume',
    names: ['\u589e\u52a0\u97f3\u91cf', 'Volume Up'],
    descs: ['\u8c03\u9ad8\u7cfb\u7edf\u4e3b\u97f3\u91cf', 'Increase master volume'],
  },
  volumeDown: {
    enName: 'Volume Down',
    enDesc: 'Decrease master volume',
    names: ['\u964d\u4f4e\u97f3\u91cf', 'Volume Down'],
    descs: ['\u8c03\u4f4e\u7cfb\u7edf\u4e3b\u97f3\u91cf', 'Decrease master volume'],
  },
  leftDesktop: {
    enName: 'Left Desktop',
    enDesc: 'Switch to left virtual desktop',
    names: ['\u5de6\u4fa7\u865a\u62df\u684c\u9762', 'Left Desktop'],
    descs: ['\u5207\u6362\u5230\u5de6\u4fa7\u865a\u62df\u684c\u9762', 'Switch to left virtual desktop'],
  },
  rightDesktop: {
    enName: 'Right Desktop',
    enDesc: 'Switch to right virtual desktop',
    names: ['\u53f3\u4fa7\u865a\u62df\u684c\u9762', 'Right Desktop'],
    descs: ['\u5207\u6362\u5230\u53f3\u4fa7\u865a\u62df\u684c\u9762', 'Switch to right virtual desktop'],
  },
  pullDownClose: {
    enName: 'Pull Down Close',
    enDesc: 'Top-left pull down to close window',
    names: ['\u4e0b\u62c9\u5173\u95ed', 'Pull Down Close'],
    descs: [
      '\u4e0a\u8fb9\u7f18\u5de6\u4fa7\u4e0b\u62c9\u5173\u95ed\u7a97\u53e3',
      'Top-left pull down to close window',
    ],
  },
  pullDownMinimize: {
    enName: 'Pull Down Minimize',
    enDesc: 'Top-middle pull down to minimize window',
    names: ['\u4e0b\u62c9\u6700\u5c0f\u5316', 'Pull Down Minimize'],
    descs: [
      '\u4e0a\u8fb9\u7f18\u4e2d\u95f4\u4e0b\u62c9\u6700\u5c0f\u5316\u7a97\u53e3',
      'Top-middle pull down to minimize window',
    ],
  },
  brightnessUp: {
    enName: 'Brightness Up',
    enDesc: 'Increase brightness of the display under cursor',
    names: ['\u8c03\u9ad8\u5c4f\u5e55\u4eae\u5ea6', 'Brightness Up'],
    descs: [
      '\u63d0\u9ad8\u5149\u6807\u6240\u5728\u663e\u793a\u5668\u7684\u786c\u4ef6\u4eae\u5ea6',
      'Increase brightness of the display under cursor',
    ],
  },
  brightnessDown: {
    enName: 'Brightness Down',
    enDesc: 'Decrease brightness of the display under cursor',
    names: ['\u8c03\u4f4e\u5c4f\u5e55\u4eae\u5ea6', 'Brightness Down'],
    descs: [
      '\u964d\u4f4e\u5149\u6807\u6240\u5728\u663e\u793a\u5668\u7684\u786c\u4ef6\u4eae\u5ea6',
      'Decrease brightness of the display under cursor',
    ],
  },
  quickTranslate: {
    enName: 'Quick Translate',
    enDesc: 'Translate selected or clipboard text',
    names: ['\u5212\u8bcd\u7ffb\u8bd1', 'Quick Translate'],
    descs: [
      '\u7ffb\u8bd1\u5f53\u524d\u9009\u4e2d\u6216\u526a\u8d34\u677f\u4e2d\u7684\u6587\u5b57',
      'Translate selected or clipboard text',
      '\u753b T \u5f62\uff08\u2190\u2192\u2193\uff09\u7ffb\u8bd1\u5f53\u524d\u9009\u4e2d\u6216\u526a\u8d34\u677f\u4e2d\u7684\u6587\u5b57',
      'Draw T-shape (L-R-D) to translate selected or clipboard text',
    ],
  },
  appVolumeUp: {
    enName: 'Active App Volume Up',
    enDesc: 'Scroll up at the right screen edge to raise active app volume',
    names: ['\u8c03\u9ad8\u5f53\u524d\u5e94\u7528\u97f3\u91cf', 'Active App Volume Up'],
    descs: [
      '\u5728\u5c4f\u5e55\u53f3\u8fb9\u7f18\u5411\u4e0a\u6eda\u52a8\u6eda\u8f6e\uff0c\u72ec\u7acb\u8c03\u9ad8\u5f53\u524d\u5e94\u7528\u97f3\u91cf',
      'Scroll up at the right screen edge to raise active app volume',
    ],
  },
  appVolumeDown: {
    enName: 'Active App Volume Down',
    enDesc: 'Scroll down at the right screen edge to lower active app volume',
    names: ['\u8c03\u4f4e\u5f53\u524d\u5e94\u7528\u97f3\u91cf', 'Active App Volume Down'],
    descs: [
      '\u5728\u5c4f\u5e55\u53f3\u8fb9\u7f18\u5411\u4e0b\u6eda\u52a8\u6eda\u8f6e\uff0c\u72ec\u7acb\u8c03\u4f4e\u5f53\u524d\u5e94\u7528\u97f3\u91cf',
      'Scroll down at the right screen edge to lower active app volume',
    ],
  },
  appVolumeMute: {
    enName: 'Mute Active App',
    enDesc: 'Swipe left from the right screen edge to mute or unmute the active app',
    names: ['\u9759\u97f3\u5f53\u524d\u5e94\u7528', 'Mute Active App'],
    descs: [
      '\u5728\u5c4f\u5e55\u53f3\u8fb9\u7f18\u5411\u5de6\u6ed1\u52a8\uff0c\u4e00\u952e\u9759\u97f3\u6216\u6062\u590d\u5f53\u524d\u5e94\u7528\u97f3\u91cf',
      'Swipe left from the right screen edge to mute or unmute the active app',
    ],
  },
};

const nameToKeyMap = new Map<string, string>();
const descToKeyMap = new Map<string, string>();

for (const [key, entry] of Object.entries(GESTURE_PRESET_TABLE)) {
  for (const name of entry.names) {
    const normalized = name.trim().toLowerCase();
    if (normalized && !nameToKeyMap.has(normalized)) {
      nameToKeyMap.set(normalized, key);
    }
  }
  for (const desc of entry.descs) {
    const normalized = desc.trim().toLowerCase();
    if (normalized && !descToKeyMap.has(normalized)) {
      descToKeyMap.set(normalized, key);
    }
  }
}

/**
 * 获取手势动作国际化名称 (若为预设动作随当前语言实时跟随，用户自定义名称保持原样)
 */
export function getLocalizedGestureName(rawName: string, t: TFunction): string {
  if (!rawName) return '';
  const key = nameToKeyMap.get(rawName.trim().toLowerCase());
  if (key) {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    return t(`gesture.actions.${key}.name` as any, {
      defaultValue: GESTURE_PRESET_TABLE[key]?.enName || rawName,
    });
  }
  return rawName;
}

/**
 * 获取手势动作国际化描述 (若为预设描述随当前语言实时跟随，用户自定义描述保持原样)
 */
export function getLocalizedGestureDesc(rawDesc: string | undefined, t: TFunction): string | undefined {
  if (!rawDesc) return undefined;
  const key = descToKeyMap.get(rawDesc.trim().toLowerCase());
  if (key) {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    return t(`gesture.actions.${key}.desc` as any, {
      defaultValue: GESTURE_PRESET_TABLE[key]?.enDesc || rawDesc,
    });
  }
  return rawDesc;
}
