//! 客户：等级、标签、地区与消费总额。消费总额与订单数由订单表聚合，不含已取消的订单；
//! 有订单的客户不能删除，避免订单失去归属。

use super::icons;
use super::page::{ALL, PageCtx, field, list, memory_list, memory_search, text};
use crate::seed::catalog::REGIONS;
use crate::shop::CURRENCY;
use crate::shop::customers::{CustomerDraft, LEVELS, TAGS};
use kxed::plugins::livecell::fly::{
    ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    BadgeColumn, Cascader, CascaderOption, ChipGroup, ChipOption, Color, DateColumn, FilterOption,
    FiltersLayout, Infolist, ListEntry, MaskInput, NumberColumn, NumberEntry, PageLanguage,
    PreEscaped, RecordPage, RepeatableEntry, Schema, SearchQuery, SelectFilter, Stat, Table,
    TableQuery, TableState, TextColumn, TextEntry, TextInput, Textarea, ToggleButtonOption,
    ToggleButtons, Viewer,
};
use kxed::serde_json::Value;

#[derive(Clone)]
pub struct Customers {
    ctx: PageCtx,
}

impl Customers {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

const SEARCHED: [&str; 2] = ["name", "phone"];

/// 列表上方的统计卡片：名称、说明与计入的最少订单数。
const SUMMARY: [(&str, &str, i64); 3] = [
    ("客户数", "符合当前筛选", 0),
    ("成交客户", "至少下过一单", 1),
    ("复购客户", "下过两单及以上", 2),
];

/// 在默认列表页上加统计卡片，数字与表格用同一份筛选和搜索。
pub fn list_page(resource: Customers) -> ListPage<Customers> {
    let routes = ResourceRoutes::new(resource.ctx.url("/customers"));
    ListPage::with_routes(resource, routes).header_summary(|resource, _viewer, query| {
        let (shop, query) = (resource.ctx.shop.clone(), query.clone());
        async move {
            let customers = shop.customer_rows().await?;
            let mut stats = Vec::new();
            for (label, note, orders) in SUMMARY {
                let counted = customers
                    .iter()
                    .filter(|row| row["orders"].as_i64().unwrap_or_default() >= orders)
                    .cloned()
                    .collect();
                let page = memory_list(counted, &query, &SEARCHED).await?;
                stats.push(Stat::number(label, page.total().unwrap_or_default()).description(note));
            }
            Ok(stats)
        }
    })
}

/// 11 位手机号按 3-4-4 分段显示，提交面只留数字。
const PHONE_MASK: [&str; 3] = ["999", "9999", "9999"];

fn level_color(level: &str) -> Color {
    match level {
        "platinum" => Color::Primary,
        "gold" => Color::Warning,
        "silver" => Color::Info,
        _ => Color::Gray,
    }
}

/// 省 -> 市两级，取自演示数据覆盖的地区。
fn regions() -> Vec<CascaderOption> {
    let mut provinces: Vec<(&str, Vec<&str>)> = Vec::new();
    for region in REGIONS {
        let (province, city) = region.split_once('/').unwrap_or((region, region));
        match provinces.iter_mut().find(|(name, _)| *name == province) {
            Some((_, cities)) => cities.push(city),
            None => provinces.push((province, vec![city])),
        }
    }
    provinces
        .into_iter()
        .map(|(province, cities)| {
            CascaderOption::new(province, province).children(
                cities
                    .into_iter()
                    .map(|city| CascaderOption::new(city, city)),
            )
        })
        .collect()
}

fn draft(data: &Value) -> CustomerDraft {
    CustomerDraft {
        name: text(data, "name"),
        phone: text(data, "phone")
            .chars()
            .filter(char::is_ascii_digit)
            .collect(),
        level: text(data, "level"),
        tags: list(data, "tags"),
        region: list(data, "region").join("/"),
        note: text(data, "note"),
    }
}

impl ResourceContract for Customers {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/customers")
    }

