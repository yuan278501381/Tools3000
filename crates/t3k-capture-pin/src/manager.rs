//! 贴图实例池、分组管理与网格排布 (`PinGridLayout`)、有界后悔药回收站 (`PinRecycleBin`)、
//! 原子会话持久化 (`PinSessionStore`)、热冷分级内存治理 (`PinMemoryGovernor`)、
//! F3 Sidecar 无水印还原协调与 `FeatureModule` 注册。

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_capture_markup::{
    MarkupElement, MarkupSidecarStore, PointI, decode_png_bytes_to_bgra, encode_image_png_bytes,
};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_system::{ImageBuf, PixelFormat, RectI};
use t3k_system::fs_atomic::{atomic_write_bytes, ensure_directory_safe_no_reparse};

use crate::constants::{
    PIN_FILTER_ALL_GROUPS, PIN_HOT_PIXEL_BUDGET_BYTES, PIN_MAX_GROUP_ID, PIN_MIN_GROUP_ID,
    PIN_RECYCLE_BIN_MAX_BYTES, PIN_RECYCLE_BIN_MAX_ITEMS, PIN_SESSION_MAX_PERSISTED_PINS,
    PIN_SESSION_SCHEMA_VERSION, PIN_UNGROUPED_ID,
};
#[cfg(feature = "full")]
use crate::gif_decoder::DecodedGifAnimation;
use crate::policy::PinBorderStyle;
#[cfg(feature = "full")]
use crate::policy::{flip_image_axis, rotate_image_orthogonal};

// ── 1. 热/冷分级无损压缩内存槽与内存治理器 (PinMemoryGovernor) ────────────────

/// 比特级无损冷热分级图像槽：支持热态 `ImageBuf` 与冷态内存极速 PNG 无损互转（省内存 85%~95%）。
#[derive(Debug, Clone, Default)]
pub struct PinLosslessImageSlot {
    hot: Option<ImageBuf>,
    compressed_png: Vec<u8>,
    width: u32,
    height: u32,
}

impl PinLosslessImageSlot {
    pub fn from_hot(img: ImageBuf) -> Self {
        let width = img.width();
        let height = img.height();
        Self {
            hot: Some(img),
            compressed_png: Vec::new(),
            width,
            height,
        }
    }

    pub fn from_compressed_png(png_bytes: Vec<u8>, width: u32, height: u32) -> Self {
        Self {
            hot: None,
            compressed_png: png_bytes,
            width,
            height,
        }
    }

    #[inline]
    pub fn is_cold(&self) -> bool {
        self.hot.is_none() && !self.compressed_png.is_empty()
    }

    #[inline]
    pub fn is_hot(&self) -> bool {
        self.hot.is_some()
    }

    #[inline]
    pub fn hot_bytes(&self) -> u64 {
        self.hot.as_ref().map(|b| b.as_bytes().len() as u64).unwrap_or(0)
    }

    #[inline]
    pub fn compressed_bytes(&self) -> u64 {
        self.compressed_png.len() as u64
    }

    #[inline]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// 将热态未压缩矩阵无损压入内存 PNG 并释放原像素缓冲，返回释放的热字节数。
    pub fn compress_to_cold(&mut self) -> Result<u64, String> {
        let Some(img) = self.hot.take() else {
            return Ok(0);
        };
        let freed = img.as_bytes().len() as u64;
        if self.compressed_png.is_empty() {
            self.compressed_png = encode_image_png_bytes(&img, png::Compression::Fast)?;
        }
        Ok(freed)
    }

    /// 确保热态矩阵就绪（冷态时按需瞬时无损解压还原）。
    pub fn materialize_hot(&mut self) -> Result<&ImageBuf, String> {
        if self.hot.is_none() {
            if self.compressed_png.is_empty() {
                return Err("image slot is empty".to_string());
            }
            let decoded = decode_png_bytes_to_bgra(&self.compressed_png)?;
            self.width = decoded.width();
            self.height = decoded.height();
            self.hot = Some(decoded);
        }
        self.hot
            .as_ref()
            .ok_or_else(|| "image slot materialization failed".to_string())
    }

    /// 获取无损 PNG 编码字节（热态按需编码，冷态零开销复用缓存）。
    pub fn export_png_bytes(&self) -> Result<Vec<u8>, String> {
        if !self.compressed_png.is_empty() {
            return Ok(self.compressed_png.clone());
        }
        let img = self
            .hot
            .as_ref()
            .ok_or_else(|| "image slot is empty".to_string())?;
        encode_image_png_bytes(img, png::Compression::Fast)
    }

    pub fn replace_hot(&mut self, img: ImageBuf) {
        self.width = img.width();
        self.height = img.height();
        self.hot = Some(img);
        self.compressed_png.clear();
    }
}

/// 贴图全局热/冷内存分级回收治理器。
#[derive(Debug, Clone)]
pub struct PinMemoryGovernor {
    pub hot_pixel_budget_bytes: u64,
}

impl Default for PinMemoryGovernor {
    fn default() -> Self {
        Self {
            hot_pixel_budget_bytes: PIN_HOT_PIXEL_BUDGET_BYTES,
        }
    }
}

impl PinMemoryGovernor {
    pub const fn with_budget(hot_pixel_budget_bytes: u64) -> Self {
        Self {
            hot_pixel_budget_bytes,
        }
    }

    /// 纯策略：判断超大巨图是否允许降级为轻量 LOD 纹理（`>= 16MP` 且 `scale <= 0.45`）。
    #[inline]
    pub const fn should_downscale_to_lod(orig_w: u32, orig_h: u32, scale: f32) -> bool {
        let pixels = (orig_w as u64) * (orig_h as u64);
        pixels >= 16_777_216 && scale > 0.05 && scale <= 0.45
    }

    /// 纯策略：判断是否延迟自动后台静默 OCR 预热（`> 2MP` / 超长图 / 活跃贴图 `> 6` 张）。
    #[inline]
    pub const fn should_defer_auto_ocr(width: u32, height: u32, active_pin_count: usize) -> bool {
        if width == 0 || height == 0 {
            return true;
        }
        if height > 2800 || (height > 2000 && (height as u64) * 2 > (width as u64) * 3) {
            return true;
        }
        ((width as u64) * (height as u64)) > 2_000_000 || active_pin_count > 6
    }

    /// 对贴图池执行热/冷分级内存回收：优先压缩折叠/隐藏贴图，再按最久未交互顺序将超出预算的热贴图降冷。
    /// 返回本次降冷压缩的贴图数量与释放的热字节总数。
    pub fn enforce_budget(&self, pins: &mut [PinWindow]) -> (usize, u64) {
        let mut total_hot: u64 = pins.iter().map(|p| p.hot_memory_bytes()).sum();
        if total_hot <= self.hot_pixel_budget_bytes {
            return (0, 0);
        }

        // 按优先级排序索引：隐藏/折叠优先，其次按 last_active_seq 升序（LRU 最久未交互优先）
        let mut order: Vec<usize> = (0..pins.len())
            .filter(|&i| pins[i].image_slot.is_hot())
            .collect();
        order.sort_by_key(|&i| {
            let p = &pins[i];
            let cold_priority = if !p.visible || p.collapsed { 0u8 } else { 1u8 };
            (cold_priority, p.last_active_seq)
        });

        let mut compressed_cnt = 0usize;
        let mut freed_bytes = 0u64;
        for idx in order {
            if total_hot <= self.hot_pixel_budget_bytes {
                break;
            }
            if let Ok(freed) = pins[idx].compress_to_cold()
                && freed > 0
            {
                total_hot = total_hot.saturating_sub(freed);
                freed_bytes = freed_bytes.saturating_add(freed);
                compressed_cnt += 1;
            }
        }
        (compressed_cnt, freed_bytes)
    }
}

// ── 2. PinWindow 贴图实例模型 ─────────────────────────────────────────────────

