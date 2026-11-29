//! 页面热力图叠加层的数据模型、安全底图地址过滤与前端载荷结构。

use serde::Serialize;

const DEFAULT_SANDBOX: &str = "allow-same-origin";

/// 热力图叠加层视图模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeatmapOverlayMode {
    #[default]
    Click,
    Reach,
}

/// 点击热力图色带。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeatmapPalette {
    #[default]
    Thermal,
    Red,
    CoolWarm,
}

/// 单个页面点击热点坐标与命中次数。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HeatmapPoint {
    pub x: f64,
    pub y: f64,
    pub count: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl HeatmapPoint {
    pub fn new(x: f64, y: f64, count: f64) -> Self {
        Self {
            x,
            y,
            count,
            label: None,
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        let text = label.into();
        self.label = (!text.is_empty()).then_some(text);
        self
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.count.is_finite() && self.count > 0.0
    }
}

/// 单段页面纵向滚动触达统计（`rate` 范围为 `0.0..=100.0`）。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReachSegment {
    pub from_y: f64,
    pub to_y: f64,
    pub rate: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl ReachSegment {
    pub fn new(from_y: f64, to_y: f64, rate: f64) -> Self {
        Self {
            from_y,
            to_y,
            rate,
            label: None,
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        let text = label.into();
        self.label = (!text.is_empty()).then_some(text);
        self
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.from_y.is_finite() && self.to_y.is_finite() && self.rate.is_finite()
    }
}

/// 热力图底层舞台承载方式：空白坐标网格、受控沙箱 `iframe` 或页面截图底图。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HeatmapBackdrop {
    #[default]
    Blank,
    Iframe {
        src: String,
        sandbox: Option<String>,
        title: Option<String>,
    },
    Image {
        src: String,
        alt: String,
    },
}

impl HeatmapBackdrop {
    pub fn iframe(src: impl Into<String>) -> Self {
        Self::Iframe {
            src: src.into(),
            sandbox: Some(DEFAULT_SANDBOX.to_string()),
            title: None,
        }
    }

    pub fn image(src: impl Into<String>, alt: impl Into<String>) -> Self {
        Self::Image {
            src: src.into(),
            alt: alt.into(),
        }
    }

    pub(super) fn to_payload(&self) -> BackdropPayload {
        match self {
            Self::Blank => BackdropPayload::Blank,
            Self::Iframe {
                src,
                sandbox,
                title,
            } => {
                if is_safe_backdrop_url(src) {
                    BackdropPayload::Iframe {
                        src: src.clone(),
                        sandbox: sandbox
                            .clone()
                            .unwrap_or_else(|| DEFAULT_SANDBOX.to_string()),
                        title: title.clone(),
                    }
                } else {
                    BackdropPayload::Blank
                }
            }
            Self::Image { src, alt } => {
                if is_safe_backdrop_url(src) {
                    BackdropPayload::Image {
                        src: src.clone(),
                        alt: alt.clone(),
                    }
                } else {
                    BackdropPayload::Blank
                }
            }
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum BackdropPayload {
    Blank,
    Iframe {
        src: String,
        sandbox: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Image {
        src: String,
        alt: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OverlayPayload {
    pub(super) mode: HeatmapOverlayMode,
    pub(super) viewport_width: u32,
    pub(super) viewport_height: u32,
    pub(super) palette: HeatmapPalette,
    pub(super) radius: f64,
    pub(super) opacity: f64,
    pub(super) show_controls: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fold_y: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) on_point_click: Option<String>,
    pub(super) backdrop: BackdropPayload,
    pub(super) points: Vec<HeatmapPoint>,
    pub(super) segments: Vec<ReachSegment>,
}

/// 仅放行同源相对路径或 HTTPS 地址，拒绝 `javascript:`、`data:` 与协议相对 `//` 地址。
pub(crate) fn is_safe_backdrop_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    (trimmed.starts_with('/') && !trimmed.starts_with("//")) || trimmed.starts_with("https://")
}
