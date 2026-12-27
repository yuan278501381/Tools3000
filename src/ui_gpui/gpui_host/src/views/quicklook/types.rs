// ─────────────────────────────────────────────────────────────────────────────
// quicklook/types.rs — GPUI 原生 QuickLook 强类型数据契约、自适应窗口几何与 CSV 解析
//
// 单一事实源：与 C++ QuickLookWindow::buildInspectPayloadJson JSON 协议 1:1 对齐，
// 覆盖全部 21 类文件格式与 PE / LNK / MediaMeta / 无限页 PDF 增强能力。
// ─────────────────────────────────────────────────────────────────────────────

#![allow(dead_code)] // 与 C++ buildInspectPayloadJson 协议 1:1 完整对齐的 DTO 定义（保留全量协议字段供后续扩展与单测校验）

use std::sync::Arc;

use gpui_kit::{Image, ImageFormat};
use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct FolderChild {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub extension: String,
    pub size: u64,
    pub formatted_size: String,
    pub modified: String,
}

#[derive(Debug, Clone, Default)]
pub struct SpreadsheetSheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub truncated_rows: bool,
    pub truncated_cols: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PresentationSlide {
    pub slide_number: i64,
    pub title: String,
    pub body_blocks: Vec<String>,
    pub tables: Vec<Vec<Vec<String>>>,
    pub images: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Default)]
pub struct PresentationData {
    pub slide_aspect_ratio: f64,
    pub total_slide_count: usize,
    pub empty_presentation: bool,
    pub slides: Vec<PresentationSlide>,
}

