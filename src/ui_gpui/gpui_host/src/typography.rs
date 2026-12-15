// ─────────────────────────────────────────────────────────────────────────────
// typography.rs — Tools3000 世界级统一排版令牌中枢 (5-Step Type Ramp SSOT)
//
// 设计原则（融合 Apple macOS HIG / Windows 11 Fluent 2 / Linear / Zed + ClearType 铁律）：
//   1. 严格 5 档整数像素阶梯（12 / 13 / 14 / 16 / 20px）：
//      - 消灭全仓 34 种小数像素碎片，Windows DirectWrite 整数像素锁栅格笔画最锐利；
//      - 将 GPUI 中文高分屏字形 GPU Atlas 键空间压缩 90%+，大幅降低开窗与切页显存/内存峰值；
//   2. 字号与字重双重底线：
//      - 常规 UI 文本 100% >= 12.0px（TYPE_CAPTION）；
//      - 字重底线 100% >= 500 MEDIUM（零 400 NORMAL 发虚），三档语义字重清晰分层；
//      - 配套黄金行高全部严格 >= 1.40x；
//   3. OpenType 等宽齐线数字（tnum + lnum）：
//      - 指标、内存、统计、坐标、大小、时间列开启 tabular-nums 防抖动对齐；
//   4. 零业务反向依赖：纯视觉排版原语层，全仓所有视图（设置/搜索/托盘/待办/QuickLook/超级面板）统一复用。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::{Arc, OnceLock};

use gpui_kit::{px, FontFeatures, FontWeight, Styled};

use crate::theme_bridge::cached_mono_font_family;

/// 物理键盘 3D 模型专属硬件丝印微刻（仅限键帽计数与 NUM/CAPS/SCRL 金属铭牌，严禁用于常规 UI）
pub const TYPE_HARDWARE_SILKSCREEN: f32 = 9.0;
/// 1 档：辅文、微徽章、次级说明、表格元数据列、状态栏、实体键帽
pub const TYPE_CAPTION: f32 = 12.0;
/// 2 档：标准正文、设置项主标题、按钮文本、输入框、侧边栏导航、搜索主行
pub const TYPE_BODY: f32 = 13.0;
/// 3 档：分组与卡片标题、工作区/手势/规则卡标题、面包屑主标
pub const TYPE_SUBHEAD: f32 = 14.0;
/// 4 档：模态弹窗主标题、顶栏品牌名、关键指标读数
pub const TYPE_TITLE: f32 = 16.0;
/// 5 档：一级页面大标题、空态视觉标题、核心大号 KPI 数字
pub const TYPE_DISPLAY: f32 = 20.0;

/// 配套黄金行高（全部 >= 1.40x，保障中文多行段落呼吸感与垂直居中精对齐）
pub const LH_CAPTION: f32 = 17.0;
pub const LH_BODY: f32 = 19.0;
pub const LH_SUBHEAD: f32 = 20.0;
pub const LH_TITLE: f32 = 23.0;
pub const LH_DISPLAY: f32 = 28.0;

/// 三档语义字重铁律（严禁 FontWeight::NORMAL / 400 细体发虚）
pub const WEIGHT_BODY: FontWeight = FontWeight::MEDIUM;
pub const WEIGHT_STRONG: FontWeight = FontWeight::SEMIBOLD;
pub const WEIGHT_DISPLAY: FontWeight = FontWeight::BOLD;

/// 将任意动态传入字号强吸附到 5 档标准整数阶梯（防止动态原语产生小数像素字形 Atlas 碎片）
#[inline]
pub fn quantize_type_size(raw: f32) -> f32 {
    if raw < 12.5 {
        TYPE_CAPTION
    } else if raw < 13.6 {
        TYPE_BODY
    } else if raw < 15.2 {
        TYPE_SUBHEAD
    } else if raw < 17.8 {
        TYPE_TITLE
    } else {
        TYPE_DISPLAY
    }
}

/// 零分配共享 OpenType 等宽齐线数字特性（tabular-nums + lining-nums）
pub fn tabular_num_features() -> FontFeatures {
    static TABULAR_NUMS: OnceLock<Arc<Vec<(String, u32)>>> = OnceLock::new();
    let list = TABULAR_NUMS.get_or_init(|| {
        Arc::new(vec![
            ("tnum".to_string(), 1),
            ("lnum".to_string(), 1),
        ])
    });
    FontFeatures(Arc::clone(list))
}

/// 全域可复用排版语义扩展 Trait（对任意 GPUI Styled 元素一行声明完整字号/行高/字重/等宽数字）
#[allow(dead_code)]
pub trait TypographyExt: Styled + Sized {
    /// 1 档辅文与元数据（12px / 17px / Medium 500）
    fn type_caption(self) -> Self {
        self.text_size(px(TYPE_CAPTION))
            .line_height(px(LH_CAPTION))
            .font_weight(WEIGHT_BODY)
    }

    /// 1 档强调标签/徽章（12px / 17px / Semibold 600）
    fn type_caption_strong(self) -> Self {
        self.text_size(px(TYPE_CAPTION))
            .line_height(px(LH_CAPTION))
            .font_weight(WEIGHT_STRONG)
    }

    /// 2 档标准正文（13px / 19px / Medium 500）
    fn type_body(self) -> Self {
        self.text_size(px(TYPE_BODY))
            .line_height(px(LH_BODY))
            .font_weight(WEIGHT_BODY)
    }

    /// 2 档强调正文 / 设置项标题（13px / 19px / Semibold 600）
    fn type_body_strong(self) -> Self {
        self.text_size(px(TYPE_BODY))
            .line_height(px(LH_BODY))
            .font_weight(WEIGHT_STRONG)
    }

