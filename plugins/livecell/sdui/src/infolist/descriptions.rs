//! Descriptions 形态：边框、label 在值左侧的横排、尺寸、按断点的列数与 label 宽度。
//! 全部是 `<dl>` 上的 class、data 属性与 CSS 变量，条目 DOM 不变；没用到任何一项时连样式表都不带。

use super::component::Infolist;
use crate::layouts::GridColumns;
use crate::pagination::markup::size_attr;
use crate::schema::{Closure, ClosureCtx, IntoClosure, Size};
use crate::table::TableDensity;
use crate::widgets::css_length;
use crate::HtmlDl;

/// label 与值的相对位置。`Vertical` 是 label 在值上方，也是 Infolist 的默认排版。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DescriptionsLayout {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Default)]
pub(super) struct Descriptions {
    bordered: bool,
    layout: DescriptionsLayout,
    size: Option<Size>,
    columns: GridColumns,
    label_width: Option<Closure<String>>,
}

impl Descriptions {
    /// 把形态写到 `<dl>` 上，返回是否需要 descriptions 样式表。
    pub(super) fn apply(&self, mut list: HtmlDl, ctx: &ClosureCtx<'_>) -> (HtmlDl, bool) {
        let mut styled = false;
        let mut mark = |list: HtmlDl, class: &str| {
            styled = true;
            list.class(class)
        };
        if self.bordered {
            list = mark(list, "kxed-infolist-bordered");
        }
        if self.layout == DescriptionsLayout::Horizontal {
            list = mark(list, "kxed-infolist-horizontal");
        }
        let mut declarations = self.columns.declarations(ctx);
        if !declarations.is_empty() {
            list = mark(list, "kxed-infolist-columns");
        }
        let size = self.size.unwrap_or(Size::Md);
        if let Some(token) = size_attr(size) {
            styled = true;
            list = list.data("kxed-size", token);
        }
        if self.bordered {
            list = list.data("density", density(size).as_str());
        }
        // 宽度走白名单，任意字符串进 style 属性会变成 CSS 注入口。
        let width = self.label_width.as_ref().map(|width| width.get(ctx));
        if let Some(width) = width.as_deref().and_then(css_length) {
            declarations.push(format!("--kxed-infolist-label-width:{width}"));
            styled = true;
        }
        if !declarations.is_empty() {
            list = list.attr("style", declarations.join(";"));
        }
        (list, styled)
    }
}

impl Infolist {
    /// 表格式边框：每个条目是一个带边框的格子。
    pub fn bordered(mut self) -> Self {
        self.descriptions.bordered = true;
        self
    }

    /// label 在值左侧，宽度由 `label_width` 决定。
    pub fn horizontal(self) -> Self {
        self.layout(DescriptionsLayout::Horizontal)
    }

    pub fn layout(mut self, layout: DescriptionsLayout) -> Self {
        self.descriptions.layout = layout;
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.descriptions.size = Some(size);
        self
    }

    /// 横排时 label 列的宽度，只接受带单位的 CSS 长度，例如 `10rem`、`30%`。
    pub fn label_width(mut self, width: impl IntoClosure<String>) -> Self {
        self.descriptions.label_width = Some(width.into_closure());
        self
    }

    pub fn columns(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.descriptions.columns.base = Some(columns.into_closure());
        self
    }

    pub fn columns_sm(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.descriptions.columns.small = Some(columns.into_closure());
        self
    }

    pub fn columns_md(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.descriptions.columns.medium = Some(columns.into_closure());
        self
    }

    pub fn columns_lg(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.descriptions.columns.large = Some(columns.into_closure());
        self
    }
}

pub(super) fn descriptions_style() -> crate::Style {
    crate::style!(file: "assets/descriptions.css")
}

/// 带边框的格子按 Ant Descriptions 的三档留白换算成表格密度：缺省是 middle，sm 是 small，lg 是 default。
const fn density(size: Size) -> TableDensity {
    match size {
        Size::Xs | Size::Sm => TableDensity::Small,
        Size::Md => TableDensity::Middle,
        Size::Lg => TableDensity::Default,
    }
}