#[derive(Debug, Clone, Default)]
pub struct DxfLayer {
    pub name: String,
    pub color_hex: String,
    pub adaptive: bool,
    pub count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DxfEntity {
    pub kind: i32,
    pub layer: String,
    pub color_hex: String,
    pub adaptive: bool,
    pub pts: Vec<f64>,
    pub closed: bool,
    pub radius: f64,
    pub start_angle_deg: f64,
    pub end_angle_deg: f64,
    pub text_height: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct DxfData {
    pub total_entities: usize,
    pub bounds: [f64; 4],
    pub layers: Vec<DxfLayer>,
    pub entities: Vec<DxfEntity>,
}

#[derive(Debug, Clone, Default)]
pub struct MeshData {
    pub format_label: String,
    pub total_triangles: usize,
    pub sampled_triangles: usize,
    pub dimensions: [f64; 3],
    pub positions: Arc<Vec<f32>>,
}

#[derive(Debug, Clone, Default)]
pub struct ArchiveEntry {
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub formatted_size: String,
    pub compressed_size: u64,
    pub encrypted: bool,
    pub modified: String,
}

#[derive(Debug, Clone, Default)]
pub struct ArchiveData {
    pub ok: bool,
    pub format: String,
    pub detail_note: String,
    pub encrypted: bool,
    pub truncated: bool,
    pub total_entries: usize,
    pub total_files: usize,
    pub total_folders: usize,
    pub total_uncompressed_bytes: u64,
    pub formatted_uncompressed_size: String,
    pub entries: Vec<ArchiveEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct FontAxis {
    pub tag: String,
    pub min: f64,
    pub default: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Default)]
pub struct FontData {
    pub ok: bool,
    pub format: String,
    pub family_name: String,
    pub subfamily_name: String,
    pub full_name: String,
    pub version: String,
    pub copyright: String,
    pub designer: String,
    pub glyph_count: u64,
    pub weight_class: u64,
    pub is_italic: bool,
    pub is_variable: bool,
    pub has_cjk_support: bool,
    pub face_count: usize,
    pub face_names: Vec<String>,
    pub axes: Vec<FontAxis>,
}

#[derive(Debug, Clone, Default)]
pub struct VideoProbeFrame {
    pub timestamp_sec: f64,
    pub data_uri: String,
}

#[derive(Debug, Clone, Default)]
pub struct VideoProbeData {
    pub ok: bool,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub bitrate_kbps: u64,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_channels: u32,
    pub frames: Vec<VideoProbeFrame>,
}

#[derive(Debug, Clone, Default)]
pub struct MediaMeta {
    pub duration_sec: f64,
    pub bitrate_kbps: u64,
    pub width: u32,
    pub height: u32,
    pub title: String,
    pub artist: String,
    pub album: String,
}

#[derive(Debug, Clone, Default)]
pub struct PeInfo {
    pub arch: String,
    pub product_name: String,
    pub company_name: String,
    pub file_version: String,
    pub file_description: String,
    pub original_filename: String,
}

#[derive(Debug, Clone, Default)]
pub struct LnkInfo {
    pub target_path: String,
    pub arguments: String,
    pub working_dir: String,
    pub description: String,
}

#[derive(Debug, Clone, Default)]
pub struct QuickLookPayload {
    pub exists: bool,
    pub loading: bool,
    pub error: String,
    pub path: String,
    pub name: String,
    pub extension: String,
    pub file_type: String,
    pub is_directory: bool,
    pub size: u64,
    pub formatted_size: String,
    pub modified: String,
    pub encoding: String,
    pub truncated: bool,
    pub content: String,
    pub hex_dump: String,
    pub hex_dump_formatted: String,
    pub csv_delimiter: String,
    pub data_uri: String,
    pub poster_data_uri: String,
    pub image_width: u32,
    pub image_height: u32,
    pub image_pages: Vec<String>,
    pub design_meta: String,
    pub preview_note_kind: String,
    pub office_fallback: bool,
    pub design_fallback: bool,
    pub image_fallback_failed: bool,
    pub cloud_placeholder: bool,
    pub network_unavailable: bool,
    pub encrypted: bool,
    pub empty_document: bool,
    pub has_inline_image_markers: bool,
    pub embedded_images: Vec<String>,
    pub native_preview_available: bool,
    pub office_pdf_engine: String,
    pub native_video_playable: bool,
    pub pdf_password_protected: bool,
    pub pdf_page_count: u32,
    pub pdf_pages: Vec<String>,
    pub video_needs_probe: bool,
    pub folder_children: Vec<FolderChild>,
    pub folder_total_dirs: usize,
    pub folder_total_files: usize,
    pub folder_direct_size_label: String,
    pub sheets: Vec<SpreadsheetSheet>,
    pub total_sheet_count: usize,
    pub presentation: Option<PresentationData>,
    pub dxf_data: Option<DxfData>,
    pub mesh_data: Option<MeshData>,
    pub archive_data: Option<ArchiveData>,
    pub font_data: Option<FontData>,
    pub media_meta: Option<MediaMeta>,
    pub pe_info: Option<PeInfo>,
    pub lnk_info: Option<LnkInfo>,
}

impl QuickLookPayload {
    pub fn from_json(v: &Value) -> Self {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let u = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);

        let folder_children = v
            .get("folderChildren")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|item| FolderChild {
                        name: item.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                        path: item.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                        is_directory: item.get("isDirectory").and_then(Value::as_bool).unwrap_or(false),
                        extension: item.get("extension").and_then(Value::as_str).unwrap_or("").to_string(),
                        size: item.get("size").and_then(Value::as_u64).unwrap_or(0),
                        formatted_size: item.get("formattedSize").and_then(Value::as_str).unwrap_or("-").to_string(),
                        modified: item.get("modified").and_then(Value::as_str).unwrap_or("-").to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let sheets = v
            .get("sheets")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|sh| SpreadsheetSheet {
                        name: sh.get("name").and_then(Value::as_str).unwrap_or("Sheet").to_string(),
                        rows: sh
                            .get("rows")
                            .and_then(Value::as_array)
                            .map(|rows| {
                                rows.iter()
                                    .map(|r| {
                                        r.as_array()
                                            .map(|cells| {
                                                cells
                                                    .iter()
                                                    .map(|c| c.as_str().unwrap_or("").to_string())
                                                    .collect()
                                            })
                                            .unwrap_or_default()
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                        truncated_rows: sh.get("truncatedRows").and_then(Value::as_bool).unwrap_or(false),
                        truncated_cols: sh.get("truncatedCols").and_then(Value::as_bool).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let presentation = v.get("presentation").and_then(Value::as_object).map(|obj| {
            let slides: Vec<PresentationSlide> = obj
                .get("slides")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|sl| PresentationSlide {
                            slide_number: sl.get("slideNumber").and_then(Value::as_i64).unwrap_or(1),
                            title: sl.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
                            body_blocks: sl
                                .get("bodyBlocks")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                                .unwrap_or_default(),
                            tables: sl
                                .get("tables")
                                .and_then(Value::as_array)
                                .map(|ts| {
                                    ts.iter()
                                        .map(|tb| {
                                            tb.as_array()
                                                .map(|rows| {
                                                    rows.iter()
                                                        .map(|r| {
                                                            r.as_array()
                                                                .map(|c| {
                                                                    c.iter()
                                                                        .map(|x| x.as_str().unwrap_or("").to_string())
                                                                        .collect()
                                                                })
                                                                .unwrap_or_default()
                                                        })
                                                        .collect()
                                                })
                                                .unwrap_or_default()
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                            images: sl
                                .get("images")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                                .unwrap_or_default(),
                            notes: sl.get("notes").and_then(Value::as_str).unwrap_or("").to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            PresentationData {
                slide_aspect_ratio: obj.get("slideAspectRatio").and_then(Value::as_f64).unwrap_or(16.0 / 9.0),
                total_slide_count: obj.get("totalSlideCount").and_then(Value::as_u64).unwrap_or(slides.len() as u64) as usize,
                empty_presentation: obj.get("emptyPresentation").and_then(Value::as_bool).unwrap_or(false),
                slides,
            }
        });

        let dxf_data = v.get("dxfData").and_then(Value::as_object).map(|obj| {
            let mut bounds = [0.0f64; 4];
            if let Some(arr) = obj.get("bounds").and_then(Value::as_array) {
                for (i, slot) in bounds.iter_mut().enumerate() {
                    *slot = arr.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                }
            }
            let layers = obj
                .get("layers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|ly| DxfLayer {
                            name: ly.get("name").and_then(Value::as_str).unwrap_or("0").to_string(),
                            color_hex: ly.get("colorHex").and_then(Value::as_str).unwrap_or("#ffffff").to_string(),
                            adaptive: ly.get("adaptive").and_then(Value::as_bool).unwrap_or(true),
                            count: ly.get("count").and_then(Value::as_u64).unwrap_or(0) as usize,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let entities: Vec<DxfEntity> = obj
                .get("entities")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|e| DxfEntity {
                            kind: e.get("k").and_then(Value::as_i64).unwrap_or(0) as i32,
                            layer: e.get("l").and_then(Value::as_str).unwrap_or("0").to_string(),
                            color_hex: e.get("c").and_then(Value::as_str).unwrap_or("#ffffff").to_string(),
                            adaptive: e.get("a").and_then(Value::as_bool).unwrap_or(true),
                            pts: e
                                .get("pts")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                                .unwrap_or_default(),
                            closed: e.get("cl").and_then(Value::as_bool).unwrap_or(false),
                            radius: e.get("r").and_then(Value::as_f64).unwrap_or(0.0),
                            start_angle_deg: e.get("sa").and_then(Value::as_f64).unwrap_or(0.0),
                            end_angle_deg: e.get("ea").and_then(Value::as_f64).unwrap_or(360.0),
                            text_height: e.get("th").and_then(Value::as_f64).unwrap_or(10.0),
                            text: e.get("t").and_then(Value::as_str).unwrap_or("").to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            DxfData {
                total_entities: obj.get("totalEntities").and_then(Value::as_u64).unwrap_or(entities.len() as u64) as usize,
                bounds,
                layers,
                entities,
            }
        });

        let mesh_data = v.get("meshData").and_then(Value::as_object).map(|obj| {
            let mut dims = [0.0f64; 3];
            if let Some(arr) = obj.get("dimensions").and_then(Value::as_array) {
                for (i, slot) in dims.iter_mut().enumerate() {
                    *slot = arr.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                }
            }
            let b64 = obj.get("positionsBase64").and_then(Value::as_str).unwrap_or("");
            let positions = Arc::new(decode_f32_le_base64(b64));
            MeshData {
                format_label: obj.get("formatLabel").and_then(Value::as_str).unwrap_or("3D Mesh").to_string(),
                total_triangles: obj.get("totalTriangles").and_then(Value::as_u64).unwrap_or(0) as usize,
                sampled_triangles: obj.get("sampledTriangles").and_then(Value::as_u64).unwrap_or(0) as usize,
                dimensions: dims,
                positions,
            }
        });

        let archive_data = v.get("archiveData").and_then(Value::as_object).map(|obj| {
            let entries = obj
                .get("entries")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|e| ArchiveEntry {
                            path: e.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                            is_directory: e.get("isDirectory").and_then(Value::as_bool).unwrap_or(false),
                            size: e.get("size").and_then(Value::as_u64).unwrap_or(0),
                            formatted_size: e.get("formattedSize").and_then(Value::as_str).unwrap_or("-").to_string(),
                            compressed_size: e.get("compressedSize").and_then(Value::as_u64).unwrap_or(0),
                            encrypted: e.get("encrypted").and_then(Value::as_bool).unwrap_or(false),
                            modified: e.get("modified").and_then(Value::as_str).unwrap_or("-").to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            ArchiveData {
                ok: obj.get("ok").and_then(Value::as_bool).unwrap_or(false),
                format: obj.get("format").and_then(Value::as_str).unwrap_or("ARCHIVE").to_string(),
                detail_note: obj.get("detailNote").and_then(Value::as_str).unwrap_or("").to_string(),
                encrypted: obj.get("encrypted").and_then(Value::as_bool).unwrap_or(false),
                truncated: obj.get("truncated").and_then(Value::as_bool).unwrap_or(false),
                total_entries: obj.get("totalEntries").and_then(Value::as_u64).unwrap_or(0) as usize,
                total_files: obj.get("totalFiles").and_then(Value::as_u64).unwrap_or(0) as usize,
                total_folders: obj.get("totalFolders").and_then(Value::as_u64).unwrap_or(0) as usize,
                total_uncompressed_bytes: obj.get("totalUncompressedBytes").and_then(Value::as_u64).unwrap_or(0),
                formatted_uncompressed_size: obj
                    .get("formattedUncompressedSize")
                    .and_then(Value::as_str)
                    .unwrap_or("0 B")
                    .to_string(),
                entries,
            }
        });

        let font_data = v.get("fontData").and_then(Value::as_object).map(|obj| {
            let axes = obj
                .get("axes")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|a| FontAxis {
                            tag: a.get("tag").and_then(Value::as_str).unwrap_or("").to_string(),
                            min: a.get("min").and_then(Value::as_f64).unwrap_or(0.0),
                            default: a.get("default").and_then(Value::as_f64).unwrap_or(0.0),
                            max: a.get("max").and_then(Value::as_f64).unwrap_or(0.0),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let face_names = obj
                .get("faceNames")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();
            FontData {
                ok: obj.get("ok").and_then(Value::as_bool).unwrap_or(false),
                format: obj.get("format").and_then(Value::as_str).unwrap_or("FONT").to_string(),
                family_name: obj.get("familyName").and_then(Value::as_str).unwrap_or("").to_string(),
                subfamily_name: obj.get("subfamilyName").and_then(Value::as_str).unwrap_or("").to_string(),
                full_name: obj.get("fullName").and_then(Value::as_str).unwrap_or("").to_string(),
                version: obj.get("version").and_then(Value::as_str).unwrap_or("").to_string(),
                copyright: obj.get("copyright").and_then(Value::as_str).unwrap_or("").to_string(),
                designer: obj.get("designer").and_then(Value::as_str).unwrap_or("").to_string(),
                glyph_count: obj.get("glyphCount").and_then(Value::as_u64).unwrap_or(0),
                weight_class: obj.get("weightClass").and_then(Value::as_u64).unwrap_or(400),
                is_italic: obj.get("isItalic").and_then(Value::as_bool).unwrap_or(false),
                is_variable: obj.get("isVariable").and_then(Value::as_bool).unwrap_or(false),
                has_cjk_support: obj.get("hasCjkSupport").and_then(Value::as_bool).unwrap_or(false),
                face_count: obj.get("faceCount").and_then(Value::as_u64).unwrap_or(1) as usize,
                face_names,
                axes,
            }
        });

        let media_meta = v.get("mediaMeta").and_then(Value::as_object).map(|obj| MediaMeta {
            duration_sec: obj.get("durationSec").and_then(Value::as_f64).unwrap_or(0.0),
            bitrate_kbps: obj.get("bitrateKbps").and_then(Value::as_u64).unwrap_or(0),
            width: obj.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
            height: obj.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
            title: obj.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
            artist: obj.get("artist").and_then(Value::as_str).unwrap_or("").to_string(),
            album: obj.get("album").and_then(Value::as_str).unwrap_or("").to_string(),
        });

        let pe_info = v.get("peInfo").and_then(Value::as_object).map(|obj| PeInfo {
            arch: obj.get("arch").and_then(Value::as_str).unwrap_or("").to_string(),
            product_name: obj.get("productName").and_then(Value::as_str).unwrap_or("").to_string(),
            company_name: obj.get("companyName").and_then(Value::as_str).unwrap_or("").to_string(),
            file_version: obj.get("fileVersion").and_then(Value::as_str).unwrap_or("").to_string(),
            file_description: obj.get("fileDescription").and_then(Value::as_str).unwrap_or("").to_string(),
            original_filename: obj.get("originalFilename").and_then(Value::as_str).unwrap_or("").to_string(),
        });

        let lnk_info = v.get("lnkInfo").and_then(Value::as_object).map(|obj| LnkInfo {
            target_path: obj.get("targetPath").and_then(Value::as_str).unwrap_or("").to_string(),
            arguments: obj.get("arguments").and_then(Value::as_str).unwrap_or("").to_string(),
            working_dir: obj.get("workingDir").and_then(Value::as_str).unwrap_or("").to_string(),
            description: obj.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
        });

        let str_arr = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default()
        };

        Self {
            exists: b("exists"),
            loading: b("loading"),
            error: s("error"),
            path: s("path"),
            name: s("name"),
            extension: s("extension"),
            file_type: s("type"),
            is_directory: b("isDirectory"),
            size: u("size"),
            formatted_size: s("formattedSize"),
            modified: s("modified"),
            encoding: s("encoding"),
            truncated: b("truncated"),
            content: s("content"),
            hex_dump: s("hexDump"),
            hex_dump_formatted: s("hexDumpFormatted"),
            csv_delimiter: s("csvDelimiter"),
            data_uri: s("dataUri"),
            poster_data_uri: s("posterDataUri"),
            image_width: u("imageWidth") as u32,
            image_height: u("imageHeight") as u32,
            image_pages: str_arr("imagePages"),
            design_meta: s("designMeta"),
            preview_note_kind: s("previewNoteKind"),
            office_fallback: b("officeFallback"),
            design_fallback: b("designFallback"),
            image_fallback_failed: b("imageFallbackFailed"),
            cloud_placeholder: b("cloudPlaceholder"),
            network_unavailable: b("networkUnavailable"),
            encrypted: b("encrypted"),
            empty_document: b("emptyDocument"),
            has_inline_image_markers: b("hasInlineImageMarkers"),
            embedded_images: str_arr("embeddedImages"),
            native_preview_available: b("nativePreviewAvailable"),
            office_pdf_engine: s("officePdfEngine"),
            native_video_playable: b("nativeVideoPlayable"),
            pdf_password_protected: b("pdfPasswordProtected"),
            pdf_page_count: u("pdfPageCount") as u32,
            pdf_pages: str_arr("pdfPages"),
            video_needs_probe: b("videoNeedsProbe"),
            folder_children,
            folder_total_dirs: u("folderTotalDirs") as usize,
            folder_total_files: u("folderTotalFiles") as usize,
            folder_direct_size_label: s("folderDirectSizeLabel"),
            sheets,
            total_sheet_count: u("totalSheetCount") as usize,
            presentation,
            dxf_data,
            mesh_data,
            archive_data,
            font_data,
            media_meta,
            pe_info,
            lnk_info,
        }
    }

    pub fn parse_video_probe(v: &Value) -> VideoProbeData {
        let frames = v
            .get("frames")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| {
                        let uri = f.get("dataUri").and_then(Value::as_str)?.to_string();
                        let ts = f.get("timestampSec").and_then(Value::as_f64).unwrap_or(0.0);
                        Some(VideoProbeFrame {
                            timestamp_sec: ts,
                            data_uri: uri,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        VideoProbeData {
            ok: v.get("ok").and_then(Value::as_bool).unwrap_or(false),
            duration_sec: v.get("durationSec").and_then(Value::as_f64).unwrap_or(0.0),
            width: v.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
            height: v.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
            fps: v.get("fps").and_then(Value::as_f64).unwrap_or(0.0),
            bitrate_kbps: v.get("bitrateKbps").and_then(Value::as_u64).unwrap_or(0),
            video_codec: v.get("videoCodec").and_then(Value::as_str).unwrap_or("").to_string(),
            audio_codec: v.get("audioCodec").and_then(Value::as_str).unwrap_or("").to_string(),
            audio_channels: v.get("audioChannels").and_then(Value::as_u64).unwrap_or(0) as u32,
            frames,
        }
    }

    /// 是否为云端按需占位文件或离线网络路径（只读说明模式，严禁触发 Office/源码/媒体解码回退）
    pub fn is_safe_notice_only(&self) -> bool {
        self.cloud_placeholder || self.network_unavailable
    }

    /// 当前载荷是否属于 CAD 工程图纸预览（含快照、降级占位与矢量 DXF）
    pub fn is_cad_preview(&self) -> bool {
        matches!(self.file_type.as_str(), "cad_snapshot" | "cad_dxf")
            || self.preview_note_kind == "cad_snapshot"
    }

    /// 当主解码路径降级且本机注册了 Shell IPreviewHandler 时，是否应自动切入隔离原生宿主
    pub fn should_auto_enter_native_preview(&self) -> bool {
        if self.is_safe_notice_only() || self.encrypted || !self.native_preview_available {
            return false;
        }
        (self.file_type == "office_legacy" && self.office_fallback)
            || (self.file_type == "cad_snapshot" && self.design_fallback)
    }

    pub fn type_badge_label(&self) -> String {
        let ext = self.extension.trim().trim_start_matches('.');
        if self.cloud_placeholder {
            return if !ext.is_empty() {
                format!("CLOUD · {}", ext.to_ascii_uppercase())
            } else {
                "CLOUD".into()
            };
        }
        if self.network_unavailable {
            return if !ext.is_empty() {
                format!("OFFLINE · {}", ext.to_ascii_uppercase())
            } else {
                "OFFLINE".into()
            };
        }
        if self.is_directory {
            return "DIR".into();
        }
        if !ext.is_empty() {
            return ext.to_ascii_uppercase();
        }
        match self.file_type.as_str() {
            "code" => "TEXT".into(),
            "markdown" => "MD".into(),
            "image" => "IMG".into(),
            "pdf" => "PDF".into(),
            "video" => "VIDEO".into(),
            "audio" => "AUDIO".into(),
            "archive" => "ZIP".into(),
            "font" => "FONT".into(),
            "spreadsheet" => "XLSX".into(),
            "document" => "DOCX".into(),
            "presentation" => "PPTX".into(),
            "cad_dxf" => "DXF".into(),
            "model_3d" => "3D".into(),
            _ => "FILE".into(),
        }
    }

    pub fn icon_name(&self) -> &'static str {
        if self.cloud_placeholder {
            return "cloud";
        }
        if self.network_unavailable {
            return "unlink";
        }
        if self.is_directory {
            return "folder";
        }
        match self.file_type.as_str() {
            "image" | "psd" | "cdr" | "vector_design" | "cad_snapshot" => "image",
            "code" | "html" => "file-code-2",
            "markdown" | "document" | "office_legacy" | "pdf" => "file-text",
            "spreadsheet" | "csv" => "table-2",
            "presentation" => "presentation",
            "video" => "film",
            "audio" => "music",
            "archive" => "file-archive",
            "font" => "type",
            "cad_dxf" => "compass",
            "model_3d" => "box",
            _ => "file",
        }
    }
}

/// 零依赖标准 Base64 解码
pub fn decode_base64_std(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        if b == b'=' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

pub fn decode_f32_le_base64(b64: &str) -> Vec<f32> {
    let Some(raw) = decode_base64_std(b64) else {
        return Vec::new();
    };
    let count = raw.len() / 4;
    let mut out = Vec::with_capacity(count);
    for chunk in raw.as_chunks::<4>().0 {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    out
}

pub fn decode_data_uri_to_gpui_image(uri: &str) -> Option<Arc<Image>> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (mime_hint, b64_part) = if let Some(comma) = trimmed.find(',') {
        (&trimmed[..comma], &trimmed[comma + 1..])
    } else {
        ("", trimmed)
    };
    let bytes = decode_base64_std(b64_part)?;
    let fmt = detect_gpui_image_format(mime_hint, &bytes)?;
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

pub fn detect_gpui_image_format(mime_hint: &str, bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(ImageFormat::Bmp);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"\x00\x00\x01\x00" {
        return Some(ImageFormat::Ico);
    }
    let lower = mime_hint.to_ascii_lowercase();
    if lower.contains("png") {
        Some(ImageFormat::Png)
    } else if lower.contains("jpeg") || lower.contains("jpg") {
        Some(ImageFormat::Jpeg)
    } else if lower.contains("webp") {
        Some(ImageFormat::Webp)
    } else if lower.contains("gif") {
        Some(ImageFormat::Gif)
    } else if lower.contains("bmp") {
        Some(ImageFormat::Bmp)
    } else {
        None
    }
}

/// 按文件类型与媒体真实像素计算黄金比例窗口逻辑尺寸 (DIP)
pub fn compute_quicklook_window_size_dip(
    file_type: &str,
    content_w: u32,
    content_h: u32,
    is_fallback: bool,
    work_w_dip: f32,
    work_h_dip: f32,
) -> (f32, f32) {
    let max_w = (work_w_dip * 0.82).clamp(620.0, 1480.0);
    let max_h = (work_h_dip * 0.86).clamp(440.0, 1020.0);

    let (mut w, mut h) = if is_fallback {
        (640.0f32, 460.0f32)
    } else {
        match file_type {
            "audio" => (620.0, 380.0),
            "binary" => (760.0, 560.0),
            "folder" => (860.0, 620.0),
            "image" | "psd" | "cdr" | "vector_design" | "cad_snapshot" => {
                if content_w > 0 && content_h > 0 {
                    let chrome_h = 88.0f32;
                    let pad = 28.0f32;
                    let avail_w = (max_w - pad).max(480.0);
                    let avail_h = (max_h - chrome_h - pad).max(320.0);
                    let scale = (avail_w / content_w as f32)
                        .min(avail_h / content_h as f32)
                        .min(1.0);
                    // 纵向长图（如 1208×6252）保底至少 780 DIP 窗宽（超窄屏自动退让至 max_w），
                    // 兼顾纵向比例与顶栏工具组/文件名舒适展示空间
                    let min_image_w = 780.0_f32.min(max_w);
                    let min_image_h = 520.0_f32.min(max_h);
                    let cw = (content_w as f32 * scale + pad).clamp(min_image_w, max_w);
                    let ch = (content_h as f32 * scale + chrome_h + pad).clamp(min_image_h, max_h);
                    (cw, ch)
                } else {
                    (900.0, 640.0)
                }
            }
            "video" => (920.0, 620.0),
            "code" | "markdown" | "document" | "html" => (960.0, 700.0),
            "spreadsheet" | "csv" | "pdf" | "presentation" | "office_legacy" => (1040.0, 740.0),
            "archive" | "font" => (920.0, 640.0),
            "cad_dxf" | "model_3d" => (1000.0, 700.0),
            _ => (880.0, 620.0),
        }
    };

    w = w.clamp(560.0_f32.min(max_w), max_w);
    h = h.clamp(360.0_f32.min(max_h), max_h);
    (w.round(), h.round())
}

/// gpui-component `TitleBar` 在 Windows 上的左侧内边距（单一事实源对齐 `ui_primitives::TITLEBAR_LEFT_PAD_PX`）
pub const QUICKLOOK_TITLEBAR_LEFT_PAD_PX: f32 = crate::ui_primitives::TITLEBAR_LEFT_PAD_PX;
/// gpui-component `TitleBar` 右侧原生最小化/最大化/关闭三键总宽（单一事实源对齐 `ui_primitives::TITLEBAR_WIN_CONTROLS_W_PX`）
pub const QUICKLOOK_TITLEBAR_NATIVE_CONTROLS_W_PX: f32 =
    crate::ui_primitives::TITLEBAR_WIN_CONTROLS_W_PX;
/// 顶栏主容器尾边距与左右两组间距
pub const QUICKLOOK_TITLEBAR_END_PAD_PX: f32 = 8.0;
pub const QUICKLOOK_TITLEBAR_OUTER_GAP_PX: f32 = 8.0;
/// 图片模式下将「棋盘格 / 贴图 / OCR」文字胶囊降级为纯图标按钮的视口宽阈值
pub const QUICKLOOK_IMAGE_COMPACT_PILLS_THRESHOLD_W: f32 = 860.0;
/// 通用紧凑栏阈值（折叠「打开」文字与底部次要快捷键）
pub const QUICKLOOK_COMPACT_BAR_THRESHOLD_W: f32 = 780.0;

/// QuickLook 顶栏自适应预算输入参数
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuickLookTitlebarInput {
    pub viewport_w: f32,
    pub is_image: bool,
    pub has_native_office_toggle: bool,
    pub has_mode_pill: bool,
    pub has_code_tools: bool,
    pub has_search_btn: bool,
    pub show_back_btn: bool,
    pub badge_char_len: usize,
    pub ui_scale: f32,
}

/// QuickLook 顶栏自适应布局预算输出（单一事实源，防止 Taffy Flexbox 中长文件名把右侧按钮和原生三键挤出窗口）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuickLookTitlebarLayout {
    /// 传入 `TitleBar::new().child(h_dir())` 的外层硬最大宽（严格 <= `viewport_w - 12 - 102`）
    pub bar_content_max_w: f32,
    /// 左侧「返回 + 图标 + 文件名 + 类型胶囊」整组硬最大宽
    pub left_group_max_w: f32,
    /// 文件名文本容器自身硬最大宽（保障长无空格文件名稳定省略 `...` 且悬停 Tooltip 显示全名）
    pub filename_max_w: f32,
    /// 右侧工具按钮组估算总宽（含 gap 与安全余量）
    pub right_toolbar_est_w: f32,
    /// 图片模式下是否将「棋盘格 / 贴图 / OCR」宽文字胶囊降级为纯图标按钮
    pub compact_image_pills: bool,
    /// 是否启用紧凑栏（折叠「打开」文字与底部次要快捷键）
    pub compact_bar: bool,
}

/// 纯函数：依据当前视口宽度、媒体工具配置与 UI 缩放倍率计算顶栏硬约束预算，
/// 数学保证 `left_pad + left_group_max_w + outer_gap + right_toolbar_est_w + end_pad + native_controls <= viewport_w`
pub fn compute_quicklook_titlebar_layout(input: QuickLookTitlebarInput) -> QuickLookTitlebarLayout {
    let vp_w = input.viewport_w.max(360.0);
    let ts = input.ui_scale.clamp(0.85, 1.50);

    // 复用全站单一事实源安全预算：预留 2px 亚像素抗漂移余量，锁死外层 h_dir() 宽度，阻断 TitleBar 内部 #bar 挤压原生三键
    let bar_content_max_w = crate::ui_primitives::compute_titlebar_safe_content_max_w(vp_w);
    let inner_avail_w = (bar_content_max_w
        - QUICKLOOK_TITLEBAR_END_PAD_PX
        - QUICKLOOK_TITLEBAR_OUTER_GAP_PX)
        .max(120.0);

    let estimate_right_w = |compact_img_pills: bool, compact_open_btn: bool| -> f32 {
        // 固定通用尾部：打开方式(26) + 定位(26) + 复制路径(26) + 分割线(5) + 置顶(26) + 4*gap(4) = 125
        let mut w = 125.0_f32;
        // 「打开」主按钮（纯图标约 28px，带多语言文字约 36 + 36*ts）+ gap(4)
        w += if compact_open_btn {
            32.0
        } else {
            (36.0 + 36.0 * ts).ceil() + 4.0
        };
        if input.has_native_office_toggle {
            w += (94.0 * ts + 22.0).ceil() + 4.0;
        }
        if input.has_mode_pill {
            w += (36.0 + 42.0 * ts).ceil() + 4.0;
        }
        if input.has_code_tools {
            w += 60.0; // 2 * (26 + 4)
        }
        if input.has_search_btn {
            w += 30.0; // 26 + 4
        }
        if input.is_image {
            // 旋转 / 水平翻转 / 复制图片 3 个固定纯图标按钮
            w += 90.0; // 3 * (26 + 4)
            // 背景模式(棋盘格) / 贴图 / OCR 3 个可降级胶囊
            if compact_img_pills {
                w += 90.0; // 3 * (26 + 4)
            } else {
                w += (36.0 + 48.0 * ts).ceil()
                    + (36.0 + 36.0 * ts).ceil()
                    + (36.0 + 34.0 * ts).ceil()
                    + 12.0;
            }
        }
        // 4px 边框与子像素取整保守余量
        w + 4.0
    };

    // 左侧固定非文件名占位：文件图标(26) + 2*gap(7) + 类型胶囊 + 可选返回按钮
    let badge_chars = input.badge_char_len.clamp(2, 14) as f32;
    let badge_w = 14.0 + (badge_chars * 7.6 * ts).ceil();
    let back_w = if input.show_back_btn {
        (36.0 + 30.0 * ts).ceil() + 7.0
    } else {
        0.0
    };
    let left_fixed_w = 26.0 + 14.0 + badge_w + back_w;
    let min_left_comfort = left_fixed_w + 150.0;

    let expanded_right_w = estimate_right_w(false, false);
    let compact_image_pills = input.is_image
        && (vp_w < QUICKLOOK_IMAGE_COMPACT_PILLS_THRESHOLD_W
            || expanded_right_w + min_left_comfort > inner_avail_w);

    let right_with_open_text = estimate_right_w(compact_image_pills, false);
    let compact_bar = vp_w < QUICKLOOK_COMPACT_BAR_THRESHOLD_W
        || right_with_open_text + min_left_comfort > inner_avail_w;

    let right_toolbar_est_w = estimate_right_w(compact_image_pills, compact_bar);
    let left_group_max_w = (inner_avail_w - right_toolbar_est_w).max(0.0);
    let filename_max_w = (left_group_max_w - left_fixed_w)
        .max(24.0)
        .min(left_group_max_w);

    QuickLookTitlebarLayout {
        bar_content_max_w,
        left_group_max_w,
        filename_max_w,
        right_toolbar_est_w,
        compact_image_pills,
        compact_bar,
    }
}

/// 将 0-based 列号转为 Excel 列字母 (0->A, 25->Z, 26->AA)
pub fn excel_col_name(mut col: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// 格式化秒数为 `mm:ss` 或 `hh:mm:ss`
pub fn format_duration_sec(sec: f64) -> String {
    if !sec.is_finite() || sec <= 0.0 {
        return "00:00".into();
    }
    let total = sec.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// 高性能 RFC 4180 CSV / TSV 解析（支持自动嗅探分隔符与双引号转义，上限 1000 行×48 列）
pub fn parse_csv_table(
    text: &str,
    hint_delimiter: &str,
    max_rows: usize,
    max_cols: usize,
) -> (Vec<Vec<String>>, bool) {
    let delim = if hint_delimiter == "\t" {
        b'\t'
    } else if hint_delimiter == ";" {
        b';'
    } else if hint_delimiter == "," {
        b','
    } else {
        let first_line = text.lines().next().unwrap_or("");
        let tabs = first_line.bytes().filter(|&b| b == b'\t').count();
        let commas = first_line.bytes().filter(|&b| b == b',').count();
        let semis = first_line.bytes().filter(|&b| b == b';').count();
        if tabs > commas && tabs >= semis && tabs > 0 {
            b'\t'
        } else if semis > commas && semis > 0 {
            b';'
        } else {
            b','
        }
    };

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_field = String::new();
    let mut in_quotes = false;
    let mut truncated = false;
    let bytes = text.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let ch = bytes[i];
        if in_quotes {
            if ch == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    cur_field.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            if let Some(s) = text[i..].chars().next() {
                cur_field.push(s);
                i += s.len_utf8();
            } else {
                i += 1;
            }
        } else if ch == b'"' && cur_field.is_empty() {
            in_quotes = true;
            i += 1;
        } else if ch == delim {
            if cur_row.len() < max_cols {
                cur_row.push(std::mem::take(&mut cur_field));
            } else {
                cur_field.clear();
                truncated = true;
            }
            i += 1;
        } else if ch == b'\r' || ch == b'\n' {
            if ch == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            if cur_row.len() < max_cols {
                cur_row.push(std::mem::take(&mut cur_field));
            } else {
                cur_field.clear();
                truncated = true;
            }
            if !(cur_row.len() == 1 && cur_row[0].is_empty()) {
                if rows.len() < max_rows {
                    rows.push(std::mem::take(&mut cur_row));
                } else {
                    truncated = true;
                    break;
                }
            } else {
                cur_row.clear();
            }
        } else if let Some(s) = text[i..].chars().next() {
            cur_field.push(s);
            i += s.len_utf8();
        } else {
            i += 1;
        }
    }

    if (!cur_field.is_empty() || !cur_row.is_empty()) && rows.len() < max_rows {
        if cur_row.len() < max_cols {
            cur_row.push(cur_field);
        }
        rows.push(cur_row);
    }

    (rows, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quicklook_window_size_scales_cleanly_by_media_type() {
        let (aw, ah) = compute_quicklook_window_size_dip("audio", 0, 0, false, 1706.0, 920.0);
        assert!(aw <= 660.0 && ah <= 420.0);

        let (iw, ih) = compute_quicklook_window_size_dip("image", 3840, 2160, false, 1706.0, 920.0);
        assert!(iw <= 1706.0 * 0.83 && ih <= 920.0 * 0.87);
        assert!(iw >= 720.0 && ih >= 520.0);

        let (pw, ph) = compute_quicklook_window_size_dip("pdf", 0, 0, false, 1280.0, 720.0);
        assert!(pw <= 1280.0 * 0.83 && ph <= 720.0 * 0.87);
    }

    #[test]
    fn csv_parser_handles_quotes_delimiters_and_truncation() {
        let raw = "Name,Desc,Price\n\"Alpha, Inc.\",\"Line \"\"1\"\"\",99.5\nBeta,Plain,10\n";
        let (rows, trunc) = parse_csv_table(raw, "", 100, 16);
        assert!(!trunc);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][0], "Alpha, Inc.");
        assert_eq!(rows[1][1], "Line \"1\"");
        assert_eq!(excel_col_name(0), "A");
        assert_eq!(excel_col_name(25), "Z");
        assert_eq!(excel_col_name(26), "AA");
    }

    #[test]
    fn f32_mesh_base64_roundtrips_cleanly() {
        // 小端 IEEE-754 [1.0f32, 2.0f32, 0.0f32] = 00 00 80 3F | 00 00 00 40 | 00 00 00 00
        let b64 = "AACAPwAAAEAAAAAA";
        let decoded = decode_f32_le_base64(b64);
        assert_eq!(decoded.len(), 3);
        assert!((decoded[0] - 1.0).abs() < 1e-5);
        assert!((decoded[1] - 2.0).abs() < 1e-5);
        assert!(decoded[2].abs() < 1e-5);
        assert_eq!(format_duration_sec(3665.0), "01:01:05");
        assert_eq!(format_duration_sec(125.0), "02:05");
    }

    #[test]
    fn portrait_image_long_filename_titlebar_never_overflows_right_buttons_or_window_controls() {
        // 复现 Issue #315：纵向长图 1208×6252 + 80+ 字符无空格长文件名
        let (default_w, default_h) =
            compute_quicklook_window_size_dip("image", 1208, 6252, false, 1680.0, 920.0);
        assert!(default_w >= 780.0 && default_h >= 520.0);

        // 同时验证 720px 历史窄窗、默认 780px 纵向窗、640px 极限拖窄窗及 1.25x UI 缩放均严格不溢出
        let long_name = "Tools3000_LongCapture_20261217_161259_278_UltraLongNoSpaceSegmentForRegressionGuard.png";
        assert!(long_name.len() >= 80);

        for (vp_w, ui_scale, expect_compact_pills) in [
            (720.0_f32, 1.0_f32, true),
            (default_w, 1.0_f32, true),
            (640.0_f32, 1.0_f32, true),
            (780.0_f32, 1.25_f32, true),
            (1180.0_f32, 1.0_f32, false),
        ] {
            let layout = compute_quicklook_titlebar_layout(QuickLookTitlebarInput {
                viewport_w: vp_w,
                is_image: true,
                has_native_office_toggle: false,
                has_mode_pill: false,
                has_code_tools: false,
                has_search_btn: false,
                show_back_btn: false,
                badge_char_len: 3, // "PNG"
                ui_scale,
            });
            assert_eq!(
                layout.compact_image_pills, expect_compact_pills,
                "vp_w={vp_w}, ui_scale={ui_scale}"
            );

            // 顶栏全部元素（左内边距 + 左侧文件名组 + 组间距 + 右侧工具组 + 尾边距 + 原生三键）总宽严禁超窗宽
            let total_used_w = QUICKLOOK_TITLEBAR_LEFT_PAD_PX
                + layout.left_group_max_w
                + QUICKLOOK_TITLEBAR_OUTER_GAP_PX
                + layout.right_toolbar_est_w
                + QUICKLOOK_TITLEBAR_END_PAD_PX
                + QUICKLOOK_TITLEBAR_NATIVE_CONTROLS_W_PX;
            assert!(
                total_used_w <= vp_w,
                "titlebar overflow at vp_w={vp_w}: total_used_w={total_used_w} > vp_w"
            );
            assert!(
                QUICKLOOK_TITLEBAR_LEFT_PAD_PX
                    + layout.bar_content_max_w
                    + QUICKLOOK_TITLEBAR_NATIVE_CONTROLS_W_PX
                    <= vp_w,
                "bar_content_max_w pushes native controls out at vp_w={vp_w}"
            );
            // 文件名盒宽严格受限（远小于 80 字符展开宽 ~640px）且保留正宽度供省略号显示
            assert!(layout.filename_max_w >= 24.0 && layout.filename_max_w <= layout.left_group_max_w);
            assert!(layout.filename_max_w < (long_name.len() as f32 * 7.0));
        }
    }

    #[test]
    fn cloud_placeholder_and_network_unavailable_badges_never_show_docx_and_use_valid_icons() {
        use gpui_kit::AssetSource as _;
        use serde_json::json;

        let cloud_png = QuickLookPayload::from_json(&json!({
            "exists": true,
            "cloudPlaceholder": true,
            "type": "document",
            "extension": "png",
            "name": "photo.png",
            "content": "## 云端按需文件"
        }));
        assert!(cloud_png.cloud_placeholder);
        assert!(!cloud_png.network_unavailable);
        assert!(cloud_png.is_safe_notice_only());
        assert_eq!(cloud_png.type_badge_label(), "CLOUD · PNG");
        assert_ne!(cloud_png.type_badge_label(), "DOCX");
        assert_eq!(cloud_png.icon_name(), "cloud");

        let cloud_zip = QuickLookPayload::from_json(&json!({
            "exists": true,
            "cloudPlaceholder": true,
            "type": "document",
            "extension": ".zip",
            "name": "bundle.zip"
        }));
        assert_eq!(cloud_zip.type_badge_label(), "CLOUD · ZIP");
        assert_ne!(cloud_zip.type_badge_label(), "DOCX");

        let cloud_no_ext = QuickLookPayload::from_json(&json!({
            "exists": true,
            "cloudPlaceholder": true,
            "type": "document",
            "extension": "",
            "name": "README"
        }));
        assert_eq!(cloud_no_ext.type_badge_label(), "CLOUD");

        let offline_mp4 = QuickLookPayload::from_json(&json!({
            "exists": true,
            "networkUnavailable": true,
            "type": "document",
            "extension": "mp4",
            "name": "demo.mp4",
            "content": "## 网络路径当前不可达"
        }));
        assert!(!offline_mp4.cloud_placeholder);
        assert!(offline_mp4.network_unavailable);
        assert!(offline_mp4.is_safe_notice_only());
        assert_eq!(offline_mp4.type_badge_label(), "OFFLINE · MP4");
        assert_ne!(offline_mp4.type_badge_label(), "DOCX");
        assert_eq!(offline_mp4.icon_name(), "unlink");

        let offline_no_ext = QuickLookPayload::from_json(&json!({
            "exists": true,
            "networkUnavailable": true,
            "type": "document",
            "extension": ""
        }));
        assert_eq!(offline_no_ext.type_badge_label(), "OFFLINE");

        // 校验云占位与离线网络盘返回的图标名 100% 存在于内置 Lucide 矢量资产表
        for icon in [cloud_png.icon_name(), offline_mp4.icon_name()] {
            let path = crate::assets_icons::t3k_icon_path(icon);
            let loaded = crate::assets_icons::Tools3000Assets
                .load(path.as_ref())
                .expect("asset source load");
            assert!(loaded.is_some(), "missing embedded icon svg for {icon}");
        }

        // 常规无扩展名 document 仍保留 DOCX 兜底语义
        let plain_doc = QuickLookPayload::from_json(&json!({
            "exists": true,
            "type": "document",
            "extension": ""
        }));
        assert!(!plain_doc.is_safe_notice_only());
        assert_eq!(plain_doc.type_badge_label(), "DOCX");
    }

    #[test]
    fn cad_native_preview_auto_entry_and_classification_contract() {
        use serde_json::json;

        let cad_fallback_native = QuickLookPayload::from_json(&json!({
            "exists": true,
            "type": "cad_snapshot",
            "extension": "dwg",
            "designFallback": true,
            "nativePreviewAvailable": true
        }));
        assert!(cad_fallback_native.is_cad_preview());
        assert!(cad_fallback_native.should_auto_enter_native_preview());
        assert_eq!(cad_fallback_native.type_badge_label(), "DWG");

        let cad_fallback_no_handler = QuickLookPayload::from_json(&json!({
            "exists": true,
            "type": "cad_snapshot",
            "extension": "dwt",
            "designFallback": true,
            "nativePreviewAvailable": false
        }));
        assert!(cad_fallback_no_handler.is_cad_preview());
        assert!(!cad_fallback_no_handler.should_auto_enter_native_preview());
        assert_eq!(cad_fallback_no_handler.type_badge_label(), "DWT");

        let cad_decoded_snapshot = QuickLookPayload::from_json(&json!({
            "exists": true,
            "type": "image",
            "extension": "dwg",
            "previewNoteKind": "cad_snapshot",
            "nativePreviewAvailable": true
        }));
        assert!(cad_decoded_snapshot.is_cad_preview());
        assert!(!cad_decoded_snapshot.should_auto_enter_native_preview());
    }
}
