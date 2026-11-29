//! GaugeChart：单值仪表盘，支持 180° 半圆与 270° 三分之四表盘、阈值分段着色、进度弧或指针指示，由 Apache ECharts 6.1.0 统一渲染。

use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent};
use crate::sdui::widgets::chart::option::stable_chart_id;
use crate::sdui::widgets::chart::render::{gauge_payload, render_echarts_island};
use crate::sdui::widgets::chart::{ChartRenderer, ChartTheme};
use crate::sdui::widgets::color::color_variable;
use crate::sdui::widgets::length::css_length;
use crate::sdui::widgets::{render_widget, svg_number, Widget, WidgetChrome};
use crate::sdui::Html;
use serde_json::{json, Value};

const DEFAULT_GAUGE_HEIGHT: &str = "220px";

/// 表盘张角：`Half` 为 180° 半圆，`ThreeQuarter` 为 270° 表盘。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GaugeSweep {
    #[default]
    Half,
    ThreeQuarter,
}

impl GaugeSweep {
    pub const fn degrees(self) -> f64 {
        match self {
            Self::Half => 180.0,
            Self::ThreeQuarter => 270.0,
        }
    }
}

/// 当前值指示样式：`Arc` 为进度弧，`Needle` 为分段表盘加指针。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GaugeIndicator {
    #[default]
    Arc,
    Needle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale {
    min: f64,
    max: f64,
}

impl Scale {
    fn new(min: f64, max: f64) -> Self {
        let span = max - min;
        if min.is_finite() && max.is_finite() && span.is_finite() && span > 0.0 {
            Self { min, max }
        } else {
            Self {
                min: 0.0,
                max: 100.0,
            }
        }
    }

    fn clamp(self, value: f64) -> f64 {
        if value.is_finite() {
            value.clamp(self.min, self.max)
        } else {
            self.min
        }
    }

