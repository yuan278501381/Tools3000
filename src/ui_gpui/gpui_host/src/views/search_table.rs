// ─────────────────────────────────────────────────────────────────────────────
// search_table.rs — Tools3000 Everything 旗舰级高密度多列表格引擎
//
// 核心能力（高内聚、零硬编码、0 Emoji）：
//   1. 8 列单一事实源 (SearchColumn)：默认 4 列 (名称 / 路径 / 大小 / 修改日期)
//      + 4 可选列 (创建日期 / 扩展名 / 类型 / 匹配摘要)，Name 必选防全空；
//   2. 弹性自适应列宽引擎 + 手动 8px 拖拽手柄 + 双击分割线按内容 Auto-Fit
//      + `%LOCALAPPDATA%\Tools3000\search_columns.json` 容错持久化；
//   3. 右键表头 & 表头右端极克制图标按钮唤起不透明 `.occlude()` 列选择浮卡；
//   4. 7 列全字段升降序排序（保留 topHitPinned 置顶保护与清晰中文类型分类）；
//   5. 高密度单行斑马纹 + 选中态主色微高亮与 3px 左指示条 + 全文 1 行摘要保底。
// ─────────────────────────────────────────────────────────────────────────────

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, point, px, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use serde::{Deserialize, Serialize};

use crate::assets_icons::lucide_svg;
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{flat_divider, floating_shadows, R_CHIP, R_CONTROL, R_OVERLAY};

use super::{render_highlighted_text, visual_for_category, SearchAppView, SearchHit};

/// 表头固定高度（紧凑干练，对标 Everything / Windows 11 资源管理器）
pub const TABLE_HEADER_HEIGHT: f32 = 30.0;
/// 表头最右侧列设置小按钮槽位宽（同时兼作表体纵滚条呼吸留白区，防止数值被滚动条遮挡）
pub const COLUMN_SETTINGS_BTN_W: f32 = 28.0;
/// 未开启 `Snippet` 列时，全文命中行下方附带 1 行正文摘要的额外行高
pub const INLINE_SNIPPET_EXTRA_H: f32 = 20.0;

const COLUMNS_CONFIG_SCHEMA_VERSION: u32 = 1;
const COLUMNS_CONFIG_FILE_NAME: &str = "search_columns.json";

/// 按列表密度设置返回单行基准高度（高密度 Everything 旗舰尺度）
pub fn row_height_for_density(density: &str) -> f32 {
    match density {
        "compact" => 25.0,
        "comfortable" => 34.0,
        _ => 29.0,
    }
}

/// 搜索表格全部 8 列枚举（单一事实源）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchColumn {
    Name,
    Path,
    Size,
    DateModified,
    DateCreated,
    Extension,
    Type,
    Snippet,
}

/// 单列完整元信息契约
#[derive(Debug, Clone, Copy)]
pub struct ColumnSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub default_visible: bool,
    pub required: bool,
    pub default_width: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub autofit_max_width: f32,
    pub flex_weight: f32,
    pub align_right: bool,
    pub sortable: bool,
    pub default_sort_asc: bool,
    pub sort_field: Option<&'static str>,
}

/// 全部 8 列标准顺序
pub const ALL_COLUMNS: &[SearchColumn] = &[
    SearchColumn::Name,
    SearchColumn::Path,
    SearchColumn::Size,
    SearchColumn::DateModified,
    SearchColumn::DateCreated,
    SearchColumn::Extension,
    SearchColumn::Type,
    SearchColumn::Snippet,
];

/// 默认显示 4 列（与 Everything 100% 一致）
#[cfg(test)]
pub const DEFAULT_VISIBLE_COLUMNS: &[SearchColumn] = &[
    SearchColumn::Name,
    SearchColumn::Path,
    SearchColumn::Size,
    SearchColumn::DateModified,
];

impl SearchColumn {
    pub const fn spec(self) -> ColumnSpec {
        match self {
            Self::Name => ColumnSpec {
                id: "name",
                label_zh: "名称",
                default_visible: true,
                required: true,
                default_width: 260.0,
                min_width: 120.0,
                max_width: 960.0,
                autofit_max_width: 520.0,
                flex_weight: 1.0,
                align_right: false,
                sortable: true,
                default_sort_asc: true,
                sort_field: Some("name"),
            },
            Self::Path => ColumnSpec {
                id: "path",
                label_zh: "路径",
                default_visible: true,
                required: false,
                default_width: 340.0,
                min_width: 120.0,
                max_width: 1280.0,
                autofit_max_width: 620.0,
                flex_weight: 1.4,
                align_right: false,
                sortable: true,
                default_sort_asc: true,
                sort_field: Some("path"),
            },
            Self::Size => ColumnSpec {
                id: "size",
                label_zh: "大小",
                default_visible: true,
                required: false,
                default_width: 92.0,
                min_width: 68.0,
                max_width: 220.0,
                autofit_max_width: 160.0,
                flex_weight: 0.0,
                align_right: true,
                sortable: true,
                default_sort_asc: false,
                sort_field: Some("size"),
            },
            Self::DateModified => ColumnSpec {
                id: "modified",
                label_zh: "修改日期",
                default_visible: true,
                required: false,
                default_width: 146.0,
                min_width: 126.0,
                max_width: 260.0,
                autofit_max_width: 200.0,
                flex_weight: 0.0,
                align_right: true,
                sortable: true,
                default_sort_asc: false,
                sort_field: Some("modified"),
            },
            Self::DateCreated => ColumnSpec {
                id: "created",
                label_zh: "创建日期",
                default_visible: false,
                required: false,
                default_width: 146.0,
                min_width: 126.0,
                max_width: 260.0,
                autofit_max_width: 200.0,
                flex_weight: 0.0,
                align_right: true,
                sortable: true,
                default_sort_asc: false,
                sort_field: Some("created"),
            },
            Self::Extension => ColumnSpec {
                id: "ext",
                label_zh: "扩展名",
                default_visible: false,
                required: false,
                default_width: 78.0,
                min_width: 64.0,
                max_width: 180.0,
                autofit_max_width: 140.0,
                flex_weight: 0.0,
                align_right: false,
                sortable: true,
                default_sort_asc: true,
                sort_field: Some("ext"),
            },
            Self::Type => ColumnSpec {
                id: "type",
                label_zh: "类型",
                default_visible: false,
                required: false,
                default_width: 104.0,
                min_width: 76.0,
                max_width: 240.0,
                autofit_max_width: 180.0,
                flex_weight: 0.0,
                align_right: false,
                sortable: true,
                default_sort_asc: true,
                sort_field: Some("type"),
            },
            Self::Snippet => ColumnSpec {
                id: "snippet",
                label_zh: "匹配摘要",
                default_visible: false,
                required: false,
                default_width: 260.0,
                min_width: 140.0,
                max_width: 900.0,
                autofit_max_width: 520.0,
                flex_weight: 1.2,
                align_right: false,
                sortable: false,
                default_sort_asc: true,
                sort_field: None,
            },
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "name" => Some(Self::Name),
            "path" => Some(Self::Path),
            "size" => Some(Self::Size),
            "modified" | "datemodified" | "date_modified" => Some(Self::DateModified),
            "created" | "datecreated" | "date_created" => Some(Self::DateCreated),
            "ext" | "extension" => Some(Self::Extension),
            "type" => Some(Self::Type),
            "snippet" => Some(Self::Snippet),
            _ => None,
        }
    }