/// 单张贴图完整状态实例。
#[derive(Debug, Clone)]
pub struct PinWindow {
    pub id: u64,
    pub session_id: String,
    pub rect: RectI,
    pub orig_width: u32,
    pub orig_height: u32,
    pub scale: f32,
    pub opacity: f32,
    pub group_id: i32,
    pub visible: bool,
    pub collapsed: bool,
    pub saved_unfolded_rect: Option<RectI>,
    pub always_on_top: bool,
    pub click_through: bool,
    pub show_shadow: bool,
    pub show_border: bool,
    pub force_border_override: bool,
    pub border_style: PinBorderStyle,
    pub inverted: bool,
    pub grayscale: bool,
    pub card_corner_radius: f32,
    pub note: String,
    pub source_text: String,
    pub gif_path: Option<PathBuf>,
    #[cfg(feature = "full")]
    pub gif_animation: Option<DecodedGifAnimation>,
    pub image_slot: PinLosslessImageSlot,
    /// 可编辑干净底图（来自截图或 F3 Sidecar 离线还原，用于无损再标注）。
    pub clean_base_slot: Option<PinLosslessImageSlot>,
    /// 非破坏性矢量标注图层（来自截图或 F3 Sidecar 离线还原）。
    pub markup_elements: Vec<MarkupElement>,
    pub last_active_seq: u64,
}

impl PinWindow {
    pub fn new_image(id: u64, origin: PointI, image: ImageBuf, active_seq: u64) -> Self {
        let w = image.width();
        let h = image.height();
        Self {
            id,
            session_id: format!("pin_{id}"),
            rect: RectI::from_xywh(origin.x, origin.y, w as i32, h as i32),
            orig_width: w,
            orig_height: h,
            scale: 1.0,
            opacity: 1.0,
            group_id: PIN_UNGROUPED_ID,
            visible: true,
            collapsed: false,
            saved_unfolded_rect: None,
            always_on_top: true,
            click_through: false,
            show_shadow: true,
            show_border: true,
            force_border_override: false,
            border_style: PinBorderStyle::SoftGlow,
            inverted: false,
            grayscale: false,
            card_corner_radius: 0.0,
            note: String::new(),
            source_text: String::new(),
            gif_path: None,
            #[cfg(feature = "full")]
            gif_animation: None,
            image_slot: PinLosslessImageSlot::from_hot(image),
            clean_base_slot: None,
            markup_elements: Vec::new(),
            last_active_seq: active_seq,
        }
    }

    pub fn hot_memory_bytes(&self) -> u64 {
        let main = self.image_slot.hot_bytes();
        let clean = self
            .clean_base_slot
            .as_ref()
            .map(|s| s.hot_bytes())
            .unwrap_or(0);
        main.saturating_add(clean)
    }

    pub fn compress_to_cold(&mut self) -> Result<u64, String> {
        let mut freed = self.image_slot.compress_to_cold()?;
        if let Some(clean) = &mut self.clean_base_slot {
            freed = freed.saturating_add(clean.compress_to_cold()?);
        }
        Ok(freed)
    }

    /// 执行正交旋转（90 / 180 / 270 度）并同步更新原图尺寸与窗口外框。
    #[cfg(feature = "full")]
    pub fn rotate(&mut self, angle_deg: i32) -> Result<(), String> {
        let hot = self.image_slot.materialize_hot()?.clone();
        let rotated = rotate_image_orthogonal(&hot, angle_deg)
            .ok_or_else(|| "invalid rotation angle".to_string())?;
        self.orig_width = rotated.width();
        self.orig_height = rotated.height();
        let new_w = ((self.orig_width as f32) * self.scale).round().max(1.0) as i32;
        let new_h = ((self.orig_height as f32) * self.scale).round().max(1.0) as i32;
        let cx = self.rect.left + self.rect.width() / 2;
        let cy = self.rect.top + self.rect.height() / 2;
        self.rect = RectI::from_xywh(cx - new_w / 2, cy - new_h / 2, new_w, new_h);
        self.image_slot.replace_hot(rotated);
        Ok(())
    }

    /// 执行水平或垂直镜像翻转。
    #[cfg(feature = "full")]
    pub fn flip(&mut self, horizontal: bool) -> Result<(), String> {
        let hot = self.image_slot.materialize_hot()?.clone();
        let flipped = flip_image_axis(&hot, horizontal)
            .ok_or_else(|| "flip image failed".to_string())?;
        self.image_slot.replace_hot(flipped);
        Ok(())
    }
}

// ── 3. PinGroupManager & PinGridLayout：分组管理、显隐、对齐与自适应网格排布 ────

/// 12 色高辨识度宝石色调色板 (SSOT — 与前端 `PIN_GROUP_PRESET_COLORS` / `DEFAULT_PIN_GROUP_PRESETS` 1:1 对齐)。
pub const GROUP_PALETTE_HEXES: [&str; 12] = [
    "#0EA5E9", "#10B981", "#F59E0B", "#EC4899", "#8B5CF6", "#06B6D4", "#F97316", "#84CC16",
    "#6366F1", "#EF4444", "#14B8A6", "#D946EF",
];

/// 分组自定义元数据。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinGroupCustomMeta {
    pub custom_name: Option<String>,
    pub custom_color_hex: Option<String>,
}

/// 贴图对齐模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinAlignKind {
    Left,
    Top,
    Right,
    Bottom,
    HorizontalCenter,
    VerticalCenter,
}

/// 自适应网格平铺输入项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinGridItemInput {
    pub width: i32,
    pub height: i32,
    pub preserve_size: bool,
}

/// 纯算法：基于工作区尺寸计算最优 `(cols, rows)` 不重叠自适应网格平铺矩形 (`PinGridLayout`)。
pub fn compute_adaptive_pin_grid_tile_layout(
    work_area: RectI,
    items: &[PinGridItemInput],
    dpi_scale: f32,
    reserve_top_group_bar: bool,
) -> Vec<RectI> {
    let n = items.len();
    if n == 0 {
        return Vec::new();
    }
    let scale = dpi_scale.clamp(1.0, 4.0);
    let wa_w = work_area.width().max(1);
    let wa_h = work_area.height().max(1);

    let mut margin_x = (24.0 * scale).round() as i32;
    let mut margin_top = ((if reserve_top_group_bar { 58.0 } else { 24.0 }) * scale).round() as i32;
    let mut margin_bottom = (24.0 * scale).round() as i32;
    let gap = (14.0 * scale).round() as i32;

    if margin_x * 2 >= wa_w {
        margin_x = (wa_w / 16).max(0);
    }
    if margin_top + margin_bottom >= wa_h {
        margin_top = (wa_h / 16).max(0);
        margin_bottom = (wa_h / 16).max(0);
    }

    let area_left = work_area.left + margin_x;
    let area_top = work_area.top + margin_top;
    let avail_w = (wa_w - margin_x * 2).max(1);
    let avail_h = (wa_h - margin_top - margin_bottom).max(1);

    let fit_inside = |item: PinGridItemInput, cell_w: i32, cell_h: i32| -> (i32, i32) {
        let sw = item.width.max(1);
        let sh = item.height.max(1);
        if item.preserve_size {
            return (sw.clamp(1, cell_w), sh.clamp(1, cell_h));
        }
        let sx = cell_w as f64 / sw as f64;
        let sy = cell_h as f64 / sh as f64;
        let s = sx.min(sy).min(1.0);
        (
            ((sw as f64 * s).floor() as i32).clamp(1, cell_w),
            ((sh as f64 * s).floor() as i32).clamp(1, cell_h),
        )
    };

    let mut best_cols = 1usize;
    let mut best_gap = gap;
    let mut best_score = -1.0f64;

    for try_gap in [gap, 0] {
        if best_score >= 0.0 {
            break;
        }
        for cols in 1..=n {
            let rows = n.div_ceil(cols);
            let total_gx = (cols as i32 - 1) * try_gap;
            let total_gy = (rows as i32 - 1) * try_gap;
            if total_gx >= avail_w || total_gy >= avail_h {
                continue;
            }
            let cell_w = (avail_w - total_gx) / cols as i32;
            let cell_h = (avail_h - total_gy) / rows as i32;
            if cell_w < 1 || cell_h < 1 {
                continue;
            }
            let mut total_area = 0.0f64;
            for &it in items {
                let (tw, th) = fit_inside(it, cell_w, cell_h);
                total_area += (tw as f64) * (th as f64);
            }
            let empty_slots = (cols * rows - n) as f64;
            let cell_aspect = cell_w as f64 / cell_h as f64;
            let screen_aspect = avail_w as f64 / avail_h as f64;
            let aspect_penalty = (cell_aspect / screen_aspect.max(0.05)).max(0.05).ln().abs();
            let score = total_area - empty_slots * 8.0 - aspect_penalty * 4.0;
            if score > best_score {
                best_score = score;
                best_cols = cols;
                best_gap = try_gap;
            }
        }
    }
    if best_score < 0.0 {
        best_cols = (n as f64).sqrt().ceil() as usize;
        best_gap = 0;
    }

    let best_rows = n.div_ceil(best_cols);
    let cell_w = ((avail_w - (best_cols as i32 - 1) * best_gap) / best_cols as i32).max(1);
    let cell_h = ((avail_h - (best_rows as i32 - 1) * best_gap) / best_rows as i32).max(1);
    let grid_w = best_cols as i32 * cell_w + (best_cols as i32 - 1) * best_gap;
    let grid_h = best_rows as i32 * cell_h + (best_rows as i32 - 1) * best_gap;
    let origin_x = area_left + ((avail_w - grid_w) / 2).max(0);
    let origin_y = area_top + ((avail_h - grid_h) / 2).max(0);

    let mut out = Vec::with_capacity(n);
    for (idx, &item) in items.iter().enumerate() {
        let row = (idx / best_cols) as i32;
        let col = (idx % best_cols) as i32;
        let cx = origin_x + col * (cell_w + best_gap);
        let cy = origin_y + row * (cell_h + best_gap);
        let (tw, th) = fit_inside(item, cell_w, cell_h);
        out.push(RectI::from_xywh(
            cx + (cell_w - tw) / 2,
            cy + (cell_h - th) / 2,
            tw,
            th,
        ));
    }
    out
}

