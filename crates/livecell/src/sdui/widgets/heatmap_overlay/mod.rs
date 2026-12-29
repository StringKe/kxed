//! 页面热力图叠加层组件：基于零第三方依赖的原生 Canvas 2D 与 `JsIsland`，在页面原始坐标系上绘制点击径向热力图或滚动触达热力带，并随容器宽度等比缩放。

mod table;
#[cfg(test)]
mod tests;
mod types;

pub use types::{HeatmapBackdrop, HeatmapOverlayMode, HeatmapPalette, HeatmapPoint, ReachSegment};

use crate::sdui::schema::ClosureCtx;
use crate::sdui::widgets::chart::data_table::Drill;
use crate::sdui::widgets::{JsIsland, Widget, WidgetChrome};
use crate::sdui::{RenderSink, push_style};
use types::OverlayPayload;

pub(crate) const HEATMAP_OVERLAY_ISLAND_KIND: &str = "kxed.heatmap-overlay";
const DEFAULT_VIEWPORT_WIDTH: u32 = 1280;
const DEFAULT_VIEWPORT_HEIGHT: u32 = 720;
const DEFAULT_MAX_POINTS: usize = 50_000;

/// 页面点击 / 触达热力图叠加层卡片。
pub struct HeatmapOverlay {
    chrome: WidgetChrome,
    id: String,
    mode: HeatmapOverlayMode,
    viewport_width: u32,
    viewport_height: u32,
    palette: HeatmapPalette,
    radius: f64,
    opacity: f64,
    show_controls: bool,
    fold_y: Option<u32>,
    max_points: usize,
    on_point_click: Option<String>,
    backdrop: HeatmapBackdrop,
    points: Vec<HeatmapPoint>,
    segments: Vec<ReachSegment>,
}

impl HeatmapOverlay {
    pub fn make(id: impl Into<String>) -> Self {
        Self {
            chrome: WidgetChrome::new(),
            id: id.into(),
            mode: HeatmapOverlayMode::Click,
            viewport_width: DEFAULT_VIEWPORT_WIDTH,
            viewport_height: DEFAULT_VIEWPORT_HEIGHT,
            palette: HeatmapPalette::Thermal,
            radius: 16.0,
            opacity: 0.85,
            show_controls: true,
            fold_y: None,
            max_points: DEFAULT_MAX_POINTS,
            on_point_click: None,
            backdrop: HeatmapBackdrop::Blank,
            points: Vec::new(),
            segments: Vec::new(),
        }
    }

    pub fn mode(mut self, mode: HeatmapOverlayMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn viewport(mut self, width: u32, height: u32) -> Self {
        self.viewport_width = width.max(1);
        self.viewport_height = height.max(1);
        self
    }

    pub fn palette(mut self, palette: HeatmapPalette) -> Self {
        self.palette = palette;
        self
    }

    pub fn radius(mut self, radius: f64) -> Self {
        if radius.is_finite() && radius > 0.0 {
            self.radius = radius.clamp(4.0, 96.0);
        }
        self
    }

    pub fn opacity(mut self, opacity: f64) -> Self {
        if opacity.is_finite() {
            self.opacity = opacity.clamp(0.1, 1.0);
        }
        self
    }

    pub fn without_controls(mut self) -> Self {
        self.show_controls = false;
        self
    }

    pub fn fold_y(mut self, fold_y: u32) -> Self {
        self.fold_y = (fold_y > 0).then_some(fold_y);
        self
    }

    pub fn max_points(mut self, max_points: usize) -> Self {
        self.max_points = max_points.max(1);
        self
    }

    pub fn backdrop(mut self, backdrop: HeatmapBackdrop) -> Self {
        self.backdrop = backdrop;
        self
    }

    pub fn points(mut self, points: impl IntoIterator<Item = HeatmapPoint>) -> Self {
        self.points.extend(points);
        self
    }

    pub fn segments(mut self, segments: impl IntoIterator<Item = ReachSegment>) -> Self {
        self.segments.extend(segments);
        self
    }

    pub fn on_point_click(mut self, action: impl Into<String>) -> Self {
        let action = action.into();
        self.on_point_click = (!action.is_empty()).then_some(action);
        self
    }
}

impl Widget for HeatmapOverlay {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let points: Vec<HeatmapPoint> = self
            .points
            .iter()
            .filter(|p| p.is_valid())
            .take(self.max_points)
            .cloned()
            .collect();
        let segments: Vec<ReachSegment> = self
            .segments
            .iter()
            .filter(|s| s.is_valid())
            .cloned()
            .collect();
        let table = table::build(self.mode, &points, &segments);
        let summary = table.summary(ctx);
        let payload = OverlayPayload {
            mode: self.mode,
            viewport_width: self.viewport_width,
            viewport_height: self.viewport_height,
            palette: self.palette,
            radius: self.radius,
            opacity: self.opacity,
            show_controls: self.show_controls,
            fold_y: self.fold_y,
            on_point_click: self.on_point_click.clone(),
            backdrop: self.backdrop.to_payload(),
            points,
            segments,
        };
        let mut island = JsIsland::make(&self.id, HEATMAP_OVERLAY_ISLAND_KIND)
            .payload(&payload)
            .script(crate::sdui::script!(file: "assets/heatmap-overlay.js"))
            .style(crate::sdui::style!(file: "assets/heatmap-overlay.css"));
        if let Some(action) = &self.on_point_click {
            island = island.on_event(action);
        }
        let name = ctx.sdui("sdui-chart-overlay");
        let name = name.as_str();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| island.body(ctx, s));
        sink.render(crate::view! {
            <div class="kxed-chart" role="group" aria-label={name} aria-description={summary.as_deref()}>
                {&body}
            </div>
        });
        push_style(sink, crate::sdui::style!(file: "assets/chart.css"));
        let drill = self
            .on_point_click
            .as_deref()
            .filter(|_| self.mode == HeatmapOverlayMode::Click)
            .map(|action| Drill {
                action,
                island: &self.id,
                kind: HEATMAP_OVERLAY_ISLAND_KIND,
            });
        table.render(name, drill.as_ref(), ctx, sink);
    }
}

crate::sdui::widget_chrome_builders!(HeatmapOverlay);
