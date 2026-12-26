// ─────────────────────────────────────────────────────────────────────────────
// Tools3000 KeyboardRemapper — 零第三方依赖纯 Rust 统一键盘映射与引导层状态机
//
// 核心架构:
//   1. 统一三层规则引擎：
//      - 单键映射 (Key -> Key / Combo / Program / Text / Disabled)
//      - 快捷键映射 (Mods+Key -> Combo / Key / Program / Text / Disabled)
//      - CapsLock 引导层 (长按 CapsLock + Key -> Key / Combo / Program / Text / Disabled)
//   2. 全局规则 + 按前台进程名 (Per-App Profile) 独立覆写 + 黑名单自动避让。
//   3. 滚键零粘滞 (Key Rollover) + 长按防重触发程序护栏 + OS 级硬安全放行 (Ctrl+Alt+Del / Win+L)。
//   4. 256 位兴趣位图 (Trigger Interest Mask) 供 C++ 钩子无锁快路径 <3ns 直通无关按键。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::slice;

pub const VK_CAPITAL: u32 = 0x14;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_MENU: u32 = 0x12;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;
pub const VK_LCONTROL: u32 = 0xA2;
pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_LMENU: u32 = 0xA4;
pub const VK_RMENU: u32 = 0xA5;
pub const VK_KEY_L: u32 = 0x4C;
pub const VK_F1: u32 = 0x70;
pub const VK_F12: u32 = 0x7B;
pub const VK_F13: u32 = 0x7C;
pub const VK_F14: u32 = 0x7D;
pub const VK_F15: u32 = 0x7E;
pub const VK_F16: u32 = 0x7F;
pub const VK_F17: u32 = 0x80;
pub const VK_F18: u32 = 0x81;
pub const VK_F19: u32 = 0x82;
pub const VK_F20: u32 = 0x83;
pub const VK_F21: u32 = 0x84;
pub const VK_F22: u32 = 0x85;
pub const VK_F23: u32 = 0x86;
pub const VK_F24: u32 = 0x87;

/// 判断虚拟键码是否为扩展功能键 F13-F24（承接罗技 G HUB / Logi Options+ / 雷蛇驱动第 6~11 颗扩展键）
#[inline]
pub const fn is_extended_function_key(vk: u32) -> bool {
    vk >= VK_F13 && vk <= VK_F24
}

pub const REMAP_MOD_CTRL: u8 = 0x01;
pub const REMAP_MOD_ALT: u8 = 0x02;
pub const REMAP_MOD_SHIFT: u8 = 0x04;
pub const REMAP_MOD_WIN: u8 = 0x08;

/// 单键规则附加标志位（通过 t3k_remap_add_rule 的 trigger_mods 字段在 rule_kind==0 时透传，零 ABI 破坏）
pub const SINGLE_KEY_FLAG_ONLY_WITHOUT_MODIFIERS: u8 = 0x01;
/// 全屏游戏/应用自动避让精准豁免标志（通过 t3k_remap_add_rule 的 trigger_mods 最高位 0x80 透传，零 ABI 破坏）
pub const REMAP_RULE_FLAG_ALLOW_IN_FULLSCREEN: u8 = 0x80;

/// 输出动作标志位（复用 RemapOutputAction.flags 字段，零 FFI ABI 破坏）
/// 0x01: 触发规则消耗了源修饰键（如快捷键映射 Ctrl+H -> Left），注入目标单键前需软释放源修饰键并在抬起后按物理真态复原
pub const REMAP_ACTION_FLAG_STRIP_SOURCE_MODS: u8 = 0x01;
/// 0x02: 硬件长按自动连发产生的重复 KeyDown，通知 C++ 端复用已建立的软释放计数，零抖动续发目标单键
pub const REMAP_ACTION_FLAG_IS_REPEAT: u8 = 0x02;

/// FFI 输出动作类型
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemapActionKind {
    None = 0,
    KeyDown = 1,
    KeyUp = 2,
    SendCombo = 3,
    SendTextIndex = 4,
    TapToggleCaps = 5,
    TapEscape = 6,
    LaunchProgramIndex = 7,
    ExecCommandIndex = 8,
    ExecMacroIndex = 9,
    ExecWorkflowIndex = 10,
}

