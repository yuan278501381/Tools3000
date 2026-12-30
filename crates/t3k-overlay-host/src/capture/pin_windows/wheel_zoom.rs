//! 贴图 144Hz 双轨连续滚轮缩放与 8 向快路径缩放协调器 (`pin_windows/wheel_zoom.rs`)。
//!
//! 1:1 吸收 `main:src/capture/PinWindowZoom.cpp` 全部丝滑机制并升级双阶精绘管线：
//! - **轨道 A（普通滚轮 `fine == false`）**：
//!   优先启用 `Tools3000_PinZoomStage` Direct3D11 + Direct2D 1.1 + DirectComposition 零 Resize 硬件缩放舞台，
//!   按真实显示器 VSync (`DwmFlush` + 高精度 WaitableTimer) 推进对数空间指数阻尼动画，全程 0 次
//!   `SetWindowPos` / 0 次 `CreateDIBSection` / 0 次纹理重传 / 0 次子窗同步阻塞；收敛时零闪烁原子交回
//!   原 `PinWindow` 高清精绘并保留热 GPU 舞台 2.5s 自动回收；
//! - **轨道 B（`Alt + 滚轮` 1% 精细微调 / 8 向边缘缩放 / WARP / RDP / 裁剪态降级）**：
//!   严禁启动全屏硬件舞台，走 `wheel_zoom_fast` 零重复分配快路径（预乘源图缓存、256px 桶可增长 DIBSection、
//!   SWAR 16.16 定点缩放、四角局部圆角与微型缓存 HUD），停滚 100ms 防抖自动触发一次完整高清清晰精绘，
//!   并同步恢复边框/悬浮栏/备注字幕/翻译条与持久化元数据。

use std::ffi::c_void;
use std::time::Instant;

use t3k_capture_pin::{
    GROUP_PALETTE_HEXES, PinAutoFitPolicy, PinBorderStyle, PinResizeDrag, PinZoomAnchorMode,
    PinZoomPolicy, compute_pin_effective_corner_radius_px,
};
use t3k_graphics::{ColorF, parse_hex_color};
use t3k_logging::t3k_info;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, KillTimer, SetTimer};

use super::actions::show_pin_hud;
use super::ledger_sync::sync_pin_metadata_throttled;
use super::{PinHideBatch, PinHostInstance, pin_registry};
use crate::capture::pin_window_native::wheel_zoom_fast::{
    PIN_ZOOM_REFINE_DEBOUNCE_MS, PIN_ZOOM_STAGE_IDLE_RELEASE_MS, compute_zoom_float_rect,
    format_pin_zoom_hud, present_pin_zoom_fast_frame, release_pin_fast_zoom_cache,
    resolve_configured_pin_zoom_anchor_mode, resolve_continuous_zoom_anchor, round_zoom_window_rect,
    set_pin_layered_alpha_only, step_log_damped_zoom, trim_pin_fast_zoom_surface_if_oversized,
};
use crate::capture::pin_window_native::wheel_zoom_stage::{
    PinZoomStageFrameParams, activate_pin_zoom_stage_session, can_use_hardware_pin_zoom_stage,
    hide_pin_zoom_stage_keep_warm, query_active_pin_zoom_stage_hz, release_pin_zoom_stage,
    render_pin_zoom_stage_frame,
};
use crate::capture::pin_window_native::{
    TIMER_ZOOM_REFINE_ID, TIMER_ZOOM_STAGE_IDLE_RELEASE_ID, sync_pin_border_chrome,
    sync_pin_floating_bar, sync_pin_main_window, sync_pin_note_caption_window,
    sync_pin_translate_bar_window,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{compute_effective_ui_scale_for_point, now_epoch_ms};

/// 为贴图主窗挂接停滚 100ms 防抖精绘定时器。
fn arm_pin_zoom_refine_timer(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let hw = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(hw)).as_bool() } {
        unsafe {
            let _ = SetTimer(Some(hw), TIMER_ZOOM_REFINE_ID, PIN_ZOOM_REFINE_DEBOUNCE_MS, None);
        }
    }
}

/// 取消贴图主窗停滚精绘定时器。
fn kill_pin_zoom_refine_timer(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let hw = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(hw)).as_bool() } {
        unsafe {
            let _ = KillTimer(Some(hw), TIMER_ZOOM_REFINE_ID);
        }
    }
}

/// 挂接硬件缩放舞台 2.5s 闲置自动回收定时器。
fn arm_pin_zoom_stage_idle_timer(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let hw = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(hw)).as_bool() } {
        unsafe {
            let _ = SetTimer(
                Some(hw),
                TIMER_ZOOM_STAGE_IDLE_RELEASE_ID,
                PIN_ZOOM_STAGE_IDLE_RELEASE_MS,
                None,
            );
        }
    }
}

/// 取消硬件缩放舞台 2.5s 闲置自动回收定时器。
fn kill_pin_zoom_stage_idle_timer(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let hw = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(hw)).as_bool() } {
        unsafe {
            let _ = KillTimer(Some(hw), TIMER_ZOOM_STAGE_IDLE_RELEASE_ID);
        }
    }
}

