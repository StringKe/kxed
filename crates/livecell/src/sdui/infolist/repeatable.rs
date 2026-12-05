//! 可重复 entry：对象数组的每一项嵌套一个子 Infolist，子 entry 以该项为求值根。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::decorate::EntryAlign;
use super::render::{entry_content, render_entry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, Surface};
use crate::sdui::{
    Html, HtmlDiv, HtmlDl, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};
use serde_json::Value;

/// 紧凑只读表格模式的列定义：表头文案、列宽、对齐方式与单元格只读 entry。
pub struct RepeatableColumn {
    label: Option<Closure<String>>,
    entry: Box<dyn InfolistEntry>,
    align: EntryAlign,
    width: Option<u16>,
}

impl RepeatableColumn {
    pub fn new(label: impl IntoClosure<String>, entry: impl InfolistEntry) -> Self {
        Self {
            label: Some(label.into_closure()),
            entry: Box::new(entry),
            align: EntryAlign::Start,
            width: None,
        }
    }

    pub fn from_entry(entry: impl InfolistEntry) -> Self {
        Self {
            label: None,
            entry: Box::new(entry),
            align: EntryAlign::Start,
            width: None,
        }
    }

    pub fn align(mut self, align: EntryAlign) -> Self {
        self.align = align;
        self
    }

    pub fn width_percent(mut self, percent: u16) -> Self {
        self.width = Some(percent.min(100));
        self
    }

    fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => self.entry.entry().label_text(ctx),
        }
    }

    fn header_style(&self) -> Option<String> {
        let mut declarations: Vec<String> = Vec::new();
        if let Some(align) = self.align.style() {
            declarations.push(align.to_string());
        }
        if let Some(width) = self.width {
            declarations.push(format!("width:{width}%"));
        }
        (!declarations.is_empty()).then(|| declarations.join(";"))
    }
}

/// 可重复条目：取值是数组时，每一项渲染成一个嵌套 `<dl>`，子 entry 的取值路径相对该项而不是外层记录；取值不是数组或数组为空时走空值占位。
pub struct RepeatableEntry {
    entry: Entry,
    entries: Vec<Box<dyn InfolistEntry>>,
    compact_columns: Vec<RepeatableColumn>,
    table: bool,
    compact: bool,
}

