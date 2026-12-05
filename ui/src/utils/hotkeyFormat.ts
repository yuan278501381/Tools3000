/* ─────────────────────────────────────────────────────────────────────────────
 * hotkeyFormat — 快捷键解析、标准化与安全校验纯工具函数
 *
 * 与 HotkeyRecorder 组件物理分层，既满足 React Fast Refresh 纯组件导出要求，
 * 又可在任意快捷键业务模块与单元测试中零耦合复用。
 * ───────────────────────────────────────────────────────────────────────────── */

/** 修饰键集合 */
export const MODIFIER_KEYS = new Set(['Control', 'Alt', 'Shift', 'Meta', 'AltGraph', 'OS']);

/** 支持双击触发的单一修饰键白名单（严禁 Win 键双击以免触发系统开始菜单） */
export const DOUBLE_TAP_MODIFIERS = new Set(['Ctrl', 'Alt', 'Shift']);

/** 物理键码到标准标点键名映射（免疫中文输入法全角标点与 Shift 字符变形） */
const PHYSICAL_CODE_SYMBOL_MAP: Record<string, string> = {
  Backquote: '`',
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
};

/** 不可作为快捷键主键的 IME / 未识别占位键名 */
const UNRECORDABLE_KEYS = new Set(['Process', 'Dead', 'Unidentified', 'Compose', 'GroupNext', 'GroupPrevious']);

export const parseDoubleTapModifier = (raw: string): string | null => {
  const m = /^Double\+(Ctrl|Alt|Shift)$/i.exec(raw.trim());
  if (!m) return null;
  const lower = m[1].toLowerCase();
  if (lower === 'ctrl') return 'Ctrl';
  if (lower === 'alt') return 'Alt';
  return 'Shift';
};

/** 全键位标准化解析（兼容中文 IME Process 键与 Shift+数字上档符，杜绝写出非法键名导致后端 vk=0x00） */
export const normalizeKey = (e: KeyboardEvent): string => {
  const code = e.code || '';
  const key = e.key || '';

  // 1. 空格键
  if (code === 'Space' || key === ' ' || key === 'Spacebar') return 'Space';
  // 2. 小键盘键区
  if (code.startsWith('Numpad')) {
    const num = code.replace('Numpad', '');
    if (/^\d$/.test(num)) return `Num${num}`;
    const numpadMap: Record<string, string> = {
      Add: 'Num+', Subtract: 'Num-', Multiply: 'Num*', Divide: 'Num/', Decimal: 'Num.', Enter: 'NumEnter'
    };
    return numpadMap[num] || `Num${num}`;
  }
  // 3. 功能键 F1 ~ F24
  if (/^F\d{1,2}$/i.test(key)) return key.toUpperCase();
  if (/^F\d{1,2}$/i.test(code)) return code.toUpperCase();
  // 4. 特殊导航、编辑、浏览器与多媒体键
  const keyMap: Record<string, string> = {
    ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ArrowDown: 'Down',
    Enter: 'Enter', Tab: 'Tab', Backspace: 'Backspace', Delete: 'Delete', Home: 'Home', End: 'End',
    PageUp: 'PageUp', PageDown: 'PageDown', Insert: 'Insert', CapsLock: 'CapsLock',
    PrintScreen: 'PrintScreen', ScrollLock: 'ScrollLock', Pause: 'Pause', Clear: 'Clear',
    ContextMenu: 'Apps',
    BrowserBack: 'BrowserBack', BrowserForward: 'BrowserForward',
    BrowserRefresh: 'BrowserRefresh', BrowserHome: 'BrowserHome',
    AudioVolumeMute: 'VolumeMute', VolumeMute: 'VolumeMute',
    AudioVolumeDown: 'VolumeDown', VolumeDown: 'VolumeDown',
    AudioVolumeUp: 'VolumeUp', VolumeUp: 'VolumeUp',
    MediaTrackNext: 'MediaNextTrack', MediaNextTrack: 'MediaNextTrack',
    MediaTrackPrevious: 'MediaPrevTrack', MediaPreviousTrack: 'MediaPrevTrack', MediaPrevTrack: 'MediaPrevTrack',
    MediaStop: 'MediaStop',
    MediaPlayPause: 'MediaPlayPause',
  };
  if (keyMap[key]) return keyMap[key];
  if (keyMap[code]) return keyMap[code];
  // 5. 物理字母/数字/标点键优先按 e.code 解析（解决中文 IME key="Process" 与 Shift+1 key="!"）
  const letterCodeMatch = /^Key([A-Z])$/.exec(code);
  if (letterCodeMatch) return letterCodeMatch[1];
  const digitCodeMatch = /^Digit([0-9])$/.exec(code);
  if (digitCodeMatch) return digitCodeMatch[1];
  if (PHYSICAL_CODE_SYMBOL_MAP[code]) return PHYSICAL_CODE_SYMBOL_MAP[code];
  // 6. 兜底符号键映射（兼容未携带 e.code 的合成事件及 Shift 上档数字/符号）
  const symbolMap: Record<string, string> = {
    '!': '1', '@': '2', '#': '3', '$': '4', '%': '5',
    '^': '6', '&': '7', '*': '8', '(': '9', ')': '0',
    '`': '`', '~': '`',
    '-': '-', '_': '-',
    '=': '=', '+': '=',
    '[': '[', '{': '[',
    ']': ']', '}': ']',
    '\\': '\\', '|': '\\',
    ';': ';', ':': ';',
    "'": "'", '"': "'",
    ',': ',', '<': ',',
    '.': '.', '>': '.',
    '/': '/', '?': '/',
  };
  if (symbolMap[key]) return symbolMap[key];
  // 7. 仅允许标准 ASCII 字母数字，拒绝 IME Process / 全角字符写入损坏配置
  if (/^[A-Za-z0-9]$/.test(key)) return key.toUpperCase();
  if (!key || UNRECORDABLE_KEYS.has(key) || !/^[\x21-\x7E]+$/.test(key)) return '';
  return key;
};

