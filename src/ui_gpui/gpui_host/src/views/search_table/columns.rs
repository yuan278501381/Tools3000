use super::*;

// ─────────────────────────────────────────────────────────────────────────────
// 统一列标识模型（Tier 1 11 列 + Tier 2 37 扩展属性 + Tier 3 任意 System.*）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchColumn {
    Name,
    Path,
    Size,
    RunCount,
    DateModified,
    DateCreated,
    DateAccessed,
    Extension,
    Type,
    Attributes,
    Snippet,
}

#[derive(Debug, Clone, Copy)]
pub struct ColumnSpec {
    pub id: &'static str,
    pub label_key: &'static str,
    pub required: bool,
    pub default_width: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub autofit_max_width: f32,
    pub flex_weight: f32,
    pub align_right: bool,
    pub default_sort_asc: bool,
    pub sort_field: Option<&'static str>,
}

impl ColumnSpec {
    pub fn label(self) -> String {
        i18n::t_str(self.label_key)
    }
}

pub const ALL_COLUMNS: &[SearchColumn] = &[
    SearchColumn::Name,
    SearchColumn::Path,
    SearchColumn::Size,
    SearchColumn::RunCount,
    SearchColumn::DateModified,
    SearchColumn::DateCreated,
    SearchColumn::DateAccessed,
    SearchColumn::Extension,
    SearchColumn::Type,
    SearchColumn::Attributes,
    SearchColumn::Snippet,
];

/// 默认显示 7 列（名称 / 路径 / 大小 / 打开次数 / 修改日期 / 创建日期 / 扩展名）
pub const DEFAULT_VISIBLE_BUILTIN: &[SearchColumn] = &[
    SearchColumn::Name,
    SearchColumn::Path,
    SearchColumn::Size,
    SearchColumn::RunCount,
    SearchColumn::DateModified,
    SearchColumn::DateCreated,
    SearchColumn::Extension,
];

impl SearchColumn {
    pub const fn spec(self) -> ColumnSpec {
        match self {
            Self::Name => ColumnSpec {
                id: "name",
                label_key: "search.propColName",
                required: true,
                default_width: 240.0,
                min_width: 120.0,
                max_width: 960.0,
                autofit_max_width: 540.0,
                flex_weight: 1.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("name"),
            },
            Self::Path => ColumnSpec {
                id: "path",
                label_key: "search.colDirectory",
                required: false,
                default_width: 290.0,
                min_width: 110.0,
                max_width: 1600.0,
                autofit_max_width: 640.0,
                flex_weight: 1.45,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("path"),
            },
            Self::Size => ColumnSpec {
                id: "size",
                label_key: "search.colSize",
                required: false,
                default_width: 86.0,
                min_width: 72.0,
                max_width: 240.0,
                autofit_max_width: 160.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("size"),
            },
            Self::RunCount => ColumnSpec {
                id: "runCount",
                label_key: "search.colRunCount",
                required: false,
                default_width: 96.0,
                min_width: 90.0,
                max_width: 180.0,
                autofit_max_width: 132.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("runCount"),
            },
            Self::DateModified => ColumnSpec {
                id: "modified",
                label_key: "search.colModified",
                required: false,
                default_width: 142.0,
                min_width: 124.0,
                max_width: 260.0,
                autofit_max_width: 196.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("modified"),
            },
            Self::DateCreated => ColumnSpec {
                id: "created",
                label_key: "search.colCreated",
                required: false,
                default_width: 142.0,
                min_width: 124.0,
                max_width: 260.0,
                autofit_max_width: 196.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("created"),
            },
            Self::DateAccessed => ColumnSpec {
                id: "accessed",
                label_key: "search.colAccessed",
                required: false,
                default_width: 142.0,
                min_width: 124.0,
                max_width: 260.0,
                autofit_max_width: 196.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("accessed"),
            },
            Self::Extension => ColumnSpec {
                id: "ext",
                label_key: "search.colExtension",
                required: false,
                default_width: 78.0,
                min_width: 72.0,
                max_width: 180.0,
                autofit_max_width: 140.0,
                flex_weight: 0.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("ext"),
            },
            Self::Type => ColumnSpec {
                id: "type",
                label_key: "search.colFileType",
                required: false,
                default_width: 112.0,
                min_width: 78.0,
                max_width: 260.0,
                autofit_max_width: 200.0,
                flex_weight: 0.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("type"),
            },
            Self::Attributes => ColumnSpec {
                id: "attributes",
                label_key: "search.colAttributes",
                required: false,
                default_width: 78.0,
                min_width: 66.0,
                max_width: 180.0,
                autofit_max_width: 120.0,
                flex_weight: 0.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("attributes"),
            },
            Self::Snippet => ColumnSpec {
                id: "snippet",
                label_key: "search.colSnippets",
                required: false,
                default_width: 260.0,
                min_width: 140.0,
                max_width: 900.0,
                autofit_max_width: 520.0,
                flex_weight: 1.2,
                align_right: false,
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
            "runcount" | "run_count" | "opencount" => Some(Self::RunCount),
            "modified" | "datemodified" | "date_modified" => Some(Self::DateModified),
            "created" | "datecreated" | "date_created" => Some(Self::DateCreated),
            "accessed" | "dateaccessed" | "date_accessed" => Some(Self::DateAccessed),
            "ext" | "extension" => Some(Self::Extension),
            "type" => Some(Self::Type),
            "attributes" | "attr" => Some(Self::Attributes),
            "snippet" => Some(Self::Snippet),
            _ => None,
        }
    }

    #[inline]
    pub const fn id(self) -> &'static str {
        self.spec().id
    }

