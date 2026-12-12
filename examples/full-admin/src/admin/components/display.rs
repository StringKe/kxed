//! 展示组件：以店铺热销商品与最近注册客户为例，展示头像、徽标、标签、折叠面板、标签页、骨架屏、浮层与详情条目。

use crate::admin::page::PageCtx;
use crate::shop::CURRENCY;
use kxed::plugins::livecell::sdui::{
    Avatar, AvatarGroup, Badge, BooleanEntry, Card, ClosureCtx, CodeEntry, Collapse, CollapsePanel,
    Color, ColorEntry, Divider, Grid, Highlight, HoverCard, IconEntry, Image, Indicator, Infolist,
    JsonEntry, Kbd, Lazy, NumberEntry, OfflineNotice, Popover, PreEscaped, RenderSink,
    RenderSsr as _, ResourcePage, Schema, SchemaComponent, SchemaNode, SchemaRender,
    SemiCircleLabelPosition, SemiCircleProgress, Skeleton, Spin, Split, Spoiler, StatusView, Tab,
    Tabs, Tag, TextEntry, Tooltip, UrlEntry, ViewState,
};
use kxed::plugins::livecell::{LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx};
use kxed::serde_json::{json, Value};
use kxed::view::view;

pub const PATH: &str = "/components/display";

/// 卡片正文是单列栅格，每个子元素各占一行；徽标、标签与高亮这类短语级组件收进一个段落才会同行排开。
/// 头像组与浮层锚点是块级元素，放进段落会被浏览器拆成空段落，只能各占一行。
struct InlineRow(Vec<SchemaNode>);

impl SchemaComponent for InlineRow {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        view! {
            <p>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    for (index, item) in self.0.iter().enumerate() {
                        if index > 0 {
                            sink.buf.push_text(" ");
                        }
                        item.render(ctx, sink);
                    }
                })}
            </p>
        }
        .render_to(sink);
    }
}

fn row(items: impl IntoIterator<Item = SchemaNode>) -> InlineRow {
    InlineRow(items.into_iter().collect())
}

pub struct Display {
    ctx: PageCtx,
    product: Value,
    customers: Vec<Value>,
}

