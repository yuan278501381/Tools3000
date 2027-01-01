use super::*;

// ═════════════════════════════════════════════════════════════════════════════
// 全仓统一「离线手动下载直链展示 + 本地导入校验热重载」纯数据驱动原语 (SSOT)
// ═════════════════════════════════════════════════════════════════════════════

/// 单个模型文件的镜像直链描述（对接后端 `downloadManifest.packs[].files[].urls[]`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelMirrorLink {
    pub label: String,
    pub host: String,
    pub url: String,
}

/// 单个规范模型文件条目（对接后端 `downloadManifest.packs[].files[]`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelFileSpec {
    pub file_name: String,
    pub expected_bytes: u64,
    pub min_bytes: u64,
    pub installed: bool,
    pub urls: Vec<OfflineModelMirrorLink>,
}

/// 离线模型包规格（对接后端 `downloadManifest.packs[]`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelPackSpec {
    pub pack_id: String,
    pub pack_title: String,
    pub target_dir: String,
    pub installed: bool,
    pub files: Vec<OfflineModelFileSpec>,
}

pub type OfflineModelStrActionFn = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type OfflineModelVoidActionFn = Rc<dyn Fn(&mut Window, &mut App)>;
pub type ClickCallback = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// 离线模型面板交互回调集合（纯回调解耦，不反向依赖任何业务视图）
pub struct OfflineModelPanelActions {
    pub on_copy_url: OfflineModelStrActionFn,
    pub on_open_url: OfflineModelStrActionFn,
    pub on_copy_all_urls: OfflineModelStrActionFn,
    pub on_import_files: OfflineModelVoidActionFn,
    pub on_import_folder: OfflineModelVoidActionFn,
    pub on_rescan: OfflineModelVoidActionFn,
    pub on_open_dir: OfflineModelStrActionFn,
}

/// 将预期文件字节数格式化为清晰的约略体积字符串（如 `~73.1 MB`、`~512 KB`）
pub fn format_expected_model_size(bytes: u64) -> String {
    if bytes == 0 {
        return i18n::t_or_str("", "体积未知", "Unknown size");
    }
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if bytes >= 1024 * 1024 {
        format!("~{:.1} MB", (bytes as f64) / MIB)
    } else if bytes >= 1024 {
        format!("~{:.0} KB", (bytes as f64) / KIB)
    } else {
        format!("~{bytes} B")
    }
}

