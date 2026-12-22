// ─────────────────────────────────────────────────────────────────────────────
// micro_guide.rs — 全仓通用上下文微引导底座 (SSOT)
//
// 职责：
//   1. 与 C++ `MicroGuideState.h` 共享同一配置键 `/onboarding/microGuides` 与 JSON Schema：
//      `{ "<tipId>": { "dismissed": bool, "useCount": u32, "graduated": bool } }`；
//   2. 提供零依赖纯逻辑状态机（dismiss 永不再弹 / 使用达到阈值自动静默毕业 / 一键全量重置）；
//   3. 提供统一微晶玻璃内嵌引导条 UI 原语：100% 矢量 Lucide SVG、0 Emoji、字号 >= TYPE_CAPTION、
//      字重 >= MEDIUM、深浅双主题与 RTL `h_dir` 适配、零阻断不抢输入框焦点。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ElementId, FontWeight, InteractiveElement as _, MouseButton,
    ParentElement as _, SharedString, Stateful, Styled as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::GpuiPalette;
use crate::typography::{fpx, scale_dim, spx, TYPE_CAPTION};
use crate::ui_primitives::{BTN_H_COMPACT, R_CARD, R_CONTROL};

/// 与 C++ `MicroGuideState.h` 共享的单一事实源配置键
pub const MICRO_GUIDES_CONFIG_KEY: &str = "/onboarding/microGuides";
/// 默认自然使用毕业次数（正常打开使用 3 次后自动静默毕业）
pub const DEFAULT_MICRO_GUIDE_GRADUATE_USES: u32 = 3;
/// 首批标杆场景 ID：搜索首页启动态偏好微引导
pub const TIP_SEARCH_HOME_MODE: &str = "search_home_mode";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MicroGuideEntry {
    pub dismissed: bool,
    pub use_count: u32,
    pub graduated: bool,
}

