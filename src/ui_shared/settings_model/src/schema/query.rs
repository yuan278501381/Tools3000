use super::*;


pub fn find_page_by_id(id: &str) -> Option<&'static PageDef> {
    PAGES.iter().find(|p| p.id == id)
}

/// 各设置页面的旧称与同义检索别名（保障 Ctrl+K 与模块页检索 100% 向后兼容）
pub fn page_search_aliases(page_id: &str) -> &'static str {
    match page_id {
        "general" => "常规设置 通用设置 general settings",
        "capture" => "截图与录屏 屏幕贴图 贴图到屏幕 贴到桌面 pin to screen pin to desktop",
        "clipboard" => "历史剪贴板 剪贴板历史 clipboard history",
        "hotcorner" => "触发角与贴边 屏幕触发角 触发角 hot corners edges",
        "text_expander" => "快捷短语 文本扩展器 快捷短语展开 text expander snippet",
        "keyboard_remapper" => {
            "键鼠映射 键盘映射 键盘映射与超键层 鼠标按键映射 侧键 改键 多步宏 key mouse remap keyboard remapper"
        }
        "search" => "全局搜索 文件搜索 全局快速搜索 instant search file search",
        "dialog_enhancer" => "对话框助手 文件对话框助手 dialog enhancer",
        "picasa_viewer" => {
            "Picasa 看图器 Picasa 图片查看器 Picasa 极速看图器 picasa viewer photo viewer"
        }
        "spotlight" => "聚光灯与鼠标特效 鼠标演示与特效 spotlight mouse fx highlights",
        "remote_boost" => "远程控制增强 远程协助增强 remote boost",
        "stats" => "按键统计 数据统计 key statistics",
        "performance" => "性能与内存 性能与内存治理 内存策略 performance memory policy",
        "about" => "关于与更新 关于 about updates",
        _ => "",
    }
}

pub fn find_setting_by_id(id: &str) -> Option<&'static SettingDef> {
    SETTINGS_SCHEMA.iter().find(|d| d.id == id)
}

/// 将 FloatStepper 百分位整数（如 225）转换为精确两位小数浮点（如 2.25）
pub fn float_stepper_from_hundredths(raw: i32) -> f64 {
    (raw as f64) / 100.0
}

/// 将真实浮点值（如 2.25）转换为 FloatStepper 百分位整数（如 225）
pub fn float_stepper_to_hundredths(val: f64) -> i32 {
    (val * 100.0).round() as i32
}

/// 按 SettingDef 的控件类型与默认 JSON 值类型规范化写入值：
/// - `FloatStepper`：兼容真实浮点（如 `2.25`、`0.16`）与百分位整数（如 `225`、`16`），统一钳制并输出洁净 2 位小数 JSON 浮点；
/// - `Choice`：依据 `default_json` 类型自动输出整数（如 `watermarkMode: 0|1|2`、`studioZoomMode: 1|2`、`countdownSeconds: 0|3|5|10`、`gifLoopCount: 0|-1`、`logRetentionDays: 7`）、浮点（如 `trailOutlineWidth: 1.5`）或字符串；
/// - `IntStepper`：将字符串数字或浮点稳健归一化为整数。
pub fn normalize_setting_value(def: &SettingDef, raw: Value) -> Value {
    match def.kind {
        ControlKind::FloatStepper => {
            let min_f = float_stepper_from_hundredths(def.min_val);
            let max_f = float_stepper_from_hundredths(def.max_val);
            let parsed_f = match &raw {
                Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        // 若传入百分位整数（落在 [min_val, max_val] 且超过真实浮点上限），自动除以 100.0
                        let as_f = i as f64;
                        if i >= def.min_val as i64 && i <= def.max_val as i64 && as_f > max_f {
                            as_f / 100.0
                        } else {
                            as_f
                        }
                    } else {
                        n.as_f64().unwrap_or(min_f)
                    }
                }
                Value::String(s) => {
                    let trimmed = s.trim();
                    if let Ok(i) = trimmed.parse::<i64>() {
                        let as_f = i as f64;
                        if i >= def.min_val as i64 && i <= def.max_val as i64 && as_f > max_f {
                            as_f / 100.0
                        } else {
                            as_f
                        }
                    } else {
                        trimmed.parse::<f64>().unwrap_or(min_f)
                    }
                }
                _ => default_value(def).as_f64().unwrap_or(min_f),
            };
            let clamped = parsed_f.clamp(min_f, max_f);
            let rounded = (clamped * 100.0).round() / 100.0;
            json!(rounded)
        }
        ControlKind::Choice => {
            let dft = default_value(def);
            if dft.is_i64() || dft.is_u64() {
                let n = raw
                    .as_i64()
                    .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                    .or_else(|| raw.as_f64().map(|f| f.round() as i64))
                    .unwrap_or_else(|| dft.as_i64().unwrap_or(0));
                json!(n)
            } else if dft.is_f64() {
                let f = raw
                    .as_f64()
                    .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                    .unwrap_or_else(|| dft.as_f64().unwrap_or(0.0));
                let rounded = (f * 100.0).round() / 100.0;
                json!(rounded)
            } else {
                match raw {
                    Value::String(s) => Value::String(s),
                    Value::Number(n) => Value::String(n.to_string()),
                    other => other,
                }
            }
        }
        ControlKind::IntStepper => {
            if let Some(i) = raw
                .as_i64()
                .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                .or_else(|| raw.as_f64().map(|f| f.round() as i64))
            {
                json!(i)
            } else {
                raw
            }
        }
        _ => raw,
    }
}

