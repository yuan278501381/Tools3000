//! `t3k-capture-pin` — Tools3000 纯 Rust 2024 桌面贴图系统（100% 零 OpenCV）。
//!
//! 涵盖能力：
//! - 缩放/透明度/锚点策略 (`PinZoomPolicy`)、85% 超大外部贴图自适应 (`PinAutoFitPolicy`)、
//!   多屏/负坐标边缘磁吸 (`PinSnapPolicy`)、`#472` 6 步 `28 * dpi_scale` 对角避让级联 (`PinSpawnCalculator`)、
//!   安全文件命名 (`PinFileNamingPolicy`) 与 `#472`/`#473`/`#493` 焦点不跨进程抢焦 + `Esc` 1 下直关策略；
//! - 纯 Rust 3x3 Sobel 梯度幅值 + 2D 积分图最优显著性折叠裁剪引擎 (`fold_saliency`)；
//! - 纯 Rust `gif` crate 多帧动图解码与帧延迟调度（严格 **300 帧 / 64 MiB 内存硬保护上限**）；
//! - 贴图实例池、`PinGroupManager` & `PinGridLayout` 不重叠网格排布、`PinRecycleBin` 有界后悔药、
//!   `PinSessionStore` 原子持久化与多屏钳位、`PinMemoryGovernor` 热冷分级无损内存回收、
//!   F3 查 `MarkupSidecarStore` 离线还原无水印可编辑图层与 `FeatureModule` 注册。

pub mod constants;
#[cfg(feature = "full")]
pub mod fold_saliency;
#[cfg(feature = "full")]
pub mod gif_decoder;
pub mod input_policy;
pub mod manager;
pub mod paste_policy;
pub mod policy;

