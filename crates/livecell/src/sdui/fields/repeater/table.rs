//! Repeater 的 table 模式：一条记录一行，列自己持有单元格 schema。
//! 折叠在这里没有落点，`<tr>` 藏起来会让表头与数据列数对不上，因此 table 模式忽略折叠声明。

use super::{ItemPlan, Repeater, RepeaterColumn, RepeaterItem};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, nested::RenderedPaths, prepared::PreparedField,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, view};

impl Repeater {
    /// 紧凑表格模式：表头列定义 + 行内紧凑编辑网格，适配阶梯奖励表、费率表与明细录入。
    pub fn compact_table(mut self, columns: impl IntoIterator<Item = RepeaterColumn>) -> Self {
        self.compact = true;
        self.columns.extend(columns);
        self.with_nested()
    }

    fn has_row_actions(&self, plan: &ItemPlan) -> bool {
        plan.draggable() || plan.cloneable || plan.deletable || self.custom_item_actions().is_some()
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
        let show_actions = self.has_row_actions(plan);
        sink.render(view! {
            <div class="kxed-repeater-table-scroll">
                <table ..table>
                    {Lazy::new(|s| self.render_table_head(ctx, show_actions, s))}
                    <tbody>
                        {Lazy::new(|s| {
                            for (index, (item, key)) in items.iter().zip(keys).enumerate() {
                                self.render_table_row(
                                    prepared,
                                    ctx,
                                    item,
                                    key,
                                    index,
                                    plan,
                                    show_actions,
                                    s,
                                );
                            }
                        })}
                    </tbody>
                </table>
            </div>
        });
    }

    fn render_table_head(
        &self,
        ctx: &ClosureCtx<'_>,
        show_actions: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let cols: Vec<(usize, AttrBag, String, bool)> = self
            .columns()
            .iter()
            .enumerate()
            .map(|(idx, column)| {
                let mut cell = AttrBag::new().attr("scope", "col");
                if let Some(style) = column.header_style() {
                    cell = cell.attr("style", style);
                }
                (idx, cell, column.label.get(ctx), column.is_required())
            })
            .collect();
        let actions_label = ctx.sdui("sdui-actions");
        sink.render(view! {
            <thead>
                <tr>
                    @for (idx, cell, label, required) in &cols key=*idx {
                        <th ..cell>
                            @if *required {
                                <span class={ElementKind::REQUIRED.default_classes()} aria-hidden="true">"* "</span>
                            }
                            {label}
                        </th>
                    }
                    @if show_actions {
                        <th scope="col" class={ElementKind::REPEATER_TABLE_HEAD.default_classes()}>
                            <span class="kxed-sr-only">{&actions_label}</span>
                        </th>
                    }
                </tr>
            </thead>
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
        show_actions: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let scope = format!("{}.{}", prepared.name, index);
        let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
        let mut row = AttrBag::new()
            .class(ElementKind::REPEATER_ROW.default_classes())
            .data("livecell-key", format!("repeater:{}:{key}", prepared.name));
        if plan.draggable() {
            row = row.data("livecell-reorder-index", index.to_string());
        }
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
                        }
                        if let Some(style) = column.cell_style() {
                            cell = cell.attr("style", style);
                        }
                        s.render(view! {
                            <td ..cell>
                                {column.schema.view_in(item_ctx)}
                            </td>
                        });
                    }
                })
            });
        let actions = show_actions.then(|| {
            self.build_item_actions(prepared, ctx, index, key, rendered, plan)
                .named(self.item_label_for(item, &item_ctx))
        });
        sink.render(view! {
            <tr ..row>
                {Lazy::new(|s| {
                    s.buf.push_raw(&cells_html);
                    s.merge_assets(&cells_assets);
                })}
                @if let Some(actions) = actions.as_ref() {
                    <td>
                        {Lazy::new(|s| {
                            actions.render(
                                plan,
                                ElementKind::REPEATER_ACTIONS,
                                ctx,
                                &item_ctx,
                                self.custom_item_actions(),
                                s,
                            );
                        })}
                    </td>
                }
            </tr>
        });
    }
}
