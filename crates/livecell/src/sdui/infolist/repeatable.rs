//! 可重复 entry：对象数组的每一项嵌套一个子 Infolist，子 entry 以该项为求值根。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::decorate::EntryAlign;
use super::render::{entry_content, render_entry};
use super::row_link::{row_link, write_cell};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, Surface};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};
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
    record_url: Option<Closure<String>>,
}

impl RepeatableEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            entries: Vec::new(),
            compact_columns: Vec::new(),
            table: false,
            compact: false,
            record_url: None,
        }
    }

    /// 整行点击跳转到这个地址，与 `Table::record_url` 同一套：求值根是数组里的这一项，链接写在主列（标了 `record_title` 的子 entry，没有就取首列）。只对 `table()` 与 `compact_table()` 生效。
    pub fn record_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.record_url = Some(url.into_closure());
        self
    }

    /// 只有声明了整行链接才带表体类：行的悬停底色认它。
    fn body_class(&self) -> Option<&'static str> {
        self.record_url
            .as_ref()
            .map(|_| ElementKind::TABLE_BODY.default_classes())
    }

    fn cell(
        &self,
        entry: &dyn InfolistEntry,
        (row, title): (usize, bool),
        mut attrs: AttrBag,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if title {
            attrs = attrs.data("stack-title", "");
        }
        let linked = title && self.record_url.is_some();
        let content = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            if linked {
                let link = row_link(self.record_url.as_ref(), ctx);
                entry_content(entry, ctx, Some((&link, row + 1)), s);
                crate::sdui::bundles::push_table_grid(s);
            } else {
                entry_content(entry, ctx, None, s);
            }
        });
        write_cell(linked, attrs, content, sink);
    }

    /// 每一项渲染成表格的一行，子 entry 的 label 是表头，适合字段少、条目多的明细（规格、流水、订单行）；表格占满整行，窄屏下每行堆叠成一张卡片，主列（缺省第一列）是卡片标题，其余列带列名并排，不用横向滚动才能看到数量与结存。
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
        let table_class = format!(
            "{} kxed-infolist-compact-table",
            ElementKind::TABLE.default_classes()
        );
        let head_class = ElementKind::TABLE_HEAD.default_classes();
        let row_class = ElementKind::TABLE_ROW.default_classes();
        let th_class = ElementKind::TABLE_HEADER_CELL.default_classes();
        let td_class = ElementKind::TABLE_CELL.default_classes();
        let title = self
            .compact_columns
            .iter()
            .position(|column| column.entry.entry().record_title)
            .unwrap_or(0);
        sink.render(crate::view! {
            <div class="kxed-table-scroll">
                <table
                    class={&table_class}
                    data-density="compact"
                    data-kxed-compact-table="true"
                    data-stack="narrow"
                >
                    <thead class={head_class}>
                        <tr class={row_class}>
                            @for (idx, column) in self.compact_columns.iter().enumerate() key=idx {
                                <th class={th_class} scope="col" style={column.header_style()}>
                                    {column.label_text(ctx)}
                                </th>
                            }
                        </tr>
                    </thead>
                    <tbody class={self.body_class()}>
                        @for (row_idx, item) in items.iter().enumerate() key=row_idx {
                            <tr class={row_class}>
                                @for (index, column) in self.compact_columns.iter().enumerate() key=index {
                                    {crate::Lazy::new(move |s: &mut RenderSink<'_>| {
                                        let mut attrs = AttrBag::new()
                                            .class(td_class)
                                            .data("label", column.label_text(ctx));
                                        if let Some(style) = column.align.style() {
                                            attrs = attrs.attr("style", style);
                                        }
                                        let item_ctx = ctx.for_record(item);
                                        self.cell(column.entry.as_ref(), (row_idx, index == title), attrs, &item_ctx, s);
                                    })}
                                }
                            </tr>
                        }
                    </tbody>
                </table>
            </div>
        });
        push_style(
            sink,
            crate::sdui::style!(file: "assets/repeatable-table.css"),
        );
        push_style(sink, crate::sdui::style!(file: "assets/table-stack.css"));
    }

    fn render_table(&self, items: &[Value], ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let table_class = ElementKind::TABLE.default_classes();
        let head_class = ElementKind::TABLE_HEAD.default_classes();
        let row_class = ElementKind::TABLE_ROW.default_classes();
        let th_class = ElementKind::TABLE_HEADER_CELL.default_classes();
        let td_class = ElementKind::TABLE_CELL.default_classes();
        let title = self
            .entries
            .iter()
            .position(|entry| entry.entry().record_title)
            .unwrap_or(0);
        sink.render(crate::view! {
            <div class="kxed-table-scroll">
                <table class={table_class} data-density="compact" data-stack="narrow">
                    <thead class={head_class}>
                        <tr class={row_class}>
                            @for (idx, entry) in self.entries.iter().enumerate() key=idx {
                                <th class={th_class} scope="col">{entry.entry().label_text(ctx)}</th>
                            }
                        </tr>
                    </thead>
                    <tbody class={self.body_class()}>
                        @for (row_idx, item) in items.iter().enumerate() key=row_idx {
                            <tr class={row_class}>
                                @for (index, entry) in self.entries.iter().enumerate() key=index {
                                    {crate::Lazy::new(move |s: &mut RenderSink<'_>| {
                                        let attrs = AttrBag::new()
                                            .class(td_class)
                                            .data("label", entry.entry().label_text(ctx));
                                        let item_ctx = ctx.for_record(item);
                                        self.cell(entry.as_ref(), (row_idx, index == title), attrs, &item_ctx, s);
                                    })}
                                }
                            </tr>
                        }
                    </tbody>
                </table>
            </div>
        });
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
        let wrapper_class = ElementKind::INFOLIST_REPEATABLE.default_classes();
        let item_class = ElementKind::INFOLIST_REPEATABLE_ITEM.default_classes();
        let infolist_class = ElementKind::INFOLIST.default_classes();
        let surface_name = Surface::Plain.name();
        let ctx = prepared.ctx();
        sink.render(crate::view! {
            <div class={wrapper_class}>
                @for (idx, item) in items.iter().enumerate() key=idx {
                    <div class={item_class}>
                        <dl class={infolist_class} data-kxed-surface={surface_name}>
                            {crate::Lazy::new(move |s: &mut RenderSink<'_>| {
                                let item_ctx = ctx.for_record(item);
                                for entry in &self.entries {
                                    render_entry(entry.as_ref(), &item_ctx, s);
                                }
                            })}
                        </dl>
                    </div>
                }
            </div>
        });
    }
}

entry_builders!(RepeatableEntry);