impl Display {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            product: Value::Null,
            customers: Vec::new(),
        }
    }

    fn people(&self) -> Card {
        let group = self.customers.iter().take(8).fold(
            AvatarGroup::make().max(5usize),
            |group, customer| {
                group.avatar(Avatar::make(customer["name"].as_str().unwrap_or_default()))
            },
        );
        let vip = self
            .customers
            .iter()
            .filter(|customer| customer["level"] == "platinum")
            .count();
        let platinum = Indicator::make(Avatar::make("铂金会员").color(Color::Primary))
            .value(vip as u64)
            .color(Color::Danger);
        let labels = row([
            SchemaNode::component(Badge::make("铂金会员").color(Color::Primary)),
            SchemaNode::component(Tag::make("复购").color(Color::Success)),
            SchemaNode::component(Tag::make("大客户").color(Color::Warning)),
        ]);
        Card::make().title("最近注册的客户").schema(
            Schema::new()
                .component(group)
                .component(platinum)
                .component(labels),
        )
    }

    fn product(&self) -> Card {
        let product = &self.product;
        let name = product["name"].as_str().unwrap_or_default().to_owned();
        let image = Image::make(product["image"].as_str().unwrap_or_default(), name.as_str())
            .dimensions(96, 96)
            .rounded();
        let details = Infolist::make(json!({
            "name": name,
            "on_sale": product["on_sale"],
            "color": "#228be6",
            "attributes": product["attributes"].to_string(),
            "parameters": product["attributes"],
            "link": self.ctx.url(&format!("/products/{}", product["id"])),
            "price": product["price_min"],
        }))
        .columns(2u8)
        .entry(TextEntry::make("name").label("商品"))
        .entry(
            NumberEntry::make("price")
                .label("起售价")
                .currency(CURRENCY)
                .precision(2),
        )
        .entry(
            BooleanEntry::make("on_sale")
                .label("在售")
                .true_icon(PreEscaped("在售".to_owned()))
                .false_icon(PreEscaped("已下架".to_owned())),
        )
        .entry(
            IconEntry::make("on_sale")
                .label("上架标记")
                .boolean(
                    crate::admin::icons::svg("toggle"),
                    crate::admin::icons::svg("lock"),
                )
                .boolean_labels("已上架", "未上架"),
        )
        .entry(ColorEntry::make("color").label("主题色"))
        .entry(UrlEntry::make("link").label("详情地址"))
        .entry(
            CodeEntry::make("attributes")
                .label("参数原文")
                .column_span(2u16),
        )
        .entry(
            JsonEntry::make("parameters")
                .label("参数 JSON")
                .column_span(2u16),
        );
        let split = Split::make().component(image).weighted(5, details);
        Card::make()
            .title("热销商品")
            .schema(Schema::new().component(split))
    }

    fn overlays(&self) -> Card {
        let tip = Tooltip::make("把商品加入首页推荐位", Badge::make("推荐"));
        let pop = Popover::make("配送说明")
            .heading("配送说明")
            .schema(Schema::new().view("顺丰次日达覆盖江浙沪，其余地区 2 到 3 天。"));
        let hover = HoverCard::make("buyer", PreEscaped("查看买家".to_owned()))
            .schema(Schema::new().view("黄金会员，近 90 天下单 6 次。"));
        let keys = Kbd::keys(["Ctrl", "K"]);
        let found = Highlight::make("磁吸透明手机壳 支持无线充电")
            .terms(vec!["磁吸".to_owned(), "无线充电".to_owned()]);
        Card::make().title("浮层与快捷键").schema(
            Schema::new()
                .component(tip)
                .component(pop)
                .component(hover)
                .component(Divider::make().label("顶栏搜索"))
                .component(row([
                    SchemaNode::view("按"),
                    SchemaNode::component(keys),
                    SchemaNode::view("打开搜索，搜索结果里命中的词高亮："),
                ]))
                .component(row([SchemaNode::component(found)])),
        )
    }

    fn states(&self) -> Card {
        let rate = SemiCircleProgress::make(72.0)
            .label("好评率")
            .text("72%")
            .label_position(SemiCircleLabelPosition::Center);
        let panels = Collapse::make("faq").panels([
            CollapsePanel::make("return", "七天无理由退货")
                .schema(Schema::new().view("签收 7 天内、商品完好可申请退货，运费由买家承担。")),
            CollapsePanel::make("invoice", "如何开发票")
                .schema(Schema::new().view("在订单详情申请电子发票，1 个工作日内开具。")),
        ]);
        let tabs = Tabs::make("states").tabs([
            Tab::make("加载中").schema(
                Schema::new()
                    .component(Skeleton::make().rows(3u8))
                    .component(Spin::make().tip("正在加载订单")),
            ),
            Tab::make("空数据").schema(Schema::new().component(StatusView::make(ViewState::Empty))),
            Tab::make("离线").schema(
                Schema::new().component(
                    OfflineNotice::make()
                        .title("网络已断开")
                        .description("恢复连接后自动重试"),
                ),
            ),
        ]);
        let spoiler = Spoiler::make("policy").max_height("3rem").content(SchemaNode::view(
            "售后政策：签收后 7 天内无理由退货，15 天内质量问题换货，一年内免费保修。退换货请保留原包装与配件，赠品需一并退回。",
        ));
        Card::make().title("状态与折叠").schema(
            Schema::new()
                .component(row([SchemaNode::view("好评率")]))
                .component(rate)
                .component(panels)
                .component(tabs)
                .component(spoiler),
        )
    }
}

impl LiveComponent for Display {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let unavailable = |error: kxed::plugins::livecell::fly::ResourceError| {
            LiveError::unavailable(error.message().to_owned())
        };
        let best = self
            .ctx
            .shop
            .analysis(30)
            .await
            .map_err(unavailable)?
            .top
            .into_iter()
            .next()
            .map(|(name, _, _)| name);
        let products = self.ctx.shop.product_rows().await.map_err(unavailable)?;
        let at = products
            .iter()
            .position(|row| best.as_deref().is_some_and(|name| row["name"] == name))
            .unwrap_or(0);
        self.product = products.into_iter().nth(at).unwrap_or(Value::Null);
        self.customers = self.ctx.shop.customer_rows().await.map_err(unavailable)?;
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("展示组件".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let body = Grid::make(1u8).schema(
            Schema::new()
                .component(self.product())
                .component(self.people())
                .component(self.overlays())
                .component(self.states()),
        );
        ResourcePage::make("展示组件")
            .subheading("业务页里没有位置的展示类组件，数据取自本店")
            .render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&body, sink)),
                sink,
            );
    }
}
