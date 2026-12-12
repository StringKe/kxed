//! 入口页 `/`：匿名可读，列出四种后台布局的入口、演示账号与「演示数据每次重启重置」的说明。

use crate::admin::VARIANTS;
use crate::brand;
use crate::shop::{DEMO_PASSWORD, DEMO_USERNAME, TENANT_NAME};
use kxed::plugins::livecell::sdui::{
    push_style, Alert, AlertKind, Card, Code, Grid, Link, Schema, SchemaNode, SchemaRender,
    Section, SimplePage, Surface,
};
use kxed::plugins::livecell::{style, LiveComponent, RenderCtx, RenderSink};

pub const PATH: &str = "/";

#[derive(Default)]
pub struct Home;

fn layout_card(name: &'static str, summary: &'static str, base: &'static str) -> Card {
    Card::make().title(name).surface(Surface::Auto).schema(
        Schema::new()
            .view(summary)
            .component(Link::make("进入", base).button().outlined()),
    )
}

impl LiveComponent for Home {
    fn title(&self) -> Option<String> {
        Some(format!("{TENANT_NAME} 演示后台"))
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let account = Alert::make(AlertKind::Info, "演示账号")
            .description("演示数据每次重启重置，可以放心增删改。")
            .actions(Schema::new().component(
                Code::inline(format!("用户名 {DEMO_USERNAME}  密码 {DEMO_PASSWORD}")).copyable(),
            ));
        let cards = VARIANTS.iter().fold(Schema::new(), |schema, variant| {
            schema.component(layout_card(variant.name, variant.summary, variant.base))
        });
        let layouts = Grid::make(2u8).schema(cards);
        let section = Section::make("选择后台布局")
            .description("四个入口共用同一份数据，登录一次即可切换")
            .surface(Surface::Plain)
            .schema(Schema::new().component(layouts));
        ctx.render(
            SimplePage::make()
                .wide()
                .brand(SchemaNode::view(brand::account_brand()))
                .heading(format!("{TENANT_NAME} 演示后台"))
                .subheading("同一套商品、订单、客户与店铺设置，挂在四种后台布局上")
                .child(account)
                .child(section),
            sink,
        );
        push_style(sink, style!(file: "assets/home.css"));
    }
}
