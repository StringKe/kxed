//! Repeater 的 table 模式：一条记录一行，列自己持有单元格 schema。
//! 折叠在这里没有落点，`<tr>` 藏起来会让表头与数据列数对不上，因此 table 模式忽略折叠声明。

use super::{ItemPlan, Repeater, RepeaterColumn, RepeaterItem};
use crate::sdui::schema::{
    nested::RenderedPaths, prepared::PreparedField, ClosureCtx, ElementKind,
};
use crate::sdui::{write_el, AttrBag, AttrBagExt, RenderSink};

impl Repeater {
    /// 紧凑表格模式：表头列定义 + 行内紧凑编辑网格，适配阶梯奖励表、费率表与明细录入。
    pub fn compact_table(mut self, columns: impl IntoIterator<Item = RepeaterColumn>) -> Self {
        self.compact = true;
        self.columns.extend(columns);
        self.with_nested()
    }

    pub(super) fn render_table_body(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        items: &[RepeaterItem],
        keys: &[String],
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
    ) {
        let mut table = AttrBag::new();
        if self.compact {
            table = table
                .class("kxed-repeater-compact-grid")
                .data("density", "compact")
                .data("kxed-compact-table", "true");
        }
        write_el(sink, "table", &table, |s| {
            self.render_table_head(ctx, s);
            write_el(s, "tbody", &AttrBag::new(), |s| {
                for (index, (item, key)) in items.iter().zip(keys).enumerate() {
                    self.render_table_row(prepared, ctx, item, key, index, plan, s);
                }
            });
        });
    }

    fn render_table_head(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let req_attrs = AttrBag::new()
            .class(ElementKind::REQUIRED.default_classes())
            .attr("aria-hidden", "true");
        let actions_th = AttrBag::new()
            .attr("scope", "col")
            .class(ElementKind::REPEATER_TABLE_HEAD.default_classes());
        let sr_attrs = AttrBag::new().class("kxed-sr-only");
        write_el(sink, "thead", &AttrBag::new(), |s| {
            write_el(s, "tr", &AttrBag::new(), |s| {
                for column in self.columns() {
                    let mut cell = AttrBag::new().attr("scope", "col");
                    if let Some(style) = column.header_style() {
                        cell = cell.attr("style", style);
                    }
                    write_el(s, "th", &cell, |s| {
                        s.buf.push_escaped(&column.label.get(ctx));
                        if column.is_required() {
                            write_el(s, "span", &req_attrs, |s| {
                                s.buf.push_static(" *");
                            });
                        }
                    });
                }
                write_el(s, "th", &actions_th, |s| {
                    write_el(s, "span", &sr_attrs, |s| {
                        s.buf.push_escaped(&ctx.sdui("sdui-actions"));
                    });
                });
            });
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_table_row(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        item: &RepeaterItem,
        key: &str,
        index: usize,
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
    ) {
        let scope = format!("{}.{}", prepared.name, index);
        let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
        let mut row = AttrBag::new()
            .class(ElementKind::REPEATER_ROW.default_classes())
            .data("livecell-key", format!("repeater:{}:{key}", prepared.name));
        if let Some(label) = self.item_label_for(item, &item_ctx) {
            row = row.data("repeater-label", label);
        }
        let ((cells_html, cells_assets), rendered) =
            RenderedPaths::record(&item_ctx, &scope, plan.clone_payload, |item_ctx| {
                crate::sdui::render_with_assets(|s| {
                    for column in self.columns() {
                        let mut cell = AttrBag::new()
                            .class(ElementKind::REPEATER_TABLE_CELL.default_classes());
                        if self.compact {
                            cell = cell
                                .class("kxed-repeater-compact-cell")
                                .data("label", column.label.get(ctx));
                            if let Some(style) = column.cell_style() {
                                cell = cell.attr("style", style);
                            }
                        }
                        write_el(s, "td", &cell, |s| {
                            column.schema.get(item_ctx).render(item_ctx, s);
                        });
                    }
                })
            });
        let actions = self.item_actions(prepared, ctx, index, key, rendered, plan);
        write_el(sink, "tr", &row, |s| {
            s.buf.push_raw(&cells_html);
            s.merge_assets(&cells_assets);
            write_el(s, "td", &AttrBag::new(), |s| {
                actions.render(plan, ElementKind::REPEATER_ACTIONS, ctx, s);
            });
        });
    }
}
