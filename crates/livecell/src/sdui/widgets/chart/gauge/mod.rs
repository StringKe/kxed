//! GaugeChart：单值仪表，半圆或 270° 表盘，区间分段着色，进度弧或指针指示当前值。取值先夹进 `min..=max` 才换算角度与 `aria-valuenow`，中心文字仍显示原值，越界时读者看得到真实读数。

mod dial;

use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent};
use crate::sdui::widgets::{render_widget, Widget, WidgetChrome};
use crate::sdui::Html;

/// 表盘张角。`Half` 是 180° 半圆，`ThreeQuarter` 是底部留 90° 缺口的 270° 表盘。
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

/// 当前值的画法。`Arc` 用粗弧填到当前值，分段色画成外圈细边；`Needle` 用分段色铺满表盘，指针指向当前值。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GaugeIndicator {
    #[default]
    Arc,
    Needle,
}

/// 刻度范围。两端非有限或上界不大于下界时退回 `0..=100`，否则角度换算会除零或反向。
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

    /// 非有限取值按下界处理，与 `Progress` 把非有限百分比当 0 一致。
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

/// 一段区间色：从 `from` 到下一段的起点或上界。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    from: f64,
    to: f64,
    color: Color,
}

pub struct GaugeChart {
    chrome: WidgetChrome,
    value: Closure<f64>,
    min: f64,
    max: f64,
    unit: String,
    label: Closure<String>,
    thresholds: Vec<(f64, Color)>,
    color: Color,
    sweep: GaugeSweep,
    indicator: GaugeIndicator,
}

impl GaugeChart {
    pub fn make(value: impl IntoClosure<f64>) -> Self {
        Self {
            chrome: WidgetChrome::new(),
            value: value.into_closure(),
            min: 0.0,
            max: 100.0,
            unit: String::new(),
            label: crate::sdui::i18n::msg("sdui-gauge"),
            thresholds: Vec::new(),
            color: Color::Primary,
            sweep: GaugeSweep::Half,
            indicator: GaugeIndicator::Arc,
        }
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    /// 单位跟在中心数值后面，也进入 `aria-valuetext`。
    pub fn unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    /// 可访问名，默认 `Gauge`。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 从 `from` 起换成 `color`，直到下一段的起点。当前值落在哪段，进度弧就取哪段的颜色。
    pub fn threshold(mut self, from: f64, color: Color) -> Self {
        self.thresholds.push((from, color));
        self
    }

    /// 没有分段或当前值低于第一段时的进度色，默认 `Primary`。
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

    pub fn render(&self) -> Html {
        render_widget(self, &ClosureCtx::empty())
    }

    /// 非有限起点丢弃，其余按起点排序并夹进刻度范围，长度为零的段不画。
    fn segments(&self, scale: Scale) -> Vec<Segment> {
        let mut sorted: Vec<(f64, Color)> = self
            .thresholds
            .iter()
            .copied()
            .filter(|(from, _)| from.is_finite())
            .collect();
        sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut segments = Vec::new();
        for (index, (from, color)) in sorted.iter().enumerate() {
            let next = sorted.get(index + 1).map_or(scale.max, |next| next.0);
            let (from, to) = (scale.clamp(*from), scale.clamp(next));
            if to > from {
                segments.push(Segment {
                    from,
                    to,
                    color: *color,
                });
            }
        }
        segments
    }

    fn active_color(&self, segments: &[Segment], value: f64) -> Color {
        segments
            .iter()
            .rev()
            .find(|segment| segment.from <= value)
            .map_or(self.color, |segment| segment.color)
    }
}

impl Widget for GaugeChart {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        let scale = Scale::new(self.min, self.max);
        let raw = self.value.get(ctx);
        let clamped = scale.clamp(raw);
        let segments = self.segments(scale);
        dial::Reading {
            scale,
            display: if raw.is_finite() { raw } else { clamped },
            clamped,
            color: self.active_color(&segments, clamped),
            segments,
            unit: &self.unit,
            label: self.label.get(ctx),
            sweep: self.sweep,
            indicator: self.indicator,
        }
        .render()
    }
}

impl SchemaComponent for GaugeChart {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        render_widget(self, ctx)
    }
}

crate::sdui::widget_chrome_builders!(GaugeChart);
