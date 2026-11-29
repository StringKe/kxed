//! 图表基础数据模型：渲染引擎、主题模式与常规数值序列。

use crate::sdui::schema::Color;
use crate::sdui::widgets::color::{color_variable, custom_color};

/// 渲染后端：默认 `Canvas` 适合大数据量高性能绘制，`Svg` 适合矢量缩放打印。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartRenderer {
    #[default]
    Canvas,
    Svg,
}

impl ChartRenderer {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Canvas => "canvas",
            Self::Svg => "svg",
        }
    }
}

/// 图表主题模式：默认 `Auto` 实时跟随 Livecell 亮暗主题切换。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartTheme {
    #[default]
    Auto,
    Light,
    Dark,
}

impl ChartTheme {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// 一条常规数值序列（折线、柱状、面积、饼/环、漏斗、网格热力图共用）。
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSeries {
    label: String,
    points: Vec<f64>,
    color: Option<String>,
    smooth: bool,
    area: bool,
    stack: Option<String>,
    connect_nulls: bool,
}

impl ChartSeries {
    pub fn new(label: impl Into<String>, points: impl IntoIterator<Item = f64>) -> Self {
        Self {
            label: label.into(),
            points: points.into_iter().collect(),
            color: None,
            smooth: false,
            area: false,
            stack: None,
            connect_nulls: false,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color_variable(color).to_string());
        self
    }

    pub fn css_color(mut self, color: &str) -> Self {
        self.color = custom_color(color);
        self
    }

    pub fn smooth(mut self) -> Self {
        self.smooth = true;
        self
    }

    pub fn area(mut self) -> Self {
        self.area = true;
        self
    }

    pub fn stack(mut self, group: impl Into<String>) -> Self {
        let g = group.into();
        self.stack = (!g.is_empty()).then_some(g);
        self
    }

    pub fn connect_nulls(mut self) -> Self {
        self.connect_nulls = true;
        self
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn points(&self) -> &[f64] {
        &self.points
    }

    pub fn color_value(&self) -> Option<&str> {
        self.color.as_deref()
    }

    pub(crate) fn is_smooth(&self) -> bool {
        self.smooth
    }

    pub(crate) fn is_area(&self) -> bool {
        self.area
    }

    pub(crate) fn stack_name(&self) -> Option<&str> {
        self.stack.as_deref()
    }

    pub(crate) fn connects_nulls(&self) -> bool {
        self.connect_nulls
    }

    /// 扇区与漏斗合计值：仅累加有限正数。
    pub fn total(&self) -> f64 {
        self.points
            .iter()
            .filter(|v| v.is_finite() && **v > 0.0)
            .sum()
    }
}
