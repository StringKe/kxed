//! 同一套 Resource、页面与 service 挂在四个 Panel 上，每个 Panel 一种后台布局：
//! `/admin` 左侧栏，`/top` 顶部导航定宽，`/mix` 顶栏一级加侧栏二级并带多标签页栏，`/compact` 侧栏收成图标、顶栏不固定、铺满。

mod analysis;
mod categories;
mod components;
mod coupons;
mod customers;
mod exceptions;
mod icons;
mod layout_switch;
mod market_rules;
mod orders;
pub(crate) mod page;
mod place;
pub(crate) mod products;
mod quick_edit;
mod results;
mod settings;
mod stock;
mod workbench;

use crate::shop::{Members, Shop};
use kxed::plugins::livecell::fly::{Label, Layout, Panel, PanelBadge, ResourcePageKind};
use kxed::plugins::livecell::sdui::{Brand, ContentWidth, RouteSkeleton};
use kxed::plugins::livecell::{FlyPanels, LivecellRuntime};

/// 登录后进入的页面。
pub const HOME: &str = "/admin";

pub struct Variant {
    pub id: &'static str,
    pub base: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub layout: Layout,
}

pub const VARIANTS: [Variant; 4] = [
    Variant {
        id: "admin",
        base: "/admin",
        name: "左侧栏",
        summary: "侧栏导航，顶栏固定，内容区宽版",
        layout: Layout::side(),
    },
    Variant {
        id: "top",
        base: "/top",
        name: "顶部导航",
        summary: "导航横排在顶栏，内容区定宽居中",
        layout: Layout::top().width(ContentWidth::Normal),
    },
    Variant {
        id: "mix",
        base: "/mix",
        name: "混合布局",
        summary: "顶栏放一级分组，侧栏放当前分组的页面，带多标签页栏",
        layout: Layout::mix().tabs_bar(),
    },
    Variant {
        id: "compact",
        base: "/compact",
        name: "紧凑铺满",
        summary: "侧栏收成图标，顶栏随页面滚动，内容区铺满",
        layout: Layout::side()
            .collapsed_sidebar()
            .without_fixed_header()
            .width(ContentWidth::Full),
    },
];

type Failure = Box<dyn std::error::Error + Send + Sync>;

pub fn register(ready: &FlyPanels, runtime: &LivecellRuntime) -> Result<(), Failure> {
    let shop = Shop::new(ready.connection()).with_live(runtime.clone());
    let members = Members::new(ready.accounts());
    for variant in &VARIANTS {
        panel(variant, &shop, &members, ready).register(runtime)?;
    }
    Ok(())
}

fn label(text: &'static str, icon: &'static str) -> Label {
    Label::new(move |_page| text).icon(icons::svg(icon))
}

/// 「订单」条目上的待发货数：订单写入后经 `shop::orders::TOPIC` 实时刷新，数量上升时提醒。
fn awaiting_shipment(shop: &Shop) -> PanelBadge {
    let shop = shop.clone();
    PanelBadge::count(move |_viewer| {
        let shop = shop.clone();
        async move { shop.awaiting_shipment().await }
    })
    .topic(crate::shop::orders::TOPIC)
    .alert_on_increase()
}

fn panel(variant: &Variant, shop: &Shop, members: &Members, ready: &FlyPanels) -> Panel {
    let ctx = page::PageCtx::new(shop.clone(), members.clone(), variant.base);
    let (workbench, analysis, place, settings, market_rules, quick) = (
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
    );
    let (placed, failed, detail) = (ctx.clone(), ctx.clone(), ctx.clone());
    Panel::new(variant.id, variant.base, ready.accounts())
        .brand(
            Brand::make(crate::brand::SHOP_NAME)
                .logo_image(crate::brand::LOGO_MARK, "")
                .url(variant.base),
        )
        .layout(variant.layout)
        .with_global_search()
        .topbar_item(layout_switch::item(variant.base))
        .group(label("仪表盘", "home"), |panel| {
            panel
                .dashboard("/", move || workbench::Workbench::new(workbench.clone()))
                .page(analysis::PATH, label("分析页", "chart"), move || {
                    analysis::Analysis::new(analysis.clone())
                })
                .skeleton(RouteSkeleton::Dashboard)
        })
        .group(label("商品管理", "box"), |panel| {
            panel
                .resource(products::Products::new(ctx.clone()))
                .resource(categories::Categories::new(ctx.clone()))
                .resource(stock::StockMoves::new(ctx.clone()))
                .page(
                    quick_edit::PATH,
                    label("上下架与预警", "toggle"),
                    move || quick_edit::QuickEdit::new(quick.clone()),
                )
        })
        .group(label("订单管理", "receipt"), |panel| {
            panel
                .resource(orders::Orders::new(ctx.clone()))
                .badge(awaiting_shipment(shop))
                .hidden_page(orders::DETAIL, move || {
                    orders::detail::OrderDetail::new(detail.clone())
                })
                .page(place::PATH, label("代客下单", "cart"), move || {
                    place::Place::new(place.clone())
                })
                .hidden_page(results::PLACED, move || {
                    results::Placed::new(placed.clone())
                })
                .hidden_page(results::FAILED, move || {
                    results::Failed::new(failed.clone())
                })
        })
        .group(label("客户与营销", "users"), |panel| {
            let customers = customers::Customers::new(ctx.clone());
            panel
                .resource(customers.clone())
                .resource_page_override::<customers::Customers, _, _>(
                    ResourcePageKind::List,
                    move |_| Ok(customers::list_page(customers.clone())),
                )
                .resource(coupons::Coupons::new(ctx.clone()))
        })
        .group(label("系统设置", "settings"), |panel| {
            panel
                .page(
                    settings::PATH,
                    label("店铺设置", "settings"),
                    move || settings::Settings::new(settings.clone()),
                )
                .skeleton(RouteSkeleton::TabbedForm)
                .fly_page(move || market_rules::MarketRules::new(market_rules.clone()))
        })
        .group(label("异常页", "alert"), |panel| {
            let base = variant.base;
            panel
                .page(
                    exceptions::FORBIDDEN,
                    label("403 无权访问", "lock"),
                    move || exceptions::Exception::forbidden(base),
                )
                .page(
                    exceptions::NOT_FOUND,
                    label("404 页面不存在", "search"),
                    move || exceptions::Exception::not_found(base),
                )
                .page(
                    exceptions::SERVER_ERROR,
                    label("500 服务出错", "alert"),
                    move || exceptions::Exception::server_error(base),
                )
        })
        .group(label("组件演示", "grid"), |panel| {
            components::register(panel, &ctx)
        })
}
