//! Progress：线形、环形与仪表盘进度，对标 Ant Progress；`RingProgress` 与 `SemiCircleProgress` 对标 Mantine。
//! 百分比在服务端夹进 `0..=100` 后才写进 style、SVG 与 aria，越界与非有限输入不会画出溢出的条，
//! 读屏读到的 `aria-valuenow` 与图形一致。

mod ring;
mod semi_circle;
mod svg;
#[cfg(test)]
mod tests;

pub use ring::{RingProgress, RingSection};
pub use semi_circle::{SemiCircleLabelPosition, SemiCircleOrientation, SemiCircleProgress};

use super::{clamp_percent, progress_style};
use crate::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, Size};
use crate::widget::svg_number;
use crate::{Html, HtmlDiv, HtmlSpan, ToHtml};

/// 分段条最多段数，再多就退化成看不清的细线。
const MAX_STEPS: u8 = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressKind {
    #[default]
    Line,
    Circle,
    /// 底部留缺口的环，对标 Ant `type="dashboard"`。
    Dashboard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressStatus {
    #[default]
    Normal,
    /// 进行中，线形条带流动动画。
    Active,
    Success,
    Exception,
}

impl ProgressStatus {
    const fn token(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Active => "active",
            Self::Success => "success",
            Self::Exception => "exception",
        }
    }

    const fn color(self) -> Color {
        match self {
            Self::Normal | Self::Active => Color::Primary,
            Self::Success => Color::Success,
            Self::Exception => Color::Danger,
        }
    }
}

/// 多段线形进度中的一段，对标 Mantine `Progress.Section`。
#[derive(Clone)]
struct Section {
    value: Closure<f64>,
    color: Color,
    label: String,
}

pub struct Progress {
    kind: ProgressKind,
    percent: Closure<f64>,
    label: Closure<String>,
    status: Option<Closure<ProgressStatus>>,
    color: Option<Closure<Color>>,
    format: Option<Closure<String>>,
    show_info: bool,
    steps: u8,
    sections: Vec<Section>,
    size: Size,
}

impl Progress {
    pub fn make(percent: impl IntoClosure<f64>) -> Self {
        Self {
            kind: ProgressKind::Line,
            percent: percent.into_closure(),
            label: Closure::value("Progress".to_string()),
            status: None,
            color: None,
            format: None,
            show_info: true,
            steps: 0,
            sections: Vec::new(),
            size: Size::Medium,
        }
    }

    pub fn circle(percent: impl IntoClosure<f64>) -> Self {
        Self::make(percent).kind(ProgressKind::Circle)
    }

    pub fn dashboard(percent: impl IntoClosure<f64>) -> Self {
        Self::make(percent).kind(ProgressKind::Dashboard)
    }

    pub fn kind(mut self, kind: ProgressKind) -> Self {
        self.kind = kind;
        self
    }

    /// 可访问名，默认 `Progress`。一页多个进度时应给出能区分它们的名字。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 状态，缺省时满 100 视为 `Success`，否则 `Normal`。
    pub fn status(mut self, status: impl IntoClosure<ProgressStatus>) -> Self {
        self.status = Some(status.into_closure());
        self
    }

    /// 覆盖状态色。
    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    /// 读数文字，同时是 `aria-valuetext`。默认是夹过的百分比加 `%`。
    pub fn format(mut self, format: impl IntoClosure<String>) -> Self {
        self.format = Some(format.into_closure());
        self
    }

    /// 不显示读数文字；`aria-valuetext` 仍然输出。
    pub fn hide_info(mut self) -> Self {
        self.show_info = false;
        self
    }

    /// 线形条分成若干格，对标 Ant `steps`。夹在 `1..=50`。
    pub fn steps(mut self, steps: u8) -> Self {
        self.steps = steps.clamp(1, MAX_STEPS);
        self
    }

