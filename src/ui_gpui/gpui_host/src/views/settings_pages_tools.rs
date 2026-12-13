// ─────────────────────────────────────────────────────────────────────────────
// settings_pages_tools.rs — 17 大效率工具专属工作台
//
// 覆盖页面：
//   todo / capture / history / ocr / clipboard / gesture / hotcorner /
//   text_expander / window_manager / keyboard_remapper / search /
//   dialog_enhancer / file_locksmith / picasa_viewer / keycast / spotlight / remote_boost
//
// 全部 17 页严格对接真实 C++ IPC 与本地 WAL 存储，0 占位空屏、0 Emoji、0 压扁按钮。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, rgb, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::write_dotted_value;
use tools3000_todo_engine::{LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED};

use super::{
    canonical_wm_action, default_demo_snap_layouts, extract_snap_layouts_array, flat_trash_button,
    format_bytes_human, icon_button, metric_tile, parse_hex_color, resolve_snap_layout_zones,
    selectable_chip, std_button, t3k_btn_icon, SettingsAppView, SnapLayoutModel,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    elevated_card, flat_divider, floating_shadows, gradient_hero_card, kbd_cap, kbd_combo,
    pulsing_status_pill, section_heading, segmented_item, segmented_track, status_pill,
    BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};

/// 快捷短语 15 枚动态宏速查定义
const TEXT_EXPANDER_MACROS: &[(&str, &str)] = &[
    ("{{date}}", "当前日期"),
    ("{{time}}", "当前时间"),
    ("{{datetime}}", "日期时间"),
    ("{{year}}", "年份"),
    ("{{month}}", "月份"),
    ("{{day}}", "日期"),
    ("{{weekday}}", "星期"),
    ("{{iso_date}}", "ISO 日期"),
    ("{{timestamp}}", "时间戳"),
    ("{{clipboard}}", "剪贴板文本"),
    ("{{cursor}}", "展开后光标落点"),
    ("{{uuid}}", "随机 UUID"),
    ("{{user}}", "当前用户名"),
    ("{{host}}", "主机名"),
    ("{{random4}}", "4 位随机数"),
];

/// 鼠标手势 17 个滚轮/摇杆触发器清单（对齐 GesturePlugin）
const GESTURE_TRIGGER_SPECS: &[(&str, &str)] = &[
    ("right_drag", "右键拖拽划动手势"),
    ("middle_drag", "中键拖拽划动手势"),
    ("x1_drag", "侧键 X1 拖拽手势"),
    ("x2_drag", "侧键 X2 拖拽手势"),
    ("right_wheel_up", "按住右键 + 滚轮上滚"),
    ("right_wheel_down", "按住右键 + 滚轮下滚"),
    ("left_wheel_up", "按住左键 + 滚轮上滚"),
    ("left_wheel_down", "按住左键 + 滚轮下滚"),
    ("right_left_rocker", "按住右键 + 点左键（摇杆）"),
    ("left_right_rocker", "按住左键 + 点右键（摇杆）"),
    ("right_middle_click", "按住右键 + 点中键"),
    ("right_x1_click", "按住右键 + 点侧键 X1"),
    ("right_x2_click", "按住右键 + 点侧键 X2"),
    ("left_edge_wheel", "屏幕左边缘滚轮调音量"),
    ("right_edge_wheel", "屏幕右边缘滚轮调亮度"),
    ("top_edge_wheel", "屏幕顶边缘滚轮切标签"),
    ("taskbar_wheel", "任务栏滚轮切换窗口"),
];

/// 屏幕触发角内置动作预设（严格对接 HotCornerEngine::setCornerAction）
const HOTCORNER_PRESETS: &[(&str, &str)] = &[
    ("", "禁用（无动作）"),
    ("capture", "区域截图与标注"),
    ("search", "全局快速搜索"),
    ("clipboard", "呼出历史剪贴板"),
    ("record", "开始屏幕录制"),
    ("ocr", "截屏文字识别 (OCR)"),
    ("show_desktop", "显示桌面 (Win+D)"),
    ("task_view", "任务视图 (Win+Tab)"),
    ("super_panel", "唤起上下文超级面板"),
    ("lock_screen", "锁定屏幕"),
];

