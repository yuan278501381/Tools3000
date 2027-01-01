use super::*;

// ─────────────────────────────────────────────────────────────────────────────
// 自适应列宽计算与 1:1 手动拖拽列宽引擎
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedColumnLayout {
    pub columns: Vec<(TableColId, f32)>,
    pub table_total_width: f32,
    pub overflows_x: bool,
}

pub fn compute_resolved_column_widths(
    config: &SearchColumnsConfig,
    available_table_w: f32,
) -> ResolvedColumnLayout {
    let visible: Vec<TableColId> = if config.visible.is_empty() {
        vec![TableColId::Builtin(SearchColumn::Name)]
    } else {
        config.visible.clone()
    };

    // 预留 16px 悬浮圆角行左右内收 + 右端 28px 列设置按钮槽位
    let budget = (available_table_w - COLUMN_SETTINGS_BTN_W - 12.0).max(200.0);
    let mut widths: Vec<f32> = visible.iter().map(|c| config.width_for_col(c)).collect();
    let sum_base: f32 = widths.iter().sum();

    if config.auto_fit {
        if sum_base < budget - 0.5 {
            let extra = budget - sum_base;
            let flex_sum: f32 = visible.iter().map(|c| c.flex_weight()).sum();
            if flex_sum > 0.0 {
                for (idx, col) in visible.iter().enumerate() {
                    let weight = col.flex_weight();
                    if weight > 0.0 {
                        widths[idx] += extra * (weight / flex_sum);
                    }
                }
            } else if let Some(first) = widths.first_mut() {
                *first += extra;
            }
        } else if sum_base > budget + 0.5 {
            let mut remaining_deficit = sum_base - budget;
            for _ in 0..4 {
                if remaining_deficit <= 0.5 {
                    break;
                }
                let shrinkable_weight: f32 = visible
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| c.flex_weight() > 0.0 && widths[*i] > c.min_width() + 0.5)
                    .map(|(_, c)| c.flex_weight())
                    .sum();
                if shrinkable_weight <= 0.0 {
                    break;
                }
                let mut absorbed = 0.0f32;
                for (i, col) in visible.iter().enumerate() {
                    let fw = col.flex_weight();
                    let min_w = col.min_width();
                    if fw > 0.0 && widths[i] > min_w + 0.5 {
                        let share = remaining_deficit * (fw / shrinkable_weight);
                        let take = share.min((widths[i] - min_w).max(0.0));
                        widths[i] -= take;
                        absorbed += take;
                    }
                }
                if absorbed <= 0.01 {
                    break;
                }
                remaining_deficit -= absorbed;
            }
            if remaining_deficit > 0.5 {
                let total_slack: f32 = visible
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (widths[i] - c.min_width()).max(0.0))
                    .sum();
                if total_slack > 0.5 {
                    let ratio = (remaining_deficit / total_slack).min(1.0);
                    for (i, col) in visible.iter().enumerate() {
                        let slack = (widths[i] - col.min_width()).max(0.0);
                        widths[i] -= slack * ratio;
                    }
                }
            }
        }
    }

    for (i, col) in visible.iter().enumerate() {
        widths[i] = widths[i].round().max(col.min_width());
    }
    let mut columns_total: f32 = widths.iter().sum();

    if config.auto_fit
        && columns_total <= budget + 2.0
        && (columns_total - budget.floor()).abs() >= 1.0
    {
        let delta = budget.floor() - columns_total;
        let target_idx = visible
            .iter()
            .position(|c| *c == TableColId::Builtin(SearchColumn::Path))
            .or_else(|| {
                visible
                    .iter()
                    .position(|c| *c == TableColId::Builtin(SearchColumn::Name))
            })
            .unwrap_or(0);
        let min_w = visible[target_idx].min_width();
        let adjusted = (widths[target_idx] + delta).max(min_w);
        columns_total += adjusted - widths[target_idx];
        widths[target_idx] = adjusted;
    }

    let columns: Vec<(TableColId, f32)> = visible.into_iter().zip(widths).collect();
    let table_total_width = columns_total + COLUMN_SETTINGS_BTN_W + 12.0;
    let overflows_x = table_total_width > available_table_w + 1.5;

    ResolvedColumnLayout {
        columns,
        table_total_width,
        overflows_x,
    }
}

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
            units += 1.02;
        }
    }
    units * font_size
}