/// 会话级获取并缓存 `ui_scale`（避免滚轮每格读盘 `config.json`）。
fn resolve_session_ui_scale(inst: &mut PinHostInstance) -> f32 {
    if inst.zoom_anim.cached_ui_scale >= 0.8 && inst.zoom_anim.cached_ui_scale <= 4.0 {
        return inst.zoom_anim.cached_ui_scale;
    }
    let s = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.top + inst.rect.height() / 2,
    ))
    .clamp(1.0, 3.0);
    inst.zoom_anim.cached_ui_scale = s;
    s
}

/// 解析贴图分组强调色（纯内存读取，不重入 `pin_registry()`）。
fn resolve_pin_group_accent_locked(
    group_manager: &t3k_capture_pin::PinGroupManager,
    group_id: &str,
) -> Option<ColorF> {
    let g = group_id.parse::<i32>().ok().filter(|&v| v >= 1)?;
    let hex = group_manager.group_accent_hex(g);
    parse_hex_color(&hex).or_else(|| {
        parse_hex_color(GROUP_PALETTE_HEXES[((g - 1) as usize) % GROUP_PALETTE_HEXES.len()])
    })
}

/// 构造当前贴图在硬件缩放舞台的单帧绘制参数快照。
fn build_stage_frame_params(
    inst: &PinHostInstance,
    group_accent: Option<ColorF>,
    draw_left: f64,
    draw_top: f64,
    draw_width: f64,
    draw_height: f64,
    scale: f32,
    ui_scale: f32,
    badge_text: String,
) -> PinZoomStageFrameParams {
    let eff_style = PinAutoFitPolicy::resolve_effective_border_style(
        inst.border_chrome.style,
        inst.border_chrome.show_border,
        inst.border_chrome.force_border_override,
    );
    let corner_radius = compute_pin_effective_corner_radius_px(
        false,
        inst.border_chrome.show_border,
        inst.border_chrome.show_shadow,
        eff_style,
        inst.click_through,
        ui_scale,
        draw_width.round().max(1.0) as i32,
        draw_height.round().max(1.0) as i32,
    );
    let show_border = inst.border_chrome.show_border
        && !matches!(eff_style, PinBorderStyle::None | PinBorderStyle::ShadowOnly);
    PinZoomStageFrameParams {
        owner_pin_id: inst.pin_id,
        owner_hwnd: HWND(inst.hwnd_raw as *mut c_void),
        draw_left,
        draw_top,
        draw_width,
        draw_height,
        scale,
        opacity: inst.opacity,
        corner_radius,
        ui_scale,
        focused: inst.border_chrome.focused,
        click_through: inst.click_through,
        show_border,
        show_shadow: inst.border_chrome.show_shadow,
        group_accent,
        badge_text,
    }
}

/// 锁内采集并暂隐缩放期间需要暂停重绘的附属子窗（不破坏原始可见标记，停滚精绘自动还原）。
fn collect_zoom_aux_hide_batch_locked(inst: &mut PinHostInstance, batch: &mut PinHideBatch) {
    if !inst.zoom_anim.aux_hidden_for_zoom {
        inst.zoom_anim.saved_border_visible = inst.border_chrome.visible;
        inst.zoom_anim.saved_bar_visible = inst.floating_bar.visible;
        inst.zoom_anim.saved_caption_visible = inst.note_caption.visible;
        inst.zoom_anim.saved_translate_visible = inst.translate_bar.visible;
        inst.zoom_anim.aux_hidden_for_zoom = true;
    }
    if inst.border_chrome.hwnd_raw != 0 {
        batch.push(format!("pin_border_{}", inst.pin_id), inst.border_chrome.hwnd_raw);
    }
    if inst.floating_bar.hwnd_raw != 0 {
        batch.push(format!("pin_bar_{}", inst.pin_id), inst.floating_bar.hwnd_raw);
    }
    if inst.note_caption.hwnd_raw != 0 {
        batch.push(format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
    }
    if inst.translate_bar.hwnd_raw != 0 {
        batch.push(format!("pin_tr_{}", inst.pin_id), inst.translate_bar.hwnd_raw);
    }
}

/// 停滚清晰精绘后按缩放前状态一次性恢复并精准对齐附属子窗。
fn restore_zoom_aux_windows_locked(inst: &mut PinHostInstance) {
    if inst.zoom_anim.aux_hidden_for_zoom {
        inst.zoom_anim.aux_hidden_for_zoom = false;
        if inst.zoom_anim.saved_border_visible && !inst.border_chrome.visible {
            inst.border_chrome.visible = true;
        }
    }
    if inst.collapsed || inst.all_hidden {
        return;
    }
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(inst);
    }
    if inst.floating_bar.visible && !inst.note_popup.open {
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.translate_bar.visible {
        let _ = sync_pin_translate_bar_window(inst);
    }
    if inst.note_caption.visible && !inst.note_caption.caption.trim().is_empty() {
        let _ = sync_pin_note_caption_window(inst);
    }
}

fn emit_zoom_telemetry_unlocked(pin_id: u64, delta: i32, fine: bool, zoom_scale: f32) {
    let zoom_line = format!(
        "[PinZoom] wheel pin={} delta={} fine={} path={} zoom={:.3} fgPreserved=true",
        pin_id,
        delta,
        fine,
        if fine { "direct" } else { "stage" },
        zoom_scale
    );
    t3k_info!("{zoom_line}");
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.zoomTelemetry", serde_json::json!({ "line": zoom_line }));
    }
}

