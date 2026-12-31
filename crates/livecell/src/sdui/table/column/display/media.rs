//! 图片列与颜色列：展示型列的视觉取值渲染。

use crate::sdui::display::render_empty;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::table::column::TableColumn;
use crate::sdui::table::column::builders::{column_common_builders, column_link_builders};
use crate::sdui::table::column::chrome::Column;
use crate::sdui::table::column::prepared::PreparedColumn;
use crate::sdui::value::css_color;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink};

/// 图片列。取值默认就是图片地址，`src` 覆盖这条规则。
pub struct ImageColumn {
    column: Column,
    src: Option<Closure<String>>,
    alt: Option<Closure<String>>,
    width: Option<u32>,
    height: Option<u32>,
}

impl ImageColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            src: None,
            alt: None,
            width: None,
            height: None,
        }
    }

    pub fn src(mut self, src: impl IntoClosure<String>) -> Self {
        self.src = Some(src.into_closure());
        self
    }

    pub fn alt(mut self, alt: impl IntoClosure<String>) -> Self {
        self.alt = Some(alt.into_closure());
        self
    }

    pub fn dimensions(mut self, width: u32, height: u32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }
}

impl TableColumn for ImageColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn shows_thumbnail(&self) -> bool {
        true
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let source = match &self.src {
            Some(src) => src.get(cell.ctx()),
            None => cell.state(),
        };
        // src 与 href 是同一类外发地址，走同一道 scheme 白名单；被拒时只留 alt 文本。
        if source.is_empty() || !crate::sdui::url::is_safe_href(&source) {
            if cell.render_empty_link("", sink) {
                return;
            }
            render_empty(&cell.column().placeholder.get(cell.ctx()), sink);
            return;
        }
        let alt = match &self.alt {
            Some(alt) => alt.get(cell.ctx()),
            None => cell.column().header_label(cell.ctx()),
        };
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let mut attrs = AttrBag::new()
                    .attr("src", &source)
                    .attr("alt", &alt)
                    .attr("loading", "lazy");
                if let Some(width) = self.width {
                    attrs = attrs.attr("width", width.to_string());
                }
                if let Some(height) = self.height {
                    attrs = attrs.attr("height", height.to_string());
                }
                sink.render(crate::view! {
                    <img ..&attrs>
                });
            }),
            sink,
        );
    }
}

/// 颜色列：把取值渲染成色块。只有能安全写进 inline style 的颜色才上色。
pub struct ColorColumn {
    column: Column,
    color: Option<Closure<String>>,
    show_value: bool,
}

impl ColorColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            color: None,
            show_value: false,
        }
    }

    pub fn color(mut self, color: impl IntoClosure<String>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    /// 在色块里同时显示颜色文本。
    pub fn with_value(mut self) -> Self {
        self.show_value = true;
        self
    }
}

impl TableColumn for ColorColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let raw = match &self.color {
            Some(color) => color.get(cell.ctx()),
            None => cell.state(),
        };
        let Some(color) = css_color(&raw) else {
            if !cell.render_empty_link(&cell.state(), sink) {
                sink.buf.push_escaped(&cell.text());
            }
            return;
        };
        let attrs = AttrBag::new()
            .class(ElementKind::TAG.default_classes())
            .class(ElementKind::TABLE_SWATCH.default_classes())
            .attr("style", format!("background:{color}"))
            .role("img")
            .aria("label", color);
        let show = self.show_value;
        sink.render(crate::view! {
            <span ..&attrs>
                @if show {
                    {color}
                }
            </span>
        });
    }
}

column_common_builders!(ImageColumn);
column_common_builders!(ColorColumn);
column_link_builders!(ImageColumn);