    #[inline]
    pub const fn id(self) -> &'static str {
        self.spec().id
    }

    #[inline]
    pub const fn label_zh(self) -> &'static str {
        self.spec().label_zh
    }

    #[inline]
    pub fn clamp_width(self, raw: f32) -> f32 {
        let sp = self.spec();
        if !raw.is_finite() {
            return sp.default_width;
        }
        raw.clamp(sp.min_width, sp.max_width)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 列配置持久化模型 (`%LOCALAPPDATA%\Tools3000\search_columns.json`)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedColumnsPayload {
    #[serde(default = "default_schema_version")]
    version: u32,
    #[serde(default)]
    visible: Vec<String>,
    #[serde(default)]
    widths: HashMap<String, f32>,
    #[serde(default = "default_auto_fit")]
    auto_fit: bool,
}

fn default_schema_version() -> u32 {
    COLUMNS_CONFIG_SCHEMA_VERSION
}

fn default_auto_fit() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchColumnsConfig {
    pub visible: Vec<SearchColumn>,
    pub widths: HashMap<SearchColumn, f32>,
    pub auto_fit: bool,
}

impl Default for SearchColumnsConfig {
    fn default() -> Self {
        let mut widths = HashMap::with_capacity(ALL_COLUMNS.len());
        let mut visible = Vec::with_capacity(4);
        for &col in ALL_COLUMNS {
            let sp = col.spec();
            widths.insert(col, sp.default_width);
            if sp.default_visible {
                visible.push(col);
            }
        }
        Self {
            visible,
            widths,
            auto_fit: true,
        }
    }
}

impl SearchColumnsConfig {
    pub fn is_visible(&self, col: SearchColumn) -> bool {
        self.visible.contains(&col)
    }

    pub fn width_for(&self, col: SearchColumn) -> f32 {
        self.widths
            .get(&col)
            .copied()
            .map(|w| col.clamp_width(w))
            .unwrap_or_else(|| col.spec().default_width)
    }

    pub fn set_width(&mut self, col: SearchColumn, width: f32) {
        self.widths.insert(col, col.clamp_width(width));
    }

    /// 切换指定列显示状态；核心必选列 (`Name`) 禁止取消勾选
    pub fn toggle_column(&mut self, col: SearchColumn) -> bool {
        if col.spec().required {
            return false;
        }
        if let Some(pos) = self.visible.iter().position(|&c| c == col) {
            self.visible.remove(pos);
        } else {
            self.visible.push(col);
            self.sort_visible_by_canonical_order();
        }
        self.ensure_invariants();
        true
    }

    /// 按标准列顺序整理已勾选列，保持视觉一致（Name -> Path -> Size -> DateModified -> ...）
    fn sort_visible_by_canonical_order(&mut self) {
        let order_idx = |c: SearchColumn| -> usize {
            ALL_COLUMNS
                .iter()
                .position(|&x| x == c)
                .unwrap_or(usize::MAX)
        };
        self.visible.sort_by_key(|&c| order_idx(c));
    }

    fn ensure_invariants(&mut self) {
        let mut seen = HashSet::new();
        self.visible.retain(|c| seen.insert(*c));
        if !self.visible.contains(&SearchColumn::Name) {
            self.visible.insert(0, SearchColumn::Name);
        }
        for &col in ALL_COLUMNS {
            let clamped = self.width_for(col);
            self.widths.insert(col, clamped);
        }
    }

    pub fn reset_to_default(&mut self) {
        *self = Self::default();
    }

    pub fn from_json_str(raw: &str) -> Self {
        let Ok(payload) = serde_json::from_str::<PersistedColumnsPayload>(raw) else {
            return Self::default();
        };
        let mut cfg = Self::default();
        let parsed_visible: Vec<SearchColumn> = payload
            .visible
            .iter()
            .filter_map(|id| SearchColumn::from_id(id))
            .collect();
        if !parsed_visible.is_empty() {
            cfg.visible = parsed_visible;
        }
        for (id, w) in payload.widths {
            if let Some(col) = SearchColumn::from_id(&id) {
                cfg.widths.insert(col, col.clamp_width(w));
            }
        }
        cfg.auto_fit = payload.auto_fit;
        cfg.ensure_invariants();
        cfg
    }

    pub fn to_json_string(&self) -> String {
        let mut widths = HashMap::with_capacity(ALL_COLUMNS.len());
        for &col in ALL_COLUMNS {
            widths.insert(col.id().to_string(), (self.width_for(col) * 10.0).round() / 10.0);
        }
        let payload = PersistedColumnsPayload {
            version: COLUMNS_CONFIG_SCHEMA_VERSION,
            visible: self.visible.iter().map(|c| c.id().to_string()).collect(),
            widths,
            auto_fit: self.auto_fit,
        };
        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn default_storage_path() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(
            PathBuf::from(base)
                .join("Tools3000")
                .join(COLUMNS_CONFIG_FILE_NAME),
        )
    }

    pub fn load_from_default_path() -> Self {
        let Some(path) = Self::default_storage_path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(raw) => Self::from_json_str(&raw),
            Err(_) => Self::default(),
        }
    }

    pub fn save_to_default_path(&self) {
        let Some(path) = Self::default_storage_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let json = self.to_json_string();
        let _ = std::fs::write(&path, json.as_bytes());
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 自适应列宽计算与内容自动拟合 (Auto-Fit)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedColumnLayout {
    pub columns: Vec<(SearchColumn, f32)>,
    pub table_total_width: f32,
    pub overflows_x: bool,
}

/// 根据当前容器可用宽度计算每列最终像素宽度：
/// - `auto_fit == true` 或 视口比所有可见列基础宽之和更宽：按弹性权重摊分多余/不足空间，
///   保障表格 100% 铺满视口、右侧零白边，且绝不压破任何列 `min_width`；
/// - 用户手动拉宽列 (`auto_fit == false` 且总宽 > 可用宽)：尊重用户手调宽度并开启横向滚动。
pub fn compute_resolved_column_widths(
    config: &SearchColumnsConfig,
    available_table_w: f32,
) -> ResolvedColumnLayout {
    let visible: Vec<SearchColumn> = if config.visible.is_empty() {
        vec![SearchColumn::Name]
    } else {
        config.visible.clone()
    };

    let budget = (available_table_w - COLUMN_SETTINGS_BTN_W).max(200.0);
    let mut widths: Vec<f32> = visible.iter().map(|&c| config.width_for(c)).collect();
    let sum_base: f32 = widths.iter().sum();

    if sum_base < budget - 0.5 {
        // 视口有盈余：无论 auto_fit 真假，均按弹性权重摊分盈余以消灭右侧白边
        let extra = budget - sum_base;
        let flex_sum: f32 = visible.iter().map(|c| c.spec().flex_weight).sum();
        if flex_sum > 0.0 {
            for (idx, &col) in visible.iter().enumerate() {
                let weight = col.spec().flex_weight;
                if weight > 0.0 {
                    widths[idx] += extra * (weight / flex_sum);
                }
            }
        } else if let Some(first) = widths.first_mut() {
            *first += extra;
        }
    } else if config.auto_fit && sum_base > budget + 0.5 {
        // 自动适配态下视口较窄：优先回收弹性列余量（守住 min_width），再温和收敛固定列至 min_width
        let mut remaining_deficit = sum_base - budget;

        // 第 1 轮：按弹性权重在可收缩弹性列间回收
        for _ in 0..4 {
            if remaining_deficit <= 0.5 {
                break;
            }
            let shrinkable_weight: f32 = visible
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    c.spec().flex_weight > 0.0 && widths[*i] > c.spec().min_width + 0.5
                })
                .map(|(_, c)| c.spec().flex_weight)
                .sum();
            if shrinkable_weight <= 0.0 {
                break;
            }
            let mut absorbed = 0.0f32;
            for (i, &col) in visible.iter().enumerate() {
                let sp = col.spec();
                if sp.flex_weight > 0.0 && widths[i] > sp.min_width + 0.5 {
                    let share = remaining_deficit * (sp.flex_weight / shrinkable_weight);
                    let max_take = (widths[i] - sp.min_width).max(0.0);
                    let take = share.min(max_take);
                    widths[i] -= take;
                    absorbed += take;
                }
            }
            if absorbed <= 0.01 {
                break;
            }
            remaining_deficit -= absorbed;
        }

        // 第 2 轮：弹性列已触底但仍超宽时，按各列剩余可缩空间收敛（绝不压破 min_width）
        if remaining_deficit > 0.5 {
            let total_slack: f32 = visible
                .iter()
                .enumerate()
                .map(|(i, c)| (widths[i] - c.spec().min_width).max(0.0))
                .sum();
            if total_slack > 0.5 {
                let ratio = (remaining_deficit / total_slack).min(1.0);
                for (i, &col) in visible.iter().enumerate() {
                    let slack = (widths[i] - col.spec().min_width).max(0.0);
                    widths[i] -= slack * ratio;
                }
            }
        }
    }

    // 取整到 1px 并消除舍入误差，防止最后 1~2px 意外触发横向滚动条
    for (i, &col) in visible.iter().enumerate() {
        widths[i] = widths[i].round().max(col.spec().min_width);
    }
    let mut columns_total: f32 = widths.iter().sum();
    let should_snap_to_budget =
        sum_base < budget - 0.5 || (config.auto_fit && columns_total <= budget + 2.0);
    if should_snap_to_budget && (columns_total - budget.floor()).abs() >= 1.0 {
        let delta = budget.floor() - columns_total;
        // 优先把 1~2px 舍入余数给 Path，其次 Name
        let target_idx = visible
            .iter()
            .position(|&c| c == SearchColumn::Path)
            .or_else(|| visible.iter().position(|&c| c == SearchColumn::Name))
            .unwrap_or(0);
        let min_w = visible[target_idx].spec().min_width;
        let adjusted = (widths[target_idx] + delta).max(min_w);
        columns_total += adjusted - widths[target_idx];
        widths[target_idx] = adjusted;
    }

    let columns: Vec<(SearchColumn, f32)> = visible.into_iter().zip(widths).collect();
    let table_total_width = columns_total + COLUMN_SETTINGS_BTN_W;
    let overflows_x = table_total_width > available_table_w + 1.5;

    ResolvedColumnLayout {
        columns,
        table_total_width,
        overflows_x,
    }
}