/// 贴图分组管理器（管理激活过滤器、全局隐藏、组名/宝石色板、分组显隐与对齐）。
#[derive(Debug, Clone)]
pub struct PinGroupManager {
    pub active_filter: i32,
    pub all_hidden: bool,
    pub custom_meta: HashMap<i32, PinGroupCustomMeta>,
}

impl Default for PinGroupManager {
    fn default() -> Self {
        Self {
            active_filter: PIN_FILTER_ALL_GROUPS,
            all_hidden: false,
            custom_meta: HashMap::new(),
        }
    }
}

impl PinGroupManager {
    #[inline]
    pub const fn normalize_group_id(group_id: i32) -> i32 {
        if group_id < PIN_MIN_GROUP_ID || group_id > PIN_MAX_GROUP_ID {
            PIN_UNGROUPED_ID
        } else {
            group_id
        }
    }

    #[inline]
    pub const fn normalize_filter(filter: i32) -> i32 {
        if filter == PIN_FILTER_ALL_GROUPS
            || filter == PIN_UNGROUPED_ID
            || (filter >= PIN_MIN_GROUP_ID && filter <= PIN_MAX_GROUP_ID)
        {
            filter
        } else {
            PIN_FILTER_ALL_GROUPS
        }
    }

    pub fn group_accent_hex(&self, group_id: i32) -> String {
        let gid = Self::normalize_group_id(group_id);
        if gid == PIN_UNGROUPED_ID {
            return "#64748B".to_string();
        }
        if let Some(meta) = self.custom_meta.get(&gid)
            && let Some(hex) = &meta.custom_color_hex
        {
            return hex.clone();
        }
        let slot = ((gid - 1) as usize) % GROUP_PALETTE_HEXES.len();
        GROUP_PALETTE_HEXES[slot].to_string()
    }

    pub fn set_group_name(&mut self, group_id: i32, name: Option<String>) -> bool {
        let gid = Self::normalize_group_id(group_id);
        if gid == PIN_UNGROUPED_ID {
            return false;
        }
        let entry = self.custom_meta.entry(gid).or_default();
        let cleaned = name
            .map(|s| s.trim().chars().take(24).collect::<String>())
            .filter(|s| !s.is_empty());
        entry.custom_name = cleaned;
        if entry.custom_name.is_none() && entry.custom_color_hex.is_none() {
            self.custom_meta.remove(&gid);
        }
        true
    }

    pub fn set_group_color(&mut self, group_id: i32, color_hex: Option<String>) -> bool {
        let gid = Self::normalize_group_id(group_id);
        if gid == PIN_UNGROUPED_ID {
            return false;
        }
        let entry = self.custom_meta.entry(gid).or_default();
        let cleaned = color_hex
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        entry.custom_color_hex = cleaned;
        if entry.custom_name.is_none() && entry.custom_color_hex.is_none() {
            self.custom_meta.remove(&gid);
        }
        true
    }

    pub fn reset_group_meta(&mut self, group_id: i32) -> bool {
        let gid = Self::normalize_group_id(group_id);
        if gid == PIN_UNGROUPED_ID {
            return false;
        }
        self.custom_meta.remove(&gid).is_some()
    }

    pub fn reset_all_group_meta(&mut self) -> bool {
        let had = !self.custom_meta.is_empty();
        self.custom_meta.clear();
        had
    }

    pub fn has_group_customization(&self, group_id: i32) -> bool {
        let gid = Self::normalize_group_id(group_id);
        self.custom_meta.get(&gid).is_some_and(|m| {
            m.custom_name.as_deref().is_some_and(|s| !s.is_empty())
                || m.custom_color_hex.as_deref().is_some_and(|s| !s.is_empty())
        })
    }

    pub fn group_display_name(&self, group_id: i32, default_label: &str) -> String {
        let gid = Self::normalize_group_id(group_id);
        if let Some(meta) = self.custom_meta.get(&gid)
            && let Some(ref custom) = meta.custom_name
            && !custom.trim().is_empty()
        {
            return custom.clone();
        }
        default_label.to_string()
    }

    /// 判断某贴图在当前 `all_hidden` + `active_filter` 下是否应该可见。
    #[inline]
    pub const fn should_pin_be_visible(&self, pin_group_id: i32) -> bool {
        if self.all_hidden {
            return false;
        }
        self.active_filter == PIN_FILTER_ALL_GROUPS || self.active_filter == pin_group_id
    }

    /// 同步刷新全部贴图可见性（返回当前可见张数）。
    pub fn sync_visibility(&self, pins: &mut [PinWindow]) -> usize {
        let mut visible_count = 0usize;
        for pin in pins {
            pin.visible = self.should_pin_be_visible(pin.group_id);
            if pin.visible {
                visible_count += 1;
            }
        }
        visible_count
    }

    /// 对当前可见贴图执行对齐排布。
    pub fn align_visible_pins(pins: &mut [PinWindow], kind: PinAlignKind) {
        let indices: Vec<usize> = pins
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.visible.then_some(i))
            .collect();
        if indices.len() < 2 {
            return;
        }
        let anchor = match kind {
            PinAlignKind::Left => indices.iter().map(|&i| pins[i].rect.left).min().unwrap(),
            PinAlignKind::Top => indices.iter().map(|&i| pins[i].rect.top).min().unwrap(),
            PinAlignKind::Right => indices.iter().map(|&i| pins[i].rect.right).max().unwrap(),
            PinAlignKind::Bottom => indices.iter().map(|&i| pins[i].rect.bottom).max().unwrap(),
            PinAlignKind::HorizontalCenter => {
                let sum: i64 = indices
                    .iter()
                    .map(|&i| (pins[i].rect.left + pins[i].rect.right) as i64 / 2)
                    .sum();
                (sum / indices.len() as i64) as i32
            }
            PinAlignKind::VerticalCenter => {
                let sum: i64 = indices
                    .iter()
                    .map(|&i| (pins[i].rect.top + pins[i].rect.bottom) as i64 / 2)
                    .sum();
                (sum / indices.len() as i64) as i32
            }
        };
        for idx in indices {
            let r = pins[idx].rect;
            let w = r.width();
            let h = r.height();
            pins[idx].rect = match kind {
                PinAlignKind::Left => RectI::from_xywh(anchor, r.top, w, h),
                PinAlignKind::Top => RectI::from_xywh(r.left, anchor, w, h),
                PinAlignKind::Right => RectI::from_xywh(anchor - w, r.top, w, h),
                PinAlignKind::Bottom => RectI::from_xywh(r.left, anchor - h, w, h),
                PinAlignKind::HorizontalCenter => RectI::from_xywh(anchor - w / 2, r.top, w, h),
                PinAlignKind::VerticalCenter => RectI::from_xywh(r.left, anchor - h / 2, w, h),
            };
        }
    }
}

