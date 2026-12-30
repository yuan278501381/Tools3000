//! Tools3000 全域统一 Windows 资源管理器右键菜单与看图器关联管理中枢 (`ShellIntegrationManager`)。
//!
//! 严格对照原 C++ `src/core/utils/ShellIntegrationManager.{h,cpp}`：
//! 1. **纯 HKCU、0 提权、0 DLL 注入**：所有受管键均位于 `HKCU\Software\Classes`（支持注入
//!    `reg_root_prefix` 与 `dry_run` 做零污染单元测试）；
//! 2. **7 项受管右键动作单一事实源**：
//!    `SearchFolder`、`PinImage`、`OcrImage`、`PicasaViewer`、`QuickLookPreview`、
//!    `DialogAddFavorite`、`FileLocksmith`（默认全部关闭）；
//! 3. **智能自动折叠级联菜单引擎 (`plan_shell_menus_for_scope`)**：
//!    - 单作用域 0 项普通动作 -> 0 注册表残留；
//!    - 单作用域 1 项普通动作 -> 一级平铺（带品牌后缀）；
//!    - 单作用域 >= 2 项普通动作 -> 自动折叠至静态 `Tools3000.Menu` 级联子菜单；
//!    - Shift-only (`Extended`) 动作独立平铺，不干扰普通菜单折叠裁决；
//! 4. **Picasa Viewer 文件关联管理**：支持 16 种图像格式 `OpenWithProgids` 与 `Tools3000.PicasaViewer.Image`
//!    ProgID 注册/清理及 `dryRunForTest`。

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_REG_ROOT_PREFIX: &str = r"Software\Classes";
pub const CASCADE_MENU_KEY_NAME: &str = "Tools3000.Menu";
pub const LEGACY_PIN_IMAGE_KEY_NAME: &str = "Tools3000PinImage";
pub const PICASA_PROG_ID: &str = "Tools3000.PicasaViewer";
pub const LEGACY_PICASA_PROG_ID: &str = "Tools3000.PicasaViewer.Image";

/// 统一规范的 `--shell-action <cli_action>` 参数常量（与 `t3k-app/src/main.rs::dispatch_shell_action` 100% 匹配）。
pub const CLI_ACTION_SEARCH_FOLDER: &str = "search_folder";
pub const CLI_ACTION_PIN_IMAGE: &str = "pin_image";
pub const CLI_ACTION_OCR_IMAGE: &str = "ocr_image";
pub const CLI_ACTION_PICASA_VIEWER: &str = "picasa_open";
pub const CLI_ACTION_QUICKLOOK_PREVIEW: &str = "quicklook";
pub const CLI_ACTION_DIALOG_ADD_FAVORITE: &str = "dialog_add_favorite";
pub const CLI_ACTION_FILE_LOCKSMITH: &str = "file_locksmith";

/// Picasa Viewer 受管关联图像扩展名集合。
pub const PICASA_MANAGED_EXTENSIONS: &[&str] = &[
    ".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".ico", ".tiff", ".tif", ".svg", ".avif",
    ".heic", ".heif", ".jfif", ".apng", ".psd",
];

/// 全仓受管的 7 项 Windows 资源管理器右键菜单动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShellContextAction {
    SearchFolder = 0,
    PinImage = 1,
    OcrImage = 2,
    PicasaViewer = 3,
    QuickLookPreview = 4,
    DialogAddFavorite = 5,
    FileLocksmith = 6,
}

/// 5 个 Windows 资源管理器右键注册表作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShellMenuScope {
    AllFiles = 0,
    ImageFile = 1,
    Directory = 2,
    DirectoryBackground = 3,
    Drive = 4,
}

pub const ALL_SHELL_ACTIONS: [ShellContextAction; 7] = [
    ShellContextAction::SearchFolder,
    ShellContextAction::PinImage,
    ShellContextAction::OcrImage,
    ShellContextAction::PicasaViewer,
    ShellContextAction::QuickLookPreview,
    ShellContextAction::DialogAddFavorite,
    ShellContextAction::FileLocksmith,
];

pub const ALL_SHELL_SCOPES: [ShellMenuScope; 5] = [
    ShellMenuScope::AllFiles,
    ShellMenuScope::ImageFile,
    ShellMenuScope::Directory,
    ShellMenuScope::DirectoryBackground,
    ShellMenuScope::Drive,
];

const SCOPE_ALL_FILES_MASK: u32 = 1 << 0;
const SCOPE_IMAGE_FILE_MASK: u32 = 1 << 1;
const SCOPE_DIRECTORY_MASK: u32 = 1 << 2;
const SCOPE_DIRECTORY_BG_MASK: u32 = 1 << 3;
const SCOPE_DRIVE_MASK: u32 = 1 << 4;

