//! RingProgress：多段环形进度，环心可放任意内容。整张图以 `role="img"` 加一句汇总文字暴露给读屏，各段的名字与夹过的百分比都在里面，不需要读者去看颜色。

use super::svg::{root_attrs, Ring};
use crate::sdui::feedback::{clamp_percent, progress_style};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, Size};
use crate::sdui::widgets::svg_number;
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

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
    center: Option<Closure<PreEscaped<String>>>,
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

    /// 环心内容，例如一个图标。缺省写各段合计的百分比，环心不留空；它是可见内容，读屏另有汇总文字，要留空时传 `PreEscaped(String::new())`。
    pub fn center(mut self, center: impl IntoClosure<PreEscaped<String>>) -> Self {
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

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let ring = Ring::new(f64::from(self.thickness), 0.0);
        let mut svg_attrs = root_attrs()
            .class("kxed-ring-progress-svg")
            .attr("stroke-width", svg_number(f64::from(self.thickness)));
        if self.round_caps {
            svg_attrs = svg_attrs.attr("stroke-linecap", "round");
        }
        let sections = self.sections.get(ctx);
        let mut used = 0.0;
        let mut arcs = Vec::new();
        let mut summary = Vec::new();
        for section in sections {
            let length = clamp_percent(section.value).min(100.0 - used);
            summary.push(format!("{} {}%", section.label, svg_number(length)));
            if length > 0.0 {
                arcs.push((used, length, section.color));
            }
            used += length;
        }
        let label = self.label.get(ctx);
        let summary = if summary.is_empty() {
            label
        } else {
            format!("{label}: {}", summary.join(", "))
        };
        let mut attrs = AttrBag::new()
            .class("kxed-ring-progress")
            .role("img")
            .aria("label", summary);
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data(Size::DATA, size);
        }
        let svg_arcs = Lazy::new(|s2: &mut RenderSink<'_>| {
            ring.render_arc(0.0, 100.0, "kxed-progress-rail", s2);
            for &(start, length, color) in &arcs {
                ring.render_arc(
                    start,
                    length,
                    &format!("kxed-progress-arc {}", color.class()),
                    s2,
                );
            }
        });
        let center_html = self.center.as_ref().map(|center| center.get(ctx));
        let default_center = (center_html.is_none() && used > 0.0)
            .then(|| format!("{}%", svg_number(used)));
        let default_center_ref = default_center.as_deref();
        crate::view! {
            <div ..attrs>
                <svg ..svg_attrs>{svg_arcs}</svg>
                <div class="kxed-ring-progress-center" aria-hidden="true">
                    @if let Some(ref html) = center_html {
                        {PreEscaped(html.0.as_str())}
                    } else if let Some(pct) = default_center_ref {
                        {pct}
                    }
                </div>
            </div>
        }
        .render_to(sink);
        push_style(sink, progress_style());
    }
}

crate::sdui::schema::impl_schema_render!(RingProgress);