// ── 4. PinRecycleBin：关闭贴图有界后悔药回收栈 ────────────────────────────────

/// 关闭贴图时的可还原完整快照。
#[derive(Debug, Clone)]
pub struct ClosedPinSnapshot {
    pub compressed_image_png: Vec<u8>,
    pub compressed_clean_base_png: Vec<u8>,
    pub markup_elements: Vec<MarkupElement>,
    pub source_text: String,
    pub note: String,
    pub gif_path: Option<PathBuf>,
    pub rect: RectI,
    pub orig_width: u32,
    pub orig_height: u32,
    pub scale: f32,
    pub opacity: f32,
    pub card_corner_radius: f32,
    pub inverted: bool,
    pub grayscale: bool,
    pub show_shadow: bool,
    pub show_border: bool,
    pub group_id: i32,
}

impl ClosedPinSnapshot {
    pub fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.compressed_image_png.len()
            + self.compressed_clean_base_png.len()
            + self.source_text.len()
            + self.note.len()
            + self.markup_elements.len() * std::mem::size_of::<MarkupElement>()
    }

    pub fn has_restorable_payload(&self) -> bool {
        !self.compressed_image_png.is_empty() || self.gif_path.is_some()
    }
}

/// 线程安全有界贴图后悔药回收栈（LIFO 恢复最新、FIFO 淘汰最旧，默认 10 张 / 64 MiB）。
#[derive(Debug)]
pub struct PinRecycleBin {
    max_items: usize,
    max_bytes: usize,
    total_bytes: usize,
    entries: VecDeque<ClosedPinSnapshot>,
}

impl Default for PinRecycleBin {
    fn default() -> Self {
        Self::new(PIN_RECYCLE_BIN_MAX_ITEMS, PIN_RECYCLE_BIN_MAX_BYTES)
    }
}

impl PinRecycleBin {
    pub fn new(max_items: usize, max_bytes: usize) -> Self {
        Self {
            max_items,
            max_bytes,
            total_bytes: 0,
            entries: VecDeque::new(),
        }
    }