/// 兼容旧签名入口：单条滚轮消息路由至统一合批引擎。
pub fn handle_pin_zoom_wheel_at(
    pin_id: u64,
    delta: i16,
    fine: bool,
    cursor_screen: Option<(f64, f64)>,
) {
    handle_pin_zoom_wheel_coalesced(pin_id, delta as i32, fine, cursor_screen);
}

/// 贴图滚轮缩放核心入口（支持 `WM_MOUSEWHEEL` 队列合批后的 `delta_i32`）：
/// - 普通滚轮 (`!fine` 且非裁剪态)：优先启动/追加 144Hz DirectComposition 硬件缩放舞台；
/// - `Alt + 滚轮` 1% 精细微调或无硬件舞台环境：走零重复分配 Growable DIBSection 极速交互路径 + 停滚 100ms 清晰精绘。
pub fn handle_pin_zoom_wheel_coalesced(
    pin_id: u64,
    delta: i32,
    fine: bool,
    cursor_screen: Option<(f64, f64)>,
) {
    if delta == 0 {
        return;
    }

    // 1. 保证桌面至多 1 张贴图占用硬件缩放舞台，先收口其它正在缩放动画的贴图（无持锁重入）
    let other_anim_pins: Vec<u64> = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .iter()
            .filter(|(id, p)| **id != pin_id && (p.zoom_anim.animating || p.zoom_anim.stage_active))
            .map(|(id, _)| *id)
            .collect()
    };
    for other_id in other_anim_pins {
        stop_pin_zoom_session(other_id, true, true);
    }

    // 2. 若当前处于精细微调轨且本贴图正在运行硬件舞台，先安全落地交回原窗再执行 1% 直通微调
    if fine {
        let was_stage = {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            reg.instances
                .get(&pin_id)
                .is_some_and(|i| i.zoom_anim.stage_active || i.zoom_anim.animating)
        };
        if was_stage {
            stop_pin_zoom_session(pin_id, false, false);
        }
    }

    let anchor_mode = resolve_configured_pin_zoom_anchor_mode();
    let now_ms = now_epoch_ms();

    enum ZoomDispatchPlan {
        None,
        ActivateStage {
            pin_hwnd_raw: usize,
            first_frame: PinZoomStageFrameParams,
            hide_batch: PinHideBatch,
            telemetry: Option<(i32, bool, f32)>,
        },
        StageAlreadyActive {
            pin_hwnd_raw: usize,
            push_immediate_step: bool,
            telemetry: Option<(i32, bool, f32)>,
        },
        FastDirect {
            pin_hwnd_raw: usize,
            hide_batch: PinHideBatch,
            telemetry: Option<(i32, bool, f32)>,
        },
    }

    let plan = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let group_mgr_clone = reg.group_manager.clone();
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.locked || inst.collapsed || inst.all_hidden {
            return;
        }
        inst.ensure_hot_image_materialized();
        let eff_delta = inst.wheel_accumulator.consume(delta, now_ms, fine);
        if eff_delta == 0 {
            return;
        }

        let ui_scale = resolve_session_ui_scale(inst);
        let bw = inst.base_width.max(1);
        let bh = inst.base_height.max(1);
        let want_stage = !fine
            && !inst.crop_mode
            && !inst.zoom_anim.stage_failed_in_burst
            && inst.hwnd_raw != 0
            && can_use_hardware_pin_zoom_stage();

        // ── 轨道 A：144Hz DirectComposition 硬件缩放舞台 ──
        if want_stage {
            let base_scale = if inst.zoom_anim.animating {
                inst.zoom_anim.target_scale
            } else {
                inst.zoom_scale as f64
            };
            let step_res = PinZoomPolicy::compute_wheel_zoom_target(
                base_scale, eff_delta, false, bw, bh,
            );
            let active_scale = if inst.zoom_anim.animating {
                inst.zoom_anim.cur_scale
            } else {
                inst.zoom_scale as f64
            };
            if (step_res.target_scale - active_scale).abs() <= 0.0004
                && (step_res.target_scale - base_scale).abs() <= 0.0004
            {
                ZoomDispatchPlan::None
            } else {
                let cur_float_rect = if !inst.zoom_anim.animating {
                    inst.zoom_anim.cur_scale = inst.zoom_scale as f64;
                    inst.zoom_anim.cur_left = inst.rect.left as f64;
                    inst.zoom_anim.cur_top = inst.rect.top as f64;
                    (
                        inst.rect.left as f64,
                        inst.rect.top as f64,
                        inst.rect.width().max(1) as f64,
                        inst.rect.height().max(1) as f64,
                    )
                } else {
                    let (_, _, cw, ch) = compute_zoom_float_rect(
                        bw,
                        bh,
                        inst.zoom_anim.cur_scale,
                        inst.zoom_anim.anchor_x,
                        inst.zoom_anim.anchor_y,
                        inst.zoom_anim.anchor_rel_x,
                        inst.zoom_anim.anchor_rel_y,
                    );
                    (inst.zoom_anim.cur_left, inst.zoom_anim.cur_top, cw, ch)
                };

                let prev_anchor = (
                    inst.zoom_anim.anchor_x,
                    inst.zoom_anim.anchor_y,
                    inst.zoom_anim.anchor_rel_x,
                    inst.zoom_anim.anchor_rel_y,
                );
                let (ax, ay, rx, ry) = resolve_continuous_zoom_anchor(
                    inst.zoom_anim.animating,
                    inst.zoom_anim.anchor_mode,
                    anchor_mode,
                    prev_anchor,
                    cur_float_rect,
                    cursor_screen,
                );
                inst.zoom_anim.anchor_x = ax;
                inst.zoom_anim.anchor_y = ay;
                inst.zoom_anim.anchor_rel_x = rx;
                inst.zoom_anim.anchor_rel_y = ry;
                inst.zoom_anim.anchor_mode = anchor_mode;
                inst.zoom_anim.fine_mode = false;
                inst.zoom_anim.target_scale = step_res.target_scale;
                inst.zoom_anim.burst_step_count = inst.zoom_anim.burst_step_count.saturating_add(1);

                let emit_tel = inst
                    .zoom_anim
                    .should_emit_telemetry(now_ms, false)
                    .then_some((eff_delta, false, step_res.target_scale as f32));

                if inst.zoom_anim.stage_active {
                    let push_now = if let Some(hz) = query_active_pin_zoom_stage_hz(pin_id) {
                        inst.zoom_anim.last_step_at.is_none_or(|t| {
                            t.elapsed().as_secs_f64() >= 0.5 / (hz.max(60) as f64)
                        })
                    } else {
                        false
                    };
                    ZoomDispatchPlan::StageAlreadyActive {
                        pin_hwnd_raw: inst.hwnd_raw,
                        push_immediate_step: push_now,
                        telemetry: emit_tel,
                    }
                } else {
                    // 首次启动舞台：锁内零克隆上传 GPU 纹理 + 计算首帧对数阻尼
                    let (pl, pt, pw, ph) =
                        compute_zoom_float_rect(bw, bh, step_res.target_scale, ax, ay, rx, ry);
                    let projected_rc = round_zoom_window_rect(pl, pt, pw, ph);
                    let owner_hwnd = HWND(inst.hwnd_raw as *mut c_void);
                    let cur_pin_rc = inst.rect;
                    let img_gen = inst.display_image_generation;

                    let prep_res = inst.with_active_render_image(|img| {
                        crate::capture::pin_window_native::wheel_zoom_stage::prepare_pin_zoom_stage_texture(
                            pin_id,
                            img_gen,
                            img,
                            cur_pin_rc,
                            projected_rc,
                            owner_hwnd,
                        )
                    });

                    match prep_res {
                        Ok(hz) => {
                            let first_dt = (1.0 / (hz.max(60) as f64)).clamp(0.004, 0.016);
                            let step = step_log_damped_zoom(
                                inst.zoom_anim.cur_scale,
                                inst.zoom_anim.target_scale,
                                first_dt,
                            );
                            let (nl, nt, nw, nh) =
                                compute_zoom_float_rect(bw, bh, step.next_scale, ax, ay, rx, ry);
                            inst.zoom_anim.animating = true;
                            inst.zoom_anim.stage_active = true;
                            inst.zoom_anim.refine_pending = false;
                            inst.zoom_anim.cur_scale = step.next_scale;
                            inst.zoom_anim.cur_left = nl;
                            inst.zoom_anim.cur_top = nt;
                            inst.zoom_scale = step.next_scale as f32;
                            inst.zoom_anchor_session.reset();

                            let hud_txt = format_pin_zoom_hud(
                                step.next_scale,
                                bw,
                                bh,
                                false,
                                nw as f32,
                                ui_scale,
                            );
                            show_pin_hud(inst, hud_txt.clone(), 800);

                            let group_accent =
                                resolve_pin_group_accent_locked(&group_mgr_clone, &inst.group_id);
                            let first_frame = build_stage_frame_params(
                                inst,
                                group_accent,
                                nl,
                                nt,
                                nw,
                                nh,
                                step.next_scale as f32,
                                ui_scale,
                                hud_txt,
                            );
                            let mut hide_batch = PinHideBatch::default();
                            collect_zoom_aux_hide_batch_locked(inst, &mut hide_batch);

                            ZoomDispatchPlan::ActivateStage {
                                pin_hwnd_raw: inst.hwnd_raw,
                                first_frame,
                                hide_batch,
                                telemetry: emit_tel,
                            }
                        }
                        Err(_) => {
                            inst.zoom_anim.stage_failed_in_burst = true;
                            // 舞台不可用：当场平滑回退至零重复分配快路径
                            run_fast_direct_zoom_locked(
                                inst,
                                eff_delta,
                                false,
                                cursor_screen,
                                anchor_mode,
                                ui_scale,
                                now_ms,
                            )
                        }
                    }
                }
            }
        } else {
            // ── 轨道 B：零重复分配 Growable DIBSection 快路径 + 停滚 100ms 精绘 ──
            run_fast_direct_zoom_locked(
                inst,
                eff_delta,
                fine,
                cursor_screen,
                anchor_mode,
                ui_scale,
                now_ms,
            )
        }
    };

    match plan {
        ZoomDispatchPlan::None => {}
        ZoomDispatchPlan::ActivateStage {
            pin_hwnd_raw,
            first_frame,
            hide_batch,
            telemetry,
        } => {
            kill_pin_zoom_stage_idle_timer(pin_hwnd_raw);
            kill_pin_zoom_refine_timer(pin_hwnd_raw);
            match activate_pin_zoom_stage_session(&first_frame) {
                Ok(_) => {
                    let pin_hw = HWND(pin_hwnd_raw as *mut c_void);
                    let _ = set_pin_layered_alpha_only(pin_hw, 0);
                    hide_batch.execute_unlocked();
                    if let Ok(mut reg) = pin_registry().lock()
                        && let Some(inst) = reg.instances.get_mut(&pin_id)
                    {
                        inst.zoom_anim.last_step_at = Some(Instant::now());
                    }
                }
                Err(_) => {
                    // 舞台激活异常：无缝切回快路径绝不黑屏
                    release_pin_zoom_stage(pin_id);
                    let mut fallback_hide = PinHideBatch::default();
                    let fallback_hwnd = {
                        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(inst) = reg.instances.get_mut(&pin_id) {
                            inst.zoom_anim.stage_active = false;
                            inst.zoom_anim.animating = false;
                            inst.zoom_anim.stage_failed_in_burst = true;
                            let target = inst.zoom_anim.target_scale;
                            let (nl, nt, nw, nh) = compute_zoom_float_rect(
                                inst.base_width.max(1),
                                inst.base_height.max(1),
                                target,
                                inst.zoom_anim.anchor_x,
                                inst.zoom_anim.anchor_y,
                                inst.zoom_anim.anchor_rel_x,
                                inst.zoom_anim.anchor_rel_y,
                            );
                            inst.zoom_scale = target as f32;
                            inst.rect = round_zoom_window_rect(nl, nt, nw, nh);
                            inst.zoom_anim.refine_pending = true;
                            let ui_scale = resolve_session_ui_scale(inst);
                            collect_zoom_aux_hide_batch_locked(inst, &mut fallback_hide);
                            present_inst_fast_zoom_locked(inst, ui_scale);
                            inst.hwnd_raw
                        } else {
                            0
                        }
                    };
                    fallback_hide.execute_unlocked();
                    arm_pin_zoom_refine_timer(fallback_hwnd);
                }
            }
            if let Some((d, f, sc)) = telemetry {
                emit_zoom_telemetry_unlocked(pin_id, d, f, sc);
            }
        }
        ZoomDispatchPlan::StageAlreadyActive {
            pin_hwnd_raw,
            push_immediate_step,
            telemetry,
        } => {
            kill_pin_zoom_stage_idle_timer(pin_hwnd_raw);
            if push_immediate_step {
                step_pin_zoom_animation(pin_id);
            }
            if let Some((d, f, sc)) = telemetry {
                emit_zoom_telemetry_unlocked(pin_id, d, f, sc);
            }
        }
        ZoomDispatchPlan::FastDirect {
            pin_hwnd_raw,
            hide_batch,
            telemetry,
        } => {
            hide_batch.execute_unlocked();
            arm_pin_zoom_refine_timer(pin_hwnd_raw);
            if let Some((d, f, sc)) = telemetry {
                emit_zoom_telemetry_unlocked(pin_id, d, f, sc);
            }
        }
    }

    // 局部辅助函数：锁内执行零重复分配快路径缩放并准备锁外隐藏批次
    fn run_fast_direct_zoom_locked(
        inst: &mut PinHostInstance,
        eff_delta: i32,
        fine: bool,
        cursor_screen: Option<(f64, f64)>,
        anchor_mode: PinZoomAnchorMode,
        ui_scale: f32,
        now_ms: u64,
    ) -> ZoomDispatchPlan {
        let bw = inst.base_width.max(1);
        let bh = inst.base_height.max(1);
        let step_res = PinZoomPolicy::compute_wheel_zoom_target(
            inst.zoom_scale as f64,
            eff_delta,
            fine,
            bw,
            bh,
        );
        if (step_res.target_scale - inst.zoom_scale as f64).abs() <= 0.0004 {
            return ZoomDispatchPlan::None;
        }

        let anchor = inst
            .zoom_anchor_session
            .resolve(inst.rect, cursor_screen, now_ms, anchor_mode);
        let (nl, nt, nw, nh) = compute_zoom_float_rect(
            bw,
            bh,
            step_res.target_scale,
            anchor.anchor_x,
            anchor.anchor_y,
            anchor.rel_x,
            anchor.rel_y,
        );
        let new_rect = round_zoom_window_rect(nl, nt, nw, nh);
        inst.zoom_scale = step_res.target_scale as f32;
        inst.rect = new_rect;
        inst.zoom_anchor_session.record_applied_rect(new_rect);
        inst.zoom_anim.fine_mode = fine;
        inst.zoom_anim.cur_scale = step_res.target_scale;
        inst.zoom_anim.target_scale = step_res.target_scale;
        inst.zoom_anim.cur_left = nl;
        inst.zoom_anim.cur_top = nt;
        inst.zoom_anim.refine_pending = true;
        inst.zoom_anim.burst_step_count = inst.zoom_anim.burst_step_count.saturating_add(1);

        let hud_txt = format_pin_zoom_hud(
            step_res.target_scale,
            bw,
            bh,
            fine,
            new_rect.width() as f32,
            ui_scale,
        );
        show_pin_hud(inst, hud_txt, if fine { 1000 } else { 800 });

        let mut hide_batch = PinHideBatch::default();
        collect_zoom_aux_hide_batch_locked(inst, &mut hide_batch);

        // 零重复分配 Growable DIBSection 快路径直绘；超出单边 4096 限制或特殊裁剪态安全回退主窗同步
        present_inst_fast_zoom_locked(inst, ui_scale);
        sync_pin_metadata_throttled(inst, false);

        let emit_tel = inst
            .zoom_anim
            .should_emit_telemetry(now_ms, fine)
            .then_some((eff_delta, fine, inst.zoom_scale));
        ZoomDispatchPlan::FastDirect {
            pin_hwnd_raw: inst.hwnd_raw,
            hide_batch,
            telemetry: emit_tel,
        }
    }
}