/// 按点路径（如 "settings.snapZones.triggerMode" 或 "copyToClipboard"）在域缓存 JSON 中读取值
pub fn read_dotted_value<'a>(root: &'a Value, dotted: &str) -> Option<&'a Value> {
    if dotted.is_empty() {
        return None;
    }
    let mut cur = root;
    for seg in dotted.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

/// 按点路径向域缓存 JSON 写入值（自动创建中间对象）
pub fn write_dotted_value(root: &mut Value, dotted: &str, value: Value) {
    if dotted.is_empty() {
        return;
    }
    if !root.is_object() {
        *root = json!({});
    }
    let parts: Vec<&str> = dotted.split('.').collect();
    let mut cur = root;
    for seg in &parts[..parts.len() - 1] {
        if !cur.is_object() {
            *cur = json!({});
        }
        let map = cur.as_object_mut().unwrap();
        cur = map.entry((*seg).to_string()).or_insert_with(|| json!({}));
    }
    if !cur.is_object() {
        *cur = json!({});
    }
    cur.as_object_mut()
        .unwrap()
        .insert(parts[parts.len() - 1].to_string(), value);
}

/// 从分域状态缓存解析某设置项的当前有效值（缺省回落 default_json）
pub fn resolve_domain_value(domains: &HashMap<String, Value>, def: &SettingDef) -> Value {
    if let Some(dom) = domains.get(def.domain)
        && let Some(v) = read_dotted_value(dom, def.field_path)
            && !v.is_null() {
                return v.clone();
            }
    default_value(def)
}

pub fn default_value(def: &SettingDef) -> Value {
    serde_json::from_str(def.default_json).unwrap_or(Value::Null)
}

pub fn is_modified(domains: &HashMap<String, Value>, def: &SettingDef) -> bool {
    if matches!(
        def.kind,
        ControlKind::HotkeyRow | ControlKind::ActionRow | ControlKind::InfoBanner | ControlKind::PathPicker
    ) {
        return false;
    }
    // 域尚未加载或后端未返回该字段时视为默认态，避免懒加载切页时计数虚高
    let Some(dom) = domains.get(def.domain) else {
        return false;
    };
    let Some(cur) = read_dotted_value(dom, def.field_path) else {
        return false;
    };
    if cur.is_null() {
        return false;
    }
    let normalized_cur = if def.kind == ControlKind::FloatStepper {
        normalize_setting_value(def, cur.clone())
    } else {
        cur.clone()
    };
    let dft = default_value(def);
    match (&normalized_cur, &dft) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() > 1e-6,
            _ => a != b,
        },
        (Value::String(a), Value::Number(b)) => match (a.trim().parse::<f64>().ok(), b.as_f64()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() > 1e-6,
            _ => true,
        },
        (Value::Number(a), Value::String(b)) => match (a.as_f64(), b.trim().parse::<f64>().ok()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() > 1e-6,
            _ => true,
        },
        (Value::String(a), Value::String(b)) => !a.trim().eq_ignore_ascii_case(b.trim()),
        _ => normalized_cur != dft,
    }
}

/// 构造真实后端更新 RPC 载荷：
/// - `hotkey.rebind` -> `{"name": def.hotkey_or_action, "hotkey": new_value}`；
/// - `autoStart.set` -> `{"enabled": new_value}`；
/// - `window_manager`（`settings.*` 路径）-> `{"settings": { ... }}`（严格对接 `WindowKitController::updateSettings`）；
/// - `FloatStepper` / `Choice` 自动完成定点浮点或整型/字符串类型规范化。
pub fn build_domain_update_rpc(def: &SettingDef, new_value: Value) -> Option<(String, Value)> {
    if def.rpc_method.is_empty() {
        return None;
    }
    if def.rpc_method == "hotkey.rebind" {
        let name = if !def.hotkey_or_action.is_empty() {
            def.hotkey_or_action
        } else {
            def.field_path
        };
        if name.is_empty() {
            return None;
        }
        return Some((
            "hotkey.rebind".to_string(),
            json!({ "name": name, "hotkey": new_value }),
        ));
    }
    if def.field_path.is_empty() {
        return None;
    }
    if def.rpc_method == "autoStart.set" {
        return Some(("autoStart.set".to_string(), json!({ "enabled": new_value })));
    }

    let normalized = normalize_setting_value(def, new_value);

    // WindowKitController::updateSettings 接受 {"settings": { <section>: { <field>: val } }}
    if def.domain == "window_manager" && def.field_path.starts_with("settings.") {
        let mut payload = json!({});
        write_dotted_value(&mut payload, def.field_path, normalized);
        return Some((def.rpc_method.to_string(), payload));
    }

    let mut payload = json!({});
    write_dotted_value(&mut payload, def.field_path, normalized);
    Some((def.rpc_method.to_string(), payload))
}