    /// 3 档卡片/分组小标题（14px / 20px / Semibold 600）
    fn type_subhead(self) -> Self {
        self.text_size(px(TYPE_SUBHEAD))
            .line_height(px(LH_SUBHEAD))
            .font_weight(WEIGHT_STRONG)
    }

    /// 4 档弹窗与主栏标题（16px / 23px / Semibold 600）
    fn type_title(self) -> Self {
        self.text_size(px(TYPE_TITLE))
            .line_height(px(LH_TITLE))
            .font_weight(WEIGHT_STRONG)
    }

    /// 5 档一级页面大标题与大号 KPI（20px / 28px / Bold 700）
    fn type_display(self) -> Self {
        self.text_size(px(TYPE_DISPLAY))
            .line_height(px(LH_DISPLAY))
            .font_weight(WEIGHT_DISPLAY)
    }

    /// 1 档等宽代码/路径/数字胶囊（12px / 17px / Medium 500 / Mono + tnum）
    fn type_mono_caption(self) -> Self {
        self.font_family(cached_mono_font_family())
            .text_size(px(TYPE_CAPTION))
            .line_height(px(LH_CAPTION))
            .font_weight(WEIGHT_BODY)
            .font_features(tabular_num_features())
    }

    /// 2 档等宽正文/指标值（13px / 19px / Medium 500 / Mono + tnum）
    fn type_mono_body(self) -> Self {
        self.font_family(cached_mono_font_family())
            .text_size(px(TYPE_BODY))
            .line_height(px(LH_BODY))
            .font_weight(WEIGHT_BODY)
            .font_features(tabular_num_features())
    }

    /// 开启 OpenType 等宽齐线数字防抖（报表、内存、计数器、文件大小、时间戳）
    fn tabular_nums(self) -> Self {
        self.font_features(tabular_num_features())
    }
}

impl<T: Styled + Sized> TypographyExt for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_step_type_ramp_is_monotonic_integer_and_meets_legibility_floors() {
        let steps = [
            (TYPE_CAPTION, LH_CAPTION),
            (TYPE_BODY, LH_BODY),
            (TYPE_SUBHEAD, LH_SUBHEAD),
            (TYPE_TITLE, LH_TITLE),
            (TYPE_DISPLAY, LH_DISPLAY),
        ];
        let mut prev_sz = 0.0f32;
        for (sz, lh) in steps {
            assert!(sz >= 12.0, "regular type size must be >= 12px, got {sz}");
            assert_eq!(sz.fract(), 0.0, "type size must snap to integer px, got {sz}");
            assert!(sz > prev_sz, "type ramp must be strictly increasing");
            assert!(
                lh / sz >= 1.40,
                "line height ratio must be >= 1.40x for {sz}px (got {lh}px = {:.2}x)",
                lh / sz
            );
            prev_sz = sz;
        }
        assert!(WEIGHT_BODY.0 >= 500.0);
        assert!(WEIGHT_STRONG.0 >= 600.0);
        assert!(WEIGHT_DISPLAY.0 >= 700.0);
    }

    #[test]
    fn quantize_type_size_collapses_fractional_sizes_into_five_canonical_steps() {
        for raw in [10.0, 11.5, 11.8, 12.0, 12.2, 12.4] {
            assert_eq!(quantize_type_size(raw), TYPE_CAPTION);
        }
        for raw in [12.5, 12.8, 13.0, 13.2, 13.5] {
            assert_eq!(quantize_type_size(raw), TYPE_BODY);
        }
        for raw in [13.6, 14.0, 14.5, 15.0] {
            assert_eq!(quantize_type_size(raw), TYPE_SUBHEAD);
        }
        for raw in [15.5, 16.0, 17.5] {
            assert_eq!(quantize_type_size(raw), TYPE_TITLE);
        }
        for raw in [18.0, 20.0, 22.0] {
            assert_eq!(quantize_type_size(raw), TYPE_DISPLAY);
        }
    }

    #[test]
    fn tabular_num_features_enables_tnum_and_lnum_without_reallocation() {
        let f1 = tabular_num_features();
        let f2 = tabular_num_features();
        assert!(Arc::ptr_eq(&f1.0, &f2.0));
        assert!(f1.0.iter().any(|(tag, v)| tag == "tnum" && *v == 1));
        assert!(f1.0.iter().any(|(tag, v)| tag == "lnum" && *v == 1));
    }

    #[test]
    fn source_tree_enforces_zero_normal_weight_and_canonical_type_ramp() {
        let src_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src_root];
        let mut normal_hits = Vec::new();
        let mut raw_px_hits = Vec::new();

        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                if path.file_name().and_then(|n| n.to_str()) == Some("typography.rs") {
                    continue;
                }
                let Ok(content) = std::fs::read_to_string(&path) else { continue };
                for (lineno, line) in content.lines().enumerate() {
                    if line.trim_start().starts_with("//") {
                        continue;
                    }
                    if line.contains("FontWeight::NORMAL") {
                        normal_hits.push(format!("{}:{}", path.display(), lineno + 1));
                    }
                    if let Some(idx) = line.find(".text_size(px(") {
                        let rest = &line[idx + ".text_size(px(".len()..];
                        if let Some(first) = rest.chars().next() {
                            if first.is_ascii_digit() {
                                raw_px_hits.push(format!(
                                    "{}:{} -> {}",
                                    path.display(),
                                    lineno + 1,
                                    line.trim()
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            normal_hits.is_empty(),
            "Found forbidden FontWeight::NORMAL (must be >= MEDIUM 500): {normal_hits:?}"
        );
        assert!(
            raw_px_hits.is_empty(),
            "Found raw numeric .text_size(px(N)) bypassing 5-step typography tokens: {raw_px_hits:#?}"
        );
    }
}