/// 锁内使用零克隆预乘缓存 + Growable DIBSection 极速提交当前贴图帧（超限/异常自动回退 `sync_pin_main_window`）。
fn present_inst_fast_zoom_locked(inst: &mut PinHostInstance, ui_scale: f32) {
    if inst.hwnd_raw == 0 || inst.crop_mode || !inst.ocr_selected_rects.is_empty() || inst.text_replace_mode {
        let _ = sync_pin_main_window(inst, true);
        return;
    }
    let eff_style = PinAutoFitPolicy::resolve_effective_border_style(
        inst.border_chrome.style,
        inst.border_chrome.show_border,
        inst.border_chrome.force_border_override,
    );
    let corner_radius = compute_pin_effective_corner_radius_px(
        false,
        inst.border_chrome.show_border,
        inst.border_chrome.show_shadow,
        eff_style,
        inst.click_through,
        ui_scale,
        inst.rect.width().max(1),
        inst.rect.height().max(1),
    );
    let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
    let hwnd = HWND(inst.hwnd_raw as *mut c_void);
    let rect = inst.rect;
    let scale = inst.zoom_scale as f64;
    let pin_id = inst.pin_id;
    let img_gen = inst.display_image_generation;
    let hud_opt = (!inst.zoom_hud_text.is_empty()).then_some(inst.zoom_hud_text.as_str());

    let fast_res = inst.with_active_render_image(|img| {
        present_pin_zoom_fast_frame(
            pin_id,
            img_gen,
            hwnd,
            rect,
            alpha,
            corner_radius,
            scale,
            ui_scale,
            hud_opt,
            img,
        )
    });
    if fast_res.is_err() {
        let _ = sync_pin_main_window(inst, true);
    }
}