    fn label() -> String {
        "客户".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("users"))
    }

    fn header_stat_count() -> usize {
        SUMMARY.len()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        record["name"].as_str().unwrap_or_default().to_owned()
    }

    fn table(state: &TableState) -> Table {
        let levels = LEVELS
            .iter()
            .map(|(value, label)| FilterOption::new(*value, *label));
        Table::make(state)
            .searchable()
            .search_placeholder("姓名或手机号")
            .filters_layout(FiltersLayout::Light)
            .filter(SelectFilter::make("level").label("等级").options(levels))
            .column(
                TextColumn::make("name")
                    .label("客户")
                    .min_width("7.5rem")
                    .description_below(field("phone")),
            )
            .column(LEVELS.iter().fold(
                BadgeColumn::make("level_label").label("等级"),
                |column, (key, label)| column.color_for(*label, level_color(key)),
            ))
            .column(TextColumn::make("tags").label("标签").badge())
            .column(TextColumn::make("region_text").label("地区"))
            .column(
                NumberColumn::make("total_spent")
                    .label("消费总额")
                    .currency(CURRENCY)
                    .sortable()
                    .align_end()
                    .summarize(),
            )
            .column(
                NumberColumn::make("orders")
                    .label("订单数")
                    .sortable()
                    .align_end(),
            )
            .column(
                DateColumn::make("created_at")
                    .label("注册时间")
                    .date_only()
                    .sortable(),
            )
    }

    fn form() -> Schema {
        let levels = LEVELS
            .iter()
            .map(|(value, label)| ToggleButtonOption::new(*value, *label));
        let tags = TAGS.iter().map(|tag| ChipOption::new(*tag, *tag));
        Schema::new()
            .component(TextInput::make("name").label("姓名").required())
            .component(
                MaskInput::make("phone", PHONE_MASK.join(" "))
                    .label("手机号")
                    .unmasked()
                    .required(),
            )
            .component(
                ToggleButtons::make("level")
                    .label("会员等级")
                    .options(levels)
                    .grouped()
                    .required(),
            )
            .component(
                Cascader::make("region")
                    .label("地区")
                    .options(regions())
                    .required(),
            )
            .component(
                ChipGroup::make("tags")
                    .label("标签")
                    .options(tags)
                    .multiple(),
            )
            .component(Textarea::make("note").label("备注").rows(3u16))
    }

    fn blank_form(&self) -> Value {
        kxed::serde_json::json!({"level": "normal"})
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(3u8)
            .entry(TextEntry::make("name").label("姓名"))
            .entry(TextEntry::make("phone").label("手机号").copyable())
            .entry(TextEntry::make("level_label").label("会员等级").badge())
            .entry(TextEntry::make("region_text").label("地区"))
            .entry(
                NumberEntry::make("total_spent")
                    .label("消费总额")
                    .currency(CURRENCY),
            )
            .entry(NumberEntry::make("orders").label("订单数"))
            .entry(ListEntry::make("tags").label("标签"))
            .entry(TextEntry::make("note").label("备注").column_span(2u16))
            .entry(
                RepeatableEntry::make("recent_orders")
                    .label("最近订单")
                    .table()
                    .column_span(3u16)
                    .entry(TextEntry::make("number").label("订单号"))
                    .entry(TextEntry::make("status_label").label("状态").badge())
                    .entry(NumberEntry::make("total").label("实付").currency(CURRENCY))
                    .entry(TextEntry::make("placed_on").label("下单日期")),
            )
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        self.ctx.access(viewer, ALL).await
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        memory_list(self.ctx.shop.customer_rows().await?, query, &SEARCHED).await
    }

    fn has_global_search() -> bool {
        true
    }

    async fn global_search(
        &self,
        _viewer: &Viewer,
        query: &SearchQuery,
    ) -> Result<Option<Vec<Value>>, ResourceError> {
        memory_search(self.ctx.shop.customer_rows().await?, query, &SEARCHED)
    }

    async fn find(&self, _viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        self.ctx
            .shop
            .customer(*id)
            .await?
            .ok_or_else(|| ResourceError::not_found("客户不存在"))
    }

    async fn create(&self, _viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        self.ctx.shop.create_customer(&draft(data)).await
    }

    async fn update(&self, _viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        self.ctx.shop.update_customer(*id, &draft(data)).await
    }

    async fn delete(&self, _viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        self.ctx.shop.delete_customer(*id).await
    }
}
