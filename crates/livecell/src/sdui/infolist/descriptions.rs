//! Descriptions 形态：容器外观、label 在值左侧的横排、尺寸、按断点的列数与 label 宽度。全部是 `<dl>` 上的 class、data 属性与 CSS 变量，条目 DOM 不变；没用到任何一项时连样式表都不带。

use super::component::Infolist;
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Size, Surface};
use crate::sdui::table::TableDensity;
use crate::sdui::widgets::css_length;
use crate::sdui::{AttrBag, AttrBagExt};

/// label 与值的相对位置。`Vertical` 是 label 在值上方，也是 Infolist 的默认排版。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DescriptionsLayout {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Default)]
pub(super) struct Descriptions {
    surface: Option<Closure<Surface>>,
    layout: DescriptionsLayout,
    size: Option<Closure<Size>>,
    density: Option<TableDensity>,
    pub(super) columns: GridColumns,
    label_width: Option<Closure<String>>,
}

impl Descriptions {
    /// 把形态写到 `<dl>` 的属性包上，返回是否需要 descriptions 样式表。
    pub(super) fn apply(&self, mut list: AttrBag, ctx: &ClosureCtx<'_>) -> (AttrBag, bool) {
        let surface = self
            .surface
            .as_ref()
            .map_or(Surface::Auto, |surface| surface.get(ctx));
        let cells = matches!(surface, Surface::Card | Surface::Filled);
        let mut styled = cells;
        let mut mark = |list: AttrBag, class: &str| {
            styled = true;
            list.class(class)
        };
        if self.layout == DescriptionsLayout::Horizontal {
            list = mark(list, "kxed-infolist-horizontal");
        }
        let mut declarations = self.columns.declarations(ctx);
        if !declarations.is_empty() {
            list = mark(list, "kxed-infolist-columns");
        }
        if cells {
            list = list.data("density", self.density.unwrap_or_default().as_str());
        }
        if let Some(token) = self
            .size
            .as_ref()
            .and_then(|size| size.get(ctx).data_value())
        {
            styled = true;
            list = list.data(Size::DATA, token);
        }
        list = list.data(Surface::DATA, surface.name());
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
    /// 容器外观，缺省 `Surface::Auto`：最外层是带内边距的卡片，嵌在其他容器里无外框；`Card` 画外框与单元格线，`Filled` 只给 label 列浅底，`Plain` 没有任何线条。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.descriptions.surface = Some(surface.into_closure());
        self
    }

    /// label 在值左侧，宽度由同列最长的 label 决定，封顶 12rem；要固定宽度用 `label_width`。
    pub fn horizontal(self) -> Self {
        self.layout(DescriptionsLayout::Horizontal)
    }

    pub fn layout(mut self, layout: DescriptionsLayout) -> Self {
        self.descriptions.layout = layout;
        self
    }

    /// 字号与行高档位，缺省 `Size::Sm`；带边框格子的疏密用 `density`。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.descriptions.size = Some(size.into_closure());
        self
    }

    /// 带边框格子的内边距，与 Table、List 同一组三档，缺省 `TableDensity::Middle`。
    pub fn density(mut self, density: TableDensity) -> Self {
        self.descriptions.density = Some(density);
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

pub(super) fn descriptions_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/descriptions.css")
}