/// 从后端 `downloadManifest` JSON 统一解析全部离线模型包清单
pub fn parse_offline_model_manifest(manifest: &serde_json::Value) -> Vec<OfflineModelPackSpec> {
    let default_target_dir = manifest
        .get("targetDir")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(packs_arr) = manifest.get("packs").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(packs_arr.len());
    for pack in packs_arr {
        let pack_id = pack
            .get("packId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if pack_id.is_empty() {
            continue;
        }
        let pack_title = pack
            .get("packTitle")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&pack_id)
            .to_string();
        let target_dir = pack
            .get("targetDir")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| default_target_dir.clone());
        let installed = pack
            .get("installed")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let files = pack
            .get("files")
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| {
                        let file_name = f
                            .get("fileName")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if file_name.is_empty() {
                            return None;
                        }
                        let expected_bytes = f
                            .get("expectedBytes")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let min_bytes = f
                            .get("minBytes")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let file_installed = f
                            .get("installed")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let urls = f
                            .get("urls")
                            .and_then(serde_json::Value::as_array)
                            .map(|uarr| {
                                uarr.iter()
                                    .filter_map(|u| {
                                        let url = u
                                            .get("url")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("")
                                            .trim()
                                            .to_string();
                                        if url.is_empty() {
                                            return None;
                                        }
                                        let host = u
                                            .get("host")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("")
                                            .trim()
                                            .to_string();
                                        let label = u
                                            .get("label")
                                            .and_then(serde_json::Value::as_str)
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .map(String::from)
                                            .unwrap_or_else(|| {
                                                if !host.is_empty() {
                                                    host.clone()
                                                } else {
                                                    i18n::t_or_str("", "镜像直链", "Mirror Link")
                                                }
                                            });
                                        Some(OfflineModelMirrorLink { label, host, url })
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        Some(OfflineModelFileSpec {
                            file_name,
                            expected_bytes,
                            min_bytes,
                            installed: file_installed,
                            urls,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        out.push(OfflineModelPackSpec {
            pack_id,
            pack_title,
            target_dir,
            installed,
            files,
        });
    }
    out
}

/// 按 `packId` 从后端 `downloadManifest` 中精准查找单个离线模型包
pub fn find_offline_pack_spec(
    manifest: &serde_json::Value,
    pack_id: &str,
) -> Option<OfflineModelPackSpec> {
    parse_offline_model_manifest(manifest)
        .into_iter()
        .find(|p| p.pack_id.eq_ignore_ascii_case(pack_id))
}

/// 汇总当前模型包的全部真实直链文本（带文件注释头，方便粘贴到浏览器或批量下载器）
pub fn collect_offline_pack_urls_text(pack: &OfflineModelPackSpec) -> String {
    let mut lines = Vec::new();
    for file in &pack.files {
        if file.urls.is_empty() {
            continue;
        }
        lines.push(format!(
            "# {} ({})",
            file.file_name,
            format_expected_model_size(file.expected_bytes)
        ));
        for mirror in &file.urls {
            lines.push(mirror.url.clone());
        }
    }
    lines.join("\n")
}

/// 全仓统一「离线手动下载直链展示 + 本地导入校验热重载」可复用面板原语
///
/// 对标 VS Code / Umi-OCR / Blender 离线安装体验：
///   1. 展示规范文件名 + 预计体积 + 已就绪/待下载状态徽章；
///   2. 展示全部真实镜像直链（ModelScope CN / HF-Mirror / 备源），长 URL 截断防溢出并悬停全文 Tooltip，
///      每条配「复制链接」与「浏览器打开」；
///   3. 底部统一工具栏提供「复制全部链接」「导入本地文件 / 压缩包 (.onnx/.zip)」「导入文件夹」
///      「重新扫描目录」「打开模型目录」。
pub fn offline_model_manifest_panel(
    id_prefix: impl Into<String>,
    pack: &OfflineModelPackSpec,
    is_narrow: bool,
    pal: GpuiPalette,
    actions: OfflineModelPanelActions,
) -> Div {
    let prefix = id_prefix.into();
    let total_files = pack.files.len();
    let ready_files = pack.files.iter().filter(|f| f.installed).count();
    let all_urls_text = collect_offline_pack_urls_text(pack);
    let has_any_url = !all_urls_text.is_empty();
    let target_dir = pack.target_dir.clone();

    let copy_all_cb = actions.on_copy_all_urls.clone();
    let import_files_cb = actions.on_import_files.clone();
    let import_folder_cb = actions.on_import_folder.clone();
    let rescan_cb = actions.on_rescan.clone();
    let open_dir_cb = actions.on_open_dir.clone();

    let ready_pill_text = {
        let tmpl = i18n::t_or_str(
            "",
            "{{ready}}/{{total}} 文件已就绪",
            "{{ready}}/{{total}} files ready",
        );
        tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[
                ("ready", &ready_files.to_string()),
                ("total", &total_files.to_string()),
            ],
            is_rtl(),
        )
    };
    let target_dir_label = {
        let tmpl = i18n::t_or_str("", "目标目录：{{dir}}", "Target directory: {{dir}}");
        tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[("dir", target_dir.as_str())],
            is_rtl(),
        )
    };

    v_flex()
        .w_full()
        .min_w_0()
        .p(px(12.0))
        .rounded(px(R_CARD))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(px(10.0))
        // ── 顶部标题栏：说明 + 文件就绪计数 ──
        .child(
            h_dir()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .gap(spx(6.0))
                        .items_center()
                        .min_w_0()
                        .child(lucide_svg("link", scale_dim(13.5)).text_color(pal.accent_text))
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or(
                                    "",
                                    "离线手动下载直链与本地导入",
                                    "Offline Direct Download Links & Local Import",
                                )),
                        ),
                )
                .child(status_pill(
                    if total_files > 0 && ready_files == total_files {
                        pal.success
                    } else if ready_files > 0 {
                        pal.accent
                    } else {
                        pal.warning
                    },
                    ready_pill_text,
                    pal,
                )),
        )
        // ── 目标存放目录（截断防溢出 + 悬停全文） ──
        .when(!target_dir.is_empty(), |col| {
            col.child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(5.0))
                    .items_center()
                    .child(lucide_svg("folder", 12.5).text_color(pal.text_muted))
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("{prefix}-target-dir")),
                            target_dir_label,
                            TYPE_CAPTION,
                            FontWeight::MEDIUM,
                            pal.text_muted,
                        )
                        .flex_1()
                        .font_family(cached_mono_font_family()),
                    ),
            )
        })
        // ── 规范文件与镜像直链清单 ──
        .child(if pack.files.is_empty() {
            div()
                .w_full()
                .px(spx(10.0))
                .py(spx(8.0))
                .rounded(spx(R_CONTROL))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.border_hairline)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_normal()
                .text_start_dir()
                .text_color(pal.text_muted)
                .child(i18n::t_or(
                    "",
                    "联机状态就绪后将自动展示官方镜像直链；您也可直接点击下方按钮导入已下载的 .onnx / .zip 模型包。",
                    "Official mirror links will appear automatically once connected; you can also import downloaded .onnx / .zip model packs below.",
                ))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(8.0))
                .children(pack.files.iter().enumerate().map(|(fi, file)| {
                    let size_lbl = ltr_isolate(&format_expected_model_size(file.expected_bytes));
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(if file.installed {
                            pal.accent_border
                        } else {
                            pal.border_hairline
                        })
                        .gap(px(7.0))
                        // 文件名 + 预计体积 + 就绪状态
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(code_badge(&file.file_name, pal))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .tabular_nums()
                                                .whitespace_nowrap()
                                                .text_color(pal.text_muted)
                                                .child(size_lbl),
                                        ),
                                )
                                .child(if file.installed {
                                    status_pill(
                                        pal.success,
                                        i18n::t_or_str("", "已就绪", "Ready"),
                                        pal,
                                    )
                                } else {
                                    status_pill(
                                        pal.warning,
                                        i18n::t_or_str("", "待下载", "Pending"),
                                        pal,
                                    )
                                }),
                        )
                        // 全部真实镜像直链列表
                        .children(file.urls.iter().enumerate().map(|(ui, mirror)| {
                            let url_copy = mirror.url.clone();
                            let url_open = mirror.url.clone();
                            let on_copy = actions.on_copy_url.clone();
                            let on_open = actions.on_open_url.clone();
                            
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .when(is_narrow, |d| d.flex_col().items_stretch())
                                .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                .gap(px(6.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(R_CHIP))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(micro_tag(
                                            ltr_isolate(&mirror.label).to_string(),
                                            ui == 0,
                                            pal,
                                        ))
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!(
                                                    "{prefix}-f{fi}-u{ui}-txt"
                                                )),
                                                ltr_isolate(&mirror.url).to_string(),
                                                TYPE_CAPTION,
                                                FontWeight::MEDIUM,
                                                pal.text_secondary,
                                            )
                                            .flex_1()
                                            .font_family(cached_mono_font_family()),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            t3k_button(
                                                SharedString::from(format!(
                                                    "{prefix}-f{fi}-u{ui}-cp"
                                                )),
                                                i18n::t_or("", "复制链接", "Copy Link"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .px(px(9.0))
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(move |_, window, cx| {
                                                on_copy(url_copy.clone(), window, cx);
                                            }),
                                        )
                                        .child(
                                            t3k_button(
                                                SharedString::from(format!(
                                                    "{prefix}-f{fi}-u{ui}-open"
                                                )),
                                                i18n::t_or("", "浏览器打开", "Open in Browser"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .px(px(9.0))
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(move |_, window, cx| {
                                                on_open(url_open.clone(), window, cx);
                                            }),
                                        ),
                                )
                        }))
                }))
                .into_any_element()
        })
        // ── 底部统一离线导入工具栏 ──
        .child(
            h_dir()
                .w_full()
                .min_w_0()
                .pt(px(2.0))
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .when(has_any_url, |bar| {
                    let payload_all = all_urls_text.clone();
                    bar.child(
                        t3k_button(
                            SharedString::from(format!("{prefix}-copy-all")),
                            i18n::t_or("", "复制全部链接", "Copy All Links"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .px(px(10.0))
                        .icon(t3k_btn_icon("copy"))
                        .on_click(move |_, window, cx| {
                            copy_all_cb(payload_all.clone(), window, cx);
                        }),
                    )
                })
                .child(
                    t3k_button(
                        SharedString::from(format!("{prefix}-import-files")),
                        i18n::t_or(
                            "",
                            "导入本地文件 / 压缩包 (.onnx/.zip)",
                            "Import Files / Archive (.onnx/.zip)",
                        ),
                        BTN_H_COMPACT,
                    )
                    .primary()
                    .px(px(11.0))
                    .icon(t3k_btn_icon("upload"))
                    .on_click(move |_, window, cx| {
                        import_files_cb(window, cx);
                    }),
                )
                .child(
                    t3k_button(
                        SharedString::from(format!("{prefix}-import-folder")),
                        i18n::t_or("", "导入文件夹", "Import Folder"),
                        BTN_H_COMPACT,
                    )
                    .outline()
                    .px(px(10.0))
                    .icon(t3k_btn_icon("folder-input"))
                    .on_click(move |_, window, cx| {
                        import_folder_cb(window, cx);
                    }),
                )
                .child(
                    t3k_button(
                        SharedString::from(format!("{prefix}-rescan")),
                        i18n::t_or("", "重新扫描目录", "Rescan Directory"),
                        BTN_H_COMPACT,
                    )
                    .outline()
                    .px(px(10.0))
                    .icon(t3k_btn_icon("refresh-cw"))
                    .on_click(move |_, window, cx| {
                        rescan_cb(window, cx);
                    }),
                )
                .when(!target_dir.is_empty(), |bar| {
                    let dir_arg = target_dir.clone();
                    bar.child(
                        t3k_button(
                            SharedString::from(format!("{prefix}-open-dir")),
                            i18n::t_or("", "打开模型目录", "Open Model Folder"),
                            BTN_H_COMPACT,
                        )
                        .ghost()
                        .px(px(10.0))
                        .icon(t3k_btn_icon("folder-open"))
                        .on_click(move |_, window, cx| {
                            open_dir_cb(dir_arg.clone(), window, cx);
                        }),
                    )
                }),
        )
}