/// VSync 节拍器回调：推进硬件缩放舞台 1 帧对数阻尼动画，收敛时自动零闪烁原子交回原 `PinWindow`。
pub fn step_pin_zoom_animation(pin_id: u64) {
    enum StepAction {
        None,
        Converged(f64),
        RenderStage(PinZoomStageFrameParams),
    }

    let action = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let group_mgr_clone = reg.group_manager.clone();
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if !inst.zoom_anim.animating || !inst.zoom_anim.stage_active || inst.collapsed || inst.all_hidden
        {
            return;
        }
        let now = Instant::now();
        let dt = inst
            .zoom_anim
            .last_step_at
            .map_or(0.008, |prev| now.duration_since(prev).as_secs_f64())
            .clamp(0.0005, 0.045);
        inst.zoom_anim.last_step_at = Some(now);

        let step = step_log_damped_zoom(
            inst.zoom_anim.cur_scale,
            inst.zoom_anim.target_scale,
            dt,
        );
        if step.converged {
            StepAction::Converged(inst.zoom_anim.target_scale)
        } else {
            let bw = inst.base_width.max(1);
            let bh = inst.base_height.max(1);
            let (nl, nt, nw, nh) = compute_zoom_float_rect(
                bw,
                bh,
                step.next_scale,
                inst.zoom_anim.anchor_x,
                inst.zoom_anim.anchor_y,
                inst.zoom_anim.anchor_rel_x,
                inst.zoom_anim.anchor_rel_y,
            );
            inst.zoom_anim.cur_scale = step.next_scale;
            inst.zoom_anim.cur_left = nl;
            inst.zoom_anim.cur_top = nt;
            inst.zoom_scale = step.next_scale as f32;
            let ui_scale = resolve_session_ui_scale(inst);
            let hud_txt = format_pin_zoom_hud(
                step.next_scale,
                bw,
                bh,
                inst.zoom_anim.fine_mode,
                nw as f32,
                ui_scale,
            );
            inst.zoom_hud_text = hud_txt.clone();
            inst.zoom_hud_until_ms = now_epoch_ms().saturating_add(800);
            let group_accent = resolve_pin_group_accent_locked(&group_mgr_clone, &inst.group_id);
            let frame = build_stage_frame_params(
                inst,
                group_accent,
                nl,
                nt,
                nw,
                nh,
                step.next_scale as f32,
                ui_scale,
                hud_txt,
            );
            StepAction::RenderStage(frame)
        }
    };

    match action {
        StepAction::None => {}
        StepAction::Converged(final_scale) => {
            finish_pin_zoom_stage_at_scale(pin_id, final_scale);
        }
        StepAction::RenderStage(frame) => {
            if render_pin_zoom_stage_frame(&frame).is_err() {
                // GPU 设备丢失：立即降级落位原窗并触发高清精绘
                stop_pin_zoom_session(pin_id, true, true);
            }
        }
    }
}

