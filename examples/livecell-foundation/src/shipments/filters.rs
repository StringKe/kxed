//! 发货单列表的 Query 筛选区与业务高级搜索表单：
//! 简单列表只需 `basic`/`advanced`；发货单列表在此演示按业务分组的固定 `AdvancedSearch` 弹窗表单。

use super::seed::{CARRIERS, STATUSES};
use kxed::plugins::livecell::sdui::{
    AdvancedSearch, DateRangeFilter, FilterBar, FilterOption, NumberRangeFilter, SelectFilter,
    TextFilter,
};

fn statuses() -> impl Iterator<Item = FilterOption> {
    STATUSES
        .iter()
        .map(|(value, label)| FilterOption::new(*value, *label))
}

pub(super) fn bar() -> FilterBar {
    let advanced = AdvancedSearch::new()
        .section("Shipment", |s| {
            s.columns(2)
                .filter(TextFilter::make("reference").label("Reference").prefix())
                .filter(TextFilter::make("customer").label("Customer").contains())
                .filter(
                    SelectFilter::make("status")
                        .label("Status")
                        .options(statuses())
                        .multiple(),
                )
        })
        .section("Logistics", |s| {
            s.columns(2)
                .filter(
                    SelectFilter::make("carrier")
                        .label("Carrier")
                        .options(CARRIERS.iter().map(|name| FilterOption::new(*name, *name))),
                )
                .filter(
                    NumberRangeFilter::make("weight_kg")
                        .label("Weight")
                        .integer()
                        .unit("kg"),
                )
                .filter(DateRangeFilter::make("shipped_on").label("Shipped on"))
        });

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
        .advanced_search(advanced)
}
