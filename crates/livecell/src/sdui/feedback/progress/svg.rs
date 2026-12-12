//! 环形进度的 inline SVG。圆弧用 `stroke-dasharray` 截一段周长画出，坐标与长度全部经 `svg_number` 写成有限小数；viewBox 固定 100×100，尺寸交给 CSS。

use crate::sdui::widgets::svg_number;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};
use std::f64::consts::PI;

pub(super) const VIEWBOX: f64 = 100.0;
const CENTER: f64 = VIEWBOX / 2.0;
/// 仪表盘底部缺口的角度。
const DASHBOARD_GAP: f64 = 75.0;
const DIAL_STROKE: f64 = 8.0;

/// 一个环的几何：半径、周长、可画弧长与起笔旋转角。
#[derive(Clone, Copy)]
pub(super) struct Ring {
    radius: f64,
    circumference: f64,
    visible: f64,
    rotation: f64,
}

impl Ring {
    /// `thickness` 是 viewBox 单位的线宽，环贴着 viewBox 内缘。`gap` 是底部缺口角度。
    pub(super) fn new(thickness: f64, gap: f64) -> Self {
        let radius = (CENTER - thickness / 2.0).max(1.0);
        let circumference = 2.0 * PI * radius;
        Self {
            radius,
            circumference,
            visible: circumference * (1.0 - gap / 360.0),
            // 0 度在 3 点钟方向；无缺口时从 12 点起笔，有缺口时从缺口左缘起笔，缺口居中朝下。
            rotation: if gap > 0.0 { 90.0 + gap / 2.0 } else { -90.0 },
        }
    }

    /// 从 `start` 百分比开始画 `length` 百分比长的一段弧。
    pub(super) fn render_arc(
        self,
        start: f64,
        length: f64,
        class: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let from = self.visible * start / 100.0;
        let span = self.visible * length / 100.0;
        let cx = svg_number(CENTER);
        let cy = svg_number(CENTER);
        let r = svg_number(self.radius);
        let dasharray = format!("{} {}", svg_number(span), svg_number(self.circumference));
        let dashoffset = svg_number(-from);
        let transform = format!(
            "rotate({} {} {})",
            svg_number(self.rotation),
            svg_number(CENTER),
            svg_number(CENTER)
        );
        crate::view! {
            <circle
                class={class}
                cx={cx.as_str()}
                cy={cy.as_str()}
                r={r.as_str()}
                fill="none"
                stroke-dasharray={dasharray.as_str()}
                stroke-dashoffset={dashoffset.as_str()}
                transform={transform.as_str()}
            ></circle>
        }
        .render_to(sink);
    }
}

pub(super) fn root_attrs() -> AttrBag {
    AttrBag::new()
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr(
            "viewBox",
            format!("0 0 {} {}", svg_number(VIEWBOX), svg_number(VIEWBOX)),
        )
        .aria("hidden", "true")
        .attr("focusable", "false")
}

/// `Progress` 的环形与仪表盘图形：一条底轨加一段进度弧。进度为 0 时不画弧，圆头线帽会留下一个点。
pub(super) fn render_dial(dashboard: bool, percent: f64, sink: &mut RenderSink<'_>) {
    let ring = Ring::new(DIAL_STROKE, if dashboard { DASHBOARD_GAP } else { 0.0 });
    let attrs = root_attrs()
        .class("kxed-progress-dial")
        .attr("stroke-width", svg_number(DIAL_STROKE));
    let arcs = Lazy::new(|s: &mut RenderSink<'_>| {
        ring.render_arc(0.0, 100.0, "kxed-progress-rail", s);
        if percent > 0.0 {
            ring.render_arc(0.0, percent, "kxed-progress-arc", s);
        }
    });
    crate::view! {
        <svg ..attrs>{arcs}</svg>
    }
    .render_to(sink);
}