    #[inline]
    pub fn label_zh(self) -> String {
        self.spec().label()
    }
}

/// 统一动态表格列标识（无缝融合 Tier 1 内置列 + Tier 2/3 Windows Shell 扩展属性列）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TableColId {
    Builtin(SearchColumn),
    Extended(String),
}

pub fn default_visible_col_ids() -> Vec<TableColId> {
    DEFAULT_VISIBLE_BUILTIN
        .iter()
        .map(|&c| TableColId::Builtin(c))
        .collect()
}

impl TableColId {
    pub fn from_raw_id(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(b) = SearchColumn::from_id(trimmed) {
            return Some(Self::Builtin(b));
        }
        if let Some(ext) = find_extended_property_spec(trimmed) {
            return Some(Self::Extended(ext.id.to_string()));
        }
        if crate::views::search::search_properties::is_valid_custom_system_property_id(trimmed) {
            return Some(Self::Extended(trimmed.to_string()));
        }
        None
    }

    pub fn id_str(&self) -> &str {
        match self {
            Self::Builtin(b) => b.id(),
            Self::Extended(s) => s.as_str(),
        }
    }

    pub fn label_zh(&self) -> String {
        match self {
            Self::Builtin(b) => b.label_zh(),
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.label())
                .unwrap_or_else(|| {
                    s.strip_prefix("System.")
                        .unwrap_or(s)
                        .to_string()
                }),
        }
    }

    pub fn is_required(&self) -> bool {
        matches!(self, Self::Builtin(SearchColumn::Name))
    }

    pub fn default_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().default_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.default_width)
                .unwrap_or(136.0),
        }
    }

    pub fn min_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().min_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.min_width)
                .unwrap_or(84.0),
        }
    }

    pub fn max_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().max_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.max_width)
                .unwrap_or(420.0),
        }
    }

    pub fn autofit_max_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().autofit_max_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.max_width.min(340.0))
                .unwrap_or(280.0),
        }
    }

    pub fn flex_weight(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().flex_weight,
            Self::Extended(_) => 0.0,
        }
    }

    pub fn align_right(&self) -> bool {
        match self {
            Self::Builtin(b) => b.spec().align_right,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.align_right)
                .unwrap_or(false),
        }
    }

    pub fn is_mono(&self) -> bool {
        match self {
            Self::Builtin(b) => matches!(
                b,
                SearchColumn::Size
                    | SearchColumn::RunCount
                    | SearchColumn::DateModified
                    | SearchColumn::DateCreated
                    | SearchColumn::DateAccessed
                    | SearchColumn::Extension
                    | SearchColumn::Attributes
            ),
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.is_mono)
                .unwrap_or(false),
        }
    }

    pub fn requires_backend_prop(&self) -> Option<&str> {
        match self {
            Self::Builtin(SearchColumn::Type) => Some("type"),
            Self::Builtin(_) => None,
            Self::Extended(s) => {
                if let Some(sp) = find_extended_property_spec(s) {
                    if sp.requires_backend {
                        Some(sp.id)
                    } else {
                        None
                    }
                } else {
                    Some(s.as_str())
                }
            }
        }
    }

    pub fn sort_field_id(&self) -> Option<String> {
        match self {
            Self::Builtin(b) => b.spec().sort_field.map(|s| s.to_string()),
            Self::Extended(s) => Some(s.clone()),
        }
    }

    pub fn default_sort_asc(&self) -> bool {
        match self {
            Self::Builtin(b) => b.spec().default_sort_asc,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.default_sort_asc)
                .unwrap_or(true),
        }
    }

    pub fn clamp_width(&self, raw: f32) -> f32 {
        if !raw.is_finite() {
            return self.default_width();
        }
        raw.clamp(self.min_width(), self.max_width())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 列配置持久化模型 (`<Tools3000DataDir>\search_columns.json`)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PersistedColumnsPayload {
    #[serde(default = "default_schema_version")]
    version: u32,
    #[serde(default)]
    visible: Vec<String>,
    #[serde(default)]
    widths: HashMap<String, f32>,
    #[serde(default = "default_auto_fit")]
    auto_fit: bool,
    #[serde(default)]
    recent: Vec<String>,
}

pub(super) fn default_schema_version() -> u32 {
    1
}

pub(super) fn default_auto_fit() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchColumnsConfig {
    pub visible: Vec<TableColId>,
    pub widths: HashMap<TableColId, f32>,
    pub auto_fit: bool,
    pub recent: Vec<TableColId>,
}

impl Default for SearchColumnsConfig {
    fn default() -> Self {
        let mut widths = HashMap::with_capacity(ALL_COLUMNS.len());
        let visible = default_visible_col_ids();
        for &col in ALL_COLUMNS {
            widths.insert(TableColId::Builtin(col), col.spec().default_width);
        }
        Self {
            visible,
            widths,
            auto_fit: true,
            recent: Vec::new(),
        }
    }
}

impl SearchColumnsConfig {
    pub fn is_visible(&self, col: SearchColumn) -> bool {
        self.visible.contains(&TableColId::Builtin(col))
    }

    pub fn is_col_visible(&self, col: &TableColId) -> bool {
        self.visible.contains(col)
    }

    pub fn width_for_col(&self, col: &TableColId) -> f32 {
        self.widths
            .get(col)
            .copied()
            .map(|w| col.clamp_width(w))
            .unwrap_or_else(|| col.default_width())
    }

    pub fn set_col_width(&mut self, col: TableColId, width: f32) {
        let clamped = col.clamp_width(width);
        self.widths.insert(col, clamped);
    }

    pub fn record_recent(&mut self, col: &TableColId) {
        if col.is_required() {
            return;
        }
        self.recent.retain(|c| c != col);
        self.recent.insert(0, col.clone());
        if self.recent.len() > 8 {
            self.recent.truncate(8);
        }
    }

    #[cfg(test)]
    pub fn toggle_column(&mut self, col: SearchColumn) -> bool {
        self.toggle_col(&TableColId::Builtin(col))
    }

    pub fn toggle_col(&mut self, col: &TableColId) -> bool {
        if col.is_required() {
            return false;
        }
        if let Some(pos) = self.visible.iter().position(|c| c == col) {
            self.visible.remove(pos);
        } else {
            self.visible.push(col.clone());
        }
        self.record_recent(col);
        self.ensure_invariants();
        true
    }

    pub fn hide_col(&mut self, col: &TableColId) -> bool {
        if col.is_required() {
            return false;
        }
        if let Some(pos) = self.visible.iter().position(|c| c == col) {
            self.visible.remove(pos);
            self.record_recent(col);
            self.ensure_invariants();
            return true;
        }
        false
    }

    pub fn set_visible_order(&mut self, next: Vec<TableColId>) {
        self.visible = next;
        self.ensure_invariants();
    }

    pub fn reorder_col(&mut self, col: &TableColId, insert_slot: usize) -> bool {
        let Some(from_idx) = self.visible.iter().position(|c| c == col) else {
            return false;
        };
        let clamped_slot = insert_slot.min(self.visible.len());
        if clamped_slot == from_idx || clamped_slot == from_idx + 1 {
            return false;
        }
        let item = self.visible.remove(from_idx);
        let target_idx = if clamped_slot > from_idx {
            clamped_slot - 1
        } else {
            clamped_slot
        };
        self.visible.insert(target_idx, item);
        true
    }

    /// 收集当前可见列中需要走 `search.batchGetProperties` 惰性提取的后端属性 ID
    pub fn active_backend_property_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in &self.visible {
            if let Some(pid) = c.requires_backend_prop()
                && !out.iter().any(|x| x == pid) {
                    out.push(pid.to_string());
                }
        }
        out
    }

    fn sort_visible_by_canonical_order(&mut self) {
        let order_idx = |c: &TableColId| -> usize {
            match c {
                TableColId::Builtin(b) => ALL_COLUMNS
                    .iter()
                    .position(|x| x == b)
                    .unwrap_or(100),
                TableColId::Extended(_) => 200,
            }
        };
        self.visible.sort_by_key(order_idx);
    }

    fn ensure_invariants(&mut self) {
        let mut seen = HashSet::new();
        self.visible.retain(|c| seen.insert(c.clone()));
        let name_col = TableColId::Builtin(SearchColumn::Name);
        if !self.visible.contains(&name_col) {
            self.visible.insert(0, name_col);
        }
        let existing_keys: Vec<TableColId> = self.visible.clone();
        for col in existing_keys {
            let clamped = self.width_for_col(&col);
            self.widths.insert(col, clamped);
        }
    }

    pub fn reset_to_default(&mut self) {
        let keep_recent = self.recent.clone();
        *self = Self::default();
        self.recent = keep_recent;
    }

    pub fn from_json_str(raw: &str) -> Self {
        let Ok(payload) = serde_json::from_str::<PersistedColumnsPayload>(raw) else {
            return Self::default();
        };
        let mut cfg = Self::default();
        let parsed_visible: Vec<TableColId> = payload
            .visible
            .iter()
            .filter_map(|id| TableColId::from_raw_id(id))
            .collect();
        if !parsed_visible.is_empty() {
            cfg.visible = parsed_visible;
        }
        for (id, w) in payload.widths {
            if let Some(col) = TableColId::from_raw_id(&id) {
                cfg.set_col_width(col, w);
            }
        }
        cfg.auto_fit = payload.auto_fit;
        cfg.recent = payload
            .recent
            .iter()
            .filter_map(|id| TableColId::from_raw_id(id))
            .filter(|c| !c.is_required())
            .take(8)
            .collect();

        // Schema v1 -> v2 -> v3 无损迁移（不冲掉 v2/v3 自定义列序）
        if payload.version < 2 {
            for col in [
                SearchColumn::RunCount,
                SearchColumn::DateCreated,
                SearchColumn::Extension,
            ] {
                let cid = TableColId::Builtin(col);
                if !cfg.visible.contains(&cid) {
                    cfg.visible.push(cid);
                }
            }
            cfg.sort_visible_by_canonical_order();
        } else if payload.version < COLUMNS_CONFIG_SCHEMA_VERSION {
            let ext_cid = TableColId::Builtin(SearchColumn::Extension);
            if !cfg.visible.contains(&ext_cid) {
                cfg.visible.push(ext_cid);
            }
        }
        cfg.ensure_invariants();
        cfg
    }

    pub fn to_json_string(&self) -> String {
        let mut widths = HashMap::with_capacity(self.widths.len().max(ALL_COLUMNS.len()));
        for &col in ALL_COLUMNS {
            let cid = TableColId::Builtin(col);
            widths.insert(
                col.id().to_string(),
                (self.width_for_col(&cid) * 10.0).round() / 10.0,
            );
        }
        for (cid, &w) in &self.widths {
            widths.insert(cid.id_str().to_string(), (cid.clamp_width(w) * 10.0).round() / 10.0);
        }
        let payload = PersistedColumnsPayload {
            version: COLUMNS_CONFIG_SCHEMA_VERSION,
            visible: self.visible.iter().map(|c| c.id_str().to_string()).collect(),
            widths,
            auto_fit: self.auto_fit,
            recent: self.recent.iter().map(|c| c.id_str().to_string()).collect(),
        };
        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn default_storage_path() -> Option<PathBuf> {
        let root = tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()?;
        Some(root.join(COLUMNS_CONFIG_FILE_NAME))
    }

    pub fn load_from_default_path() -> Self {
        tools3000_win32_shell::portable_paths::migrate_legacy_file_if_portable(
            COLUMNS_CONFIG_FILE_NAME,
        );
        let Some(path) = Self::default_storage_path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(raw) => {
                let loaded = Self::from_json_str(&raw);
                if !raw.contains("\"version\": 3") && !raw.contains("\"version\":3") {
                    loaded.save_to_default_path();
                }
                loaded
            }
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