/// 估算单段文本在指定字号下的视觉宽度（像素），区分全角汉字与窄/宽 ASCII 字符
pub fn estimate_text_width_px(text: &str, font_size: f32, monospace: bool) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut units = 0.0f32;
    for ch in text.chars() {
        if ch.is_ascii() {
            if monospace {
                units += 0.62;
            } else if matches!(ch, 'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '|' | '\'' | ' ') {
                units += 0.34;
            } else if matches!(ch, 'm' | 'w' | 'M' | 'W' | '@' | '%' | '#') {
                units += 0.78;
            } else if ch.is_ascii_uppercase() {
                units += 0.66;
            } else {
                units += 0.56;
            }
        } else {
            // 中日韩等全角字形
            units += 1.02;
        }
    }
    units * font_size
}

/// 根据当前结果集自动拟合单列最佳像素宽度（双击分割手柄调用）
pub fn estimate_autofit_column_width(col: SearchColumn, hits: &[SearchHit]) -> f32 {
    let sp = col.spec();
    // 表头本身所需最小宽度（文字 + 左右 padding + 排序箭头空间 + 拖拽区）
    let header_w = estimate_text_width_px(sp.label_zh, 12.0, false) + 40.0;
    let mut max_w = header_w;

    for hit in hits.iter().take(200) {
        let cell_w = match col {
            SearchColumn::Name => {
                let mut w = 20.0 + 7.0 + estimate_text_width_px(&hit.name, 12.5, false) + 22.0;
                if matches!(hit.result_type.as_str(), "app" | "command" | "bookmark") {
                    w += 42.0;
                }
                if hit.run_count > 0 {
                    w += 28.0;
                }
                w
            }
            SearchColumn::Path => estimate_text_width_px(&hit.parent_dir, 12.0, false) + 20.0,
            SearchColumn::Size => {
                let s = format_table_size(hit);
                estimate_text_width_px(&s, 12.0, true) + 20.0
            }
            SearchColumn::DateModified => {
                estimate_text_width_px(&hit.modified_label, 12.0, true) + 20.0
            }
            SearchColumn::DateCreated => {
                estimate_text_width_px(&hit.created_label, 12.0, true) + 20.0
            }
            SearchColumn::Extension => {
                let ext = format_table_extension(hit);
                estimate_text_width_px(ext, 11.5, true) + 22.0
            }
            SearchColumn::Type => {
                let t = format_table_type(hit);
                estimate_text_width_px(t, 12.0, false) + 20.0
            }
            SearchColumn::Snippet => {
                if let Some(snip) = hit.snippets.first() {
                    let prefix_w =
                        estimate_text_width_px(&format!("L{}", snip.line_number), 10.5, true) + 14.0;
                    prefix_w + estimate_text_width_px(&snip.line_content, 11.8, false) + 24.0
                } else {
                    0.0
                }
            }
        };
        if cell_w > max_w {
            max_w = cell_w;
        }
    }

    max_w.ceil().clamp(sp.min_width, sp.autofit_max_width)
}

// ─────────────────────────────────────────────────────────────────────────────
// Everything 风格单元格格式化（大小 / 扩展名 / 中文类型）
// ─────────────────────────────────────────────────────────────────────────────

/// 紧凑等宽文件体积格式化（`192 B` / `14 KB` / `1.9 MB` / `2.4 GB`）
pub fn format_bytes_compact(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 表格「大小」列格式化（100% 复刻 Everything 清爽习惯）：
/// - 普通磁盘文件显示紧凑等宽大小（如 `1.9 MB` / `192 B`）；
/// - 文件夹 / 应用 / 书签 / 命令清爽留空。
pub fn format_table_size(hit: &SearchHit) -> String {
    if hit.is_dir || hit.result_type != "file" {
        return String::new();
    }
    format_bytes_compact(hit.size_bytes)
}

/// 表格「扩展名」列格式化（直接使用真实 `hit.ext_label`）
pub fn format_table_extension(hit: &SearchHit) -> &str {
    hit.ext_label.as_str()
}

/// 表格「类型」列格式化（返回清晰精准中文类型标签）
pub fn format_table_type(hit: &SearchHit) -> &'static str {
    match hit.result_type.as_str() {
        "app" => return "应用",
        "bookmark" => return "书签",
        "command" => return "命令",
        _ => {}
    }
    if hit.is_dir {
        return "文件夹";
    }
    let ext = hit
        .name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "doc" | "docx" | "wps" | "wpt" | "odt" | "rtf" => "Word 文档",
        "xls" | "xlsx" | "et" | "csv" => "Excel 表格",
        "ppt" | "pptx" | "dps" => "演示文稿",
        "pdf" | "ofd" | "epub" => "PDF 文档",
        "md" | "markdown" => "Markdown",
        "txt" | "log" | "ini" | "cfg" | "conf" => "文本文档",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "psd" | "avif"
        | "heic" | "tiff" | "tif" => "图片",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "flv" | "wmv" | "rmvb" => "视频",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "ape" => "音频",
        "zip" | "7z" | "rar" | "tar" | "gz" | "zst" | "iso" | "bz2" | "xz" => "压缩包",
        "exe" | "msi" | "lnk" | "appref-ms" => "应用",
        "rs" | "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "cs" | "ts" | "tsx" | "js" | "jsx"
        | "py" | "go" | "java" | "kt" | "vue" | "svelte" | "lua" | "rb" | "php" | "swift"
        | "dart" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" | "ps1" | "sh" | "bat"
        | "cmd" | "html" | "css" | "scss" => "代码",
        _ => visual_for_category(hit.category, false).2,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 全 7 列排序引擎与字段归一化
// ─────────────────────────────────────────────────────────────────────────────

/// 归一化远程配置中的排序字段（全量覆盖 7 可排序列 + relevance）
pub fn canonical_sort_field(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "name" => "name",
        "path" => "path",
        "size" => "size",
        "modified" | "datemodified" => "modified",
        "created" | "datecreated" => "created",
        "ext" | "extension" => "ext",
        "type" => "type",
        _ => "relevance",
    }
}