    pub fn push(&mut self, snap: ClosedPinSnapshot) {
        if !snap.has_restorable_payload() {
            return;
        }
        let bytes = snap.approx_bytes();
        if self.max_items == 0 || self.max_bytes == 0 || bytes > self.max_bytes {
            return;
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_items || self.total_bytes + bytes > self.max_bytes)
        {
            if let Some(evicted) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.approx_bytes());
            }
        }
        self.total_bytes += bytes;
        self.entries.push_back(snap);
    }

    pub fn pop_latest(&mut self) -> Option<ClosedPinSnapshot> {
        let latest = self.entries.pop_back()?;
        self.total_bytes = self.total_bytes.saturating_sub(latest.approx_bytes());
        Some(latest)
    }

    #[inline]
    pub fn count(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

// ── 5. PinSessionStore：原子会话持久化、孤儿清理与多屏钳位 ────────────────────

#[inline]
const fn default_pin_session_dpi() -> u32 {
    96
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinSessionRecord {
    pub id: String,
    pub media_file: String,
    pub rect: RectI,
    pub orig_width: u32,
    pub orig_height: u32,
    pub scale: f32,
    pub opacity: f32,
    pub group_id: i32,
    pub collapsed: bool,
    pub always_on_top: bool,
    pub click_through: bool,
    pub show_shadow: bool,
    pub show_border: bool,
    pub inverted: bool,
    pub grayscale: bool,
    pub note: String,
    pub source_text: String,
    #[serde(default = "default_pin_session_dpi")]
    pub dpi: u32,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub sidecar_key: String,
    #[serde(default)]
    pub clipboard_item_id: u64,
    #[serde(default)]
    pub content_hash: String,
    #[serde(default)]
    pub rotation_deg: i32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub translate_mode: String,
    #[serde(default)]
    pub translate_target_lang: String,
}

impl Default for PinSessionRecord {
    fn default() -> Self {
        Self {
            id: String::new(),
            media_file: String::new(),
            rect: RectI::default(),
            orig_width: 0,
            orig_height: 0,
            scale: 1.0,
            opacity: 1.0,
            group_id: 0,
            collapsed: false,
            always_on_top: true,
            click_through: false,
            show_shadow: true,
            show_border: true,
            inverted: false,
            grayscale: false,
            note: String::new(),
            source_text: String::new(),
            dpi: default_pin_session_dpi(),
            locked: false,
            sidecar_key: String::new(),
            clipboard_item_id: 0,
            content_hash: String::new(),
            rotation_deg: 0,
            flip_h: false,
            flip_v: false,
            translate_mode: String::new(),
            translate_target_lang: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinSessionDocument {
    pub schema_version: u32,
    pub active_group_filter: i32,
    pub all_hidden: bool,
    pub items: Vec<PinSessionRecord>,
}

#[derive(Debug, Clone)]
pub struct LoadedPinSession {
    pub document: PinSessionDocument,
    pub items: Vec<(PinSessionRecord, ImageBuf)>,
}

/// 跨进程（如 P1 `OverlaySessionLedger`）直传原始 BGRA 缓冲的会话持久化条目。
#[derive(Debug, Clone)]
pub struct PinSessionRawEntry {
    pub record: PinSessionRecord,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bgra_pixels: Vec<u8>,
}

/// 原子贴图会话存储引擎。
pub struct PinSessionStore {
    session_dir: PathBuf,
}

impl PinSessionStore {
    pub fn new(session_dir: PathBuf) -> Self {
        Self { session_dir }
    }

    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }

    /// 校验媒体文件名严格符合安全白名单（仅 `pin_[a-zA-Z0-9_]+.(png|gif)`，彻底杜绝路径穿越）。
    pub fn is_safe_media_file_name(name: &str) -> bool {
        if !name.starts_with("pin_") || name.contains('/') || name.contains('\\') || name.contains("..") {
            return false;
        }
        let stem = if let Some(s) = name.strip_suffix(".png") {
            s
        } else if let Some(s) = name.strip_suffix(".gif") {
            s
        } else {
            return false;
        };
        stem.len() > 4 && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }

    /// 多屏安全坐标钳位：若原矩形已在任一可用显示器内具备足够拖拽可见区则保持原位，否则夹回最近工作区。
    pub fn clamp_rect_to_available_monitors(
        raw: RectI,
        monitor_work_areas: &[RectI],
        primary_work_area: RectI,
    ) -> RectI {
        let w = raw.width().max(1);
        let h = raw.height().max(1);
        let min_vis = 32;
        for &wa in monitor_work_areas {
            if !wa.is_valid() {
                continue;
            }
            let il = raw.left.max(wa.left);
            let it = raw.top.max(wa.top);
            let ir = raw.right.min(wa.right);
            let ib = raw.bottom.min(wa.bottom);
            if (ir - il) >= min_vis.min(w) && (ib - it) >= min_vis.min(h) {
                return raw;
            }
        }
        // 选择几何中心距离最近的可用工作区，缺省回退主屏工作区
        let cx = raw.left + w / 2;
        let cy = raw.top + h / 2;
        let target = monitor_work_areas
            .iter()
            .copied()
            .filter(|wa| wa.is_valid())
            .min_by_key(|wa| {
                let wx = wa.left + wa.width() / 2;
                let wy = wa.top + wa.height() / 2;
                (cx as i64 - wx as i64).pow(2) + (cy as i64 - wy as i64).pow(2)
            })
            .unwrap_or(primary_work_area);
        if !target.is_valid() {
            return raw;
        }
        let clamped_x = if target.width() >= w {
            raw.left.clamp(target.left, target.right - w)
        } else {
            target.left
        };
        let clamped_y = if target.height() >= h {
            raw.top.clamp(target.top, target.bottom - h)
        } else {
            target.top
        };
        RectI::from_xywh(clamped_x, clamped_y, w, h)
    }

    /// 原子保存当前全部贴图会话并清理目录内不再被引用的孤儿 `pin_*` 媒体文件。
    pub fn save_session(
        &self,
        pins: &[PinWindow],
        groups: &PinGroupManager,
    ) -> Result<usize, String> {
        let mut entries = Vec::with_capacity(pins.len().min(PIN_SESSION_MAX_PERSISTED_PINS));
        for pin in pins.iter().take(PIN_SESSION_MAX_PERSISTED_PINS) {
            let png_bytes = pin.image_slot.export_png_bytes()?;
            let rec = PinSessionRecord {
                id: pin.session_id.clone(),
                media_file: String::new(),
                rect: pin.rect,
                orig_width: pin.orig_width,
                orig_height: pin.orig_height,
                scale: pin.scale,
                opacity: pin.opacity,
                group_id: pin.group_id,
                collapsed: pin.collapsed,
                always_on_top: pin.always_on_top,
                click_through: pin.click_through,
                show_shadow: pin.show_shadow,
                show_border: pin.show_border,
                inverted: pin.inverted,
                grayscale: pin.grayscale,
                note: pin.note.clone(),
                source_text: pin.source_text.clone(),
                dpi: 96,
                locked: false,
                sidecar_key: String::new(),
                clipboard_item_id: 0,
                content_hash: String::new(),
                rotation_deg: 0,
                flip_h: false,
                flip_v: false,
                translate_mode: String::new(),
                translate_target_lang: String::new(),
            };
            entries.push((rec, png_bytes));
        }
        self.save_encoded_entries(&entries, groups.active_filter, groups.all_hidden)
    }

    /// 供 P1 `OverlaySessionLedger` 或 P3 `PinHostRegistry` 直接传入贴图元数据与 BGRA 图像进行原子会话落盘。
    pub fn save_session_entries(
        &self,
        entries: &[(PinSessionRecord, ImageBuf)],
        active_group_filter: i32,
        all_hidden: bool,
    ) -> Result<usize, String> {
        let mut encoded = Vec::with_capacity(entries.len().min(PIN_SESSION_MAX_PERSISTED_PINS));
        for (rec, img) in entries.iter().take(PIN_SESSION_MAX_PERSISTED_PINS) {
            let png_bytes = encode_image_png_bytes(img, png::Compression::Fast)?;
            encoded.push((rec.clone(), png_bytes));
        }
        self.save_encoded_entries(&encoded, active_group_filter, all_hidden)
    }

    /// 供 P1 `OverlaySessionLedger` 直接从 BGRA SHM 原始像素切片进行原子会话落盘（无需额外图像库依赖）。
    pub fn save_raw_bgra_entries(
        &self,
        entries: &[PinSessionRawEntry],
        active_group_filter: i32,
        all_hidden: bool,
    ) -> Result<usize, String> {
        let mut encoded = Vec::with_capacity(entries.len().min(PIN_SESSION_MAX_PERSISTED_PINS));
        for item in entries.iter().take(PIN_SESSION_MAX_PERSISTED_PINS) {
            if item.width == 0 || item.height == 0 {
                continue;
            }
            let min_stride = (item.width as usize).saturating_mul(4);
            let stride = (item.stride as usize).max(min_stride);
            let expected = stride.saturating_mul(item.height as usize);
            if item.bgra_pixels.len() < expected {
                continue;
            }
            let mut img = ImageBuf::new_zeroed(item.width, item.height, PixelFormat::Bgra8Straight)
                .ok_or_else(|| "alloc ImageBuf for session persist failed".to_string())?;
            let dst_stride = img.stride();
            let dst = img.as_bytes_mut();
            for row in 0..(item.height as usize) {
                let s_off = row * stride;
                let d_off = row * dst_stride;
                dst[d_off..d_off + min_stride]
                    .copy_from_slice(&item.bgra_pixels[s_off..s_off + min_stride]);
            }
            let png_bytes = encode_image_png_bytes(&img, png::Compression::Fast)?;
            encoded.push((item.record.clone(), png_bytes));
        }
        self.save_encoded_entries(&encoded, active_group_filter, all_hidden)
    }

    /// 供 P1 `OverlaySessionLedger` 加载持久化的贴图会话为原始 BGRA 像素缓冲并执行多屏工作区安全钳位。
    pub fn load_raw_bgra_session(
        &self,
        monitor_work_areas: &[RectI],
        primary_work_area: RectI,
    ) -> Result<Option<(PinSessionDocument, Vec<PinSessionRawEntry>)>, String> {
        let Some(loaded) = self.load_session(monitor_work_areas, primary_work_area)? else {
            return Ok(None);
        };
        let mut raw_items = Vec::with_capacity(loaded.items.len());
        for (rec, img) in loaded.items {
            raw_items.push(PinSessionRawEntry {
                record: rec,
                width: img.width(),
                height: img.height(),
                stride: img.stride() as u32,
                bgra_pixels: img.as_bytes().to_vec(),
            });
        }
        Ok(Some((loaded.document, raw_items)))
    }

    /// 检查磁盘是否存在可恢复的贴图会话文档。
    pub fn has_persisted_session(&self) -> bool {
        self.session_dir.join("session.json").is_file()
    }

    /// 清空当前会话并删除所有孤儿媒体文件（无任何残留）。
    pub fn clear_session(&self) -> Result<(), String> {
        self.save_encoded_entries(&[], -1, false)?;
        Ok(())
    }

    fn save_encoded_entries(
        &self,
        entries: &[(PinSessionRecord, Vec<u8>)],
        active_group_filter: i32,
        all_hidden: bool,
    ) -> Result<usize, String> {
        ensure_directory_safe_no_reparse(&self.session_dir)
            .map_err(|e| format!("prepare pin session dir failed: {e}"))?;

        let mut records = Vec::new();
        let mut live_media_files = HashSet::new();

        for (raw_rec, png_bytes) in entries.iter().take(PIN_SESSION_MAX_PERSISTED_PINS) {
            let safe_id: String = raw_rec
                .id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let media_file = format!("pin_{safe_id}_v1.png");
            if !Self::is_safe_media_file_name(&media_file) {
                continue;
            }
            let media_path = self.session_dir.join(&media_file);
            atomic_write_bytes(&media_path, png_bytes, true)
                .map_err(|e| format!("atomic write pin media failed: {e}"))?;
            live_media_files.insert(media_file.clone());

            let mut rec = raw_rec.clone();
            rec.media_file = media_file;
            records.push(rec);
        }

        let doc = PinSessionDocument {
            schema_version: PIN_SESSION_SCHEMA_VERSION,
            active_group_filter,
            all_hidden,
            items: records,
        };
        let json_bytes =
            serde_json::to_vec_pretty(&doc).map_err(|e| format!("serialize session json failed: {e}"))?;
        let session_path = self.session_dir.join("session.json");
        atomic_write_bytes(&session_path, &json_bytes, true)
            .map_err(|e| format!("atomic write session json failed: {e}"))?;

        // 清理不再被引用的孤儿 pin_* 媒体文件
        if let Ok(dir_entries) = fs::read_dir(&self.session_dir) {
            for ent in dir_entries.flatten() {
                let p = ent.path();
                let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if fname.starts_with("pin_") && !live_media_files.contains(fname) {
                    let _ = fs::remove_file(&p);
                }
            }
        }
        Ok(doc.items.len())
    }

    /// 原子加载贴图会话并对坐标执行多屏工作区安全钳位。
    pub fn load_session(
        &self,
        monitor_work_areas: &[RectI],
        primary_work_area: RectI,
    ) -> Result<Option<LoadedPinSession>, String> {
        let session_path = self.session_dir.join("session.json");
        if !session_path.exists() {
            return Ok(None);
        }
        let raw = fs::read(&session_path).map_err(|e| format!("read session json failed: {e}"))?;
        let doc: PinSessionDocument =
            serde_json::from_slice(&raw).map_err(|e| format!("parse session json failed: {e}"))?;
        if doc.schema_version != PIN_SESSION_SCHEMA_VERSION {
            return Ok(None);
        }

        let mut loaded = Vec::new();
        for mut item in doc.items.clone() {
            if !Self::is_safe_media_file_name(&item.media_file) {
                continue;
            }
            let media_path = self.session_dir.join(&item.media_file);
            let Ok(bytes) = fs::read(&media_path) else {
                continue;
            };
            let Ok(img) = decode_png_bytes_to_bgra(&bytes) else {
                continue;
            };
            item.rect = Self::clamp_rect_to_available_monitors(
                item.rect,
                monitor_work_areas,
                primary_work_area,
            );
            loaded.push((item, img));
        }
        Ok(Some(LoadedPinSession {
            document: doc,
            items: loaded,
        }))
    }
}

// ── 6. PinManager：贴图全局统筹中枢 + F3 Sidecar 无水印还原 ────────────────────

/// F3 贴图创建结果（显式告知是否命中了 `#464` Sidecar 离线无水印还原）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatedPinInfo {
    pub pin_id: u64,
    pub restored_from_sidecar: bool,
    pub restored_markup_count: usize,
}

/// 贴图管理器（统筹实例池、分组、回收站、热冷内存治理与 Sidecar 联动）。
pub struct PinManager {
    pins: Vec<PinWindow>,
    pub groups: PinGroupManager,
    pub recycle_bin: PinRecycleBin,
    pub memory_governor: PinMemoryGovernor,
    sidecar_store: Option<Arc<MarkupSidecarStore>>,
    next_pin_id: AtomicU64,
    active_seq: AtomicU64,
}

impl Default for PinManager {
    fn default() -> Self {
        Self::new(None)
    }
}

impl PinManager {
    pub fn new(sidecar_store: Option<Arc<MarkupSidecarStore>>) -> Self {
        Self {
            pins: Vec::new(),
            groups: PinGroupManager::default(),
            recycle_bin: PinRecycleBin::default(),
            memory_governor: PinMemoryGovernor::default(),
            sidecar_store,
            next_pin_id: AtomicU64::new(1),
            active_seq: AtomicU64::new(1),
        }
    }

    pub fn pins(&self) -> &[PinWindow] {
        &self.pins
    }

    pub fn pins_mut(&mut self) -> &mut [PinWindow] {
        &mut self.pins
    }

    pub fn get_pin(&self, pin_id: u64) -> Option<&PinWindow> {
        self.pins.iter().find(|p| p.id == pin_id)
    }

    pub fn get_pin_mut(&mut self, pin_id: u64) -> Option<&mut PinWindow> {
        let seq = self.active_seq.fetch_add(1, Ordering::AcqRel);
        let pin = self.pins.iter_mut().find(|p| p.id == pin_id)?;
        pin.last_active_seq = seq;
        Some(pin)
    }

    /// 创建新图像贴图：当绑定了 `MarkupSidecarStore` 时自动执行 F3 查 Sidecar 离线还原无水印合成图与可编辑矢量图层。
    pub fn create_pin_from_image(
        &mut self,
        origin: PointI,
        image: ImageBuf,
    ) -> CreatedPinInfo {
        let id = self.next_pin_id.fetch_add(1, Ordering::AcqRel);
        let seq = self.active_seq.fetch_add(1, Ordering::AcqRel);

        let mut restored_from_sidecar = false;
        let mut restored_markup_count = 0usize;

        #[cfg(feature = "full")]
        let pin = if let Some(store) = &self.sidecar_store
            && let Ok(Some(restored)) = store.restore_clean_pin_from_sidecar(&image)
        {
            restored_from_sidecar = true;
            restored_markup_count = restored.elements.len();
            let mut p = PinWindow::new_image(id, origin, restored.clean_rendered, seq);
            p.clean_base_slot = Some(PinLosslessImageSlot::from_hot(restored.clean_base));
            p.markup_elements = restored.elements;
            p
        } else {
            PinWindow::new_image(id, origin, image, seq)
        };
        #[cfg(not(feature = "full"))]
        let pin = {
            let _ = (&self.sidecar_store, &mut restored_from_sidecar, &mut restored_markup_count);
            PinWindow::new_image(id, origin, image, seq)
        };

        self.pins.push(pin);
        let _ = self.memory_governor.enforce_budget(&mut self.pins);
        CreatedPinInfo {
            pin_id: id,
            restored_from_sidecar,
            restored_markup_count,
        }
    }

    /// 关闭指定贴图并自动压入 `PinRecycleBin` 后悔药回收栈。
    pub fn close_pin(&mut self, pin_id: u64) -> bool {
        let Some(pos) = self.pins.iter().position(|p| p.id == pin_id) else {
            return false;
        };
        let pin = self.pins.remove(pos);
        if let Ok(png) = pin.image_slot.export_png_bytes() {
            let clean_png = pin
                .clean_base_slot
                .as_ref()
                .and_then(|s| s.export_png_bytes().ok())
                .unwrap_or_default();
            self.recycle_bin.push(ClosedPinSnapshot {
                compressed_image_png: png,
                compressed_clean_base_png: clean_png,
                markup_elements: pin.markup_elements,
                source_text: pin.source_text,
                note: pin.note,
                gif_path: pin.gif_path,
                rect: pin.rect,
                orig_width: pin.orig_width,
                orig_height: pin.orig_height,
                scale: pin.scale,
                opacity: pin.opacity,
                card_corner_radius: pin.card_corner_radius,
                inverted: pin.inverted,
                grayscale: pin.grayscale,
                show_shadow: pin.show_shadow,
                show_border: pin.show_border,
                group_id: pin.group_id,
            });
        }
        true
    }

    /// 关闭全部贴图（逐张压入有界回收栈）。
    pub fn close_all(&mut self) -> usize {
        let ids: Vec<u64> = self.pins.iter().map(|p| p.id).collect();
        let mut closed = 0usize;
        for id in ids {
            if self.close_pin(id) {
                closed += 1;
            }
        }
        closed
    }

    /// 后悔药恢复最近关闭的一张贴图（完整恢复坐标、缩放、透明度、分组、备注、干净底图与矢量标注）。
    pub fn restore_last_closed(&mut self) -> Result<Option<u64>, String> {
        let Some(snap) = self.recycle_bin.pop_latest() else {
            return Ok(None);
        };
        let img = decode_png_bytes_to_bgra(&snap.compressed_image_png)?;
        let id = self.next_pin_id.fetch_add(1, Ordering::AcqRel);
        let seq = self.active_seq.fetch_add(1, Ordering::AcqRel);
        let mut pin = PinWindow::new_image(id, PointI::new(snap.rect.left, snap.rect.top), img, seq);
        pin.rect = snap.rect;
        pin.orig_width = snap.orig_width;
        pin.orig_height = snap.orig_height;
        pin.scale = snap.scale;
        pin.opacity = snap.opacity;
        pin.card_corner_radius = snap.card_corner_radius;
        pin.inverted = snap.inverted;
        pin.grayscale = snap.grayscale;
        pin.show_shadow = snap.show_shadow;
        pin.show_border = snap.show_border;
        pin.group_id = snap.group_id;
        pin.note = snap.note;
        pin.source_text = snap.source_text;
        pin.gif_path = snap.gif_path;
        pin.markup_elements = snap.markup_elements;
        if !snap.compressed_clean_base_png.is_empty() {
            pin.clean_base_slot = Some(PinLosslessImageSlot::from_compressed_png(
                snap.compressed_clean_base_png,
                snap.orig_width,
                snap.orig_height,
            ));
        }
        pin.visible = self.groups.should_pin_be_visible(pin.group_id);
        self.pins.push(pin);
        Ok(Some(id))
    }

    /// 分配贴图到指定分组（0 为未分组，1..=32 为命名分组）并同步可见性。
    pub fn assign_group(&mut self, pin_id: u64, group_id: i32) -> bool {
        let norm = PinGroupManager::normalize_group_id(group_id);
        let visible = self.groups.should_pin_be_visible(norm);
        let Some(pin) = self.pins.iter_mut().find(|p| p.id == pin_id) else {
            return false;
        };
        pin.group_id = norm;
        pin.visible = visible;
        true
    }

    /// 切换全局分组过滤并刷新可见性。
    pub fn set_group_filter(&mut self, filter: i32) -> usize {
        self.groups.active_filter = PinGroupManager::normalize_filter(filter);
        self.groups.sync_visibility(&mut self.pins)
    }

    /// 一键切换全部贴图显隐。
    pub fn toggle_visibility_all(&mut self) -> bool {
        self.groups.all_hidden = !self.groups.all_hidden;
        self.groups.sync_visibility(&mut self.pins);
        !self.groups.all_hidden
    }

    /// 显式设置全部贴图隐藏状态（返回设置后的可见布尔值 `!all_hidden`）。
    pub fn set_all_hidden(&mut self, hidden: bool) -> bool {
        self.groups.all_hidden = hidden;
        self.groups.sync_visibility(&mut self.pins);
        !self.groups.all_hidden
    }

    /// 查询下一个可用分组 ID（`1..=32` 首个未被活跃贴图或自定义组占用的最小 ID，全满回落 `32`）。
    pub fn next_available_group_id(&self) -> i32 {
        (PIN_MIN_GROUP_ID..=PIN_MAX_GROUP_ID)
            .find(|&gid| {
                !self.pins.iter().any(|p| p.group_id == gid)
                    && !self.groups.custom_meta.contains_key(&gid)
            })
            .unwrap_or(PIN_MAX_GROUP_ID)
    }

    /// 在 `PinGroupManager` 中预占下一个可用分组槽位并返回分配的分组 ID（`1..=32`）。
    pub fn create_new_group(&mut self) -> i32 {
        let gid = self.next_available_group_id();
        self.groups.custom_meta.entry(gid).or_default();
        gid
    }

    /// 将所有未分组贴图（`group_id <= 0`）批量归入同一空闲/新建分组，返回 `(group_id, moved_count)`。
    pub fn auto_group_ungrouped(&mut self) -> (i32, usize) {
        let has_ungrouped = self.pins.iter().any(|p| p.group_id <= PIN_UNGROUPED_ID);
        if !has_ungrouped {
            return (0, 0);
        }
        let gid = self.next_available_group_id();
        let mut count = 0usize;
        for p in &mut self.pins {
            if p.group_id <= PIN_UNGROUPED_ID {
                p.group_id = gid;
                p.visible = self.groups.should_pin_be_visible(gid);
                count += 1;
            }
        }
        (gid, count)
    }

    /// 解散指定分组：组内贴图退回未分组、清理该组自定义元数据并在必要时重置过滤器，返回受影响张数。
    pub fn dissolve_group(&mut self, group_id: i32) -> usize {
        let gid = PinGroupManager::normalize_group_id(group_id);
        if gid == PIN_UNGROUPED_ID {
            return 0;
        }
        let mut affected = 0usize;
        for p in &mut self.pins {
            if p.group_id == gid {
                p.group_id = PIN_UNGROUPED_ID;
                affected += 1;
            }
        }
        if self.groups.active_filter == gid {
            self.groups.active_filter = PIN_FILTER_ALL_GROUPS;
        }
        self.groups.custom_meta.remove(&gid);
        self.groups.sync_visibility(&mut self.pins);
        affected
    }

    /// 关闭指定分组内的全部贴图（入回收站以便撤销），返回关闭张数。
    pub fn close_group(&mut self, group_id: i32) -> usize {
        let gid = PinGroupManager::normalize_group_id(group_id);
        if gid == PIN_UNGROUPED_ID {
            return 0;
        }
        let ids: Vec<u64> = self
            .pins
            .iter()
            .filter(|p| p.group_id == gid)
            .map(|p| p.id)
            .collect();
        let mut closed = 0usize;
        for id in ids {
            if self.close_pin(id) {
                closed += 1;
            }
        }
        closed
    }

    /// 对指定分组内的贴图执行 `PinGridLayout` 不重叠自适应网格排布（全部隐藏态仍返回 0）。
    pub fn arrange_group(
        &mut self,
        group_id: i32,
        work_area: RectI,
        dpi_scale: f32,
        reserve_top_group_bar: bool,
    ) -> usize {
        if self.groups.all_hidden {
            return 0;
        }
        let target_gid = if group_id == PIN_FILTER_ALL_GROUPS {
            return self.arrange_visible_grid(work_area, dpi_scale, reserve_top_group_bar);
        } else {
            PinGroupManager::normalize_group_id(group_id)
        };
        let indices: Vec<usize> = self
            .pins
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (p.group_id == target_gid).then_some(i))
            .collect();
        if indices.is_empty() {
            return 0;
        }
        let inputs: Vec<PinGridItemInput> = indices
            .iter()
            .map(|&i| {
                let p = &self.pins[i];
                PinGridItemInput {
                    width: if p.collapsed {
                        p.rect.width()
                    } else {
                        p.orig_width as i32
                    },
                    height: if p.collapsed {
                        p.rect.height()
                    } else {
                        p.orig_height as i32
                    },
                    preserve_size: p.collapsed,
                }
            })
            .collect();
        let cells = compute_adaptive_pin_grid_tile_layout(
            work_area,
            &inputs,
            dpi_scale,
            reserve_top_group_bar,
        );
        for (&idx, &cell) in indices.iter().zip(cells.iter()) {
            let p = &mut self.pins[idx];
            p.rect = cell;
            if !p.collapsed && p.orig_width > 0 {
                p.scale = (cell.width() as f32 / p.orig_width as f32).clamp(0.1, 5.0);
            }
        }
        indices.len()
    }

    /// 对当前全部可见贴图应用 `PinGridLayout` 不重叠自适应网格排布。
    pub fn arrange_visible_grid(
        &mut self,
        work_area: RectI,
        dpi_scale: f32,
        reserve_top_group_bar: bool,
    ) -> usize {
        let visible_indices: Vec<usize> = self
            .pins
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.visible.then_some(i))
            .collect();
        if visible_indices.is_empty() {
            return 0;
        }
        let inputs: Vec<PinGridItemInput> = visible_indices
            .iter()
            .map(|&i| {
                let p = &self.pins[i];
                PinGridItemInput {
                    width: if p.collapsed {
                        p.rect.width()
                    } else {
                        p.orig_width as i32
                    },
                    height: if p.collapsed {
                        p.rect.height()
                    } else {
                        p.orig_height as i32
                    },
                    preserve_size: p.collapsed,
                }
            })
            .collect();
        let cells = compute_adaptive_pin_grid_tile_layout(
            work_area,
            &inputs,
            dpi_scale,
            reserve_top_group_bar,
        );
        for (&idx, &cell) in visible_indices.iter().zip(cells.iter()) {
            let p = &mut self.pins[idx];
            p.rect = cell;
            if !p.collapsed && p.orig_width > 0 {
                p.scale = (cell.width() as f32 / p.orig_width as f32).clamp(0.1, 5.0);
            }
        }
        visible_indices.len()
    }

    /// 触发热/冷内存分级回收。
    pub fn trim_hot_memory(&mut self) -> (usize, u64) {
        self.memory_governor.enforce_budget(&mut self.pins)
    }
}

// ── 7. CapturePinModule：FeatureModule 扩展注册 ──────────────────────────────

/// 桌面贴图 `FeatureModule` 接入实现（开放封闭原则，无任何反向依赖）。
pub struct CapturePinModule {
    manager: Arc<Mutex<PinManager>>,
}

impl CapturePinModule {
    pub fn new(manager: Arc<Mutex<PinManager>>) -> Self {
        Self { manager }
    }

    pub fn manager(&self) -> &Arc<Mutex<PinManager>> {
        &self.manager
    }
}

impl FeatureModule for CapturePinModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: "capture_pin".to_string(),
            i18n_namespace: "pin".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnHotkey,
            hotkeys: vec![
                HotkeySpec {
                    action_id: "pin.clipboard".to_string(),
                    default_shortcut: "F3".to_string(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "pin.toggleAll".to_string(),
                    default_shortcut: "Shift+F3".to_string(),
                    allow_in_fullscreen_default: false,
                },
            ],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/capture/pin".to_string(),
                schema_version: 1,
                defaults: json!({
                    "autoFit": true,
                    "edgeSnapPx": 6,
                    "foldThumbnailMode": "smart",
                    "toolbarTriggerMode": "hover"
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::PortableAndAtomicPersistence,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let mod_id = "capture_pin".to_string();

        // 1. pin.list
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.list", move |_req| {
                let g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let items: Vec<Value> = g
                    .pins()
                    .iter()
                    .map(|p| {
                        json!({
                            "id": p.id,
                            "groupId": p.group_id,
                            "visible": p.visible,
                            "collapsed": p.collapsed,
                            "scale": p.scale,
                            "opacity": p.opacity,
                            "note": p.note,
                            "markupCount": p.markup_elements.len(),
                            "rect": {
                                "left": p.rect.left,
                                "top": p.rect.top,
                                "right": p.rect.right,
                                "bottom": p.rect.bottom,
                            }
                        })
                    })
                    .collect();
                Ok(json!({ "items": items, "total": items.len() }))
            })?;
        }

        // 2. pin.close
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.close", move |req| {
                let id = req
                    .payload
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing u64 'id'"))?;
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let closed = g.close_pin(id);
                Ok(json!({ "closed": closed, "recycleBinCount": g.recycle_bin.count() }))
            })?;
        }

        // 3. pin.closeAll
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.closeAll", move |_req| {
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let count = g.close_all();
                Ok(json!({ "closedCount": count, "recycleBinCount": g.recycle_bin.count() }))
            })?;
        }

        // 4. pin.restoreLastClosed
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.restoreLastClosed", move |_req| {
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let restored = g
                    .restore_last_closed()
                    .map_err(|e| RpcError::new("INTERNAL_ERROR", e))?;
                Ok(json!({ "restoredPinId": restored, "remaining": g.recycle_bin.count() }))
            })?;
        }

        // 5. pin.toggleVisibilityAll
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.toggleVisibilityAll", move |_req| {
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let visible = g.toggle_visibility_all();
                Ok(json!({ "visible": visible }))
            })?;
        }

        // 6. pin.setGroupFilter
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.setGroupFilter", move |req| {
                let filter = req
                    .payload
                    .get("groupId")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing i64 'groupId'"))?
                    as i32;
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let visible_count = g.set_group_filter(filter);
                Ok(json!({
                    "activeFilter": g.groups.active_filter,
                    "visibleCount": visible_count,
                }))
            })?;
        }

        // 7. pin.assignGroup
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.assignGroup", move |req| {
                let id = req
                    .payload
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing u64 'id'"))?;
                let gid = req
                    .payload
                    .get("groupId")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing i64 'groupId'"))?
                    as i32;
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let updated = g.assign_group(id, gid);
                Ok(json!({ "updated": updated }))
            })?;
        }

        // 8. pin.arrangeGrid
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id.clone(), "pin.arrangeGrid", move |req| {
                let left = req.payload.get("left").and_then(Value::as_i64).unwrap_or(0) as i32;
                let top = req.payload.get("top").and_then(Value::as_i64).unwrap_or(0) as i32;
                let right = req
                    .payload
                    .get("right")
                    .and_then(Value::as_i64)
                    .unwrap_or(1920) as i32;
                let bottom = req
                    .payload
                    .get("bottom")
                    .and_then(Value::as_i64)
                    .unwrap_or(1040) as i32;
                let dpi = req
                    .payload
                    .get("dpiScale")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32;
                let mut g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let arranged = g.arrange_visible_grid(RectI::new(left, top, right, bottom), dpi, false);
                Ok(json!({ "arrangedCount": arranged }))
            })?;
        }

        // 9. pin.getStats
        {
            let mgr = Arc::clone(&self.manager);
            router.register_fn(mod_id, "pin.getStats", move |_req| {
                let g = mgr
                    .lock()
                    .map_err(|_| RpcError::new("INTERNAL_ERROR", "pin manager lock poisoned"))?;
                let hot_bytes: u64 = g.pins().iter().map(|p| p.hot_memory_bytes()).sum();
                let cold_count = g.pins().iter().filter(|p| p.image_slot.is_cold()).count();
                Ok(json!({
                    "activeCount": g.pins().len(),
                    "coldCompressedCount": cold_count,
                    "hotMemoryBytes": hot_bytes,
                    "recycleBinCount": g.recycle_bin.count(),
                    "recycleBinBytes": g.recycle_bin.total_bytes(),
                }))
            })?;
        }

        Ok(())
    }
}

