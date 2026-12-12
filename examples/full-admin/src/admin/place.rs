//! 代客下单：店员替电话或线下客户下单，按当前售价生成明细，下单即视为已收款并扣库存。
//! 成功跳到「下单成功」结果页，库存不足跳到「操作失败」结果页，字段错误留在表单上。

use super::page::{int, text, PageCtx};
use super::results;
use crate::shop::orders::{NewOrder, OrderItem};
use kxed::plugins::livecell::fly::{ResourceError, ResourceErrorKind};
use kxed::plugins::livecell::sdui::{
    render_form, Button, Color, Dehydrator, FormState, Link, NumberInput, Repeater, RepeaterColumn,
    ResourcePage, Schema, Section, Select, SelectOption, TextInput, Textarea, Validator,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, Lazy, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
    RenderSink,
};
use kxed::serde_json::{json, Value};

pub const PATH: &str = "/place-order";

pub struct Place {
    ctx: PageCtx,
    customers: Vec<(i64, String)>,
    skus: Vec<(i64, String)>,
    form: FormState,
}

impl Place {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            customers: Vec::new(),
            skus: Vec::new(),
            form: FormState::new(),
        }
    }

    fn schema(&self) -> Schema {
        let customers = self
            .customers
            .iter()
            .map(|(id, label)| SelectOption::new(id.to_string(), label.as_str()));
        let skus: Vec<SelectOption> = self
            .skus
            .iter()
            .map(|(id, label)| SelectOption::new(id.to_string(), label.as_str()))
            .collect();
        let columns = [
            RepeaterColumn::new("商品规格")
                .component(
                    Select::make("sku_id")
                        .label("商品规格")
                        .hidden_label()
                        .options(skus)
                        .searchable()
                        .required(),
                )
                .mark_as_required(),
            RepeaterColumn::new("数量")
                .component(
                    NumberInput::make("quantity")
                        .label("数量")
                        .hidden_label()
                        .integer()
                        .min("1")
                        .required(),
                )
                .width_percent(25)
                .mark_as_required(),
        ];
        Schema::new()
            .component(
                Section::make("客户与收货")
                    .description("选择已有客户，收件信息可以与客户资料不同")
                    .schema(
                        Schema::new()
                            .component(
                                Select::make("customer_id")
                                    .label("客户")
                                    .options(customers)
                                    .searchable()
                                    .required(),
                            )
                            .component(TextInput::make("receiver").label("收件人").required())
                            .component(TextInput::make("phone").label("联系电话").required())
                            .component(TextInput::make("address").label("收货地址").required()),
                    ),
            )
            .component(
                Section::make("商品")
                    .description("售价按下单时的价格计算，库存不足时整单不写入")
                    .schema(
                        Schema::new()
                            .component(
                                Repeater::make("items")
                                    .label("商品明细")
                                    .table(columns)
                                    .add_label("添加商品")
                                    .min_items(1usize),
                            )
                            .component(Textarea::make("note").label("备注").rows(2u16)),
                    ),
            )
    }

    fn order(data: &Value) -> NewOrder {
        let items = data
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        NewOrder {
            customer_id: int(data, "customer_id"),
            receiver: text(data, "receiver"),
            phone: text(data, "phone"),
            address: text(data, "address"),
            note: text(data, "note"),
            items: items
                .iter()
                .map(|item| OrderItem {
                    sku_id: int(item, "sku_id"),
                    quantity: int(item, "quantity"),
                })
                .collect(),
        }
    }
}

impl LiveComponent for Place {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let unavailable = |error: ResourceError| LiveError::unavailable(error.message().to_owned());
        self.customers = self
            .ctx
            .shop
            .customer_options()
            .await
            .map_err(unavailable)?;
        self.skus = self.ctx.shop.sku_options().await.map_err(unavailable)?;
        self.form.fill(json!({"items": [{"quantity": 1}]}));
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        if self.form.apply(&event) || event.target.starts_with("field:") {
            return Ok(());
        }
        if event.target != "place" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let schema = self.schema();
        let Some(data) = self.form.submit(
            &Validator::from_schema(schema.clone()),
            &Dehydrator::from_schema(schema),
            ctx,
        ) else {
            return Ok(());
        };
        let actor = self.ctx.members.actor(ctx.viewer()).await;
        match self.ctx.shop.place(&Self::order(&data), &actor).await {
            Ok((id, _)) => ctx.navigate(self.ctx.url(&format!("{}?order={id}", results::PLACED))),
            Err(error) if error.kind() == ResourceErrorKind::Conflict => {
                ctx.navigate(self.ctx.url(&format!("{}?reason=stock", results::FAILED)))
            }
            Err(error) => match error.field() {
                Some(field) => ctx.add_error(field.to_owned(), error.message().to_owned()),
                None => ctx.notify("danger", error.message().to_owned()),
            },
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("代客下单".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ResourcePage::make("代客下单")
            .subheading("电话或门店客户由店员代为下单，下单即确认收款")
            .render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| {
                    let submit = Button::make("提交订单")
                        .action("place")
                        .color(Color::Primary);
                    let cancel = Link::make("返回订单列表", self.ctx.url("/orders"));
                    let schema = self.schema();
                    render_form(&ctx, schema, submit, Some(cancel), sink);
                }),
                sink,
            );
    }
}
