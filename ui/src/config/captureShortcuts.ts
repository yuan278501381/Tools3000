/* ─────────────────────────────────────────────────────────────────────────────
 * captureShortcuts.ts — 截图界面内上下文快捷键单一事实源 (SSOT)
 *
 * 与「全局快捷键 (hotkeyCatalog.ts)」严格分层隔离:
 *   - 仅在截图选区界面处于活跃状态期间生效，不注册 Windows 系统全局热键；
 *   - 绝不与其他软件产生全局占用冲突，仅在截图上下文作用域内检测键位重叠；
 *   - 默认键值与 C++ src/capture/CaptureShortcutPolicy.h 保持 1:1 绝对一致。
 * ───────────────────────────────────────────────────────────────────────────── */

export type CaptureActionShortcutKey =
  | 'shortcutPin'
  | 'shortcutOcr'
  | 'shortcutTranslate'
  | 'shortcutQrCode'
  | 'shortcutScrollCapture';

export interface CaptureActionShortcutValues {
  shortcutPin: string;
  shortcutOcr: string;
  shortcutTranslate: string;
  shortcutQrCode: string;
  shortcutScrollCapture: string;
}

export const DEFAULT_CAPTURE_ACTION_SHORTCUTS: Readonly<CaptureActionShortcutValues> = {
  shortcutPin: 'Ctrl+T',
  shortcutOcr: 'Ctrl+O',
  shortcutTranslate: 'Ctrl+Shift+T',
  shortcutQrCode: 'Ctrl+Q',
  shortcutScrollCapture: 'Ctrl+L',
} as const;

export interface CaptureActionShortcutSpec {
  readonly key: CaptureActionShortcutKey;
  readonly defaultShortcut: string;
  readonly labelKey: string;
  readonly defaultLabel: string;
  readonly descKey: string;
  readonly defaultDesc: string;
}

export const CAPTURE_ACTION_SHORTCUT_SPECS: readonly CaptureActionShortcutSpec[] = [
  {
    key: 'shortcutPin',
    defaultShortcut: DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutPin,
    labelKey: 'capture.actionShortcutPin',
    defaultLabel: 'Pin Selection to Screen',
    descKey: 'capture.actionShortcutPinDesc',
    defaultDesc: 'Pin the active capture selection onto the screen (also applies to Pin during scrolling capture)',
  },
  {
    key: 'shortcutOcr',
    defaultShortcut: DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutOcr,
    labelKey: 'capture.actionShortcutOcr',
    defaultLabel: 'Extract Text (OCR)',
    descKey: 'capture.actionShortcutOcrDesc',
    defaultDesc: 'Recognize and extract text from the active capture selection',
  },
  {
    key: 'shortcutTranslate',
    defaultShortcut: DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutTranslate,
    labelKey: 'capture.actionShortcutTranslate',
    defaultLabel: 'Translate In-Place',
    descKey: 'capture.actionShortcutTranslateDesc',
    defaultDesc: 'Pin and translate text in-place for the active capture selection',
  },
  {
    key: 'shortcutQrCode',
    defaultShortcut: DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutQrCode,
    labelKey: 'capture.actionShortcutQrCode',
    defaultLabel: 'Scan QR Code',
    descKey: 'capture.actionShortcutQrCodeDesc',
    defaultDesc: 'Scan QR codes offline in the active capture selection and show results',
  },
  {
    key: 'shortcutScrollCapture',
    defaultShortcut: DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutScrollCapture,
    labelKey: 'capture.actionShortcutScrollCapture',
    defaultLabel: 'Scrolling Capture',
    descKey: 'capture.actionShortcutScrollCaptureDesc',
    defaultDesc: 'Start scrolling capture directly from the active capture selection',
  },
] as const;

/** 截图界面内固定的基础系统操作键（用于上下文域内温和冲突提示） */
const CAPTURE_FIXED_RESERVED_COMBOS: ReadonlySet<string> = new Set([
  'ctrl+a',
  'ctrl+c',
  'ctrl+s',
  'ctrl+shift+s',
  'ctrl+z',
  'ctrl+y',
  'ctrl+shift+z',
  'enter',
  'esc',
  'escape',
]);

export function normalizeShortcutForCompare(raw?: string): string {
  return (raw ?? '').trim().toLowerCase();
}

export interface CaptureContextConflictInfo {
  readonly kind: 'duplicate' | 'reserved';
  readonly conflictWithKeys: readonly CaptureActionShortcutKey[];
}

/**
 * 检测截图界面内 5 项自定义快捷键的上下文域内冲突：
 * - duplicate: 与另一项截图自定义动作快捷键绑定了完全相同的键位；
 * - reserved: 与截图内固定基础键（Ctrl+C / Ctrl+S / Ctrl+Z / Enter 等）重叠。
 * 绝不与全局快捷键产生跨作用域误报冲突。
 */
export function detectCaptureContextConflicts(
  values: CaptureActionShortcutValues,
): Partial<Record<CaptureActionShortcutKey, CaptureContextConflictInfo>> {
  const conflicts: Partial<Record<CaptureActionShortcutKey, CaptureContextConflictInfo>> = {};
  const byCombo = new Map<string, CaptureActionShortcutKey[]>();

  for (const spec of CAPTURE_ACTION_SHORTCUT_SPECS) {
    const norm = normalizeShortcutForCompare(values[spec.key]);
    if (!norm) continue;
    const list = byCombo.get(norm) ?? [];
    list.push(spec.key);
    byCombo.set(norm, list);
  }

  for (const spec of CAPTURE_ACTION_SHORTCUT_SPECS) {
    const norm = normalizeShortcutForCompare(values[spec.key]);
    if (!norm) continue;
    const peers = (byCombo.get(norm) ?? []).filter((k) => k !== spec.key);
    if (peers.length > 0) {
      conflicts[spec.key] = { kind: 'duplicate', conflictWithKeys: peers };
    } else if (CAPTURE_FIXED_RESERVED_COMBOS.has(norm)) {
      conflicts[spec.key] = { kind: 'reserved', conflictWithKeys: [] };
    }
  }

  return conflicts;
}

export function isCaptureShortcutsDefault(values: CaptureActionShortcutValues): boolean {
  return (
    values.shortcutPin === DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutPin &&
    values.shortcutOcr === DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutOcr &&
    values.shortcutTranslate === DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutTranslate &&
    values.shortcutQrCode === DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutQrCode &&
    values.shortcutScrollCapture === DEFAULT_CAPTURE_ACTION_SHORTCUTS.shortcutScrollCapture
  );
}
