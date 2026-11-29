//! 高级分析图谱数据模型：桑基节点与流量边、箱线五数概括（含原始样本自动分位数计算）以及二维散点。

use crate::sdui::schema::Color;
use crate::sdui::widgets::color::{color_variable, custom_color};

/// 桑基图节点：`id` 用于边引用，`label` 为展示名称，可选 `column` 固定层级深度。
#[derive(Clone, Debug, PartialEq)]
pub struct SankeyNode {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) column: Option<usize>,
    pub(crate) color: Option<String>,
}

impl SankeyNode {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            column: None,
            color: None,
        }
    }

    pub fn column(mut self, column: usize) -> Self {
        self.column = Some(column);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color_variable(color).to_string());
        self
    }

    pub fn css_color(mut self, color: &str) -> Self {
        self.color = custom_color(color);
        self
    }
}

/// 桑基图有向流量边。
#[derive(Clone, Debug, PartialEq)]
pub struct SankeyLink {
    pub(crate) source: String,
    pub(crate) target: String,
    pub(crate) value: f64,
}

impl SankeyLink {
    pub fn new(source: impl Into<String>, target: impl Into<String>, value: f64) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            value,
        }
    }
}

/// 单个箱线图分组的五数概括与可选离群点。
#[derive(Clone, Debug, PartialEq)]
pub struct BoxplotGroup {
    pub(crate) label: String,
    pub(crate) min: f64,
    pub(crate) q1: f64,
    pub(crate) median: f64,
    pub(crate) q3: f64,
    pub(crate) max: f64,
    pub(crate) outliers: Vec<f64>,
    pub(crate) color: Option<String>,
}

impl BoxplotGroup {
    pub fn new(
        label: impl Into<String>,
        min: f64,
        q1: f64,
        median: f64,
        q3: f64,
        max: f64,
    ) -> Self {
        Self {
            label: label.into(),
            min,
            q1,
            median,
            q3,
            max,
            outliers: Vec::new(),
            color: None,
        }
    }

    /// 从原始样本自动按线性插值计算 Q1 / 中位数 / Q3，并以 1.5 * IQR 规则分离离群点。
    pub fn from_samples(label: impl Into<String>, samples: &[f64]) -> Option<Self> {
        let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
        if sorted.is_empty() {
            return None;
        }
        sorted.sort_by(f64::total_cmp);
        let q1 = quantile(&sorted, 0.25);
        let median = quantile(&sorted, 0.5);
        let q3 = quantile(&sorted, 0.75);
        let iqr = (q3 - q1).max(0.0);
        let lo_fence = q1 - 1.5 * iqr;
        let hi_fence = q3 + 1.5 * iqr;
        let mut outliers = Vec::new();
        let mut w_min = q1;
        let mut w_max = q3;
        let mut seen = false;
        for &v in &sorted {
            if v < lo_fence || v > hi_fence {
                outliers.push(v);
            } else if !seen {
                w_min = v;
                w_max = v;
                seen = true;
            } else {
                w_min = w_min.min(v);
                w_max = w_max.max(v);
            }
        }
        Some(Self {
            label: label.into(),
            min: w_min,
            q1,
            median,
            q3,
            max: w_max,
            outliers,
            color: None,
        })
    }

    pub fn outliers(mut self, outliers: impl IntoIterator<Item = f64>) -> Self {
        self.outliers = outliers.into_iter().filter(|v| v.is_finite()).collect();
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color_variable(color).to_string());
        self
    }

    pub fn css_color(mut self, color: &str) -> Self {
        self.color = custom_color(color);
        self
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.min.is_finite()
            && self.q1.is_finite()
            && self.median.is_finite()
            && self.q3.is_finite()
            && self.max.is_finite()
    }

    pub(crate) fn sorted_five(&self) -> [f64; 5] {
        let mut vals = [self.min, self.q1, self.median, self.q3, self.max];
        vals.sort_by(f64::total_cmp);
        vals
    }
}

fn quantile(sorted: &[f64], p: f64) -> f64 {
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = p * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// 单个二维散点或气泡点。
#[derive(Clone, Debug, PartialEq)]
pub struct ScatterPoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) weight: Option<f64>,
    pub(crate) label: Option<String>,
}

impl ScatterPoint {
    pub fn new(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            weight: None,
            label: None,
        }
    }

    pub fn weight(mut self, weight: f64) -> Self {
        self.weight = weight.is_finite().then_some(weight);
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        let text = label.into();
        self.label = (!text.is_empty()).then_some(text);
        self
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// 一组二维散点序列。
#[derive(Clone, Debug, PartialEq)]
pub struct ScatterSeries {
    pub(crate) label: String,
    pub(crate) points: Vec<ScatterPoint>,
    pub(crate) color: Option<String>,
}

impl ScatterSeries {
    pub fn new(label: impl Into<String>, points: impl IntoIterator<Item = ScatterPoint>) -> Self {
        Self {
            label: label.into(),
            points: points.into_iter().collect(),
            color: None,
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

    pub fn label(&self) -> &str {
        &self.label
    }
}
