//! 商品：查询区按状态、类目与库存预警筛选，批量上下架，导出；新建是三步向导，详情列出规格与最近的库存流水。

mod form;
mod sku_lookup;

use super::categories;
use super::icons;
use super::page::{ALL, PageCtx, field, memory_list, memory_search};
use crate::shop::CURRENCY;
use crate::shop::catalog::STATUSES;
use kxed::plugins::livecell::fly::{
    ActionScope, ActionTarget, ExportAction, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    BadgeColumn, ClosureCtx, Color, DateColumn, FieldChange, FilterBar, FilterOption,
    FormChangeCtx, IconColumn, IconEntry, ImageColumn, ImageEntry, Infolist, KeyValuesEntry,
    ListEntry, MountReason, NumberColumn, NumberEntry, NumberRangeFilter, PageLanguage, PreEscaped,
    RecordPage, RepeatableEntry, Schema, SearchQuery, Section, SelectFilter, Split, Surface, Table,
    TableQuery, TableState, TernaryFilter, TextColumn, TextEntry, Viewer, cell_text,
};
use kxed::serde_json::Value;

#[derive(Clone)]
pub struct Products {
    ctx: PageCtx,
}

impl Products {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

fn status_color(status: &str) -> Color {
    match status {
        "on_sale" => Color::Success,
        "off_shelf" => Color::Gray,
        _ => Color::Warning,
    }
}

impl ResourceContract for Products {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/products")
    }

    fn label() -> String {
        "商品".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("box"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        record["name"].as_str().unwrap_or_default().to_owned()
    }

    fn empty_description(_page: &impl PageLanguage) -> Option<String> {
        Some("还没有商品。新建第一件商品，填好规格与库存后即可上架。".to_owned())
    }

    fn table(state: &TableState) -> Table {
        let statuses = STATUSES
            .iter()
            .map(|(value, label)| FilterOption::new(*value, *label));
        let bar = FilterBar::new()
            .bar()
            .basic(SelectFilter::make("status").label("状态").options(statuses))
            .basic(
                SelectFilter::make("category_id")
                    .label("类目")
                    .options(categories::filter_options())
                    .searchable(),
            )
            .advanced(
                TernaryFilter::make("low")
                    .label("库存预警")
                    .labels("低于预警线", "库存充足"),
            )
            .advanced(NumberRangeFilter::make("stock").label("库存").integer());
        Table::make(state)
            .searchable()
            .search_placeholder("商品名称或编码")
            .filter_bar(bar)
            .column(
                ImageColumn::make("image")
                    .label("主图")
                    .dimensions(40, 40)
                    .alt(field("name"))
                    .hidden_on_narrow(),
            )
            .column(
                TextColumn::make("name")
                    .label("商品")
                    .min_width("9rem")
                    .sortable()
                    .description_below(field("code")),
            )
            .column(TextColumn::make("category").label("类目"))
            .column(STATUSES.iter().fold(
                BadgeColumn::make("status_label").label("状态"),
                |column, (key, label)| column.color_for(*label, status_color(key)),
            ))
            .column(TextColumn::make("price_range").label("售价").nowrap())
            .column(
                NumberColumn::make("stock")
                    .label("库存")
                    .sortable()
                    .align_end(),
            )
            .column(
                IconColumn::make("low")
                    .label("预警")
                    .boolean(icons::svg("alert"), PreEscaped(String::new()))
                    .icon_label("true", |ctx: &ClosureCtx<'_>| {
                        cell_text(ctx.get("low_reason"))
                    })
                    .class(Color::Warning.class()),
            )
            .column(
                DateColumn::make("updated_at")
                    .label("更新时间")
                    .sortable()
                    .viewer_time_zone()
                    .hidden_by_default(),
            )
    }

    fn form() -> Schema {
        form::schema()
    }

    fn blank_form(&self) -> Value {
        form::blank(self.ctx.shop.low_stock_default())
    }

