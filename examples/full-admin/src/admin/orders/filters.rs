//! 订单列表筛选区与业务高级搜索表单定义：
//! 多数列表只用顶部简单筛选即可；订单这类需要按多维条件组合检索的业务列表，再额外挂载固定业务字段的 `AdvancedSearch` 表单。

use crate::shop::orders::STATUSES;
use kxed::plugins::livecell::sdui::{
    AdvancedSearch, CompositeFilter, DateRangeFilter, DateRangeKey, FilterBar, FilterKey,
    FilterOption, NumberRangeFilter, NumberRangeKey, SelectFilter, TextFilter,
};

const ORDER_NUMBER: FilterKey = FilterKey::new("number");
const CUSTOMER_NAME: FilterKey = FilterKey::new("customer");
const ORDER_STATUS: FilterKey = FilterKey::new("status");
const ORDER_TOTAL: NumberRangeKey = NumberRangeKey::new("total");
const ORDER_ITEMS: NumberRangeKey = NumberRangeKey::new("items");
const PLACED_AT: DateRangeKey = DateRangeKey::new("placed_at");

pub(super) fn order_filter_bar() -> FilterBar {
    let status_options = || {
        STATUSES
            .iter()
            .map(|(value, label)| FilterOption::new(*value, *label))
    };

    let advanced = AdvancedSearch::new()
        .section("订单与客户", |s| {
            s.columns(2)
                .filter(
                    CompositeFilter::make("order_dim")
                        .radio()
                        .option(
                            TextFilter::for_key(ORDER_NUMBER)
                                .label("订单号")
                                .placeholder("订单号前缀")
                                .prefix(),
                        )
                        .option(
                            TextFilter::for_key(CUSTOMER_NAME)
                                .label("客户姓名")
                                .placeholder("输入客户姓名")
                                .contains(),
                        ),
                )
                .filter(
                    SelectFilter::for_key(ORDER_STATUS)
                        .label("订单状态")
                        .options(status_options())
                        .multiple(),
                )
        })
        .section("金额与时间", |s| {
            s.columns(2)
                .filter(
                    NumberRangeFilter::for_key(ORDER_TOTAL)
                        .label("实付金额")
                        .unit("元"),
                )
                .filter(
                    NumberRangeFilter::for_key(ORDER_ITEMS)
                        .label("商品件数")
                        .integer()
                        .unit("件"),
                )
                .filter(DateRangeFilter::for_key(PLACED_AT).label("下单日期"))
        });

    FilterBar::new()
        .query()
        .basic(
            SelectFilter::for_key(ORDER_STATUS)
                .label("状态")
                .options(status_options())
                .multiple(),
        )
        .basic(DateRangeFilter::for_key(PLACED_AT).label("下单日期"))
        .advanced(
            CompositeFilter::make("order_dim")
                .option(
                    TextFilter::for_key(ORDER_NUMBER)
                        .label("订单号")
                        .placeholder("订单号前缀")
                        .prefix(),
                )
                .option(
                    TextFilter::for_key(CUSTOMER_NAME)
                        .label("客户姓名")
                        .placeholder("客户姓名")
                        .contains(),
                ),
        )
        .advanced(
            NumberRangeFilter::for_key(ORDER_TOTAL)
                .label("实付金额")
                .unit("元"),
        )
        .advanced(
            NumberRangeFilter::for_key(ORDER_ITEMS)
                .label("商品件数")
                .integer()
                .unit("件"),
        )
        .advanced_search(advanced)
}
