//! Repeater 的 table 模式：一条记录一行，列自己持有单元格 schema。
//! 折叠在这里没有落点，`<tr>` 藏起来会让表头与数据列数对不上，因此 table 模式忽略折叠声明。

use super::{ItemPlan, Repeater, RepeaterColumn, RepeaterItem};
use crate::sdui::schema::{
    nested::RenderedPaths, prepared::PreparedField, ClosureCtx, ElementKind,
};
use crate::sdui::{
    Html, HtmlSpan, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};

impl Repeater {
    /// 紧凑表格模式：表头列定义 + 行内紧凑编辑网格，适配阶梯奖励表、费率表与明细录入。
    pub fn compact_table(mut self, columns: impl IntoIterator<Item = RepeaterColumn>) -> Self {
        self.compact = true;
        self.columns.extend(columns);
        self.with_nested()
    }

    pub(super) fn table_body(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        items: &[RepeaterItem],
        keys: &[String],
        plan: &ItemPlan,
    ) -> Html {
        let rows = items
            .iter()
            .zip(keys)
            .enumerate()
            .map(|(index, (item, key))| self.table_row(prepared, ctx, item, key, index, plan))
            .collect::<Vec<_>>();
        let mut table = HtmlTable::new();
        if self.compact {
            table = table
                .class("kxed-repeater-compact-grid")
                .data("density", "compact")
                .data("kxed-compact-table", "true");
        }
        table
            .child(self.table_head(ctx))
            .child(HtmlTbody::new().children(rows))
            .to_html()
    }

    fn table_head(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut row = HtmlTr::new();
        for column in self.columns() {
            let mut cell = HtmlTh::new()
                .scope("col")
                .child(Html::text(&column.label.get(ctx)));
            if let Some(style) = column.header_style() {
                cell = cell.attr("style", style);
            }
            if column.is_required() {
                cell = cell.child(
                    HtmlSpan::new()
                        .class(ElementKind::REQUIRED.default_classes())
                        .attr("aria-hidden", "true")
                        .child(Html::text(" *")),
                );
            }
            row = row.child(cell);
        }
        HtmlThead::new()
            .child(
                row.child(
                    HtmlTh::new()
                        .scope("col")
                        .class(ElementKind::REPEATER_TABLE_HEAD.default_classes())
                        .child(
                            HtmlSpan::new()
                                .class("kxed-sr-only")
                                .child(Html::text(&ctx.sdui("sdui-actions"))),
                        ),
                ),
            )
            .to_html()
    }

    fn table_row(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        item: &RepeaterItem,
        key: &str,
        index: usize,
        plan: &ItemPlan,
    ) -> Html {
        let scope = format!("{}.{}", prepared.name, index);
        let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
        let mut row = HtmlTr::new()
            .class(ElementKind::REPEATER_ROW.default_classes())
            .data("livecell-key", format!("repeater:{}:{key}", prepared.name));
        if let Some(label) = self.item_label_for(item, &item_ctx) {
            row = row.data("repeater-label", label);
        }
        let (cells, rendered) =
            RenderedPaths::record(&item_ctx, &scope, plan.clone_payload, |item_ctx| {
                self.columns()
                    .iter()
                    .map(|column| {
                        let mut cell =
                            HtmlTd::new().class(ElementKind::REPEATER_TABLE_CELL.default_classes());
                        if self.compact {
                            cell = cell
                                .class("kxed-repeater-compact-cell")
                                .data("label", column.label.get(ctx));
                            if let Some(style) = column.cell_style() {
                                cell = cell.attr("style", style);
                            }
                        }
                        cell.child(column.schema.get(item_ctx).render(item_ctx))
                            .to_html()
                    })
                    .collect::<Vec<_>>()
            });
        row.children(cells)
            .child(
                HtmlTd::new().child(
                    self.item_actions(prepared, ctx, index, key, rendered, plan)
                        .render(plan, ElementKind::REPEATER_ACTIONS, ctx),
                ),
            )
            .to_html()
    }
}
