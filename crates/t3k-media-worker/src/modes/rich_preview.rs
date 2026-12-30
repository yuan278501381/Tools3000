//! 富格式文档、CAD/设计/3D、压缩包、字体与快捷方式无状态预览调度核心 (`RichPreviewHandler`)。
//!
//! 职责边界（M5 vs M6 严格分层）：
//! - M5 在本模块仅实现无状态预览调度核心（`RichPreviewAction`、`RichPreviewRequest`、
//!   `RichPreviewResponse`、`RichPreviewHandler::execute_request`）及单元测试，绝不引用 `WorkerMode::RichPreview`；
//! - 全部磁盘探测统一走 `t3k_system::safe_path::probe_path_safe`，严守云按需占位符 0 水合与离线网络毫秒级降级；
//! - 顶层扁平输出字段 1:1 对齐 GPUI `QuickLookPayload::from_json`：
//!   `exists`, `path`, `name`, `extension`, `type`, `isDirectory`, `size`, `formattedSize`,
//!   `modified`, `dataUri`, `imageWidth`, `imageHeight`, `designMeta`, `designFallback`,
//!   `dxfData`, `meshData`, `archiveData`, `fontData`, `lnkInfo`, `error`。

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_system::lnk_parser::{LnkParseOptions, parse_lnk_bytes};
use t3k_system::safe_path::{ProbeStatus, SafeProbeOptions, probe_path_safe};

use super::archive_preview::{
    ArchiveExtractResult, extract_archive_safe, format_bytes_human, inspect_archive,
};
use super::cad_preview::{
    extract_3d_mesh_preview, extract_ai_eps_cdr_preview, extract_dwg_preview, extract_dxf_preview,
    extract_psd_preview, extract_svg_preview,
};
use super::font_preview::inspect_font_file;

/// 隔离富预览调度操作类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RichPreviewAction {
    #[default]
    Inspect,
    #[serde(alias = "extractArchive")]
    ExtractArchive,
}

/// 无状态富格式预览请求契约。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RichPreviewRequest {
    #[serde(default)]
    pub action: RichPreviewAction,
    pub path: String,
    #[serde(default, alias = "targetDir")]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub entry_path: Option<String>,
    #[serde(default)]
    pub trace_id: String,
}

/// 顶层扁平 QuickLook 预览响应（1:1 对齐 GPUI `QuickLookPayload::from_json`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RichPreviewResponse {
    pub ok: bool,
    pub exists: bool,
    pub path: String,
    pub name: String,
    pub extension: String,
    #[serde(rename = "type")]
    pub file_type: String,
    pub is_directory: bool,
    pub size: u64,
    pub formatted_size: String,
    pub modified: String,
    pub data_uri: String,
    pub image_width: u32,
    pub image_height: u32,
    pub design_meta: String,
    pub design_fallback: bool,
    pub cloud_placeholder: bool,
    pub network_unavailable: bool,
    pub encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted_file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extracted_files: Vec<String>,
    #[serde(default)]
    pub extracted_count: usize,
    #[serde(default)]
    pub skipped_encrypted: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dxf_data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lnk_info: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_result: Option<ArchiveExtractResult>,
    pub error: String,
}

impl Default for RichPreviewResponse {
    fn default() -> Self {
        Self {
            ok: false,
            exists: false,
            path: String::new(),
            name: String::new(),
            extension: String::new(),
            file_type: "binary".to_string(),
            is_directory: false,
            size: 0,
            formatted_size: "0 B".to_string(),
            modified: "-".to_string(),
            data_uri: String::new(),
            image_width: 0,
            image_height: 0,
            design_meta: String::new(),
            design_fallback: false,
            cloud_placeholder: false,
            network_unavailable: false,
            encrypted: false,
            content: None,
            output_dir: None,
            extracted_file: None,
            extracted_files: Vec::new(),
            extracted_count: 0,
            skipped_encrypted: 0,
            dxf_data: None,
            mesh_data: None,
            archive_data: None,
            font_data: None,
            lnk_info: None,
            extract_result: None,
            error: String::new(),
        }
    }
}