/// 硬件舞台收敛原子交接：原 `PinWindow` 在舞台下方完成 1 次高清精绘并恢复真实透明度 -> 隐藏舞台 -> 挂 2.5s 闲置回收。
fn finish_pin_zoom_stage_at_scale(pin_id: u64, final_scale: f64) {
    let hwnd_raw = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            hide_pin_zoom_stage_keep_warm(pin_id);
            return;
        };
        let was_stage = inst.zoom_anim.stage_active;
        inst.zoom_anim.reset_motion();
        if inst.collapsed || inst.all_hidden || inst.hwnd_raw == 0 {
            drop(reg);
            if was_stage {
                hide_pin_zoom_stage_keep_warm(pin_id);
            }
            return;
        }
        let bw = inst.base_width.max(1);
        let bh = inst.base_height.max(1);
        let (fl, ft, fw, fh) = compute_zoom_float_rect(
            bw,
            bh,
            final_scale,
            inst.zoom_anim.anchor_x,
            inst.zoom_anim.anchor_y,
            inst.zoom_anim.anchor_rel_x,
            inst.zoom_anim.anchor_rel_y,
        );
        let final_rect = round_zoom_window_rect(fl, ft, fw, fh);
        inst.zoom_scale = final_scale as f32;
        inst.rect = final_rect;
        inst.zoom_anim.cur_scale = final_scale;
        inst.zoom_anim.target_scale = final_scale;
        inst.zoom_anim.cur_left = final_rect.left as f64;
        inst.zoom_anim.cur_top = final_rect.top as f64;
        inst.zoom_anim.cached_ui_scale = 0.0;

        let ui_scale = compute_effective_ui_scale_for_point((
            final_rect.left + final_rect.width() / 2,
            final_rect.top + final_rect.height() / 2,
        ))
        .clamp(1.0, 3.0);
        let hud_txt = format_pin_zoom_hud(
            final_scale,
            bw,
            bh,
            inst.zoom_anim.fine_mode,
            final_rect.width() as f32,
            ui_scale,
        );
        show_pin_hud(inst, hud_txt, if inst.zoom_anim.fine_mode { 1000 } else { 800 });

        // 1) 在舞台遮盖下一次性高清精绘原 PinWindow（恢复完整透明度与锐利清晰度）
        let _ = sync_pin_main_window(inst, true);
        // 2) 一次性恢复并对齐全部附属窗
        restore_zoom_aux_windows_locked(inst);
        // 3) 强制同步一次最终元数据
        sync_pin_metadata_throttled(inst, true);
        inst.hwnd_raw
    };

    // 4) 零闪烁隐藏舞台并启动 2.5s 热保留自动回收
    hide_pin_zoom_stage_keep_warm(pin_id);
    arm_pin_zoom_stage_idle_timer(hwnd_raw);
}