pub fn estimate_autofit_col_width(
    col: &TableColId,
    hits: &[SearchHit],
    prop_cache: &ViewportPropertyCache,
) -> f32 {
    let header_w = estimate_text_width_px(&col.label_zh(), 12.0, false) + 42.0;
    let mut max_w = header_w;
    let is_mono = col.is_mono();
    for hit in hits.iter().take(240) {
        let cell_w = match col {
            TableColId::Builtin(SearchColumn::Name) => {
                let mut w = 22.0 + 9.0 + estimate_text_width_px(&hit.name, 13.5, false) + 24.0;
                if matches!(
                    hit.result_type.as_str(),
                    "app" | "command" | "bookmark" | "shortcut"
                ) {
                    w += 54.0;
                }
                w
            }
            _ => {
                let txt = resolve_any_column_text(col, hit, prop_cache);
                estimate_text_width_px(&txt, 12.5, is_mono) + 24.0
            }
        };
        if cell_w > max_w {
            max_w = cell_w;
        }
    }
    max_w.ceil().clamp(col.min_width(), col.autofit_max_width())
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元格格式化
// ─────────────────────────────────────────────────────────────────────────────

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
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_table_size(hit: &SearchHit) -> String {
    if hit.is_dir
        || (hit.result_type != "file" && hit.result_type != "shortcut")
        || (hit.result_type == "shortcut" && hit.size_bytes == 0)
    {
        return String::new();
    }
    format_bytes_compact(hit.size_bytes)
}

pub fn format_table_run_count(hit: &SearchHit) -> String {
    if hit.run_count > 0 {
        hit.run_count.to_string()
    } else {
        String::new()
    }
}

pub fn format_file_attributes_mask(attrs: u32, is_dir: bool) -> String {
    if attrs == 0 {
        return if is_dir { "D".into() } else { String::new() };
    }
    let mut out = String::with_capacity(7);
    if attrs & 0x0001 != 0 {
        out.push('R');
    }
    if attrs & 0x0002 != 0 {
        out.push('H');
    }
    if attrs & 0x0004 != 0 {
        out.push('S');
    }
    if attrs & 0x0010 != 0 || is_dir {
        out.push('D');
    }
    if attrs & 0x0020 != 0 {
        out.push('A');
    }
    if attrs & 0x0800 != 0 {
        out.push('C');
    }
    if attrs & 0x4000 != 0 {
        out.push('E');
    }
    out
}

pub fn format_table_extension(hit: &SearchHit) -> &str {
    hit.ext_label.as_str()
}

/// 读取单列统一文本值（供 CSV 导出、列宽 Auto-Fit 与表格渲染共用，单一事实源，单向依赖 search_properties）
pub fn resolve_any_column_text(
    col: &TableColId,
    hit: &SearchHit,
    prop_cache: &ViewportPropertyCache,
) -> String {
    match col {
        TableColId::Builtin(b) => match b {
            SearchColumn::Name => hit.name.clone(),
            SearchColumn::Path => hit.parent_dir.clone(),
            SearchColumn::Size => format_table_size(hit),
            SearchColumn::RunCount => format_table_run_count(hit),
            SearchColumn::DateModified => hit.modified_label.clone(),
            SearchColumn::DateCreated => hit.created_label.clone(),
            SearchColumn::DateAccessed => hit.accessed_label.clone(),
            SearchColumn::Extension => format_table_extension(hit).to_string(),
            SearchColumn::Type => prop_cache
                .get(&hit.path, "type")
                .map(|v| v.display.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format_table_type(hit)),
            SearchColumn::Attributes => format_file_attributes_mask(hit.attributes, hit.is_dir),
            SearchColumn::Snippet => hit
                .snippets
                .first()
                .map(|s| format!("L{}: {}", s.line_number, s.line_content.trim()))
                .unwrap_or_default(),
        },
        TableColId::Extended(id) => {
            if let Some(local) = compute_local_extended_property(id, hit) {
                return local;
            }
            prop_cache
                .get(&hit.path, id)
                .map(|v| v.display.clone())
                .unwrap_or_default()
        }
    }
}

pub fn format_table_type(hit: &SearchHit) -> String {
    match hit.result_type.as_str() {
        "app" => return i18n::t_str("search.badgeApp"),
        "shortcut" => return i18n::tr_zh_str("快捷方式"),
        "bookmark" => return i18n::t_str("search.catBookmarks"),
        "command" => {
            return if hit.is_system_setting {
                i18n::t_str("search.badgeSetting")
            } else {
                i18n::tr_zh_str("系统命令")
            };
        }
        _ => {}
    }
    if hit.is_dir {
        return i18n::t_str("search.folderType");
    }
    let ext = hit
        .name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "doc" | "docx" | "wps" | "wpt" | "odt" | "rtf" => i18n::tr_zh_str("Word 文档"),
        "xls" | "xlsx" | "et" | "csv" => i18n::tr_zh_str("Excel 表格"),
        "ppt" | "pptx" | "dps" => i18n::t_str("quicklook.typePresentation"),
        "pdf" | "ofd" | "epub" => i18n::t_str("quicklook.typePdf"),
        "md" | "markdown" => "Markdown".to_string(),
        "txt" | "log" | "ini" | "cfg" | "conf" => i18n::tr_zh_str("文本文档"),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "psd" | "avif"
        | "heic" | "tiff" | "tif" => i18n::t_str("search.catImages"),
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "flv" | "wmv" | "rmvb" => {
            i18n::t_str("search.catVideos")
        }
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "ape" => {
            i18n::t_str("search.catAudio")
        }
        "zip" | "7z" | "rar" | "tar" | "gz" | "zst" | "iso" | "bz2" | "xz" => {
            i18n::t_str("search.catArchives")
        }
        "lnk" | "url" | "appref-ms" | "desklink" => i18n::tr_zh_str("快捷方式"),
        "exe" | "msi" => i18n::t_str("search.badgeApp"),
        "rs" | "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "cs" | "ts" | "tsx" | "js" | "jsx"
        | "py" | "go" | "java" | "kt" | "vue" | "svelte" | "lua" | "rb" | "php" | "swift"
        | "dart" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" | "ps1" | "sh" | "bat"
        | "cmd" | "html" | "css" | "scss" => i18n::t_str("search.catCode"),
        _ => visual_for_category(hit.category, false).2.to_string(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 全 48+ 列排序引擎（含 Tier 1 服务端全局排序 + Tier 2/3 扩展属性排序）
// ─────────────────────────────────────────────────────────────────────────────

pub fn canonical_sort_field(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("relevance") {
        return "relevance".to_string();
    }
    if let Some(cid) = TableColId::from_raw_id(trimmed)
        && let Some(sf) = cid.sort_field_id() {
            return sf;
        }
    "relevance".to_string()
}

pub fn default_sort_direction_for_field(field: &str) -> &'static str {
    TableColId::from_raw_id(field)
        .map(|c| if c.default_sort_asc() { "asc" } else { "desc" })
        .unwrap_or("desc")
}

pub fn is_server_sortable_field(field: &str) -> bool {
    matches!(
        field,
        "relevance"
            | "name"
            | "path"
            | "size"
            | "runCount"
            | "modified"
            | "created"
            | "accessed"
            | "ext"
            | "type"
            | "attributes"
    )
}

pub fn sort_hits_by_field(
    hits: &mut [SearchHit],
    sort_field: &str,
    sort_direction: &str,
    prop_cache: &ViewportPropertyCache,
) {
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
                let a_unsized = a.is_dir
                    || (a.result_type != "file" && !(a.result_type == "shortcut" && a.size_bytes > 0));
                let b_unsized = b.is_dir
                    || (b.result_type != "file" && !(b.result_type == "shortcut" && b.size_bytes > 0));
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
            "runCount" => a.run_count.cmp(&b.run_count),
            "modified" => {
                let a_ts = if a.last_write_time > 0 { a.last_write_time } else { a.creation_time };
                let b_ts = if b.last_write_time > 0 { b.last_write_time } else { b.creation_time };
                if a_ts == 0 && b_ts == 0 {
                    Ordering::Equal
                } else if a_ts == 0 {
                    return Ordering::Greater;
                } else if b_ts == 0 {
                    return Ordering::Less;
                } else {
                    a_ts.cmp(&b_ts).then_with(|| a.creation_time.cmp(&b.creation_time))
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
            "accessed" => {
                if a.last_access_time == 0 && b.last_access_time == 0 {
                    Ordering::Equal
                } else if a.last_access_time == 0 {
                    return Ordering::Greater;
                } else if b.last_access_time == 0 {
                    return Ordering::Less;
                } else {
                    a.last_access_time.cmp(&b.last_access_time)
                }
            }
            "ext" => a
                .ext_label
                .to_ascii_lowercase()
                .cmp(&b.ext_label.to_ascii_lowercase()),
            "type" => format_table_type(a).cmp(&format_table_type(b)),
            "attributes" => format_file_attributes_mask(a.attributes, a.is_dir)
                .cmp(&format_file_attributes_mask(b.attributes, b.is_dir)),
            other => {
                // Tier 2 / Tier 3 扩展属性排序（优先数值键，其次文本键，空值恒置底）
                let a_num = prop_cache
                    .get(&a.path, other)
                    .and_then(|v| v.sort_number)
                    .or_else(|| {
                        compute_local_extended_property(other, a)
                            .and_then(|s| s.parse::<f64>().ok())
                    });
                let b_num = prop_cache
                    .get(&b.path, other)
                    .and_then(|v| v.sort_number)
                    .or_else(|| {
                        compute_local_extended_property(other, b)
                            .and_then(|s| s.parse::<f64>().ok())
                    });
                match (a_num, b_num) {
                    (Some(an), Some(bn)) => an.partial_cmp(&bn).unwrap_or(Ordering::Equal),
                    (Some(_), None) => return Ordering::Less,
                    (None, Some(_)) => return Ordering::Greater,
                    (None, None) => {
                        let a_txt = compute_local_extended_property(other, a)
                            .or_else(|| prop_cache.get(&a.path, other).map(|v| v.display.clone()))
                            .unwrap_or_default();
                        let b_txt = compute_local_extended_property(other, b)
                            .or_else(|| prop_cache.get(&b.path, other).map(|v| v.display.clone()))
                            .unwrap_or_default();
                        if a_txt.is_empty() && b_txt.is_empty() {
                            Ordering::Equal
                        } else if a_txt.is_empty() {
                            return Ordering::Greater;
                        } else if b_txt.is_empty() {
                            return Ordering::Less;
                        } else {
                            a_txt.to_lowercase().cmp(&b_txt.to_lowercase())
                        }
                    }
                }
            }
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
        for (slot, item) in hits.iter_mut().zip(pinned.into_iter().chain(body)) {
            *slot = item;
        }
    } else {
        hits.sort_by(cmp_item);
    }
}
