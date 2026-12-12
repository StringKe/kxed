//! 库存流水：每次入库或出库写一条，结存由规格库存在同一事务里算出；流水只增不改，出库数量超过当前库存时整笔拒绝。

use super::icons;
use super::page::{field, int, memory_list, text, PageCtx};
use crate::shop::stock::{Movement, REASONS_IN, REASONS_OUT};
use kxed::plugins::livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    BadgeColumn, ClosureCtx, Color, DateColumn, DateRangeFilter, FilterOption, FiltersLayout,
    PreEscaped,
    Infolist, MountReason, NumberColumn, NumberEntry, NumberInput, PageLanguage, Radio,
    RadioOption, RecordPage, Schema, Select, SelectFilter, SelectOption, Table, TableQuery,
    TableState, TextColumn, TextEntry, TextInput, Viewer,
};
use kxed::serde_json::{json, Value};

const OPERATIONS: &[ResourceOperation] = &[
    ResourceOperation::List,
    ResourceOperation::View,
    ResourceOperation::Create,
];

/// 规格下拉的选项在表单 mount 时从库里取，写进表单 state 的这个键，渲染时由 `options_with` 读出。
const SKU_CHOICES: &str = "sku_choices";

#[derive(Clone)]
pub struct StockMoves {
    ctx: PageCtx,
}

impl StockMoves {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

fn reasons(kind: &str) -> &'static [&'static str] {
    if kind == "out" {
        &REASONS_OUT
    } else {
        &REASONS_IN
    }
}

fn sku_options(ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let choices = ctx
        .get(SKU_CHOICES)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    choices
        .iter()
        .filter_map(|choice| {
            Some(SelectOption::new(
                choice.get(0)?.to_string(),
                choice.get(1)?.as_str()?,
            ))
        })
        .collect()
}

impl ResourceContract for StockMoves {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/stock-moves")
    }

    fn label() -> String {
        "库存流水".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("truck"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        format!(
            "{} {}",
            record["kind_label"].as_str().unwrap_or_default(),
            record["sku_code"].as_str().unwrap_or_default()
        )
    }

    fn table(state: &TableState) -> Table {
        let kinds = [
            FilterOption::new("in", "入库"),
            FilterOption::new("out", "出库"),
        ];
        let all = REASONS_IN
            .iter()
            .chain(REASONS_OUT.iter())
            .chain(["新品入库", "订单取消退回"].iter())
            .map(|reason| FilterOption::new(*reason, *reason));
        Table::make(state)
            .searchable()
            .search_placeholder("商品、规格编码或单号")
            .filters_layout(FiltersLayout::Query)
            .filter(SelectFilter::make("kind").label("方向").options(kinds))
            .filter(
                SelectFilter::make("reason")
                    .label("原因")
                    .options(all)
                    .multiple(),
            )
            .filter(DateRangeFilter::make("at").label("时间"))
            .column(
                TextColumn::make("product")
                    .label("商品")
                    .min_width("9rem")
                    .description_below(field("spec")),
            )
            .column(
                BadgeColumn::make("kind_label")
                    .label("方向")
                    .color_for("入库", Color::Success)
                    .color_for("出库", Color::Danger),
            )
            .column(NumberColumn::make("quantity").label("数量").align_end())
            .column(NumberColumn::make("balance").label("结存").align_end())
            .column(
                DateColumn::make("at")
                    .label("时间")
                    .sortable()
                    .viewer_time_zone()
                    .min_width("6rem"),
            )
            .column(TextColumn::make("reason").label("原因"))
            .column(TextColumn::make("reference").label("关联单号"))
            .column(TextColumn::make("actor").label("经办人").toggleable())
            .column(
                TextColumn::make("sku_code")
                    .label("规格编码")
                    .toggleable_hidden(),
            )
    }

    fn form() -> Schema {
        let kinds = [
            RadioOption::new("in", "入库"),
            RadioOption::new("out", "出库"),
        ];
        Schema::new()
            .component(
                Radio::make("kind")
                    .label("方向")
                    .options(kinds)
                    .required()
                    .live(),
            )
            .component(
                Select::make("sku_id")
                    .label("规格")
                    .options_with(sku_options)
                    .searchable()
                    .required(),
            )
            .component(
                NumberInput::make("quantity")
                    .label("数量")
                    .integer()
                    .min("1")
                    .required(),
            )
            .component(
                Select::make("reason")
                    .label("原因")
                    .required()
                    .options_with(|ctx: &ClosureCtx<'_>| {
                        let kind = ctx.get("kind").and_then(Value::as_str).unwrap_or("in");
                        reasons(kind)
                            .iter()
                            .map(|reason| SelectOption::new(*reason, *reason))
                            .collect()
                    }),
            )
            .component(
                TextInput::make("reference")
                    .label("关联单号")
                    .placeholder("采购单号、盘点单号等"),
            )
    }

    fn blank_form(&self) -> Value {
        json!({"kind": "in", "reason": REASONS_IN[0]})
    }

    async fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: MountReason,
        mut form: Value,
    ) -> Result<Value, ResourceError> {
        let choices: Vec<Value> = self
            .ctx
            .shop
            .sku_options()
            .await?
            .into_iter()
            .map(|(id, label)| json!([id, label]))
            .collect();
        form[SKU_CHOICES] = Value::Array(choices);
        Ok(form)
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(2u8)
            .entry(TextEntry::make("kind_label").label("方向").badge())
            .entry(TextEntry::make("at").label("时间").viewer_time_zone())
            .entry(TextEntry::make("product").label("商品"))
            .entry(TextEntry::make("spec").label("规格"))
            .entry(NumberEntry::make("quantity").label("数量"))
            .entry(NumberEntry::make("balance").label("结存"))
            .entry(TextEntry::make("reason").label("原因"))
            .entry(TextEntry::make("reference").label("关联单号"))
            .entry(TextEntry::make("actor").label("经办人"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        self.ctx.access(viewer, OPERATIONS).await
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        memory_list(
            self.ctx.shop.move_rows().await?,
            query,
            &["product", "sku_code", "reference"],
        )
        .await
    }

    async fn find(&self, _viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let rows = self.ctx.shop.move_rows().await?;
        rows.into_iter()
            .find(|row| row["id"] == json!(id))
            .ok_or_else(|| ResourceError::not_found("流水不存在"))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let kind = text(data, "kind");
        let reason = text(data, "reason");
        if !reasons(&kind).contains(&reason.as_str()) {
            return Err(ResourceError::invalid("原因与方向不一致").on_field("reason"));
        }
        let (sku, quantity, reference) = (
            int(data, "sku_id"),
            int(data, "quantity"),
            text(data, "reference"),
        );
        if quantity <= 0 {
            return Err(ResourceError::invalid("数量至少为 1").on_field("quantity"));
        }
        let actor = self.ctx.members.actor(viewer).await;
        let movement = if kind == "out" {
            Movement::outbound(sku, quantity, &reason, &reference, &actor)
        } else {
            Movement::inbound(sku, quantity, &reason, &reference, &actor)
        };
        self.ctx.shop.record_move(&movement).await?;
        let rows = self.ctx.shop.move_rows().await?;
        Ok(rows
            .first()
            .and_then(|row| row["id"].as_i64())
            .unwrap_or_default())
    }
}