    /// 追加一段多段线形进度。各段依次排开，累计超过 100 的部分被截掉。
    pub fn section(
        mut self,
        value: impl IntoClosure<f64>,
        color: Color,
        label: impl Into<String>,
    ) -> Self {
        self.sections.push(Section {
            value: value.into_closure(),
            color,
            label: label.into(),
        });
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    /// 多段时各段的已夹宽度；总和不超过 100。
    fn section_widths(&self, context: &ClosureCtx<'_>) -> Vec<(f64, &Section)> {
        let mut used = 0.0;
        self.sections
            .iter()
            .map(|section| {
                let width = clamp_percent(section.value.get(context)).min(100.0 - used);
                used += width;
                (width, section)
            })
            .collect()
    }

    fn line(&self, percent: f64, widths: &[(f64, &Section)]) -> Html {
        let track = HtmlDiv::new().class("kxed-progress-track");
        let track = if !widths.is_empty() {
            track.children(
                widths
                    .iter()
                    .map(|(width, section)| bar(*width, Some(section.color))),
            )
        } else if self.steps > 0 {
            let filled = ((percent / 100.0) * f64::from(self.steps)).round() as u8;
            track
                .class("kxed-progress-steps")
                .children((1..=self.steps).map(|step| {
                    let block = HtmlSpan::new().class("kxed-progress-step");
                    if step <= filled {
                        block.data("filled", "").to_html()
                    } else {
                        block.to_html()
                    }
                }))
        } else {
            track.child(bar(percent, None))
        };
        track.to_html()
    }
}

fn bar(width: f64, color: Option<Color>) -> Html {
    let mut bar = HtmlSpan::new()
        .class("kxed-progress-bar")
        .attr("style", format!("--kxed-progress:{}%", svg_number(width)));
    if let Some(color) = color {
        bar = bar.class(color.class());
    }
    bar.to_html()
}

impl SchemaComponent for Progress {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let widths = self.section_widths(context);
        let percent = if widths.is_empty() {
            clamp_percent(self.percent.get(context))
        } else {
            widths.iter().map(|(width, _)| width).sum()
        };
        let status = match &self.status {
            Some(status) => status.get(context),
            None if percent >= 100.0 => ProgressStatus::Success,
            None => ProgressStatus::Normal,
        };
        let color = self
            .color
            .as_ref()
            .map_or_else(|| status.color(), |color| color.get(context));
        let text = match &self.format {
            Some(format) => format.get(context),
            None if !widths.is_empty() => widths
                .iter()
                .map(|(width, section)| format!("{} {}%", section.label, svg_number(*width)))
                .collect::<Vec<_>>()
                .join(", "),
            None => format!("{}%", svg_number(percent)),
        };
        let figure = match self.kind {
            ProgressKind::Line => self.line(percent, &widths),
            kind => svg::dial(kind == ProgressKind::Dashboard, percent),
        };
        let mut root = HtmlDiv::new()
            .class("kxed-progress")
            .class(color.class())
            .data("kind", kind_token(self.kind))
            .data("status", status.token())
            .data("size", size_token(self.size))
            .role("progressbar")
            .aria("label", self.label.get(context))
            .aria("valuemin", "0")
            .aria("valuemax", "100")
            .aria("valuenow", svg_number(percent))
            .aria("valuetext", text.clone())
            .child(figure);
        if self.show_info {
            root = root.child(
                HtmlSpan::new()
                    .class("kxed-progress-info")
                    .aria("hidden", "true")
                    .child(Html::text(&text)),
            );
        }
        root.to_html().style(progress_style())
    }
}

const fn kind_token(kind: ProgressKind) -> &'static str {
    match kind {
        ProgressKind::Line => "line",
        ProgressKind::Circle => "circle",
        ProgressKind::Dashboard => "dashboard",
    }
}

pub(super) const fn size_token(size: Size) -> &'static str {
    match size {
        Size::Small => "sm",
        Size::Medium => "md",
        Size::Large => "lg",
    }
}
