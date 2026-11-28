//! RingProgress：多段环形进度，环心可放任意内容。整张图以 `role="img"` 加一句汇总文字暴露给读屏，各段的名字与夹过的百分比都在里面，不需要读者去看颜色。

use super::svg::{root, Ring};
use crate::sdui::feedback::{clamp_percent, progress_style};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, Size};
use crate::sdui::widgets::svg_number;
use crate::sdui::{Html, HtmlDiv, ToHtml};

/// 线宽上限（viewBox 单位）。超过半径的一半，环心就没有地方放标签了。
const MAX_THICKNESS: u8 = 25;

/// 环上的一段。取值是百分比，渲染时夹进剩余的环长。
#[derive(Clone, Debug, PartialEq)]
pub struct RingSection {
    pub value: f64,
    pub color: Color,
    pub label: String,
}

impl RingSection {
    pub fn new(value: f64, color: Color, label: impl Into<String>) -> Self {
        Self {
            value,
            color,
            label: label.into(),
        }
    }
}

pub struct RingProgress {
    sections: Closure<Vec<RingSection>>,
    label: Closure<String>,
    center: Option<Closure<Html>>,
    thickness: u8,
    round_caps: bool,
    size: Closure<Size>,
}

impl RingProgress {
    pub fn make(sections: impl IntoIterator<Item = RingSection>) -> Self {
        Self::with_sections(Closure::value(sections.into_iter().collect()))
    }

    /// 各段按渲染上下文求值，例如从页面状态读出配额用量。
    pub fn with_sections(sections: Closure<Vec<RingSection>>) -> Self {
        Self {
            sections,
            label: crate::sdui::i18n::msg("sdui-progress"),
            center: None,
            thickness: 10,
            round_caps: false,
            size: Closure::value(Size::Md),
        }
    }

    /// 可访问名，汇总文字以它开头。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 环心内容，例如一个图标。缺省写各段合计的百分比，环心不留空；它是可见内容，读屏另有汇总文字，要留空时传 `Html::default()`。
    pub fn center(mut self, center: impl IntoClosure<Html>) -> Self {
        self.center = Some(center.into_closure());
        self
    }

    /// 线宽，viewBox 单位，夹在 `1..=25`。
    pub fn thickness(mut self, thickness: u8) -> Self {
        self.thickness = thickness.clamp(1, MAX_THICKNESS);
        self
    }

    pub fn round_caps(mut self) -> Self {
        self.round_caps = true;
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for RingProgress {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let ring = Ring::new(f64::from(self.thickness), 0.0);
        let mut svg = root()
            .class("kxed-ring-progress-svg")
            .attr("stroke-width", svg_number(f64::from(self.thickness)))
            .child(ring.arc(0.0, 100.0, "kxed-progress-rail"));
        if self.round_caps {
            svg = svg.attr("stroke-linecap", "round");
        }
        let mut used = 0.0;
        let mut summary = Vec::new();
        for section in self.sections.get(ctx) {
            let length = clamp_percent(section.value).min(100.0 - used);
            summary.push(format!("{} {}%", section.label, svg_number(length)));
            if length > 0.0 {
                svg = svg.child(ring.arc(
                    used,
                    length,
                    &format!("kxed-progress-arc {}", section.color.class()),
                ));
            }
            used += length;
        }
        let label = self.label.get(ctx);
        let summary = if summary.is_empty() {
            label
        } else {
            format!("{label}: {}", summary.join(", "))
        };
        let mut root = HtmlDiv::new()
            .class("kxed-ring-progress")
            .role("img")
            .aria("label", summary)
            .child(svg);
        if let Some(size) = self.size.get(ctx).data_value() {
            root = root.data(Size::DATA, size);
        }
        let center = match &self.center {
            Some(center) => center.get(ctx),
            None if used > 0.0 => Html::text(&format!("{}%", svg_number(used))),
            None => Html::default(),
        };
        root = root.child(
            HtmlDiv::new()
                .class("kxed-ring-progress-center")
                .aria("hidden", "true")
                .child(center),
        );
        root.to_html().style(progress_style())
    }
}
