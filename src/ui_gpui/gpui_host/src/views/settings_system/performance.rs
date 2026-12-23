// ─────────────────────────────────────────────────────────────────────────────
// settings_system/performance.rs — 性能与内存治理工作台 (performance)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 将秒数格式化为清晰中文时长（如 45 秒 / 3 分钟 / 1 分 30 秒）
fn format_duration_zh(sec: u64) -> String {
    if sec >= 60 {
        let mins = sec / 60;
        let rem = sec % 60;
        if rem == 0 {
            i18n::tr_zh_fmt_str("{{count}} 分钟", &[("count", &format!("{}", mins))])
        } else {
            i18n::tr_zh_fmt_str("{{mins}} 分 {{rem}} 秒", &[("mins", &format!("{}", mins)), ("rem", &format!("{}", rem))])
        }
    } else {
        i18n::tr_zh_fmt_str("{{count}} 秒", &[("count", &format!("{}", sec))])
    }
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 性能与内存治理工作台 (performance) — 紧凑遥测与单行画像 + 双模策略与阈值 + 折叠 22 项矩阵
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_performance_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hw = self.perf_profile.get("hardware");
        let budgets = self.perf_profile.get("budgets");

        let mem_tier_raw = hw.and_then(|h| h.get("memoryTier")).and_then(Value::as_str).unwrap_or("standard");
        let total_gb = hw.and_then(|h| h.get("totalMemoryGB")).and_then(Value::as_f64).unwrap_or(0.0);
        let storage_raw = hw.and_then(|h| h.get("storageType")).and_then(Value::as_str).unwrap_or("ssd");
        let app_data_hdd = hw.and_then(|h| h.get("appDataOnHdd")).and_then(Value::as_bool).unwrap_or(false);
        let os_raw = hw.and_then(|h| h.get("osGeneration")).and_then(Value::as_str).unwrap_or("win11");
        let is_remote = hw.and_then(|h| h.get("isRemoteSession")).and_then(Value::as_bool).unwrap_or(false);
        let gpu_cls_raw = hw.and_then(|h| h.get("gpuClass")).and_then(Value::as_str).unwrap_or("integrated");
        let vram_mb = hw.and_then(|h| h.get("dedicatedVramMB")).and_then(Value::as_u64).unwrap_or(0);

        let pin_budget_mb = budgets.and_then(|b| b.get("pinHotPixelBudgetMB")).and_then(Value::as_u64).unwrap_or(96);
        let hist_budget_mb = budgets.and_then(|b| b.get("captureHistoryMaxMemoryMB")).and_then(Value::as_u64).unwrap_or(64);
        let ocr_idle_sec = budgets.and_then(|b| b.get("ocrWorkerIdleExitSec")).and_then(Value::as_u64).unwrap_or(180);
        let clip_idle_min = budgets.and_then(|b| b.get("clipboardIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(15);
        let idle_ws_mb = budgets.and_then(|b| b.get("idlePrivateWsWatermarkMB")).and_then(Value::as_u64).unwrap_or(64);
        let hdd_guard = budgets.and_then(|b| b.get("hddPagefileGuardActive")).and_then(Value::as_bool).unwrap_or(false);
        let inpaint_dml = budgets.and_then(|b| b.get("inpaintUseDirectMlGpu")).and_then(Value::as_bool).unwrap_or(true);
        let inpaint_side = budgets.and_then(|b| b.get("inpaintMaxInferSide")).and_then(Value::as_u64).unwrap_or(1024);
        let reduced_gpu = hw
            .and_then(|h| {
                h.get("reducedGpuEffects")
                    .or_else(|| h.get("reducedWebViewGpuEffects"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(is_remote);

        // 实时读取后端 perf_profile["budgets"] 下发的 GPUI 四级内存治理阈值（SSD / HDD 双档）
        let gpui_idle_exit_ssd_sec = budgets
            .and_then(|b| b.get("gpuiIdleExitSsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(45);
        let gpui_idle_exit_hdd_sec = budgets
            .and_then(|b| b.get("gpuiIdleExitHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(600);
        let gpui_popup_destroy_ssd_sec = budgets
            .and_then(|b| b.get("gpuiPopupIdleDestroySsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(45);
        let gpui_popup_destroy_hdd_sec = budgets
            .and_then(|b| b.get("gpuiPopupIdleDestroyHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(120);
        let gpui_search_destroy_ssd_sec = budgets
            .and_then(|b| b.get("gpuiSearchIdleDestroySsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(180);
        let gpui_search_destroy_hdd_sec = budgets
            .and_then(|b| b.get("gpuiSearchIdleDestroyHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(600);
        let gpui_ql_destroy_ssd_sec = budgets
            .and_then(|b| b.get("gpuiQuickLookIdleDestroySsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(60);
        let gpui_ql_destroy_hdd_sec = budgets
            .and_then(|b| b.get("gpuiQuickLookIdleDestroyHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(180);

        // 实时联动用户设置域（严格对齐 search.memoryMode 真实后端协议：full_resident / idle_trim / idle_stop）
        let search_dom = self.domains.get("search");
        let search_mem_mode = search_dom
            .and_then(|s| s.get("memoryMode"))
            .and_then(Value::as_str)
            .unwrap_or("idle_trim");
        let search_idle_trim_min = search_dom
            .and_then(|s| s.get("idleTrimMinutes"))
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
            .unwrap_or(2);
        let search_idle_stop_min = search_dom
            .and_then(|s| s.get("idleStopMinutes"))
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
            .unwrap_or(30);
        let search_mem_zh = match search_mem_mode {
            "full_resident" | "resident" | "full" => i18n::tr_zh_str("全量常驻"),
            "idle_stop" | "stop" => i18n::tr_zh_fmt_str("闲置 {{search_idle_stop_min}} 分钟停服", &[("search_idle_stop_min", &format!("{}", search_idle_stop_min))]),
            _ => i18n::tr_zh_fmt_str("闲置 {{search_idle_trim_min}} 分钟收缩", &[("search_idle_trim_min", &format!("{}", search_idle_trim_min))]),
        };
        let search_resident = search_dom
            .and_then(|s| s.get("keepWindowResident"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let wm_enabled = self
            .domains
            .get("window_manager")
            .and_then(|w| w.get("enabled").or_else(|| w.pointer("/settings/enabled")))
            .and_then(Value::as_bool)
            .unwrap_or(self.wm_enabled);

        // 单行极简 4 维跨硬件自适应画像文案
        let mem_tier_short = match mem_tier_raw.to_ascii_lowercase().as_str() {
            "low" | "constrained" | "compact" => i18n::t_or_str("", "紧凑档", "Compact"),
            "high" | "high_capacity" | "highcapacity" | "abundant" => {
                i18n::t_or_str("", "充裕档", "High")
            }
            _ => i18n::t_or_str("", "均衡档", "Balanced"),
        };
        let mem_hw_label = if total_gb > 0.0 {
            fmt_bilingual(
                "{{gb}} GB RAM · {{tier}}",
                "{{gb}} GB RAM · {{tier}}",
                &[
                    ("gb", &format!("{total_gb:.0}")),
                    ("tier", &mem_tier_short),
                ],
            )
        } else {
            match mem_tier_raw.to_ascii_lowercase().as_str() {
                "low" | "constrained" | "compact" => i18n::tr_zh_str("低内存保守档"),
                "high" | "high_capacity" | "highcapacity" | "abundant" => i18n::tr_zh_str("高容量充裕档"),
                _ => i18n::tr_zh_str("均衡自适应档"),
            }
        };
        let storage_hw_label = match storage_raw.to_ascii_lowercase().as_str() {
            "hdd" | "mechanical" => i18n::t_or_str("", "机械盘 HDD · 防抖护栏", "HDD · Guard Active"),
            "nvme" if app_data_hdd => i18n::t_or_str("", "固态盘 NVMe · 数据盘 HDD 护栏", "NVMe · Data on HDD"),
            "nvme" => i18n::t_or_str("", "固态盘 NVMe", "NVMe SSD"),
            _ if app_data_hdd || hdd_guard => i18n::t_or_str("", "机械盘防抖护栏已激活", "HDD Guard Active"),
            _ => i18n::t_or_str("", "固态盘 SSD", "SSD"),
        };
        let os_zh = match os_raw.to_ascii_lowercase().as_str() {
            "win10" => "Windows 10".to_string(),
            "win11" => "Windows 11".to_string(),
            "server" => "Windows Server".to_string(),
            _ => i18n::tr_zh_str("Windows 桌面环境"),
        };
        let os_hw_label = if is_remote {
            fmt_bilingual("{{os}} · 远程降效", "{{os}} · RDP Lite", &[("os", &os_zh)])
        } else if reduced_gpu {
            fmt_bilingual("{{os}} · 轻量合成", "{{os}} · Lite GPU", &[("os", &os_zh)])
        } else if os_raw.eq_ignore_ascii_case("win11") {
            fmt_bilingual("{{os}} 原生圆角", "{{os}} Native DWM", &[("os", &os_zh)])
        } else {
            os_zh
        };
        let gpu_hw_label = match gpu_cls_raw.to_ascii_lowercase().as_str() {
            "discrete" | "dedicated" => {
                if inpaint_dml {
                    if vram_mb > 0 {
                        fmt_bilingual(
                            "独显 DirectML 加速 ({{gb}} GB)",
                            "Discrete DirectML ({{gb}} GB)",
                            &[("gb", &format!("{:.0}", vram_mb as f64 / 1024.0))],
                        )
                    } else {
                        i18n::t_or_str("", "独显 DirectML 加速", "Discrete DirectML")
                    }
                } else {
                    fmt_bilingual(
                        "独显 · CPU 推理 ≤{{side}}px",
                        "Discrete · CPU ≤{{side}}px",
                        &[("side", &inpaint_side.to_string())],
                    )
                }
            }
            "software" | "warp" | "cpu" => fmt_bilingual(
                "软件渲染 · CPU ≤{{side}}px",
                "Software · CPU ≤{{side}}px",
                &[("side", &inpaint_side.to_string())],
            ),
            _ => {
                if inpaint_dml {
                    i18n::t_or_str("", "核显 DirectML 加速", "iGPU DirectML")
                } else {
                    fmt_bilingual(
                        "核显 · CPU 推理 ≤{{side}}px",
                        "iGPU · CPU ≤{{side}}px",
                        &[("side", &inpaint_side.to_string())],
                    )
                }
            }
        };
        let gpu_hw_tip = {
            let adapter = self.diag.gpu.primary_adapter_name.trim();
            let path = if inpaint_dml {
                format!("DirectML ≤{inpaint_side}px")
            } else {
                format!("CPU ≤{inpaint_side}px")
            };
            if adapter.is_empty() {
                path
            } else {
                format!("{adapter} · {path}")
            }
        };

        let host_ws = self
            .perf_metrics
            .get("privateMemoryMB")
            .or_else(|| self.perf_metrics.get("memoryMB"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let cpu_pct = self
            .perf_metrics
            .get("cpuUsage")
            .or_else(|| self.perf_metrics.get("cpuPercent"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let gpui_ws = current_working_set_mb();
        let host_mem_tier = match mem_tier_raw.to_ascii_lowercase().as_str() {
            "constrained" | "low" => crate::memory_governor::MemoryTier::Constrained,
            "high" | "high_capacity" | "workstation" => {
                crate::memory_governor::MemoryTier::HighCapacity
            }
            "balanced" | "standard" => {
                if total_gb > 0.0 {
                    crate::memory_governor::MemoryTier::from_total_phys_bytes(
                        (total_gb * 1024.0 * 1024.0 * 1024.0) as u64,
                    )
                } else {
                    crate::memory_governor::detect_host_memory_tier()
                }
            }
            _ => crate::memory_governor::detect_host_memory_tier(),
        };
        let recommended_policy =
            crate::memory_governor::GpuiMemoryPolicy::default_for_tier(host_mem_tier);
        let recommend_warm_standby =
            recommended_policy == crate::memory_governor::GpuiMemoryPolicy::WarmStandby;
        let tier_recommend_summary = match host_mem_tier {
            crate::memory_governor::MemoryTier::Constrained => {
                i18n::tr_zh_str("当前主机为紧凑内存档 (<=10 GB) · 推荐「智能退场归零」以极致压缩后台内存，亦支持随时切至热待命")
            }
            crate::memory_governor::MemoryTier::Balanced => {
                i18n::tr_zh_str("当前主机为均衡内存档 (16–24 GB) · 推荐「极速热待命」以 ~10–18 MB 换取托盘与设置永久 15ms 瞬弹，也可随时切回自动归零")
            }
            crate::memory_governor::MemoryTier::HighCapacity => {
                i18n::tr_zh_str("当前主机为充裕内存档 (>=28 GB) · 推荐「极速热待命」常驻空壳永久 15ms 瞬弹，也可按需切回自动归零")
            }
        };
        let gpui_mem_policy = self
            .domains
            .get("general")
            .and_then(|v| v.get("gpuiMemoryPolicy"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.perf_profile
                    .get("budgets")
                    .and_then(|b| b.get("gpuiMemoryPolicy"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or(recommended_policy.as_str())
            .to_string();
        let is_warm_standby = gpui_mem_policy == "warm_standby";
        let use_hdd_tier = hdd_guard || app_data_hdd;
        let eff_idle_exit_sec = if use_hdd_tier { gpui_idle_exit_hdd_sec } else { gpui_idle_exit_ssd_sec };
        let eff_popup_destroy_sec = if use_hdd_tier { gpui_popup_destroy_hdd_sec } else { gpui_popup_destroy_ssd_sec };
        let eff_search_destroy_sec = if use_hdd_tier { gpui_search_destroy_hdd_sec } else { gpui_search_destroy_ssd_sec };
        let eff_ql_destroy_sec = if use_hdd_tier { gpui_ql_destroy_hdd_sec } else { gpui_ql_destroy_ssd_sec };
        let gpui_exit_hint = i18n::tr_zh_fmt_str("{{time}}自动归零", &[("time", &format!("{}", format_duration_zh(eff_idle_exit_sec)))]);
        let popup_destroy_hint = format_duration_zh(eff_popup_destroy_sec);
        let search_gpui_destroy_hint = format_duration_zh(eff_search_destroy_sec);
        let ql_gpui_destroy_hint = format_duration_zh(eff_ql_destroy_sec);

        // 22 项 6 大架构层级透明治理策略模型
        struct PerfPolicyItem {
            layer: &'static str,
            mech: &'static str, // "on_demand" | "budget_cap" | "release_on_close" | "idle_reclaim" | "kernel_guard"
            title: String,
            desc: String,
            param_badge: String,
            nav_target: Option<(&'static str, &'static str, String)>, // (page_id, sub_tab, btn_label)
        }

        let policies: Vec<PerfPolicyItem> = vec![
            // 层级 1 · 核心引擎与窗口壳层 (4)
            PerfPolicyItem {
                layer: "core",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("GPUI 0.3 全窗归零自动退场 / 极速热待命"),
                desc: if is_warm_standby {
                    i18n::tr_zh_str("当前为「极速热待命」模式：所有窗口关闭后销毁显存帧缓冲并修剪工作集，仅留空壳宿主换取 <35ms 瞬开")
                } else {
                    i18n::tr_zh_fmt_str("当前为「智能退场归零」模式：全部窗口关闭并静置后自动优雅退场（{{gpui_exit_hint}}），后台界面内存归 0.0 MB", &[("gpui_exit_hint", &format!("{}", gpui_exit_hint))])
                },
                param_badge: if is_warm_standby {
                    i18n::tr_zh_str("热待命 · <35ms")
                } else {
                    format!("{gpui_exit_hint} · 0 MB")
                },
                nav_target: None,
            },
            PerfPolicyItem {
                layer: "core",
                mech: "release_on_close",
                title: i18n::tr_zh_str("浮窗 SwapChain 精准销毁与重图瞬释"),
                desc: i18n::tr_zh_fmt_str("托盘与超级面板隐藏 {{popup_destroy_hint}} 后自动销毁 D3D11 SwapChain；离开截图历史或隐藏搜索后分层温瘦身并按需释放纹理（当前宿主：{{gpui_ws}} MB）", &[("popup_destroy_hint", &format!("{}", popup_destroy_hint)), ("gpui_ws", &format!("{:.1}", gpui_ws))]),
                param_badge: i18n::tr_zh_fmt_str("浮窗 {{popup_destroy_hint}} 销毁", &[("popup_destroy_hint", &format!("{}", popup_destroy_hint))]),
                nav_target: Some(("general", "", i18n::tr_zh_str("渲染引擎"))),
            },
            PerfPolicyItem {
                layer: "core",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("主引擎空闲物理工作集冷路径修剪"),
                desc: i18n::tr_zh_fmt_str("当核心后台私有工作集高于 {{idle_ws_mb}} MB 且处于完全闲置窗口期时，柔和归还冗余页帧给操作系统", &[("idle_ws_mb", &format!("{}", idle_ws_mb))]),
                param_badge: i18n::tr_zh_fmt_str("水位 {{idle_ws_mb}} MB", &[("idle_ws_mb", &format!("{}", idle_ws_mb))]),
                nav_target: None,
            },
            PerfPolicyItem {
                layer: "core",
                mech: "kernel_guard",
                title: i18n::tr_zh_str("机械硬盘与远程桌面防抖护栏"),
                desc: if hdd_guard || app_data_hdd {
                    i18n::tr_zh_str("检测到机械硬盘介质：自动抑制高频页面文件换入换出与非必要特效，防止磁盘 I/O 卡顿")
                } else if is_remote || reduced_gpu {
                    i18n::tr_zh_str("检测到远程桌面或降效环境：自动降效动画与透明合成，优先保障远程帧率与带宽")
                } else {
                    i18n::tr_zh_str("当前为本地高速固态盘环境：自动启用全速直通管线，仍保留异常水位保护")
                },
                param_badge: if hdd_guard {
                    i18n::tr_zh_str("HDD 护栏激活")
                } else if is_remote || reduced_gpu {
                    i18n::tr_zh_str("GPU 降效保护")
                } else {
                    i18n::tr_zh_str("SSD 全速直通")
                },
                nav_target: None,
            },
            // 层级 2 · 全局搜索与文件增强 (4)
            PerfPolicyItem {
                layer: "search_files",
                mech: "on_demand",
                title: i18n::tr_zh_str("搜索服务 DEMAND_START 按需冷启"),
                desc: i18n::tr_zh_fmt_str("开机与常规驻留绝不自启搜索服务，仅在显式呼出搜索时按需启动；当前索引内存治理策略：{{search_mem_zh}}", &[("search_mem_zh", &format!("{}", search_mem_zh))]),
                param_badge: i18n::tr_zh_fmt_str("按需启动 · {{search_mem_zh}}", &[("search_mem_zh", &format!("{}", search_mem_zh))]),
                nav_target: Some(("search", "service", i18n::tr_zh_str("搜索设置"))),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("搜索窗口驻留与闲置释放策略"),
                desc: if search_resident {
                    i18n::tr_zh_str("已开启窗口热驻留：毫秒级瞬时弹出，隐藏时仅释放图标与结果缓存，保留窗口壳体")
                } else {
                    i18n::tr_zh_fmt_str("搜索窗口隐藏时立即卸下图标纹理，静置 {{search_gpui_destroy_hint}} 后销毁 GPU 帧缓冲（GPUI 重建仅 ~30ms）", &[("search_gpui_destroy_hint", &format!("{}", search_gpui_destroy_hint))])
                },
                param_badge: if search_resident {
                    i18n::tr_zh_str("热驻留开启")
                } else {
                    i18n::tr_zh_fmt_str("{{search_gpui_destroy_hint}} 销毁", &[("search_gpui_destroy_hint", &format!("{}", search_gpui_destroy_hint))])
                },
                nav_target: Some(("search", "service", i18n::tr_zh_str("窗口策略"))),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "release_on_close",
                title: i18n::tr_zh_str("QuickLook 空格快速预览即用即释"),
                desc: i18n::tr_zh_fmt_str("按空格瞬间按需解码预览目标，关闭悬浮预览窗后立即释放解码缓冲，静置 {{ql_gpui_destroy_hint}} 销毁 GPU 渲染实例", &[("ql_gpui_destroy_hint", &format!("{}", ql_gpui_destroy_hint))]),
                param_badge: i18n::tr_zh_fmt_str("静置 {{ql_gpui_destroy_hint}} 销毁", &[("ql_gpui_destroy_hint", &format!("{}", ql_gpui_destroy_hint))]),
                nav_target: Some(("plugins", "", i18n::tr_zh_str("模块管理"))),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "on_demand",
                title: i18n::tr_zh_str("文件对话框助手惰性挂载"),
                desc: i18n::tr_zh_str("仅在检测到标准 Windows 打开/保存文件对话框时按需挂载收藏导航栏，平时零 UI 负载"),
                param_badge: i18n::tr_zh_str("事件按需触发"),
                nav_target: Some(("dialog_enhancer", "", i18n::tr_zh_str("对话框助手"))),
            },
            // 层级 3 · 截图、贴图、历史与录屏 (5)
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: i18n::tr_zh_str("桌面贴图热像素内存硬上限"),
                desc: i18n::tr_zh_fmt_str("超过 {{pin_budget_mb}} MB 像素预算的冷贴图自动分级降载压缩，避免多张 4K 贴图撑爆内存", &[("pin_budget_mb", &format!("{}", pin_budget_mb))]),
                param_badge: i18n::tr_zh_fmt_str("上限 {{pin_budget_mb}} MB", &[("pin_budget_mb", &format!("{}", pin_budget_mb))]),
                nav_target: Some(("capture", "pin_region", i18n::tr_zh_str("贴图设置"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: i18n::tr_zh_str("截图历史缓存与缩略图封顶"),
                desc: i18n::tr_zh_fmt_str("内存热缓存严格限制在 {{hist_budget_mb}} MB 以内，历史大图按需从本地磁盘流式读取", &[("hist_budget_mb", &format!("{}", hist_budget_mb))]),
                param_badge: i18n::tr_zh_fmt_str("上限 {{hist_budget_mb}} MB", &[("hist_budget_mb", &format!("{}", hist_budget_mb))]),
                nav_target: Some(("history", "", i18n::tr_zh_str("截图历史"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "release_on_close",
                title: i18n::tr_zh_str("截图标注画布与 DIB 退场即释"),
                desc: i18n::tr_zh_str("每次截图完成或取消后立即销毁 Direct2D 渲染目标、屏幕快照位图与标注撤销栈"),
                param_badge: i18n::tr_zh_str("退场冷修剪"),
                nav_target: Some(("capture", "screenshot", i18n::tr_zh_str("截图设置"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "release_on_close",
                title: i18n::tr_zh_str("演播室录屏编码缓冲区回收"),
                desc: i18n::tr_zh_str("仅在录屏期间分配 WGC 帧队列与硬件编码缓冲，停止录制写盘完成后全额回收显存与内存"),
                param_badge: i18n::tr_zh_str("停录全量回收"),
                nav_target: Some(("capture", "recording", i18n::tr_zh_str("录屏设置"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: i18n::tr_zh_str("Picasa 看图器按需解码与预取限额"),
                desc: i18n::tr_zh_str("独立轻量进程运行，仅缓存当前及邻近少量图片帧，退出看图器瞬间归还全部内存"),
                param_badge: i18n::tr_zh_str("独立即退进程"),
                nav_target: Some(("picasa_viewer", "", i18n::tr_zh_str("看图器设置"))),
            },
            // 层级 4 · 离线 AI、OCR 与图像修复 (3)
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "on_demand",
                title: i18n::tr_zh_str("离线 PP-OCR 独立推理进程按需启停"),
                desc: if ocr_idle_sec == 0 {
                    i18n::t_or_str(
                        "",
                        "首次识字时加载 ONNX 推理子进程；当前设为本次会话常驻（闲置仅软修剪物理工作集，后续 0ms 热复用）",
                        "Loads the isolated ONNX worker on first OCR; currently set to session-resident (soft-trims working set while idle for 0ms warm reuse)",
                    )
                } else {
                    i18n::tr_zh_fmt_str("首次识字时才加载 ONNX 推理子进程；连续 {{ocr_idle_sec}} 秒无识字请求自动优雅退出，释放数百 MB 模型内存", &[("ocr_idle_sec", &format!("{}", ocr_idle_sec))])
                },
                param_badge: if ocr_idle_sec == 0 {
                    i18n::t_or_str("", "会话常驻 · 软修剪", "Session Warm · Trim")
                } else {
                    i18n::tr_zh_fmt_str("{{ocr_idle_sec}} 秒自动退出", &[("ocr_idle_sec", &format!("{}", ocr_idle_sec))])
                },
                nav_target: Some(("ocr", "recognize", i18n::tr_zh_str("OCR 设置"))),
            },
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "budget_cap",
                title: i18n::tr_zh_str("MI-GAN 智能消除推理分辨率与 DirectML 预算"),
                desc: i18n::tr_zh_fmt_str("根据本机显卡显存自动决策推理通道：{{path}}，最大推理边长封顶 {{inpaint_side}} px 防显存溢出", &[("path", &format!("{}", if inpaint_dml { i18n::tr_zh_str("DirectML GPU 硬件加速") } else { i18n::tr_zh_str("CPU 稳态回退模式") })), ("inpaint_side", &format!("{}", inpaint_side))]),
                param_badge: format!("{} · ≤{inpaint_side}px", if inpaint_dml { "DirectML" } else { "CPU" }),
                nav_target: Some(("ocr", "recognize", i18n::tr_zh_str("智能消除"))),
            },
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("划词翻译与语言会话冷释放"),
                desc: i18n::tr_zh_str("仅在翻译动作触发时建立上下文连接与悬浮窗，无交互一段时间后自动释放会话资源"),
                param_badge: i18n::tr_zh_str("按需冷释放"),
                nav_target: Some(("ocr", "translate", i18n::tr_zh_str("翻译设置"))),
            },
            // 层级 5 · 剪贴板、待办与动作流 (3)
            PerfPolicyItem {
                layer: "productivity",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("历史剪贴板浮窗闲置销毁"),
                desc: i18n::tr_zh_fmt_str("主列表按需分页读取 SQLite；弹窗关闭并静置 {{clip_idle_min}} 分钟后自动销毁视图渲染实例", &[("clip_idle_min", &format!("{}", clip_idle_min))]),
                param_badge: i18n::tr_zh_fmt_str("{{clip_idle_min}} 分钟销毁", &[("clip_idle_min", &format!("{}", clip_idle_min))]),
                nav_target: Some(("clipboard", "", i18n::tr_zh_str("剪贴板设置"))),
            },
            PerfPolicyItem {
                layer: "productivity",
                mech: "budget_cap",
                title: i18n::tr_zh_str("待办清单纯原生本地引擎与已完成虚拟折叠"),
                desc: i18n::tr_zh_str("GPUI 0.3 原生窗口直连零依赖本地持久化存储，千条已完成任务默认折叠并按需分段渲染，关窗即释显存"),
                param_badge: i18n::tr_zh_str("原生 + 折叠渲染"),
                nav_target: Some(("todo", "", i18n::tr_zh_str("待办设置"))),
            },
            PerfPolicyItem {
                layer: "productivity",
                mech: "release_on_close",
                title: i18n::tr_zh_str("动作流与超级面板瞬时唤醒即释"),
                desc: i18n::tr_zh_str("动作流管道与上下文超级面板执行完成后立即回收临时文本与图像上下文缓冲区"),
                param_badge: i18n::tr_zh_str("执行完即释"),
                nav_target: Some(("workflows", "", i18n::tr_zh_str("动作流"))),
            },
            // 层级 6 · 输入钩子、窗口管理与演示浮层 (3)
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "on_demand",
                title: i18n::tr_zh_str("窗口管理 WindowKit 子进程按需托管"),
                desc: if wm_enabled {
                    if self.wm_running && self.wm_pid > 0 {
                        i18n::tr_zh_fmt_str("已启用 WindowKit 独立轻量代理（PID {{v1}}），仅在拖拽吸附与工作区切换时响应", &[("v1", &format!("{}", self.wm_pid))])
                    } else {
                        i18n::tr_zh_str("已启用 WindowKit 独立轻量代理，仅在拖拽吸附与工作区切换时响应")
                    }
                } else {
                    i18n::tr_zh_str("当前已停用 WindowKit，后台零子进程、零内存与零钩子开销")
                },
                param_badge: if !wm_enabled {
                    i18n::tr_zh_str("已停用 · 0 MB")
                } else if self.wm_running && self.wm_ram_mb > 0.0 {
                    i18n::tr_zh_fmt_str("运行中 · {{size}} MB", &[("size", &format!("{:.1}", self.wm_ram_mb))])
                } else if self.wm_running {
                    i18n::tr_zh_str("独立轻代理运行")
                } else {
                    i18n::tr_zh_str("按需待机")
                },
                nav_target: Some(("window_manager", "", i18n::tr_zh_str("窗口管理"))),
            },
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "kernel_guard",
                title: i18n::tr_zh_str("热路径零修剪防微卡顿铁律"),
                desc: i18n::tr_zh_str("1000Hz 鼠标钩子、手势追踪、打字连击与 60FPS 动画期间严禁调用工作集修剪，彻底杜绝软缺页掉帧"),
                param_badge: i18n::tr_zh_str("热路径零中断"),
                nav_target: Some(("gesture", "", i18n::tr_zh_str("手势设置"))),
            },
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "kernel_guard",
                title: i18n::tr_zh_str("演示特效局部最小包围盒渲染"),
                desc: i18n::tr_zh_str("水波纹、流光轨迹与划线仅按活跃元素动态分配 100–300px 微型浮层，减少 99% GPU 合成并避让专注助手"),
                param_badge: i18n::tr_zh_str("微视口合成"),
                nav_target: Some(("spotlight", "", i18n::tr_zh_str("特效设置"))),
            },
        ];

        let mech_filter = self
            .ui_strings
            .get("perf_mech_filter")
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        let count_mech = |m: &str| -> usize {
            if m == "all" {
                policies.len()
            } else {
                policies.iter().filter(|p| p.mech == m).count()
            }
        };

        let mech_pills = [
            ("all", i18n::tr_zh_str("全部策略")),
            ("on_demand", i18n::tr_zh_str("按需启动")),
            ("budget_cap", i18n::tr_zh_str("预算封顶")),
            ("release_on_close", i18n::tr_zh_str("即用即释")),
            ("idle_reclaim", i18n::tr_zh_str("定时回收")),
            ("kernel_guard", i18n::tr_zh_str("内核护栏")),
        ];

        let mech_meta = |m: &str| -> (String, Hsla) {
            match m {
                "on_demand" => (i18n::tr_zh_str("按需启动"), pal.accent),
                "budget_cap" => (i18n::tr_zh_str("预算封顶"), pal.warning),
                "release_on_close" => (i18n::tr_zh_str("即用即释"), pal.success),
                "idle_reclaim" => (i18n::tr_zh_str("定时回收"), pal.accent),
                _ => (i18n::tr_zh_str("内核护栏"), pal.text_muted),
            }
        };

        let layers = [
            ("core", i18n::tr_zh_str("层级 1 · 核心引擎与窗口壳层"), "cpu"),
            ("search_files", i18n::tr_zh_str("层级 2 · 全局搜索与文件增强"), "search"),
            ("capture_media", i18n::tr_zh_str("层级 3 · 截图、贴图、历史与录屏"), "camera"),
            ("ai_ocr", i18n::tr_zh_str("层级 4 · 离线 AI、OCR 与图像修复"), "scan-text"),
            ("productivity", i18n::tr_zh_str("层级 5 · 剪贴板、待办与动作流"), "layers"),
            ("input_overlay", i18n::tr_zh_str("层级 6 · 输入钩子、窗口管理与演示浮层"), "shield"),
        ];

        // 实时 3 列遥测数据
        let core_val = if host_ws > 0.0 {
            format!("{host_ws:.1} MB")
        } else {
            i18n::tr_zh_str("待联机采样")
        };
        let core_sub = fmt_bilingual(
            "CPU {{cpu}}%",
            "CPU {{cpu}}%",
            &[("cpu", &format!("{cpu_pct:.1}"))],
        );
        let gpui_sub = if is_warm_standby {
            i18n::t_or_str("", "极速热待命 · <35ms", "Warm Standby · <35ms")
        } else {
            fmt_bilingual(
                "自动归零 · {{time}}",
                "Auto-exit · {{time}}",
                &[("time", &format_duration_zh(eff_idle_exit_sec))],
            )
        };
        let (wm_val, wm_sub, wm_muted) = if !wm_enabled {
            (
                "0.0 MB".to_string(),
                i18n::t_or_str("", "已停用 · 零开销", "Disabled · 0 MB"),
                true,
            )
        } else if self.wm_running && self.wm_ram_mb > 0.0 {
            let sub = if self.wm_pid > 0 {
                fmt_bilingual(
                    "运行中 · PID {{pid}}",
                    "Running · PID {{pid}}",
                    &[("pid", &self.wm_pid.to_string())],
                )
            } else {
                i18n::tr_zh_str("独立轻代理运行")
            };
            (format!("{:.1} MB", self.wm_ram_mb), sub, false)
        } else if self.wm_running {
            (
                i18n::t_or_str("", "运行中", "Running"),
                i18n::tr_zh_str("独立轻代理运行"),
                false,
            )
        } else {
            (
                "0.0 MB".to_string(),
                i18n::t_or_str("", "按需待命", "On-demand standby"),
                true,
            )
        };

        let render_telemetry_col = |label: String, value: String, sub: String, val_color: Hsla, idx: usize| -> Div {
            v_flex()
                .flex_1()
                .min_w_0()
                .px(px(14.0))
                .py(px(10.0))
                .items_start_dir()
                .gap(px(2.5))
                .when(idx > 0 && !is_narrow, |d| d.border_start_1().border_color(pal.divider))
                .when(idx > 0 && is_narrow, |d| d.border_t_1().border_color(pal.divider))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                        .font_weight(FontWeight::BOLD)
                        .tabular_nums()
                        .text_color(val_color)
                        .text_start_dir()
                        .child(value),
                )
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(sub),
                )
        };

        // 4 格关键自动回收阈值键值微条数据（完整展示双档，绝不截断）
        let threshold_items: [(String, String, String, bool); 4] = [
            (
                i18n::t_or_str("", "全窗归零", "Full Exit"),
                format_duration_zh(eff_idle_exit_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_idle_exit_ssd_sec),
                    format_duration_zh(gpui_idle_exit_hdd_sec),
                ),
                !is_warm_standby,
            ),
            (
                i18n::t_or_str("", "浮窗销毁", "Popup SwapChain"),
                format_duration_zh(eff_popup_destroy_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_popup_destroy_ssd_sec),
                    format_duration_zh(gpui_popup_destroy_hdd_sec),
                ),
                false,
            ),
            (
                i18n::t_or_str("", "搜索销毁", "Search Window"),
                format_duration_zh(eff_search_destroy_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_search_destroy_ssd_sec),
                    format_duration_zh(gpui_search_destroy_hdd_sec),
                ),
                false,
            ),
            (
                i18n::t_or_str("", "QuickLook 销毁", "QuickLook"),
                format_duration_zh(eff_ql_destroy_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_ql_destroy_ssd_sec),
                    format_duration_zh(gpui_ql_destroy_hdd_sec),
                ),
                false,
            ),
        ];

        let render_threshold_cell = |(title, active_val, detail, accented): (String, String, String, bool), show_start_div: bool| -> Div {
            v_flex()
                .flex_1()
                .min_w_0()
                .px(px(12.0))
                .py(px(8.5))
                .items_start_dir()
                .gap(px(2.0))
                .when(show_start_div, |d| d.border_start_1().border_color(pal.divider))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(if accented { pal.accent_text } else { pal.text_primary })
                        .text_start_dir()
                        .child(active_val),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(detail),
                )
        };

        let render_radio_indicator = |selected: bool| -> Div {
            div()
                .size(px(17.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(if selected { pal.accent } else { pal.surface_bg })
                .border_1()
                .border_color(if selected { pal.accent } else { pal.border_strong })
                .when(selected, |c| {
                    c.child(lucide_svg("check", 10.5).text_color(pal.on_accent))
                })
        };

        let matrix_open = self
            .ui_flags
            .get("perf_matrix_open")
            .copied()
            .unwrap_or(false);

        let mut root = v_flex()
            .gap(px(14.0))
            // ── 顶层 1：紧凑实时三列遥测 + 单行硬件自适应画像（1 张卡收束全量状态） ──
            .child(
                elevated_card(pal)
                    .child(
                        v_flex()
                            .px(px(16.0))
                            .pt(px(14.0))
                            .pb(px(14.0))
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("memory-stick", 15.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "实时运行占用", "Live Resource Footprint")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                std_button("perf-refresh", i18n::tr_zh_str("重新采样"), BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("refresh-cw"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.fetch_domain_for_page("performance", cx);
                                                        this.toast_text = Some((i18n::tr_zh_str("已刷新硬件画像与实时双进程内存遥测"), false));
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                std_button("perf-trim-now", i18n::tr_zh_str("立即释放闲置内存"), BTN_H_COMPACT)
                                                    .primary()
                                                    .icon(t3k_btn_icon("zap"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "perf.trimMemory",
                                                            json!({}),
                                                            i18n::tr_zh_str("已完成主引擎与闲置组件物理内存工作集修剪"),
                                                            "performance",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            // 3 列等宽精致指标区
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_hidden()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir())
                                    .child(render_telemetry_col(
                                        i18n::t_or_str("", "主引擎核心", "Core Engine"),
                                        core_val,
                                        core_sub,
                                        pal.accent_text,
                                        0,
                                    ))
                                    .child(render_telemetry_col(
                                        i18n::t_or_str("", "界面宿主 GPUI", "UI Host (GPUI)"),
                                        format!("{gpui_ws:.1} MB"),
                                        gpui_sub,
                                        pal.text_primary,
                                        1,
                                    ))
                                    .child(render_telemetry_col(
                                        i18n::t_or_str("", "窗口管理代理", "WindowKit Agent"),
                                        wm_val,
                                        wm_sub,
                                        if wm_muted { pal.text_secondary } else { pal.text_primary },
                                        2,
                                    )),
                            ),
                    )
                    // 单行极简 4 维硬件自适应画像条
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(9.5))
                            .border_t_1()
                            .border_color(pal.divider)
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(16.0))
                            .gap_y(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(lucide_svg("memory-stick", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(pal.text_secondary)
                                            .child(mem_hw_label),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(lucide_svg("hard-drive", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(storage_hw_label),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(lucide_svg("monitor", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(os_hw_label),
                                    ),
                            )
                            .child({
                                let tip = gpu_hw_tip;
                                h_dir()
                                    .id("perf-hw-gpu-pill")
                                    .gap(px(5.5))
                                    .items_center()
                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                    .child(lucide_svg("cpu", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(pal.text_secondary)
                                            .child(gpu_hw_label),
                                    )
                            }),
                    ),
            )
            // ── 顶层 2：核心可操作区「界面空闲回收策略」+ 4 格关键阈值键值微条 ──
            .child(
                elevated_card(pal)
                    .child(
                        v_flex()
                            .p(px(16.0))
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .items_start_dir()
                                            .gap(px(2.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .child(i18n::t_or("", "界面空闲回收策略", "UI Idle Memory Policy")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .text_start_dir()
                                                    .child(tier_recommend_summary),
                                            ),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        if recommend_warm_standby {
                                            i18n::tr_zh_str("本机档位默认：极速热待命")
                                        } else {
                                            i18n::tr_zh_str("本机档位默认：智能退场归零")
                                        },
                                        pal,
                                    )),
                            )
                            // 2 选 1 精致双模卡片（100% 跟随当前动态主题色，零硬编码色值）
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir())
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .id("perf-gpui-policy-standby")
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(12.0))
                                            .rounded(px(R_CONTROL))
                                            .items_start_dir()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if is_warm_standby {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if is_warm_standby {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(move |s| {
                                                if is_warm_standby {
                                                    s.bg(pal.accent_soft).border_color(pal.accent)
                                                } else {
                                                    s.bg(pal.wash).border_color(pal.border_strong)
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(obj) = this.domains.entry("general".into()).or_insert_with(|| json!({})).as_object_mut() {
                                                    obj.insert("gpuiMemoryPolicy".into(), json!("warm_standby"));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "general.updateSettings",
                                                    json!({ "gpuiMemoryPolicy": "warm_standby" }),
                                                    i18n::tr_zh_str("已切换为「极速热待命」：关窗释放显存并保留空壳 15ms 级瞬弹"),
                                                    "performance",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .min_w_0()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(render_radio_indicator(is_warm_standby))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if is_warm_standby {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::t_or("", "极速热待命", "Warm Standby")),
                                                            )
                                                            .when(recommend_warm_standby, |r| {
                                                                r.child(
                                                                    div()
                                                                        .px(px(8.0))
                                                                        .py(px(1.5))
                                                                        .rounded(px(999.0))
                                                                        .bg(pal.surface_bg)
                                                                        .border_1()
                                                                        .border_color(pal.accent_border)
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .whitespace_nowrap()
                                                                        .text_color(pal.accent_text)
                                                                        .child(i18n::t_or("", "推荐", "Recommended")),
                                                                )
                                                            }),
                                                    )
                                                    .child(status_pill(
                                                        if is_warm_standby { pal.accent } else { pal.text_muted },
                                                        i18n::tr_zh_str("永久 15ms"),
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .child(i18n::tr_zh_str("关闭窗口后自动销毁空闲 SwapChain 帧缓冲并执行工作集软修剪，永久保留轻量化图形宿主换取右键托盘与 Alt+Space 随时毫秒级瞬弹")),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .id("perf-gpui-policy-auto")
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(12.0))
                                            .rounded(px(R_CONTROL))
                                            .items_start_dir()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if !is_warm_standby {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if !is_warm_standby {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(move |s| {
                                                if !is_warm_standby {
                                                    s.bg(pal.accent_soft).border_color(pal.accent)
                                                } else {
                                                    s.bg(pal.wash).border_color(pal.border_strong)
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(obj) = this.domains.entry("general".into()).or_insert_with(|| json!({})).as_object_mut() {
                                                    obj.insert("gpuiMemoryPolicy".into(), json!("auto_exit"));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "general.updateSettings",
                                                    json!({ "gpuiMemoryPolicy": "auto_exit" }),
                                                    i18n::tr_zh_str("已切换为「智能退场归零」：全部界面关闭后自动退场归 0 MB"),
                                                    "performance",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .min_w_0()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(render_radio_indicator(!is_warm_standby))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if !is_warm_standby {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::t_or("", "智能退场归零", "Smart Auto-Exit")),
                                                            )
                                                            .when(!recommend_warm_standby, |r| {
                                                                r.child(
                                                                    div()
                                                                        .px(px(8.0))
                                                                        .py(px(1.5))
                                                                        .rounded(px(999.0))
                                                                        .bg(pal.surface_bg)
                                                                        .border_1()
                                                                        .border_color(pal.accent_border)
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .whitespace_nowrap()
                                                                        .text_color(pal.accent_text)
                                                                        .child(i18n::t_or("", "推荐", "Recommended")),
                                                                )
                                                            }),
                                                    )
                                                    .child(status_pill(
                                                        if !is_warm_standby { pal.accent } else { pal.text_muted },
                                                        i18n::tr_zh_str("闲置 0 MB"),
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .child(i18n::tr_zh_fmt_str("自动适配硬件画像（SSD {{time}} / HDD {{time_2}}）：短时间内连续呼出保持 15ms 热复用，全部界面关闭并静置超期后优雅退出，连同显卡驱动堆一并归 0.0 MB", &[("time", &format!("{}", format_duration_zh(gpui_idle_exit_ssd_sec))), ("time_2", &format!("{}", format_duration_zh(gpui_idle_exit_hdd_sec)))])),
                                            ),
                                    ),
                            ),
                    )
                    // 紧贴底部的 4 格关键自动回收阈值键值微条（绝不截断双档文案，圆角贴合外层 R_CARD 内壁）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .border_t_1()
                            .border_color(pal.divider)
                            .bg(pal.surface_elevated)
                            .rounded_b(px(R_CARD - 1.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .px(px(14.0))
                                    .pt(px(8.0))
                                    .pb(px(4.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("", "当前生效自动回收阈值", "Active Auto-Reclaim Thresholds")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(if use_hdd_tier {
                                                i18n::t_or("", "当前按 HDD 防抖档生效", "Active: HDD Guard Tier")
                                            } else {
                                                i18n::t_or("", "当前按 SSD 敏捷档生效", "Active: SSD Agile Tier")
                                            }),
                                    ),
                            )
                            .child({
                                let [t0, t1, t2, t3] = threshold_items;
                                if is_narrow {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .child(render_threshold_cell(t0, false))
                                                .child(render_threshold_cell(t1, true)),
                                        )
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .border_t_1()
                                                .border_color(pal.divider)
                                                .child(render_threshold_cell(t2, false))
                                                .child(render_threshold_cell(t3, true)),
                                        )
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .child(render_threshold_cell(t0, false))
                                        .child(render_threshold_cell(t1, true))
                                        .child(render_threshold_cell(t2, true))
                                        .child(render_threshold_cell(t3, true))
                                        .into_any_element()
                                }
                            }),
                    ),
            )
            // ── 顶层 3：「全链路自动内存治理策略（22 项）」默认优雅折叠披露栏 ──
            .child(
                elevated_card(pal).child(
                    h_dir()
                        .id("perf-matrix-toggle")
                        .w_full()
                        .min_w_0()
                        .min_h(px(48.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .gap(px(12.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.wash))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cur = this.ui_flags.get("perf_matrix_open").copied().unwrap_or(false);
                            this.ui_flags.insert("perf_matrix_open".into(), !cur);
                            cx.notify();
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(10.0))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(28.0))
                                        .flex_shrink_0()
                                        .rounded(px(7.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_svg("layers", 14.0).text_color(pal.text_secondary)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(2.0))
                                        .child(
                                            h_dir()
                                                .gap(px(8.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or("", "全链路自动内存治理策略", "Full-Stack Memory Governance Policies")),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(8.5))
                                                        .py(px(1.5))
                                                        .rounded(px(999.0))
                                                        .bg(pal.control_track)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .tabular_nums()
                                                        .whitespace_nowrap()
                                                        .text_color(pal.text_secondary)
                                                        .child(fmt_bilingual(
                                                            "{{count}} 项 · 6 大层级",
                                                            "{{count}} items · 6 layers",
                                                            &[("count", &policies.len().to_string())],
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .truncate()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "按需冷启、峰值预算封顶与冷路径自动回收明细，支持按机制筛选并直达设置",
                                                    "On-demand cold start, peak caps & idle reclaim details with direct setting links",
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.5))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .text_color(pal.text_secondary)
                                        .child(if matrix_open {
                                            i18n::t_or("", "收起详情", "Collapse")
                                        } else {
                                            i18n::t_or("", "展开详情", "Expand")
                                        }),
                                )
                                .child(
                                    lucide_svg(
                                        if matrix_open { "chevron-up" } else { "chevron-down" },
                                        14.0,
                                    )
                                    .text_color(pal.text_muted),
                                ),
                        ),
                ),
            );

        if !matrix_open {
            return root;
        }

        // 展开后的 6 态机制筛选芯片条
        root = root.child(
            h_dir()
                .w_full()
                .min_w_0()
                .gap(px(5.0))
                .flex_wrap()
                .items_center()
                .children(mech_pills.into_iter().map(|(mid, lbl)| {
                    let cnt = count_mech(mid);
                    let active = mech_filter == mid;
                    let next_m = mid.to_string();
                    selectable_chip(
                        SharedString::from(format!("perf-mech-{mid}")),
                        format!("{lbl} ({cnt})"),
                        active,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui_strings.insert("perf_mech_filter".into(), next_m.clone());
                        cx.notify();
                    }))
                })),
        );

        // 6 大架构层级完整 22 项策略清单（右对齐统一指标胶囊 + 带细边框跳转小胶囊）
        for (layer_id, layer_title, layer_icon) in layers {
            let matched: Vec<&PerfPolicyItem> = policies
                .iter()
                .filter(|p| p.layer == layer_id)
                .filter(|p| mech_filter == "all" || p.mech == mech_filter)
                .collect();
            if matched.is_empty() {
                continue;
            }
            root = root.child(
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        h_dir()
                            .px(px(16.0))
                            .py(px(9.5))
                            .bg(pal.surface_elevated)
                            .rounded_t(px(R_CARD - 1.0))
                            .border_b_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg(layer_icon, 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(layer_title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str("{{count}} 项策略", &[("count", &format!("{}", matched.len()))])),
                            ),
                    )
                    .children(matched.into_iter().enumerate().map(|(idx, item)| {
                        let (m_lbl, m_col) = mech_meta(item.mech);
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(11.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(truncated_text_with_tooltip(
                                                SharedString::from(format!("perf-pol-title-{layer_id}-{idx}")),
                                                item.title.clone(),
                                                crate::typography::TYPE_BODY,
                                                FontWeight::SEMIBOLD,
                                                pal.text_primary,
                                            ))
                                            .child(status_pill(m_col, m_lbl, pal)),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            SharedString::from(format!("perf-pol-desc-{layer_id}-{idx}")),
                                            item.desc.clone(),
                                            crate::typography::TYPE_CAPTION,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .h(px(24.0))
                                            .px(px(8.0))
                                            .flex()
                                            .items_center()
                                            .rounded(px(R_CHIP))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .whitespace_nowrap()
                                            .text_color(pal.text_secondary)
                                            .child(item.param_badge.clone()),
                                    )
                                    .when_some(item.nav_target.clone(), |r, (target_page, sub_tab, btn_lbl)| {
                                        r.child(
                                            h_dir()
                                                .id(SharedString::from(format!("perf-nav-{layer_id}-{idx}")))
                                                .flex_shrink_0()
                                                .h(px(24.0))
                                                .px(px(8.0))
                                                .gap(px(3.5))
                                                .items_center()
                                                .rounded(px(R_CHIP))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .cursor_pointer()
                                                .text_color(pal.text_secondary)
                                                .hover(move |s| {
                                                    s.bg(pal.wash)
                                                        .border_color(pal.border_strong)
                                                        .text_color(pal.accent_text)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let tab_opt = (!sub_tab.is_empty()).then(|| sub_tab.to_string());
                                                    this.navigate(target_page, tab_opt, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .whitespace_nowrap()
                                                        .child(btn_lbl),
                                                )
                                                .child(
                                                    lucide_svg(icon_chevron_forward(), 12.0)
                                                        .text_color(pal.text_muted),
                                                ),
                                        )
                                    }),
                            )
                    })),
            );
        }

        root
    }

}