/// 便捷工具：快速构造单色测试贴图图像（生产/测试均可用）。
pub fn make_solid_pin_image(width: u32, height: u32, bgra: [u8; 4]) -> Option<ImageBuf> {
    ImageBuf::filled_bgra(width, height, PixelFormat::Bgra8Straight, bgra)
}

#[cfg(test)]
mod group_ops_tests {
    use super::*;

    fn spawn_dummy_pin(mgr: &mut PinManager, group_id: i32) -> u64 {
        let img = make_solid_pin_image(120, 80, [10, 20, 30, 255]).unwrap();
        let info = mgr.create_pin_from_image(PointI::new(100, 100), img);
        if group_id > 0 {
            let _ = mgr.assign_group(info.pin_id, group_id);
        }
        info.pin_id
    }

    #[test]
    fn group_lifecycle_supports_1_to_32_auto_group_dissolve_arrange_and_close() {
        let mut mgr = PinManager::new(None);
        let p1 = spawn_dummy_pin(&mut mgr, 0);
        let p2 = spawn_dummy_pin(&mut mgr, 0);
        let p3 = spawn_dummy_pin(&mut mgr, 1);
        assert_eq!(mgr.next_available_group_id(), 2);

        let (gid, moved) = mgr.auto_group_ungrouped();
        assert_eq!(gid, 2);
        assert_eq!(moved, 2);
        assert_eq!(mgr.pins().iter().filter(|p| p.group_id == 2).count(), 2);

        let arranged = mgr.arrange_group(2, RectI::new(0, 0, 1920, 1040), 1.0, true);
        assert_eq!(arranged, 2);

        let _ = mgr.set_group_filter(2);
        assert_eq!(mgr.groups.active_filter, 2);
        assert_eq!(mgr.dissolve_group(2), 2);
        assert_eq!(mgr.groups.active_filter, PIN_FILTER_ALL_GROUPS);
        assert!(mgr.pins().iter().filter(|p| p.id == p1 || p.id == p2).all(|p| p.group_id == 0));

        assert!(!mgr.set_all_hidden(true));
        assert!(mgr.pins().iter().all(|p| !p.visible));
        assert!(mgr.set_all_hidden(false));
        assert!(mgr.pins().iter().all(|p| p.visible));

        assert_eq!(mgr.close_group(1), 1);
        assert!(!mgr.pins().iter().any(|p| p.id == p3));
        assert_eq!(mgr.recycle_bin.count(), 1);
    }

    #[test]
    fn next_available_group_id_reaches_32_and_clamps_when_full() {
        let mut mgr = PinManager::new(None);
        for g in 1..=32 {
            assert_eq!(mgr.create_new_group(), g);
        }
        assert_eq!(mgr.next_available_group_id(), 32);
        assert!(mgr.groups.reset_all_group_meta());
        assert_eq!(mgr.next_available_group_id(), 1);
    }
}
