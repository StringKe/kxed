//! 订单列表顶部查询卡片与高级筛选弹窗定义：
//! 折叠态首行展示「关键词 + 状态 + 下单日期」，展开后展示复合维度（订单号前缀 / 客户姓名）与带单位区间（实付金额 / 商品件数）。

use crate::shop::orders::STATUSES;
use kxed::plugins::livecell::sdui::{
    CompositeFilter, DateRangeFilter, FilterBar, FilterBuilder, FilterField, FilterOption,
    NumberRangeFilter, SelectFilter, TextFilter,
};

pub(super) fn order_filter_bar() -> FilterBar {
    let status_options = || {
        STATUSES
            .iter()
            .map(|(value, label)| FilterOption::new(*value, *label))
    };
    let builder = FilterBuilder::new()
        .field(
            FilterField::text("number")
                .label("订单号")
                .placeholder("输入订单号"),
        )
        .field(
            FilterField::text("customer")
                .label("客户")
                .allow_contains()
                .placeholder("输入客户姓名"),
        )
        .field(
            FilterField::select("status")
                .label("状态")
                .options(status_options()),
        )
        .field(FilterField::number("total").label("实付金额"))
        .field(FilterField::number("items").label("商品件数"))
        .field(FilterField::date("placed_at").label("下单日期"))
        .allow_or();

    FilterBar::new()
        .query()
        .basic(
            SelectFilter::make("status")
                .label("状态")
                .options(status_options())
                .multiple(),
        )
        .basic(DateRangeFilter::make("placed_at").label("下单日期"))
        .advanced(
            CompositeFilter::make("order_dim")
                .option(
                    TextFilter::make("number")
                        .label("订单号")
                        .placeholder("订单号前缀")
                        .prefix(),
                )
                .option(
                    TextFilter::make("customer")
                        .label("客户姓名")
                        .placeholder("客户姓名")
                        .contains(),
                ),
        )
        .advanced(
            NumberRangeFilter::make("total")
                .label("实付金额")
                .unit("元"),
        )
        .advanced(
            NumberRangeFilter::make("items")
                .label("商品件数")
                .integer()
                .unit("件"),
        )
        .advanced_modal(builder)
}