#[cfg(feature = "full")]
pub use fold_saliency::{
    IntegralImage, PinFoldCropPlan, PinFoldSaliencyOptions, PinFoldSaliencyResult,
    PinFoldThumbnailMode, PinFoldThumbnailPolicy, compute_smart_fold_crop_plan,
    sobel_3x3_magnitude,
};
#[cfg(feature = "full")]
pub use gif_decoder::{
    DecodedGifAnimation, GifDecodeLimits, GifPlaybackScheduler, PinGifDecoder,
    normalize_gif_delay_ms,
};
pub use input_policy::{
    PinCanvasClickReleaseAction, PinCanvasClickReleaseInput, PinCursorKind,
    PinFloatingBarDockResult, PinFloatingBarDockSide, PinFloatingBarKind, PinLeftPressMode,
    PinLiveTextState, PinResizeCursorKind, PinResizeDrag, PinShortcutAction, PinShortcutDecision,
    compute_floating_bar_dock_rect, compute_pin_effective_corner_radius_px,
    compute_right_drag_out_threshold_px, has_exceeded_right_drag_out_threshold,
    hit_test_pin_resize, is_point_in_safe_hover_corridor, resolve_pin_canvas_click_release,
    resolve_pin_cursor_kind, resolve_pin_key_down, resolve_pin_left_press_mode,
};
pub use manager::{
    CapturePinModule, ClosedPinSnapshot, CreatedPinInfo, GROUP_PALETTE_HEXES, LoadedPinSession,
    PinAlignKind, PinGridItemInput, PinGroupCustomMeta, PinGroupManager, PinLosslessImageSlot,
    PinManager, PinMemoryGovernor, PinRecycleBin, PinSessionDocument, PinSessionRawEntry,
    PinSessionRecord, PinSessionStore, PinWindow, compute_adaptive_pin_grid_tile_layout,
    make_solid_pin_image,
};
pub use t3k_system::RectI as PinRectI;
pub use paste_policy::{
    PIN_PASTE_DEFAULT_SESSION_TIMEOUT_MS, PIN_PASTE_MIN_SESSION_TIMEOUT_MS,
    PIN_TEXT_CARD_MAX_DISPLAY_CHARS, PIN_TEXT_CARD_MAX_DISPLAY_LINES, ParsedPinColor,
    PinPasteSessionState, PinPasteSlotMeta, PinPasteStepDecision, PinTextPrimaryScript,
    SUPPORTED_PIN_DROP_IMAGE_EXTENSIONS, compute_pin_content_fingerprint,
    compute_pin_image_fingerprint, compute_pin_text_fingerprint, detect_pin_text_primary_script,
    is_arabic_char, is_cjk_ideograph_char, is_cyrillic_char, is_hangul_char,
    is_high_legibility_mono_token, is_japanese_kana_char, is_supported_pin_drop_image_extension,
    is_thai_char, normalize_pin_card_display_text, parse_pin_color_string, rgb_to_hsl_int,
    should_use_monospace_for_pin_note, trim_clipboard_source_text,
};
pub use policy::{
    PinAutoFitPolicy, PinAutoFitResult, PinBorderStyle, PinBorderVisualFlags, PinCascadeTracker,
    PinDoubleClickAction, PinEscapeAction, PinFileNamingPolicy, PinFoldPeekPlacement,
    PinFoldPeekSide, PinHistorySnapshot, PinHoverFocusInput, PinMiddleClickAction,
    PinReeditCanvasGeometry, PinResolvedAnchor, PinSnapPolicy, PinSpawnCalculator, PinSpawnInput,
    PinSpawnOrigin, PinToolbarTriggerMode, PinWheelAccumulator, PinZoomAnchorMode,
    PinZoomAnchorSession, PinZoomPolicy, PinZoomStepResult,
    compute_fold_peek_placement,
    compute_note_caption_placement, compute_note_popup_smart_placement,
    compute_pin_context_menu_root_pos, compute_pin_context_menu_submenu_pos,
    compute_pin_context_menu_submenu_pos_dir, compute_pin_post_reedit_rect,
    compute_pin_reedit_canvas_geometry, has_exceeded_pin_drag_threshold,
    opacity_from_slider_x, requires_pin_drag_start_threshold, resolve_pin_escape_action,
    should_auto_focus_on_hover, slider_x_from_opacity,
    toggle_pin_borderless_pure_state,
};
#[cfg(feature = "full")]
pub use policy::{
    apply_grayscale_bgra, apply_image_transforms_bgra, apply_invert_bgra, flip_image_axis,
    rotate_image_orthogonal,
};

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[cfg(feature = "full")]
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(feature = "full")]
    use gif::{Encoder as GifEncoder, Frame as GifFrame, Repeat};
    #[cfg(feature = "full")]
    use serde_json::json;
    #[cfg(feature = "full")]
    use t3k_capture_markup::{
        MarkupColor, MarkupElement, MarkupRasterizer, MarkupSidecarStore, MarkupTool, PointI,
    };
    #[cfg(not(feature = "full"))]
    use t3k_capture_markup::PointI;
    #[cfg(feature = "full")]
    use t3k_config::ConfigStore;
    #[cfg(feature = "full")]
    use t3k_extension_sdk::{FaultDomain, ModuleRegistry, RpcRequest};
    use t3k_system::RectI;
    #[cfg(feature = "full")]
    use t3k_system::{ImageBuf, PixelFormat};

    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("t3k_pin_test_{tag}_{ts}_{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(feature = "full")]
    fn build_synthetic_gif(w: u16, h: u16, frame_count: usize, delay_cs: u16) -> Vec<u8> {
        build_synthetic_gif_with_repeat(w, h, frame_count, delay_cs, Repeat::Infinite)
    }

    #[cfg(feature = "full")]
    fn build_synthetic_gif_with_repeat(
        w: u16,
        h: u16,
        frame_count: usize,
        delay_cs: u16,
        repeat: Repeat,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let palette = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
            let mut enc = GifEncoder::new(&mut out, w, h, &palette).unwrap();
            enc.set_repeat(repeat).unwrap();
            for i in 0..frame_count {
                let color_idx = (i % 4) as u8;
                let pixels = vec![color_idx; (w as usize) * (h as usize)];
                let mut frame = GifFrame::from_indexed_pixels(w, h, pixels, None);
                frame.delay = delay_cs;
                enc.write_frame(&frame).unwrap();
            }
        }
        out
    }

    #[test]
    fn issue_472_473_493_focus_guard_esc_close_autofit_snap_and_6_step_cascade() {
        // 1. #472/#473/#493 焦点安全：悬停切焦仅 fg_tid == self_tid 放行，绝不跨进程抢焦
        assert!(should_auto_focus_on_hover(&PinHoverFocusInput {
            is_window_focused: false,
            is_click_through: false,
            is_overlay_visible: false,
            is_transient_popup_open: false,
            fg_tid: 4200,
            self_tid: 4200,
        }));
        assert!(!should_auto_focus_on_hover(&PinHoverFocusInput {
            is_window_focused: false,
            is_click_through: false,
            is_overlay_visible: false,
            is_transient_popup_open: false,
            fg_tid: 9999,
            self_tid: 4200,
        }));
        assert!(!should_auto_focus_on_hover(&PinHoverFocusInput {
            is_window_focused: false,
            is_click_through: true,
            is_overlay_visible: false,
            is_transient_popup_open: false,
            fg_tid: 4200,
            self_tid: 4200,
        }));

        // 2. Click 模式常规浮条绝不拦 Esc，无模态选区/选字态时 1 下 Esc 直关
        assert_eq!(
            resolve_pin_escape_action(false, false, true),
            PinEscapeAction::ClosePin
        );
        assert_eq!(
            resolve_pin_escape_action(true, true, true),
            PinEscapeAction::ClearTextSelection
        );
        assert_eq!(
            resolve_pin_escape_action(false, true, true),
            PinEscapeAction::ExitTextSelectionMode
        );

        // 3. #493 自动适配：原地区域截图严守 1:1；超 85% 工作区外部贴图等比适配
        let in_place = PinAutoFitPolicy::compute_initial_scale(
            3840,
            2160,
            1920,
            1040,
            1.5,
            PinSpawnOrigin::RegionCaptureInPlace,
            true,
        );
        assert!(!in_place.fitted);
        assert_eq!(in_place.scale, 1.0);

        let external = PinAutoFitPolicy::compute_initial_scale(
            3840,
            2160,
            1920,
            1040,
            1.0,
            PinSpawnOrigin::ClipboardImage,
            true,
        );
        assert!(external.fitted);
        assert!(external.target_width <= 1632 && external.target_height <= 884);

        // 4. #472 历史剪贴板 hideOnPin=false 连续贴图 6 步 28 * dpi_scale 对角避让级联
        let work = RectI::new(-1920, 0, 0, 1040); // 多屏负坐标副屏验证
        let avoid_clipboard = RectI::new(-1880, 100, -1480, 760);
        let dpi = 1.5f32;
        let expected_step = (28.0 * dpi as f64).round() as i32; // 42px
        let mut tracker = PinCascadeTracker::default();
        let mut origins = Vec::new();
        for i in 0..7u64 {
            let slot = tracker.next_slot(1000 + i * 300);
            let pt = PinSpawnCalculator::compute_cascaded_origin(
                320,
                220,
                work,
                Some(avoid_clipboard),
                slot,
                dpi,
            );
            // 严格位于剪贴板窗口右侧安全净空区，绝不覆盖 avoid_clipboard
            assert!(pt.x >= avoid_clipboard.right);
            origins.push((slot, pt));
        }
        assert_eq!(origins[0].0, 0);
        assert_eq!(origins[5].0, 5);
        assert_eq!(origins[6].0, 0); // 第 7 次满 6 步循环归零
        assert_eq!(origins[1].1.x - origins[0].1.x, expected_step);
        assert_eq!(origins[1].1.y - origins[0].1.y, expected_step);

        // 5. 多屏负坐标边缘磁吸 + Alt 临时禁用磁吸
        let snap_px = PinSnapPolicy::compute_magnetic_snap_distance_px(6, 1.5, false);
        assert_eq!(snap_px, 9);
        assert_eq!(PinSnapPolicy::compute_magnetic_snap_distance_px(6, 1.5, true), 0);
        let snapped = PinSnapPolicy::apply_magnetic_snap(
            PointI::new(-1914, 5),
            300,
            200,
            work,
            &[],
            snap_px,
        );
        assert_eq!(snapped, PointI::new(-1920, 0));

        // 6. 缩放 100% 磁吸与 Alt ±1% 精细缩放 + 命名安全清洗
        let snap100 = PinZoomPolicy::compute_wheel_zoom_target(0.95, 120, false, 800, 600);
        assert!(snap100.snapped_to_100);
        assert_eq!(snap100.target_scale, 1.0);
        let fine = PinZoomPolicy::compute_wheel_zoom_target(1.0, 120, true, 800, 600);
        assert!((fine.target_scale - 1.01).abs() < 1e-6);
        assert_eq!(PinFileNamingPolicy::sanitize_note_for_filename("CON"), "CON_");
        assert_eq!(
            PinFileNamingPolicy::sanitize_note_for_filename("设计稿:v2/终版?.png"),
            "设计稿_v2_终版_.png"
        );
    }

    #[cfg(feature = "full")]
    #[test]
    fn pure_rust_sobel_and_integral_saliency_fold_crop_without_opencv() {
        // 1. 极端纵长图（200 x 900），仅在 y=560..660 放高对比度内容带，其余为纯白留白
        let mut tall =
            ImageBuf::filled_bgra(200, 900, PixelFormat::Bgra8Straight, [250, 250, 250, 255])
                .unwrap();
        for y in 560..660u32 {
            let row = tall.row_mut(y);
            for x in 20..180u32 {
                let o = (x as usize) * 4;
                if ((x + y) & 3) == 0 {
                    row[o..o + 4].copy_from_slice(&[30, 40, 230, 255]);
                } else {
                    row[o..o + 4].copy_from_slice(&[20, 20, 20, 255]);
                }
            }
        }
        let res = compute_smart_fold_crop_plan(&tall, &PinFoldSaliencyOptions::default());
        assert!(res.used_saliency_band);
        assert_eq!(res.plan.src_rect.width(), 200);
        // 最优显著性窗口应精准包住 y=560..660 的内容带
        assert!(res.plan.src_rect.top <= 565 && res.plan.src_rect.bottom >= 655);

        // 2. 常规纵横比大留白图（300 x 300，仅中心 80x80 为高对比图形）-> 自动收紧留白 + 15% 呼吸边距
        let mut sparse =
            ImageBuf::filled_bgra(300, 300, PixelFormat::Bgra8Straight, [255, 255, 255, 255])
                .unwrap();
        for y in 110..190u32 {
            let row = sparse.row_mut(y);
            for x in 110..190u32 {
                let o = (x as usize) * 4;
                row[o..o + 4].copy_from_slice(&[220, 50, 30, 255]);
            }
        }
        let res_sparse = compute_smart_fold_crop_plan(&sparse, &PinFoldSaliencyOptions::default());
        assert!(res_sparse.tightened_uniform_margins);
        assert!(res_sparse.plan.src_rect.width() < 300 && res_sparse.plan.src_rect.height() < 300);
        assert!(res_sparse.plan.src_rect.left <= 110 && res_sparse.plan.src_rect.right >= 190);

        // 3. 常规全画面照片（高纹理铺满）-> 反过度裁切护栏：100% 完整原图零裁切
        let mut full_photo = ImageBuf::new_zeroed(240, 180, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..180u32 {
            let row = full_photo.row_mut(y);
            for x in 0..240u32 {
                let o = (x as usize) * 4;
                row[o] = ((x * 7 + y * 3) % 256) as u8;
                row[o + 1] = ((x * 5 + y * 11) % 256) as u8;
                row[o + 2] = ((x * 13 + y * 2) % 256) as u8;
                row[o + 3] = 255;
            }
        }
        let res_full = compute_smart_fold_crop_plan(&full_photo, &PinFoldSaliencyOptions::default());
        assert!(!res_full.tightened_uniform_margins);
        assert_eq!(res_full.plan.src_rect, RectI::new(0, 0, 240, 180));
    }

    #[cfg(feature = "full")]
    #[test]
    fn gif_decoder_enforces_300_frames_and_64mib_hard_limits_and_schedules_delays() {
        // 1. 超过 300 帧的动图必须被严格截断在 300 帧
        let gif_320 = build_synthetic_gif(16, 16, 320, 5);
        assert!(PinGifDecoder::is_animated_gif_bytes(&gif_320));
        let decoded = PinGifDecoder::decode_bytes(&gif_320).unwrap();
        assert!(decoded.is_valid());
        assert_eq!(decoded.frame_count(), constants::GIF_MAX_FRAMES);
        assert!(decoded.truncated_by_frame_limit);
        assert!(decoded.total_pixel_bytes <= constants::GIF_MAX_TOTAL_PIXEL_BYTES);
        assert_eq!(decoded.delays_ms[0], 50); // 5 * 10ms = 50ms

        // 2. 畸形超低延迟 (< 20ms -> 兜底 100ms) + 紧内存上限硬拦截验证（模拟 64 MiB 红线触发）
        let gif_fast = build_synthetic_gif(64, 64, 20, 0);
        let tight_limits = GifDecodeLimits {
            max_frames: 300,
            max_working_dim: 4096,
            max_single_dim: 2048,
            // 每帧 64*64*4 = 16384 字节，设预算 50000 字节 -> 最多只允许解 3 帧
            max_total_pixel_bytes: 50_000,
        };
        let bounded = PinGifDecoder::decode_bytes_with_limits(&gif_fast, tight_limits).unwrap();
        assert!(bounded.truncated_by_memory_limit);
        assert_eq!(bounded.frame_count(), 3);
        assert!(bounded.total_pixel_bytes <= tight_limits.max_total_pixel_bytes);
        assert_eq!(bounded.delays_ms[0], 100); // 0ms 兜底 100ms

        // 3. 播放调度器推进与暂停验证
        let mut sched = GifPlaybackScheduler::from_animation(&bounded);
        assert_eq!(sched.current_frame(), 0);
        assert!(!sched.advance(50));
        assert!(sched.advance(60));
        assert_eq!(sched.current_frame(), 1);
        sched.set_playing(false);
        assert!(!sched.advance(500));
        assert_eq!(sched.current_frame(), 1);
    }

    #[cfg(feature = "full")]
    #[test]
    fn gif_finite_repeat_count_plays_loop_count_plus_one_passes() {
        // GIF89a NETSCAPE2.0 语义: loop_count > 0 表示"额外重复 N 次"(总播放 N+1 遍),
        // 与本仓库编码侧 cursor_gif.rs 的 ">0 = 重复 N 次" 约定一致。
        // 2 帧 x 100ms, 有限循环 loop_count=1 -> 应完整播放 2 遍(共 4 个帧延迟), 然后停在末帧。
        let gif = build_synthetic_gif_with_repeat(16, 16, 2, 10, Repeat::Finite(1));
        let decoded = PinGifDecoder::decode_bytes(&gif).unwrap();
        assert_eq!(decoded.frame_count(), 2);
        assert_eq!(decoded.loop_count, 1);

        let mut sched = GifPlaybackScheduler::from_animation(&decoded);
        assert_eq!(sched.current_frame(), 0);

        // 单帧 100ms, 一次推进 1000ms 足以走完全部帧延迟
        assert!(sched.advance(1000));
        assert!(!sched.is_playing(), "finite repeat must stop at the last frame");
        assert_eq!(sched.current_frame(), 1, "must stop on the last frame");
    }

    #[cfg(feature = "full")]
    #[test]
    fn pin_manager_groups_grid_recycle_bin_session_memory_governor_sidecar_and_rpc() {
        let dir = unique_temp_dir("pin_mgr");
        let sidecar_dir = dir.join("sidecars");
        let session_dir = dir.join("session");
        let cfg = Arc::new(ConfigStore::new());
        let sidecar_store = Arc::new(MarkupSidecarStore::new(sidecar_dir, Arc::clone(&cfg)));

        // 准备一张带标注并保存了 Sidecar 的截图，用于验证 F3 离线无水印可编辑图层还原
        let clean_base = make_solid_pin_image(120, 80, [230, 230, 230, 255]).unwrap();
        let mut elem = MarkupElement::new(1, MarkupTool::Rectangle);
        elem.start_pt = PointI::new(10, 10);
        elem.end_pt = PointI::new(60, 50);
        elem.color = MarkupColor::RED;
        let rendered = MarkupRasterizer::composite(&clean_base, &[elem.clone()]).unwrap();
        assert!(
            sidecar_store
                .save_sidecar(&rendered, &clean_base, &[elem])
                .unwrap()
                .saved
        );

        let mut mgr = PinManager::new(Some(Arc::clone(&sidecar_store)));
        // Tight memory governor budget (40 KB) to verify hot->cold compression
        mgr.memory_governor = PinMemoryGovernor::with_budget(40_000);

        let info1 = mgr.create_pin_from_image(PointI::new(100, 100), rendered);
        assert!(info1.restored_from_sidecar);
        assert_eq!(info1.restored_markup_count, 1);

        let img2 = make_solid_pin_image(120, 80, [40, 140, 220, 255]).unwrap();
        let info2 = mgr.create_pin_from_image(PointI::new(260, 120), img2);
        assert!(!info2.restored_from_sidecar);

        // 热/冷内存分级回收验证：总热内存超 40KB，旧贴图已自动无损降冷压缩
        let cold_cnt = mgr.pins().iter().filter(|p| p.image_slot.is_cold()).count();
        assert!(cold_cnt >= 1);

        // 分组、过滤、不重叠网格排布验证
        assert!(mgr.assign_group(info1.pin_id, 1));
        assert!(mgr.assign_group(info2.pin_id, 2));
        assert_eq!(mgr.set_group_filter(1), 1);
        assert_eq!(mgr.set_group_filter(constants::PIN_FILTER_ALL_GROUPS), 2);

        let wa = RectI::new(0, 0, 1920, 1040);
        assert_eq!(mgr.arrange_visible_grid(wa, 1.0, false), 2);
        let r0 = mgr.pins()[0].rect;
        let r1 = mgr.pins()[1].rect;
        assert!(!r0.intersects(r1));
        assert!(wa.contains_rect(r0) && wa.contains_rect(r1));

        // 原子会话持久化与多屏断连安全钳位验证
        let session_store = PinSessionStore::new(session_dir.clone());
        assert_eq!(session_store.save_session(mgr.pins(), &mgr.groups).unwrap(), 2);
        let loaded_session = session_store
            .load_session(&[RectI::new(0, 0, 1280, 720)], RectI::new(0, 0, 1280, 720))
            .unwrap()
            .unwrap();
        assert_eq!(loaded_session.items.len(), 2);

        // 关闭入回收站 + 后悔药完整恢复（保留标注与分组）
        assert!(mgr.close_pin(info1.pin_id));
        assert_eq!(mgr.pins().len(), 1);
        assert_eq!(mgr.recycle_bin.count(), 1);
        let restored_id = mgr.restore_last_closed().unwrap().unwrap();
        assert_eq!(mgr.pins().len(), 2);
        let restored_pin = mgr.get_pin(restored_id).unwrap();
        assert_eq!(restored_pin.group_id, 1);
        assert_eq!(restored_pin.markup_elements.len(), 1);

        // FeatureModule 注册与核心 RPC 调度验证
        let shared_mgr = Arc::new(Mutex::new(mgr));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(CapturePinModule::new(Arc::clone(&shared_mgr))))
            .unwrap();
        assert_eq!(
            reg.descriptors_in_domain(FaultDomain::CoreHost)[0].id,
            "capture_pin"
        );

        let list_resp = reg.dispatch_rpc(&RpcRequest {
            method: "pin.list".to_string(),
            trace_id: "pin-1".to_string(),
            payload: json!({}),
        });
        assert!(list_resp.ok);
        assert_eq!(list_resp.data.unwrap()["total"], 2);

        let close_all_resp = reg.dispatch_rpc(&RpcRequest {
            method: "pin.closeAll".to_string(),
            trace_id: "pin-2".to_string(),
            payload: json!({}),
        });
        assert!(close_all_resp.ok);
        assert_eq!(close_all_resp.data.unwrap()["closedCount"], 2);

        let restore_resp = reg.dispatch_rpc(&RpcRequest {
            method: "pin.restoreLastClosed".to_string(),
            trace_id: "pin-3".to_string(),
            payload: json!({}),
        });
        assert!(restore_resp.ok);
        assert!(restore_resp.data.unwrap()["restoredPinId"].is_u64());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pin_zoom_wheel_accumulator_anchor_session_opacity_and_hud_adaptation() {
        // 1. 精密触控板亚刻度累积（满 60 吐出 120）与反向自动清零
        let mut acc = PinWheelAccumulator::default();
        assert_eq!(acc.consume(30, 1000, true), 0);
        assert_eq!(acc.consume(30, 1050, true), 120);
        assert_eq!(acc.consume(40, 1100, true), 0);
        assert_eq!(acc.consume(-60, 1120, true), -120);

        // 2. 400ms 锚点会话复用消除连续 1% 微调漂移
        let mut session = PinZoomAnchorSession::default();
        let rect = RectI::new(100, 100, 500, 400);
        let a1 = session.resolve(rect, Some((200.0, 200.0)), 1000, PinZoomAnchorMode::Cursor);
        assert!(!a1.reused_session);
        session.record_applied_rect(rect);
        let a2 = session.resolve(rect, Some((201.0, 200.5)), 1100, PinZoomAnchorMode::Cursor);
        assert!(a2.reused_session);
        assert!((a2.rel_x - a1.rel_x).abs() < 1e-9);

        // 3. 精细透明度调节（5% vs Alt 1%）与窄窗口 HUD 防溢出降级
        assert!((PinZoomPolicy::compute_wheel_opacity_target(1.0, -120, false) - 0.95).abs() < 1e-5);
        assert!((PinZoomPolicy::compute_wheel_opacity_target(1.0, -120, true) - 0.99).abs() < 1e-5);
        let full_hud = PinZoomPolicy::format_zoom_hud_text(1.25, 400, 200, true, 300.0, 1.0, "Fine");
        assert!(full_hud.contains("Fine") && full_hud.contains("500x250"));
        let narrow_hud = PinZoomPolicy::format_zoom_hud_text(1.25, 400, 200, true, 70.0, 1.0, "Fine");
        assert_eq!(narrow_hud, "125%");
    }

    #[cfg(feature = "full")]
    #[test]
    fn pin_fold_saliency_wide_banner_corner_fallback_and_unfold_zero_drift() {
        // 1. 极端宽条图（600 x 120），显著内容带位于右侧 x=420..540
        let mut wide =
            ImageBuf::filled_bgra(600, 120, PixelFormat::Bgra8Straight, [245, 245, 245, 255])
                .unwrap();
        for y in 15..105u32 {
            let row = wide.row_mut(y);
            for x in 420..540u32 {
                let o = (x as usize) * 4;
                if ((x + y) & 3) == 0 {
                    row[o..o + 4].copy_from_slice(&[20, 30, 220, 255]);
                } else {
                    row[o..o + 4].copy_from_slice(&[30, 30, 30, 255]);
                }
            }
        }
        let res = compute_smart_fold_crop_plan(&wide, &PinFoldSaliencyOptions::default());
        assert!(res.used_saliency_band);
        assert_eq!(res.plan.src_rect.height(), 120);
        assert!(res.plan.src_rect.left <= 430 && res.plan.src_rect.right >= 530);

        // 2. Corner 模式空透明角兜底：前景仅在右下角 (200..260, 200..260)，应自动贴合前景区
        let corner_plan = PinFoldThumbnailPolicy::compute_corner_crop_plan(
            300,
            300,
            1.0,
            56,
            None,
            false,
            Some(RectI::new(200, 200, 260, 260)),
        );
        assert!(corner_plan.src_rect.left >= 180 && corner_plan.src_rect.top >= 180);

        // 3. 折叠未移动展开零漂移恢复原位；拖动后按新缩略图中心展开并钳制工作区
        let wa = RectI::new(0, 0, 1920, 1040);
        let saved = RectI::new(300, 200, 700, 500);
        let fold_rc = RectI::new(460, 310, 540, 370);
        let unfold_same =
            PinFoldThumbnailPolicy::compute_unfold_window_rect(fold_rc, saved, false, (400, 300), wa);
        assert_eq!(unfold_same, saved);
        let moved_fold = RectI::new(1840, 960, 1920, 1020);
        let unfold_moved = PinFoldThumbnailPolicy::compute_unfold_window_rect(
            moved_fold,
            saved,
            true,
            (400, 300),
            wa,
        );
        assert!(wa.contains_rect(unfold_moved));
    }

    #[cfg(feature = "full")]
    #[test]
    fn gif_decoder_disposal_semantics_and_malformed_header_rejection() {
        // 1. 非法签名直接报错不 panic
        assert!(PinGifDecoder::decode_bytes(b"NOT_A_GIF").is_err());

        // 2. 验证 DisposalMethod::Background 恢复透明像素（帧 0 填红并设 Background，帧 1 仅改局部 (2,2)）
        let mut bytes = Vec::new();
        {
            let palette = [255, 0, 0, 0, 255, 0, 0, 0, 0, 255, 255, 255];
            let mut enc = GifEncoder::new(&mut bytes, 8, 8, &palette).unwrap();
            let mut f0 = GifFrame::from_indexed_pixels(8, 8, vec![0u8; 64], None);
            f0.dispose = gif::DisposalMethod::Background;
            f0.delay = 5;
            enc.write_frame(&f0).unwrap();

            let mut f1 = GifFrame::from_indexed_pixels(2, 2, vec![1u8; 4], None);
            f1.left = 2;
            f1.top = 2;
            f1.dispose = gif::DisposalMethod::Keep;
            f1.delay = 5;
            enc.write_frame(&f1).unwrap();
        }
        let anim = PinGifDecoder::decode_bytes(&bytes).unwrap();
        assert_eq!(anim.frame_count(), 2);
        // 帧 0 (0,0) 为纯红不透明 (BGRA=[0,0,255,255])
        assert_eq!(&anim.frames[0].row(0)[0..4], &[0, 0, 255, 255]);
        // 帧 1 因帧 0 Background 清除，(0,0) 变为全透明 (A=0)，局部 (2,2) 为纯绿
        assert_eq!(anim.frames[1].row(0)[3], 0);
        assert_eq!(&anim.frames[1].row(2)[2 * 4..2 * 4 + 4], &[0, 255, 0, 255]);
    }

    #[cfg(feature = "full")]
    #[test]
    fn pin_recycle_bin_limits_multimonitor_clamp_rotate_flip_and_alignment() {
        // 1. 安全文件名路径穿越拦截 + 拔除副屏后的坐标钳位
        assert!(PinSessionStore::is_safe_media_file_name("pin_12_v1.png"));
        assert!(!PinSessionStore::is_safe_media_file_name("../pin_12_v1.png"));
        assert!(!PinSessionStore::is_safe_media_file_name("evil.exe"));

        let primary = RectI::new(0, 0, 1920, 1040);
        let orphan_rect = RectI::new(-1600, 100, -1200, 400);
        let clamped =
            PinSessionStore::clamp_rect_to_available_monitors(orphan_rect, &[primary], primary);
        assert!(primary.contains_rect(clamped));

        // 2. 回收站有界字节上限 FIFO 淘汰验证
        let mut bin = PinRecycleBin::new(10, 1200);
        for i in 0..4 {
            bin.push(ClosedPinSnapshot {
                compressed_image_png: vec![i as u8; 300],
                compressed_clean_base_png: Vec::new(),
                markup_elements: Vec::new(),
                source_text: String::new(),
                note: format!("n{i}"),
                gif_path: None,
                rect: RectI::new(0, 0, 50, 50),
                orig_width: 50,
                orig_height: 50,
                scale: 1.0,
                opacity: 1.0,
                card_corner_radius: 0.0,
                inverted: false,
                grayscale: false,
                show_shadow: true,
                show_border: true,
                group_id: 0,
            });
        }
        assert!(bin.total_bytes() <= 1200);
        assert_eq!(bin.pop_latest().unwrap().note, "n3");

        // 3. 正交旋转 90 度 + 水平翻转 + 分组对齐验证
        let mut img = ImageBuf::new_zeroed(4, 2, PixelFormat::Bgra8Straight).unwrap();
        img.row_mut(0)[0..4].copy_from_slice(&[10, 20, 30, 255]); // 左上角标记像素
        let mut pin = PinWindow::new_image(1, PointI::new(120, 80), img, 1);
        pin.rotate(90).unwrap();
        assert_eq!((pin.orig_width, pin.orig_height), (2, 4));
        // 顺时针旋转 90° 后原 (0,0) 落至新右上角 (1,0)
        assert_eq!(
            &pin.image_slot.materialize_hot().unwrap().row(0)[4..8],
            &[10, 20, 30, 255]
        );
        pin.flip(true).unwrap();
        // 水平翻转后从 (1,0) 回到 (0,0)
        assert_eq!(
            &pin.image_slot.materialize_hot().unwrap().row(0)[0..4],
            &[10, 20, 30, 255]
        );

        let mut p2 = PinWindow::new_image(
            2,
            PointI::new(340, 210),
            make_solid_pin_image(40, 40, [1, 2, 3, 255]).unwrap(),
            2,
        );
        p2.visible = true;
        let mut list = vec![pin, p2];
        PinGroupManager::align_visible_pins(&mut list, PinAlignKind::Left);
        assert_eq!(list[0].rect.left, list[1].rect.left);
    }

    #[cfg(feature = "full")]
    #[test]
    fn image_filters_smart_placements_and_opacity_slider_math() {
        // 1. 灰度 / 反色 / 组合变换保留 Alpha
        let mut img = ImageBuf::new_zeroed(2, 2, PixelFormat::Bgra8Straight).unwrap();
        img.row_mut(0)[0..4].copy_from_slice(&[30, 120, 210, 180]); // B=30, G=120, R=210, A=180
        let gray = apply_grayscale_bgra(&img).unwrap();
        let gpx = &gray.row(0)[0..4];
        assert_eq!(gpx[0], gpx[1]);
        assert_eq!(gpx[1], gpx[2]);
        assert_eq!(gpx[3], 180);

        let inv = apply_invert_bgra(&img).unwrap();
        assert_eq!(&inv.row(0)[0..4], &[225, 135, 45, 180]);

        let combined = apply_image_transforms_bgra(&img, 90, true, false, true, false).unwrap();
        assert_eq!(combined.width(), 2);
        assert_eq!(combined.height(), 2);

        // 2. 折叠偷窥窗与 5 级备注弹窗避让
        let wa = RectI::new(0, 0, 1920, 1040);
        let thumb = RectI::new(1820, 400, 1900, 460);
        let peek = compute_fold_peek_placement(thumb, wa, 400, 300, 1.0);
        // 靠右边缘时自动翻转到折叠胶囊左侧且不重叠
        assert_eq!(peek.side, PinFoldPeekSide::Left);
        assert!(!peek.card_rect.intersects(thumb));

        let anchor = RectI::new(400, 200, 720, 420);
        let avoid = RectI::new(400, 150, 720, 192);
        let pop = compute_note_popup_smart_placement(anchor, wa, Some(avoid), 360, 112, 10);
        // 上方被 avoid 占据时自动降落至正下方
        assert_eq!(pop.top, anchor.bottom + 10);
        assert!(!pop.intersects(anchor));
        assert!(!pop.intersects(avoid));

        // 3. 右键菜单级联多屏翻转与不透明度滑块 50%/75%/100% 磁吸
        let sub_pos = compute_pin_context_menu_submenu_pos(
            RectI::new(1650, 100, 1910, 460),
            120,
            240,
            220,
            wa,
            10,
            3,
        );
        assert!(sub_pos.x < 1650);
        assert!((opacity_from_slider_x(100.0, 100.0, 200.0) - 0.10).abs() < 1e-4);
        assert!((opacity_from_slider_x(200.0, 100.0, 200.0) - 1.00).abs() < 1e-4);
        let x75 = slider_x_from_opacity(0.75, 100.0, 200.0);
        assert!((opacity_from_slider_x(x75 + 1.0, 100.0, 200.0) - 0.75).abs() < 1e-4);
    }

    #[test]
    fn pin_key_down_matches_main_pin_input_controller() {
        // L -> 逆时针 90°；P -> 置顶锁定；T -> 鼠标穿透；Ctrl+T -> OCR；Ctrl+Shift+T -> 翻译
        assert_eq!(
            resolve_pin_key_down(b'L' as u16, false, false, false, false).action,
            PinShortcutAction::RotateCounterClockwise90
        );
        assert_eq!(
            resolve_pin_key_down(b'P' as u16, false, false, false, false).action,
            PinShortcutAction::ToggleAlwaysOnTop
        );
        assert_eq!(
            resolve_pin_key_down(b'T' as u16, false, false, false, false).action,
            PinShortcutAction::ToggleClickThrough
        );
        assert_eq!(
            resolve_pin_key_down(b'T' as u16, true, false, false, false).action,
            PinShortcutAction::ExtractText
        );
        assert_eq!(
            resolve_pin_key_down(b'T' as u16, true, true, false, false).action,
            PinShortcutAction::TranslateInPlace
        );
        // Ctrl+1..9 归组, Ctrl+0 移出, Alt+0..9 按组查看
        let g3 = resolve_pin_key_down(b'3' as u16, true, false, false, false);
        assert_eq!(g3.action, PinShortcutAction::AssignOrToggleGroup);
        assert_eq!(g3.group_index, 3);
        let a2 = resolve_pin_key_down(b'2' as u16, false, false, true, false);
        assert_eq!(a2.action, PinShortcutAction::FilterByGroup);
        assert_eq!(a2.group_index, 2);
        let a0 = resolve_pin_key_down(b'0' as u16, false, false, true, false);
        assert_eq!(a0.action, PinShortcutAction::ShowAllGroups);
        // 5..9 设置透明度，方向键+Shift 10px 微调，文字选区保护 L/R
        let op7 = resolve_pin_key_down(b'7' as u16, false, false, false, false);
        assert_eq!(op7.action, PinShortcutAction::SetOpacity);
        assert!((op7.opacity_value - 0.7).abs() < 1e-4);
        let nudge = resolve_pin_key_down(0x27, false, true, false, false);
        assert_eq!(nudge.action, PinShortcutAction::Nudge);
        assert_eq!(nudge.nudge_dx, 10);
        assert_eq!(
            resolve_pin_key_down(b'R' as u16, false, false, false, true).action,
            PinShortcutAction::None
        );
        // 文字上下文下 H/W/U 高亮/波浪/下划线与 B 保护；Ctrl+Z/Y/V 与 ,/. 历史切换及 Ctrl+Alt 守卫
        assert_eq!(
            resolve_pin_key_down(b'H' as u16, false, false, false, true).action,
            PinShortcutAction::AnnotateSelectedHighlight
        );
        assert_eq!(
            resolve_pin_key_down(b'W' as u16, false, false, false, true).action,
            PinShortcutAction::AnnotateSelectedWavy
        );
        assert_eq!(
            resolve_pin_key_down(b'U' as u16, false, false, false, true).action,
            PinShortcutAction::AnnotateSelectedUnderline
        );
        assert_eq!(
            resolve_pin_key_down(b'B' as u16, false, false, false, true).action,
            PinShortcutAction::None
        );
        assert_eq!(
            resolve_pin_key_down(b'Z' as u16, true, false, false, false).action,
            PinShortcutAction::UndoPinMarkup
        );
        assert_eq!(
            resolve_pin_key_down(b'Z' as u16, true, true, false, false).action,
            PinShortcutAction::RedoPinMarkup
        );
        assert_eq!(
            resolve_pin_key_down(b'Y' as u16, true, false, false, false).action,
            PinShortcutAction::RedoPinMarkup
        );
        assert_eq!(
            resolve_pin_key_down(b'V' as u16, true, false, false, false).action,
            PinShortcutAction::PasteHistoryOrClipboard
        );
        assert_eq!(
            resolve_pin_key_down(0xBC, false, false, false, false).action,
            PinShortcutAction::HistoryPrev
        );
        assert_eq!(
            resolve_pin_key_down(0xBE, false, false, false, false).action,
            PinShortcutAction::HistoryNext
        );
        assert_eq!(
            resolve_pin_key_down(b'Z' as u16, true, false, true, false).action,
            PinShortcutAction::None
        );
        assert_eq!(
            resolve_pin_key_down(0x20, false, false, false, false).action,
            PinShortcutAction::ToggleGifPlayback
        );
    }

    #[test]
    fn border_four_styles_pure_toggle_and_floating_bar_corridor_geometry() {
        assert_eq!(PinBorderStyle::parse("soft_glow"), PinBorderStyle::SoftGlow);
        assert_eq!(PinBorderStyle::parse("vivid_glow"), PinBorderStyle::VividGlow);
        assert_eq!(PinBorderStyle::parse("shadow_only"), PinBorderStyle::ShadowOnly);
        assert_eq!(PinBorderStyle::parse("none"), PinBorderStyle::None);

        let cur = PinBorderVisualFlags {
            show_border: true,
            show_shadow: true,
        };
        let pure = toggle_pin_borderless_pure_state(cur, PinBorderStyle::SoftGlow, true, true);
        assert!(pure.is_borderless_pure(PinBorderStyle::SoftGlow));
        let restored = toggle_pin_borderless_pure_state(pure, PinBorderStyle::SoftGlow, true, true);
        assert!(restored.show_border && restored.show_shadow);

        // 悬浮条四向停靠与无闪烁桥接走廊验证
        let work = RectI::new(0, 0, 1920, 1040);
        let pin_rc = RectI::from_xywh(400, 300, 320, 220);
        let dock = compute_floating_bar_dock_rect(pin_rc, 280, 38, 1.0, work, true);
        assert_eq!(dock.side, PinFloatingBarDockSide::Above);
        assert!(dock.bar_rect.bottom < pin_rc.top);
        // 位于贴图与上方悬浮条之间的空隙中点必须在安全桥接走廊内，防止闪烁隐藏
        let gap_mid_x = (pin_rc.left + pin_rc.right) / 2;
        let gap_mid_y = (dock.bar_rect.bottom + pin_rc.top) / 2;
        assert!(is_point_in_safe_hover_corridor(
            pin_rc,
            dock.bar_rect,
            None,
            (gap_mid_x, gap_mid_y),
            1.0
        ));
        // 远离开安全区外的点必须返回 false
        assert!(!is_point_in_safe_hover_corridor(
            pin_rc,
            dock.bar_rect,
            None,
            (10, 10),
            1.0
        ));
    }

    #[test]
    fn eight_way_resize_hit_test_live_text_click_toggle_corner_radius_and_reedit_coords() {
        // 1. 8 向边缘/角点命中与对角线等比缩放
        let win_rc = RectI::from_xywh(100, 100, 400, 300);
        // 中心区不触发缩放
        assert!(!hit_test_pin_resize(win_rc, PointI::new(300, 250), 1.0, 1.0).is_active());
        // 左上角 (-1, -1) -> SizeNWSE
        let tl = hit_test_pin_resize(win_rc, PointI::new(102, 102), 1.0, 1.0);
        assert_eq!((tl.dir_x, tl.dir_y), (-1, -1));
        assert_eq!(tl.cursor_kind(), PinResizeCursorKind::SizeNWSE);
        assert_eq!(tl.anchor_fraction(), (1.0, 1.0));
        // 右下角 (+1, +1) -> SizeNWSE，向外拖动放大倍率
        let br = hit_test_pin_resize(win_rc, PointI::new(498, 398), 1.0, 1.0);
        assert_eq!((br.dir_x, br.dir_y), (1, 1));
        assert_eq!(br.cursor_kind(), PinResizeCursorKind::SizeNWSE);
        let scaled = br.scale_at(PointI::new(598, 473), 400, 300);
        assert!((scaled - 1.25).abs() < 0.01, "scaled={scaled}");
        let resized_rc = br.compute_resized_rect(scaled, 400, 300);
        assert_eq!(resized_rc.left, win_rc.left);
        assert_eq!(resized_rc.top, win_rc.top);
        assert_eq!(resized_rc.width(), 500);
        // 右上角 (+1, -1) -> SizeNESW；左边 (-1, 0) -> SizeWE；底边 (0, +1) -> SizeNS
        assert_eq!(
            hit_test_pin_resize(win_rc, PointI::new(498, 102), 1.0, 1.0).cursor_kind(),
            PinResizeCursorKind::SizeNESW
        );
        assert_eq!(
            hit_test_pin_resize(win_rc, PointI::new(102, 250), 1.0, 1.0).cursor_kind(),
            PinResizeCursorKind::SizeWE
        );
        assert_eq!(
            hit_test_pin_resize(win_rc, PointI::new(300, 398), 1.0, 1.0).cursor_kind(),
            PinResizeCursorKind::SizeNS
        );

        // 2. Live Text 智能文字划选 vs 空白/Space 移窗分流
        let text_hit = PinLiveTextState {
            live_text_enabled: true,
            ocr_ready: true,
            hit_text_block: true,
            ..Default::default()
        };
        assert_eq!(resolve_pin_cursor_kind(&text_hit), PinCursorKind::TextBeam);
        assert_eq!(
            resolve_pin_left_press_mode(&text_hit, false),
            PinLeftPressMode::StartLiveTextSelection
        );
        let space_override = PinLiveTextState {
            space_held: true,
            ..text_hit
        };
        assert_eq!(
            resolve_pin_cursor_kind(&space_override),
            PinCursorKind::MoveWindow
        );
        assert_eq!(
            resolve_pin_left_press_mode(&space_override, false),
            PinLeftPressMode::StartWindowDrag
        );
        let blank_in_ocr_mode = PinLiveTextState {
            text_selection_mode: true,
            ocr_ready: true,
            hit_text_block: false,
            ..Default::default()
        };
        assert_eq!(
            resolve_pin_left_press_mode(&blank_in_ocr_mode, false),
            PinLeftPressMode::StartWindowDrag
        );

        // 3. Click 模式再次点击空白画布切换收起
        assert_eq!(
            resolve_pin_canvas_click_release(PinCanvasClickReleaseInput {
                trigger_mode: PinToolbarTriggerMode::Click,
                ..Default::default()
            }),
            PinCanvasClickReleaseAction::ToggleClickToolbar
        );
        assert_eq!(
            resolve_pin_canvas_click_release(PinCanvasClickReleaseInput {
                trigger_mode: PinToolbarTriggerMode::Click,
                moved_beyond_threshold: true,
                ..Default::default()
            }),
            PinCanvasClickReleaseAction::None
        );

        // 4. 展开态圆角与无边模式协同
        let r_normal = compute_pin_effective_corner_radius_px(
            false,
            true,
            true,
            PinBorderStyle::SoftGlow,
            false,
            1.0,
            400,
            300,
        );
        assert!(r_normal >= 7.0);
        let r_pure_borderless = compute_pin_effective_corner_radius_px(
            false,
            false,
            false,
            PinBorderStyle::None,
            false,
            1.0,
            400,
            300,
        );
        assert_eq!(r_pure_borderless, 0.0);

        // 5. 缩放/超屏贴图二次编辑 1:1 坐标往返不裁切
        let mon = RectI::new(0, 0, 1920, 1040);
        // 0.5x 缩小贴图：原图 1000x800，显示 500x400
        let zoomed_pin_rc = RectI::from_xywh(300, 200, 500, 400);
        let geo = compute_pin_reedit_canvas_geometry(zoomed_pin_rc, 1000, 800, mon);
        assert!(!geo.requires_long_canvas);
        assert_eq!(geo.base_canvas_rect.width(), 1000);
        assert_eq!(geo.base_canvas_rect.height(), 800);
        let (post_rc, kept_scale) = compute_pin_post_reedit_rect(
            zoomed_pin_rc,
            0.5,
            geo.base_canvas_rect,
            Some(geo.base_canvas_rect),
            1000,
            800,
            mon,
        );
        assert!((kept_scale - 0.5).abs() < 1e-4);
        assert_eq!((post_rc.width(), post_rc.height()), (500, 400));

        // 超单屏长图 (800 x 2600) 自动标记 requires_long_canvas=true 且 1:1 不截断
        let long_geo = compute_pin_reedit_canvas_geometry(
            RectI::from_xywh(100, 100, 400, 900),
            800,
            2600,
            mon,
        );
        assert!(long_geo.requires_long_canvas);
        assert_eq!(long_geo.base_canvas_rect.width(), 800);
        assert_eq!(long_geo.base_canvas_rect.height(), 2600);

        // 6. K / C 快捷键与命名模板 + 分组颜色元数据治理
        assert_eq!(
            resolve_pin_key_down(b'K' as u16, false, false, false, false).action,
            PinShortcutAction::StartCropMode
        );
        let pick_hex = resolve_pin_key_down(b'C' as u16, false, false, false, false);
        assert_eq!(pick_hex.action, PinShortcutAction::PickPixelColor);
        assert!(!pick_hex.complementary_color_format);
        let pick_rgb = resolve_pin_key_down(b'C' as u16, false, true, false, false);
        assert_eq!(pick_rgb.action, PinShortcutAction::PickPixelColor);
        assert!(pick_rgb.complementary_color_format);
        assert_eq!(
            PinFileNamingPolicy::build_pin_export_filename(
                "",
                "Snap_{w}x{h}",
                "Tools3000",
                "webp",
                640,
                480
            ),
            "Snap_640x480.webp"
        );
        assert_eq!(
            PinFileNamingPolicy::build_pin_export_filename(
                "原型评审",
                "Snap_{w}x{h}",
                "Tools3000",
                "jpg",
                640,
                480
            ),
            "原型评审.jpg"
        );
        let mut gm = PinGroupManager::default();
        assert!(!gm.has_group_customization(2));
        assert!(gm.set_group_color(2, Some("#10B981".to_string())));
        assert!(gm.has_group_customization(2));
        assert_eq!(gm.group_accent_hex(2), "#10B981");
        assert!(gm.reset_group_meta(2));
        assert!(!gm.has_group_customization(2));
    }

    #[test]
    fn session_store_save_entries_preserves_extended_metadata_and_clears_orphans() {
        let dir = unique_temp_dir("session_entries");
        let store = PinSessionStore::new(dir.clone());
        assert!(!store.has_persisted_session());

        let img = make_solid_pin_image(12, 8, [10, 20, 30, 255]).unwrap();
        let rec = PinSessionRecord {
            id: "101".to_string(),
            rect: RectI::from_xywh(120, 140, 12, 8),
            orig_width: 12,
            orig_height: 8,
            scale: 1.25,
            opacity: 0.85,
            group_id: 2,
            collapsed: true,
            always_on_top: false,
            click_through: true,
            show_shadow: true,
            show_border: false,
            inverted: true,
            grayscale: true,
            note: "persist-note".to_string(),
            source_text: "src".to_string(),
            dpi: 144,
            locked: true,
            sidecar_key: "sc_101".to_string(),
            clipboard_item_id: 88,
            content_hash: "hash101".to_string(),
            rotation_deg: 90,
            flip_h: true,
            flip_v: false,
            translate_mode: "bilingual".to_string(),
            translate_target_lang: "ja-JP".to_string(),
            ..Default::default()
        };
        assert_eq!(
            store.save_session_entries(&[(rec, img)], 2, false).unwrap(),
            1
        );
        assert!(store.has_persisted_session());

        let mon = RectI::new(0, 0, 1920, 1040);
        let loaded = store
            .load_session(&[mon], mon)
            .unwrap()
            .expect("loaded session");
        assert_eq!(loaded.document.active_group_filter, 2);
        assert_eq!(loaded.items.len(), 1);
        let (r, loaded_img) = &loaded.items[0];
        assert_eq!(r.id, "101");
        assert_eq!(r.dpi, 144);
        assert!(r.locked);
        assert!(r.collapsed);
        assert_eq!(r.note, "persist-note");
        assert_eq!(r.sidecar_key, "sc_101");
        assert_eq!(r.clipboard_item_id, 88);
        assert_eq!(r.content_hash, "hash101");
        assert_eq!(r.rotation_deg, 90);
        assert!(r.flip_h);
        assert_eq!(r.translate_mode, "bilingual");
        assert_eq!(r.translate_target_lang, "ja-JP");
        assert_eq!((loaded_img.width(), loaded_img.height()), (12, 8));

        store.clear_session().unwrap();
        let reloaded = store.load_session(&[mon], mon).unwrap().expect("empty doc");
        assert!(reloaded.items.is_empty());
        assert!(!dir.join("pin_101_v1.png").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