    fn fraction(self, value: f64) -> f64 {
        ((self.clamp(value) - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
}

pub struct GaugeChart {
    chrome: WidgetChrome,
    id: Option<String>,
    value: Closure<f64>,
    min: f64,
    max: f64,
    unit: String,
    label: Closure<String>,
    thresholds: Vec<(f64, Color)>,
    color: Color,
    sweep: GaugeSweep,
    indicator: GaugeIndicator,
    height: Option<String>,
    renderer: ChartRenderer,
    theme: ChartTheme,
}

impl GaugeChart {
    pub fn make(value: impl IntoClosure<f64>) -> Self {
        Self {
            chrome: WidgetChrome::new(),
            id: None,
            value: value.into_closure(),
            min: 0.0,
            max: 100.0,
            unit: String::new(),
            label: crate::sdui::i18n::msg("sdui-gauge"),
            thresholds: Vec::new(),
            color: Color::Primary,
            sweep: GaugeSweep::Half,
            indicator: GaugeIndicator::Arc,
            height: None,
            renderer: ChartRenderer::Canvas,
            theme: ChartTheme::Auto,
        }
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        let value = id.into();
        self.id = (!value.is_empty()).then_some(value);
        self
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    pub fn unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    pub fn threshold(mut self, at: f64, color: Color) -> Self {
        if at.is_finite() {
            self.thresholds.push((at, color));
        }
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn sweep(mut self, sweep: GaugeSweep) -> Self {
        self.sweep = sweep;
        self
    }

    pub fn indicator(mut self, indicator: GaugeIndicator) -> Self {
        self.indicator = indicator;
        self
    }

    pub fn height(mut self, height: impl Into<String>) -> Self {
        let value = height.into();
        self.height = css_length(&value).map(str::to_string);
        self
    }

    pub fn renderer(mut self, renderer: ChartRenderer) -> Self {
        self.renderer = renderer;
        self
    }

    pub fn theme(mut self, theme: ChartTheme) -> Self {
        self.theme = theme;
        self
    }

    pub fn to_echarts_option(&self, ctx: &ClosureCtx<'_>) -> Value {
        let scale = Scale::new(self.min, self.max);
        let raw_value = self.value.get(ctx);
        let clamped = scale.clamp(raw_value);
        let label = self.label.get(ctx);
        let is_half = self.sweep == GaugeSweep::Half;
        let is_needle = self.indicator == GaugeIndicator::Needle;
        let active_color = self.active_color(scale, clamped);
        let axis_colors = self.axis_color_stops(scale, active_color, is_needle);
        json!({
            "tooltip": { "trigger": "item" },
            "series": [{
                "type": "gauge",
                "name": label,
                "min": scale.min,
                "max": scale.max,
                "startAngle": if is_half { 180 } else { 225 },
                "endAngle": if is_half { 0 } else { -45 },
                "center": ["50%", if is_half { "74%" } else { "58%" }],
                "radius": if is_half { "108%" } else { "86%" },
                "progress": {
                    "show": !is_needle,
                    "width": 14,
                    "roundCap": true,
                    "itemStyle": { "color": active_color },
                },
                "pointer": { "show": is_needle, "length": "64%", "width": 5 },
                "axisLine": { "roundCap": true, "lineStyle": { "width": 14, "color": axis_colors } },
                "axisTick": { "show": false },
                "splitLine": { "show": false },
                "axisLabel": { "show": false },
                "title": { "show": !label.is_empty(), "offsetCenter": [0, if is_half { "14%" } else { "36%" }], "fontSize": 12 },
                "detail": {
                    "valueAnimation": true,
                    "offsetCenter": [0, if is_half { "-12%" } else { "12%" }],
                    "fontSize": 22,
                    "fontWeight": 600,
                },
                "data": [{ "value": clamped, "name": label }],
            }],
        })
    }

    fn active_color(&self, scale: Scale, value: f64) -> &'static str {
        let mut sorted: Vec<(f64, Color)> = self
            .thresholds
            .iter()
            .copied()
            .filter(|(at, _)| at.is_finite())
            .collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut chosen = self.color;
        for (at, color) in sorted {
            if value >= at.clamp(scale.min, scale.max) {
                chosen = color;
            }
        }
        color_variable(chosen)
    }

    fn axis_color_stops(&self, scale: Scale, active_color: &str, is_needle: bool) -> Vec<Value> {
        let mut sorted: Vec<(f64, Color)> = self
            .thresholds
            .iter()
            .copied()
            .filter(|(at, _)| at.is_finite())
            .collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        if sorted.is_empty() {
            let base = if is_needle {
                active_color
            } else {
                "var(--kxed-subtle)"
            };
            return vec![json!([1.0, base])];
        }
        let mut stops = Vec::new();
        let mut current_color = color_variable(self.color);
        for (at, color) in sorted {
            let pos = scale.fraction(at);
            if pos > 0.0 && pos < 1.0 {
                stops.push(json!([pos, current_color]));
            }
            current_color = color_variable(color);
        }
        stops.push(json!([1.0, current_color]));
        stops
    }

    pub fn render(&self) -> Html {
        render_widget(self, &ClosureCtx::empty())
    }
}

impl Widget for GaugeChart {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        let scale = Scale::new(self.min, self.max);
        let raw_value = self.value.get(ctx);
        let clamped = scale.clamp(raw_value);
        let shown = if raw_value.is_finite() {
            raw_value
        } else {
            scale.min
        };
        let label = self.label.get(ctx);
        let valuetext = if self.unit.is_empty() {
            svg_number(shown)
        } else {
            format!("{} {}", svg_number(shown), self.unit)
        };
        let aria = format!("{label}: {valuetext}");
        let id = self
            .id
            .clone()
            .unwrap_or_else(|| stable_chart_id("gauge", &[&label, &self.unit]));
        let option = self.to_echarts_option(ctx);
        let payload = gauge_payload(option, &self.unit, &aria, self.renderer, self.theme);
        let min_s = svg_number(scale.min);
        let max_s = svg_number(scale.max);
        let now_s = svg_number(clamped);
        let sweep_s = svg_number(self.sweep.degrees());
        render_echarts_island(
            id,
            payload,
            self.height.as_deref().unwrap_or(DEFAULT_GAUGE_HEIGHT),
            None,
            &[],
            &[
                ("role", "meter"),
                ("aria-label", &label),
                ("aria-valuemin", &min_s),
                ("aria-valuemax", &max_s),
                ("aria-valuenow", &now_s),
                ("aria-valuetext", &valuetext),
                ("data-sweep", &sweep_s),
            ],
        )
    }
}

impl SchemaComponent for GaugeChart {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        render_widget(self, ctx)
    }
}

crate::sdui::widget_chrome_builders!(GaugeChart);
