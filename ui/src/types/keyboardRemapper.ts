/* ─────────────────────────────────────────────────────────────────────────────
 * keyboardRemapper.ts — 统一键盘映射模块前后端 IPC 契约单一事实源 (SSOT)
 * ───────────────────────────────────────────────────────────────────────────── */

export type CapsTapAction = 'toggle_caps' | 'esc' | 'none';
export type RemapTargetType = 'key' | 'combo' | 'builtin' | 'program' | 'text' | 'disabled';
export type RemapRuleTab = 'key' | 'shortcut' | 'caps';
export type CapsPresetId = 'arrows_ijkl' | 'arrows_vim' | 'arrows_esdf';

export interface RemapProgramSpec {
  path: string;
  args: string;
  workingDir: string;
  hideWindow: boolean;
  runAsAdmin: boolean;
}

export interface RemapRuleItem {
  id: string;
  trigger: string;
  targetType: RemapTargetType;
  targetValue: string;
  commandParam?: string;
  program?: RemapProgramSpec;
  onlyWithoutModifiers?: boolean;
  label?: string;
  enabled: boolean;
}

export interface CapsLayerConfig {
  enabled: boolean;
  tapAction: CapsTapAction;
  shiftCapsTogglesNative: boolean;
  rules: RemapRuleItem[];
}

export interface RemapAppProfile {
  id: string;
  name: string;
  processName: string;
  enabled: boolean;
  keyRules: RemapRuleItem[];
  shortcutRules: RemapRuleItem[];
  capsRules: RemapRuleItem[];
}

export interface KeyboardRemapperSettings {
  enabled: boolean;
  excludedApps: string[];
  passthroughShortcuts: string[];
  keyRules: RemapRuleItem[];
  shortcutRules: RemapRuleItem[];
  capsLayer: CapsLayerConfig;
  appProfiles: RemapAppProfile[];
  circuitBreakerTripped?: boolean;
}

export const DEFAULT_PROGRAM_SPEC: RemapProgramSpec = {
  path: '',
  args: '',
  workingDir: '',
  hideWindow: true,
  runAsAdmin: false,
};

export const DEFAULT_KEYBOARD_REMAPPER_SETTINGS: KeyboardRemapperSettings = {
  enabled: false,
  excludedApps: [],
  passthroughShortcuts: [],
  keyRules: [],
  shortcutRules: [],
  capsLayer: {
    enabled: true,
    tapAction: 'toggle_caps',
    shiftCapsTogglesNative: true,
    rules: [],
  },
  appProfiles: [],
};