    async fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: MountReason,
        mut data: Value,
    ) -> Result<Value, ResourceError> {
        if data.get("id").is_none_or(Value::is_null) {
            let settings = self.ctx.shop.settings().await?;
            data["low_stock"] = Value::from(settings.low_stock_default);
        }
        Ok(data)
    }

    async fn on_form_change(
        &self,
        _viewer: &Viewer,
        change: &FieldChange,
        form: &mut FormChangeCtx<'_, '_>,
    ) -> Result<(), ResourceError> {
        if change.field().starts_with("skus.") && change.field().ends_with(".code") {
            sku_lookup::on_code_change(&self.ctx.shop, change, form).await?;
        }
        Ok(())
    }

    fn detail(record: &Value) -> Schema {
        let section = |heading: &str, infolist: Infolist| {
            Section::make(heading).schema(Schema::new().component(infolist.surface(Surface::Plain)))
        };
        let image = Infolist::make(record.clone())
            .columns(1u8)
            .surface(Surface::Plain)
            .entry(ImageEntry::make("image").label("主图").square(96));
        let fields = Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .columns_lg(3u8)
            .surface(Surface::Plain)
            .entry(TextEntry::make("name").label("商品名称"))
            .entry(TextEntry::make("code").label("商品编码").copyable())
            .entry(TextEntry::make("category").label("类目"))
            .entry(TextEntry::make("status_label").label("状态").badge())
            .entry(NumberEntry::make("stock").label("总库存").suffix(" 件"))
            .entry(NumberEntry::make("low_stock").label("预警线").suffix(" 件"))
            .entry(ListEntry::make("tags").label("标签"))
            .entry(KeyValuesEntry::make("attributes").label("商品参数"));
        let basics = Split::make().component(image).weighted(5, fields);
        let skus = Infolist::make(record.clone()).entry(
            RepeatableEntry::make("skus")
                .label("规格")
                .hidden_label()
                .table()
                .entry(TextEntry::make("code").label("规格编码"))
                .entry(TextEntry::make("spec").label("规格"))
                .entry(NumberEntry::make("price").label("售价").currency(CURRENCY))
                .entry(NumberEntry::make("stock").label("库存"))
                .entry(
                    IconEntry::make("low")
                        .label("预警")
                        .boolean(icons::svg("alert"), PreEscaped(String::new()))
                        .boolean_labels("低于预警线", "")
                        .color("true", "var(--kxed-warning-text)"),
                ),
        );
        let description = Infolist::make(record.clone()).entry(
            TextEntry::make("description")
                .label("商品详情")
                .hidden_label()
                .markdown(),
        );
        let moves = Infolist::make(record.clone()).entry(
            RepeatableEntry::make("moves")
                .label("最近库存流水")
                .hidden_label()
                .table()
                .entry(TextEntry::make("at").label("时间").viewer_time_zone())
                .entry(TextEntry::make("kind_label").label("方向"))
                .entry(TextEntry::make("spec").label("规格"))
                .entry(NumberEntry::make("quantity").label("数量"))
                .entry(NumberEntry::make("balance").label("结存"))
                .entry(TextEntry::make("reason").label("原因")),
        );
        Schema::new()
            .component(Section::make("基本信息").schema(Schema::new().component(basics)))
            .component(section("规格", skus))
            .component(section("商品详情", description))
            .component(section("最近库存流水", moves))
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
        memory_list(
            self.ctx.shop.product_rows().await?,
            query,
            &["name", "code"],
        )
        .await
    }

    fn has_global_search() -> bool {
        true
    }

    async fn global_search(
        &self,
        _viewer: &Viewer,
        query: &SearchQuery,
    ) -> Result<Option<Vec<Value>>, ResourceError> {
        memory_search(
            self.ctx.shop.product_rows().await?,
            query,
            &["name", "code"],
        )
    }

    async fn find(&self, _viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let mut record = self
            .ctx
            .shop
            .product(*id)
            .await?
            .ok_or_else(|| ResourceError::not_found("商品不存在"))?;
        record["moves"] = Value::Array(
            self.ctx
                .shop
                .moves_of_product(*id)
                .await?
                .into_iter()
                .take(8)
                .collect(),
        );
        Ok(record)
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let actor = self.ctx.members.actor(viewer).await;
        self.ctx
            .shop
            .create_product(&form::draft(data), &actor)
            .await
    }

    async fn update(&self, _viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        self.ctx.shop.update_product(*id, &form::draft(data)).await
    }

    async fn delete(&self, _viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        self.ctx.shop.delete_product(*id).await
    }

    fn actions() -> Vec<ResourceAction> {
        let bulk = |name: &'static str, label: &'static str, notice: &'static str| {
            ResourceAction::new(name, ActionScope::Bulk)
                .configure(move |action| action.label(label).requires_confirmation())
                .success_notification(notice)
        };
        vec![
            ExportAction::make(),
            bulk("on_sale", "批量上架", "已上架所选商品"),
            bulk("off_shelf", "批量下架", "已下架所选商品"),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        _action: &str,
        _id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        self.ctx.members.admits(viewer).await
    }

    async fn run_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        let ids = match target {
            ActionTarget::Bulk(ids) => ids.clone(),
            ActionTarget::Record(id) => vec![*id],
            ActionTarget::Page => Vec::new(),
        };
        self.ctx.shop.set_status(&ids, action).await.map(drop)
    }
}
