//! 仪表盘的 SVG 几何。角度从 12 点方向顺时针量，表盘关于竖直中线对称，所有弧线都是端点加 `A` 命令，坐标经 `svg_number` 写成有限小数。

use super::{GaugeIndicator, GaugeSweep, Scale, Segment};
use crate::sdui::schema::{Color, ElementKind};
use crate::sdui::widgets::svg;
use crate::sdui::{Html, HtmlDiv, HtmlElement, ToHtml};

const WIDTH: f64 = 200.0;
const CENTER_X: f64 = WIDTH / 2.0;
const PAD: f64 = 8.0;
const BAND: f64 = 16.0;
const RADIUS: f64 = CENTER_X - PAD - BAND / 2.0;
const CENTER_Y: f64 = PAD + BAND / 2.0 + RADIUS;

/// 进度弧模式下分段色画成外圈细边，与主弧之间留一道缝。
const RIM: f64 = 4.0;
const RIM_GAP: f64 = 1.0;

/// 表盘两端下方留给 min/max 刻度文字的高度。
const LABEL_BAND: f64 = 22.0;
const LABEL_DROP: f64 = 16.0;

const VALUE_FONT: f64 = 32.0;
const UNIT_FONT: f64 = 14.0;
const NEEDLE_WIDTH: f64 = 3.0;
const HUB: f64 = 6.0;
/// 内联 style 压过样式表，主题只能经这两个变量改轨道与指针颜色，回退是 SDUI 的通用色。
const RAIL_STYLE: &str = "stroke:var(--kxed-gauge-rail, var(--kxed-subtle))";
const INK: &str = "var(--kxed-gauge-ink, var(--kxed-text))";

pub(super) struct Reading<'a> {
    pub(super) scale: Scale,
    pub(super) display: f64,
    pub(super) clamped: f64,
    pub(super) color: Color,
    pub(super) segments: Vec<Segment>,
    pub(super) unit: &'a str,
    pub(super) label: String,
    pub(super) sweep: GaugeSweep,
    pub(super) indicator: GaugeIndicator,
}

/// `degrees` 从 12 点方向顺时针量。
fn point(radius: f64, degrees: f64) -> (f64, f64) {
    let radians = degrees.to_radians();
    (
        CENTER_X + radius * radians.sin(),
        CENTER_Y - radius * radians.cos(),
    )
}

