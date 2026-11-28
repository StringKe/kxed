//! 入口页 `/`：匿名可读，列出四种后台布局的入口、演示账号与「演示数据每次重启重置」的说明。

use crate::admin::VARIANTS;
use crate::brand;
use crate::shop::{DEMO_PASSWORD, DEMO_USERNAME, TENANT_NAME};
use kxed::plugins::livecell::sdui::{
    Alert, AlertKind, Card, Code, Grid, Link, Schema, SchemaRender, Section, SimplePage, Surface,
};
use kxed::plugins::livecell::{style, Html, LiveComponent, RenderCtx};

pub const PATH: &str = "/";

#[derive(Default)]
pub struct Home;

fn layout_card(name: &'static str, summary: &'static str, base: &'static str) -> Card {
    Card::make().title(name).surface(Surface::Auto).schema(
        Schema::new()
            .html(Html::text(summary))
            .component(Link::make("进入", base).button().outlined()),
    )
}

impl LiveComponent for Home {
    fn title(&self) -> Option<String> {
        Some(format!("{TENANT_NAME} 演示后台"))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let account = Alert::make(AlertKind::Info, "演示账号")
            .description("演示数据每次重启重置，可以放心增删改。")
            .actions(Schema::new().component(
                Code::inline(format!("用户名 {DEMO_USERNAME}  密码 {DEMO_PASSWORD}")).copyable(),
            ));
        let layouts = VARIANTS.iter().fold(Grid::make(2u8), |grid, variant| {
            grid.child(ctx.render(layout_card(variant.name, variant.summary, variant.base)))
        });
        SimplePage::make()
            .wide()
            .brand(brand::account_brand())
            .heading(format!("{TENANT_NAME} 演示后台"))
            .subheading("同一套商品、订单、客户与店铺设置，挂在四种后台布局上")
            .child(ctx.render(account))
            .child(
                ctx.render(
                    Section::make("选择后台布局")
                        .description("四个入口共用同一份数据，登录一次即可切换")
                        .surface(Surface::Plain)
                        .child(layouts.render()),
                ),
            )
            .render()
            .style(style!(file: "assets/home.css"))
    }
}
