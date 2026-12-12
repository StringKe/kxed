//! 商品分类：由总部商品中心统一维护的两级类目，店铺只读，列表按上下级展开成树。
//! 类目不随店铺改动，商品表单与列表筛选的选项因此直接取 `CATEGORIES`，编号与种子写入的一致。

use super::icons;
use super::page::{PageCtx, READ};
use crate::seed::catalog::CATEGORIES;
use crate::shop::entity::product;
use crate::shop::Shop;
use kxed::plugins::livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    FilterOption, Infolist, MemoryRecords, NumberColumn, NumberEntry, PageLanguage, PreEscaped,
    ProgressColumn, RecordError, RecordPage, RecordSource, Schema, SelectOption,
    SharedRecordSource, Table, TableQuery, TableState, TextColumn, TextEntry, TextInput, Viewer,
};
use kxed::plugins::seaorm::sea_orm::EntityTrait;
use kxed::serde_json::{json, Value};
use std::collections::BTreeMap;

/// 二级类目按一级分组，商品只能挂在二级类目上。
pub fn leaf_options() -> Vec<SelectOption> {
    leaves()
        .map(|(id, name, parent)| SelectOption::new(id.to_string(), name).group(parent))
        .collect()
}

/// 二级类目的（名称, 上级 / 名称），给按名称存储的优惠券适用类目。
pub fn leaf_options_plain() -> Vec<(String, String)> {
    leaves()
        .map(|(_, name, parent)| (name.to_owned(), format!("{parent} / {name}")))
        .collect()
}

pub fn filter_options() -> Vec<FilterOption> {
    leaves()
        .map(|(id, name, parent)| FilterOption::new(id.to_string(), format!("{parent} / {name}")))
        .collect()
}

fn leaves() -> impl Iterator<Item = (i64, &'static str, &'static str)> {
    CATEGORIES
        .iter()
        .enumerate()
        .filter(|(_, (_, parent))| !parent.is_empty())
        .map(|(index, (name, parent))| (index as i64 + 1, *name, *parent))
}

#[derive(Clone)]
pub struct Categories {
    ctx: PageCtx,
}

impl Categories {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

struct CategoryRows(Shop);

impl CategoryRows {
    async fn rows(&self) -> Result<MemoryRecords, ResourceError> {
        let products = product::Entity::find().all(self.0.db()).await?;
        let mut counts: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
        for item in &products {
            let entry = counts.entry(item.category_id).or_default();
            entry.0 += 1;
            entry.1 += u64::from(item.status == "on_sale");
        }
        let categories = self.0.categories().await?;
        let rows = categories.iter().map(|category| {
            let children: Vec<i64> = categories
                .iter()
                .filter(|c| c.parent_id == Some(category.id))
                .map(|c| c.id)
                .collect();
            let own = |id: &i64| counts.get(id).copied().unwrap_or_default();
            let (total, on_sale) = std::iter::once(category.id)
                .chain(children.iter().copied())
                .map(|id| own(&id))
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            json!({
                "id": category.id,
                "name": category.name,
                "parent_id": category.parent_id,
                "level": if category.parent_id.is_some() { "二级类目" } else { "一级类目" },
                "products": total,
                "on_sale": on_sale,
                "on_sale_ratio": (on_sale * 100).checked_div(total).unwrap_or(0),
                "sort": category.sort,
            })
        });
        Ok(MemoryRecords::new(rows.collect::<Vec<_>>()).searchable(["name"]))
    }
}

impl RecordSource for CategoryRows {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        self.rows().await?.load(query).await
    }

    async fn children(&self, query: &TableQuery, parent: &str) -> Result<RecordPage, RecordError> {
        self.rows().await?.children(query, parent).await
    }
}

impl ResourceContract for Categories {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/categories")
    }

    fn label() -> String {
        "商品分类".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("layers"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        record["name"].as_str().unwrap_or_default().to_owned()
    }

    fn tree_parent() -> Option<&'static str> {
        Some("parent_id")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .search_placeholder("搜索类目名称")
            .column(TextColumn::make("name").label("类目").min_width("7rem"))
            .column(TextColumn::make("level").label("层级").badge())
            .column(NumberColumn::make("products").label("商品数").align_end())
            .column(NumberColumn::make("on_sale").label("在售").align_end())
            .column(
                ProgressColumn::make("on_sale_ratio")
                    .label("在售占比")
                    .maximum(100.0)
                    .value_suffix("%")
                    .with_value(),
            )
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("类目名称"))
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(2u8)
            .entry(TextEntry::make("name").label("类目名称"))
            .entry(TextEntry::make("level").label("层级"))
            .entry(NumberEntry::make("products").label("商品数"))
            .entry(NumberEntry::make("on_sale").label("在售商品"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        self.ctx.access(viewer, READ).await
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(CategoryRows(self.ctx.shop.clone()))
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let page = CategoryRows(self.ctx.shop.clone())
            .rows()
            .await?
            .load(&TableQuery::new().with_per_page(100))
            .await?;
        let _ = viewer;
        page.records()
            .iter()
            .map(|record| record.value().clone())
            .find(|row| row["id"] == json!(id))
            .ok_or_else(|| ResourceError::not_found("分类不存在"))
    }
}
