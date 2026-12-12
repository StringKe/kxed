//! Progress：线形、环形与仪表盘进度；`RingProgress` 与 `SemiCircleProgress` 是多段环形与半圆形。
//! 百分比在服务端夹进 `0..=100` 后才写进 style、SVG 与 aria，越界与非有限输入不会画出溢出的条，读屏读到的 `aria-valuenow` 与图形一致。

mod ring;
mod semi_circle;
mod svg;
#[cfg(test)]
mod tests;

pub use ring::{RingProgress, RingSection};
pub use semi_circle::{SemiCircleLabelPosition, SemiCircleOrientation, SemiCircleProgress};

use super::{clamp_percent, progress_style};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, Size};
use crate::sdui::widgets::svg_number;
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

/// 分段条最多段数，再多就退化成看不清的细线。
const MAX_STEPS: u8 = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressKind {
    #[default]
    Line,
    Circle,
    /// 底部留缺口的环。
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

/// 多段线形进度中的一段。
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
    size: Closure<Size>,
}

impl Progress {
    pub fn make(percent: impl IntoClosure<f64>) -> Self {
        Self {
            kind: ProgressKind::Line,
            percent: percent.into_closure(),
            label: crate::sdui::i18n::msg("sdui-progress"),
            status: None,
            color: None,
            format: None,
            show_info: true,
            steps: 0,
            sections: Vec::new(),
            size: Closure::value(Size::Md),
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
    pub fn without_info(mut self) -> Self {
        self.show_info = false;
        self
    }

    /// 线形条分成若干格。夹在 `1..=50`。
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

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 多段时各段的已夹宽度；总和不超过 100。
    fn section_widths(&self, ctx: &ClosureCtx<'_>) -> Vec<(f64, &Section)> {
        let mut used = 0.0;
        self.sections
            .iter()
            .map(|section| {
                let width = clamp_percent(section.value.get(ctx)).min(100.0 - used);
                used += width;
                (width, section)
            })
            .collect()
    }

    fn render_line(&self, percent: f64, widths: &[(f64, &Section)], sink: &mut RenderSink<'_>) {
        let class = if widths.is_empty() && self.steps > 0 {
            "kxed-progress-track kxed-progress-steps"
        } else {
            "kxed-progress-track"
        };
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if !widths.is_empty() {
                for (width, section) in widths {
                    render_bar(*width, Some(section.color), s);
                }
            } else if self.steps > 0 {
                let filled = ((percent / 100.0) * f64::from(self.steps)).round() as u8;
                for step in 1..=self.steps {
                    let is_filled = (step <= filled).then_some("");
                    crate::view! {
                        <span class="kxed-progress-step" data-filled=is_filled></span>
                    }
                    .render_to(s);
                }
            } else {
                render_bar(percent, None, s);
            }
        });
        crate::view! {
            <div class={class}>{body}</div>
        }
        .render_to(sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let widths = self.section_widths(ctx);
        let percent = if widths.is_empty() {
            clamp_percent(self.percent.get(ctx))
        } else {
            widths.iter().map(|(width, _)| width).sum()
        };
        let status = match &self.status {
            Some(status) => status.get(ctx),
            None if percent >= 100.0 => ProgressStatus::Success,
            None => ProgressStatus::Normal,
        };
        let color = self
            .color
            .as_ref()
            .map_or_else(|| status.color(), |color| color.get(ctx));
        let text = match &self.format {
            Some(format) => format.get(ctx),
            None if !widths.is_empty() => widths
                .iter()
                .map(|(width, section)| format!("{} {}%", section.label, svg_number(*width)))
                .collect::<Vec<_>>()
                .join(", "),
            None => format!("{}%", svg_number(percent)),
        };
        let mut attrs = AttrBag::new()
            .class("kxed-progress")
            .class(color.class())
            .data("kind", kind_token(self.kind))
            .data("status", status.token())
            .role("progressbar")
            .aria("label", self.label.get(ctx))
            .aria("valuemin", "0")
            .aria("valuemax", "100")
            .aria("valuenow", svg_number(percent))
            .aria("valuetext", text.clone());
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data(Size::DATA, size);
        }
        let graphic = Lazy::new(|s: &mut RenderSink<'_>| match self.kind {
            ProgressKind::Line => self.render_line(percent, &widths, s),
            kind => svg::render_dial(kind == ProgressKind::Dashboard, percent, s),
        });
        let text_ref = text.as_str();
        crate::view! {
            <div ..attrs>
                {graphic}
                @if self.show_info {
                    <span class="kxed-progress-info" aria-hidden="true">{text_ref}</span>
                }
            </div>
        }
        .render_to(sink);
        push_style(sink, progress_style());
    }
}

fn render_bar(width: f64, color: Option<Color>, sink: &mut RenderSink<'_>) {
    let class = match color {
        Some(color) => format!("kxed-progress-bar {}", color.class()),
        None => "kxed-progress-bar".to_owned(),
    };
    let style = format!("--kxed-progress:{}%", svg_number(width));
    crate::view! {
        <span class={class.as_str()} style={style.as_str()}></span>
    }
    .render_to(sink);
}

crate::sdui::schema::impl_schema_render!(Progress);

const fn kind_token(kind: ProgressKind) -> &'static str {
    match kind {
        ProgressKind::Line => "line",
        ProgressKind::Circle => "circle",
        ProgressKind::Dashboard => "dashboard",
    }
}
