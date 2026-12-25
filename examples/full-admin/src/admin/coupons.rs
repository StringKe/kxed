//! 优惠券：演示数据初始为空，列表首次打开显示新建引导；满减券按适用类目与有效期发放，库内金额单位为分，表单按元填写。

use super::categories;
use super::icons;
use super::page::{ALL, PageCtx, field, int, list, number, text};
use crate::shop::entity::coupon;
use crate::shop::{CURRENCY, cents, split_list, yuan};
use kxed::plugins::livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    Infolist, ListEntry, MemoryRecords, NumberColumn, NumberEntry, NumberInput, PageLanguage,
    PreEscaped, RangePicker, RecordPage, RecordSource, Rule, Schema, Section, Tab, Table,
    TableQuery, TableState, Tabs, TextColumn, TextEntry, TextInput, Toggle, ToggleColumn, Transfer,
    TransferItem, Viewer,
};
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, QueryOrder};
use kxed::serde_json::{Value, json};

#[derive(Clone)]
pub struct Coupons {
    ctx: PageCtx,
}

impl Coupons {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

fn row(model: &coupon::Model) -> Value {
    json!({
        "id": model.id,
        "name": model.name,
        "code": model.code,
        "amount": yuan(model.amount),
        "min_spend": yuan(model.min_spend),
        "period": format!("{}/{}", model.starts_on, model.ends_on),
        "period_text": format!("{} 至 {}", model.starts_on, model.ends_on),
        "active": model.active,
        "categories": split_list(&model.categories),
    })
}

fn apply(active: &mut coupon::ActiveModel, data: &Value) -> Result<(), ResourceError> {
    let period = text(data, "period");
    let Some((starts, ends)) = period
        .split_once('/')
        .filter(|(start, end)| !start.is_empty() && start <= end)
    else {
        return Err(
            ResourceError::invalid("请选择有效期，结束日期不能早于开始日期").on_field("period"),
        );
    };
    let (amount, min_spend) = (
        cents(number(data, "amount")),
        cents(number(data, "min_spend")),
    );
    if amount <= 0 || amount >= min_spend {
        return Err(ResourceError::invalid("优惠金额必须大于 0 且小于使用门槛").on_field("amount"));
    }
    active.name = Set(text(data, "name"));
    active.code = Set(text(data, "code").to_uppercase());
    active.amount = Set(amount);
    active.min_spend = Set(min_spend);
    active.starts_on = Set(starts.to_owned());
    active.ends_on = Set(ends.to_owned());
    active.active = Set(data
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(int(data, "active") == 1));
    active.categories = Set(list(data, "categories").join(","));
    Ok(())
}

impl ResourceContract for Coupons {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/coupons")
    }

    fn label() -> String {
        "优惠券".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("ticket"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        record["name"].as_str().unwrap_or_default().to_owned()
    }

    fn empty_heading(_page: &impl PageLanguage) -> Option<String> {
        Some("还没有优惠券".to_owned())
    }

    fn empty_description(_page: &impl PageLanguage) -> Option<String> {
        Some("满减券能提高客单价。新建一张，设置金额、门槛、有效期与适用类目，启用后顾客下单时自动抵扣。".to_owned())
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(
                TextColumn::make("name")
                    .label("名称")
                    .description_below(field("code")),
            )
            .column(
                NumberColumn::make("amount")
                    .label("优惠")
                    .currency(CURRENCY),
            )
            .column(
                NumberColumn::make("min_spend")
                    .label("门槛")
                    .currency(CURRENCY),
            )
            .column(TextColumn::make("period_text").label("有效期"))
            .column(ToggleColumn::make("active").label("启用").disabled())
    }

    fn form() -> Schema {
        let items = categories::leaf_options_plain()
            .into_iter()
            .map(|(value, label)| TransferItem::new(value, label));
        let basics = Section::make("券面与门槛")
            .description("设置优惠券名称、券码、减免金额与使用门槛")
            .columns(2u8)
            .schema(
                Schema::new()
                    .component(
                        TextInput::make("name")
                            .label("名称")
                            .placeholder("例如 双十二满 300 减 30")
                            .rule(Rule::max_length(40))
                            .required(),
                    )
                    .component(
                        TextInput::make("code")
                            .label("券码")
                            .helper_text("顾客结算时输入，保存后统一转成大写")
                            .rule(Rule::min_length(4))
                            .rule(Rule::max_length(20))
                            .required(),
                    )
                    .component(
                        NumberInput::make("amount")
                            .label("优惠金额")
                            .prefix(CURRENCY)
                            .min("1")
                            .step("0.01")
                            .required(),
                    )
                    .component(
                        NumberInput::make("min_spend")
                            .label("使用门槛")
                            .prefix(CURRENCY)
                            .min("1")
                            .step("0.01")
                            .helper_text("订单商品金额达到这个数才能用")
                            .required(),
                    ),
            );
        let scope = Section::make("有效期与适用类目")
            .description("限定优惠券的生效时间段与可抵扣类目")
            .columns(2u8)
            .schema(
                Schema::new()
                    .component(RangePicker::make("period").label("有效期").required())
                    .component(Toggle::make("active").label("立即启用"))
                    .component(
                        Transfer::make("categories")
                            .label("适用类目")
                            .items(items)
                            .titles("全部类目", "已选类目")
                            .searchable()
                            .column_span(2u16),
                    ),
            );
        Schema::new().component(Tabs::make("coupon_tabs").tabs([
            Tab::make("基本规则").schema(Schema::new().component(basics)),
            Tab::make("投放范围").schema(Schema::new().component(scope)),
        ]))
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(2u8)
            .entry(TextEntry::make("name").label("名称"))
            .entry(TextEntry::make("code").label("券码").copyable())
            .entry(
                NumberEntry::make("amount")
                    .label("优惠金额")
                    .currency(CURRENCY),
            )
            .entry(
                NumberEntry::make("min_spend")
                    .label("使用门槛")
                    .currency(CURRENCY),
            )
            .entry(TextEntry::make("period_text").label("有效期"))
            .entry(ListEntry::make("categories").label("适用类目"))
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
        let rows = coupon::Entity::find()
            .order_by_desc(coupon::Column::Id)
            .all(self.ctx.shop.db())
            .await?;
        Ok(MemoryRecords::new(rows.iter().map(row).collect::<Vec<_>>())
            .load(query)
            .await?)
    }

    async fn find(&self, _viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let found = coupon::Entity::find_by_id(*id)
            .one(self.ctx.shop.db())
            .await?;
        found
            .as_ref()
            .map(row)
            .ok_or_else(|| ResourceError::not_found("优惠券不存在"))
    }

    async fn create(&self, _viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let mut active = <coupon::ActiveModel as Default>::default();
        apply(&mut active, data)?;
        Ok(active.insert(self.ctx.shop.db()).await?.id)
    }

    async fn update(&self, _viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        let found = coupon::Entity::find_by_id(*id)
            .one(self.ctx.shop.db())
            .await?
            .ok_or_else(|| ResourceError::not_found("优惠券不存在"))?;
        let mut active: coupon::ActiveModel = found.into();
        apply(&mut active, data)?;
        active.update(self.ctx.shop.db()).await?;
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        coupon::Entity::delete_by_id(*id)
            .exec(self.ctx.shop.db())
            .await?;
        Ok(())
    }
}
