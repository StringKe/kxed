//! 店铺设置：基本信息、营业与订单、运费与物流、库存四组，保存后立即生效：
//! 代客下单按新运费计算，工作台公告与预警线跟着变。页头的锚点导航跳到各分组。

use super::page::{PageCtx, int, list, number, text};
use crate::shop::entity::setting;
use crate::shop::orders::CARRIERS;
use crate::shop::{CURRENCY, cents, iso, yuan};
use kxed::plugins::livecell::sdui::{
    Anchor, AnchorLink, Button, CheckboxList, CheckboxOption, Color, Dehydrator, FormState,
    NumberInput, ResourcePage, RichText, RichTextTool, RouteSkeleton, Schema, SchemaRender,
    Section, Slider, TextInput, TimePicker, Toggle, Validator, render_form,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, RenderSsr,
};
use kxed::serde_json::{Value, json};
use kxed::view::view;

pub const PATH: &str = "/settings";

const GROUPS: [(&str, &str); 4] = [
    ("basic", "基本信息"),
    ("orders", "营业与订单"),
    ("shipping", "运费与物流"),
    ("stock", "库存"),
];

/// 公告的正文样式，编辑区与工作台共用，两边看到的公告一致。
pub const NOTICE_CSS: &str = "p, ul { margin: 0 0 8px } ul { padding-inline-start: 20px }";

const NOTICE_TOOLS: &[RichTextTool] = &[
    RichTextTool::Bold,
    RichTextTool::Italic,
    RichTextTool::Link,
    RichTextTool::BulletList,
    RichTextTool::Undo,
    RichTextTool::Redo,
];

fn anchor_id(key: &str) -> String {
    format!("settings-{key}")
}

/// 跳到本页时的占位：一条分组导航加下面这份表单。
pub fn skeleton() -> RouteSkeleton {
    RouteSkeleton::form_with_tabs(GROUPS.len(), &Settings::schema())
}

pub struct Settings {
    ctx: PageCtx,
    form: FormState,
    saved_at: String,
}