/// 停滚 100ms 防抖精绘（由 `TIMER_ZOOM_REFINE_ID` 或测试触发）：
/// 对走交互快路径缩放的贴图执行一次完整高质量清晰精绘，并同步恢复边框/浮条/备注/翻译条与持久化元数据。
pub fn commit_pin_zoom_refine_if_due(pin_id: u64) -> bool {
    let (refined, hwnd_raw) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return false;
        };
        if !inst.zoom_anim.refine_pending {
            return false;
        }
        inst.zoom_anim.refine_pending = false;
        inst.zoom_anim.burst_step_count = 0;
        inst.zoom_anim.stage_failed_in_burst = false;
        inst.zoom_anim.cached_ui_scale = 0.0;
        if !inst.collapsed && !inst.all_hidden && inst.hwnd_raw != 0 {
            let _ = sync_pin_main_window(inst, true);
            restore_zoom_aux_windows_locked(inst);
            sync_pin_metadata_throttled(inst, true);
        }
        (true, inst.hwnd_raw)
    };
    if refined {
        kill_pin_zoom_refine_timer(hwnd_raw);
        trim_pin_fast_zoom_surface_if_oversized();
    }
    refined
}

/// 在外部操作（拖拽/旋转/折叠/关闭/二次编辑/裁剪/穿透/切换贴图）前安全收口任意活跃缩放会话。
pub fn stop_pin_zoom_session(pin_id: u64, render_final_sharpness: bool, snap_to_target: bool) {
    let (was_active, was_stage, was_refine, final_scale, hwnd_raw, opacity_u8) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        let wa = inst.zoom_anim.animating;
        let ws = inst.zoom_anim.stage_active;
        let wr = inst.zoom_anim.refine_pending;
        if !wa && !ws && !wr {
            return;
        }
        let target_sc = if snap_to_target {
            inst.zoom_anim.target_scale
        } else {
            inst.zoom_anim.cur_scale
        };
        if render_final_sharpness && (wa || ws) && !inst.collapsed && !inst.all_hidden {
            (wa, ws, wr, target_sc, inst.hwnd_raw, 0u8)
        } else {
            inst.zoom_anim.reset_motion();
            inst.zoom_anim.cached_ui_scale = 0.0;
            if ws && !inst.collapsed && inst.base_width > 0 && inst.base_height > 0 {
                let (cl, ct, cw, ch) = compute_zoom_float_rect(
                    inst.base_width,
                    inst.base_height,
                    target_sc,
                    inst.zoom_anim.anchor_x,
                    inst.zoom_anim.anchor_y,
                    inst.zoom_anim.anchor_rel_x,
                    inst.zoom_anim.anchor_rel_y,
                );
                inst.zoom_scale = target_sc as f32;
                inst.rect = round_zoom_window_rect(cl, ct, cw, ch);
            }
            if wr && render_final_sharpness && !inst.collapsed && !inst.all_hidden {
                let _ = sync_pin_main_window(inst, true);
            }
            if inst.zoom_anim.aux_hidden_for_zoom && render_final_sharpness {
                restore_zoom_aux_windows_locked(inst);
            } else {
                inst.zoom_anim.aux_hidden_for_zoom = false;
            }
            let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
            (wa, ws, wr, target_sc, inst.hwnd_raw, alpha)
        }
    };

    if render_final_sharpness && (was_active || was_stage) {
        finish_pin_zoom_stage_at_scale(pin_id, final_scale);
        return;
    }

    if was_refine {
        kill_pin_zoom_refine_timer(hwnd_raw);
    }
    if was_stage {
        if hwnd_raw != 0 && opacity_u8 > 0 {
            let _ = set_pin_layered_alpha_only(HWND(hwnd_raw as *mut c_void), opacity_u8);
        }
        hide_pin_zoom_stage_keep_warm(pin_id);
        arm_pin_zoom_stage_idle_timer(hwnd_raw);
    }
}