impl RepeatableEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            entries: Vec::new(),
            compact_columns: Vec::new(),
            table: false,
            compact: false,
        }
    }

    /// 每一项渲染成表格的一行，子 entry 的 label 是表头，适合字段少、条目多的明细（规格、流水、订单行）；表格占满整行，窄屏下每行堆叠成一张卡片，第一列是卡片标题，其余列带列名并排，不用横向滚动才能看到数量与结存。
    pub fn table(mut self) -> Self {
        self.table = true;
        self
    }

    /// 紧凑表格模式：按显式列定义渲染只读网格（表头、列宽、对齐与行内明细），适配阶梯奖励表、费率表与水单明细。
    pub fn compact_table(mut self, columns: impl IntoIterator<Item = RepeatableColumn>) -> Self {
        self.compact = true;
        self.compact_columns.extend(columns);
        self
    }

    fn render_compact_table(&self, items: &[Value], ctx: &ClosureCtx<'_>) -> Html {
        let head = self.compact_columns.iter().fold(
            HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes()),
            |row, column| {
                let mut cell = HtmlTh::new()
                    .class(ElementKind::TABLE_HEADER_CELL.default_classes())
                    .scope("col")
                    .child(Html::text(&column.label_text(ctx)));
                if let Some(style) = column.header_style() {
                    cell = cell.attr("style", style);
                }
                row.child(cell)
            },
        );
        let rows = items.iter().map(|item| {
            let item_ctx = ctx.for_record(item);
            self.compact_columns
                .iter()
                .enumerate()
                .fold(
                    HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes()),
                    |row, (index, column)| {
                        let mut cell = HtmlTd::new()
                            .class(ElementKind::TABLE_CELL.default_classes())
                            .data("label", column.label_text(ctx))
                            .child(entry_content(column.entry.as_ref(), &item_ctx));
                        if let Some(style) = column.align.style() {
                            cell = cell.attr("style", style);
                        }
                        if index == 0 {
                            cell = cell.data("stack-title", "");
                        }
                        row.child(cell)
                    },
                )
                .to_html()
        });
        let table = HtmlTable::new()
            .class(ElementKind::TABLE.default_classes())
            .class("kxed-infolist-compact-table")
            .data("density", "compact")
            .data("kxed-compact-table", "true")
            .data("stack", "narrow")
            .child(
                HtmlThead::new()
                    .class(ElementKind::TABLE_HEAD.default_classes())
                    .child(head),
            )
            .child(HtmlTbody::new().children(rows));
        HtmlDiv::new()
            .class("kxed-table-scroll")
            .child(table)
            .to_html()
            .style(crate::sdui::style!(file: "assets/repeatable-table.css"))
            .style(crate::sdui::style!(file: "assets/table-stack.css"))
    }

    fn render_table(&self, items: &[Value], ctx: &ClosureCtx<'_>) -> Html {
        let head = self.entries.iter().fold(
            HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes()),
            |row, entry| {
                row.child(
                    HtmlTh::new()
                        .class(ElementKind::TABLE_HEADER_CELL.default_classes())
                        .scope("col")
                        .child(Html::text(&entry.entry().label_text(ctx))),
                )
            },
        );
        let rows = items.iter().map(|item| {
            let item_ctx = ctx.for_record(item);
            self.entries
                .iter()
                .enumerate()
                .fold(
                    HtmlTr::new().class(ElementKind::TABLE_ROW.default_classes()),
                    |row, (index, entry)| {
                        let cell = HtmlTd::new()
                            .class(ElementKind::TABLE_CELL.default_classes())
                            .data("label", entry.entry().label_text(ctx))
                            .child(entry_content(entry.as_ref(), &item_ctx));
                        row.child(if index == 0 {
                            cell.data("stack-title", "")
                        } else {
                            cell
                        })
                    },
                )
                .to_html()
        });
        let table = HtmlTable::new()
            .class(ElementKind::TABLE.default_classes())
            .data("density", "compact")
            .data("stack", "narrow")
            .child(
                HtmlThead::new()
                    .class(ElementKind::TABLE_HEAD.default_classes())
                    .child(head),
            )
            .child(HtmlTbody::new().children(rows));
        HtmlDiv::new()
            .class("kxed-table-scroll")
            .child(table)
            .to_html()
            .style(crate::sdui::style!(file: "assets/repeatable-table.css"))
            .style(crate::sdui::style!(file: "assets/table-stack.css"))
    }

    /// 追加一个子 entry。本方法遮蔽了 `InfolistEntry::entry`，取 chrome 用 `InfolistEntry::entry(&value)` 这条完全限定路径。
    pub fn entry(mut self, entry: impl InfolistEntry) -> Self {
        self.entries.push(Box::new(entry));
        self
    }

    pub fn entries<E>(mut self, entries: impl IntoIterator<Item = E>) -> Self
    where
        E: InfolistEntry,
    {
        self.entries.extend(
            entries
                .into_iter()
                .map(|entry| Box::new(entry) as Box<dyn InfolistEntry>),
        );
        self
    }
}

impl InfolistEntry for RepeatableEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let resolved = prepared.resolved();
        let Some(Value::Array(items)) = resolved.as_deref() else {
            return prepared.placeholder();
        };
        if items.is_empty() {
            return prepared.placeholder();
        }
        if self.compact && !self.compact_columns.is_empty() {
            return self.render_compact_table(items, prepared.ctx());
        }
        if self.table || self.compact {
            return self.render_table(items, prepared.ctx());
        }
        let mut wrapper = HtmlDiv::new().class(ElementKind::INFOLIST_REPEATABLE.default_classes());
        for item in items {
            let item_ctx = prepared.ctx().for_record(item);
            let mut nested = HtmlDl::new()
                .class(ElementKind::INFOLIST.default_classes())
                .data(Surface::DATA, Surface::Plain.name());
            for entry in &self.entries {
                nested = nested.child(render_entry(entry.as_ref(), &item_ctx));
            }
            wrapper = wrapper.child(
                HtmlDiv::new()
                    .class(ElementKind::INFOLIST_REPEATABLE_ITEM.default_classes())
                    .child(nested),
            );
        }
        wrapper.to_html()
    }
}

entry_builders!(RepeatableEntry);