/// 全部 7 项右键动作配置快照（默认全关，仅 `file_locksmith_shift_only` 默认为 `true`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellContextConfig {
    #[serde(default)]
    pub search_folder: bool,
    #[serde(default)]
    pub pin_image: bool,
    #[serde(default)]
    pub ocr_image: bool,
    #[serde(default)]
    pub picasa_viewer: bool,
    #[serde(default)]
    pub quick_look_preview: bool,
    #[serde(default)]
    pub dialog_add_favorite: bool,
    #[serde(default, alias = "enabled")]
    pub file_locksmith: bool,
    #[serde(default = "default_true", alias = "shiftOnly")]
    pub file_locksmith_shift_only: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ShellContextConfig {
    fn default() -> Self {
        Self {
            search_folder: false,
            pin_image: false,
            ocr_image: false,
            picasa_viewer: false,
            quick_look_preview: false,
            dialog_add_favorite: false,
            file_locksmith: false,
            file_locksmith_shift_only: true,
        }
    }
}

/// 单个经规划器生成的注册表菜单动词描述符。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellPlannedVerb {
    pub action: ShellContextAction,
    pub key_name: String,
    pub label: String,
    pub icon: String,
    pub command: String,
    pub extended_shift_only: bool,
}

/// 单作用域智能自动折叠规划结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellScopeMenuPlan {
    pub scope: ShellMenuScope,
    pub scope_shell_relative_path: String,
    pub collapsed_into_submenu: bool,
    pub cascade_parent_key_name: String,
    pub cascade_parent_label: String,
    pub cascade_parent_icon: String,
    pub top_level_verbs: Vec<ShellPlannedVerb>,
    pub cascade_verbs: Vec<ShellPlannedVerb>,
}

/// 右键菜单同步结果摘要（支持 `dryRun` 与真写盘核验）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellSyncReport {
    pub ok: bool,
    pub dry_run: bool,
    pub written_keys: Vec<String>,
    pub removed_keys: Vec<String>,
    pub plans: Vec<ShellScopeMenuPlan>,
}

/// Picasa Viewer 文件关联执行/查询结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PicasaAssociationReport {
    pub ok: bool,
    pub dry_run: bool,
    pub associated: bool,
    pub prog_id: String,
    pub extensions: Vec<String>,
    pub touched_keys: Vec<String>,
}

struct ActionMeta {
    action: ShellContextAction,
    config_key: &'static str,
    verb_id: &'static str,
    cli_action: &'static str,
    scope_mask: u32,
    flat_label_zh: &'static str,
    flat_label_en: &'static str,
    nested_label_zh: &'static str,
    nested_label_en: &'static str,
}

const ACTION_METADATA: [ActionMeta; 7] = [
    ActionMeta {
        action: ShellContextAction::SearchFolder,
        config_key: "/search/contextMenuFolderSearch",
        verb_id: "SearchFolder",
        cli_action: CLI_ACTION_SEARCH_FOLDER,
        scope_mask: SCOPE_DIRECTORY_MASK | SCOPE_DIRECTORY_BG_MASK | SCOPE_DRIVE_MASK,
        flat_label_zh: "使用 Tools3000 搜索",
        flat_label_en: "Search with Tools3000",
        nested_label_zh: "使用 Tools3000 搜索",
        nested_label_en: "Search with Tools3000",
    },
    ActionMeta {
        action: ShellContextAction::PinImage,
        config_key: "/capture/contextMenuPinImage",
        verb_id: "PinImage",
        cli_action: CLI_ACTION_PIN_IMAGE,
        scope_mask: SCOPE_IMAGE_FILE_MASK,
        flat_label_zh: "屏幕贴图 (Tools3000)",
        flat_label_en: "Pin Image to Screen (Tools3000)",
        nested_label_zh: "屏幕贴图",
        nested_label_en: "Pin Image to Screen",
    },
    ActionMeta {
        action: ShellContextAction::OcrImage,
        config_key: "/ocr/contextMenuOcrImage",
        verb_id: "OcrImage",
        cli_action: CLI_ACTION_OCR_IMAGE,
        scope_mask: SCOPE_IMAGE_FILE_MASK,
        flat_label_zh: "OCR 识别图片文字 (Tools3000)",
        flat_label_en: "OCR Extract Text (Tools3000)",
        nested_label_zh: "OCR 识别图片文字",
        nested_label_en: "OCR Extract Text",
    },
    ActionMeta {
        action: ShellContextAction::PicasaViewer,
        config_key: "/picasa/contextMenuOpenImage",
        verb_id: "PicasaViewer",
        cli_action: CLI_ACTION_PICASA_VIEWER,
        scope_mask: SCOPE_IMAGE_FILE_MASK,
        flat_label_zh: "用 Picasa 看图器打开 (Tools3000)",
        flat_label_en: "Open with Picasa Viewer (Tools3000)",
        nested_label_zh: "用 Picasa 看图器打开",
        nested_label_en: "Open with Picasa Viewer",
    },
    ActionMeta {
        action: ShellContextAction::QuickLookPreview,
        config_key: "/quickLook/contextMenuPreview",
        verb_id: "QuickLookPreview",
        cli_action: CLI_ACTION_QUICKLOOK_PREVIEW,
        scope_mask: SCOPE_ALL_FILES_MASK | SCOPE_DIRECTORY_MASK,
        flat_label_zh: "QuickLook 快速预览 (Tools3000)",
        flat_label_en: "QuickLook Preview (Tools3000)",
        nested_label_zh: "QuickLook 快速预览",
        nested_label_en: "QuickLook Preview",
    },
    ActionMeta {
        action: ShellContextAction::DialogAddFavorite,
        config_key: "/dialog/contextMenuAddFavorite",
        verb_id: "DialogAddFavorite",
        cli_action: CLI_ACTION_DIALOG_ADD_FAVORITE,
        scope_mask: SCOPE_DIRECTORY_MASK | SCOPE_DIRECTORY_BG_MASK,
        flat_label_zh: "添加到对话框常用收藏 (Tools3000)",
        flat_label_en: "Add to Dialog Favorites (Tools3000)",
        nested_label_zh: "添加到对话框常用收藏",
        nested_label_en: "Add to Dialog Favorites",
    },
    ActionMeta {
        action: ShellContextAction::FileLocksmith,
        config_key: "/fileLocksmith/contextMenuEnabled",
        verb_id: "FileLocksmith",
        cli_action: CLI_ACTION_FILE_LOCKSMITH,
        scope_mask: SCOPE_ALL_FILES_MASK | SCOPE_DIRECTORY_MASK,
        flat_label_zh: "检查并解除文件占用 (Tools3000)",
        flat_label_en: "Inspect File Locks (Tools3000)",
        nested_label_zh: "检查并解除文件占用",
        nested_label_en: "Inspect File Locks",
    },
];