impl Settings {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            form: FormState::new(),
            saved_at: String::new(),
        }
    }

    fn fill(&mut self, model: &setting::Model) {
        self.saved_at = iso(&model.updated_at);
        self.form.fill(json!({
            "shop_name": model.shop_name,
            "service_phone": model.service_phone,
            "notice": model.notice,
            "open_time": model.open_time,
            "close_time": model.close_time,
            "auto_cancel_minutes": model.auto_cancel_minutes,
            "free_shipping_from": yuan(model.free_shipping_from),
            "shipping_fee": yuan(model.shipping_fee),
            "carriers": crate::shop::split_list(&model.carriers),
            "invoice_enabled": model.invoice_enabled,
            "low_stock_default": model.low_stock_default.to_string(),
        }));
    }

    fn sections() -> [Schema; 4] {
        let carriers = CARRIERS
            .iter()
            .map(|carrier| CheckboxOption::new(*carrier, *carrier));
        [
            Schema::new()
                .component(TextInput::make("shop_name").label("店铺名称").required())
                .component(
                    TextInput::make("service_phone")
                        .label("客服电话")
                        .tel()
                        .required(),
                )
                // 本示例没有注册 UploadHandler，公告不开图片工具；带图片的写法见 livecell-foundation 的编辑器页。
                .component(
                    RichText::make("notice")
                        .label("店铺公告")
                        .toolbar(NOTICE_TOOLS)
                        .content_css(NOTICE_CSS)
                        .helper_text("显示在工作台顶部")
                        .column_span(2u16),
                ),
            Schema::new()
                .component(TimePicker::make("open_time").label("开店时间").required())
                .component(TimePicker::make("close_time").label("打烊时间").required())
                .component(
                    NumberInput::make("auto_cancel_minutes")
                        .label("未付款自动取消")
                        .suffix("分钟")
                        .integer()
                        .min("5")
                        .max("1440")
                        .required(),
                )
                .component(Toggle::make("invoice_enabled").label("支持开具发票")),
            Schema::new()
                .component(
                    NumberInput::make("shipping_fee")
                        .label("运费")
                        .prefix(CURRENCY)
                        .min("0")
                        .step("0.01")
                        .required(),
                )
                .component(
                    NumberInput::make("free_shipping_from")
                        .label("满额包邮")
                        .prefix(CURRENCY)
                        .min("0")
                        .step("0.01")
                        .helper_text("商品金额达到这个数免运费")
                        .required(),
                )
                .component(
                    CheckboxList::make("carriers")
                        .label("合作快递")
                        .options(carriers)
                        .columns(2u16)
                        .required(),
                ),
            Schema::new().component(
                Slider::make("low_stock_default")
                    .label("新商品默认预警线")
                    .range("0", "100")
                    .step("5")
                    .with_pips(),
            ),
        ]
    }

    fn schema() -> Schema {
        let descriptions = [
            "顾客在店铺首页与订单里看到的信息",
            "营业时段与订单的自动处理",
            "代客下单按这里的规则计算运费",
            "新建商品时预填的库存预警线",
        ];
        GROUPS.iter().zip(descriptions).zip(Self::sections()).fold(
            Schema::new(),
            |schema, (((key, heading), description), fields)| {
                // Section 不输出 DOM id，锚点导航的跳转目标因此是紧贴在分组前的空标记。
                let target_id = anchor_id(key);
                schema
                    .view(view! { <div id={target_id.clone()}></div> })
                    .component(
                        Section::make(*heading)
                            .key(*key)
                            .description(description)
                            .schema(fields),
                    )
            },
        )
    }

    fn model(data: &Value) -> setting::Model {
        setting::Model {
            id: crate::shop::settings::SETTINGS_ID,
            shop_name: text(data, "shop_name"),
            service_phone: text(data, "service_phone"),
            notice: text(data, "notice"),
            open_time: text(data, "open_time"),
            close_time: text(data, "close_time"),
            auto_cancel_minutes: int(data, "auto_cancel_minutes"),
            free_shipping_from: cents(number(data, "free_shipping_from")),
            shipping_fee: cents(number(data, "shipping_fee")),
            carriers: list(data, "carriers").join(","),
            invoice_enabled: data
                .get("invoice_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            low_stock_default: int(data, "low_stock_default"),
            updated_at: crate::shop::now(),
        }
    }
}

impl LiveComponent for Settings {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let model = self
            .ctx
            .shop
            .settings()
            .await
            .map_err(|error| LiveError::unavailable(error.message().to_owned()))?;
        self.fill(&model);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        if self.form.apply(&event, ctx.fields()) || event.target.starts_with("field:") {
            return Ok(());
        }
        if event.target != "save" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let Some(data) = self.form.submit(
            &Validator::from_schema(Self::schema()),
            &Dehydrator::from_schema(Self::schema()),
            ctx,
        ) else {
            return Ok(());
        };
        match self.ctx.shop.save_settings(Self::model(&data)).await {
            Ok(saved) => {
                self.fill(&saved);
                ctx.notify("success", "店铺设置已保存，立即生效");
            }
            Err(error) => match error.field() {
                Some(field) => ctx.add_error(field.to_owned(), error.message().to_owned()),
                None => ctx.notify("danger", error.message().to_owned()),
            },
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("店铺设置".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let anchor = Anchor::make("设置分组").horizontal().links(
            GROUPS
                .iter()
                .map(|(key, heading)| AnchorLink::new(anchor_id(key), *heading)),
        );
        let form = render_form(
            ctx,
            Self::schema(),
            Button::make("保存设置")
                .action("save")
                .color(Color::Primary),
            None,
        );
        let body = view! {
            <div>
                {ctx.render_ref(&anchor)}
                {form}
            </div>
        };
        ResourcePage::make("店铺设置")
            .subheading(format!(
                "最近保存：{}",
                self.saved_at
                    .get(..16)
                    .unwrap_or_default()
                    .replace('T', " ")
            ))
            .render(ctx, body)
    }
}