/// 2.5s 舞台闲置定时回调：释放全部 GPU 显存与舞台窗口句柄。
pub fn on_pin_zoom_stage_idle_release(pin_id: u64) {
    let hwnd_raw = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            drop(reg);
            release_pin_zoom_stage(pin_id);
            return;
        };
        if inst.zoom_anim.stage_active || inst.zoom_anim.animating {
            return;
        }
        inst.hwnd_raw
    };
    kill_pin_zoom_stage_idle_timer(hwnd_raw);
    release_pin_zoom_stage(pin_id);
}

/// 贴图关闭/销毁时彻底清理该贴图关联的缩放舞台、定时器与快路径 DIB/预乘缓存。
pub fn cleanup_pin_zoom_resources(pin_id: u64, hwnd_raw: usize) {
    kill_pin_zoom_refine_timer(hwnd_raw);
    kill_pin_zoom_stage_idle_timer(hwnd_raw);
    release_pin_zoom_stage(pin_id);
    release_pin_fast_zoom_cache(pin_id);
}

/// 8 向边缘/角点等比缩放统一执行器（拖动中 `commit == false` 走零重复分配快路径，松手 `commit == true` 立刻高清精绘）。
pub fn apply_pin_resize_fast_or_commit(
    pin_id: u64,
    drag: PinResizeDrag,
    new_scale: f32,
    commit: bool,
) {
    let mut hide_batch = PinHideBatch::default();
    let hwnd_raw = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.locked || inst.collapsed {
            return;
        }
        inst.ensure_hot_image_materialized();
        let clamped_scale = new_scale.clamp(0.1, 5.0);
        inst.zoom_scale = clamped_scale;
        inst.rect = drag.compute_resized_rect(clamped_scale, inst.base_width, inst.base_height);
        inst.zoom_anchor_session.reset();

        let pct = (clamped_scale * 100.0).round() as i32;
        let hud_txt = format!(
            "{pct}%  {}x{}",
            inst.rect.width().max(1),
            inst.rect.height().max(1)
        );
        inst.color_pick_swatch = None;
        show_pin_hud(inst, hud_txt, 900);

        if commit {
            inst.zoom_anim.refine_pending = false;
            inst.zoom_anim.cached_ui_scale = 0.0;
            let _ = sync_pin_main_window(inst, true);
            restore_zoom_aux_windows_locked(inst);
            sync_pin_metadata_throttled(inst, true);
        } else {
            let ui_scale = resolve_session_ui_scale(inst);
            inst.zoom_anim.refine_pending = true;
            collect_zoom_aux_hide_batch_locked(inst, &mut hide_batch);
            present_inst_fast_zoom_locked(inst, ui_scale);
            sync_pin_metadata_throttled(inst, false);
        }
        inst.hwnd_raw
    };

    if commit {
        kill_pin_zoom_refine_timer(hwnd_raw);
        trim_pin_fast_zoom_surface_if_oversized();
    } else {
        hide_batch.execute_unlocked();
        arm_pin_zoom_refine_timer(hwnd_raw);
    }
}