fn meta_for(action: ShellContextAction) -> &'static ActionMeta {
    &ACTION_METADATA[action as usize]
}

fn scope_mask(scope: ShellMenuScope) -> u32 {
    match scope {
        ShellMenuScope::AllFiles => SCOPE_ALL_FILES_MASK,
        ShellMenuScope::ImageFile => SCOPE_IMAGE_FILE_MASK,
        ShellMenuScope::Directory => SCOPE_DIRECTORY_MASK,
        ShellMenuScope::DirectoryBackground => SCOPE_DIRECTORY_BG_MASK,
        ShellMenuScope::Drive => SCOPE_DRIVE_MASK,
    }
}

pub struct ShellIntegrationManager;

impl ShellIntegrationManager {
    pub fn config_key_for_action(action: ShellContextAction) -> &'static str {
        meta_for(action).config_key
    }

    pub fn verb_id_for_action(action: ShellContextAction) -> &'static str {
        meta_for(action).verb_id
    }

    /// 返回动作对应的规范 `--shell-action <cli_action>` 字符串（与 `t3k-app` 100% 对齐）。
    pub fn cli_action_for_action(action: ShellContextAction) -> &'static str {
        meta_for(action).cli_action
    }

    /// 根据语种标签（如 `"zh-CN"`、`"en-US"`、`"ja"`）判定是否采用中文菜单文案。
    pub fn is_chinese_locale(locale: &str) -> bool {
        let trimmed = locale.trim().to_ascii_lowercase();
        trimmed.is_empty() || trimmed.starts_with("zh")
    }

    pub fn scope_shell_relative_path(scope: ShellMenuScope) -> &'static str {
        match scope {
            ShellMenuScope::AllFiles => r"*\shell",
            ShellMenuScope::ImageFile => r"SystemFileAssociations\image\shell",
            ShellMenuScope::Directory => r"Directory\shell",
            ShellMenuScope::DirectoryBackground => r"Directory\Background\shell",
            ShellMenuScope::Drive => r"Drive\shell",
        }
    }

    /// 归一化资源管理器传入路径（修复盘符根 `"D:\"` 被 CRT 转义为 `D:"` 的经典 Bug）。
    pub fn normalize_shell_target_path(raw_path: &str) -> String {
        let mut s = raw_path.trim().to_string();
        if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
            s = s[1..s.len() - 1].trim().to_string();
        } else {
            s = s.trim_matches('"').trim().to_string();
        }
        if s.is_empty() {
            return String::new();
        }
        s = s.replace('/', "\\");

        let is_unc = s.starts_with(r"\\");
        let mut collapsed = String::with_capacity(s.len() + 1);
        let mut idx = 0usize;
        if is_unc {
            collapsed.push_str(r"\\");
            idx = 2;
            while idx < s.len() && s.as_bytes()[idx] == b'\\' {
                idx += 1;
            }
        }
        for b in s[idx..].chars() {
            if b == '\\' && collapsed.ends_with('\\') {
                continue;
            }
            collapsed.push(b);
        }
        if collapsed.is_empty() || collapsed == r"\\" {
            return String::new();
        }

        let cb = collapsed.as_bytes();
        if cb.len() == 2 && cb[0].is_ascii_alphabetic() && cb[1] == b':' {
            collapsed.push('\\');
            return collapsed;
        }
        if cb.len() == 3 && cb[0].is_ascii_alphabetic() && cb[1] == b':' && cb[2] == b'\\' {
            return collapsed;
        }
        while collapsed.len() > 3 && collapsed.ends_with('\\') {
            collapsed.pop();
        }
        if is_unc && collapsed.len() > 2 && collapsed.ends_with('\\') {
            collapsed.pop();
        }
        if collapsed == r"\\" {
            return String::new();
        }
        collapsed
    }

    fn is_action_enabled_in_cfg(cfg: &ShellContextConfig, action: ShellContextAction) -> bool {
        match action {
            ShellContextAction::SearchFolder => cfg.search_folder,
            ShellContextAction::PinImage => cfg.pin_image,
            ShellContextAction::OcrImage => cfg.ocr_image,
            ShellContextAction::PicasaViewer => cfg.picasa_viewer,
            ShellContextAction::QuickLookPreview => cfg.quick_look_preview,
            ShellContextAction::DialogAddFavorite => cfg.dialog_add_favorite,
            ShellContextAction::FileLocksmith => cfg.file_locksmith,
        }
    }

    /// 纯规划函数：按作用域与配置快照独立计算平铺或自动折叠进 `Tools3000.Menu` 级联子菜单（默认中文文案）。
    pub fn plan_shell_menus_for_scope(
        scope: ShellMenuScope,
        cfg: &ShellContextConfig,
        exe_path: &Path,
    ) -> ShellScopeMenuPlan {
        Self::plan_shell_menus_for_scope_with_lang(scope, cfg, exe_path, true)
    }

    /// 纯规划函数（支持中英文双语标签）：`is_zh = true` 使用中文，`false` 使用英文。
    pub fn plan_shell_menus_for_scope_with_lang(
        scope: ShellMenuScope,
        cfg: &ShellContextConfig,
        exe_path: &Path,
        is_zh: bool,
    ) -> ShellScopeMenuPlan {
        let scope_rel = Self::scope_shell_relative_path(scope).to_string();
        let exe_str = exe_path.to_string_lossy();
        let icon_str = format!("\"{exe_str}\",0");
        let target_arg = if scope == ShellMenuScope::DirectoryBackground {
            "%V"
        } else {
            "%1"
        };
        let mask = scope_mask(scope);

        let mut normal_actions = Vec::new();
        let mut shift_actions = Vec::new();
        for meta in &ACTION_METADATA {
            if (meta.scope_mask & mask) == 0 {
                continue;
            }
            if !Self::is_action_enabled_in_cfg(cfg, meta.action) {
                continue;
            }
            if meta.action == ShellContextAction::FileLocksmith && cfg.file_locksmith_shift_only {
                shift_actions.push(meta);
            } else {
                normal_actions.push(meta);
            }
        }

        let collapsed = normal_actions.len() >= 2;
        let mut top_level_verbs = Vec::new();
        let mut cascade_verbs = Vec::new();

        let make_cmd = |meta: &ActionMeta| -> String {
            format!("\"{exe_str}\" --shell-action {} \"{target_arg}\"", meta.cli_action)
        };
        let pick_flat_label = |meta: &ActionMeta| -> String {
            if is_zh {
                meta.flat_label_zh.to_string()
            } else {
                meta.flat_label_en.to_string()
            }
        };
        let pick_nested_label = |meta: &ActionMeta| -> String {
            if is_zh {
                meta.nested_label_zh.to_string()
            } else {
                meta.nested_label_en.to_string()
            }
        };

        if collapsed {
            for (idx, meta) in normal_actions.iter().enumerate() {
                cascade_verbs.push(ShellPlannedVerb {
                    action: meta.action,
                    key_name: format!("{:02}_{}", idx + 1, meta.verb_id),
                    label: pick_nested_label(meta),
                    icon: icon_str.clone(),
                    command: make_cmd(meta),
                    extended_shift_only: false,
                });
            }
        } else if let Some(meta) = normal_actions.first() {
            top_level_verbs.push(ShellPlannedVerb {
                action: meta.action,
                key_name: format!("Tools3000.{}", meta.verb_id),
                label: pick_flat_label(meta),
                icon: icon_str.clone(),
                command: make_cmd(meta),
                extended_shift_only: false,
            });
        }

        for meta in shift_actions {
            top_level_verbs.push(ShellPlannedVerb {
                action: meta.action,
                key_name: format!("Tools3000.{}", meta.verb_id),
                label: pick_flat_label(meta),
                icon: icon_str.clone(),
                command: make_cmd(meta),
                extended_shift_only: true,
            });
        }

        ShellScopeMenuPlan {
            scope,
            scope_shell_relative_path: scope_rel,
            collapsed_into_submenu: collapsed,
            cascade_parent_key_name: if collapsed {
                CASCADE_MENU_KEY_NAME.to_string()
            } else {
                String::new()
            },
            cascade_parent_label: if collapsed {
                "Tools3000".to_string()
            } else {
                String::new()
            },
            cascade_parent_icon: if collapsed { icon_str } else { String::new() },
            top_level_verbs,
            cascade_verbs,
        }
    }

    /// 返回全部受管 HKCU 注册表键相对路径清单。
    pub fn all_managed_registry_key_paths(reg_root_prefix: Option<&str>) -> Vec<String> {
        let root = reg_root_prefix.unwrap_or(DEFAULT_REG_ROOT_PREFIX);
        let mut keys = Vec::new();
        for scope in ALL_SHELL_SCOPES {
            let scope_rel = Self::scope_shell_relative_path(scope);
            keys.push(format!(r"{root}\{scope_rel}\{CASCADE_MENU_KEY_NAME}"));
            let mask = scope_mask(scope);
            for meta in &ACTION_METADATA {
                if (meta.scope_mask & mask) != 0 {
                    keys.push(format!(r"{root}\{scope_rel}\Tools3000.{}", meta.verb_id));
                }
            }
            if scope == ShellMenuScope::ImageFile {
                keys.push(format!(r"{root}\{scope_rel}\{LEGACY_PIN_IMAGE_KEY_NAME}"));
            }
        }
        keys
    }

    /// 清理全部受管 HKCU 注册表右键菜单键（支持 `dry_run`）。
    pub fn clear_all_managed_menus(
        reg_root_prefix: Option<&str>,
        dry_run: bool,
    ) -> Result<Vec<String>, String> {
        let keys = Self::all_managed_registry_key_paths(reg_root_prefix);
        if dry_run {
            return Ok(keys);
        }
        #[cfg(windows)]
        {
            for subkey in &keys {
                let _ = windows_registry::CURRENT_USER.remove_tree(subkey);
            }
        }
        if reg_root_prefix.is_none() {
            notify_shell_assoc_changed();
        }
        Ok(keys)
    }

    /// 按显式配置快照执行全量幂等 HKCU 同步（先清后写，支持 `dry_run` 与可注入注册表前缀，默认中文）。
    pub fn sync_all_for_config(
        cfg: &ShellContextConfig,
        exe_path: &Path,
        reg_root_prefix: Option<&str>,
        dry_run: bool,
    ) -> Result<ShellSyncReport, String> {
        Self::sync_all_for_config_with_lang(cfg, exe_path, reg_root_prefix, dry_run, true)
    }

    /// 按显式语言代码（如 `"zh-CN"` / `"en-US"`）执行全量幂等 HKCU 同步。
    pub fn sync_all_for_config_with_locale(
        cfg: &ShellContextConfig,
        exe_path: &Path,
        reg_root_prefix: Option<&str>,
        dry_run: bool,
        locale: &str,
    ) -> Result<ShellSyncReport, String> {
        Self::sync_all_for_config_with_lang(
            cfg,
            exe_path,
            reg_root_prefix,
            dry_run,
            Self::is_chinese_locale(locale),
        )
    }

    /// 按显式配置快照与双语标志执行全量幂等 HKCU 同步（先清后写，支持 `dry_run` 与可注入注册表前缀）。
    pub fn sync_all_for_config_with_lang(
        cfg: &ShellContextConfig,
        exe_path: &Path,
        reg_root_prefix: Option<&str>,
        dry_run: bool,
        is_zh: bool,
    ) -> Result<ShellSyncReport, String> {
        let root = reg_root_prefix.unwrap_or(DEFAULT_REG_ROOT_PREFIX);
        let removed_keys = Self::clear_all_managed_menus(Some(root), dry_run)?;

        let mut plans = Vec::with_capacity(ALL_SHELL_SCOPES.len());
        let mut written_keys = Vec::new();

        for scope in ALL_SHELL_SCOPES {
            let plan = Self::plan_shell_menus_for_scope_with_lang(scope, cfg, exe_path, is_zh);
            let scope_base = format!(r"{root}\{}", plan.scope_shell_relative_path);

            if plan.collapsed_into_submenu {
                let parent_key = format!(r"{scope_base}\{}", plan.cascade_parent_key_name);
                written_keys.push(parent_key.clone());
                if !dry_run {
                    write_cascade_parent_key(&parent_key, &plan)?;
                }
                for verb in &plan.cascade_verbs {
                    let sub_key = format!(r"{parent_key}\shell\{}", verb.key_name);
                    written_keys.push(sub_key.clone());
                    if !dry_run {
                        write_verb_key(&sub_key, verb)?;
                    }
                }
            }

            for verb in &plan.top_level_verbs {
                let verb_key = format!(r"{scope_base}\{}", verb.key_name);
                written_keys.push(verb_key.clone());
                if !dry_run {
                    write_verb_key(&verb_key, verb)?;
                }
            }
            plans.push(plan);
        }

        if !dry_run && reg_root_prefix.is_none() {
            notify_shell_assoc_changed();
        }

        Ok(ShellSyncReport {
            ok: true,
            dry_run,
            written_keys,
            removed_keys,
            plans,
        })
    }

    /// 查询指定动作是否已在 HKCU 注册表（一级平铺、级联子菜单或历史 `Tools3000PinImage` 键）真实存在。
    pub fn is_action_registered_in_registry(
        action: ShellContextAction,
        reg_root_prefix: Option<&str>,
    ) -> Option<bool> {
        let root = reg_root_prefix.unwrap_or(DEFAULT_REG_ROOT_PREFIX);
        let meta = meta_for(action);
        #[cfg(windows)]
        {
            for scope in ALL_SHELL_SCOPES {
                if (meta.scope_mask & scope_mask(scope)) == 0 {
                    continue;
                }
                let scope_base = format!(r"{root}\{}", Self::scope_shell_relative_path(scope));
                // 1. 一级平铺
                let flat_key = format!(r"{scope_base}\Tools3000.{}", meta.verb_id);
                if let Ok(k) = windows_registry::CURRENT_USER.open(&flat_key) {
                    let shift_only = k.get_string("Extended").is_ok();
                    return Some(shift_only);
                }
                // 2. 级联子菜单
                let cascade_shell = format!(r"{scope_base}\{CASCADE_MENU_KEY_NAME}\shell");
                if let Ok(parent_shell) = windows_registry::CURRENT_USER.open(&cascade_shell)
                    && let Ok(sub_names) = parent_shell.keys()
                {
                    let suffix = format!("_{}", meta.verb_id);
                    for name in sub_names {
                        if name.ends_with(&suffix) {
                            return Some(false);
                        }
                    }
                }
                // 3. 历史遗留键 `Tools3000PinImage` 探测（对应 main:ShellIntegrationManager.cpp:676-683）
                if action == ShellContextAction::PinImage && scope == ShellMenuScope::ImageFile {
                    let legacy_key = format!(r"{scope_base}\{LEGACY_PIN_IMAGE_KEY_NAME}");
                    if windows_registry::CURRENT_USER.open(&legacy_key).is_ok() {
                        return Some(false);
                    }
                }
            }
            None
        }
        #[cfg(not(windows))]
        {
            let _ = (root, meta);
            None
        }
    }

    /// 一键注册 Picasa Viewer 全部 16 种图像格式关联（支持 `dry_run` 与可注入前缀）。
    pub fn associate_picasa_viewer(
        viewer_exe: &Path,
        reg_root_prefix: Option<&str>,
        dry_run: bool,
    ) -> Result<PicasaAssociationReport, String> {
        let root = reg_root_prefix.unwrap_or(DEFAULT_REG_ROOT_PREFIX);
        let prog_id_key = format!(r"{root}\{PICASA_PROG_ID}");
        let cmd_key = format!(r"{prog_id_key}\shell\open\command");
        let icon_key = format!(r"{prog_id_key}\DefaultIcon");
        let mut touched_keys = vec![prog_id_key.clone(), icon_key.clone(), cmd_key.clone()];
        let extensions: Vec<String> = PICASA_MANAGED_EXTENSIONS
            .iter()
            .map(|e| (*e).to_string())
            .collect();

        for ext in &extensions {
            touched_keys.push(format!(r"{root}\{ext}\OpenWithProgids"));
        }

        if !dry_run {
            #[cfg(windows)]
            {
                let exe_str = viewer_exe.to_string_lossy();
                let k_prog = windows_registry::CURRENT_USER
                    .create(&prog_id_key)
                    .map_err(|e| e.to_string())?;
                k_prog
                    .set_string("", "Tools3000 Picasa Image Viewer")
                    .map_err(|e| e.to_string())?;
                let k_icon = windows_registry::CURRENT_USER
                    .create(&icon_key)
                    .map_err(|e| e.to_string())?;
                k_icon
                    .set_string("", format!("\"{exe_str}\",0"))
                    .map_err(|e| e.to_string())?;
                let k_cmd = windows_registry::CURRENT_USER
                    .create(&cmd_key)
                    .map_err(|e| e.to_string())?;
                k_cmd
                    .set_string("", format!("\"{exe_str}\" \"%1\""))
                    .map_err(|e| e.to_string())?;

                for ext in &extensions {
                    let owp_key = format!(r"{root}\{ext}\OpenWithProgids");
                    let k_owp = windows_registry::CURRENT_USER
                        .create(&owp_key)
                        .map_err(|e| e.to_string())?;
                    k_owp
                        .set_string(PICASA_PROG_ID, "")
                        .map_err(|e| e.to_string())?;
                }
            }
            #[cfg(not(windows))]
            {
                let _ = viewer_exe;
            }
            if reg_root_prefix.is_none() {
                notify_shell_assoc_changed();
            }
        }

        Ok(PicasaAssociationReport {
            ok: true,
            dry_run,
            associated: true,
            prog_id: PICASA_PROG_ID.to_string(),
            extensions,
            touched_keys,
        })
    }

    /// 一键注销 Picasa Viewer 图像格式关联（支持 `dry_run` 与可注入前缀）。
    pub fn unassociate_picasa_viewer(
        reg_root_prefix: Option<&str>,
        dry_run: bool,
    ) -> Result<PicasaAssociationReport, String> {
        let root = reg_root_prefix.unwrap_or(DEFAULT_REG_ROOT_PREFIX);
        let prog_id_key = format!(r"{root}\{PICASA_PROG_ID}");
        let legacy_prog_id_key = format!(r"{root}\{LEGACY_PICASA_PROG_ID}");
        let mut touched_keys = vec![prog_id_key.clone()];
        let extensions: Vec<String> = PICASA_MANAGED_EXTENSIONS
            .iter()
            .map(|e| (*e).to_string())
            .collect();

        for ext in &extensions {
            touched_keys.push(format!(r"{root}\{ext}\OpenWithProgids"));
        }

        if !dry_run {
            #[cfg(windows)]
            {
                for ext in &extensions {
                    let owp_key = format!(r"{root}\{ext}\OpenWithProgids");
                    if let Ok(k) = windows_registry::CURRENT_USER.open(&owp_key) {
                        let _ = k.remove_value(PICASA_PROG_ID);
                        let _ = k.remove_value(LEGACY_PICASA_PROG_ID);
                    }
                }
                let _ = windows_registry::CURRENT_USER.remove_tree(&prog_id_key);
                let _ = windows_registry::CURRENT_USER.remove_tree(&legacy_prog_id_key);
            }
            if reg_root_prefix.is_none() {
                notify_shell_assoc_changed();
            }
        }

        Ok(PicasaAssociationReport {
            ok: true,
            dry_run,
            associated: false,
            prog_id: PICASA_PROG_ID.to_string(),
            extensions,
            touched_keys,
        })
    }

    /// 查询 Picasa Viewer 关联状态。
    pub fn is_picasa_viewer_associated(reg_root_prefix: Option<&str>) -> bool {
        let root = reg_root_prefix.unwrap_or(DEFAULT_REG_ROOT_PREFIX);
        let prog_id_key = format!(r"{root}\{PICASA_PROG_ID}");
        #[cfg(windows)]
        {
            windows_registry::CURRENT_USER.open(&prog_id_key).is_ok()
        }
        #[cfg(not(windows))]
        {
            let _ = prog_id_key;
            false
        }
    }
}