/// 需要与 `plugins.setEnabled` 同步生命周期的页面总开关映射（全站模块总启停已统一收敛至「功能模块」页，当前无冗余页内总开关）
pub fn plugin_id_for_master_toggle(_def_id: &str) -> Option<&'static str> {
    None
}

/// 带域上下文的真实后端更新 RPC 载荷构造器：
/// - `system.updateShellMenuConfig`：整包合并 `enabled` + `shiftOnly` 防单字段覆盖；
/// - `textExpander.updateSettings` (`excludedProcesses`)：将逗号/分号文本还原为后端真实 JSON Array；
/// - `clipboard.updateSettings` (`fixedX`/`fixedY`)：自动附带 `hasFixedAnchor: true`；
/// - `windowManager.updateSettings`：
///   * 开启任一子功能开关时同步带 `settings.enabled: true` 联动主开关；
///   * 修改 `workspaces.unrelatedAction` 时同步写入兼容字段 `minimizeUnrelated`；
/// - 其余所有设置项直接复用 `build_domain_update_rpc` 单一事实源。
pub fn build_domain_update_rpc_with_context(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
    new_value: Value,
) -> Option<(String, Value)> {
    if def.rpc_method == "system.updateShellMenuConfig" {
        let cur_dom = domains.get("file_locksmith");
        let mut enabled = cur_dom
            .and_then(|d| d.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut shift_only = cur_dom
            .and_then(|d| d.get("shiftOnly"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        match def.field_path {
            "enabled" => {
                if let Some(b) = new_value.as_bool() {
                    enabled = b;
                }
            }
            "shiftOnly" => {
                if let Some(b) = new_value.as_bool() {
                    shift_only = b;
                }
            }
            _ => return build_domain_update_rpc(def, new_value),
        }
        return Some((
            "system.updateShellMenuConfig".to_string(),
            json!({
                "enabled": enabled,
                "shiftOnly": shift_only,
            }),
        ));
    }
    if def.rpc_method == "textExpander.updateSettings" && def.field_path == "excludedProcesses" {
        let arr: Vec<String> = match &new_value {
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect(),
            Value::String(s) => s
                .split([',', ';', '，', '；', '\n'])
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| p.to_string())
                .collect(),
            _ => Vec::new(),
        };
        return Some((
            "textExpander.updateSettings".to_string(),
            json!({ "excludedProcesses": arr }),
        ));
    }
    if def.rpc_method == "capture.updateSettings"
        && matches!(
            def.field_path,
            "beautyShellMinimalBorder" | "beautyShellMinimalShadow"
        )
        && new_value.as_bool() == Some(false) {
            let other_key = if def.field_path == "beautyShellMinimalBorder" {
                "beautyShellMinimalShadow"
            } else {
                "beautyShellMinimalBorder"
            };
            let other_on = domains
                .get("capture")
                .and_then(|d| d.get(other_key))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !other_on {
                let mut payload = json!({});
                write_dotted_value(&mut payload, def.field_path, json!(false));
                write_dotted_value(&mut payload, other_key, json!(true));
                return Some(("capture.updateSettings".to_string(), payload));
            }
        }
    if def.rpc_method == "clipboard.updateSettings"
        && matches!(def.field_path, "fixedX" | "fixedY")
    {
        let normalized = normalize_setting_value(def, new_value);
        let mut payload = json!({ "hasFixedAnchor": true });
        write_dotted_value(&mut payload, def.field_path, normalized);
        return Some(("clipboard.updateSettings".to_string(), payload));
    }
    if def.rpc_method == "windowManager.updateSettings" {
        let normalized = normalize_setting_value(def, new_value);
        let mut payload = json!({});
        write_dotted_value(&mut payload, def.field_path, normalized.clone());
        if def.field_path.starts_with("settings.features.") && normalized.as_bool() == Some(true) {
            write_dotted_value(&mut payload, "enabled", json!(true));
        }
        if def.field_path == "settings.workspaces.unrelatedAction" {
            let min_unrel = normalized.as_str().is_some_and(|s| s != "keep");
            write_dotted_value(
                &mut payload,
                "settings.workspaces.minimizeUnrelated",
                json!(min_unrel),
            );
        }
        return Some(("windowManager.updateSettings".to_string(), payload));
    }
    build_domain_update_rpc(def, new_value)
}

pub fn count_modified_settings(domains: &HashMap<String, Value>) -> usize {
    SETTINGS_SCHEMA
        .iter()
        .filter(|d| is_modified(domains, d))
        .count()
}

/// 精确统计指定页面（及其当前子页签；若 `sub_tab` 为空则覆盖整页）中偏离默认值的设置项数量。
/// 纯工具/信息页（无 Schema 项）或未作改动的页面严格返回 0，杜绝跨页数字串联误导。
pub fn count_modified_settings_for_page(
    domains: &HashMap<String, Value>,
    page_id: &str,
    sub_tab: &str,
) -> usize {
    SETTINGS_SCHEMA
        .iter()
        .filter(|d| {
            d.page_id == page_id
                && (sub_tab.is_empty() || d.tab_id.is_empty() || d.tab_id == sub_tab)
                && is_modified(domains, d)
        })
        .count()
}

pub struct QueryFilter<'a> {
    pub page_id: &'a str,
    pub sub_tab: &'a str,
    pub search_query: &'a str,
    pub modified_only: bool,
    pub view_mode: SettingsViewMode,
    pub page_advanced_expanded: bool,
    /// 本页会话级原地保活集合（Anti-Evaporation Sticky Pinning）：
    /// 用户当前停留页面内交互过（修改/重置）的设置项 ID，即使恢复默认值或处于「仅看已修改」态，
    /// 亦在当前页面会话中原地保留展示，杜绝从鼠标指针底下瞬间蒸发导致下方行上跳。
    pub sticky_ids: Option<&'a HashSet<&'static str>>,
}

impl Default for QueryFilter<'_> {
    fn default() -> Self {
        Self {
            page_id: "",
            sub_tab: "",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Standard,
            page_advanced_expanded: false,
            sticky_ids: None,
        }
    }
}

