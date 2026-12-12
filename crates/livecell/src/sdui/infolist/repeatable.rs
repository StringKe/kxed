//! 可重复 entry：对象数组的每一项嵌套一个子 Infolist，子 entry 以该项为求值根。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::decorate::EntryAlign;
use super::render::{entry_content, render_entry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, Surface};
use crate::sdui::{push_style, RenderSink};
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

    fn render_compact_table(
        &self,
        items: &[Value],
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        sink.buf.push_static("<div class=\"kxed-table-scroll\"><table class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TABLE.default_classes());
        sink.buf.push_static(
            " kxed-infolist-compact-table\" data-density=\"compact\" data-kxed-compact-table=\"true\" data-stack=\"narrow\"><thead class=\"",
        );
        sink.buf
            .push_attr_escaped(ElementKind::TABLE_HEAD.default_classes());
        sink.buf.push_static("\"><tr class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TABLE_ROW.default_classes());
        sink.buf.push_static("\">");
        for column in &self.compact_columns {
            sink.buf.push_static("<th class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TABLE_HEADER_CELL.default_classes());
            sink.buf.push_static("\" scope=\"col\"");
            if let Some(style) = column.header_style() {
                sink.buf.push_static(" style=\"");
                sink.buf.push_attr_escaped(&style);
                sink.buf.push_static("\"");
            }
            sink.buf.push_static(">");
            sink.buf.push_escaped(&column.label_text(ctx));
            sink.buf.push_static("</th>");
        }
        sink.buf.push_static("</tr></thead><tbody>");
        for item in items {
            let item_ctx = ctx.for_record(item);
            sink.buf.push_static("<tr class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TABLE_ROW.default_classes());
            sink.buf.push_static("\">");
            for (index, column) in self.compact_columns.iter().enumerate() {
                sink.buf.push_static("<td class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TABLE_CELL.default_classes());
                sink.buf.push_static("\" data-label=\"");
                sink.buf.push_attr_escaped(&column.label_text(ctx));
                sink.buf.push_static("\"");
                if let Some(style) = column.align.style() {
                    sink.buf.push_static(" style=\"");
                    sink.buf.push_attr_escaped(style);
                    sink.buf.push_static("\"");
                }
                if index == 0 {
                    sink.buf.push_static(" data-stack-title=\"\"");
                }
                sink.buf.push_static(">");
                entry_content(column.entry.as_ref(), &item_ctx, sink);
                sink.buf.push_static("</td>");
            }
            sink.buf.push_static("</tr>");
        }
        sink.buf.push_static("</tbody></table></div>");
        push_style(
            sink,
            crate::sdui::style!(file: "assets/repeatable-table.css"),
        );
        push_style(sink, crate::sdui::style!(file: "assets/table-stack.css"));
    }

    fn render_table(&self, items: &[Value], ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<div class=\"kxed-table-scroll\"><table class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TABLE.default_classes());
        sink.buf
            .push_static("\" data-density=\"compact\" data-stack=\"narrow\"><thead class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TABLE_HEAD.default_classes());
        sink.buf.push_static("\"><tr class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TABLE_ROW.default_classes());
        sink.buf.push_static("\">");
        for entry in &self.entries {
            sink.buf.push_static("<th class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TABLE_HEADER_CELL.default_classes());
            sink.buf.push_static("\" scope=\"col\">");
            sink.buf.push_escaped(&entry.entry().label_text(ctx));
            sink.buf.push_static("</th>");
        }
        sink.buf.push_static("</tr></thead><tbody>");
        for item in items {
            let item_ctx = ctx.for_record(item);
            sink.buf.push_static("<tr class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TABLE_ROW.default_classes());
            sink.buf.push_static("\">");
            for (index, entry) in self.entries.iter().enumerate() {
                sink.buf.push_static("<td class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TABLE_CELL.default_classes());
                sink.buf.push_static("\" data-label=\"");
                sink.buf.push_attr_escaped(&entry.entry().label_text(ctx));
                sink.buf.push_static("\"");
                if index == 0 {
                    sink.buf.push_static(" data-stack-title=\"\"");
                }
                sink.buf.push_static(">");
                entry_content(entry.as_ref(), &item_ctx, sink);
                sink.buf.push_static("</td>");
            }
            sink.buf.push_static("</tr>");
        }
        sink.buf.push_static("</tbody></table></div>");
        push_style(
            sink,
            crate::sdui::style!(file: "assets/repeatable-table.css"),
        );
        push_style(sink, crate::sdui::style!(file: "assets/table-stack.css"));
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

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let resolved = prepared.resolved();
        let Some(Value::Array(items)) = resolved.as_deref() else {
            prepared.placeholder(sink);
            return;
        };
        if items.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        if self.compact && !self.compact_columns.is_empty() {
            self.render_compact_table(items, prepared.ctx(), sink);
            return;
        }
        if self.table || self.compact {
            self.render_table(items, prepared.ctx(), sink);
            return;
        }
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::INFOLIST_REPEATABLE.default_classes());
        sink.buf.push_static("\">");
        for item in items {
            let item_ctx = prepared.ctx().for_record(item);
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::INFOLIST_REPEATABLE_ITEM.default_classes());
            sink.buf.push_static("\"><dl class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::INFOLIST.default_classes());
            sink.buf.push_static("\" data-");
            sink.buf.push_raw(Surface::DATA);
            sink.buf.push_static("=\"");
            sink.buf.push_attr_escaped(Surface::Plain.name());
            sink.buf.push_static("\">");
            for entry in &self.entries {
                render_entry(entry.as_ref(), &item_ctx, sink);
            }
            sink.buf.push_static("</dl></div>");
        }
        sink.buf.push_static("</div>");
    }
}

entry_builders!(RepeatableEntry);