impl MicroGuideEntry {
    pub fn from_json(v: &Value) -> Self {
        Self {
            dismissed: v.get("dismissed").and_then(Value::as_bool).unwrap_or(false),
            use_count: v
                .get("useCount")
                .and_then(Value::as_u64)
                .map(|n| n.min(u32::MAX as u64) as u32)
                .unwrap_or(0),
            graduated: v.get("graduated").and_then(Value::as_bool).unwrap_or(false),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "dismissed": self.dismissed,
            "useCount": self.use_count,
            "graduated": self.graduated,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MicroGuideStore {
    pub entries: HashMap<String, MicroGuideEntry>,
}

impl MicroGuideStore {
    /// 解析 `config.get("/onboarding/microGuides")` 返回载荷（兼容 `{ "value": { ... } }` 与直接对象）
    pub fn from_config_value(val: &Value) -> Self {
        let obj_opt = val
            .get("value")
            .and_then(Value::as_object)
            .or_else(|| val.as_object());
        let mut entries = HashMap::new();
        if let Some(map) = obj_opt {
            for (k, v) in map {
                if k == "success" || k == "key" || k == "error" || !v.is_object() {
                    continue;
                }
                entries.insert(k.clone(), MicroGuideEntry::from_json(v));
            }
        }
        Self { entries }
    }

    /// 序列化为与 C++ `MicroGuideState.h` 100% 同构的 JSON 对象
    pub fn to_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        let mut keys: Vec<&String> = self.entries.keys().collect();
        keys.sort();
        for k in keys {
            if let Some(entry) = self.entries.get(k) {
                map.insert(k.clone(), entry.to_json());
            }
        }
        Value::Object(map)
    }

    /// 该微引导当前是否应该展示（未被主动关闭且尚未自然毕业）
    pub fn should_show(&self, tip_id: &str) -> bool {
        self.entries
            .get(tip_id)
            .map(|e| !e.dismissed && !e.graduated)
            .unwrap_or(true)
    }

    /// 标记指定微引导为「知道了」永不再弹，返回状态是否变化
    pub fn mark_dismissed(&mut self, tip_id: &str) -> bool {
        let entry = self.entries.entry(tip_id.to_string()).or_default();
        if entry.dismissed {
            return false;
        }
        entry.dismissed = true;
        true
    }

    /// 记录一次自然使用；达到 `graduate_after` 次后自动置 `graduated = true`，返回状态是否变化
    pub fn record_use(&mut self, tip_id: &str, graduate_after: u32) -> bool {
        let entry = self.entries.entry(tip_id.to_string()).or_default();
        if entry.dismissed || entry.graduated {
            return false;
        }
        entry.use_count = entry.use_count.saturating_add(1);
        if graduate_after > 0 && entry.use_count >= graduate_after {
            entry.graduated = true;
        }
        true
    }

    /// 重置全部微引导状态
    #[allow(dead_code)]
    pub fn reset_all(&mut self) {
        self.entries.clear();
    }
}

/// 异步从后端 `config.get` 拉取 `/onboarding/microGuides`
pub fn fetch_micro_guides<F>(window_name: &'static str, on_loaded: F)
where
    F: FnOnce(MicroGuideStore) + Send + 'static,
{
    if !is_ipc_connected() {
        on_loaded(MicroGuideStore::default());
        return;
    }
    let cb = std::sync::Mutex::new(Some(on_loaded));
    call_rpc(
        window_name,
        "config.get",
        json!({ "key": MICRO_GUIDES_CONFIG_KEY }),
        move |val| {
            let store = MicroGuideStore::from_config_value(&val);
            if let Ok(mut slot) = cb.lock() {
                if let Some(f) = slot.take() {
                    f(store);
                }
            }
        },
    );
}

/// 异步精准写回单个微引导节点 `/onboarding/microGuides/<tipId>`
/// （与 C++ `MicroGuideState::writeRecord` 严格同路径，杜绝跨进程并发覆写其他场景 tip）
pub fn persist_micro_guide_tip(window_name: &'static str, tip_id: &str, store: &MicroGuideStore) {
    if !is_ipc_connected() || tip_id.trim().is_empty() {
        return;
    }
    let entry = store.entries.get(tip_id).cloned().unwrap_or_default();
    call_rpc_fire_and_forget(
        window_name,
        "config.set",
        json!({
            "key": format!("{MICRO_GUIDES_CONFIG_KEY}/{}", tip_id.trim()),
            "value": entry.to_json(),
        }),
    );
}

/// 异步写回整棵 `/onboarding/microGuides` 节点（供后续批量迁移/导入工具复用）
#[allow(dead_code)]
pub fn persist_micro_guides(window_name: &'static str, store: &MicroGuideStore) {
    if !is_ipc_connected() {
        return;
    }
    call_rpc_fire_and_forget(
        window_name,
        "config.set",
        json!({
            "key": MICRO_GUIDES_CONFIG_KEY,
            "value": store.to_json(),
        }),
    );
}

/// 一键清空 `/onboarding/microGuides` 为 `{}`（重置全部首次微引导）
pub fn reset_all_micro_guides(window_name: &'static str) {
    if !is_ipc_connected() {
        return;
    }
    call_rpc_fire_and_forget(
        window_name,
        "config.set",
        json!({
            "key": MICRO_GUIDES_CONFIG_KEY,
            "value": json!({}),
        }),
    );
}

/// 通用微引导交互选项芯片（不抢输入框焦点、遵循字号 >= TYPE_CAPTION 与字重 >= MEDIUM）
pub fn micro_guide_choice_button(
    id: impl Into<ElementId>,
    label: SharedString,
    active: bool,
    pal: GpuiPalette,
) -> Stateful<gpui_kit::Div> {
    h_dir()
        .id(id)
        .h(spx(BTN_H_COMPACT))
        .px(spx(9.5))
        .rounded(spx(R_CONTROL))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active { pal.accent } else { pal.surface_bg })
        .border_1()
        .border_color(if active { pal.accent } else { pal.border_subtle })
        .when(!active, |el| el.hover(move |s| s.bg(pal.wash_strong).border_color(pal.accent_border)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .whitespace_nowrap()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if active { pal.on_accent } else { pal.text_primary })
                .child(label),
        )
}

/// 通用微引导右侧极简「知道了」按钮（不抢输入框焦点）
pub fn micro_guide_dismiss_button(
    id: impl Into<ElementId>,
    pal: GpuiPalette,
) -> Stateful<gpui_kit::Div> {
    h_dir()
        .id(id)
        .h(spx(BTN_H_COMPACT))
        .px(spx(8.5))
        .rounded(spx(R_CONTROL))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(gpui_kit::transparent_black())
        .hover(move |s| s.bg(pal.wash))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .whitespace_nowrap()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .child(i18n::tr_zh("知道了")),
        )
}

/// 通用微晶玻璃内嵌微引导条（零阻断、不抢焦点、纯矢量图标、深浅双主题与 RTL 自适应）
pub fn render_micro_guide_bar(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    title: SharedString,
    actions: Vec<AnyElement>,
    dismiss_btn: AnyElement,
    pal: GpuiPalette,
) -> Stateful<gpui_kit::Div> {
    h_dir()
        .id(id)
        .w_full()
        .min_w_0()
        .px(spx(11.0))
        .py(spx(7.5))
        .rounded(spx(R_CARD))
        .bg(pal.accent_soft)
        .border_1()
        .border_color(pal.accent_border)
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(spx(8.0))
        .child(
            h_dir()
                .min_w_0()
                .items_center()
                .flex_wrap()
                .gap(spx(8.0))
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .gap(spx(6.5))
                        .child(
                            div()
                                .size(spx(22.0))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.accent_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    lucide_svg(icon_name, scale_dim(12.5))
                                        .text_color(pal.accent_text),
                                ),
                        )
                        .child(
                            div()
                                .text_start_dir()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title),
                        ),
                )
                .child(
                    h_dir()
                        .items_center()
                        .flex_wrap()
                        .gap(spx(5.5))
                        .children(actions),
                ),
        )
        .child(div().flex_shrink_0().child(dismiss_btn))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micro_guide_store_parses_persists_dismisses_and_graduates_at_three_uses() {
        let mut store = MicroGuideStore::from_config_value(&json!({
            "success": true,
            "value": {
                "other_tip": { "dismissed": true, "useCount": 1, "graduated": false }
            }
        }));
        assert!(!store.should_show("other_tip"));
        assert!(store.should_show(TIP_SEARCH_HOME_MODE));

        // 第 1、2 次打开使用：保持未毕业
        assert!(store.record_use(TIP_SEARCH_HOME_MODE, DEFAULT_MICRO_GUIDE_GRADUATE_USES));
        assert!(store.should_show(TIP_SEARCH_HOME_MODE));
        assert!(store.record_use(TIP_SEARCH_HOME_MODE, DEFAULT_MICRO_GUIDE_GRADUATE_USES));
        assert!(store.should_show(TIP_SEARCH_HOME_MODE));

        // 第 3 次使用：静默毕业，后续不再展示
        assert!(store.record_use(TIP_SEARCH_HOME_MODE, DEFAULT_MICRO_GUIDE_GRADUATE_USES));
        assert!(!store.should_show(TIP_SEARCH_HOME_MODE));
        let serialized = store.to_json();
        assert_eq!(serialized[TIP_SEARCH_HOME_MODE]["useCount"], json!(3));
        assert_eq!(serialized[TIP_SEARCH_HOME_MODE]["graduated"], json!(true));
        assert_eq!(serialized[TIP_SEARCH_HOME_MODE]["dismissed"], json!(false));

        // 显式「知道了」关闭：立即永不再弹
        assert!(store.mark_dismissed("new_tip"));
        assert!(!store.should_show("new_tip"));
        assert!(!store.record_use("new_tip", DEFAULT_MICRO_GUIDE_GRADUATE_USES));

        // 重置全部首次微引导：全部恢复可见
        store.reset_all();
        assert!(store.should_show(TIP_SEARCH_HOME_MODE));
        assert!(store.should_show("other_tip"));
        assert_eq!(store.to_json(), json!({}));
    }
}