fn format_system_time_local(st: std::time::SystemTime) -> String {
    let Ok(dur) = st.duration_since(UNIX_EPOCH) else {
        return "-".to_string();
    };
    let secs = dur.as_secs();
    let sec_day = secs % 86_400;
    let hour = sec_day / 3600;
    let min = (sec_day % 3600) / 60;
    let z = (secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}

/// 富格式无状态预览调度器。
pub struct RichPreviewHandler;

impl RichPreviewHandler {
    /// 执行无状态预览或安全压缩包提取，直接产出扁平 GPUI `QuickLookPayload` 兼容结构。
    pub fn execute_request(req: &RichPreviewRequest) -> RichPreviewResponse {
        let trimmed = req.path.trim();
        let path_obj = Path::new(trimmed);
        let name = path_obj
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let ext = path_obj
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut resp = RichPreviewResponse {
            path: trimmed.to_string(),
            name,
            extension: ext.clone(),
            ..Default::default()
        };

        if trimmed.is_empty() {
            resp.error = "missing input path".to_string();
            return resp;
        }

        let probe = probe_path_safe(path_obj, &SafeProbeOptions::default());
        match probe.status {
            ProbeStatus::CloudPlaceholderBlocked => {
                resp.exists = true;
                resp.cloud_placeholder = true;
                resp.size = probe.file_size;
                resp.formatted_size = format_bytes_human(probe.file_size);
                resp.content = Some(
                    "此文件当前仅存储在云端（OneDrive/云盘按需占位），QuickLook 为保护流量与响应速度未触发自动下载。请先在资源管理器中下载后再预览。"
                        .to_string(),
                );
                resp.ok = true;
                return resp;
            }
            ProbeStatus::NetworkTimeout | ProbeStatus::CircuitOpen => {
                resp.exists = true;
                resp.network_unavailable = true;
                resp.content = Some(
                    "网络路径当前不可达或响应超时，已安全熔断保护界面不卡顿。请检查共享目录或连接状态后重试。"
                        .to_string(),
                );
                resp.error = "network path unavailable".to_string();
                return resp;
            }
            ProbeStatus::NotFound | ProbeStatus::AccessDenied | ProbeStatus::Error => {
                resp.exists = false;
                resp.error = format!("path probe failed: {:?}", probe.status);
                return resp;
            }
            ProbeStatus::Ok => {}
        }

        let eff_path = Path::new(&probe.resolved_path);
        resp.path = probe.resolved_path.clone();
        resp.exists = true;
        resp.is_directory = probe.is_directory;

        if let Ok(meta) = std::fs::metadata(eff_path) {
            resp.size = meta.len();
            resp.formatted_size = format_bytes_human(meta.len());
            if let Ok(mtime) = meta.modified() {
                resp.modified = format_system_time_local(mtime);
            }
        }

        if req.action == RichPreviewAction::ExtractArchive {
            let out_dir = req
                .output_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join("t3k_archive_extract"));
            let ext_res = extract_archive_safe(
                eff_path,
                &out_dir,
                req.entry_path.as_deref(),
            );
            resp.ok = ext_res.ok;
            resp.file_type = "archive".to_string();
            if let Some(ref e) = ext_res.error {
                resp.error = e.clone();
            }
            resp.output_dir = Some(ext_res.output_dir.clone());
            resp.extracted_file = ext_res.extracted_files.first().cloned();
            resp.extracted_files = ext_res.extracted_files.clone();
            resp.extracted_count = ext_res.extracted_count;
            resp.skipped_encrypted = ext_res.skipped_encrypted;
            resp.extract_result = Some(ext_res);
            return resp;
        }

        match ext.as_str() {
            "lnk" => {
                resp.file_type = "lnk".to_string();
                if let Ok(bytes) = std::fs::read(eff_path)
                    && let Some(lnk) = parse_lnk_bytes(
                        &bytes,
                        LnkParseOptions {
                            parent_dir: eff_path.parent(),
                            check_filesystem: false,
                        },
                    )
                {
                    resp.ok = true;
                    resp.lnk_info = Some(json!({
                        "targetPath": lnk.target_path,
                        "arguments": lnk.arguments,
                        "workingDir": lnk.working_dir,
                        "description": lnk.description,
                        "iconLocation": lnk.icon_location,
                        "iconIndex": lnk.icon_index,
                        "targetIsDirectory": lnk.target_is_directory,
                        "rejectedNetworkTarget": lnk.rejected_network_target,
                    }));
                } else {
                    resp.error = "failed to parse lnk shortcut".to_string();
                }
            }
            "dwg" | "dwt" | "dws" | "dwf" | "dwfx" => {
                resp.file_type = "cad_snapshot".to_string();
                let cad = extract_dwg_preview(eff_path);
                resp.ok = cad.ok;
                resp.data_uri = cad.data_uri;
                resp.image_width = cad.width;
                resp.image_height = cad.height;
                resp.design_meta = cad.meta_summary;
                resp.design_fallback = cad.design_fallback;
            }
            "dxf" => {
                resp.file_type = "cad_dxf".to_string();
                let dxf = extract_dxf_preview(eff_path, 30_000);
                resp.ok = dxf.ok;
                resp.data_uri = dxf.preview_data_uri.clone();
                resp.image_width = dxf.preview_width;
                resp.image_height = dxf.preview_height;
                resp.design_meta = format!("DXF · {} 图元 · {} 图层", dxf.total_entities, dxf.layers.len());
                resp.dxf_data = Some(json!({
                    "totalEntities": dxf.total_entities,
                    "bounds": dxf.bounds,
                    "layers": dxf.layers,
                    "entities": dxf.entities,
                }));
            }
            "psd" | "psb" => {
                resp.file_type = "psd".to_string();
                let psd = extract_psd_preview(eff_path);
                resp.ok = psd.ok;
                resp.data_uri = psd.data_uri;
                resp.image_width = psd.width;
                resp.image_height = psd.height;
                resp.design_meta = psd.meta_summary;
                resp.design_fallback = psd.design_fallback;
            }
            "svg" => {
                resp.file_type = "vector_design".to_string();
                let svg = extract_svg_preview(eff_path);
                resp.ok = svg.ok;
                resp.data_uri = svg.data_uri;
                resp.image_width = svg.width;
                resp.image_height = svg.height;
                resp.design_meta = svg.meta_summary;
                resp.design_fallback = svg.design_fallback;
            }
            "ai" | "eps" => {
                resp.file_type = "vector_design".to_string();
                let vec_res = extract_ai_eps_cdr_preview(eff_path, &ext);
                resp.ok = vec_res.ok || !vec_res.meta_summary.is_empty();
                resp.data_uri = vec_res.data_uri;
                resp.image_width = vec_res.width;
                resp.image_height = vec_res.height;
                resp.design_meta = vec_res.meta_summary;
                resp.design_fallback = vec_res.design_fallback;
            }
            "cdr" => {
                resp.file_type = "cdr".to_string();
                let cdr = extract_ai_eps_cdr_preview(eff_path, "cdr");
                resp.ok = cdr.ok;
                resp.data_uri = cdr.data_uri;
                resp.image_width = cdr.width;
                resp.image_height = cdr.height;
                resp.design_meta = cdr.meta_summary;
                resp.design_fallback = cdr.design_fallback;
            }
            "stl" | "obj" => {
                resp.file_type = "model_3d".to_string();
                let mesh = extract_3d_mesh_preview(eff_path, &ext, 50_000);
                resp.ok = mesh.ok;
                resp.data_uri = mesh.preview_data_uri.clone();
                resp.image_width = mesh.preview_width;
                resp.image_height = mesh.preview_height;
                resp.design_meta = format!(
                    "{} · {} 三角面",
                    mesh.format_label, mesh.total_triangles
                );
                resp.mesh_data = Some(json!({
                    "formatLabel": mesh.format_label,
                    "totalTriangles": mesh.total_triangles,
                    "sampledTriangles": mesh.sampled_triangles,
                    "dimensions": mesh.dimensions,
                    "positionsBase64": mesh.positions_base64,
                }));
            }
            "zip" | "jar" | "apk" | "whl" | "nupkg" | "vsix" | "xpi" | "epub" | "tar" | "tgz"
            | "gz" | "7z" | "rar" => {
                resp.file_type = "archive".to_string();
                let arch = inspect_archive(eff_path);
                resp.ok = arch.ok;
                resp.encrypted = arch.encrypted;
                resp.archive_data = serde_json::to_value(&arch).ok();
            }
            "ttf" | "otf" | "ttc" | "woff" | "woff2" => {
                resp.file_type = "font".to_string();
                let mut font = inspect_font_file(eff_path);
                resp.ok = font.ok;
                resp.data_uri = std::mem::take(&mut font.sample_data_uri);
                resp.image_width = font.sample_width;
                resp.image_height = font.sample_height;
                resp.font_data = Some(json!({
                    "ok": font.ok,
                    "format": font.format,
                    "familyName": font.family_name,
                    "subfamilyName": font.subfamily_name,
                    "fullName": font.full_name,
                    "version": font.version,
                    "copyright": font.copyright,
                    "designer": font.designer,
                    "glyphCount": font.glyph_count,
                    "weightClass": font.weight_class,
                    "isItalic": font.is_italic,
                    "isVariable": font.is_variable,
                    "hasCjkSupport": font.has_cjk_support,
                    "faceCount": font.face_count,
                    "faceNames": font.face_names,
                    "axes": font.axes,
                }));
            }
            _ => {
                resp.file_type = "binary".to_string();
                resp.error = format!("unsupported rich preview extension: {ext}");
            }
        }

        resp
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "t3k_rich_{tag}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rich_preview_outputs_flat_gpui_payload_for_svg_obj_and_lnk() {
        let dir = unique_dir("dispatch");

        // 1. SVG -> vector_design + dataUri + flat keys
        let svg_p = dir.join("icon.svg");
        std::fs::write(
            &svg_p,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="24" fill="#10b981"/></svg>"##,
        )
        .unwrap();
        let svg_resp = RichPreviewHandler::execute_request(&RichPreviewRequest {
            action: RichPreviewAction::Inspect,
            path: svg_p.to_string_lossy().into_owned(),
            ..Default::default()
        });
        assert!(svg_resp.ok);
        let v = serde_json::to_value(&svg_resp).unwrap();
        let obj = v.as_object().unwrap();
        for required_key in [
            "exists",
            "path",
            "name",
            "extension",
            "type",
            "isDirectory",
            "size",
            "formattedSize",
            "modified",
            "dataUri",
            "imageWidth",
            "imageHeight",
            "designMeta",
            "designFallback",
            "error",
        ] {
            assert!(obj.contains_key(required_key), "missing key: {required_key}");
        }
        assert_eq!(obj["type"], json!("vector_design"));
        assert!(obj["dataUri"].as_str().unwrap().starts_with("data:image/png;base64,"));

        // 2. OBJ -> model_3d + meshData
        let obj_p = dir.join("box.obj");
        std::fs::write(&obj_p, "v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n").unwrap();
        let obj_resp = RichPreviewHandler::execute_request(&RichPreviewRequest {
            action: RichPreviewAction::Inspect,
            path: obj_p.to_string_lossy().into_owned(),
            ..Default::default()
        });
        assert!(obj_resp.ok);
        assert_eq!(obj_resp.file_type, "model_3d");
        let mesh = obj_resp.mesh_data.unwrap();
        assert_eq!(mesh["totalTriangles"], json!(1));
        assert!(!mesh["positionsBase64"].as_str().unwrap().is_empty());

        // 3. LNK -> lnkInfo
        let lnk_p = dir.join("shortcut.lnk");
        let mut lnk_buf = vec![0u8; 76];
        lnk_buf[0..4].copy_from_slice(&76u32.to_le_bytes());
        lnk_buf[4..20].copy_from_slice(&t3k_system::lnk_parser::LNK_CLSID_BYTES);
        lnk_buf[20..24].copy_from_slice(
            &(t3k_system::lnk_parser::LINK_FLAG_HAS_NAME | t3k_system::lnk_parser::LINK_FLAG_IS_UNICODE)
                .to_le_bytes(),
        );
        let desc = "Test Shortcut";
        let units: Vec<u16> = desc.encode_utf16().collect();
        lnk_buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            lnk_buf.extend_from_slice(&u.to_le_bytes());
        }
        lnk_buf.extend_from_slice(&0u32.to_le_bytes());
        std::fs::write(&lnk_p, &lnk_buf).unwrap();

        let lnk_resp = RichPreviewHandler::execute_request(&RichPreviewRequest {
            action: RichPreviewAction::Inspect,
            path: lnk_p.to_string_lossy().into_owned(),
            ..Default::default()
        });
        assert!(lnk_resp.ok);
        assert_eq!(lnk_resp.file_type, "lnk");
        assert_eq!(lnk_resp.lnk_info.unwrap()["description"], json!("Test Shortcut"));

        // 4. TAR.GZ -> archiveData + ExtractArchive
        let tgz_p = dir.join("demo.tar.gz");
        {
            use std::io::Write;
            let mut hdr = [0u8; 512];
            let name = b"hello.txt";
            hdr[..name.len()].copy_from_slice(name);
            hdr[100..108].copy_from_slice(b"0000644\0");
            let data = b"hello archive";
            hdr[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
            hdr[136..148].copy_from_slice(b"14000000000\0");
            hdr[148..156].copy_from_slice(b"        ");
            hdr[156] = b'0';
            hdr[257..263].copy_from_slice(b"ustar\0");
            let sum: u64 = hdr.iter().map(|&b| b as u64).sum();
            hdr[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());

            let mut tar = hdr.to_vec();
            tar.extend_from_slice(data);
            tar.resize(512 + 512 + 1024, 0);
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(&tar).unwrap();
            std::fs::write(&tgz_p, enc.finish().unwrap()).unwrap();
        }
        let arch_resp = RichPreviewHandler::execute_request(&RichPreviewRequest {
            action: RichPreviewAction::Inspect,
            path: tgz_p.to_string_lossy().into_owned(),
            ..Default::default()
        });
        assert!(arch_resp.ok);
        assert_eq!(arch_resp.file_type, "archive");
        assert_eq!(arch_resp.archive_data.unwrap()["format"], json!("TAR.GZ"));

        let out_ext = dir.join("ext_out");
        let ext_resp = RichPreviewHandler::execute_request(&RichPreviewRequest {
            action: RichPreviewAction::ExtractArchive,
            path: tgz_p.to_string_lossy().into_owned(),
            output_dir: Some(out_ext.to_string_lossy().into_owned()),
            entry_path: Some("   ".to_string()),
            ..Default::default()
        });
        assert!(ext_resp.ok);
        let ext_json = serde_json::to_value(&ext_resp).unwrap();
        assert_eq!(ext_json["outputDir"], json!(out_ext.to_string_lossy().as_ref()));
        assert!(ext_json["extractedFile"].as_str().unwrap().ends_with("hello.txt"));
        assert_eq!(ext_json["extractedCount"], json!(1));
        assert_eq!(
            std::fs::read_to_string(out_ext.join("hello.txt")).unwrap(),
            "hello archive"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