/// FFI 规则目标类型编码
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleTargetType {
    Key = 0,
    Combo = 1,
    Text = 2,
    Program = 3,
    Disabled = 4,
    Command = 5,
    Macro = 6,
    Workflow = 7,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemapOutputAction {
    pub kind: u8,
    pub target_mods: u8,
    pub source_mods: u8,
    pub flags: u8,
    pub vk: u32,
    pub payload_index: u32,
}

impl Default for RemapOutputAction {
    fn default() -> Self {
        Self {
            kind: RemapActionKind::None as u8,
            target_mods: 0,
            source_mods: 0,
            flags: 0,
            vk: 0,
            payload_index: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapsTapAction {
    ToggleCaps,
    Escape,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemapTarget {
    Key(u32),
    Combo { mods: u8, vk: u32 },
    Text(u32),
    Program(u32),
    Disabled,
    Command { index: u32, repeatable: bool },
    Macro(u32),
    Workflow(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeldBehavior {
    /// 目标单键：允许原生 KeyRepeat，抬起时发送对应 KeyUp；快捷键映射到单键时保留 source_mods 与剥离标志
    HoldKey {
        vk: u32,
        source_mods: u8,
        strip_source_mods: bool,
    },
    /// 一次性动作（启动程序 / 禁用 / 快捷键改快捷键 / 非连发内置命令）：长按时持续消费但不重复触发，抬起时消费 KeyUp
    OneShotConsumed,
    /// 可连发宏（Caps 引导层内的组合键或文本）：长按允许继续连发，抬起时消费 KeyUp
    RepeatableCombo { target_mods: u8, source_mods: u8, vk: u32 },
    RepeatableText { text_idx: u32, source_mods: u8 },
    /// 可连发内置命令（音量/应用音量/屏幕亮度调节）：允许长按平滑步进，抬起时消费 KeyUp
    RepeatableCommand { index: u32, source_mods: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapsLayerState {
    Idle,
    Pending,
    LayerActive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SingleKeyRule {
    pub target: RemapTarget,
    pub only_without_modifiers: bool,
    pub allow_in_fullscreen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemapRuleEntry {
    pub target: RemapTarget,
    pub allow_in_fullscreen: bool,
}

#[derive(Debug, Default, Clone)]
struct RuleScope {
    key_rules: HashMap<u32, SingleKeyRule>,
    shortcut_rules: HashMap<(u8, u32), RemapRuleEntry>,
    caps_rules: HashMap<u32, RemapRuleEntry>,
}

pub struct RemapperEngine {
    enabled: bool,
    fullscreen_suspended: bool,
    caps_layer_enabled: bool,
    caps_tap_action: CapsTapAction,
    shift_caps_toggles_native: bool,
    excluded_apps: Vec<String>,
    /// 全局透传快捷键白名单 (mods_mask & 0x0F, vk)：
    /// 命中即在任意规则匹配与前台进程判定之前直接原样放行物理按键，彻底解决后台工具（如 SnowShot）热键冲突。
    passthrough_shortcuts: HashSet<(u8, u32)>,
    global_scope: RuleScope,
    app_scopes: HashMap<String, RuleScope>,
    text_table: Vec<String>,
    caps_state: CapsLayerState,
    /// 追踪当前物理按住且已被接管的触发键 -> 释放/连发策略
    active_held_keys: HashMap<u32, HeldBehavior>,
    /// 256 位触发 VK 兴趣掩码（不含 CapsLock 自身，供 C++ 热路径 O(1) 无锁过滤）
    trigger_vk_bitmap: [u64; 4],
}

impl Default for RemapperEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RemapperEngine {
    pub fn new() -> Self {
        Self {
            enabled: false,
            fullscreen_suspended: false,
            caps_layer_enabled: false,
            caps_tap_action: CapsTapAction::ToggleCaps,
            shift_caps_toggles_native: true,
            excluded_apps: Vec::new(),
            passthrough_shortcuts: HashSet::new(),
            global_scope: RuleScope::default(),
            app_scopes: HashMap::new(),
            text_table: Vec::new(),
            caps_state: CapsLayerState::Idle,
            active_held_keys: HashMap::new(),
            trigger_vk_bitmap: [0u64; 4],
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.reset_state();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 同步全屏游戏自动避让挂起状态；切入或切出全屏时重置运行期状态机防粘滞卡键
    pub fn set_fullscreen_suspended(&mut self, suspended: bool) {
        if self.fullscreen_suspended != suspended {
            self.fullscreen_suspended = suspended;
            self.reset_state();
        }
    }

    pub fn is_fullscreen_suspended(&self) -> bool {
        self.fullscreen_suspended
    }

    /// 判断当前规则表中是否存在允许在全屏应用中生效的规则（显式勾选豁免的全局规则或分应用专属规则）
    pub fn has_fullscreen_allowed_rules(&self) -> bool {
        let global_has = self
            .global_scope
            .key_rules
            .values()
            .any(|r| r.allow_in_fullscreen)
            || self
                .global_scope
                .shortcut_rules
                .values()
                .any(|r| r.allow_in_fullscreen)
            || (self.caps_layer_enabled
                && self
                    .global_scope
                    .caps_rules
                    .values()
                    .any(|r| r.allow_in_fullscreen));
        if global_has {
            return true;
        }
        self.app_scopes.values().any(|scope| {
            scope.key_rules.values().any(|r| r.allow_in_fullscreen)
                || scope.shortcut_rules.values().any(|r| r.allow_in_fullscreen)
                || (self.caps_layer_enabled
                    && scope.caps_rules.values().any(|r| r.allow_in_fullscreen))
        })
    }

    fn has_fullscreen_caps_rules_for(&self, fg_exe_lower: &str) -> bool {
        if !self.caps_layer_enabled {
            return false;
        }
        if !fg_exe_lower.is_empty() {
            if let Some(scope) = self.app_scopes.get(fg_exe_lower) {
                if scope.caps_rules.values().any(|r| r.allow_in_fullscreen) {
                    return true;
                }
            }
        }
        self.global_scope
            .caps_rules
            .values()
            .any(|r| r.allow_in_fullscreen)
    }

    pub fn has_active_state(&self) -> bool {
        self.caps_state != CapsLayerState::Idle || !self.active_held_keys.is_empty()
    }

    pub fn reset_state(&mut self) {
        self.caps_state = CapsLayerState::Idle;
        self.active_held_keys.clear();
    }

    pub fn clear_rules(&mut self) {
        self.excluded_apps.clear();
        self.passthrough_shortcuts.clear();
        self.global_scope = RuleScope::default();
        self.app_scopes.clear();
        self.text_table.clear();
        self.trigger_vk_bitmap = [0u64; 4];
        self.reset_state();
    }

    pub fn set_caps_options(
        &mut self,
        caps_layer_enabled: bool,
        tap_action: CapsTapAction,
        shift_caps_native: bool,
    ) {
        self.caps_layer_enabled = caps_layer_enabled;
        self.caps_tap_action = tap_action;
        self.shift_caps_toggles_native = shift_caps_native;
        if caps_layer_enabled {
            self.mark_trigger_vk(VK_CAPITAL);
        }
    }

    pub fn add_excluded_app(&mut self, exe: &str) {
        let norm = normalize_exe(exe);
        if !norm.is_empty() && !self.excluded_apps.contains(&norm) {
            self.excluded_apps.push(norm);
        }
    }

    pub fn add_passthrough_shortcut(&mut self, mods: u8, vk: u32) {
        if vk == 0 {
            return;
        }
        self.passthrough_shortcuts.insert((mods & 0x0F, vk));
    }

    fn is_passthrough_shortcut(&self, mods_mask: u8, vk: u32) -> bool {
        !self.passthrough_shortcuts.is_empty()
            && self.passthrough_shortcuts.contains(&(mods_mask & 0x0F, vk))
    }

    pub fn add_text(&mut self, text: &str) -> u32 {
        let idx = self.text_table.len() as u32;
        self.text_table.push(text.to_string());
        idx
    }

    pub fn get_text(&self, idx: u32) -> Option<&str> {
        self.text_table.get(idx as usize).map(|s| s.as_str())
    }

    fn mark_trigger_vk(&mut self, vk: u32) {
        if vk > 0 && vk < 256 {
            let word = (vk / 64) as usize;
            let bit = vk % 64;
            self.trigger_vk_bitmap[word] |= 1u64 << bit;
        }
    }

    pub fn trigger_vk_bitmap(&self) -> [u64; 4] {
        self.trigger_vk_bitmap
    }

    pub fn add_key_rule(&mut self, app_exe: &str, trigger_vk: u32, target: RemapTarget) {
        self.add_key_rule_with_full_options(app_exe, trigger_vk, target, false, false);
    }

    pub fn add_key_rule_with_options(
        &mut self,
        app_exe: &str,
        trigger_vk: u32,
        target: RemapTarget,
        only_without_modifiers: bool,
    ) {
        self.add_key_rule_with_full_options(
            app_exe,
            trigger_vk,
            target,
            only_without_modifiers,
            false,
        );
    }

    pub fn add_key_rule_with_full_options(
        &mut self,
        app_exe: &str,
        trigger_vk: u32,
        target: RemapTarget,
        only_without_modifiers: bool,
        allow_in_fullscreen: bool,
    ) {
        if trigger_vk == 0 {
            return;
        }
        self.mark_trigger_vk(trigger_vk);
        let norm = normalize_exe(app_exe);
        // 分应用专属规则天然豁免全屏避让（用户已明确限定目标应用，该应用全屏时自动生效）
        let effective_allow_fs = allow_in_fullscreen || !norm.is_empty();
        let rule = SingleKeyRule {
            target,
            only_without_modifiers,
            allow_in_fullscreen: effective_allow_fs,
        };
        if norm.is_empty() {
            self.global_scope.key_rules.insert(trigger_vk, rule);
        } else {
            self.app_scopes
                .entry(norm)
                .or_default()
                .key_rules
                .insert(trigger_vk, rule);
        }
    }

    pub fn add_shortcut_rule(
        &mut self,
        app_exe: &str,
        trigger_mods: u8,
        trigger_vk: u32,
        target: RemapTarget,
    ) {
        self.add_shortcut_rule_with_options(app_exe, trigger_mods, trigger_vk, target, false);
    }

    pub fn add_shortcut_rule_with_options(
        &mut self,
        app_exe: &str,
        trigger_mods: u8,
        trigger_vk: u32,
        target: RemapTarget,
        allow_in_fullscreen: bool,
    ) {
        let clean_mods = trigger_mods & 0x0F;
        if trigger_vk == 0 || clean_mods == 0 {
            return;
        }
        // OS 级硬安全放行保护：拒绝将 Ctrl+Alt+Delete 或 Win+L 注册为可拦截触发器
        if is_os_protected_shortcut(clean_mods, trigger_vk) {
            return;
        }
        self.mark_trigger_vk(trigger_vk);
        let norm = normalize_exe(app_exe);
        let effective_allow_fs = allow_in_fullscreen || !norm.is_empty();
        let entry = RemapRuleEntry {
            target,
            allow_in_fullscreen: effective_allow_fs,
        };
        let key = (clean_mods, trigger_vk);
        if norm.is_empty() {
            self.global_scope.shortcut_rules.insert(key, entry);
        } else {
            self.app_scopes
                .entry(norm)
                .or_default()
                .shortcut_rules
                .insert(key, entry);
        }
    }

    pub fn add_caps_rule(&mut self, app_exe: &str, trigger_vk: u32, target: RemapTarget) {
        self.add_caps_rule_with_options(app_exe, trigger_vk, target, false);
    }

    pub fn add_caps_rule_with_options(
        &mut self,
        app_exe: &str,
        trigger_vk: u32,
        target: RemapTarget,
        allow_in_fullscreen: bool,
    ) {
        if trigger_vk == 0 {
            return;
        }
        let norm = normalize_exe(app_exe);
        let effective_allow_fs = allow_in_fullscreen || !norm.is_empty();
        let entry = RemapRuleEntry {
            target,
            allow_in_fullscreen: effective_allow_fs,
        };
        if norm.is_empty() {
            self.global_scope.caps_rules.insert(trigger_vk, entry);
        } else {
            self.app_scopes
                .entry(norm)
                .or_default()
                .caps_rules
                .insert(trigger_vk, entry);
        }
    }

    fn is_excluded(&self, fg_exe_lower: &str) -> bool {
        if fg_exe_lower.is_empty() {
            return false;
        }
        self.excluded_apps.iter().any(|e| e == fg_exe_lower)
    }

    fn lookup_key_rule(&self, fg_exe_lower: &str, vk: u32) -> Option<&SingleKeyRule> {
        if !fg_exe_lower.is_empty() {
            if let Some(scope) = self.app_scopes.get(fg_exe_lower) {
                if let Some(r) = scope.key_rules.get(&vk) {
                    return (!self.fullscreen_suspended || r.allow_in_fullscreen).then_some(r);
                }
            }
        }
        self.global_scope
            .key_rules
            .get(&vk)
            .filter(|r| !self.fullscreen_suspended || r.allow_in_fullscreen)
    }

    fn lookup_shortcut_rule(
        &self,
        fg_exe_lower: &str,
        mods: u8,
        vk: u32,
    ) -> Option<&RemapTarget> {
        let key = (mods & 0x0F, vk);
        if !fg_exe_lower.is_empty() {
            if let Some(scope) = self.app_scopes.get(fg_exe_lower) {
                if let Some(entry) = scope.shortcut_rules.get(&key) {
                    return (!self.fullscreen_suspended || entry.allow_in_fullscreen)
                        .then_some(&entry.target);
                }
            }
        }
        self.global_scope
            .shortcut_rules
            .get(&key)
            .filter(|entry| !self.fullscreen_suspended || entry.allow_in_fullscreen)
            .map(|entry| &entry.target)
    }

    fn lookup_caps_rule(&self, fg_exe_lower: &str, vk: u32) -> Option<&RemapTarget> {
        if !fg_exe_lower.is_empty() {
            if let Some(scope) = self.app_scopes.get(fg_exe_lower) {
                if let Some(entry) = scope.caps_rules.get(&vk) {
                    return (!self.fullscreen_suspended || entry.allow_in_fullscreen)
                        .then_some(&entry.target);
                }
            }
        }
        self.global_scope
            .caps_rules
            .get(&vk)
            .filter(|entry| !self.fullscreen_suspended || entry.allow_in_fullscreen)
            .map(|entry| &entry.target)
    }

    fn dispatch_target(
        &mut self,
        trigger_vk: u32,
        source_mods: u8,
        target: RemapTarget,
        allow_combo_repeat: bool,
        strip_source_mods: bool,
        out: &mut Vec<RemapOutputAction>,
    ) {
        match target {
            RemapTarget::Key(target_vk) => {
                let strip = strip_source_mods && source_mods != 0;
                self.active_held_keys.insert(
                    trigger_vk,
                    HeldBehavior::HoldKey {
                        vk: target_vk,
                        source_mods,
                        strip_source_mods: strip,
                    },
                );
                out.push(RemapOutputAction {
                    kind: RemapActionKind::KeyDown as u8,
                    target_mods: 0,
                    source_mods,
                    flags: if strip {
                        REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
                    } else {
                        0
                    },
                    vk: target_vk,
                    payload_index: 0,
                });
            }
            RemapTarget::Combo { mods, vk: target_vk } => {
                if allow_combo_repeat {
                    self.active_held_keys.insert(
                        trigger_vk,
                        HeldBehavior::RepeatableCombo {
                            target_mods: mods,
                            source_mods,
                            vk: target_vk,
                        },
                    );
                } else {
                    self.active_held_keys
                        .insert(trigger_vk, HeldBehavior::OneShotConsumed);
                }
                out.push(RemapOutputAction {
                    kind: RemapActionKind::SendCombo as u8,
                    target_mods: mods,
                    source_mods,
                    flags: 0,
                    vk: target_vk,
                    payload_index: 0,
                });
            }
            RemapTarget::Text(text_idx) => {
                if allow_combo_repeat {
                    self.active_held_keys.insert(
                        trigger_vk,
                        HeldBehavior::RepeatableText {
                            text_idx,
                            source_mods,
                        },
                    );
                } else {
                    self.active_held_keys
                        .insert(trigger_vk, HeldBehavior::OneShotConsumed);
                }
                out.push(RemapOutputAction {
                    kind: RemapActionKind::SendTextIndex as u8,
                    target_mods: 0,
                    source_mods,
                    flags: 0,
                    vk: 0,
                    payload_index: text_idx,
                });
            }
            RemapTarget::Program(prog_idx) => {
                // 启动程序严格一次性防重触发：即使按住键触发键盘自动连发也绝不重复拉起进程
                self.active_held_keys
                    .insert(trigger_vk, HeldBehavior::OneShotConsumed);
                out.push(RemapOutputAction {
                    kind: RemapActionKind::LaunchProgramIndex as u8,
                    target_mods: 0,
                    source_mods,
                    flags: 0,
                    vk: 0,
                    payload_index: prog_idx,
                });
            }
            RemapTarget::Disabled => {
                self.active_held_keys
                    .insert(trigger_vk, HeldBehavior::OneShotConsumed);
            }
            RemapTarget::Command { index, repeatable } => {
                if repeatable {
                    self.active_held_keys.insert(
                        trigger_vk,
                        HeldBehavior::RepeatableCommand { index, source_mods },
                    );
                } else {
                    self.active_held_keys
                        .insert(trigger_vk, HeldBehavior::OneShotConsumed);
                }
                out.push(RemapOutputAction {
                    kind: RemapActionKind::ExecCommandIndex as u8,
                    target_mods: 0,
                    source_mods,
                    flags: 0,
                    vk: 0,
                    payload_index: index,
                });
            }
            RemapTarget::Macro(macro_idx) => {
                // 多步键序宏严格一次性防重触发：长按自动连发一律吞没，并通知 C++ 软剥离源修饰键防串键
                let strip = strip_source_mods && source_mods != 0;
                self.active_held_keys
                    .insert(trigger_vk, HeldBehavior::OneShotConsumed);
                out.push(RemapOutputAction {
                    kind: RemapActionKind::ExecMacroIndex as u8,
                    target_mods: 0,
                    source_mods,
                    flags: if strip {
                        REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
                    } else {
                        0
                    },
                    vk: 0,
                    payload_index: macro_idx,
                });
            }
            RemapTarget::Workflow(workflow_idx) => {
                // 动作流触发严格一次性防重触发：长按自动连发一律吞没，并携带源修饰键信息供后台剥离
                let strip = strip_source_mods && source_mods != 0;
                self.active_held_keys
                    .insert(trigger_vk, HeldBehavior::OneShotConsumed);
                out.push(RemapOutputAction {
                    kind: RemapActionKind::ExecWorkflowIndex as u8,
                    target_mods: 0,
                    source_mods,
                    flags: if strip {
                        REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
                    } else {
                        0
                    },
                    vk: 0,
                    payload_index: workflow_idx,
                });
            }
        }
    }

    /// 处理单条底层键盘事件，返回 true 表示消费原事件
    pub fn process_key(
        &mut self,
        vk: u32,
        is_down: bool,
        mods_mask: u8,
        fg_exe: &str,
        out: &mut Vec<RemapOutputAction>,
    ) -> bool {
        out.clear();
        if !self.enabled {
            return false;
        }

        // 0. 绝对系统安全护栏：Ctrl+Alt+Delete 与 Win+L 永不拦截
        if is_os_protected_shortcut(mods_mask, vk) {
            return false;
        }

        // 1. 优先处理已被接管按键的 KeyUp 配对与长按连发（即使期间切换窗口或先松开修饰键/CapsLock 也不卡键！）
        if !is_down {
            if let Some(held) = self.active_held_keys.remove(&vk) {
                if let HeldBehavior::HoldKey {
                    vk: target_vk,
                    source_mods,
                    strip_source_mods,
                } = held
                {
                    out.push(RemapOutputAction {
                        kind: RemapActionKind::KeyUp as u8,
                        source_mods,
                        flags: if strip_source_mods {
                            REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
                        } else {
                            0
                        },
                        vk: target_vk,
                        ..Default::default()
                    });
                }
                return true;
            }
        } else if let Some(&held) = self.active_held_keys.get(&vk) {
            match held {
                HeldBehavior::HoldKey {
                    vk: target_vk,
                    source_mods,
                    strip_source_mods,
                } => {
                    let flags = (if strip_source_mods {
                        REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
                    } else {
                        0
                    }) | REMAP_ACTION_FLAG_IS_REPEAT;
                    out.push(RemapOutputAction {
                        kind: RemapActionKind::KeyDown as u8,
                        source_mods,
                        flags,
                        vk: target_vk,
                        ..Default::default()
                    });
                }
                HeldBehavior::RepeatableCombo {
                    target_mods,
                    source_mods,
                    vk: target_vk,
                } => {
                    out.push(RemapOutputAction {
                        kind: RemapActionKind::SendCombo as u8,
                        target_mods,
                        source_mods,
                        vk: target_vk,
                        ..Default::default()
                    });
                }
                HeldBehavior::RepeatableText {
                    text_idx,
                    source_mods,
                } => {
                    out.push(RemapOutputAction {
                        kind: RemapActionKind::SendTextIndex as u8,
                        source_mods,
                        payload_index: text_idx,
                        ..Default::default()
                    });
                }
                HeldBehavior::RepeatableCommand { index, source_mods } => {
                    out.push(RemapOutputAction {
                        kind: RemapActionKind::ExecCommandIndex as u8,
                        source_mods,
                        payload_index: index,
                        ..Default::default()
                    });
                }
                HeldBehavior::OneShotConsumed => {
                    // 持续消费长按连发，绝不泄漏原键或重复启动外部程序
                }
            }
            return true;
        }

        // 1.5 全局透传快捷键白名单（无需检查前台进程名，严格早于 CapsLock 层 / 快捷键层 / 单键层！）：
        // 命中即原样放行物理按键，绝不消费、绝不改写为 LLKHF_INJECTED，彻底解决后台工具（如 SnowShot）全局热键冲突。
        if self.is_passthrough_shortcut(mods_mask, vk) {
            return false;
        }

        let fg_lower = normalize_exe(fg_exe);
        if self.caps_state == CapsLayerState::Idle && self.is_excluded(&fg_lower) {
            return false;
        }

        // 2. CapsLock 引导层逻辑（仅在 caps_layer_enabled 开启时接管 CapsLock）
        if self.caps_layer_enabled && vk == VK_CAPITAL {
            // 全屏避让挂起态下，若当前前台进程不存在允许在全屏生效的 CapsLock 规则，则完全放行原生 CapsLock 给全屏游戏
            if self.fullscreen_suspended
                && self.caps_state == CapsLayerState::Idle
                && !self.has_fullscreen_caps_rules_for(&fg_lower)
            {
                return false;
            }
            if is_down {
                if self.caps_state == CapsLayerState::Idle
                    && self.shift_caps_toggles_native
                    && (mods_mask & REMAP_MOD_SHIFT) != 0
                {
                    return false;
                }
                if self.caps_state == CapsLayerState::Idle {
                    self.caps_state = CapsLayerState::Pending;
                }
                return true;
            } else {
                match self.caps_state {
                    CapsLayerState::Idle => return false,
                    CapsLayerState::Pending => {
                        self.caps_state = CapsLayerState::Idle;
                        match self.caps_tap_action {
                            CapsTapAction::ToggleCaps => out.push(RemapOutputAction {
                                kind: RemapActionKind::TapToggleCaps as u8,
                                vk: VK_CAPITAL,
                                ..Default::default()
                            }),
                            CapsTapAction::Escape => out.push(RemapOutputAction {
                                kind: RemapActionKind::TapEscape as u8,
                                vk: VK_ESCAPE,
                                ..Default::default()
                            }),
                            CapsTapAction::None => {}
                        }
                        return true;
                    }
                    CapsLayerState::LayerActive => {
                        self.caps_state = CapsLayerState::Idle;
                        return true;
                    }
                }
            }
        }

        // 3. 若 CapsLock 当前处于按住态 (Pending / LayerActive)，优先仲裁引导层映射
        if self.caps_layer_enabled && self.caps_state != CapsLayerState::Idle {
            if is_modifier_vk(vk) {
                return false;
            }
            if is_down {
                if let Some(target) = self.lookup_caps_rule(&fg_lower, vk).cloned() {
                    self.caps_state = CapsLayerState::LayerActive;
                    // Caps 引导层保持修饰键正向透传（如 Caps+Shift+H -> Shift+Left 选字），严禁置位剥离标志
                    self.dispatch_target(vk, mods_mask, target, true, false, out);
                    return true;
                }
            }
            return false;
        }

        // 非引导层态：仅在按下瞬间判定快捷键映射与单键映射
        if !is_down {
            return false;
        }

        // 4. 快捷键映射 (Mods + Key -> Target)：优先于单键映射
        if mods_mask != 0 && !is_modifier_vk(vk) {
            if let Some(target) = self.lookup_shortcut_rule(&fg_lower, mods_mask, vk).cloned() {
                // 快捷键触发组合键/文本/程序均采用单次触发（防按住 Ctrl+Q 连关 20 个标签页）；
                // 快捷键映射到单键（如 Ctrl+H -> Left）已消耗源修饰键，必须置位 strip_source_mods=true 防止串键！
                self.dispatch_target(vk, mods_mask, target, false, true, out);
                return true;
            }
        }

        // 5. 单键映射 (Single Key -> Key / Combo / Program / Text / Disabled)
        if let Some(rule) = self.lookup_key_rule(&fg_lower, vk).cloned() {
            if rule.only_without_modifiers && mods_mask != 0 {
                return false;
            }
            match rule.target {
                RemapTarget::Key(_) => {
                    // 单键 -> 单键默认支持透传当前物理修饰键（例如 Insert -> Delete 时，Shift+Insert 自动成为 Shift+Delete）；
                    // 若规则显式开启 only_without_modifiers，则上方已放行带任意修饰键的组合。
                    self.dispatch_target(vk, mods_mask, rule.target, false, false, out);
                    return true;
                }
                _ => {
                    // 单键 -> 组合键 / 启动程序 / 文本 / 禁用 仅在无修饰键按下时生效，避免误伤 Ctrl/Alt/Shift 组合
                    if mods_mask == 0 {
                        self.dispatch_target(vk, 0, rule.target, false, false, out);
                        return true;
                    }
                }
            }
        }

        false
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

fn is_os_protected_shortcut(mods_mask: u8, vk: u32) -> bool {
    // Ctrl + Alt + Delete
    if vk == VK_DELETE
        && (mods_mask & (REMAP_MOD_CTRL | REMAP_MOD_ALT)) == (REMAP_MOD_CTRL | REMAP_MOD_ALT)
    {
        return true;
    }
    // Win + L (锁屏)
    if vk == VK_KEY_L && (mods_mask & REMAP_MOD_WIN) != 0 {
        return true;
    }
    false
}

fn normalize_exe(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let base = trimmed
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(trimmed);
    base.to_ascii_lowercase()
}

fn target_from_ffi(target_type: u8, target_mods: u8, target_vk: u32, payload_index: u32) -> Option<RemapTarget> {
    match target_type {
        0 => (target_vk != 0).then_some(RemapTarget::Key(target_vk)),
        1 => (target_vk != 0).then_some(RemapTarget::Combo {
            mods: target_mods & 0x0F,
            vk: target_vk,
        }),
        2 => Some(RemapTarget::Text(payload_index)),
        3 => Some(RemapTarget::Program(payload_index)),
        4 => Some(RemapTarget::Disabled),
        5 => Some(RemapTarget::Command {
            index: payload_index,
            repeatable: (target_mods & 0x01) != 0,
        }),
        6 => Some(RemapTarget::Macro(payload_index)),
        7 => Some(RemapTarget::Workflow(payload_index)),
        _ => None,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// C ABI FFI 导出层
// ─────────────────────────────────────────────────────────────────────────────

#[unsafe(no_mangle)]
pub extern "C" fn t3k_remap_create() -> *mut RemapperEngine {
    Box::into_raw(Box::new(RemapperEngine::new()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_destroy(ptr: *mut RemapperEngine) { unsafe {
    if !ptr.is_null() {
        drop(Box::from_raw(ptr));
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_set_enabled(ptr: *mut RemapperEngine, enabled: u8) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        engine.set_enabled(enabled != 0);
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_set_fullscreen_suspended(
    ptr: *mut RemapperEngine,
    suspended: u8,
) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        engine.set_fullscreen_suspended(suspended != 0);
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_has_fullscreen_allowed_rules(
    ptr: *const RemapperEngine,
) -> u8 { unsafe {
    match ptr.as_ref() {
        Some(engine) if engine.has_fullscreen_allowed_rules() => 1,
        _ => 0,
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_reset_state(ptr: *mut RemapperEngine) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        engine.reset_state();
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_has_active_state(ptr: *const RemapperEngine) -> u8 { unsafe {
    match ptr.as_ref() {
        Some(engine) if engine.has_active_state() => 1,
        _ => 0,
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_get_trigger_bitmap(
    ptr: *const RemapperEngine,
    out_words: *mut u64,
) { unsafe {
    if let Some(engine) = ptr.as_ref() {
        if !out_words.is_null() {
            let bits = engine.trigger_vk_bitmap();
            let dst = slice::from_raw_parts_mut(out_words, 4);
            dst.copy_from_slice(&bits);
        }
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_clear_rules(ptr: *mut RemapperEngine) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        engine.clear_rules();
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_set_caps_options(
    ptr: *mut RemapperEngine,
    caps_layer_enabled: u8,
    tap_action_code: u8,
    shift_caps_native: u8,
) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        let tap = match tap_action_code {
            1 => CapsTapAction::Escape,
            2 => CapsTapAction::None,
            _ => CapsTapAction::ToggleCaps,
        };
        engine.set_caps_options(caps_layer_enabled != 0, tap, shift_caps_native != 0);
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_add_excluded_app(
    ptr: *mut RemapperEngine,
    exe_utf8: *const u8,
    exe_len: usize,
) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        if !exe_utf8.is_null() && exe_len > 0 {
            let bytes = slice::from_raw_parts(exe_utf8, exe_len);
            if let Ok(s) = std::str::from_utf8(bytes) {
                engine.add_excluded_app(s);
            }
        }
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_add_passthrough_shortcut(
    ptr: *mut RemapperEngine,
    mods: u8,
    vk: u32,
) { unsafe {
    if let Some(engine) = ptr.as_mut() {
        engine.add_passthrough_shortcut(mods, vk);
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_add_text(
    ptr: *mut RemapperEngine,
    text_utf8: *const u8,
    text_len: usize,
) -> u32 { unsafe {
    if let Some(engine) = ptr.as_mut() {
        if !text_utf8.is_null() && text_len > 0 {
            let bytes = slice::from_raw_parts(text_utf8, text_len);
            if let Ok(s) = std::str::from_utf8(bytes) {
                return engine.add_text(s);
            }
        }
    }
    u32::MAX
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_get_text(
    ptr: *const RemapperEngine,
    text_index: u32,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> u8 { unsafe {
    if let Some(engine) = ptr.as_ref() {
        if let Some(text) = engine.get_text(text_index) {
            if !out_ptr.is_null() {
                *out_ptr = text.as_ptr();
            }
            if !out_len.is_null() {
                *out_len = text.len();
            }
            return 1;
        }
    }
    0
}}

/// rule_kind: 0 = single key rule, 1 = shortcut rule, 2 = caps leader layer rule
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_add_rule(
    ptr: *mut RemapperEngine,
    rule_kind: u8,
    app_exe_utf8: *const u8,
    app_exe_len: usize,
    trigger_mods: u8,
    trigger_vk: u32,
    target_type: u8,
    target_mods: u8,
    target_vk: u32,
    payload_index: u32,
) { unsafe {
    let Some(engine) = ptr.as_mut() else {
        return;
    };
    let Some(target) = target_from_ffi(target_type, target_mods, target_vk, payload_index) else {
        return;
    };
    let app_str = if !app_exe_utf8.is_null() && app_exe_len > 0 {
        let bytes = slice::from_raw_parts(app_exe_utf8, app_exe_len);
        std::str::from_utf8(bytes).unwrap_or("")
    } else {
        ""
    };

    let allow_in_fullscreen = (trigger_mods & REMAP_RULE_FLAG_ALLOW_IN_FULLSCREEN) != 0;
    let clean_mods = trigger_mods & 0x0F;

    match rule_kind {
        0 => engine.add_key_rule_with_full_options(
            app_str,
            trigger_vk,
            target,
            (clean_mods & SINGLE_KEY_FLAG_ONLY_WITHOUT_MODIFIERS) != 0,
            allow_in_fullscreen,
        ),
        1 => engine.add_shortcut_rule_with_options(
            app_str,
            clean_mods,
            trigger_vk,
            target,
            allow_in_fullscreen,
        ),
        2 => engine.add_caps_rule_with_options(app_str, trigger_vk, target, allow_in_fullscreen),
        _ => {}
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_remap_process_key(
    ptr: *mut RemapperEngine,
    vk: u32,
    is_down: u8,
    mods_mask: u8,
    fg_exe_utf8: *const u8,
    fg_exe_len: usize,
    out_actions: *mut RemapOutputAction,
    max_actions: usize,
    out_count: *mut usize,
) -> u8 { unsafe {
    let Some(engine) = ptr.as_mut() else {
        return 0;
    };
    let fg = if !fg_exe_utf8.is_null() && fg_exe_len > 0 {
        let bytes = slice::from_raw_parts(fg_exe_utf8, fg_exe_len);
        std::str::from_utf8(bytes).unwrap_or("")
    } else {
        ""
    };
    let mut actions = Vec::with_capacity(4);
    let consumed = engine.process_key(vk, is_down != 0, mods_mask, fg, &mut actions);
    let copy_len = actions.len().min(max_actions);
    if !out_actions.is_null() && copy_len > 0 {
        let dst = slice::from_raw_parts_mut(out_actions, copy_len);
        dst.copy_from_slice(&actions[..copy_len]);
    }
    if !out_count.is_null() {
        *out_count = copy_len;
    }
    if consumed { 1 } else { 0 }
}}

// ─────────────────────────────────────────────────────────────────────────────
// 单元测试 (覆盖 Issue #58 全场景 + CapsLock 引导层 + 滚键防卡键 + 安全护栏)
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const VK_INSERT: u32 = 0x2D;
    const VK_F1: u32 = 0x70;
    const VK_F2: u32 = 0x71;
    const VK_TAB: u32 = 0x09;
    const VK_UP: u32 = 0x26;

    #[test]
    fn single_key_to_key_and_rollover_release() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // CapsLock -> Esc (when CapsLayer disabled), Insert -> Delete, F1 -> F2
        eng.add_key_rule("", VK_CAPITAL, RemapTarget::Key(VK_ESCAPE));
        eng.add_key_rule("", VK_INSERT, RemapTarget::Key(VK_DELETE));
        eng.add_key_rule("", VK_F1, RemapTarget::Key(VK_F2));

        let mut acts = Vec::new();
        assert!(eng.process_key(VK_CAPITAL, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_ESCAPE);

        // 即使期间焦点切换，松开 CapsLock 仍必须准确释放 Esc
        assert!(eng.process_key(VK_CAPITAL, false, 0, "chrome.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_ESCAPE);

        // Insert -> Delete 允许连带修饰键透传
        assert!(eng.process_key(VK_INSERT, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts[0].vk, VK_DELETE);
        assert!(eng.process_key(VK_INSERT, false, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_DELETE);
    }

    #[test]
    fn single_key_to_combo_and_program_no_repeat_storm() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // F1 -> Win+Tab, Insert -> LaunchProgram(0)
        eng.add_key_rule(
            "",
            VK_F1,
            RemapTarget::Combo {
                mods: REMAP_MOD_WIN,
                vk: VK_TAB,
            },
        );
        eng.add_key_rule("", VK_INSERT, RemapTarget::Program(0));

        let mut acts = Vec::new();
        // Plain F1 triggers Win+Tab
        assert!(eng.process_key(VK_F1, true, 0, "explorer.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::SendCombo as u8);
        assert_eq!(acts[0].target_mods, REMAP_MOD_WIN);
        assert_eq!(acts[0].vk, VK_TAB);
        // Key hold repeat does NOT spam Win+Tab
        assert!(eng.process_key(VK_F1, true, 0, "explorer.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key(VK_F1, false, 0, "explorer.exe", &mut acts));
        assert!(acts.is_empty());

        // Ctrl+F1 does NOT trigger plain F1 -> Combo rule
        assert!(!eng.process_key(VK_F1, true, REMAP_MOD_CTRL, "explorer.exe", &mut acts));

        // Insert launches program ONCE; key-hold auto-repeat is swallowed with 0 extra launches!
        assert!(eng.process_key(VK_INSERT, true, 0, "explorer.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::LaunchProgramIndex as u8);
        assert_eq!(acts[0].payload_index, 0);
        for _ in 0..5 {
            assert!(eng.process_key(VK_INSERT, true, 0, "explorer.exe", &mut acts));
            assert!(acts.is_empty());
        }
        assert!(eng.process_key(VK_INSERT, false, 0, "explorer.exe", &mut acts));
        assert!(acts.is_empty());
    }

    #[test]
    fn shortcut_to_shortcut_with_per_app_override_and_os_safety() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // Global: Ctrl+Q -> Ctrl+W, Win+Alt+V -> Win+Shift+V
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_CTRL,
            'Q' as u32,
            RemapTarget::Combo {
                mods: REMAP_MOD_CTRL,
                vk: 'W' as u32,
            },
        );
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_WIN | REMAP_MOD_ALT,
            'V' as u32,
            RemapTarget::Combo {
                mods: REMAP_MOD_WIN | REMAP_MOD_SHIFT,
                vk: 'V' as u32,
            },
        );
        // App override for code.exe: Ctrl+Q -> Program(7)
        eng.add_shortcut_rule("code.exe", REMAP_MOD_CTRL, 'Q' as u32, RemapTarget::Program(7));
        // OS protected shortcuts must be rejected
        eng.add_shortcut_rule("", REMAP_MOD_WIN, VK_KEY_L, RemapTarget::Disabled);
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            VK_DELETE,
            RemapTarget::Disabled,
        );

        let mut acts = Vec::new();
        // In chrome.exe -> global Ctrl+Q -> Ctrl+W
        assert!(eng.process_key('Q' as u32, true, REMAP_MOD_CTRL, "chrome.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::SendCombo as u8);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].target_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].vk, 'W' as u32);
        assert!(eng.process_key('Q' as u32, false, REMAP_MOD_CTRL, "chrome.exe", &mut acts));

        // In code.exe -> app override fires Program(7)
        assert!(eng.process_key('Q' as u32, true, REMAP_MOD_CTRL, "CODE.EXE", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::LaunchProgramIndex as u8);
        assert_eq!(acts[0].payload_index, 7);
        assert!(eng.process_key('Q' as u32, false, REMAP_MOD_CTRL, "CODE.EXE", &mut acts));

        // Win+Alt+V -> Win+Shift+V preserves source_mods for Delta Modifier Injection
        assert!(eng.process_key(
            'V' as u32,
            true,
            REMAP_MOD_WIN | REMAP_MOD_ALT,
            "notepad.exe",
            &mut acts
        ));
        assert_eq!(acts[0].source_mods, REMAP_MOD_WIN | REMAP_MOD_ALT);
        assert_eq!(acts[0].target_mods, REMAP_MOD_WIN | REMAP_MOD_SHIFT);
        assert_eq!(acts[0].vk, 'V' as u32);
        assert!(eng.process_key('V' as u32, false, 0, "notepad.exe", &mut acts));

        // OS protected Win+L & Ctrl+Alt+Del never intercepted
        assert!(!eng.process_key(VK_KEY_L, true, REMAP_MOD_WIN, "notepad.exe", &mut acts));
        assert!(!eng.process_key(
            VK_DELETE,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            "notepad.exe",
            &mut acts
        ));
    }

    #[test]
    fn caps_leader_layer_rollover_and_exclusion() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::Escape, true);
        eng.add_excluded_app("cs2.exe");
        eng.add_caps_rule("", 'I' as u32, RemapTarget::Key(VK_UP));

        let mut acts = Vec::new();
        // Excluded game passes straight through
        assert!(!eng.process_key(VK_CAPITAL, true, 0, "cs2.exe", &mut acts));
        // Shift+Caps passes through natively
        assert!(!eng.process_key(VK_CAPITAL, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        // Tap Caps -> Escape
        assert!(eng.process_key(VK_CAPITAL, true, 0, "code.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key(VK_CAPITAL, false, 0, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::TapEscape as u8);

        // Hold Caps + I, release Caps BEFORE releasing I (rollover protection)
        assert!(eng.process_key(VK_CAPITAL, true, 0, "code.exe", &mut acts));
        assert!(eng.process_key('I' as u32, true, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_UP);
        assert!(eng.process_key(VK_CAPITAL, false, 0, "code.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key('I' as u32, false, 0, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_UP);
        assert!(!eng.has_active_state());
    }

    #[test]
    fn builtin_command_oneshot_and_repeatable_across_layers() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::ToggleCaps, true);

        // 单键: Esc -> 内置命令 0 (MinimizeWindow, 不可连发)
        eng.add_key_rule(
            "",
            VK_ESCAPE,
            RemapTarget::Command {
                index: 0,
                repeatable: false,
            },
        );
        // 快捷键: Alt+M -> 内置命令 1 (WindowKitMinimizeToTray, 不可连发)
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_ALT,
            'M' as u32,
            RemapTarget::Command {
                index: 1,
                repeatable: false,
            },
        );
        // Caps 层: Caps+Equal -> 内置命令 2 (AppVolumeUp, 可连发)
        eng.add_caps_rule(
            "",
            0xBB,
            RemapTarget::Command {
                index: 2,
                repeatable: true,
            },
        );

        let mut acts = Vec::new();
        // 1. 纯 Esc 触发一次内置命令 0，长按连发必须吞掉不重复触发
        assert!(eng.process_key(VK_ESCAPE, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecCommandIndex as u8);
        assert_eq!(acts[0].payload_index, 0);
        assert!(eng.process_key(VK_ESCAPE, true, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key(VK_ESCAPE, false, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());

        // 2. 带修饰键的 Ctrl+Esc 不应误触发单键 Esc 内置命令
        assert!(!eng.process_key(VK_ESCAPE, true, REMAP_MOD_CTRL, "notepad.exe", &mut acts));

        // 3. 快捷键 Alt+M 触发内置命令 1 并记录 source_mods
        assert!(eng.process_key('M' as u32, true, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecCommandIndex as u8);
        assert_eq!(acts[0].source_mods, REMAP_MOD_ALT);
        assert_eq!(acts[0].payload_index, 1);
        assert!(eng.process_key('M' as u32, true, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key('M' as u32, false, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert!(acts.is_empty());

        // 4. Caps+Equal 触发可连发内置命令 2，长按允许平滑步进
        assert!(eng.process_key(VK_CAPITAL, true, 0, "notepad.exe", &mut acts));
        assert!(eng.process_key(0xBB, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecCommandIndex as u8);
        assert_eq!(acts[0].payload_index, 2);
        assert!(eng.process_key(0xBB, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecCommandIndex as u8);
        assert_eq!(acts[0].payload_index, 2);
        assert!(eng.process_key(0xBB, false, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key(VK_CAPITAL, false, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(!eng.has_active_state());
    }

    #[test]
    fn single_key_only_without_modifiers_passes_combos_through() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // A -> B (仅单按生效，组合键放行)
        eng.add_key_rule_with_options("", 'A' as u32, RemapTarget::Key('B' as u32), true);
        // Insert -> Delete (默认允许透传修饰键)
        eng.add_key_rule("", VK_INSERT, RemapTarget::Key(VK_DELETE));

        let mut acts = Vec::new();
        // 单按 A -> 映射为 B
        assert!(eng.process_key('A' as u32, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, 'B' as u32);
        assert!(eng.process_key('A' as u32, false, 0, "notepad.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, 'B' as u32);

        // 带修饰键的 Ctrl+Alt+A / Alt+A / Shift+A 必须直接放行，绝不吞掉或改写为 LLKHF_INJECTED
        assert!(!eng.process_key(
            'A' as u32,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            "notepad.exe",
            &mut acts
        ));
        assert!(acts.is_empty());
        assert!(!eng.process_key('A' as u32, true, REMAP_MOD_ALT, "chrome.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(!eng.process_key('A' as u32, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert!(acts.is_empty());

        // 默认未勾选 only_without_modifiers 的 Insert -> Delete 仍透传 Shift+Insert
        assert!(eng.process_key(VK_INSERT, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts[0].vk, VK_DELETE);
        assert!(eng.process_key(VK_INSERT, false, REMAP_MOD_SHIFT, "code.exe", &mut acts));
    }

    #[test]
    fn passthrough_shortcuts_bypass_all_layers_regardless_of_foreground_app() {
        let eng_ptr = t3k_remap_create();
        unsafe {
            t3k_remap_set_enabled(eng_ptr, 1);
            t3k_remap_set_caps_options(eng_ptr, 1, 0, 1);
            // 配置单键 F1 -> F2、单键 A -> B、快捷键 Alt+Q -> Ctrl+W、Caps+I -> Up
            t3k_remap_add_rule(
                eng_ptr,
                0,
                std::ptr::null(),
                0,
                0,
                VK_F1,
                RuleTargetType::Key as u8,
                0,
                VK_F2,
                0,
            );
            t3k_remap_add_rule(
                eng_ptr,
                0,
                std::ptr::null(),
                0,
                0,
                'A' as u32,
                RuleTargetType::Key as u8,
                0,
                'B' as u32,
                0,
            );
            t3k_remap_add_rule(
                eng_ptr,
                1,
                std::ptr::null(),
                0,
                REMAP_MOD_ALT,
                'Q' as u32,
                RuleTargetType::Combo as u8,
                REMAP_MOD_CTRL,
                'W' as u32,
                0,
            );
            // 将 F1、Ctrl+Alt+A、Alt+Q 加入全局透传快捷键白名单（解决 SnowShot 等后台工具热键冲突）
            t3k_remap_add_passthrough_shortcut(eng_ptr, 0, VK_F1);
            t3k_remap_add_passthrough_shortcut(eng_ptr, REMAP_MOD_CTRL | REMAP_MOD_ALT, 'A' as u32);
            t3k_remap_add_passthrough_shortcut(eng_ptr, REMAP_MOD_ALT, 'Q' as u32);

            let fg = b"notepad.exe";
            let mut out = [RemapOutputAction::default(); 4];
            let mut count = 0usize;

            // 1. 即使前台是 notepad.exe（非 SnowShot），F1 命中透传白名单必须直接返回 0 原样放行
            let c1 = t3k_remap_process_key(
                eng_ptr,
                VK_F1,
                1,
                0,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c1, 0);
            assert_eq!(count, 0);

            // 2. Ctrl+Alt+A 命中透传白名单直接返回 0 原样放行（即使单键 A->B 允许修饰键透传）
            let c2 = t3k_remap_process_key(
                eng_ptr,
                'A' as u32,
                1,
                REMAP_MOD_CTRL | REMAP_MOD_ALT,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c2, 0);
            assert_eq!(count, 0);

            // 3. Alt+Q 命中透传白名单直接返回 0 原样放行（优先级严格高于快捷键映射 Alt+Q->Ctrl+W）
            let c3 = t3k_remap_process_key(
                eng_ptr,
                'Q' as u32,
                1,
                REMAP_MOD_ALT,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c3, 0);
            assert_eq!(count, 0);

            // 4. 未命中白名单的普通单按 A 依然正常映射为 B
            let c4 = t3k_remap_process_key(
                eng_ptr,
                'A' as u32,
                1,
                0,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c4, 1);
            assert_eq!(count, 1);
            assert_eq!(out[0].vk, 'B' as u32);
            let c4_up = t3k_remap_process_key(
                eng_ptr,
                'A' as u32,
                0,
                0,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c4_up, 1);
            assert_eq!(out[0].kind, RemapActionKind::KeyUp as u8);

            t3k_remap_destroy(eng_ptr);
        }
    }

    #[test]
    fn shortcut_to_single_key_emits_strip_source_mods_and_repeat_flags() {
        const VK_LEFT: u32 = 0x25;
        const VK_DOWN: u32 = 0x28;
        const VK_HOME: u32 = 0x24;

        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // Issue #136 核心场景：Ctrl+H -> Left、Ctrl+J -> Down、Ctrl+Shift+H -> Home
        eng.add_shortcut_rule("", REMAP_MOD_CTRL, 'H' as u32, RemapTarget::Key(VK_LEFT));
        eng.add_shortcut_rule("", REMAP_MOD_CTRL, 'J' as u32, RemapTarget::Key(VK_DOWN));
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_CTRL | REMAP_MOD_SHIFT,
            'H' as u32,
            RemapTarget::Key(VK_HOME),
        );

        let mut acts = Vec::new();
        // 1. 首次按下 Ctrl+H -> KeyDown(Left) 且带 STRIP 标志与 source_mods=CTRL，不带 REPEAT
        assert!(eng.process_key('H' as u32, true, REMAP_MOD_CTRL, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_LEFT);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);

        // 2. 硬件长按连发 Ctrl+H -> KeyDown(Left) 带 STRIP | IS_REPEAT 与 source_mods=CTRL
        assert!(eng.process_key('H' as u32, true, REMAP_MOD_CTRL, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_LEFT);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(
            acts[0].flags,
            REMAP_ACTION_FLAG_STRIP_SOURCE_MODS | REMAP_ACTION_FLAG_IS_REPEAT
        );

        // 3. 滚键：按住 Ctrl+H 期间再按 J -> KeyDown(Down) 带 STRIP 与 source_mods=CTRL
        assert!(eng.process_key('J' as u32, true, REMAP_MOD_CTRL, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_DOWN);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);

        // 4. 先松开 H（仍按 Ctrl）-> KeyUp(Left) 带 STRIP 与 source_mods=CTRL（不带 REPEAT）
        assert!(eng.process_key('H' as u32, false, REMAP_MOD_CTRL, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_LEFT);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);

        // 5. 先松开物理 Ctrl（mods_mask=0）再松开 J -> KeyUp(Down) 仍携带原始 source_mods=CTRL 与 STRIP，供 C++ 精确归零计数
        assert!(eng.process_key('J' as u32, false, 0, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_DOWN);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);
        assert!(!eng.has_active_state());

        // 6. 多修饰键快捷键 Ctrl+Shift+H -> Key(Home) 完整携带双修饰键掩码
        assert!(eng.process_key(
            'H' as u32,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_SHIFT,
            "code.exe",
            &mut acts
        ));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_HOME);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL | REMAP_MOD_SHIFT);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);
        assert!(eng.process_key('H' as u32, false, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_HOME);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL | REMAP_MOD_SHIFT);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);
    }

    #[test]
    fn single_key_and_caps_layer_keep_passthrough_without_strip_flag() {
        const VK_LEFT: u32 = 0x25;

        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::ToggleCaps, true);
        // 单键映射：Insert -> Delete（必须透传 Shift+Insert -> Shift+Delete）
        eng.add_key_rule("", VK_INSERT, RemapTarget::Key(VK_DELETE));
        // Caps 引导层：Caps+H -> Left（必须透传 Caps+Shift+H -> Shift+Left 选字）
        eng.add_caps_rule("", 'H' as u32, RemapTarget::Key(VK_LEFT));

        let mut acts = Vec::new();
        // 1. 单键映射 Shift+Insert：首次/连发/抬起均绝不设置 REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
        assert!(eng.process_key(VK_INSERT, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_DELETE);
        assert_eq!(acts[0].flags, 0);
        assert_eq!(acts[0].flags & REMAP_ACTION_FLAG_STRIP_SOURCE_MODS, 0);

        assert!(eng.process_key(VK_INSERT, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_DELETE);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_IS_REPEAT);
        assert_eq!(acts[0].flags & REMAP_ACTION_FLAG_STRIP_SOURCE_MODS, 0);

        assert!(eng.process_key(VK_INSERT, false, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_DELETE);
        assert_eq!(acts[0].flags, 0);

        // 2. Caps 引导层 Caps+Shift+H：首次/连发/抬起均绝不设置 REMAP_ACTION_FLAG_STRIP_SOURCE_MODS
        assert!(eng.process_key(VK_CAPITAL, true, 0, "code.exe", &mut acts));
        assert!(eng.process_key('H' as u32, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_LEFT);
        assert_eq!(acts[0].flags, 0);
        assert_eq!(acts[0].flags & REMAP_ACTION_FLAG_STRIP_SOURCE_MODS, 0);

        assert!(eng.process_key('H' as u32, true, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_LEFT);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_IS_REPEAT);
        assert_eq!(acts[0].flags & REMAP_ACTION_FLAG_STRIP_SOURCE_MODS, 0);

        assert!(eng.process_key('H' as u32, false, REMAP_MOD_SHIFT, "code.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_LEFT);
        assert_eq!(acts[0].flags, 0);

        assert!(eng.process_key(VK_CAPITAL, false, 0, "code.exe", &mut acts));
        assert!(!eng.has_active_state());
    }

    #[test]
    fn repeatable_text_preserves_source_mods_on_repeat() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::ToggleCaps, true);
        let text_idx = eng.add_text("hello@tools3000.dev");
        eng.add_caps_rule("", 'T' as u32, RemapTarget::Text(text_idx));

        let mut acts = Vec::new();
        assert!(eng.process_key(VK_CAPITAL, true, 0, "notepad.exe", &mut acts));

        // 首次按下 Caps+Alt+T：SendTextIndex 携带 source_mods=ALT
        assert!(eng.process_key('T' as u32, true, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::SendTextIndex as u8);
        assert_eq!(acts[0].payload_index, text_idx);
        assert_eq!(acts[0].source_mods, REMAP_MOD_ALT);

        // 长按连发 Caps+Alt+T：依然必须保留真实 source_mods=ALT，严禁丢失归零
        assert!(eng.process_key('T' as u32, true, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::SendTextIndex as u8);
        assert_eq!(acts[0].payload_index, text_idx);
        assert_eq!(acts[0].source_mods, REMAP_MOD_ALT);

        assert!(eng.process_key('T' as u32, false, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key(VK_CAPITAL, false, 0, "notepad.exe", &mut acts));
        assert!(!eng.has_active_state());
    }

    #[test]
    fn macro_and_workflow_oneshot_guard_strip_flag_and_per_app_override() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::ToggleCaps, true);

        // 全局规则：F1 -> Macro(0)，Ctrl+Alt+M -> Macro(1)，Caps+W -> Workflow(2)
        eng.add_key_rule("", VK_F1, RemapTarget::Macro(0));
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            'M' as u32,
            RemapTarget::Macro(1),
        );
        eng.add_caps_rule("", 'W' as u32, RemapTarget::Workflow(2));

        // 分应用覆写：在 code.exe 中 Ctrl+Alt+M 改为直接触发 Workflow(9)
        eng.add_shortcut_rule(
            "code.exe",
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            'M' as u32,
            RemapTarget::Workflow(9),
        );

        let mut acts = Vec::new();

        // 1. 单键 F1 触发 Macro(0)，长按连发必须吞没，绝不重复触发宏风暴
        assert!(eng.process_key(VK_F1, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecMacroIndex as u8);
        assert_eq!(acts[0].payload_index, 0);
        assert_eq!(acts[0].flags, 0);
        for _ in 0..4 {
            assert!(eng.process_key(VK_F1, true, 0, "notepad.exe", &mut acts));
            assert!(acts.is_empty());
        }
        assert!(eng.process_key(VK_F1, false, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());

        // 带修饰键的 Ctrl+F1 不应误触发单键 Macro 规则
        assert!(!eng.process_key(VK_F1, true, REMAP_MOD_CTRL, "notepad.exe", &mut acts));

        // 2. 全局快捷键 Ctrl+Alt+M -> Macro(1) 且携带源修饰键与软剥离标志
        assert!(eng.process_key(
            'M' as u32,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            "notepad.exe",
            &mut acts
        ));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecMacroIndex as u8);
        assert_eq!(acts[0].payload_index, 1);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL | REMAP_MOD_ALT);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);
        // 长按连发防重触发
        assert!(eng.process_key(
            'M' as u32,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            "notepad.exe",
            &mut acts
        ));
        assert!(acts.is_empty());
        assert!(eng.process_key('M' as u32, false, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());

        // 3. code.exe 分应用覆写：Ctrl+Alt+M -> Workflow(9) + STRIP 标志 + 防连发
        assert!(eng.process_key(
            'M' as u32,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            "CODE.EXE",
            &mut acts
        ));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecWorkflowIndex as u8);
        assert_eq!(acts[0].payload_index, 9);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL | REMAP_MOD_ALT);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);
        assert!(eng.process_key(
            'M' as u32,
            true,
            REMAP_MOD_CTRL | REMAP_MOD_ALT,
            "CODE.EXE",
            &mut acts
        ));
        assert!(acts.is_empty());
        assert!(eng.process_key('M' as u32, false, 0, "CODE.EXE", &mut acts));
        assert!(acts.is_empty());

        // 4. Caps 引导层 Caps+W -> Workflow(2)，长按连发同样严格一次性防重触发
        assert!(eng.process_key(VK_CAPITAL, true, 0, "notepad.exe", &mut acts));
        assert!(eng.process_key('W' as u32, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::ExecWorkflowIndex as u8);
        assert_eq!(acts[0].payload_index, 2);
        assert!(eng.process_key('W' as u32, true, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key('W' as u32, false, 0, "notepad.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(eng.process_key(VK_CAPITAL, false, 0, "notepad.exe", &mut acts));
        assert!(!eng.has_active_state());
    }

    #[test]
    fn ffi_add_rule_supports_macro_and_workflow_targets() {
        let eng_ptr = t3k_remap_create();
        unsafe {
            t3k_remap_set_enabled(eng_ptr, 1);
            // F1 -> Macro(4)
            t3k_remap_add_rule(
                eng_ptr,
                0,
                std::ptr::null(),
                0,
                0,
                VK_F1,
                RuleTargetType::Macro as u8,
                0,
                0,
                4,
            );
            // Alt+W -> Workflow(11)
            t3k_remap_add_rule(
                eng_ptr,
                1,
                std::ptr::null(),
                0,
                REMAP_MOD_ALT,
                'W' as u32,
                RuleTargetType::Workflow as u8,
                0,
                0,
                11,
            );

            let fg = b"notepad.exe";
            let mut out = [RemapOutputAction::default(); 4];
            let mut count = 0usize;

            let c1 = t3k_remap_process_key(
                eng_ptr,
                VK_F1,
                1,
                0,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c1, 1);
            assert_eq!(count, 1);
            assert_eq!(out[0].kind, RemapActionKind::ExecMacroIndex as u8);
            assert_eq!(out[0].payload_index, 4);
            let _ = t3k_remap_process_key(
                eng_ptr,
                VK_F1,
                0,
                0,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );

            let c2 = t3k_remap_process_key(
                eng_ptr,
                'W' as u32,
                1,
                REMAP_MOD_ALT,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(c2, 1);
            assert_eq!(count, 1);
            assert_eq!(out[0].kind, RemapActionKind::ExecWorkflowIndex as u8);
            assert_eq!(out[0].payload_index, 11);
            assert_eq!(out[0].source_mods, REMAP_MOD_ALT);
            assert_eq!(out[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);

            t3k_remap_destroy(eng_ptr);
        }
    }

    #[test]
    fn extended_function_keys_f13_to_f24_full_matrix_and_bitmap_boundary() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::ToggleCaps, true);

        // 验证 F13..F24 全部 12 颗扩展功能键范围识别正确，F12 与 0x88 不在范围内
        assert!(!is_extended_function_key(VK_F12));
        assert!(!is_extended_function_key(0x88));
        for vk in VK_F13..=VK_F24 {
            assert!(is_extended_function_key(vk), "expected F-key 0x{:X} to be extended", vk);
        }

        // 1. 单键触发源：F13 -> Combo(Ctrl+W)、F16 -> Key(F24)、F17 -> Workflow(5)、F24 -> Command(52)
        //    注意：F16=0x7F (word[1] bit 63) 与 F17=0x80 (word[2] bit 0) 精确跨越 64 位位图边界！
        eng.add_key_rule(
            "",
            VK_F13,
            RemapTarget::Combo {
                mods: REMAP_MOD_CTRL,
                vk: 'W' as u32,
            },
        );
        eng.add_key_rule("", VK_F16, RemapTarget::Key(VK_F24));
        eng.add_key_rule("", VK_F17, RemapTarget::Workflow(5));
        eng.add_key_rule(
            "",
            VK_F24,
            RemapTarget::Command {
                index: 52,
                repeatable: false,
            },
        );

        // 2. 组合键触发源：Ctrl+F13 -> Key(F20)、Alt+F14 -> Combo(Ctrl+Shift+T)
        eng.add_shortcut_rule("", REMAP_MOD_CTRL, VK_F13, RemapTarget::Key(VK_F20));
        eng.add_shortcut_rule(
            "",
            REMAP_MOD_ALT,
            VK_F14,
            RemapTarget::Combo {
                mods: REMAP_MOD_CTRL | REMAP_MOD_SHIFT,
                vk: 'T' as u32,
            },
        );

        // 3. CapsLock 引导层目标与触发：Caps+1 -> Key(F13)，Caps+2 -> Combo(Ctrl+F24)
        eng.add_caps_rule("", '1' as u32, RemapTarget::Key(VK_F13));
        eng.add_caps_rule(
            "",
            '2' as u32,
            RemapTarget::Combo {
                mods: REMAP_MOD_CTRL,
                vk: VK_F24,
            },
        );

        // 4. 分应用覆写：chrome.exe 下 F13 -> Key(F15)
        eng.add_key_rule("chrome.exe", VK_F13, RemapTarget::Key(VK_F15));

        // 核验 256 位兴趣位图跨 word[1]/word[2] 边界设置精确无误
        let bitmap = eng.trigger_vk_bitmap();
        for &vk in &[VK_F13, VK_F14, VK_F16, VK_F17, VK_F24] {
            let word = (vk / 64) as usize;
            let bit = vk % 64;
            assert_ne!(
                bitmap[word] & (1u64 << bit),
                0,
                "trigger bitmap missing extended key vk=0x{:X}",
                vk
            );
        }

        let mut acts = Vec::new();
        // F13 全局 -> Ctrl+W
        assert!(eng.process_key(VK_F13, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::SendCombo as u8);
        assert_eq!(acts[0].target_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].vk, 'W' as u32);
        assert!(eng.process_key(VK_F13, false, 0, "notepad.exe", &mut acts));

        // F13 在 chrome.exe 走分应用覆写 -> Key(F15)
        assert!(eng.process_key(VK_F13, true, 0, "CHROME.EXE", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_F15);
        assert!(eng.process_key(VK_F13, false, 0, "CHROME.EXE", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_F15);

        // 边界跨字 F16 -> Key(F24) + F17 -> Workflow(5) + F24 -> Command(52)
        assert!(eng.process_key(VK_F16, true, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_F24);
        assert!(eng.process_key(VK_F16, false, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_F24);

        assert!(eng.process_key(VK_F17, true, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::ExecWorkflowIndex as u8);
        assert_eq!(acts[0].payload_index, 5);
        assert!(eng.process_key(VK_F17, false, 0, "code.exe", &mut acts));

        assert!(eng.process_key(VK_F24, true, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::ExecCommandIndex as u8);
        assert_eq!(acts[0].payload_index, 52);
        assert!(eng.process_key(VK_F24, false, 0, "code.exe", &mut acts));

        // 组合键触发源 Ctrl+F13 -> Key(F20) 带 STRIP 标志，Alt+F14 -> Ctrl+Shift+T
        assert!(eng.process_key(VK_F13, true, REMAP_MOD_CTRL, "notepad.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_F20);
        assert_eq!(acts[0].source_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);
        assert!(eng.process_key(VK_F13, false, 0, "notepad.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_F20);

        assert!(eng.process_key(VK_F14, true, REMAP_MOD_ALT, "notepad.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::SendCombo as u8);
        assert_eq!(acts[0].target_mods, REMAP_MOD_CTRL | REMAP_MOD_SHIFT);
        assert_eq!(acts[0].vk, 'T' as u32);
        assert!(eng.process_key(VK_F14, false, REMAP_MOD_ALT, "notepad.exe", &mut acts));

        // CapsLock 引导层输出 F13 / Ctrl+F24
        assert!(eng.process_key(VK_CAPITAL, true, 0, "code.exe", &mut acts));
        assert!(eng.process_key('1' as u32, true, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, VK_F13);
        assert!(eng.process_key('1' as u32, false, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, VK_F13);

        assert!(eng.process_key('2' as u32, true, 0, "code.exe", &mut acts));
        assert_eq!(acts[0].kind, RemapActionKind::SendCombo as u8);
        assert_eq!(acts[0].target_mods, REMAP_MOD_CTRL);
        assert_eq!(acts[0].vk, VK_F24);
        assert!(eng.process_key('2' as u32, false, 0, "code.exe", &mut acts));
        assert!(eng.process_key(VK_CAPITAL, false, 0, "code.exe", &mut acts));
        assert!(!eng.has_active_state());
    }

    #[test]
    fn extended_function_keys_f13_to_f24_ffi_roundtrip() {
        let eng_ptr = t3k_remap_create();
        unsafe {
            t3k_remap_set_enabled(eng_ptr, 1);
            // 注册全部 F13..F24 经 FFI 映射到目标键 / 动作流
            for offset in 0..12u32 {
                let vk = VK_F13 + offset;
                t3k_remap_add_rule(
                    eng_ptr,
                    0,
                    std::ptr::null(),
                    0,
                    0,
                    vk,
                    RuleTargetType::Workflow as u8,
                    0,
                    0,
                    100 + offset,
                );
            }
            // 注册 Alt+F24 快捷键经 FFI 映射到 Key(F13)
            t3k_remap_add_rule(
                eng_ptr,
                1,
                std::ptr::null(),
                0,
                REMAP_MOD_ALT,
                VK_F24,
                RuleTargetType::Key as u8,
                0,
                VK_F13,
                0,
            );

            let fg = b"notepad.exe";
            let mut out = [RemapOutputAction::default(); 4];
            let mut count = 0usize;

            for offset in 0..12u32 {
                let vk = VK_F13 + offset;
                let down = t3k_remap_process_key(
                    eng_ptr,
                    vk,
                    1,
                    0,
                    fg.as_ptr(),
                    fg.len(),
                    out.as_mut_ptr(),
                    out.len(),
                    &mut count,
                );
                assert_eq!(down, 1);
                assert_eq!(count, 1);
                assert_eq!(out[0].kind, RemapActionKind::ExecWorkflowIndex as u8);
                assert_eq!(out[0].payload_index, 100 + offset);

                let up = t3k_remap_process_key(
                    eng_ptr,
                    vk,
                    0,
                    0,
                    fg.as_ptr(),
                    fg.len(),
                    out.as_mut_ptr(),
                    out.len(),
                    &mut count,
                );
                assert_eq!(up, 1);
                assert_eq!(count, 0);
            }

            let combo_down = t3k_remap_process_key(
                eng_ptr,
                VK_F24,
                1,
                REMAP_MOD_ALT,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(combo_down, 1);
            assert_eq!(count, 1);
            assert_eq!(out[0].kind, RemapActionKind::KeyDown as u8);
            assert_eq!(out[0].vk, VK_F13);
            assert_eq!(out[0].flags, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS);

            let combo_up = t3k_remap_process_key(
                eng_ptr,
                VK_F24,
                0,
                0,
                fg.as_ptr(),
                fg.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );
            assert_eq!(combo_up, 1);
            assert_eq!(count, 1);
            assert_eq!(out[0].kind, RemapActionKind::KeyUp as u8);
            assert_eq!(out[0].vk, VK_F13);

            t3k_remap_destroy(eng_ptr);
        }
    }

    #[test]
    fn fullscreen_default_yields_global_rules_zero_regression() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.set_caps_options(true, CapsTapAction::Escape, true);
        eng.add_key_rule("", 0x75 /* F6 */, RemapTarget::Key(0xB3 /* MediaPlayPause */));
        eng.add_shortcut_rule("", REMAP_MOD_CTRL, 'Q' as u32, RemapTarget::Key(VK_ESCAPE));
        eng.add_caps_rule("", 'I' as u32, RemapTarget::Key(VK_UP));

        assert!(!eng.has_fullscreen_allowed_rules());
        eng.set_fullscreen_suspended(true);

        let mut acts = Vec::new();
        // 普通全局规则全屏时默认 100% 避让（零回归）
        assert!(!eng.process_key(0x75, true, 0, "game.exe", &mut acts));
        assert!(acts.is_empty());
        assert!(!eng.process_key('Q' as u32, true, REMAP_MOD_CTRL, "game.exe", &mut acts));
        assert!(acts.is_empty());
        // 无全屏 Caps 规则时 CapsLock 本体原样放行给游戏，不劫持
        assert!(!eng.process_key(VK_CAPITAL, true, 0, "game.exe", &mut acts));
        assert!(acts.is_empty());

        // 切出全屏后全部自动恢复生效
        eng.set_fullscreen_suspended(false);
        assert!(eng.process_key(0x75, true, 0, "notepad.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].vk, 0xB3);
    }

    #[test]
    fn fullscreen_explicit_exempt_global_single_key_and_shortcut_work() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // F6 -> MediaPlayPause 显式开启全屏生效；F5 -> Delete 保持默认避让
        eng.add_key_rule_with_full_options("", 0x75 /* F6 */, RemapTarget::Key(0xB3), false, true);
        eng.add_key_rule("", 0x74 /* F5 */, RemapTarget::Key(VK_DELETE));
        // Alt+P 显式开启全屏生效；Alt+O 保持默认避让
        eng.add_shortcut_rule_with_options(
            "",
            REMAP_MOD_ALT,
            'P' as u32,
            RemapTarget::Key(0xB3),
            true,
        );
        eng.add_shortcut_rule("", REMAP_MOD_ALT, 'O' as u32, RemapTarget::Key(0xB0));

        assert!(eng.has_fullscreen_allowed_rules());
        eng.set_fullscreen_suspended(true);

        let mut acts = Vec::new();
        // 豁免单键 F6 在全屏下精准生效，且抬起准确配对 KeyUp
        assert!(eng.process_key(0x75, true, 0, "valorant.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyDown as u8);
        assert_eq!(acts[0].vk, 0xB3);
        assert!(eng.process_key(0x75, false, 0, "valorant.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].kind, RemapActionKind::KeyUp as u8);
        assert_eq!(acts[0].vk, 0xB3);

        // 未豁免的 F5 保持全屏避让
        assert!(!eng.process_key(0x74, true, 0, "valorant.exe", &mut acts));

        // 豁免组合键 Alt+P 全屏生效，未豁免 Alt+O 避让
        assert!(eng.process_key('P' as u32, true, REMAP_MOD_ALT, "valorant.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].vk, 0xB3);
        assert!(eng.process_key('P' as u32, false, REMAP_MOD_ALT, "valorant.exe", &mut acts));
        assert!(!eng.process_key('O' as u32, true, REMAP_MOD_ALT, "valorant.exe", &mut acts));
    }

    #[test]
    fn fullscreen_per_app_profile_rules_auto_exempt_without_flag() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        // 分应用专属规则（未显式传 allow_in_fullscreen）天然在目标应用全屏时生效
        eng.add_key_rule("eldenring.exe", 0x76 /* F7 */, RemapTarget::Key(0xB3));
        // 全局未豁免规则在任何全屏下仍避让
        eng.add_key_rule("", 0x75 /* F6 */, RemapTarget::Key(0xAE));

        assert!(eng.has_fullscreen_allowed_rules());
        eng.set_fullscreen_suspended(true);

        let mut acts = Vec::new();
        assert!(eng.process_key(0x76, true, 0, "eldenring.exe", &mut acts));
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].vk, 0xB3);
        assert!(eng.process_key(0x76, false, 0, "eldenring.exe", &mut acts));

        // 其它全屏游戏不命中 eldenring.exe 专属规则，且全局 F6 保持避让
        assert!(!eng.process_key(0x76, true, 0, "cs2.exe", &mut acts));
        assert!(!eng.process_key(0x75, true, 0, "eldenring.exe", &mut acts));
    }

    #[test]
    fn fullscreen_transition_resets_held_state_no_stuck_key() {
        let mut eng = RemapperEngine::new();
        eng.set_enabled(true);
        eng.add_key_rule("", VK_INSERT, RemapTarget::Key(VK_DELETE));

        let mut acts = Vec::new();
        assert!(eng.process_key(VK_INSERT, true, 0, "notepad.exe", &mut acts));
        assert!(eng.has_active_state());

        // 切入全屏挂起时立即清理按住状态机，防粘滞卡键
        eng.set_fullscreen_suspended(true);
        assert!(!eng.has_active_state());
        assert!(!eng.process_key(VK_INSERT, false, 0, "game.exe", &mut acts));
    }

    #[test]
    fn fullscreen_ffi_flag_and_excluded_app_precedence() {
        unsafe {
            let eng_ptr = t3k_remap_create();
            assert!(!eng_ptr.is_null());
            t3k_remap_set_enabled(eng_ptr, 1);

            let blocked = b"anticheat_game.exe";
            t3k_remap_add_excluded_app(eng_ptr, blocked.as_ptr(), blocked.len());

            // 规则 1：全局 F6 -> MediaPlayPause，带 0x80 全屏豁免标志 + 0x01 仅单按标志
            t3k_remap_add_rule(
                eng_ptr,
                0,
                std::ptr::null(),
                0,
                REMAP_RULE_FLAG_ALLOW_IN_FULLSCREEN | SINGLE_KEY_FLAG_ONLY_WITHOUT_MODIFIERS,
                0x75,
                RuleTargetType::Key as u8,
                0,
                0xB3,
                0,
            );
            assert_eq!(t3k_remap_has_fullscreen_allowed_rules(eng_ptr), 1);

            t3k_remap_set_fullscreen_suspended(eng_ptr, 1);
            let mut out = [RemapOutputAction::default(); 4];
            let mut count = 0usize;

            let game = b"steam_game.exe";
            // 单按 F6 命中豁免
            assert_eq!(
                t3k_remap_process_key(
                    eng_ptr,
                    0x75,
                    1,
                    0,
                    game.as_ptr(),
                    game.len(),
                    out.as_mut_ptr(),
                    out.len(),
                    &mut count,
                ),
                1
            );
            assert_eq!(count, 1);
            assert_eq!(out[0].vk, 0xB3);
            let _ = t3k_remap_process_key(
                eng_ptr,
                0x75,
                0,
                0,
                game.as_ptr(),
                game.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut count,
            );

            // 带 Ctrl+F6 时遵循 only_without_modifiers 放行原键
            assert_eq!(
                t3k_remap_process_key(
                    eng_ptr,
                    0x75,
                    1,
                    REMAP_MOD_CTRL,
                    game.as_ptr(),
                    game.len(),
                    out.as_mut_ptr(),
                    out.len(),
                    &mut count,
                ),
                0
            );

            // 排除名单优先级高于全屏豁免
            assert_eq!(
                t3k_remap_process_key(
                    eng_ptr,
                    0x75,
                    1,
                    0,
                    blocked.as_ptr(),
                    blocked.len(),
                    out.as_mut_ptr(),
                    out.len(),
                    &mut count,
                ),
                0
            );

            t3k_remap_destroy(eng_ptr);
        }
    }
}