pub struct QueryOutcome {
    pub primary_items: Vec<&'static SettingDef>,
    pub advanced_items: Vec<&'static SettingDef>,
    /// 严格遵循 `SETTINGS_SCHEMA` 原始单调顺序的全部当前可见项（含主项与已展开高级项），
    /// 供 UI 按 Section 卡片归组渲染，彻底消除「同卡片跨桶拼接导致修改/重置高级项时上下跳行」。
    pub ordered_visible_items: Vec<&'static SettingDef>,
    pub hidden_advanced_count: usize,
}

fn value_to_match_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn check_dep_condition(val: &Value, cond: DepCondition) -> bool {
    match cond {
        DepCondition::Truthy => val.as_bool().unwrap_or(false),
        DepCondition::Falsy => !val.as_bool().unwrap_or(false),
        DepCondition::Equals(expected) => value_to_match_str(val).eq_ignore_ascii_case(expected),
        DepCondition::NotEquals(expected) => !value_to_match_str(val).eq_ignore_ascii_case(expected),
        DepCondition::OneOf(list) => {
            let cur = value_to_match_str(val);
            list.iter().any(|item| cur.eq_ignore_ascii_case(item))
        }
    }
}

fn eval_dependency_bilingual_depth(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
    depth: usize,
) -> Result<(), Option<(&'static str, &'static str)>> {
    if depth >= 8 {
        return Ok(());
    }
    let Some(dep) = def.depends_on else {
        return Ok(());
    };

    if !dep.parent_id.is_empty()
        && let Some(parent) = find_setting_by_id(dep.parent_id) {
            match eval_dependency_bilingual_depth(domains, parent, depth + 1) {
                Err(None) => return Err(None),
                Err(Some(parent_hints)) => {
                    return match dep.on_unmet {
                        DepUnmetBehavior::Hide => Err(None),
                        DepUnmetBehavior::Disable => Err(Some(parent_hints)),
                    };
                }
                Ok(()) => {}
            }
            let parent_val = resolve_domain_value(domains, parent);
            if !check_dep_condition(&parent_val, dep.condition) {
                return match dep.on_unmet {
                    DepUnmetBehavior::Hide => Err(None),
                    DepUnmetBehavior::Disable => Err(Some((dep.hint_zh, dep.hint_en))),
                };
            }
            return Ok(());
        }

    if !dep.domain.is_empty() && !dep.field_path.is_empty() {
        let cur_val = domains
            .get(dep.domain)
            .and_then(|d| read_dotted_value(d, dep.field_path))
            .cloned()
            .unwrap_or(Value::Null);
        // 域缓存尚未回包（Null）时，Truthy 视为默认 false，NotEquals 视为默认满足
        let met = match (&cur_val, dep.condition) {
            (Value::Null, DepCondition::NotEquals(_)) => true,
            _ => check_dep_condition(&cur_val, dep.condition),
        };
        if !met {
            return match dep.on_unmet {
                DepUnmetBehavior::Hide => Err(None),
                DepUnmetBehavior::Disable => Err(Some((dep.hint_zh, dep.hint_en))),
            };
        }
    }

    Ok(())
}