/// 各排序列首次点击时的默认方向：
/// - 名称 / 路径 / 扩展名 / 类型默认升序 (`asc`)；
/// - 大小 / 修改日期 / 创建日期 / 相关度默认降序 (`desc`)。
pub fn default_sort_direction_for_field(field: &str) -> &'static str {
    SearchColumn::from_id(field)
        .filter(|c| c.spec().sortable)
        .map(|c| if c.spec().default_sort_asc { "asc" } else { "desc" })
        .unwrap_or("desc")
}

/// 全列稳定排序（支持 `name` / `path` / `size` / `modified` / `created` / `ext` / `type`），
/// 并严格保留 `top_hit_pinned` 顶置分层保护。
pub fn sort_hits_by_field(hits: &mut [SearchHit], sort_field: &str, sort_direction: &str) {
    if hits.len() <= 1 || sort_field == "relevance" {
        return;
    }
    let asc = sort_direction == "asc";
    let has_pinned = hits.iter().any(|h| h.top_hit_pinned);

    let cmp_item = |a: &SearchHit, b: &SearchHit| -> Ordering {
        let ord = match sort_field {
            "name" => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            "path" => a
                .parent_dir
                .to_lowercase()
                .cmp(&b.parent_dir.to_lowercase()),
            "size" => {
                let a_unsized = a.is_dir || a.result_type != "file";
                let b_unsized = b.is_dir || b.result_type != "file";
                if a_unsized && b_unsized {
                    Ordering::Equal
                } else if a_unsized {
                    return Ordering::Greater;
                } else if b_unsized {
                    return Ordering::Less;
                } else {
                    a.size_bytes.cmp(&b.size_bytes)
                }
            }
            "modified" => {
                let a_ts = if a.last_write_time > 0 {
                    a.last_write_time
                } else {
                    a.creation_time
                };
                let b_ts = if b.last_write_time > 0 {
                    b.last_write_time
                } else {
                    b.creation_time
                };
                if a_ts == 0 && b_ts == 0 {
                    Ordering::Equal
                } else if a_ts == 0 {
                    return Ordering::Greater;
                } else if b_ts == 0 {
                    return Ordering::Less;
                } else {
                    a_ts.cmp(&b_ts)
                        .then_with(|| a.creation_time.cmp(&b.creation_time))
                }
            }
            "created" => {
                if a.creation_time == 0 && b.creation_time == 0 {
                    Ordering::Equal
                } else if a.creation_time == 0 {
                    return Ordering::Greater;
                } else if b.creation_time == 0 {
                    return Ordering::Less;
                } else {
                    a.creation_time.cmp(&b.creation_time)
                }
            }
            "ext" => a
                .ext_label
                .to_ascii_lowercase()
                .cmp(&b.ext_label.to_ascii_lowercase()),
            "type" => format_table_type(a).cmp(format_table_type(b)),
            _ => Ordering::Equal,
        };

        let directed = if asc { ord } else { ord.reverse() };
        if directed != Ordering::Equal {
            return directed;
        }
        a.match_rank
            .cmp(&b.match_rank)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.parent_dir.to_lowercase().cmp(&b.parent_dir.to_lowercase()))
    };

    if has_pinned {
        let mut pinned = Vec::new();
        let mut body = Vec::new();
        for item in hits.iter().cloned() {
            if item.top_hit_pinned {
                pinned.push(item);
            } else {
                body.push(item);
            }
        }
        body.sort_by(cmp_item);
        for (slot, item) in hits.iter_mut().zip(pinned.into_iter().chain(body.into_iter())) {
            *slot = item;
        }
    } else {
        hits.sort_by(cmp_item);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 列宽拖拽状态机
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct ColumnResizeDrag {
    pub col: SearchColumn,
    pub start_x: f32,
    pub start_width: f32,
}

// ─────────────────────────────────────────────────────────────────────────────
// SearchAppView 表格控制与渲染实现
// ─────────────────────────────────────────────────────────────────────────────

impl SearchAppView {
    /// 打开表头列选择菜单（自动夹紧在当前视口内防越界）
    pub(super) fn open_column_menu_at(
        &mut self,
        raw_x: f32,
        raw_y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let menu_w = 224.0f32;
        let menu_h = 336.0f32;
        let clamped_x = raw_x.min((vp_w - menu_w - 10.0).max(10.0)).max(10.0);
        let clamped_y = raw_y.min((vp_h - menu_h - 10.0).max(40.0)).max(40.0);

        self.context_menu = None;
        self.history_dropdown_open = false;
        self.column_menu = Some((clamped_x, clamped_y));
        cx.notify();
    }

    pub(super) fn toggle_column_visibility(
        &mut self,
        col: SearchColumn,
        cx: &mut Context<Self>,
    ) {
        if !self.columns_config.toggle_column(col) {
            return;
        }
        // 开启/关闭列时顺滑自适应，保持铺满视口无白边
        self.columns_config.save_to_default_path();
        cx.notify();
    }

    pub(super) fn auto_fit_single_column(&mut self, col: SearchColumn, cx: &mut Context<Self>) {
        // 先将当前屏幕解析宽度固化为基准，再更新被双击列宽度，防止其他列突兀跳动
        for (&c, &w) in &self.last_resolved_widths {
            self.columns_config.set_width(c, w);
        }
        let fitted = estimate_autofit_column_width(col, &self.results);
        self.columns_config.set_width(col, fitted);
        self.columns_config.auto_fit = false;
        self.columns_config.save_to_default_path();
        self.action_notice = Some(format!(
            "已按内容自动拟合「{}」列宽 ({:.0}px)",
            col.label_zh(),
            fitted
        ));
        cx.notify();
    }

    pub(super) fn auto_fit_all_columns(&mut self, cx: &mut Context<Self>) {
        for &col in ALL_COLUMNS {
            let fitted = if self.results.is_empty() {
                col.spec().default_width
            } else {
                estimate_autofit_column_width(col, &self.results)
            };
            self.columns_config.set_width(col, fitted);
        }
        self.columns_config.auto_fit = true;
        self.columns_config.save_to_default_path();
        self.table_x_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.column_menu = None;
        self.action_notice = Some("已自动调整所有列宽至自适应布局".into());
        cx.notify();
    }

    pub(super) fn reset_columns_to_default(&mut self, cx: &mut Context<Self>) {
        self.columns_config.reset_to_default();
        self.columns_config.save_to_default_path();
        self.table_x_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.column_menu = None;
        self.action_notice = Some("已恢复默认 4 列与初始列宽".into());
        cx.notify();
    }

    pub(super) fn begin_column_resize(
        &mut self,
        col: SearchColumn,
        start_x: f32,
        cx: &mut Context<Self>,
    ) {
        // 锁定当前全部可见列实际渲染宽，确保拖动按下瞬间 0 跳变
        for (&c, &w) in &self.last_resolved_widths {
            self.columns_config.set_width(c, w);
        }
        let start_width = self
            .last_resolved_widths
            .get(&col)
            .copied()
            .unwrap_or_else(|| self.columns_config.width_for(col));
        self.columns_config.auto_fit = false;
        self.column_menu = None;
        self.context_menu = None;
        self.column_resize_drag = Some(ColumnResizeDrag {
            col,
            start_x,
            start_width,
        });
        cx.notify();
    }

    pub(super) fn handle_column_resize_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.column_resize_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_column_resize(cx);
            return;
        }
        let cur_x: f32 = ev.position.x.into();
        let next_w = drag.col.clamp_width(drag.start_width + (cur_x - drag.start_x));
        let prev_w = self.columns_config.width_for(drag.col);
        if (next_w - prev_w).abs() >= 0.5 {
            self.columns_config.set_width(drag.col, next_w);
            cx.notify();
        }
    }

    pub(super) fn finish_column_resize(&mut self, cx: &mut Context<Self>) {
        if self.column_resize_drag.take().is_some() {
            self.columns_config.save_to_default_path();
            cx.notify();
        }
    }

    /// 渲染 Everything 旗舰级高密度多列表格（固定表头 + 同步横向滚动 + 视口贴边纵向滚动条）
    pub(super) fn render_results_table(
        &self,
        layout: &ResolvedColumnLayout,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let keywords = self.highlight_keywords.clone();
        let results_len = self.results.len();
        let base_row_h = row_height_for_density(self.settings.density);
        let snippet_col_visible = self.columns_config.is_visible(SearchColumn::Snippet);
        let mono_font = cached_mono_font_family();
        let active_drag_col = self.column_resize_drag.map(|d| d.col);

        let (icon_box_px, icon_svg_px) = match self.settings.density {
            "compact" => (18.0f32, 12.0f32),
            "comfortable" => (22.0f32, 14.0f32),
            _ => (20.0f32, 13.0f32),
        };

        let header_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.03)
        } else {
            hsla(0.0, 0.0, 0.0, 0.024)
        };
        let zebra_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.024)
        } else {
            hsla(0.0, 0.0, 0.0, 0.019)
        };
        let selected_bg = hex_alpha(pal.accent_hex, if pal.dark { 0x28 } else { 0x17 });
        let row_divider_col = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.045)
        } else {
            hsla(0.0, 0.0, 0.0, 0.045)
        };

        // ── 1. 固定吸顶表头（支持左键排序、右键弹出列选择菜单、8px 拖拽手柄与双击自动拟合）──
        let header_row = h_flex()
            .id("search-table-header")
            .w_full()
            .h(px(TABLE_HEADER_HEIGHT))
            .flex_shrink_0()
            .bg(header_bg)
            .border_b_1()
            .border_color(pal.border_hairline)
            .items_center()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.open_column_menu_at(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .children(layout.columns.iter().map(|&(col, col_w)| {
                let sp = col.spec();
                let is_sorted = sp
                    .sort_field
                    .map(|sf| self.settings.sort_field == sf)
                    .unwrap_or(false);
                let sort_asc = self.settings.sort_direction == "asc";
                let is_dragging_this = active_drag_col == Some(col);
                let sort_field_opt = sp.sort_field;

                div()
                    .relative()
                    .w(px(col_w))
                    .h_full()
                    .flex_shrink_0()
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("col-hdr-{}", sp.id)))
                            .size_full()
                            .pl(px(if col == SearchColumn::Name { 10.0 } else { 8.0 }))
                            .pr(px(10.0))
                            .gap(px(4.0))
                            .items_center()
                            .when(sp.align_right, |el| el.justify_end())
                            .when(sp.sortable, |el| {
                                el.cursor_pointer().hover(|s| s.bg(pal.wash))
                            })
                            .when_some(sort_field_opt, |el, sf| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    if this.column_resize_drag.is_some() {
                                        return;
                                    }
                                    this.column_menu = None;
                                    this.set_sort(sf, cx);
                                }))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_sorted {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    })
                                    .child(sp.label_zh),
                            )
                            .when(is_sorted, |el| {
                                el.child(
                                    lucide_svg(
                                        if sort_asc {
                                            "chevron-up"
                                        } else {
                                            "chevron-down"
                                        },
                                        12.0,
                                    )
                                    .text_color(pal.accent_text),
                                )
                            }),
                    )
                    // 排序列底缘主色极细高亮指示条
                    .when(is_sorted, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(px(6.0))
                                .right(px(8.0))
                                .bottom_0()
                                .h(px(1.5))
                                .rounded(px(99.0))
                                .bg(pal.accent),
                        )
                    })
                    // 右边缘 8px 交互列宽拖拽手柄（视觉 1px 极细分割线，悬浮/拖拽高亮 2px 主色）
                    .child(
                        div()
                            .id(SharedString::from(format!("col-resize-{}", sp.id)))
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .w(px(8.0))
                            .flex()
                            .items_center()
                            .justify_end()
                            .pr(px(1.0))
                            .cursor_col_resize()
                            .occlude()
                            .hover(|s| s.bg(hex_alpha(pal.accent_hex, if pal.dark { 0x24 } else { 0x14 })))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if ev.click_count >= 2 {
                                        this.auto_fit_single_column(col, cx);
                                    } else {
                                        this.begin_column_resize(col, f32::from(ev.position.x), cx);
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .w(px(if is_dragging_this { 2.0 } else { 1.0 }))
                                    .h(px(if is_dragging_this {
                                        TABLE_HEADER_HEIGHT - 4.0
                                    } else {
                                        14.0
                                    }))
                                    .rounded(px(99.0))
                                    .bg(if is_dragging_this {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    }),
                            ),
                    )
            }))
            // 表头最右端极克制列设置按钮（点击同样打开列选择浮卡）
            .child(
                div()
                    .id("col-hdr-settings-btn")
                    .w(px(COLUMN_SETTINGS_BTN_W))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if self.column_menu.is_some() {
                        pal.wash_strong
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.column_menu.is_some() {
                                this.column_menu = None;
                                cx.notify();
                            } else {
                                this.open_column_menu_at(
                                    f32::from(ev.position.x) - 196.0,
                                    f32::from(ev.position.y) + 14.0,
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .child(
                        lucide_svg("sliders-horizontal", 12.5).text_color(
                            if self.column_menu.is_some() {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            },
                        ),
                    ),
            );

        // ── 2. 纵向滚动多列结果表体（每个直接子元素 = 1 条结果，精准对齐 list_scroll_handle）──
        let rows_list = v_flex()
            .id("search-results-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll_handle)
            .children(self.results.iter().enumerate().map(|(idx, hit)| {
                let selected = idx == self.selected_idx;
                let show_divider = idx + 1 < results_len;
                let is_zebra = !selected && (idx % 2 == 1);
                let show_inline_snippet = !snippet_col_visible && !hit.snippets.is_empty();
                let first_snippet = hit.snippets.first().cloned();
                let extra_snip_cnt = hit.snippets.len().saturating_sub(1);
                let badge_tag: Option<String> = match hit.result_type.as_str() {
                    "app" => Some("APP".into()),
                    "command" => Some("CMD".into()),
                    "bookmark" => Some(
                        hit.browser_source
                            .clone()
                            .unwrap_or_else(|| "书签".into()),
                    ),
                    _ => None,
                };

                let row_bg = if selected {
                    selected_bg
                } else if is_zebra {
                    zebra_bg
                } else {
                    gpui_kit::transparent_black()
                };

                // 主信息单行（逐列定宽严格与表头 1:1 像素对齐）
                let main_row = h_flex()
                    .w_full()
                    .h(px(base_row_h))
                    .items_center()
                    .children(layout.columns.iter().map(|&(col, col_w)| {
                        match col {
                            SearchColumn::Name => {
                                let name_badge = badge_tag.clone();
                                h_flex()
                                    .w(px(col_w))
                                    .h_full()
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .pl(px(10.0))
                                    .pr(px(8.0))
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(self.render_hit_icon(hit, icon_box_px, icon_svg_px, pal))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.5))
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(render_highlighted_text(
                                                hit.name.clone(),
                                                &keywords,
                                                pal,
                                            )),
                                    )
                                    .when_some(name_badge, |r, tag| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(4.5))
                                                .py(px(0.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.control_track)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(px(11.8))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(tag),
                                        )
                                    })
                                    .when(hit.run_count > 0, |r| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(4.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .text_size(px(11.8))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(format!("×{}", hit.run_count)),
                                        )
                                    })
                                    .into_any_element()
                            }
                            SearchColumn::Path => h_flex()
                                .w(px(col_w))
                                .h_full()
                                .flex_shrink_0()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(render_highlighted_text(
                                            hit.parent_dir.clone(),
                                            &keywords,
                                            pal,
                                        )),
                                )
                                .into_any_element(),
                            SearchColumn::Size => {
                                let size_str = format_table_size(hit);
                                h_flex()
                                    .w(px(col_w))
                                    .h_full()
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .px(px(8.0))
                                    .items_center()
                                    .justify_end()
                                    .child(
                                        div()
                                            .w_full()
                                            .text_right()
                                            .font_family(mono_font.clone())
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .truncate()
                                            .child(size_str),
                                    )
                                    .into_any_element()
                            }
                            SearchColumn::DateModified => h_flex()
                                .w(px(col_w))
                                .h_full()
                                .flex_shrink_0()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(8.0))
                                .items_center()
                                .justify_end()
                                .child(
                                    div()
                                        .w_full()
                                        .text_right()
                                        .font_family(mono_font.clone())
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(hit.modified_label.clone()),
                                )
                                .into_any_element(),
                            SearchColumn::DateCreated => h_flex()
                                .w(px(col_w))
                                .h_full()
                                .flex_shrink_0()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(8.0))
                                .items_center()
                                .justify_end()
                                .child(
                                    div()
                                        .w_full()
                                        .text_right()
                                        .font_family(mono_font.clone())
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(hit.created_label.clone()),
                                )
                                .into_any_element(),
                            SearchColumn::Extension => h_flex()
                                .w(px(col_w))
                                .h_full()
                                .flex_shrink_0()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .w_full()
                                        .font_family(mono_font.clone())
                                        .text_size(px(11.8))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .truncate()
                                        .child(format_table_extension(hit).to_string()),
                                )
                                .into_any_element(),
                            SearchColumn::Type => h_flex()
                                .w(px(col_w))
                                .h_full()
                                .flex_shrink_0()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .truncate()
                                        .child(format_table_type(hit)),
                                )
                                .into_any_element(),
                            SearchColumn::Snippet => {
                                let snip_opt = first_snippet.clone();
                                h_flex()
                                    .w(px(col_w))
                                    .h_full()
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .px(px(8.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .when_some(snip_opt, |cell, snip| {
                                        cell.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(4.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .font_family(mono_font.clone())
                                                .text_size(px(11.8))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(format!("L{}", snip.line_number)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .truncate()
                                                .child(render_highlighted_text(
                                                    snip.line_content,
                                                    &keywords,
                                                    pal,
                                                )),
                                        )
                                        .when(extra_snip_cnt > 0, |r| {
                                            r.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(px(11.8))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(format!("+{extra_snip_cnt}处")),
                                            )
                                        })
                                    })
                                    .into_any_element()
                            }
                        }
                    }))
                    // 与表头右端列设置按钮等宽的呼吸留白槽位（防纵向滚动条压字）
                    .child(div().w(px(COLUMN_SETTINGS_BTN_W)).flex_shrink_0());

                v_flex()
                    .w_full()
                    .child(
                        v_flex()
                            .id(SharedString::from(format!("hit-{idx}")))
                            .relative()
                            .w_full()
                            .cursor_pointer()
                            .bg(row_bg)
                            .hover(|s| {
                                s.bg(if selected {
                                    selected_bg
                                } else {
                                    pal.wash
                                })
                            })
                            .on_click(cx.listener(
                                move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                    this.selected_idx = idx;
                                    this.context_menu = None;
                                    this.column_menu = None;
                                    if ev.click_count() >= 2 {
                                        this.open_selected(false, window, cx);
                                    }
                                    cx.notify();
                                },
                            ))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(
                                    move |this, ev: &MouseDownEvent, window, cx| {
                                        this.column_menu = None;
                                        this.open_context_menu_for_hit(idx, ev, window, cx);
                                        cx.stop_propagation();
                                    },
                                ),
                            )
                            // 选中行左侧 3px 主色指示竖条
                            .when(selected, |row| {
                                row.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top(px(3.0))
                                        .bottom(px(3.0))
                                        .w(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(main_row)
                            // 全文检索体验保底：未开启 Snippet 列且有正文摘要时，在主行下方展示极简 1 行摘要
                            .when(show_inline_snippet, |row| {
                                row.when_some(first_snippet, |r, snip| {
                                    r.child(
                                        h_flex()
                                            .w_full()
                                            .h(px(INLINE_SNIPPET_EXTRA_H))
                                            .pl(px(10.0 + icon_box_px + 6.0))
                                            .pr(px(COLUMN_SETTINGS_BTN_W + 8.0))
                                            .pb(px(2.0))
                                            .gap(px(5.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(4.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.accent_soft)
                                                    .font_family(mono_font.clone())
                                                    .text_size(px(11.8))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(format!("L{}", snip.line_number)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(11.8))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .truncate()
                                                    .child(render_highlighted_text(
                                                        snip.line_content,
                                                        &keywords,
                                                        pal,
                                                    )),
                                            )
                                            .when(extra_snip_cnt > 0, |inner| {
                                                inner.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(px(11.8))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(format!("+{extra_snip_cnt}处")),
                                                )
                                            }),
                                    )
                                })
                            }),
                    )
                    .when(show_divider, |c| {
                        c.child(div().w_full().h(px(1.0)).bg(row_divider_col))
                    })
            }));

        // ── 3. 外层横向滚动容器 + 固定贴边纵/横滚动条 ──
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .id("search-table-x-scroll")
                    .size_full()
                    .overflow_x_scroll()
                    .track_scroll(&self.table_x_scroll_handle)
                    .child(
                        v_flex()
                            .w(px(layout.table_total_width))
                            .min_w_full()
                            .h_full()
                            .min_h_0()
                            .child(header_row)
                            .child(rows_list),
                    ),
            )
            // 纵向滚动条始终悬浮贴在视口最右缘（避开顶部表头与列设置按钮）
            .child(
                div()
                    .absolute()
                    .top(px(TABLE_HEADER_HEIGHT))
                    .bottom_0()
                    .right_0()
                    .w(px(14.0))
                    .vertical_scrollbar(&self.list_scroll_handle),
            )
            .when(layout.overflows_x, |el| {
                el.horizontal_scrollbar(&self.table_x_scroll_handle)
            })
    }

    /// 渲染表头右键 / 右端设置按钮弹出的不透明实体列选择浮卡（`.occlude()` 防穿透）
    pub(super) fn render_column_menu_overlay(
        &self,
        pos: (f32, f32),
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (x, y) = pos;
        let visible_count = self.columns_config.visible.len();
        let total_count = ALL_COLUMNS.len();

        div()
            .id("search-col-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.column_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.column_menu = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-col-menu-card")
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(224.0))
                    .p(px(5.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
                    .gap(px(2.0))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // 顶部标题栏
                    .child(
                        h_flex()
                            .px(px(9.0))
                            .py(px(5.0))
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child("选择显示列"),
                            )
                            .child(
                                div()
                                    .font_family(cached_mono_font_family())
                                    .text_size(px(11.8))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(format!("{visible_count}/{total_count}")),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 全部 8 列勾选行
                    .children(ALL_COLUMNS.iter().map(|&col| {
                        let sp = col.spec();
                        let checked = self.columns_config.is_visible(col);
                        let required = sp.required;

                        h_flex()
                            .id(SharedString::from(format!("col-menu-item-{}", sp.id)))
                            .w_full()
                            .h(px(28.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .justify_between()
                            .when(!required, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_column_visibility(col, cx);
                                    }))
                            })
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .size(px(15.0))
                                            .rounded(px(4.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if checked {
                                                if required {
                                                    pal.control_track
                                                } else {
                                                    pal.accent_soft
                                                }
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if checked {
                                                if required {
                                                    pal.border_strong
                                                } else {
                                                    pal.accent_border
                                                }
                                            } else {
                                                pal.border_strong
                                            })
                                            .when(checked, |box_el| {
                                                box_el.child(
                                                    lucide_svg("check", 11.0).text_color(
                                                        if required {
                                                            pal.text_muted
                                                        } else {
                                                            pal.accent_text
                                                        },
                                                    ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if required {
                                                pal.text_muted
                                            } else {
                                                pal.text_primary
                                            })
                                            .truncate()
                                            .child(sp.label_zh),
                                    ),
                            )
                            .when(required, |row| {
                                row.child(
                                    div()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(px(11.8))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child("必选"),
                                )
                            })
                    }))
                    .child(flat_divider(pal))
                    // 动作 1：自动调整所有列宽（自适应）
                    .child(
                        h_flex()
                            .id("col-menu-autofit-all")
                            .w_full()
                            .h(px(28.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_fit_all_columns(cx);
                            }))
                            .child(
                                lucide_svg("sliders-horizontal", 13.0)
                                    .text_color(pal.text_secondary),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child("自动调整所有列宽（自适应）"),
                            ),
                    )
                    // 动作 2：恢复默认列与宽度
                    .child(
                        h_flex()
                            .id("col-menu-reset-default")
                            .w_full()
                            .h(px(28.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_columns_to_default(cx);
                            }))
                            .child(lucide_svg("rotate-ccw", 13.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child("恢复默认列与宽度"),
                            ),
                    ),
            )
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元测试：默认 4 列契约、持久化容错、自适应列宽、Auto-Fit 拟合、全列排序
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::search_view::ContentSnippet;

    fn make_hit(
        name: &str,
        parent_dir: &str,
        is_dir: bool,
        result_type: &str,
        size_bytes: u64,
        last_write_time: u64,
        creation_time: u64,
        ext_label: &str,
    ) -> SearchHit {
        SearchHit {
            name: name.to_string(),
            path: if parent_dir.is_empty() {
                name.to_string()
            } else {
                format!("{parent_dir}\\{name}")
            },
            parent_dir: parent_dir.to_string(),
            is_dir,
            size_bytes,
            last_write_time,
            creation_time,
            modified_label: "2026-04-05 03:49".to_string(),
            created_label: "2026-01-12 09:15".to_string(),
            category: if is_dir { "folder" } else { "file" },
            result_type: result_type.to_string(),
            ext_label: ext_label.to_string(),
            browser_source: None,
            command_hint: None,
            run_count: 0,
            top_hit_pinned: false,
            match_rank: 0,
            content_relevance_tier: None,
            content_relevance_score: 0.0,
            snippets: Vec::new(),
            icon_cache_key: String::new(),
            icon_ext: String::new(),
            icon_request_path: None,
        }
    }

    #[test]
    fn default_four_columns_contract_matches_everything_and_protects_name() {
        let mut cfg = SearchColumnsConfig::default();
        assert_eq!(
            cfg.visible,
            vec![
                SearchColumn::Name,
                SearchColumn::Path,
                SearchColumn::Size,
                SearchColumn::DateModified,
            ]
        );
        assert!(cfg.auto_fit);
        assert!(!cfg.is_visible(SearchColumn::DateCreated));
        assert!(!cfg.is_visible(SearchColumn::Extension));
        assert!(!cfg.is_visible(SearchColumn::Type));
        assert!(!cfg.is_visible(SearchColumn::Snippet));

        // 核心 Name 列不可取消勾选
        assert!(!cfg.toggle_column(SearchColumn::Name));
        assert!(cfg.is_visible(SearchColumn::Name));

        // 可选列可自由切换并保持标准列顺序
        assert!(cfg.toggle_column(SearchColumn::Extension));
        assert!(cfg.is_visible(SearchColumn::Extension));
        assert!(cfg.toggle_column(SearchColumn::Size));
        assert!(!cfg.is_visible(SearchColumn::Size));
        assert_eq!(
            cfg.visible,
            vec![
                SearchColumn::Name,
                SearchColumn::Path,
                SearchColumn::DateModified,
                SearchColumn::Extension,
            ]
        );
    }

    #[test]
    fn columns_config_json_roundtrip_and_resilience_clamp() {
        let mut cfg = SearchColumnsConfig::default();
        cfg.toggle_column(SearchColumn::DateCreated);
        cfg.toggle_column(SearchColumn::Type);
        cfg.set_width(SearchColumn::Name, 310.0);
        cfg.set_width(SearchColumn::Size, 108.0);
        cfg.auto_fit = false;

        let serialized = cfg.to_json_string();
        let restored = SearchColumnsConfig::from_json_str(&serialized);
        assert_eq!(restored.visible, cfg.visible);
        assert!(!restored.auto_fit);
        assert!((restored.width_for(SearchColumn::Name) - 310.0).abs() < 0.2);
        assert!((restored.width_for(SearchColumn::Size) - 108.0).abs() < 0.2);

        // 损坏 JSON 静默回退默认 4 列
        let corrupted = SearchColumnsConfig::from_json_str("{not-valid-json");
        assert_eq!(corrupted.visible, DEFAULT_VISIBLE_COLUMNS);
        assert!(corrupted.auto_fit);

        // 缺失 Name、包含重复/未知列、极端越界宽度必须被安全修复与夹紧
        let malformed = r#"{
            "version": 1,
            "visible": ["path", "unknown_col", "path", "size"],
            "widths": { "name": 12.0, "size": 9999.0, "modified": -50.0 },
            "autoFit": false
        }"#;
        let healed = SearchColumnsConfig::from_json_str(malformed);
        assert_eq!(
            healed.visible,
            vec![SearchColumn::Name, SearchColumn::Path, SearchColumn::Size]
        );
        assert_eq!(
            healed.width_for(SearchColumn::Name),
            SearchColumn::Name.spec().min_width
        );
        assert_eq!(
            healed.width_for(SearchColumn::Size),
            SearchColumn::Size.spec().max_width
        );
        assert_eq!(
            healed.width_for(SearchColumn::DateModified),
            SearchColumn::DateModified.spec().min_width
        );
    }

    #[test]
    fn adaptive_column_widths_fill_wide_viewport_and_respect_manual_overflow() {
        let mut cfg = SearchColumnsConfig::default();

        // 1. 宽视口（1280px）自动铺满，右侧无白边且不溢出横滚
        let wide = compute_resolved_column_widths(&cfg, 1280.0);
        assert!(!wide.overflows_x);
        assert!((wide.table_total_width - 1280.0).abs() <= 2.0);
        let name_w = wide
            .columns
            .iter()
            .find(|(c, _)| *c == SearchColumn::Name)
            .unwrap()
            .1;
        let path_w = wide
            .columns
            .iter()
            .find(|(c, _)| *c == SearchColumn::Path)
            .unwrap()
            .1;
        let size_w = wide
            .columns
            .iter()
            .find(|(c, _)| *c == SearchColumn::Size)
            .unwrap()
            .1;
        // Path 弹性权重 (1.4) > Name (1.0)，且数值列宽度保持稳定
        assert!(path_w > name_w);
        assert!((size_w - SearchColumn::Size.spec().default_width).abs() < 1.0);

        // 2. 窄视口（640px）自动收敛且所有列严格守住 min_width
        let narrow = compute_resolved_column_widths(&cfg, 640.0);
        for &(col, w) in &narrow.columns {
            assert!(
                w >= col.spec().min_width,
                "column {:?} width {w} fell below min {}",
                col,
                col.spec().min_width
            );
        }
        assert!(!narrow.overflows_x);

        // 3. 手动拉宽列超出视口时尊重用户宽度并开启横向滚动
        cfg.auto_fit = false;
        cfg.set_width(SearchColumn::Name, 500.0);
        cfg.set_width(SearchColumn::Path, 700.0);
        let manual_overflow = compute_resolved_column_widths(&cfg, 900.0);
        assert!(manual_overflow.overflows_x);
        assert!(manual_overflow.table_total_width > 1400.0);

        // 4. 手动模式下若视口变得比总宽更宽，自动铺满消除白边
        cfg.set_width(SearchColumn::Name, 180.0);
        cfg.set_width(SearchColumn::Path, 200.0);
        let manual_wide = compute_resolved_column_widths(&cfg, 1200.0);
        assert!(!manual_wide.overflows_x);
        assert!((manual_wide.table_total_width - 1200.0).abs() <= 2.0);
    }

    #[test]
    fn autofit_column_width_scales_with_content_and_stays_within_bounds() {
        let mut h1 = make_hit(
            "极简文档.docx",
            "D:\\Work\\2026\\年度架构评审\\核心产出文档目录",
            false,
            "file",
            2_000_000,
            100,
            50,
            "DOCX",
        );
        h1.snippets.push(ContentSnippet {
            line_number: 128,
            line_content: "pub fn compute_resolved_column_widths(config: &SearchColumnsConfig)".into(),
        });
        let h2 = make_hit("a.txt", "C:\\", false, "file", 192, 200, 150, "TXT");

        let short_name = estimate_autofit_column_width(SearchColumn::Name, &[h2.clone()]);
        let long_name = estimate_autofit_column_width(SearchColumn::Name, &[h1.clone(), h2.clone()]);
        assert!(long_name >= short_name);
        assert!(long_name >= SearchColumn::Name.spec().min_width);
        assert!(long_name <= SearchColumn::Name.spec().autofit_max_width);

        let path_w = estimate_autofit_column_width(SearchColumn::Path, &[h1.clone(), h2.clone()]);
        assert!(path_w > SearchColumn::Path.spec().min_width);
        assert!(path_w <= SearchColumn::Path.spec().autofit_max_width);

        let snippet_w = estimate_autofit_column_width(SearchColumn::Snippet, &[h1]);
        assert!(snippet_w > SearchColumn::Snippet.spec().min_width);
        assert!(snippet_w <= SearchColumn::Snippet.spec().autofit_max_width);
    }

    #[test]
    fn table_cell_formatters_follow_everything_conventions() {
        let file = make_hit("方案.docx", "D:\\Docs", false, "file", 1_992_294, 1, 1, "DOCX");
        let small = make_hit("note.txt", "D:\\Docs", false, "file", 192, 1, 1, "TXT");
        let dir = make_hit("Projects", "D:\\", true, "file", 0, 1, 1, "DIR");
        let app = make_hit("VS Code", "C:\\Apps", false, "app", 0, 1, 1, "APP");
        let code = make_hit("search_table.rs", "C:\\repo", false, "file", 8192, 1, 1, "RS");

        assert_eq!(format_table_size(&file), "1.9 MB");
        assert_eq!(format_table_size(&small), "192 B");
        assert_eq!(format_table_size(&dir), "");
        assert_eq!(format_table_size(&app), "");

        assert_eq!(format_table_type(&file), "Word 文档");
        assert_eq!(format_table_type(&dir), "文件夹");
        assert_eq!(format_table_type(&app), "应用");
        assert_eq!(format_table_type(&code), "代码");
        assert_eq!(format_table_extension(&file), "DOCX");
    }

    #[test]
    fn sort_hits_supports_all_seven_sortable_columns_with_pinned_guard() {
        let mut pinned_app = make_hit("ZuluApp", "C:\\Apps", false, "app", 0, 10, 10, "APP");
        pinned_app.top_hit_pinned = true;

        let h_a = make_hit("alpha.rs", "D:\\z_dir", false, "file", 500, 300, 100, "RS");
        let h_b = make_hit("beta.docx", "C:\\a_dir", false, "file", 5000, 100, 400, "DOCX");
        let h_dir = make_hit("gamma_dir", "E:\\m_dir", true, "file", 0, 200, 200, "DIR");

        // 1. 名称升序（pinned 始终居首）
        let mut list = vec![h_b.clone(), pinned_app.clone(), h_dir.clone(), h_a.clone()];
        sort_hits_by_field(&mut list, "name", "asc");
        assert_eq!(list[0].name, "ZuluApp");
        assert_eq!(list[1].name, "alpha.rs");
        assert_eq!(list[2].name, "beta.docx");
        assert_eq!(list[3].name, "gamma_dir");

        // 2. 路径升序
        sort_hits_by_field(&mut list, "path", "asc");
        assert_eq!(list[0].name, "ZuluApp");
        assert_eq!(list[1].name, "beta.docx"); // C:\a_dir
        assert_eq!(list[2].name, "alpha.rs"); // D:\z_dir
        assert_eq!(list[3].name, "gamma_dir"); // E:\m_dir

        // 3. 大小降序（文件夹始终置底）
        sort_hits_by_field(&mut list, "size", "desc");
        assert_eq!(list[0].name, "ZuluApp");
        assert_eq!(list[1].name, "beta.docx"); // 5000
        assert_eq!(list[2].name, "alpha.rs"); // 500
        assert_eq!(list[3].name, "gamma_dir"); // dir -> 置底

        // 4. 修改日期降序
        sort_hits_by_field(&mut list, "modified", "desc");
        assert_eq!(list[1].name, "alpha.rs"); // 300
        assert_eq!(list[2].name, "gamma_dir"); // 200
        assert_eq!(list[3].name, "beta.docx"); // 100

        // 5. 创建日期降序
        sort_hits_by_field(&mut list, "created", "desc");
        assert_eq!(list[1].name, "beta.docx"); // 400
        assert_eq!(list[2].name, "gamma_dir"); // 200
        assert_eq!(list[3].name, "alpha.rs"); // 100

        // 6. 扩展名升序
        sort_hits_by_field(&mut list, "ext", "asc");
        assert_eq!(list[1].ext_label, "DIR");
        assert_eq!(list[2].ext_label, "DOCX");
        assert_eq!(list[3].ext_label, "RS");

        // 7. 类型升序 + 默认排序方向
        sort_hits_by_field(&mut list, "type", "asc");
        assert_eq!(list[0].name, "ZuluApp");
        assert_eq!(default_sort_direction_for_field("name"), "asc");
        assert_eq!(default_sort_direction_for_field("path"), "asc");
        assert_eq!(default_sort_direction_for_field("ext"), "asc");
        assert_eq!(default_sort_direction_for_field("type"), "asc");
        assert_eq!(default_sort_direction_for_field("size"), "desc");
        assert_eq!(default_sort_direction_for_field("modified"), "desc");
        assert_eq!(default_sort_direction_for_field("created"), "desc");
    }
}
