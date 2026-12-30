//! 多显示器拓扑映射与 DIP <-> 物理像素换算（原生支持混合 DPI 与负坐标副屏）。

use crate::geometry::{ScreenPoint, ScreenRect, clamp_finite_f32};

/// 单个物理显示器描述符。
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorDescriptor {
    pub id: String,
    pub friendly_name: String,
    pub bounds: ScreenRect,
    pub work_area: ScreenRect,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub is_primary: bool,
}

impl MonitorDescriptor {
    #[inline]
    pub fn scale_factor(&self) -> f32 {
        let dpi = self.dpi_x.max(96) as f32;
        clamp_finite_f32(dpi / 96.0, 1.0, 4.0)
    }

    #[inline]
    pub fn logical_to_physical_px(&self, dip: f32) -> i32 {
        (dip * self.scale_factor()).round() as i32
    }

    #[inline]
    pub fn physical_to_logical_dip(&self, px: i32) -> f32 {
        (px as f32) / self.scale_factor()
    }
}

/// 多显示器虚拟桌面布局映射器。
#[derive(Debug, Clone, Default)]
pub struct VirtualScreenLayout {
    monitors: Vec<MonitorDescriptor>,
    virtual_bounds: ScreenRect,
}

impl VirtualScreenLayout {
    pub fn new(monitors: Vec<MonitorDescriptor>) -> Self {
        let mut virtual_bounds = ScreenRect::default();
        for m in &monitors {
            virtual_bounds = virtual_bounds.union(m.bounds);
        }
        Self {
            monitors,
            virtual_bounds,
        }
    }

    #[inline]
    pub fn monitors(&self) -> &[MonitorDescriptor] {
        &self.monitors
    }

    #[inline]
    pub const fn virtual_bounds(&self) -> ScreenRect {
        self.virtual_bounds
    }

    /// 根据物理屏幕坐标定位所属显示器（未命中时回退主显示器）。
    pub fn monitor_at_point(&self, pt: ScreenPoint) -> Option<&MonitorDescriptor> {
        self.monitors
            .iter()
            .find(|m| m.bounds.contains_point(pt))
            .or_else(|| self.primary_monitor())
    }

    /// 返回主显示器（若无主屏标记则回退第 0 块）。
    pub fn primary_monitor(&self) -> Option<&MonitorDescriptor> {
        self.monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.monitors.first())
    }

    /// 查找与给定选区矩形相交的全部显示器列表。
    pub fn monitors_intersecting_rect(&self, rect: ScreenRect) -> Vec<&MonitorDescriptor> {
        self.monitors
            .iter()
            .filter(|m| m.bounds.intersect(rect).is_some())
            .collect()
    }

    /// 将全局物理坐标矩形映射到指定显示器的本地坐标矩形（裁剪至该屏可见部分）。
    pub fn screen_rect_to_monitor_local(
        &self,
        monitor: &MonitorDescriptor,
        screen_rect: ScreenRect,
    ) -> Option<ScreenRect> {
        let clipped = screen_rect.intersect(monitor.bounds)?;
        Some(ScreenRect::new(
            clipped.x - monitor.bounds.x,
            clipped.y - monitor.bounds.y,
            clipped.width,
            clipped.height,
        ))
    }

    /// 将显示器本地坐标矩形还原为全局虚拟桌面物理坐标矩形。
    pub fn monitor_local_to_screen_rect(
        &self,
        monitor: &MonitorDescriptor,
        local_rect: ScreenRect,
    ) -> ScreenRect {
        ScreenRect::new(
            monitor.bounds.x.saturating_add(local_rect.x),
            monitor.bounds.y.saturating_add(local_rect.y),
            local_rect.width,
            local_rect.height,
        )
    }
}