/// 评估某条设置项的前置依赖状态（支持沿父链最多 8 层递归传播，彻底杜绝半截孤儿控件）
pub fn evaluate_dependency(domains: &HashMap<String, Value>, def: &SettingDef) -> DependencyEval {
    match eval_dependency_bilingual_depth(domains, def, 0) {
        Ok(()) => DependencyEval::Met,
        Err(None) => DependencyEval::Hidden,
        Err(Some((hint_zh, _))) => DependencyEval::Disabled(hint_zh),
    }
}

/// 评估前置依赖并返回双语禁用提示 `(hint_zh, hint_en)`（供多语言 UI 直接送入 `i18n::t_or`）
pub fn evaluate_dependency_hints(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
) -> Option<(&'static str, &'static str)> {
    match eval_dependency_bilingual_depth(domains, def, 0) {
        Err(Some(hints)) => Some(hints),
        _ => None,
    }
}

/// 检查某条设置项是否被企业管理员策略只读锁定（例如 `watermarkPolicyForced`）
pub fn is_setting_locked(domains: &HashMap<String, Value>, def: &SettingDef) -> bool {
    let Some(flag) = def.locked_by_flag else {
        return false;
    };
    domains
        .get(def.domain)
        .and_then(|d| read_dotted_value(d, flag))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 判定该设置项是否已由对应页面的专属动态工作台统一接管渲染：
/// - 常规页签视图下自动跳过重复静态 Schema 行（避免同一设置页出现两份同类控件）；
/// - 保留完整 `SETTINGS_SCHEMA` 元数据以支持 `Ctrl+K` 全局检索直达与「仅看已修改」追踪。
pub fn is_workbench_owned_setting(id: &str) -> bool {
    matches!(id, "srch-def-cat")
}

fn build_setting_search_haystack(i18n: &SettingsI18n, def: &SettingDef) -> String {
    let label = i18n.t_or_bilingual(def.label_key, def.fallback_zh, def.fallback_en);
    let desc = i18n.t_or_bilingual(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en);
    let section = i18n.t_or_bilingual("", def.section_zh, def.section_en);
    let mut hay = String::with_capacity(256);
    for seg in [
        label.as_str(), desc.as_str(), section.as_str(),
        def.fallback_zh, def.fallback_en, def.section_zh, def.section_en,
        def.keywords, page_search_aliases(def.page_id), def.page_id, def.id,
    ] {
        hay.push(' ');
        hay.push_str(&seg.to_ascii_lowercase());
    }
    for opt in def.choices {
        hay.push(' ');
        hay.push_str(&opt.fallback_zh.to_ascii_lowercase());
        hay.push(' ');
        hay.push_str(&opt.fallback_en.to_ascii_lowercase());
    }
    hay
}

/// 按语种缓存 `SETTINGS_SCHEMA` 预构建小写搜索文本，消除每帧重绘重复拼接数百条大字符串。
fn cached_locale_search_haystacks(i18n: &SettingsI18n) -> Option<std::sync::Arc<Vec<String>>> {
    if !i18n.custom_overrides.is_empty() { return None; }
    static CACHE: std::sync::OnceLock<std::sync::RwLock<HashMap<String, std::sync::Arc<Vec<String>>>>> = std::sync::OnceLock::new();
    let lock = CACHE.get_or_init(|| std::sync::RwLock::new(HashMap::new()));
    if let Some(hit) = lock.read().unwrap_or_else(|e| e.into_inner()).get(&i18n.code).cloned() { return Some(hit); }
    let arc = std::sync::Arc::new(SETTINGS_SCHEMA.iter().map(|def| build_setting_search_haystack(i18n, def)).collect());
    lock.write().unwrap_or_else(|e| e.into_inner()).insert(i18n.code.clone(), std::sync::Arc::clone(&arc));
    Some(arc)
}

pub fn query_settings(
    domains: &HashMap<String, Value>,
    i18n: &SettingsI18n,
    filter: &QueryFilter<'_>,
) -> QueryOutcome {
    let q = filter.search_query.trim().to_ascii_lowercase();
    let is_global_search = !q.is_empty();
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let max_direct = filter.view_mode.max_direct_level();
    let cached_hays = if is_global_search {
        cached_locale_search_haystacks(i18n)
    } else {
        None
    };

    // (def, is_primary, is_static_deferred) — 单遍严格保持 SETTINGS_SCHEMA 原始单调顺序
    let mut candidates: Vec<(&'static SettingDef, bool, bool)> = Vec::new();

    for (schema_idx, def) in SETTINGS_SCHEMA.iter().enumerate() {
        if !is_global_search {
            if def.page_id != filter.page_id {
                continue;
            }
            if !def.tab_id.is_empty() && !filter.sub_tab.is_empty() && def.tab_id != filter.sub_tab {
                continue;
            }
            if !filter.modified_only && is_workbench_owned_setting(def.id) {
                continue;
            }
        }
        let modified = is_modified(domains, def);
        let is_sticky = filter.sticky_ids.is_some_and(|set| set.contains(def.id));
        if filter.modified_only && !modified && !is_sticky {
            continue;
        }
        // 法则 1（依赖隐藏优先）：非搜索态下条件未满足的 Hide 型子项直接隐藏且不计入「展开更多」计数
        let dep_eval = evaluate_dependency(domains, def);
        if !is_global_search && !filter.modified_only && dep_eval == DependencyEval::Hidden {
            continue;
        }
        if is_global_search {
            let matched = if let Some(ref hays) = cached_hays {
                let hay = &hays[schema_idx];
                tokens.iter().all(|t| hay.contains(t))
            } else {
                let hay = build_setting_search_haystack(i18n, def);
                tokens.iter().all(|t| hay.contains(t))
            };
            if !matched {
                continue;
            }
        }

        // 法则 2（父启子随 · 同簇共进退）：当父项处于显式激活/非默认分支且已满足条件时，
        // 其 Hide 型条件子项自动随父项直出，用户刚切换父选项立即就能调对应子参数，无需翻找「展开更多」
        let promoted_by_parent = !is_global_search
            && def.level > max_direct
            && dep_eval == DependencyEval::Met
            && def.depends_on.is_some_and(|dep| {
                if dep.on_unmet != DepUnmetBehavior::Hide {
                    return false;
                }
                if !dep.parent_id.is_empty()
                    && let Some(parent) = find_setting_by_id(dep.parent_id) {
                        return parent.level <= max_direct
                            && (is_modified(domains, parent)
                                || matches!(dep.condition, DepCondition::Equals(_) | DepCondition::OneOf(_)));
                    }
                !dep.domain.is_empty()
            });

        // 静态级别折叠候选判定（独立于用户临时的 modified / sticky 状态，防止 3 <-> 2 临界翻跳抽风）
        let is_static_deferred = !is_global_search
            && !filter.modified_only
            && def.level > max_direct
            && !promoted_by_parent;

        // 法则 3（非默认高级项自动浮现 + 会话级原地保活）：
        // - 用户主动修改过的高级设置自动直出并带「已修改」徽标，杜绝黑箱生效；
        // - 当前停留页内交互过的高级设置原地保活，改回默认时绝不从鼠标下瞬间蒸发导致行上跳。
        let is_primary = is_global_search
            || filter.modified_only
            || def.level <= max_direct
            || modified
            || is_sticky
            || promoted_by_parent;
        candidates.push((def, is_primary, is_static_deferred));
    }

    // 法则 4（稳定最小折叠收益护栏）：基于静态级别折叠候选数（排除临时 modified / sticky 抖动），
    // 非搜索/非仅看已改态下，若当前页/Tab 静态待藏项仅 1~2 项或静态直显主项数为 0，直接提升直显；
    // 若静态待藏项 >= 3，则即使修改其中 1 项也不会引发其余项在 3 <-> 2 阈值间整批抽风翻跳。
    let static_deferred_count = candidates.iter().filter(|(_, _, sd)| *sd).count();
    let actual_deferred_count = candidates.iter().filter(|(_, p, _)| !*p).count();
    let static_primary_count = candidates.len().saturating_sub(static_deferred_count);
    let bypass_folding = !is_global_search
        && !filter.modified_only
        && actual_deferred_count > 0
        && (static_deferred_count <= 2 || static_primary_count == 0);

    let mut primary_items = Vec::new();
    let mut advanced_items = Vec::new();
    let mut ordered_visible_items = Vec::new();
    let mut hidden_advanced_count = 0usize;

    for (def, is_primary, _is_static_deferred) in candidates {
        if is_primary || bypass_folding {
            primary_items.push(def);
            ordered_visible_items.push(def);
        } else {
            hidden_advanced_count += 1;
            if filter.page_advanced_expanded {
                advanced_items.push(def);
                ordered_visible_items.push(def);
            }
        }
    }

    QueryOutcome {
        primary_items,
        advanced_items,
        ordered_visible_items,
        hidden_advanced_count,
    }
}


#[cfg(test)]
mod close_tab_policy_tests {
    use super::*;

    #[test]
    fn gesture_close_tab_fallback_policy_schema_contract_search_and_i18n() {
        let def = find_setting_by_id("gst-close-tab-policy")
            .expect("gst-close-tab-policy must exist in SETTINGS_SCHEMA");
        assert_eq!(def.page_id, "gesture");
        assert_eq!(def.tab_id, "algorithm");
        assert_eq!(def.level, SettingLevel::Essential);
        assert_eq!(def.kind, ControlKind::Choice);
        assert_eq!(def.domain, "gesture");
        assert_eq!(def.field_path, "closeTabFallbackPolicy");
        assert_eq!(def.rpc_method, "gesture.updateSettings");
        assert_eq!(default_value(def), json!("passthrough"));
        assert_eq!(def.label_key, "gesture.closeTabFallbackPolicy");
        assert_eq!(def.desc_key, "gesture.closeTabFallbackPolicyDesc");

        let vals: Vec<&str> = def.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["passthrough", "smart_close"]);

        let (method, payload) = build_domain_update_rpc(def, json!("smart_close")).unwrap();
        assert_eq!(
            (method.as_str(), payload),
            ("gesture.updateSettings", json!({ "closeTabFallbackPolicy": "smart_close" }))
        );

        let domains = HashMap::new();
        let zh_i18n = SettingsI18n::from_tag("zh-CN");
        for query in ["关闭标签页", "智能关闭", "closeTabFallbackPolicy", "smart_close", "Ctrl+W"] {
            let res = query_settings(
                &domains,
                &zh_i18n,
                &QueryFilter {
                    search_query: query,
                    ..Default::default()
                },
            );
            assert!(
                res.ordered_visible_items.iter().any(|d| d.id == "gst-close-tab-policy"),
                "query '{query}' must hit gst-close-tab-policy"
            );
        }

        for lang in ["zh", "zh-TW", "en", "ja", "ko", "de", "fr", "ar", "ru"] {
            let i18n = SettingsI18n::from_tag(lang);
            let lbl = i18n.t_or_bilingual(def.label_key, def.fallback_zh, def.fallback_en);
            let desc = i18n.t_or_bilingual(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en);
            assert!(!lbl.is_empty(), "empty label for {lang}");
            assert!(!desc.is_empty(), "empty desc for {lang}");
            for opt in def.choices {
                let olbl = i18n.t_or_bilingual(opt.label_key, opt.fallback_zh, opt.fallback_en);
                assert!(!olbl.is_empty(), "empty choice {} for {lang}", opt.value);
            }
            if lang != "zh" && lang != "zh-TW" {
                assert_ne!(lbl, def.fallback_zh, "non-Chinese locale {lang} fell back to zh");
            }
        }
    }

    #[test]
    fn beauty_shell_four_styles_and_snap_trigger_always_contract() {
        let style_def = find_setting_by_id("cap-beauty-style").expect("cap-beauty-style exists");
        let style_vals: Vec<&str> = style_def.choices.iter().map(|c| c.value).collect();
        assert_eq!(
            style_vals,
            vec!["canvas", "macos_window", "minimal_frame", "torn_edge"]
        );

        let torn_def =
            find_setting_by_id("cap-beauty-torn-edges").expect("cap-beauty-torn-edges exists");
        assert_eq!(default_value(torn_def), json!(2));
        let (rpc, payload) = build_domain_update_rpc(torn_def, json!("15")).unwrap();
        assert_eq!(rpc, "capture.updateSettings");
        assert_eq!(payload, json!({ "beautyShellTornEdges": 15 }));

        let min_border =
            find_setting_by_id("cap-beauty-min-border").expect("cap-beauty-min-border exists");
        let min_shadow =
            find_setting_by_id("cap-beauty-min-shadow").expect("cap-beauty-min-shadow exists");
        let theme_def = find_setting_by_id("cap-beauty-theme").expect("cap-beauty-theme exists");
        let mac_def =
            find_setting_by_id("cap-beauty-mactheme").expect("cap-beauty-mactheme exists");

        // 条件显隐验证：按 4 档形态精确展示专属子设置
        let mut domains = HashMap::new();
        domains.insert(
            "capture".into(),
            json!({ "beautyShellEnabled": false, "beautyShellStyle": "minimal_frame" }),
        );
        assert_eq!(evaluate_dependency(&domains, min_border), DependencyEval::Hidden);

        domains.insert(
            "capture".into(),
            json!({ "beautyShellEnabled": true, "beautyShellStyle": "canvas" }),
        );
        assert_eq!(evaluate_dependency(&domains, theme_def), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, mac_def), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, min_border), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, torn_def), DependencyEval::Hidden);

        domains.insert(
            "capture".into(),
            json!({ "beautyShellEnabled": true, "beautyShellStyle": "minimal_frame", "beautyShellMinimalShadow": false }),
        );
        assert_eq!(evaluate_dependency(&domains, min_border), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, min_shadow), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, theme_def), DependencyEval::Hidden);
        // 防双关隐形保护：柔影为关时关闭边框自动开启柔影
        let (rpc2, payload2) =
            build_domain_update_rpc_with_context(&domains, min_border, json!(false)).unwrap();
        assert_eq!(rpc2, "capture.updateSettings");
        assert_eq!(
            payload2,
            json!({ "beautyShellMinimalBorder": false, "beautyShellMinimalShadow": true })
        );

        domains.insert(
            "capture".into(),
            json!({ "beautyShellEnabled": true, "beautyShellStyle": "torn_edge" }),
        );
        assert_eq!(evaluate_dependency(&domains, torn_def), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, min_border), DependencyEval::Hidden);

        // SnapZones 4 档触发模式含 always
        let snap_def = find_setting_by_id("wm-snap-trig").expect("wm-snap-trig exists");
        let snap_vals: Vec<&str> = snap_def.choices.iter().map(|c| c.value).collect();
        assert_eq!(snap_vals, vec!["shift", "right_click", "edge", "always"]);

        // 多语言字典全覆盖校验
        for lang in ["zh", "zh-TW", "en", "ja", "ko", "de", "fr", "ar", "ru"] {
            let i18n = SettingsI18n::from_tag(lang);
            for opt in style_def.choices {
                let text = i18n.t_or_bilingual(opt.label_key, opt.fallback_zh, opt.fallback_en);
                assert!(!text.is_empty());
            }
            for opt in torn_def.choices {
                let text = i18n.t_or_bilingual(opt.label_key, opt.fallback_zh, opt.fallback_en);
                assert!(!text.is_empty());
            }
        }
    }

    #[test]
    fn recording_copy_to_clipboard_schema_contract_and_i18n() {
        let def = find_setting_by_id("rec-copy-clip")
            .expect("rec-copy-clip must exist in SETTINGS_SCHEMA");
        assert_eq!(def.page_id, "capture");
        assert_eq!(def.tab_id, "recording");
        assert_eq!(def.level, SettingLevel::Essential);
        assert_eq!(def.kind, ControlKind::Toggle);
        assert_eq!(def.domain, "recording");
        assert_eq!(def.field_path, "copyToClipboard");
        assert_eq!(def.rpc_method, "recording.updateSettings");
        assert_eq!(default_value(def), json!(false));
        assert_eq!(def.label_key, "recording.copyToClipboard");
        assert_eq!(def.desc_key, "recording.copyToClipboardDesc");

        let (method, payload) = build_domain_update_rpc(def, json!(true)).unwrap();
        assert_eq!(
            (method.as_str(), payload),
            ("recording.updateSettings", json!({ "copyToClipboard": true }))
        );

        for lang in ["zh", "zh-TW", "en", "ja", "ko", "de", "fr", "ar", "ru"] {
            let i18n = SettingsI18n::from_tag(lang);
            let lbl = i18n.t_or_bilingual(def.label_key, def.fallback_zh, def.fallback_en);
            let desc = i18n.t_or_bilingual(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en);
            assert!(!lbl.is_empty(), "empty label for {lang}");
            assert!(!desc.is_empty(), "empty desc for {lang}");
            if lang != "zh" && lang != "zh-TW" {
                assert_ne!(lbl, def.fallback_zh, "non-Chinese locale {lang} fell back to zh");
            }
        }
    }

    #[test]
    fn query_settings_cached_locale_haystacks_match_uncached_and_respect_custom_overrides() {
        let domains = HashMap::new();
        let zh = SettingsI18n::from_tag("zh-CN");
        let f = QueryFilter { search_query: "快捷键", ..Default::default() };
        let ids1: Vec<&str> = query_settings(&domains, &zh, &f).ordered_visible_items.iter().map(|d| d.id).collect();
        let ids2: Vec<&str> = query_settings(&domains, &zh, &f).ordered_visible_items.iter().map(|d| d.id).collect();
        assert!(!ids1.is_empty() && ids1 == ids2);
        let mut ov = HashMap::new();
        ov.insert("recording.copyToClipboard".into(), "CustomMagicOverrideToken999".into());
        let custom_i18n = SettingsI18n::with_overrides("en", None, ov);
        let r_custom = query_settings(&domains, &custom_i18n, &QueryFilter { search_query: "custommagicoverridetoken999", ..Default::default() });
        assert!(r_custom.ordered_visible_items.iter().any(|d| d.id == "rec-copy-clip"));
    }
}