/// Picasa 看图器 41 种图像格式分类矩阵
const PICASA_FORMAT_GROUPS: &[(&str, &[&str])] = &[
    ("常规位图 (12)", &["JPG", "JPEG", "JPE", "PNG", "BMP", "GIF", "ICO", "CUR", "TIF", "TIFF", "TGA", "BMP2"]),
    ("现代高压缩与动图 (8)", &["WEBP", "AVIF", "HEIC", "HEIF", "JXL", "JP2", "APNG", "PSD"]),
    ("专业相机 RAW (15)", &["CR2", "CR3", "NEF", "ARW", "DNG", "ORF", "RW2", "PEF", "RAF", "SRW", "SRF", "SR2", "KDC", "DCR", "MRW"]),
    ("HDR 与矢量辅助 (6)", &["HDR", "EXR", "SVG", "DDS", "QOI", "PPM"]),
];

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 待办清单工作台 (todo) — 直连 TodoStore WAL + 快速录入 + Microsoft To Do 双通道导入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_todo_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (my_day, important, planned, completed) = self.todo_counts;

        v_flex()
            .gap(px(14.0))
            // 极净横幅 + 独立窗口唯一主色入口
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .gap(px(2.5))
                                .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child("Tools3000 原生待办清单 (To Do)"))
                                .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("纯 Rust WAL 原子持久存储，支持独立固定到 Windows 任务栏与多清单管理")),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .child(
                                    std_button("todo-refresh-local", "刷新统计", BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_todo_local_state();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("todo-open-standalone", "打开独立待办窗口", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(|_, _, _| {
                                            push_host_command(HostUiCommand::ShowTodo { view: None });
                                        }),
                                ),
                        ),
                ),
            )
            // 4 枚扁平实时统计 KPI 卡（点击直达对应视图）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .children([
                        ("我的一天", my_day, LIST_MY_DAY, "sun", true),
                        ("重要任务", important, LIST_IMPORTANT, "star", false),
                        ("已计划日程", planned, LIST_PLANNED, "calendar", false),
                        ("已完成归档", completed, LIST_COMPLETED, "square-check", false),
                    ].into_iter().map(|(lbl, count, view_id, ic, accent)| {
                        let target_view = view_id.to_string();
                        v_flex()
                            .id(SharedString::from(format!("todo-stat-{view_id}")))
                            .flex_1()
                            .p(px(13.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                            .cursor_pointer()
                            .gap(px(6.0))
                            .on_click(move |_, _, _| {
                                push_host_command(HostUiCommand::ShowTodo {
                                    view: Some(target_view.clone()),
                                });
                            })
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(lucide_svg(ic, 14.5).text_color(if accent { pal.accent_text } else { pal.text_muted }))
                                    .child(lucide_svg("arrow-up-right", 13.0).text_color(pal.text_muted)),
                            )
                            .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(if accent { pal.accent_text } else { pal.text_primary }).child(count.to_string()))
                            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(lbl))
                    })),
            )
            // 内嵌快速录入条（回车直接写入 TodoStore 并刷新统计）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速录入待办至「我的一天」"))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.todo_quick_add_input).cleanable(true)))
                            .child(
                                std_button("todo-quick-add-btn", "添加", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let raw = this.todo_quick_add_input.read(cx).value().trim().to_string();
                                        if !raw.is_empty() {
                                            this.quick_add_todo_task(&raw, cx);
                                            this.todo_quick_add_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                    })),
                            ),
                    ),
            )
            // 从 Microsoft To Do 双通道无损导入快捷入口卡（扁平列表无套盒）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("从 Microsoft To Do 一键无损导入"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("支持直接读取本机客户端 SQLite 数据库，或导入 JSON / Outlook CSV / Markdown 文件（全自动幂等去重）")),
                            )
                            .child(
                                std_button(
                                    "todo-browse-import",
                                    if self.todo_importing { "正在选择文件..." } else { "选择文件导入" },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .disabled(self.todo_importing)
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_and_import_todo_file(cx);
                                })),
                            ),
                    )
                    .child(if self.todo_detected_ms_dbs.is_empty() {
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child("未在当前系统检测到本地 Microsoft To Do 客户端数据库，您仍可通过右上角按钮手动选择导出的 JSON / CSV / Markdown / SQLite 文件完成迁移。")
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .child(
                                div()
                                    .py(px(7.0))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(format!("已自动探测到 {} 个本机 Microsoft To Do 客户端数据库", self.todo_detected_ms_dbs.len())),
                            )
                            .children(self.todo_detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                                h_flex()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(1.5))
                                            .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).truncate().child(db.account_hint.clone()))
                                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).truncate().child(format!(
                                                "{} · {}",
                                                format_bytes_human(db.size_bytes),
                                                db.path.display()
                                            ))),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("todo-imp-ms-{idx}")), "一键导入", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.import_ms_todo_local_db(idx, cx);
                                            })),
                                    )
                            }))
                            .into_any_element()
                    })
                    .when_some(self.todo_last_import_summary.clone(), |col, msg| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("square-check", 14.0).text_color(pal.accent_text))
                                .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).child(msg)),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏工作台 (capture) — 贴图 32 组分组管理器 + 固定选区 + 录屏硬件探测
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_capture_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "pin_region" => self.render_capture_pin_region_workbench(pal, is_narrow, cx).into_any_element(),
            "recording" => self.render_capture_recording_caps_card(pal, is_narrow, cx).into_any_element(),
            _ => div().into_any_element(),
        }
    }

    fn render_capture_pin_region_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total_pins = self.pin_group_state.get("totalCount").and_then(Value::as_i64).unwrap_or(0);
        let ungrouped = self.pin_group_state.get("ungroupedCount").and_then(Value::as_i64).unwrap_or(0);
        let all_hidden = self.pin_group_state.get("allHidden").and_then(Value::as_bool).unwrap_or(false);
        let groups = self
            .pin_group_state
            .get("catalog")
            .or_else(|| self.pin_group_state.get("groups"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // 贴图 32 组分组管理器
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("贴图 32 组实时分组管理器"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!("当前屏幕贴图：{total_pins} 张（未分组 {ungrouped} 张），支持新建、智能整理、改名与整组解散"))),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("pin-grp-new", "新建分组", BTN_H_COMPACT)
                                            .primary()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "createNewGroup": true }),
                                                    "已创建并激活新的贴图分组",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pin-grp-arrange", "整理全部贴图", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("layout-grid"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "arrangeAll": true }),
                                                    "已按网格整齐排列全部贴图",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pin-grp-hide", if all_hidden { "恢复全部显示" } else { "隐藏全部贴图" }, BTN_H_COMPACT)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "toggleHideAll": true }),
                                                    "已切换全部贴图显隐状态",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.editing_pin_group_id, |col, gid| {
                        col.child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).child(format!("重命名分组 #{gid}：")))
                                .child(div().flex_1().child(Input::new(&self.pin_group_name_input).cleanable(true)))
                                .child(
                                    std_button("pin-grp-save-name", "保存名称", BTN_H_STANDARD)
                                        .outline()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let name = this.pin_group_name_input.read(cx).value().trim().to_string();
                                            this.editing_pin_group_id = None;
                                            this.pin_group_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "capture.pinGroupControl",
                                                json!({ "renameGroup": { "id": gid, "name": name } }),
                                                format!("已更新贴图分组 #{gid} 名称"),
                                                "capture",
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    std_button("pin-grp-cancel-name", "取消", BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.editing_pin_group_id = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(if groups.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂无活跃贴图分组；按 F3 贴图或点击「新建分组」即可编组管理").into_any_element()
                    } else {
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(groups.into_iter().take(16).map(|g| {
                                let gid = g.get("id").and_then(Value::as_i64).unwrap_or(1);
                                let cnt = g.get("count").and_then(Value::as_i64).unwrap_or(0);
                                let label = g
                                    .get("fullLabel")
                                    .or_else(|| g.get("shortLabel"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("分组")
                                    .to_string();
                                let col_hex = g
                                    .get("colorHex")
                                    .and_then(Value::as_str)
                                    .and_then(parse_hex_color)
                                    .unwrap_or(pal.accent_hex);

                                h_flex()
                                    .h(px(30.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().size(px(8.0)).rounded(px(99.0)).bg(rgb(col_hex)))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).child(format!("{label} ({cnt})")))
                                    .child(
                                        icon_button(SharedString::from(format!("pg-ren-{gid}")), "pencil", "重命名此分组", 24.0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.editing_pin_group_id = Some(gid);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        icon_button(SharedString::from(format!("pg-dis-{gid}")), "x", "解散此分组", 24.0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "dissolveGroup": gid }),
                                                    format!("已解散贴图分组 #{gid}"),
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // 固定选区与历史选区扁平列表管理（零盒中套盒）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("固定选区与历史选区 ({})", self.saved_regions.len())))
                            .child(
                                std_button("reg-clear-unpinned", "清空未置顶", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "capture.clearRegionHistory",
                                            json!({}),
                                            "已清理未置顶的历史截图选区",
                                            "capture",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if self.saved_regions.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂无已记忆选区；完成区域截图后将自动记录，截图时按 R 键可一键轮换复用").into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(self.saved_regions.iter().enumerate().take(12).map(|(idx, reg)| {
                                let rid = reg.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                let name = reg.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("历史选区").to_string();
                                let pinned = reg.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                                let w = reg.get("width").and_then(Value::as_i64).unwrap_or(0);
                                let h = reg.get("height").and_then(Value::as_i64).unwrap_or(0);
                                let rid_pin = rid.clone();
                                let rid_run = rid.clone();
                                let rid_del = rid.clone();
                                h_flex()
                                    .min_h(px(36.0))
                                    .px(px(6.0))
                                    .py(px(5.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg(if pinned { "pin" } else { "history" }, 14.0).text_color(if pinned { pal.accent_text } else { pal.text_muted }))
                                            .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).child(name))
                                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(format!("{w} x {h} px"))),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .when(!is_narrow, |r| {
                                                r.child(
                                                    std_button(SharedString::from(format!("reg-run-{idx}")), "复截", BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.invoke_host_action(
                                                                "capture.triggerWithRegion",
                                                                json!({ "id": rid_run }),
                                                                "已按该选区拉起截图".into(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            })
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-pin-{idx}")),
                                                    if pinned { "取消置顶" } else { "置顶" },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.setRegionPinned",
                                                        json!({ "id": rid_pin, "pinned": !pinned }),
                                                        if !pinned { "已将该选区置顶固定" } else { "已取消选区置顶" },
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("reg-del-{idx}")),
                                                    "删除选区",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.deleteRegion",
                                                        json!({ "id": rid_del }),
                                                        "已删除该历史选区",
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn render_capture_recording_caps_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hw_enc = self.rec_capabilities.get("hardwareEncoder").and_then(Value::as_str).unwrap_or("自动探测 (Media Foundation / D3D11)");
        let sys_audio_ok = self.rec_capabilities.get("systemAudioSupported").and_then(Value::as_bool).unwrap_or(true);
        let mic_cnt = self
            .rec_capabilities
            .get("microphones")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);

        v_flex()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(section_heading("录屏硬件能力与采集设备状态", pal))
                    .child(
                        std_button("rec-refresh-caps", "重新探测硬件", BTN_H_COMPACT)
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_rpc_into("_rec_caps", "recording.getCapabilities", json!({}), cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("视频硬件编码通道", hw_enc.to_string(), None, true, pal))
                    .child(metric_tile("WASAPI 系统内录", if sys_audio_ok { "已就绪" } else { "不可用" }, None, false, pal))
                    .child(metric_tile("可用麦克风设备", format!("{mic_cnt} 台"), None, false, pal)),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 截图历史工作台 (history)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_history_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.history_filter.trim().to_ascii_lowercase();
        let filtered: Vec<&Value> = self
            .history_items
            .iter()
            .filter(|it| {
                if q.is_empty() {
                    return true;
                }
                let path = it.get("filePath").or_else(|| it.get("path")).and_then(Value::as_str).unwrap_or("");
                let ts = it.get("timestamp").or_else(|| it.get("createdAt")).and_then(Value::as_str).unwrap_or("");
                path.to_ascii_lowercase().contains(&q) || ts.to_ascii_lowercase().contains(&q)
            })
            .collect();

        v_flex()
            .gap(px(16.0))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(div().flex_1().min_w(px(220.0)).child(Input::new(&self.history_search_input).cleanable(true)))
                    .child(
                        std_button("hist-refresh", "刷新历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("history", cx);
                            })),
                    )
                    .child(
                        std_button("hist-clear", "清空历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "history.clear",
                                    json!({}),
                                    "已清空截图历史记录",
                                    "history",
                                    cx,
                                );
                            })),
                    ),
            )
            .child(if filtered.is_empty() {
                elevated_card(pal)
                    .p(px(28.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(lucide_svg("history", 22.0).text_color(pal.text_muted))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("暂无截图历史记录"))
                    .child(div().text_size(px(12.2)).text_color(pal.text_muted).child("按下 F1 完成区域截图后，将自动出现在此处，支持一键贴图、复制与另存"))
                    .child(
                        std_button("hist-try-cap", "立即截图一次", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("camera"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action("capture.triggerScreenshot", json!({}), "已拉起区域截图".into(), cx);
                            })),
                    )
                    .into_any_element()
            } else {
                elevated_card(pal)
                    .overflow_hidden()
                    .children(filtered.into_iter().enumerate().map(|(idx, item)| {
                        let id = item.get("id").and_then(Value::as_u64).unwrap_or(0);
                        let orig_idx = item.get("index").and_then(Value::as_i64).unwrap_or(idx as i64);
                        let w = item.get("width").and_then(Value::as_i64).unwrap_or(0);
                        let h = item.get("height").and_then(Value::as_i64).unwrap_or(0);
                        let ts = item.get("timestamp").or_else(|| item.get("createdAt")).and_then(Value::as_str).unwrap_or("近期截图").to_string();
                        let fpath = item.get("filePath").or_else(|| item.get("path")).and_then(Value::as_str).unwrap_or("内存暂存截图").to_string();
                        let payload_id = if id > 0 { json!({ "id": id }) } else { json!({ "index": orig_idx }) };
                        let p_pin = payload_id.clone();
                        let p_copy = payload_id.clone();
                        let p_save = payload_id.clone();
                        let p_del = payload_id.clone();
                        let fpath_pin = fpath.clone();

                        div()
                            .w_full()
                            .px(px(16.0))
                            .py(px(11.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .hover(move |s| s.bg(pal.wash))
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg("image", 15.0).text_color(pal.text_muted))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(format!("截图 #{}", idx + 1)))
                                                    .child(div().text_size(px(11.8)).text_color(pal.accent_text).child(format!("{w} x {h} px")))
                                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(ts)),
                                            )
                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).truncate().child(fpath)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        std_button(SharedString::from(format!("h-pin-{idx}")), "贴图", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("pin"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if fpath_pin != "内存暂存截图" && !fpath_pin.is_empty() {
                                                    this.invoke_host_action(
                                                        "capture.pinImageFile",
                                                        json!({ "filePath": fpath_pin }),
                                                        "已将历史截图贴到屏幕".into(),
                                                        cx,
                                                    );
                                                } else {
                                                    this.invoke_host_action(
                                                        "history.open",
                                                        p_pin.clone(),
                                                        "已在屏幕上重新打开历史截图".into(),
                                                        cx,
                                                    );
                                                }
                                            })),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("h-cp-{idx}")), "复制", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "capture.copyHistoryItem",
                                                    p_copy.clone(),
                                                    "已将历史截图复制到剪贴板".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("h-sv-{idx}")), "另存", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "capture.saveHistoryItemAs",
                                                    p_save.clone(),
                                                    "已打开另存为对话框".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("h-del-{idx}")),
                                            "删除此条记录",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "history.remove",
                                                p_del.clone(),
                                                "已删除该条截图历史",
                                                "history",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                    }))
                    .into_any_element()
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 文本识别与翻译工作台 (ocr) — 三通道中性分段 + 3 离线 AI 模型单卡扁平清单
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_ocr_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "translate" => {
                let provider = self
                    .domains
                    .get("translate")
                    .and_then(|v| v.get("provider"))
                    .and_then(Value::as_str)
                    .unwrap_or("free")
                    .to_string();
                let providers: &[(&str, &str)] = &[
                    ("free", "免费多通道（Edge / Google）"),
                    ("openai", "OpenAI 兼容 API"),
                    ("deepl", "DeepL 专业 API"),
                ];
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("三通道翻译引擎路由与连通性测试"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("免费免配置开箱即用，也可无缝切换至自建 OpenAI 兼容或 DeepL 接口")),
                            )
                            .child(
                                std_button("tr-test-conn", "测试翻译连接", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("zap"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "translate.testConnection",
                                            json!({}),
                                            "翻译引擎连通性测试通过，响应正常".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        segmented_track(pal)
                            .w_full()
                            .children(providers.iter().map(|(pid, lbl)| {
                                let active = provider.eq_ignore_ascii_case(pid);
                                let next_p = (*pid).to_string();
                                segmented_item(
                                    SharedString::from(format!("tr-prov-{pid}")),
                                    *lbl,
                                    active,
                                    26.0,
                                    pal,
                                )
                                .flex_1()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let dom = this.domains.entry("translate".to_string()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "provider", json!(next_p));
                                    this.invoke_host_action_and_refresh(
                                        "translate.updateSettings",
                                        json!({ "provider": next_p }),
                                        format!("已切换翻译通道为：{lbl}"),
                                        "ocr",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .into_any_element()
            }
            "models" => {
                let ms = self.ocr_status.get("modelStatus").unwrap_or(&self.ocr_status);
                let mobile_ok = ms.get("installed").and_then(Value::as_bool).unwrap_or(false);
                let server_ok = ms.get("serverInstalled").and_then(Value::as_bool).unwrap_or(false);
                let dl_mobile = ms.get("downloading").and_then(Value::as_bool).unwrap_or(false);
                let dl_server = ms.get("downloadingServer").and_then(Value::as_bool).unwrap_or(false);
                let dl_pct = ms.get("progressPercent").and_then(Value::as_i64).unwrap_or(0);
                let inpaint_ok = self.inpaint_status.get("installed").and_then(Value::as_bool).unwrap_or(false);
                let dl_inpaint = self.inpaint_status.get("downloading").and_then(Value::as_bool).unwrap_or(false);

                v_flex()
                    .gap(px(8.0))
                    .child(section_heading("离线 AI 模型仓库（全本地推理，零数据上传）", pal))
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            .child(self.render_ai_model_row(
                                "model-mobile",
                                "DeepOCR PP-OCRv6 轻量极速模型 (Mobile)",
                                "体积约 16 MB · 毫秒级中英混排、代码与屏幕小字高精度识别",
                                mobile_ok,
                                dl_mobile,
                                dl_pct,
                                "ocr.downloadModel",
                                json!({ "tier": "mobile" }),
                                "ocr.cancelModelDownload",
                                None,
                                true,
                                pal,
                                cx,
                            ))
                            .child(self.render_ai_model_row(
                                "model-server",
                                "DeepOCR Server 服务端高精度模型",
                                "体积约 85 MB · 复杂排版、密集表格与低清晰度文档识别率更高",
                                server_ok,
                                dl_server,
                                dl_pct,
                                "ocr.downloadModel",
                                json!({ "tier": "server" }),
                                "ocr.cancelModelDownload",
                                Some("ocr.deleteServerModel"),
                                false,
                                pal,
                                cx,
                            ))
                            .child(self.render_ai_model_row(
                                "model-inpaint",
                                "AI 橡皮擦局部修补模型 (LaMa Inpaint)",
                                "截图与贴图标注中一键无痕抹除敏感文字、水印与杂物",
                                inpaint_ok,
                                dl_inpaint,
                                self.inpaint_status.get("progressPercent").and_then(Value::as_i64).unwrap_or(0),
                                "capture.downloadInpaintModel",
                                json!({}),
                                "capture.cancelInpaintModelDownload",
                                Some("capture.deleteInpaintModel"),
                                false,
                                pal,
                                cx,
                            )),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_ai_model_row(
        &self,
        id: &'static str,
        title: &'static str,
        desc: &'static str,
        installed: bool,
        downloading: bool,
        progress_pct: i64,
        dl_rpc: &'static str,
        dl_payload: Value,
        cancel_rpc: &'static str,
        delete_rpc: Option<&'static str>,
        is_first: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .px(px(16.0))
            .py(px(12.0))
            .when(!is_first, |r| r.border_t_1().border_color(pal.divider))
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(220.0))
                    .gap(px(2.5))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().text_size(px(13.2)).font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(if downloading {
                                pulsing_status_pill(SharedString::from(format!("dl-{id}")), pal.accent, format!("下载中 {progress_pct}%"), pal)
                            } else if installed {
                                status_pill(pal.success, "已就绪", pal)
                            } else {
                                status_pill(pal.text_muted, "未下载", pal)
                            }),
                    )
                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc)),
            )
            .child(
                h_flex()
                    .gap(px(6.0))
                    .when(downloading, |r| {
                        r.child(
                            std_button(SharedString::from(format!("cancel-{id}")), "取消下载", BTN_H_COMPACT)
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action_and_refresh(
                                        cancel_rpc,
                                        json!({}),
                                        "已取消模型下载",
                                        "ocr",
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(!downloading && !installed, |r| {
                        r.child(
                            std_button(SharedString::from(format!("dl-btn-{id}")), "下载模型", BTN_H_COMPACT)
                                .outline()
                                .icon(t3k_btn_icon("download"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action_and_refresh(
                                        dl_rpc,
                                        dl_payload.clone(),
                                        format!("已启动「{title}」后台下载"),
                                        "ocr",
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(installed && delete_rpc.is_some(), |r| {
                        let del_m = delete_rpc.unwrap();
                        r.child(
                            std_button(SharedString::from(format!("del-btn-{id}")), "卸载", BTN_H_COMPACT)
                                .outline()
                                .icon(t3k_btn_icon("trash-2"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action_and_refresh(
                                        del_m,
                                        json!({}),
                                        format!("已卸载离线模型：{title}"),
                                        "ocr",
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 历史剪贴板工作台 (clipboard)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_clipboard_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total = self.clipboard_stats.get("totalCount").or_else(|| self.clipboard_stats.get("total")).and_then(Value::as_u64).unwrap_or(0);
        let pinned = self.clipboard_stats.get("pinnedCount").or_else(|| self.clipboard_stats.get("pinned")).and_then(Value::as_u64).unwrap_or(0);
        let images = self.clipboard_stats.get("imageCount").or_else(|| self.clipboard_stats.get("images")).and_then(Value::as_u64).unwrap_or(0);
        let db_bytes = self.clipboard_stats.get("dbSizeBytes").or_else(|| self.clipboard_stats.get("storageBytes")).and_then(Value::as_u64).unwrap_or(0);

        v_flex()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("已存历史条目", format!("{total} 条"), None, true, pal))
                    .child(metric_tile("已置顶条目", format!("{pinned} 条"), None, false, pal))
                    .child(metric_tile("已捕获图片", format!("{images} 张"), None, false, pal))
                    .child(metric_tile("本地数据库体积", format_bytes_human(db_bytes), None, false, pal)),
            )
            .child(
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        std_button("clip-open-now", "立即呼出历史剪贴板", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("clipboard-list"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.showWindow",
                                    json!({}),
                                    "已呼出历史剪贴板窗口".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-cap-pos", "捕获当前固定位置", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("pin"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.captureFixedPlacement",
                                    json!({}),
                                    "已将当前剪贴板窗口位置记录为固定锚点".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-rst-pos", "重置弹出位置", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.resetPlacement",
                                    json!({}),
                                    "已重置剪贴板多屏位置锚点".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-open-dir", "打开数据目录", BTN_H_STANDARD)
                            .ghost()
                            .icon(t3k_btn_icon("folder-open"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.openDataDir",
                                    json!({}),
                                    "已打开剪贴板数据库存储目录".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-clear-hist", "清空非置顶历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "clipboard.clearHistory",
                                    json!({ "keepPinned": true }),
                                    "已清空所有未置顶的剪贴板历史记录",
                                    "clipboard",
                                    cx,
                                );
                            })),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 鼠标手势工作台 (gesture) — 暂停/恢复 + Profile 规则 + 17 触发器 + 作用域
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_gesture_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.active_sub_tab != "rules" && !self.active_sub_tab.is_empty() {
            return div().into_any_element();
        }
        let paused = self
            .domains
            .get("gesture")
            .and_then(|v| v.get("paused"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let active_profile = self.gesture_profiles.get(self.selected_gesture_profile_idx).or_else(|| self.gesture_profiles.first());
        let mappings = active_profile
            .and_then(|p| p.get("mappings"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // 引擎运行与暂停状态卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("鼠标手势实时引擎状态"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(if paused {
                                        "当前已临时暂停手势识别，右键恢复原生拖拽"
                                    } else {
                                        "实时监听手势轨迹，支持分应用独立 Profile 与作用域排除"
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(if paused {
                                        status_pill(pal.warning, "已临时暂停", pal)
                                    } else {
                                        pulsing_status_pill("gst-live-dot", pal.success, "监听运行中", pal)
                                    })
                                    .child(
                                        std_button(
                                            "gst-toggle-pause",
                                            if paused { "恢复手势识别" } else { "临时暂停手势" },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon(if paused { "play" } else { "pause" }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.togglePause",
                                                json!({}),
                                                "已切换鼠标手势引擎运行状态",
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    ),
            )
            // 分应用 Profile 与手势规则映射卡（中性灰白分段器切换 Profile）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("手势 Profile 与规则映射 ({} 条)", mappings.len())))
                            .when(!self.gesture_profiles.is_empty(), |r| {
                                r.child(
                                    segmented_track(pal).children(self.gesture_profiles.iter().enumerate().map(|(i, p)| {
                                        let pname = p.get("name").and_then(Value::as_str).unwrap_or("默认配置").to_string();
                                        let active = i == self.selected_gesture_profile_idx;
                                        segmented_item(
                                            SharedString::from(format!("gst-prof-{i}")),
                                            pname,
                                            active,
                                            24.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_gesture_profile_idx = i;
                                            cx.notify();
                                        }))
                                    })),
                                )
                            }),
                    )
                    .child(if mappings.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("当前 Profile 暂无手势映射规则（连接主程序后自动同步全部内置手势轨迹与动作）").into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(mappings.into_iter().take(16).enumerate().map(|(idx, m)| {
                                let track = m.get("gesture").or_else(|| m.get("track")).and_then(Value::as_str).unwrap_or("—").to_string();
                                let action = m.get("actionName").or_else(|| m.get("label")).or_else(|| m.get("action")).and_then(Value::as_str).unwrap_or("自定义动作").to_string();
                                h_flex()
                                    .h(px(34.0))
                                    .px(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .justify_between()
                                    .items_center()
                                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(action))
                                    .child(kbd_cap(track, pal))
                            }))
                            .into_any_element()
                    }),
            )
            // 17 个鼠标触发器扁平开关列表（零盒中套盒）
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(12.0))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("17 项鼠标触发器快速总控"),
                    )
                    .children(GESTURE_TRIGGER_SPECS.iter().enumerate().map(|(i, (tid, lbl))| {
                        let enabled = self
                            .domains
                            .get("gesture")
                            .and_then(|v| v.pointer(&format!("/triggers/{tid}")))
                            .and_then(Value::as_bool)
                            .unwrap_or(i == 0);
                        let trig_id = *tid;
                        h_flex()
                            .h(px(36.0))
                            .px(px(16.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .hover(move |s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).child(*lbl))
                            .child(
                                Switch::new(SharedString::from(format!("gst-trig-{i}")))
                                    .checked(enabled)
                                    .on_change(cx.listener(move |this, next_en, _, cx| {
                                        let dom = this.domains.entry("gesture".to_string()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, &format!("triggers.{trig_id}"), json!(*next_en));
                                        this.invoke_host_action(
                                            "gesture.setTriggerState",
                                            json!({ "trigger": trig_id, "enabled": *next_en }),
                                            format!("已更新触发器：{lbl}"),
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                    })),
            )
            // 分应用作用域规则摘要
            .when(!self.gesture_scope_rules.is_empty(), |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(8.0))
                        .child(div().text_size(px(13.8)).font_weight(FontWeight::SEMIBOLD).child(format!("分应用作用域规则 ({})", self.gesture_scope_rules.len())))
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .children(self.gesture_scope_rules.iter().take(12).map(|r| {
                                    let app = r.get("processName").or_else(|| r.get("app")).and_then(Value::as_str).unwrap_or("应用");
                                    let mode = r.get("mode").and_then(Value::as_str).unwrap_or("exclude");
                                    div()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(px(11.8))
                                        .text_color(pal.text_secondary)
                                        .child(format!("{app} ({mode})"))
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 屏幕触发角工作台 (hotcorner) — 中性 16:9 仿真桌面四角舞台 + 真实写入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_hotcorner_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let corner_val = |key: &str| -> String {
            let Some(c) = self.domains.get("hotcorner").and_then(|v| v.pointer(&format!("/corners/{key}"))) else {
                return String::new();
            };
            if let Some(s) = c.as_str() {
                return s.to_string();
            }
            if let Some(obj) = c.as_object() {
                let at = obj.get("actionType").and_then(Value::as_str).unwrap_or("");
                if at == "keystroke" {
                    return obj.get("keyStroke").and_then(Value::as_str).unwrap_or("").to_string();
                }
                if let Some(cmd) = obj.get("command").and_then(Value::as_str) {
                    return cmd.to_string();
                }
            }
            String::new()
        };

        let label_for = |raw: &str| -> String {
            if raw.trim().is_empty() {
                return "未配置".into();
            }
            HOTCORNER_PRESETS
                .iter()
                .find(|(id, _)| *id == raw)
                .map(|(_, zh)| (*zh).to_string())
                .unwrap_or_else(|| raw.to_string())
        };

        let render_corner_pill = |cid: &'static str, title: &'static str, cx: &mut Context<Self>| {
            let active = self.selected_hotcorner == cid;
            let cur_lbl = label_for(&corner_val(cid));
            v_flex()
                .id(SharedString::from(format!("hc-stage-{cid}")))
                .px(px(12.0))
                .py(px(8.0))
                .min_w(px(140.0))
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .bg(pal.surface_bg)
                .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                .when(!active, |el| {
                    el.border_1()
                        .border_color(pal.border_subtle)
                        .hover(move |s| s.border_color(pal.border_strong))
                })
                .gap(px(1.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_hotcorner = cid;
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { pal.accent_text } else { pal.text_muted })
                                .child(title),
                        )
                        .when(active, |r| {
                            r.child(div().size(px(6.0)).rounded(px(99.0)).bg(pal.accent))
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(cur_lbl),
                )
        };

        let sel_corner = self.selected_hotcorner;
        let sel_title = match sel_corner {
            "topLeft" => "左上角",
            "topRight" => "右上角",
            "bottomLeft" => "左下角",
            _ => "右下角",
        };
        let sel_current = corner_val(sel_corner);

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("桌面四角可视化配置"))
                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("点击下方显示器任意角落，即可绑定内置功能或自定义系统组合键")),
            )
            .child(
                v_flex()
                    .items_center()
                    .child(
                        div()
                            .p(px(7.0))
                            .rounded(px(10.0))
                            .bg(if pal.dark { rgb(0x0B0B0D) } else { rgb(0x27272A) })
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 1.0, 0.10))
                            .child(
                                v_flex()
                                    .w(px(500.0))
                                    .max_w_full()
                                    .h(px(196.0))
                                    .p(px(14.0))
                                    .justify_between()
                                    .rounded(px(6.0))
                                    .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .child(render_corner_pill("topLeft", "左上角", cx))
                                            .child(render_corner_pill("topRight", "右上角", cx)),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .child(render_corner_pill("bottomLeft", "左下角", cx))
                                            .child(render_corner_pill("bottomRight", "右下角", cx)),
                                    ),
                            ),
                    ),
            )
            // 选中角落的动作选择网格（扁平细线分隔 + selectable_chip 零蓝块）
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(format!("正在配置：{sel_title}")))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(HOTCORNER_PRESETS.iter().enumerate().map(|(i, (val, lbl))| {
                                let active = sel_current == *val;
                                let next_val = *val;
                                selectable_chip(
                                    SharedString::from(format!("hc-act-{sel_corner}-{i}")),
                                    *lbl,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let dom = this.domains.entry("hotcorner".to_string()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, &format!("corners.{sel_corner}"), json!(next_val));
                                    this.invoke_host_action_and_refresh(
                                        "hotcorner.updateSettings",
                                        json!({ "corners": { sel_corner: next_val } }),
                                        format!("已将{sel_title}动作设为：{lbl}"),
                                        "hotcorner",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.hotcorner_keystroke_input).cleanable(true)))
                            .child(
                                std_button("hc-apply-ks", "绑定自定义组合键", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("keyboard"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ks = this.hotcorner_keystroke_input.read(cx).value().trim().to_string();
                                        if ks.is_empty() {
                                            return;
                                        }
                                        let obj = json!({
                                            "actionType": "keystroke",
                                            "commandIndex": -1,
                                            "keyStroke": ks,
                                        });
                                        this.invoke_host_action_and_refresh(
                                            "hotcorner.updateSettings",
                                            json!({ "corners": { sel_corner: obj } }),
                                            format!("已为{sel_title}绑定快捷键 {ks}"),
                                            "hotcorner",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 8. 快捷短语工作台 (text_expander) — CRUD + 15 动态宏一键插入 + 导入导出
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_text_expander_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.te_filter.trim().to_ascii_lowercase();
        let filtered: Vec<&Value> = self
            .te_rules
            .iter()
            .filter(|r| {
                if q.is_empty() {
                    return true;
                }
                let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("");
                let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("");
                let lbl = r.get("label").and_then(Value::as_str).unwrap_or("");
                trig.to_ascii_lowercase().contains(&q)
                    || rep.to_ascii_lowercase().contains(&q)
                    || lbl.to_ascii_lowercase().contains(&q)
            })
            .collect();

        v_flex()
            .gap(px(16.0))
            // 顶部工具栏
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(div().flex_1().min_w(px(200.0)).child(Input::new(&self.te_search_input).cleanable(true)))
                    .child(
                        std_button(
                            "te-toggle-form",
                            if self.te_form_open { "收起编辑表单" } else { "新建快捷短语" },
                            BTN_H_STANDARD,
                        )
                        .when(!self.te_form_open, |b| b.primary())
                        .when(self.te_form_open, |b| b.outline())
                        .icon(t3k_btn_icon("plus"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.te_form_open = !this.te_form_open;
                            if this.te_form_open {
                                this.te_editing_id = None;
                                this.te_trigger_input.update(cx, |s, cx| s.set_value("", window, cx));
                                this.te_replacement_input.update(cx, |s, cx| s.set_value("", window, cx));
                                this.te_label_input.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button("te-export", "导出短语集", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("download"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "textExpander.exportRules",
                                    json!({}),
                                    "已导出当前短语规则集".into(),
                                    cx,
                                );
                            })),
                    ),
            )
            // 内嵌新建/编辑短语表单 + 15 动态宏一键插入速查条
            .when(self.te_form_open, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(18.0))
                        .gap(px(12.0))
                        .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child(if self.te_editing_id.is_some() {
                            "编辑快捷短语规则"
                        } else {
                            "创建新的快捷短语规则"
                        }))
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row())
                                .gap(px(10.0))
                                .child(div().flex_1().child(Input::new(&self.te_trigger_input).cleanable(true)))
                                .child(div().flex_1().child(Input::new(&self.te_label_input).cleanable(true))),
                        )
                        .child(Input::new(&self.te_replacement_input).cleanable(true))
                        .child(
                            v_flex()
                                .gap(px(6.0))
                                .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("15 枚动态宏模板（点击一键插入到展开正文）："))
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .children(TEXT_EXPANDER_MACROS.iter().enumerate().map(|(i, (tok, hint))| {
                                            let token_s = *tok;
                                            std_button(
                                                SharedString::from(format!("te-mac-{i}")),
                                                format!("{tok} {hint}"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let cur = this.te_replacement_input.read(cx).value().to_string();
                                                let next = format!("{cur}{token_s}");
                                                this.te_replacement_input.update(cx, |s, cx| s.set_value(next, window, cx));
                                                cx.notify();
                                            }))
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("te-save-rule", "保存短语", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let trig = this.te_trigger_input.read(cx).value().trim().to_string();
                                            let rep = this.te_replacement_input.read(cx).value().to_string();
                                            let lbl = this.te_label_input.read(cx).value().trim().to_string();
                                            if trig.is_empty() || rep.is_empty() {
                                                this.toast_text = Some(("请填写触发缩写与展开内容".into(), true));
                                                cx.notify();
                                                return;
                                            }
                                            let mut payload = json!({
                                                "trigger": trig,
                                                "replacement": rep,
                                                "label": lbl,
                                                "enabled": true,
                                                "mode": 0,
                                            });
                                            if let Some(eid) = this.te_editing_id.take() {
                                                if let Some(o) = payload.as_object_mut() {
                                                    o.insert("id".into(), json!(eid));
                                                }
                                            }
                                            this.te_form_open = false;
                                            this.te_trigger_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.te_replacement_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.te_label_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "textExpander.upsertRule",
                                                payload,
                                                "已保存快捷短语规则",
                                                "text_expander",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 短语规则列表
            .child(section_heading(format!("我的快捷短语 ({})", filtered.len()), pal))
            .child(
                elevated_card(pal).overflow_hidden().child(if filtered.is_empty() {
                    div()
                        .p(px(20.0))
                        .text_size(px(12.5))
                        .text_color(pal.text_muted)
                        .child("暂无匹配的快捷短语；点击「新建快捷短语」可自由创建，如输入 ;date 自动展开今日日期")
                        .into_any_element()
                } else {
                    v_flex()
                        .children(filtered.into_iter().enumerate().map(|(idx, r)| {
                            let id = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                            let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("").to_string();
                            let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("").to_string();
                            let lbl = r.get("label").and_then(Value::as_str).unwrap_or("").to_string();
                            let enabled = r.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                            let hits = r.get("hitCount").and_then(Value::as_u64).unwrap_or(0);
                            let id_t = id.clone();
                            let id_e = id.clone();
                            let id_d = id.clone();
                            let trig_e = trig.clone();
                            let rep_e = rep.clone();
                            let lbl_e = lbl.clone();

                            h_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(10.0))
                                .when(idx > 0, |row| row.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(220.0))
                                        .gap(px(2.5))
                                        .child(
                                            h_flex()
                                                .gap(px(7.0))
                                                .items_center()
                                                .child(kbd_cap(trig, pal))
                                                .when(!lbl.is_empty(), |r| {
                                                    r.child(div().text_size(px(12.8)).font_weight(FontWeight::SEMIBOLD).child(lbl))
                                                })
                                                .child(div().text_size(px(11.5)).text_color(pal.text_muted).child(format!("命中 {hits} 次"))),
                                        )
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(rep)),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            Switch::new(SharedString::from(format!("te-sw-{idx}")))
                                                .checked(enabled)
                                                .on_change(cx.listener(move |this, next_en, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "textExpander.toggleRule",
                                                        json!({ "id": id_t, "enabled": *next_en }),
                                                        if *next_en { "已启用短语规则" } else { "已暂停短语规则" },
                                                        "text_expander",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            icon_button(SharedString::from(format!("te-ed-{idx}")), "pencil", "编辑短语", BTN_H_COMPACT)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.te_editing_id = Some(id_e.clone());
                                                    this.te_form_open = true;
                                                    this.te_trigger_input.update(cx, |s, cx| s.set_value(trig_e.clone(), window, cx));
                                                    this.te_replacement_input.update(cx, |s, cx| s.set_value(rep_e.clone(), window, cx));
                                                    this.te_label_input.update(cx, |s, cx| s.set_value(lbl_e.clone(), window, cx));
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("te-dl-{idx}")),
                                                "删除短语",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "textExpander.deleteRule",
                                                    json!({ "id": id_d }),
                                                    "已删除快捷短语规则",
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                        .into_any_element()
                }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 9. 窗口管理工作台 (window_manager) — 16:9 SnapZones 舞台 + Workspaces + 实时遥测
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_window_manager_stage(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let layouts: Vec<SnapLayoutModel> = self
            .domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
            .map(|arr| {
                arr.iter()
                    .map(|l| SnapLayoutModel {
                        id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                        name: l.get("name").and_then(Value::as_str).unwrap_or("未命名布局").into(),
                        kind: l.get("type").and_then(Value::as_str).unwrap_or("grid").into(),
                        zones: resolve_snap_layout_zones(l),
                    })
                    .filter(|l| !l.zones.is_empty())
                    .collect()
            })
            .filter(|v: &Vec<SnapLayoutModel>| !v.is_empty())
            .unwrap_or_else(default_demo_snap_layouts);

        let active_layout = layouts
            .iter()
            .find(|l| l.id == self.selected_snap_layout_id)
            .or_else(|| layouts.first())
            .cloned();

        let saved_workspaces: Vec<Value> = self
            .domains
            .get("window_manager")
            .and_then(|v| v.pointer("/settings/workspaces/items").or_else(|| v.pointer("/settings/workspaces/list")))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // 1. WindowKit 独立进程状态卡 + 4 枚扁平遥测 KPI（彻底去除盒中套盒）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("WindowKit 独立纯 Rust 窗口引擎"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("进程物理隔离，关闭时 0 MB 内存与零钩子驻留")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(if self.wm_running {
                                        pulsing_status_pill("wm-live-dot", pal.success, "子进程在线", pal)
                                    } else if self.wm_enabled {
                                        status_pill(pal.accent, "按需待机", pal)
                                    } else {
                                        status_pill(pal.text_muted, "已停用 (0 MB)", pal)
                                    })
                                    .child(
                                        Switch::new("wm-master-toggle")
                                            .checked(self.wm_enabled)
                                            .on_change(cx.listener(|this, checked, _, cx| {
                                                this.wm_enabled = *checked;
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "enabled": *checked }),
                                                    if *checked { "已启用 WindowKit 窗口引擎" } else { "已停用 WindowKit 窗口引擎" },
                                                    "window_manager",
                                                    cx,
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("进程 PID", if self.wm_pid > 0 { self.wm_pid.to_string() } else { "按需拉起".into() }, None, false, pal))
                    .child(metric_tile("物理工作集", format!("{:.1} MB", self.wm_ram_mb), None, false, pal))
                    .child(metric_tile("可用分屏模板", format!("{} 套", layouts.len()), None, true, pal))
                    .child(metric_tile("当前分区数", format!("{} 区", active_layout.as_ref().map(|l| l.zones.len()).unwrap_or(0)), None, false, pal)),
            )
            // 2. SnapZones 低饱和中性拓扑预览舞台（点击模板真实持久化 activeLayoutId）
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                let stage_w = if is_narrow { 420.0f32 } else { 520.0f32 };
                let stage_h = if is_narrow { 188.0f32 } else { 224.0f32 };
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(14.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!(
                                            "实时分屏拓扑：{}",
                                            active_layout.as_ref().map(|l| l.name.as_str()).unwrap_or("三列主屏")
                                        )))
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("点击下方布局模板即时保存生效，支持拉起全屏 1:1 交互式画布编辑器")),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .child(
                                            std_button("preview-snap-zones", "预览叠层", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("eye"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("show_zones_preview") }),
                                                        "已在当前屏幕触发 SnapZones 分屏叠层预览",
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            std_button("open-snap-editor", "启动 1:1 全屏编辑器", BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("layout-grid"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("open_layout_editor") }),
                                                        "已拉起 WindowKit 1:1 全屏桌面分屏编辑器",
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .items_center()
                                .child(
                                    div()
                                        .p(px(7.0))
                                        .rounded(px(10.0))
                                        .bg(if pal.dark { rgb(0x0B0B0D) } else { rgb(0x27272A) })
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.10))
                                        .child(
                                            div()
                                                .relative()
                                                .w(px(stage_w))
                                                .h(px(stage_h))
                                                .rounded(px(6.0))
                                                .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                                                .overflow_hidden()
                                                .when_some(active_layout.clone(), |stage, lay| {
                                                    stage.children(lay.zones.into_iter().map(|z| {
                                                        let gap = 5.0f32;
                                                        let x = z.x_pct * stage_w + gap;
                                                        let y = z.y_pct * stage_h + gap;
                                                        let w = (z.w_pct * stage_w - gap * 2.0).max(28.0);
                                                        let h = (z.h_pct * stage_h - gap * 2.0).max(28.0);
                                                        let fill_col = if pal.dark {
                                                            hsla(0.0, 0.0, 1.0, 0.055)
                                                        } else {
                                                            hex_alpha(0x1B1B1B, 0x0A)
                                                        };
                                                        div()
                                                            .absolute()
                                                            .left(px(x))
                                                            .top(px(y))
                                                            .w(px(w))
                                                            .h(px(h))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(fill_col)
                                                            .border_1()
                                                            .border_color(pal.border_strong)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                div()
                                                                    .px(px(8.0))
                                                                    .py(px(2.5))
                                                                    .rounded(px(R_CHIP))
                                                                    .bg(pal.surface_bg)
                                                                    .border_1()
                                                                    .border_color(pal.border_subtle)
                                                                    .text_size(px(11.8))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .child(format!("分区 #{}", z.index)),
                                                            )
                                                    }))
                                                }),
                                        ),
                                )
                                .child(div().w(px(48.0)).h(px(8.0)).bg(if pal.dark { rgb(0x27272A) } else { rgb(0x52525B) }))
                                .child(div().w(px(100.0)).h(px(4.0)).rounded(px(99.0)).bg(if pal.dark { rgb(0x3F3F46) } else { rgb(0x71717A) })),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .children(layouts.into_iter().map(|lay| {
                                    let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                    let lid = lay.id.clone();
                                    let lname = lay.name.clone();
                                    selectable_chip(
                                        SharedString::from(format!("snap-lay-{}", lay.id)),
                                        format!("{} · {}区", lay.name, lay.zones.len()),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_snap_layout_id = lid.clone();
                                        let dom = this.domains.entry("window_manager".to_string()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(lid));
                                        this.invoke_host_action_and_refresh(
                                            "windowManager.updateSettings",
                                            json!({ "settings": { "snapZones": { "activeLayoutId": lid } } }),
                                            format!("已应用分屏布局模板：{lname}"),
                                            "window_manager",
                                            cx,
                                        );
                                        cx.notify();
                                    }))
                                })),
                        ),
                )
            })
            // 3. Workspaces 快照捕获与已保存列表（扁平无嵌套行）
            .when(self.active_sub_tab == "workspaces", |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速捕获当前桌面为工作区快照"))
                                .child(
                                    std_button("open-ws-hub", "打开工作区中枢", BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("app-window"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "windowManager.execAction",
                                                json!({ "action": canonical_wm_action("open_workspace_hub") }),
                                                "已打开工作区快速中枢".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .child(div().flex_1().child(Input::new(&self.workspace_name_input).cleanable(true)))
                                .child(
                                    std_button("ws-capture-btn", "立即快照捕获", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let name = this.workspace_name_input.read(cx).value().trim().to_string();
                                            let final_name = if name.is_empty() { "新工作区".to_string() } else { name };
                                            this.workspace_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "windowManager.captureWorkspace",
                                                json!({ "name": final_name.clone() }),
                                                format!("已捕获工作区快照「{final_name}」"),
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .when(!saved_workspaces.is_empty(), |card| {
                            card.child(
                                v_flex()
                                    .child(flat_divider(pal))
                                    .children(saved_workspaces.into_iter().enumerate().map(|(i, ws)| {
                                        let wsid = ws.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                        let name = ws.get("name").and_then(Value::as_str).unwrap_or("未命名工作区").to_string();
                                        let app_cnt = ws.get("apps").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                                        let wsid_run = wsid.clone();
                                        let name_run = name.clone();
                                        h_flex()
                                            .px(px(6.0))
                                            .py(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                            .hover(move |s| s.bg(pal.wash))
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                v_flex()
                                                    .gap(px(1.5))
                                                    .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(name))
                                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(format!("包含 {app_cnt} 个应用窗口"))),
                                            )
                                            .child(
                                                std_button(SharedString::from(format!("ws-launch-{i}")), "一键启动", BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("play"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action(
                                                            "windowManager.execAction",
                                                            json!({ "action": "launch_workspace", "workspaceId": wsid_run }),
                                                            format!("正在启动工作区「{name_run}」..."),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    })),
                            )
                        }),
                )
            })
            // 4. Quick Switch 体验按钮
            .when(self.active_sub_tab == "quick_switch", |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速体验 Quick Switch 原生切窗"))
                                .child(
                                    std_button("qs-try-now", "立即呼出 Quick Switch", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("layers"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "windowManager.execAction",
                                                json!({ "action": canonical_wm_action("open_quick_switch") }),
                                                "已呼出 Quick Switch 窗口速切面板".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 10. 键盘映射工作台 (keyboard_remapper) — 3 方向键预设 + 规则列表 + 排除应用
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_keyboard_remapper_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let presets: &[(&str, &str, &str)] = &[
            ("arrows_ijkl", "经典 IJKL 方向层", "CapsLock + I/J/K/L 上左下右，贴合右手自然落位"),
            ("arrows_vim", "Vim HJKL 方向层", "CapsLock + H/J/K/L 左下上右，专业编辑器肌肉记忆"),
            ("arrows_esdf", "人体工学 ESDF 方向层", "CapsLock + E/S/D/F 左手单手操控方向，兼容游戏手型"),
        ];

        let caps_rules = self
            .domains
            .get("keyboard_remapper")
            .and_then(|v| v.pointer("/capsLayer/rules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let excluded_apps: Vec<String> = self
            .domains
            .get("keyboard_remapper")
            .and_then(|v| v.get("excludedApps"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // 3 套一键方向键方案预设（扁平单卡 1px 细线分隔，零盒中套盒）
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(12.0))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("CapsLock 超键方向层一键预设"),
                    )
                    .children(presets.iter().map(|(pid, title, desc)| {
                        let preset_id = *pid;
                        h_flex()
                            .px(px(16.0))
                            .py(px(11.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .hover(move |s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(1.5))
                                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(*title))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(*desc)),
                            )
                            .child(
                                std_button(SharedString::from(format!("rm-pre-{pid}")), "套用此预设", BTN_H_COMPACT)
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "keyboardRemapper.applyPreset",
                                            json!({ "preset": preset_id }),
                                            format!("已套用「{title}」方向键映射方案"),
                                            "keyboard_remapper",
                                            cx,
                                        );
                                    })),
                            )
                    })),
            )
            // 现有改键规则清单与新增表单（动作类型使用中性灰白分段器，列表扁平无套盒）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("CapsLock 超键规则明细 ({} 条)", caps_rules.len())))
                            .child(
                                std_button(
                                    "rm-toggle-add",
                                    if self.rm_new_rule_open { "收起表单" } else { "新增改键规则" },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("plus"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.rm_new_rule_open = !this.rm_new_rule_open;
                                    cx.notify();
                                })),
                            ),
                    )
                    .when(self.rm_new_rule_open, |col| {
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .gap(px(10.0))
                                .child(
                                    segmented_track(pal).children(
                                        [("key", "单键输出"), ("combo", "组合键"), ("program", "启动程序")]
                                            .into_iter()
                                            .map(|(at, lbl)| {
                                                let active = self.rm_new_action_type == at;
                                                segmented_item(
                                                    SharedString::from(format!("rm-at-{at}")),
                                                    lbl,
                                                    active,
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.rm_new_action_type = at;
                                                    cx.notify();
                                                }))
                                            }),
                                    ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row().items_center())
                                        .gap(px(8.0))
                                        .child(div().flex_1().child(Input::new(&self.rm_from_key_input).cleanable(true)))
                                        .child(div().flex_1().child(Input::new(&self.rm_to_val_input).cleanable(true)))
                                        .child(
                                            std_button("rm-save-new", "添加", BTN_H_STANDARD)
                                                .primary()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let from_k = this.rm_from_key_input.read(cx).value().trim().to_string();
                                                    let to_v = this.rm_to_val_input.read(cx).value().trim().to_string();
                                                    if from_k.is_empty() || to_v.is_empty() {
                                                        return;
                                                    }
                                                    let mut rules = this
                                                        .domains
                                                        .get("keyboard_remapper")
                                                        .and_then(|v| v.pointer("/capsLayer/rules"))
                                                        .and_then(Value::as_array)
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    rules.push(json!({
                                                        "id": format!("custom_{}", rules.len() + 1),
                                                        "triggerKey": from_k,
                                                        "actionType": this.rm_new_action_type,
                                                        "value": to_v,
                                                        "label": format!("{from_k} -> {to_v}"),
                                                        "enabled": true,
                                                    }));
                                                    this.rm_from_key_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.rm_to_val_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.rm_new_rule_open = false;
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "capsLayer": { "rules": rules } }),
                                                        "已新增键盘映射规则",
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(if caps_rules.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂未读取到改键规则；可点击上方预设快速生成").into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(caps_rules.iter().enumerate().map(|(i, rule)| {
                                let trig = rule.get("triggerKey").or_else(|| rule.get("key")).and_then(Value::as_str).unwrap_or("?");
                                let target = rule.get("value").or_else(|| rule.get("target")).and_then(Value::as_str).unwrap_or("?");
                                let rules_all = caps_rules.clone();
                                h_flex()
                                    .h(px(34.0))
                                    .px(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(kbd_cap(format!("Caps+{trig}"), pal))
                                            .child(lucide_svg("chevron-right", 12.5).text_color(pal.text_muted))
                                            .child(kbd_cap(target, pal)),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("rm-del-{i}")),
                                            "删除规则",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = rules_all.clone();
                                            if i < next.len() {
                                                next.remove(i);
                                            }
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "capsLayer": { "rules": next } }),
                                                "已删除该条映射规则",
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        })),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // 排除应用列表（扁平呈现已排除应用）
            .child({
                let excl_len = excluded_apps.len();
                let has_excl = excl_len > 0;
                let excl_add = excluded_apps.clone();
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("键盘映射排除应用名单 ({excl_len})")))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.rm_excl_input).cleanable(true)))
                            .child(
                                std_button("rm-add-excl", "添加排除", BTN_H_STANDARD)
                                    .outline()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = this.rm_excl_input.read(cx).value().trim().to_string();
                                        if p.is_empty() {
                                            return;
                                        }
                                        let mut next = excl_add.clone();
                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                            next.push(p);
                                        }
                                        this.rm_excl_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "keyboardRemapper.updateSettings",
                                            json!({ "excludedApps": next }),
                                            "已更新键盘映射排除应用名单",
                                            "keyboard_remapper",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(has_excl, |col| {
                        let all_excl = excluded_apps.clone();
                        col.child(
                            v_flex()
                                .child(flat_divider(pal))
                                .children(excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                    let app_rm = app.clone();
                                    let list_now = all_excl.clone();
                                    h_flex()
                                        .h(px(34.0))
                                        .px(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                        .hover(move |s| s.bg(pal.wash))
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(lucide_svg("shield", 13.5).text_color(pal.text_muted))
                                                .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(app)),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("rm-excl-del-{i}")),
                                                "移除排除应用",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_now.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&app_rm));
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    json!({ "excludedApps": next }),
                                                    "已移除排除应用",
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    })
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 11. 全局快速搜索工作台 (search) — 服务监控 + 驱动器 + 排除目录 + CLI/MCP + 语法手册
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_search_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "service" => {
                let running = self.search_service_status.get("running").and_then(Value::as_bool).unwrap_or(false);
                let ws_bytes = self.search_service_status.get("workingSetBytes").and_then(Value::as_u64).unwrap_or(0);
                let mft_drives = self.search_service_status.get("mftDriveCount").and_then(Value::as_u64).unwrap_or(0);
                let run_mode = self.search_service_status.get("serviceRunMode").and_then(Value::as_str).unwrap_or("standby");

                let excluded_dirs: Vec<String> = self
                    .domains
                    .get("search")
                    .and_then(|v| v.get("excludedPaths").or_else(|| v.get("excludeDirs")))
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();

                v_flex()
                    .gap(px(14.0))
                    // 索引服务实时监控卡（严格 DEMAND_START，仅手动点击才唤醒）
                    .child(
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(12.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("全盘 NTFS MFT 索引服务监控"))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("严格按需启动 (DEMAND_START)，未呼出秒搜前零后台内存驻留")),
                                    )
                                    .child(if running {
                                        pulsing_status_pill("srch-svc-dot", pal.success, "索引服务在线", pal)
                                    } else {
                                        status_pill(pal.text_muted, "按需待机（0 MB）", pal)
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("srch-btn-start", "启动服务", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.warmup",
                                                    json!({}),
                                                    "已按需拉起全盘索引服务",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-stop", "停止服务", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("power"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.stopService",
                                                    json!({}),
                                                    "已停止索引服务并释放全部工作集内存",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-rebuild", "重建索引", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.rebuildIndex",
                                                    json!({}),
                                                    "已开始重新构建全盘文件索引",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-trim", "释放内存", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("memory-stick"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.trimMemory",
                                                    json!({}),
                                                    "已收缩索引服务物理工作集内存",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-open", "呼出秒搜", BTN_H_STANDARD)
                                            .ghost()
                                            .icon(t3k_btn_icon("search"))
                                            .on_click(|_, _, _| {
                                                push_host_command(HostUiCommand::ShowSearch { initial_query: None });
                                            }),
                                    ),
                            ),
                    )
                    // 3 枚独立扁平遥测卡
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(metric_tile("服务物理工作集", format_bytes_human(ws_bytes), None, running, pal))
                            .child(metric_tile("MFT 实时监听卷", format!("{mft_drives} 个分区"), None, false, pal))
                            .child(metric_tile("部署运行模式", run_mode.to_string(), None, false, pal)),
                    )
                    // 磁盘驱动器状态扁平列表（零盒中套盒）
                    .when(!self.search_drives.is_empty(), |col| {
                        col.child(
                            elevated_card(pal)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .px(px(16.0))
                                        .py(px(11.0))
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("本机磁盘驱动器 ({})", self.search_drives.len())),
                                )
                                .children(self.search_drives.iter().map(|d| {
                                    let path = d.get("path").and_then(Value::as_str).unwrap_or("C:\\");
                                    let fs = d.get("fileSystem").and_then(Value::as_str).unwrap_or("NTFS");
                                    let label = d.get("volumeLabel").and_then(Value::as_str).unwrap_or("");
                                    let total_b = d.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
                                    h_flex()
                                        .h(px(36.0))
                                        .px(px(16.0))
                                        .border_t_1()
                                        .border_color(pal.divider)
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(lucide_svg("hard-drive", 14.0).text_color(pal.text_muted))
                                                .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).child(if label.is_empty() { path.to_string() } else { format!("{path} ({label})") })),
                                        )
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!("{fs} · {}", format_bytes_human(total_b))))
                                })),
                        )
                    })
                    // 排除目录管理（扁平无套盒）
                    .child({
                        let dirs_len = excluded_dirs.len();
                        let has_dirs = dirs_len > 0;
                        let dirs_add = excluded_dirs.clone();
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(10.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("排除索引目录管理 ({dirs_len})")))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(div().flex_1().child(Input::new(&self.search_excl_input).cleanable(true)))
                                    .child(
                                        std_button("srch-excl-browse", "浏览...", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    return;
                                                }
                                                let q = this.pending_action_results.clone();
                                                call_rpc("settings", "search.browseExcludeDirectory", json!({}), move |v| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_search_browse_excl".to_string(), v));
                                                    }
                                                });
                                                this.schedule_poll_pump(24, 80, cx);
                                            })),
                                    )
                                    .child(
                                        std_button("srch-excl-add", "加入排除", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let p = this.search_excl_input.read(cx).value().trim().to_string();
                                                if p.is_empty() {
                                                    return;
                                                }
                                                let mut next = dirs_add.clone();
                                                if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                    next.push(p);
                                                }
                                                this.search_excl_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({ "excludedPaths": next }),
                                                    "已更新搜索排除目录",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(has_dirs, |col| {
                                let all_dirs = excluded_dirs.clone();
                                col.child(
                                    v_flex()
                                        .child(flat_divider(pal))
                                        .children(excluded_dirs.into_iter().enumerate().map(|(i, dir)| {
                                            let dir_rm = dir.clone();
                                            let list_now = all_dirs.clone();
                                            h_flex()
                                                .h(px(34.0))
                                                .px(px(6.0))
                                                .rounded(px(R_CONTROL))
                                                .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                                .hover(move |s| s.bg(pal.wash))
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(lucide_svg("folder", 14.0).text_color(pal.text_muted))
                                                        .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).truncate().child(dir)),
                                                )
                                                .child(
                                                    flat_trash_button(
                                                        SharedString::from(format!("srch-excl-del-{i}")),
                                                        "移除排除目录",
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = list_now.clone();
                                                        next.retain(|x| !x.eq_ignore_ascii_case(&dir_rm));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "excludedPaths": next }),
                                                            "已移除搜索排除目录",
                                                            "search",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        })),
                                )
                            })
                    })
                    .into_any_element()
            }
            "integration" => {
                let ipc_active = self.search_service_status.pointer("/everythingIpc/active").and_then(Value::as_bool).unwrap_or(false);
                let cli_cmd = self
                    .search_cli_info
                    .get("cliPath")
                    .and_then(Value::as_str)
                    .map(|p| format!("\"{p}\" search \"report\" --limit 20"))
                    .unwrap_or_else(|| "tools3000-cli.exe search \"report\" --limit 20".to_string());
                let mcp_cmd = self
                    .search_cli_info
                    .get("mcpConfig")
                    .and_then(Value::as_str)
                    .unwrap_or(r#"{ "command": "tools3000-cli.exe", "args": ["mcp-server"] }"#)
                    .to_string();
                let cli_copy = cli_cmd.clone();
                let mcp_copy = mcp_cmd.clone();

                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("CLI / MCP AI 工具集成与 Everything IPC 协同"))
                            .child(status_pill(
                                if ipc_active { pal.success } else { pal.text_muted },
                                if ipc_active { "Everything IPC 桥接活跃" } else { "Everything IPC 待机" },
                                pal,
                            )),
                    )
                    .child(
                        h_flex()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(pal.text_secondary).child(cli_cmd))
                            .child(
                                std_button("srch-cp-cli", "复制 CLI", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("copy"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.copyText",
                                            json!({ "text": cli_copy }),
                                            "已复制 CLI 检索示例命令".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(pal.text_secondary).child(mcp_cmd))
                            .child(
                                std_button("srch-cp-mcp", "复制 MCP", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("copy"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.copyText",
                                            json!({ "text": mcp_copy }),
                                            "已复制 MCP AI 接入配置".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            "syntax" => {
                let syntax_rows: &[(&str, &str)] = &[
                    ("ext:pdf;docx", "按一个或多个文件扩展名精确过滤"),
                    ("size:>10mb", "按体积筛选（支持 kb / mb / gb 与 > < .. 区间）"),
                    ("dm:today / dm:thisweek", "按修改日期筛选（today / yesterday / thisweek / thismonth）"),
                    ("content:关键字", "穿透检索文档正文与源码内部文本"),
                    ("folder:项目", "仅匹配文件夹名称"),
                    ("regex:^IMG_\\d+", "使用正则表达式精准匹配文件名"),
                    ("jh / jihua", "自动支持中文拼音首字母与全拼极速匹配"),
                    ("= (1024*768)/2", "内置实时算术计算器、进制与单位换算"),
                ];
                elevated_card(pal)
                    .overflow_hidden()
                    .children(syntax_rows.iter().enumerate().map(|(i, (syn, desc))| {
                        h_flex()
                            .w_full()
                            .px(px(16.0))
                            .py(px(10.0))
                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .gap(px(14.0))
                            .child(kbd_cap(*syn, pal))
                            .child(div().flex_1().text_right().text_size(px(12.2)).text_color(pal.text_muted).child(*desc))
                    }))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 12. 对话框助手工作台 (dialog_enhancer) — Arke 扁平桌面列表（零盒中套盒）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_dialog_enhancer_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap(px(14.0))
            // 收藏目录管理：Arke 扁平桌面列表（1px 细线分隔，34px 行高，零嵌套灰盒，中性精巧按钮）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("对话框常用收藏目录 ({})", self.dialog_favorites.len())))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.dlg_fav_path_input).cleanable(true)))
                            .child(
                                std_button("dlg-add-fav", "添加收藏目录", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let p = this.dlg_fav_path_input.read(cx).value().trim().to_string();
                                        if p.is_empty() {
                                            return;
                                        }
                                        this.dlg_fav_path_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "dialog.addFavorite",
                                            json!({ "path": p }),
                                            "已添加到文件对话框收藏目录",
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if self.dialog_favorites.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂无自定义收藏目录；添加后将在所有打开/保存对话框边缘一键直达").into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(self.dialog_favorites.iter().enumerate().map(|(i, fav)| {
                                let path = fav
                                    .as_str()
                                    .or_else(|| fav.get("path").and_then(Value::as_str))
                                    .unwrap_or("")
                                    .to_string();
                                let p_rm = path.clone();
                                h_flex()
                                    .h(px(34.0))
                                    .px(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("folder", 14.0).text_color(pal.text_muted))
                                            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).truncate().child(path)),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("dlg-rm-fav-{i}")),
                                            "移除收藏",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "dialog.removeFavorite",
                                                json!({ "path": p_rm }),
                                                "已移除收藏目录",
                                                "dialog_enhancer",
                                                cx,
                                            );
                                        })),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // 分应用路径记忆 + 黑名单（1px 扁平无嵌套行）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("分应用路径记忆 ({} 条)", self.dialog_app_memories.len())))
                            .when(!self.dialog_app_memories.is_empty(), |r| {
                                r.child(
                                    std_button("dlg-clr-mems", "清空全部记忆", BTN_H_COMPACT)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "dialog.clearAppMemories",
                                                json!({}),
                                                "已清空分应用路径记忆",
                                                "dialog_enhancer",
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .when(!self.dialog_app_memories.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .child(flat_divider(pal))
                                .children(self.dialog_app_memories.iter().enumerate().take(8).map(|(i, m)| {
                                    let app = m.get("appName").or_else(|| m.get("processName")).and_then(Value::as_str).unwrap_or("应用").to_string();
                                    let path = m.get("lastPath").or_else(|| m.get("path")).and_then(Value::as_str).unwrap_or("").to_string();
                                    let app_rm = app.clone();
                                    h_flex()
                                        .min_h(px(36.0))
                                        .px(px(6.0))
                                        .py(px(5.0))
                                        .rounded(px(R_CONTROL))
                                        .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                        .hover(move |s| s.bg(pal.wash))
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(1.5))
                                                .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).truncate().child(app))
                                                .child(div().text_size(px(11.8)).text_color(pal.text_muted).truncate().child(path)),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("dlg-rm-m-{i}")),
                                                "删除记忆",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "dialog.removeAppMemory",
                                                    json!({ "appName": app_rm }),
                                                    "已清除该应用路径记忆",
                                                    "dialog_enhancer",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    })
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(format!("排除黑名单进程 ({})", self.dialog_blacklist.len())))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .child(div().flex_1().child(Input::new(&self.dlg_blacklist_input).cleanable(true)))
                                    .child(
                                        std_button("dlg-add-blk", "加入黑名单", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let p = this.dlg_blacklist_input.read(cx).value().trim().to_string();
                                                if p.is_empty() {
                                                    return;
                                                }
                                                if !this.dialog_blacklist.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                    this.dialog_blacklist.push(p);
                                                }
                                                let next = this.dialog_blacklist.clone();
                                                this.dlg_blacklist_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.invoke_host_action_and_refresh(
                                                    "dialog.setBlacklist",
                                                    json!({ "blacklist": next }),
                                                    "已更新对话框助手排除黑名单",
                                                    "dialog_enhancer",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!self.dialog_blacklist.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .child(flat_divider(pal))
                                        .children(self.dialog_blacklist.iter().enumerate().map(|(i, proc_name)| {
                                            let p_rm = proc_name.clone();
                                            h_flex()
                                                .h(px(34.0))
                                                .px(px(6.0))
                                                .rounded(px(R_CONTROL))
                                                .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                                .hover(move |s| s.bg(pal.wash))
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_flex()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(lucide_svg("shield", 14.0).text_color(pal.text_muted))
                                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(proc_name.clone())),
                                                )
                                                .child(
                                                    flat_trash_button(
                                                        SharedString::from(format!("dlg-rm-blk-{i}")),
                                                        "移出黑名单",
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.dialog_blacklist.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                        let next = this.dialog_blacklist.clone();
                                                        this.invoke_host_action_and_refresh(
                                                            "dialog.setBlacklist",
                                                            json!({ "blacklist": next }),
                                                            "已从黑名单移除该进程",
                                                            "dialog_enhancer",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        })),
                                )
                            }),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 13. 文件占用解锁工作台 (file_locksmith)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_file_locksmith_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(16.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速检测并解除文件占用锁定"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("遇到无法删除、移动或重命名的文件时，一键定位并安全释放占用进程句柄")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("fl-pick-file", "选择文件检测", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("file"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some(("请从主程序启动以调用文件占用检测器".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let q = this.pending_action_results.clone();
                                        call_rpc("settings", "system.browseFileLocksmithTarget", json!({ "mode": "file" }), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_file_locksmith_browse".to_string(), v));
                                            }
                                        });
                                        this.schedule_poll_pump(24, 80, cx);
                                    })),
                            )
                            .child(
                                std_button("fl-pick-folder", "选择文件夹检测", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some(("请从主程序启动以调用目录占用检测器".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let q = this.pending_action_results.clone();
                                        call_rpc("settings", "system.browseFileLocksmithTarget", json!({ "mode": "folder" }), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_file_locksmith_browse".to_string(), v));
                                            }
                                        });
                                        this.schedule_poll_pump(24, 80, cx);
                                    })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 14. Picasa 看图器工作台 (picasa_viewer) — 41 格式扁平矩阵 + 快捷键速查
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_picasa_viewer_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let installed = self.domains.get("picasa").and_then(|v| v.get("installed")).and_then(Value::as_bool).unwrap_or(true);
        let reg_cnt = self.domains.get("picasa").and_then(|v| v.get("registeredCount")).and_then(Value::as_u64).unwrap_or(0);

        v_flex()
            .gap(px(14.0))
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.5))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("Picasa 极速看图器 & 41 格式关联"))
                                            .child(status_pill(
                                                if installed { pal.success } else { pal.warning },
                                                if installed { format!("已就绪 · 已关联 {reg_cnt}/41 格式") } else { "未找到组件".into() },
                                                pal,
                                            )),
                                    )
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("毫秒级无边框悬浮看图，原生解码常见位图、现代高压缩及专业相机 RAW/HDR")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("pic-launch", "测试打开看图器", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action("picasaViewer.launchViewer", json!({}), "已拉起 Picasa 看图器".into(), cx);
                                            })),
                                    )
                                    .child(
                                        std_button("pic-assoc-all", "关联全部 41 格式", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "picasaViewer.associateAll",
                                                    json!({}),
                                                    "已完成全部 41 种图片格式关联",
                                                    "picasa_viewer",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pic-unassoc-all", "取消全部关联", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "picasaViewer.unassociateAll",
                                                    json!({}),
                                                    "已取消 Picasa 图片格式关联",
                                                    "picasa_viewer",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pic-def-apps", "系统默认应用", BTN_H_STANDARD)
                                            .ghost()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action("picasaViewer.openDefaultApps", json!({}), "已打开 Windows 默认应用设置".into(), cx);
                                            })),
                                    ),
                            ),
                    )
                    // 41 种格式扁平分类行（1px 细线分隔，彻底去除双层盒中套盒）
                    .child(
                        v_flex()
                            .children(PICASA_FORMAT_GROUPS.iter().map(|(grp, exts)| {
                                v_flex()
                                    .py(px(9.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(6.0))
                                    .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child(*grp))
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .children(exts.iter().map(|ext| {
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(*ext)
                                            })),
                                    )
                            })),
                    ),
            )
            // 看图快捷键速查卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(8.0))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child("看图器常用操作快捷键"))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .flex_wrap()
                            .children([
                                ("滚轮", "无级缩放"),
                                ("左/右方向键", "切换同目录图片"),
                                ("Enter", "切换独立窗/悬浮态"),
                                ("1 / 0", "100% 原始 / 适配窗口"),
                                ("R / L", "顺/逆时针旋转 90°"),
                                ("Esc / 点击空白", "极速退出"),
                            ].into_iter().map(|(k, desc)| {
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(kbd_cap(k, pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc))
                            })),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 15. 按键回显工作台 (keycast) — 纯中性 6 方位停靠沙盘 + 机械键帽预览
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_keycast_stage(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let top_row: &[(&str, &str)] = &[
            ("top_left", "左上"),
            ("top_center", "正上"),
            ("top_right", "右上"),
        ];
        let bottom_row: &[(&str, &str)] = &[
            ("bottom_left", "左下"),
            ("bottom_center", "正下（推荐）"),
            ("bottom_right", "右下"),
        ];

        let render_spot = |pid: &'static str, label: &'static str, align_idx: usize, cx: &mut Context<Self>| {
            let active = self.keycast_position == pid;
            let pill = selectable_chip(
                SharedString::from(format!("kc-pos-{pid}")),
                label,
                active,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.keycast_position = pid.to_string();
                let dom = this.domains.entry("keycast".to_string()).or_insert_with(|| json!({}));
                write_dotted_value(dom, "position", json!(pid));
                if is_ipc_connected() {
                    call_rpc_fire_and_forget("settings", "keycast.updateSettings", json!({ "position": pid }));
                }
                cx.notify();
            }));

            let slot = h_flex().flex_1().items_center();
            match align_idx {
                0 => slot.justify_start().child(pill),
                1 => slot.justify_center().child(pill),
                _ => slot.justify_end().child(pill),
            }
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("屏幕 6 方位停靠实时沙盘"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("点击下方显示器落点即时写回停靠坐标，并可直接触发实体屏幕演示")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("kc-trigger-demo", "立即屏幕演示", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("play"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "keycast.trigger",
                                            json!({}),
                                            "已在屏幕触发实体按键回显 HUD 演示".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("kc-reset-def", "恢复默认", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "keycast.resetDefaults",
                                            json!({}),
                                            "已恢复按键回显出厂默认样式",
                                            "keycast",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .child(
                        div()
                            .p(px(7.0))
                            .rounded(px(10.0))
                            .bg(if pal.dark { rgb(0x0B0B0D) } else { rgb(0x27272A) })
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 1.0, 0.10))
                            .child(
                                v_flex()
                                    .w(px(if is_narrow { 420.0 } else { 520.0 }))
                                    .h(px(204.0))
                                    .p(px(14.0))
                                    .justify_between()
                                    .rounded(px(6.0))
                                    .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.0))
                                            .children(top_row.iter().enumerate().map(|(i, (pid, lbl))| render_spot(pid, lbl, i, cx))),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_center()
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .px(px(14.0))
                                                    .py(px(8.0))
                                                    .rounded(px(R_CARD))
                                                    .bg(rgb(0x18191B))
                                                    .border_1()
                                                    .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                                    .shadow(floating_shadows(true))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(kbd_combo("Ctrl+Shift+S", GpuiPalette::from_tokens(true, &self.accent))),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.0))
                                            .children(bottom_row.iter().enumerate().map(|(i, (pid, lbl))| render_spot(pid, lbl, i, cx))),
                                    ),
                            ),
                    )
                    .child(div().w(px(48.0)).h(px(8.0)).bg(if pal.dark { rgb(0x27272A) } else { rgb(0x52525B) }))
                    .child(div().w(px(100.0)).h(px(4.0)).rounded(px(99.0)).bg(if pal.dark { rgb(0x3F3F46) } else { rgb(0x71717A) })),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 16. 聚光灯与鼠标特效工作台 (spotlight)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_spotlight_workbench(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(16.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("聚光灯、电影平滑放大与鼠标流光演示"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("局部微视口硬件渲染，完美避让 Windows 专注助手；下方全部 10 种水波纹与 9 种轨迹完整可选")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("spot-try-now", "立即体验聚光灯", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("sparkles"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "spotlight.trigger",
                                            json!({}),
                                            "已点亮屏幕聚光灯演示（按 Esc 或单击退出）".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("spot-dismiss", "关闭演示", BTN_H_STANDARD)
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "spotlight.dismiss",
                                            json!({}),
                                            "已关闭当前聚光灯特效".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("spot-reset", "恢复默认", BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "spotlight.resetDefaults",
                                            json!({}),
                                            "已恢复聚光灯与鼠标特效默认配置",
                                            "spotlight",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 17. 远程控制增强工作台 (remote_boost) — 前台感知 + 急救冲刷 + 扁平进程名单
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_remote_boost_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_rem = self.remote_state.get("isRemoteForeground").and_then(Value::as_bool).unwrap_or(false);
        let active_proc = self.remote_state.get("activeProcess").and_then(Value::as_str).unwrap_or("");
        let ime_clean = self.remote_state.get("imeSanitized").and_then(Value::as_bool).unwrap_or(false);

        let procs: Vec<String> = self
            .domains
            .get("remote")
            .and_then(|v| v.get("targetProcesses"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_else(|| {
                vec![
                    "mstsc.exe".into(),
                    "ToDesk.exe".into(),
                    "SunloginClient.exe".into(),
                    "AnyDesk.exe".into(),
                    "rustdesk.exe".into(),
                ]
            });
        let procs_add = procs.clone();

        v_flex()
            .gap(px(14.0))
            // 实时前台远控感知 + 唯一主色一键释放卡键急救卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.5))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("前台远控会话实时感知与急救"))
                                            .child(if is_rem {
                                                pulsing_status_pill("rem-live-dot", pal.accent, format!("远控前台：{active_proc}"), pal)
                                            } else {
                                                status_pill(pal.success, "本机本地焦点", pal)
                                            }),
                                    )
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(if ime_clean {
                                        "输入法净化守卫已激活 · 若远控切回后出现 Ctrl/Alt/Win 卡键请立即点击右侧急救"
                                    } else {
                                        "自动识别主流远程桌面与远控客户端，放行组合键隧道并防止修饰键卡死"
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button("rem-flush-now", "一键释放卡键急救", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("zap"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "remote.emergencyFlush",
                                                    json!({}),
                                                    "已执行修饰键与输入态紧急冲刷，卡键已释放".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("rem-reset-def", "恢复默认", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "remote.resetDefaults",
                                                    json!({}),
                                                    "已恢复远程控制增强默认设置",
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // 受管远控软件进程白名单（1px 扁平无嵌套行）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("受管远控客户端进程名单 ({})", procs.len())))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.remote_proc_input).cleanable(true)))
                            .child(
                                std_button("rem-add-proc", "添加进程", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = this.remote_proc_input.read(cx).value().trim().to_string();
                                        if p.is_empty() {
                                            return;
                                        }
                                        let mut next = procs_add.clone();
                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                            next.push(p);
                                        }
                                        this.remote_proc_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "remote.updateSettings",
                                            json!({ "targetProcesses": next }),
                                            "已添加受管远控软件进程",
                                            "remote_boost",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .child(flat_divider(pal))
                            .children(procs.iter().enumerate().map(|(i, p)| {
                                let p_rm = p.clone();
                                let list_now = procs.clone();
                                h_flex()
                                    .h(px(34.0))
                                    .px(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("cast", 13.5).text_color(pal.text_muted))
                                            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(p.clone())),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("rem-rm-p-{i}")),
                                            "移除进程",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = list_now.clone();
                                            next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                            this.invoke_host_action_and_refresh(
                                                "remote.updateSettings",
                                                json!({ "targetProcesses": next }),
                                                "已移除远控客户端进程",
                                                "remote_boost",
                                                cx,
                                            );
                                        })),
                                    )
                            })),
                    ),
            )
    }
}
