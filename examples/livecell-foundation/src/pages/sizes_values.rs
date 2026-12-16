//! 尺寸页的金额、空值占位、静态只读表与 ActionIcon 变体样本：金额竖排在同一列里，验收正负号、颜色与小数点的对齐。

use kxed::plugins::livecell::sdui::{
    icons, ActionIcon, Currency, EmptyValue, MoneyColumn, MoneyValue, RenderCtx, SchemaRender,
    Size, Table, TextColumn, Variant,
};
use kxed::serde_json::json;
use kxed::view::{view, View};

const USD: Currency = Currency::from_static("USD");

const ACTION_ICON_SIZES: [(Size, &str); 5] = [
    (Size::Xs, "xs"),
    (Size::Sm, "sm"),
    (Size::Md, "md"),
    (Size::Lg, "lg"),
    (Size::Xl, "xl"),
];

pub(super) fn values(ctx: RenderCtx<'_>) -> impl View + '_ {
    view! {
        <section data-value-sample>
            <h2>"money-value"</h2>
            <div data-size-sample="money-value-column" style="display:flex;flex-direction:column;align-items:flex-end;width:10rem">
                {ctx.render(MoneyValue::make(123456).currency(USD).signed().colored())}
                {ctx.render(MoneyValue::make(-2550).currency(USD).signed().colored())}
                {ctx.render(MoneyValue::make(0).currency(USD).signed().colored())}
                {ctx.render(MoneyValue::make(7).currency(USD))}
                {ctx.render(MoneyValue::make(-1000000).currency(USD).signed().colored())}
            </div>
            <h2>"empty-value"</h2>
            <p data-size-sample="empty-value">{ctx.render(EmptyValue::make())}</p>
            <h2>"static-table"</h2>
            {ctx.render(
                Table::static_rows(
                    "ledger",
                    [
                        json!({"name": "Refund", "amount": -2550}),
                        json!({"name": "Invoice", "amount": 123456}),
                        json!({"name": "Adjustment", "amount": 0}),
                    ],
                )
                .column(TextColumn::make("name").label("Entry"))
                .column(MoneyColumn::make("amount").label("Amount").currency(USD).signed().colored()),
            )}
        </section>
    }
}

/// 各档位的 subtle、filled 与 default 变体，验收同一档位下三种变体等大。
pub(super) fn action_icon_variants(ctx: RenderCtx<'_>) -> impl View + '_ {
    view! {
        <section>
            <h2>"action-icon-variants"</h2>
            @for (size, tier) in ACTION_ICON_SIZES key=tier {
                <div data-size-sample={format!("action-icon-variants-{tier}")} style="display:flex;gap:1rem;align-items:center;margin-bottom:0.5rem">
                    {ctx.render(ActionIcon::make("Settings", icons::settings()).variant(Variant::Subtle).size(size))}
                    {ctx.render(ActionIcon::make("Settings", icons::settings()).size(size))}
                    {ctx.render(ActionIcon::make("Settings", icons::settings()).variant_default().size(size))}
                </div>
            }
        </section>
    }
}