#[cfg(windows)]
fn write_cascade_parent_key(parent_key: &str, plan: &ShellScopeMenuPlan) -> Result<(), String> {
    let k = windows_registry::CURRENT_USER
        .create(parent_key)
        .map_err(|e| e.to_string())?;
    k.set_string("MUIVerb", &plan.cascade_parent_label)
        .map_err(|e| e.to_string())?;
    k.set_string("Icon", &plan.cascade_parent_icon)
        .map_err(|e| e.to_string())?;
    k.set_string("SubCommands", "")
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(not(windows))]
fn write_cascade_parent_key(_parent_key: &str, _plan: &ShellScopeMenuPlan) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn write_verb_key(verb_key: &str, verb: &ShellPlannedVerb) -> Result<(), String> {
    let k = windows_registry::CURRENT_USER
        .create(verb_key)
        .map_err(|e| e.to_string())?;
    k.set_string("", &verb.label).map_err(|e| e.to_string())?;
    k.set_string("MUIVerb", &verb.label)
        .map_err(|e| e.to_string())?;
    k.set_string("Icon", &verb.icon)
        .map_err(|e| e.to_string())?;
    // 防止用户多选文件右键触发进程风暴（与 main:ShellIntegrationManager.cpp:265 对齐）
    k.set_string("MultiSelectModel", "Single")
        .map_err(|e| e.to_string())?;
    if verb.extended_shift_only {
        k.set_string("Extended", "").map_err(|e| e.to_string())?;
    }
    let cmd_key = format!(r"{verb_key}\command");
    let kc = windows_registry::CURRENT_USER
        .create(&cmd_key)
        .map_err(|e| e.to_string())?;
    kc.set_string("", &verb.command)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(not(windows))]
