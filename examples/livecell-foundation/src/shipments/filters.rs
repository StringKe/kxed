//! 发货单列表的 Query 筛选区：状态、发货日期与运费区间在卡片里，高级筛选弹窗承载按字段与操作符组合的条件。

use super::seed::{CARRIERS, STATUSES};
use kxed::plugins::livecell::sdui::{
    DateRangeFilter, FilterBar, FilterBuilder, FilterField, FilterOption, NumberRangeFilter,
    SelectFilter,
};

fn statuses() -> impl Iterator<Item = FilterOption> {
    STATUSES
        .iter()
        .map(|(value, label)| FilterOption::new(*value, *label))
}

pub(super) fn bar() -> FilterBar {
    let builder = FilterBuilder::new()
        .field(FilterField::text("reference").label("Reference"))
        .field(
            FilterField::text("customer")
                .label("Customer")
                .allow_contains(),
        )
        .field(
            FilterField::select("carrier")
                .label("Carrier")
                .options(CARRIERS.iter().map(|name| FilterOption::new(*name, *name))),
        )
        .field(
            FilterField::select("status")
                .label("Status")
                .options(statuses()),
        )
        .field(FilterField::number("weight_kg").label("Weight (kg)"))
        .field(FilterField::date("shipped_on").label("Shipped on"))
        .allow_or();
    FilterBar::new()
        .query()
        .basic(
            SelectFilter::make("status")
                .label("Status")
                .options(statuses())
                .multiple(),
        )
        .basic(DateRangeFilter::make("shipped_on").label("Shipped on"))
        .advanced(
            NumberRangeFilter::make("weight_kg")
                .label("Weight")
                .integer()
                .unit("kg"),
        )
        .advanced_modal(builder)
}