impl Reading<'_> {
    fn angle(&self, fraction: f64) -> f64 {
        let sweep = self.sweep.degrees();
        -sweep / 2.0 + sweep * fraction.clamp(0.0, 1.0)
    }

    fn angle_of(&self, value: f64) -> f64 {
        self.angle(self.scale.fraction(value))
    }

    /// 顺时针从 `from` 画到 `to`（角度）。超过 180° 时必须置 large-arc 标志，否则会走短的那一侧。
    fn arc(&self, radius: f64, from: f64, to: f64) -> String {
        let (x0, y0) = point(radius, from);
        let (x1, y1) = point(radius, to);
        let large = u8::from(to - from > 180.0);
        format!(
            "M {} {} A {r} {r} 0 {large} 1 {} {}",
            svg::svg_number(x0),
            svg::svg_number(y0),
            svg::svg_number(x1),
            svg::svg_number(y1),
            r = svg::svg_number(radius),
        )
    }

    fn stroke(&self, radius: f64, from: f64, to: f64, width: f64, style: &str) -> HtmlElement {
        svg::path(self.arc(radius, from, to))
            .attr("fill", "none")
            .attr("stroke-width", svg::svg_number(width))
            .attr("style", style)
    }

    /// 表盘两端的纵坐标。半圆的两端落在圆心高度，270° 表盘的两端在圆心下方。
    fn end_y(&self) -> f64 {
        point(RADIUS, self.angle(0.0)).1.max(CENTER_Y)
    }

    fn value_y(&self) -> f64 {
        match (self.indicator, self.sweep) {
            (GaugeIndicator::Needle, _) => CENTER_Y + HUB + VALUE_FONT,
            (GaugeIndicator::Arc, GaugeSweep::Half) => CENTER_Y - PAD,
            (GaugeIndicator::Arc, GaugeSweep::ThreeQuarter) => CENTER_Y + VALUE_FONT / 3.0,
        }
    }

    fn height(&self) -> f64 {
        (self.end_y() + LABEL_BAND).max(self.value_y() + PAD)
    }

    fn segment(&self, segment: &Segment, radius: f64, width: f64) -> Html {
        self.stroke(
            radius,
            self.angle_of(segment.from),
            self.angle_of(segment.to),
            width,
            &format!("stroke:{}", segment.color.css_var()),
        )
        .class("kxed-gauge-segment")
        .class(segment.color.class())
        .to_html()
    }

    fn figure(&self) -> Vec<Html> {
        let (start, end) = (self.angle(0.0), self.angle(1.0));
        let mut shapes = vec![self
            .stroke(RADIUS, start, end, BAND, RAIL_STYLE)
            .class("kxed-gauge-rail")
            .to_html()];
        let current = self.angle_of(self.clamped);
        match self.indicator {
            GaugeIndicator::Arc => {
                let rim = RADIUS + BAND / 2.0 + RIM_GAP + RIM / 2.0;
                for segment in &self.segments {
                    shapes.push(self.segment(segment, rim, RIM));
                }
                if current > start {
                    shapes.push(
                        self.stroke(
                            RADIUS,
                            start,
                            current,
                            BAND,
                            &format!("stroke:{}", self.color.css_var()),
                        )
                        .class("kxed-gauge-value-arc")
                        .class(self.color.class())
                        .to_html(),
                    );
                }
            }
            GaugeIndicator::Needle => {
                for segment in &self.segments {
                    shapes.push(self.segment(segment, RADIUS, BAND));
                }
                shapes.push(self.needle(current));
            }
        }
        shapes.push(self.bounds_labels());
        shapes.push(self.value_text());
        shapes
    }

    fn needle(&self, angle: f64) -> Html {
        let (x, y) = point(RADIUS - BAND / 2.0 - PAD, angle);
        svg::group()
            .class("kxed-gauge-needle")
            .child(svg::line(CENTER_X, CENTER_Y, x, y).attr(
                "style",
                format!(
                    "stroke:{INK};stroke-width:{};stroke-linecap:round",
                    svg::svg_number(NEEDLE_WIDTH)
                ),
            ))
            .child(svg::circle(CENTER_X, CENTER_Y, HUB).attr("style", format!("fill:{INK}")))
            .to_html()
    }

    fn bounds_labels(&self) -> Html {
        let y = self.end_y() + LABEL_DROP;
        let (min_x, _) = point(RADIUS, self.angle(0.0));
        let (max_x, _) = point(RADIUS, self.angle(1.0));
        svg::group()
            .class(ElementKind::CHART_AXIS.default_classes())
            .child(svg::text(
                min_x,
                y,
                "middle",
                &svg::tick_label(self.scale.min),
            ))
            .child(svg::text(
                max_x,
                y,
                "middle",
                &svg::tick_label(self.scale.max),
            ))
            .to_html()
    }

    fn value_text(&self) -> Html {
        let mut text = svg::text(
            CENTER_X,
            self.value_y(),
            "middle",
            &svg::tick_label(self.display),
        )
        .class("kxed-gauge-value")
        .attr("font-size", svg::svg_number(VALUE_FONT))
        .attr("style", format!("fill:{INK}"));
        if !self.unit.is_empty() {
            text = text.child(
                HtmlElement::new("tspan")
                    .attr("dx", "3")
                    .attr("font-size", svg::svg_number(UNIT_FONT))
                    .child(Html::text(self.unit)),
            );
        }
        text.to_html()
    }

    fn value_text_for_readers(&self) -> String {
        let number = svg::tick_label(self.display);
        if self.unit.is_empty() {
            number
        } else {
            format!("{number} {}", self.unit)
        }
    }

    pub(super) fn render(self) -> Html {
        let svg = svg::root(WIDTH, self.height(), "xMidYMid meet")
            .class(ElementKind::CHART_SVG.default_classes())
            .aria("hidden", "true")
            .attr("focusable", "false")
            .children(self.figure());
        HtmlDiv::new()
            .class(ElementKind::CHART.default_classes())
            .class("kxed-gauge")
            .data("sweep", svg::svg_number(self.sweep.degrees()))
            .role("meter")
            .aria("label", self.label.clone())
            .aria("valuemin", aria_number(self.scale.min))
            .aria("valuemax", aria_number(self.scale.max))
            .aria("valuenow", aria_number(self.clamped))
            .aria("valuetext", self.value_text_for_readers())
            .child(svg)
            .to_html()
            .style(crate::sdui::style!(file: "assets/gauge.css"))
    }
}

/// aria 数值保留两位小数，不经 `svg_number` 的坐标夹紧，大刻度的仪表也读出真实范围。
fn aria_number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let value = if rounded.is_finite() { rounded } else { value };
    (value + 0.0).to_string()
}