fn write_verb_key(_verb_key: &str, _verb: &ShellPlannedVerb) -> Result<(), String> {
    Ok(())
}

fn notify_shell_assoc_changed() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planner_auto_collapses_two_or_more_normal_items_and_isolates_shift_only() {
        let exe = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");

        // 1 项普通 + 1 项 Shift-only -> 不折叠，平铺两项
        let single_cfg = ShellContextConfig {
            quick_look_preview: true,
            file_locksmith: true,
            file_locksmith_shift_only: true,
            ..Default::default()
        };
        let plan1 = ShellIntegrationManager::plan_shell_menus_for_scope(
            ShellMenuScope::AllFiles,
            &single_cfg,
            exe,
        );
        assert!(!plan1.collapsed_into_submenu);
        assert_eq!(plan1.top_level_verbs.len(), 2);
        assert!(plan1.cascade_verbs.is_empty());
        assert!(plan1.top_level_verbs[1].extended_shift_only);

        // 3 项图片动作全开 -> 自动折叠进 Tools3000.Menu 级联子菜单
        let img_cfg = ShellContextConfig {
            pin_image: true,
            ocr_image: true,
            picasa_viewer: true,
            ..Default::default()
        };
        let plan_img = ShellIntegrationManager::plan_shell_menus_for_scope(
            ShellMenuScope::ImageFile,
            &img_cfg,
            exe,
        );
        assert!(plan_img.collapsed_into_submenu);
        assert_eq!(plan_img.cascade_parent_key_name, CASCADE_MENU_KEY_NAME);
        assert_eq!(plan_img.cascade_verbs.len(), 3);
        assert!(plan_img.top_level_verbs.is_empty());
    }

    #[test]
    fn normalize_shell_target_path_fixes_drive_root_quote_escape() {
        assert_eq!(
            ShellIntegrationManager::normalize_shell_target_path(r#"D:""#),
            r"D:\"
        );
        assert_eq!(
            ShellIntegrationManager::normalize_shell_target_path(r#""C:\Users\demo\file.txt""#),
            r"C:\Users\demo\file.txt"
        );
        assert_eq!(
            ShellIntegrationManager::normalize_shell_target_path(r"\\NAS\Share\Folder\"),
            r"\\NAS\Share\Folder"
        );
    }

    #[test]
    fn dry_run_and_isolated_registry_sync_and_picasa_association() {
        let exe = Path::new(r"C:\Tools3000\Tools3000.exe");
        let viewer = Path::new(r"C:\Tools3000\Tools3000_Viewer.exe");
        let cfg = ShellContextConfig {
            search_folder: true,
            pin_image: true,
            ocr_image: true,
            ..Default::default()
        };

        let dry = ShellIntegrationManager::sync_all_for_config(&cfg, exe, None, true).unwrap();
        assert!(dry.ok && dry.dry_run);
        assert!(!dry.written_keys.is_empty());

        // 验证 GPUI FileLocksmith 域 `enabled` / `shiftOnly` 字段别名反序列化兼容
        let alias_cfg: ShellContextConfig = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "shiftOnly": false
        }))
        .unwrap();
        assert!(alias_cfg.file_locksmith);
        assert!(!alias_cfg.file_locksmith_shift_only);

        let dry_picasa =
            ShellIntegrationManager::associate_picasa_viewer(viewer, None, true).unwrap();
        assert!(dry_picasa.ok && dry_picasa.dry_run && dry_picasa.associated);
        assert_eq!(dry_picasa.extensions.len(), PICASA_MANAGED_EXTENSIONS.len());

        #[cfg(windows)]
        {
            let test_prefix = format!(r"Software\Tools3000RustTests\Shell_{}\Classes", std::process::id());
            let test_root = format!(r"Software\Tools3000RustTests\Shell_{}", std::process::id());
            let _ = windows_registry::CURRENT_USER.remove_tree(&test_root);

            let report = ShellIntegrationManager::sync_all_for_config(
                &cfg,
                exe,
                Some(&test_prefix),
                false,
            )
            .unwrap();
            assert!(report.ok && !report.dry_run);
            assert_eq!(
                ShellIntegrationManager::is_action_registered_in_registry(
                    ShellContextAction::SearchFolder,
                    Some(&test_prefix)
                ),
                Some(false)
            );
            assert_eq!(
                ShellIntegrationManager::is_action_registered_in_registry(
                    ShellContextAction::PinImage,
                    Some(&test_prefix)
                ),
                Some(false)
            );
            assert_eq!(
                ShellIntegrationManager::is_action_registered_in_registry(
                    ShellContextAction::QuickLookPreview,
                    Some(&test_prefix)
                ),
                None
            );

            let assoc = ShellIntegrationManager::associate_picasa_viewer(
                viewer,
                Some(&test_prefix),
                false,
            )
            .unwrap();
            assert!(assoc.associated);
            assert!(ShellIntegrationManager::is_picasa_viewer_associated(Some(
                &test_prefix
            )));

            let unassoc =
                ShellIntegrationManager::unassociate_picasa_viewer(Some(&test_prefix), false)
                    .unwrap();
            assert!(!unassoc.associated);
            assert!(!ShellIntegrationManager::is_picasa_viewer_associated(Some(
                &test_prefix
            )));

            ShellIntegrationManager::clear_all_managed_menus(Some(&test_prefix), false).unwrap();
            assert_eq!(
                ShellIntegrationManager::is_action_registered_in_registry(
                    ShellContextAction::SearchFolder,
                    Some(&test_prefix)
                ),
                None
            );
            let _ = windows_registry::CURRENT_USER.remove_tree(&test_root);
        }
    }
}