/** 将快捷键字符串安全拆分为键帽数组（完整保留 "+" 与 "Num+" 主键，不产生空键帽） */
export const parseHotkeyTokens = (raw: string): string[] => {
  let remaining = raw.trim();
  if (!remaining) return [];
  const doubleMod = parseDoubleTapModifier(remaining);
  if (doubleMod) return ['Double', doubleMod];

  const tokens: string[] = [];
  const prefixPatterns: Array<[RegExp, string]> = [
    [/^Ctrl\+/i, 'Ctrl'],
    [/^Control\+/i, 'Ctrl'],
    [/^Alt\+/i, 'Alt'],
    [/^Shift\+/i, 'Shift'],
    [/^Win\+/i, 'Win'],
    [/^Meta\+/i, 'Win'],
  ];

  let stripped = true;
  while (stripped && remaining.length > 0) {
    stripped = false;
    for (const [pattern, label] of prefixPatterns) {
      if (pattern.test(remaining)) {
        tokens.push(label);
        remaining = remaining.replace(pattern, '');
        stripped = true;
        break;
      }
    }
  }
  if (remaining.length > 0) {
    tokens.push(remaining);
  }
  return tokens;
};

/** 验证按键组合安全性：单字母、单数字或单标点符号禁止作为全局热键，必须包含 Ctrl、Alt 或 Win */
export const isSafeKeyCombo = (mods: string[], mainKey: string): boolean => {
  if (mods.includes('Ctrl') || mods.includes('Alt') || mods.includes('Win')) {
    return true;
  }
  // 放行功能键 F1 ~ F24
  if (/^F\d{1,2}$/i.test(mainKey)) return true;
  // 放行独立控制键
  if (mainKey === 'PrintScreen' || mainKey === 'ScrollLock' || mainKey === 'Pause') return true;
  // 放行小键盘独立算符
  if (['Num+', 'Num-', 'Num*', 'Num/', 'Num.'].includes(mainKey)) return true;
  // 放行多媒体按键
  if (['VolumeMute', 'VolumeDown', 'VolumeUp', 'MediaNextTrack', 'MediaPrevTrack', 'MediaStop', 'MediaPlayPause'].includes(mainKey)) return true;
  return false;
};
