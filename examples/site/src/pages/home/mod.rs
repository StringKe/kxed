//! 首页：Hero 双模切换展台、四大核心工程支柱、7-Tab 代码走查台、「这个站点自己在运行」实时后端沙盒、在线演示橱窗与全栈模块矩阵。

mod capabilities;
mod showcase;

pub use showcase::demo_showcase;

use super::{features, live, Site};
use crate::demos::Host;
use crate::layout::{icons, shell, Place, Shell};
use crate::library::{code_block, Library};
use crate::live::Backend;
use crate::meta::PageMeta;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlCode, HtmlDiv, HtmlH1, HtmlH2, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveResult,
    MountCtx, RenderCtx, StreamItem, StreamSpec,
};
use std::sync::Arc;

const START: &str = "docs/guide/01-start.md";
const TITLE: &str = "kxed - 一份代码，一个 binary，一个或多个实例";
const DESCRIPTION: &str = "kxed 是内聚型 Rust 后端框架：一份 #[query] / #[mutation] / #[subscription] 同时暴露标准 REST 与 RPC，内置持久任务、有状态实体与服务端界面，同一个 binary 零改代码扩成集群。";

const HERO_CODE: &str = "use kxed::prelude::*;\n\n#[derive(Serialize, Deserialize, Validate, ToSchema)]\npub struct CreateOrder {\n    #[garde(length(chars, min = 1, max = 64))]\n    pub sku: String,\n    #[garde(range(min = 1, max = 999))]\n    pub qty: u32,\n}\n\n/// 同时挂载 POST /orders (201)、/_rpc/orders.create 与 OpenAPI\n#[mutation(name = \"orders.create\", post = \"/orders\", status = 201)]\nasync fn create_order(\n    ctx: &AppCtx,\n    input: CreateOrder,\n) -> Result<OrderView, AppErr> {\n    orders::insert(ctx.db()?, input).await\n}";

const QUICK_CMD: &str = concat!(
    "cargo new my-app && cd my-app\ncargo add kxed@",
    env!("CARGO_PKG_VERSION"),
    " # 或在 Cargo.toml 添加 kxed = \"",
    env!("CARGO_PKG_VERSION"),
    "\""
);

const HERO_ART: &str = include_str!("../../../assets/hero.svg");

const PILLARS: [(&str, &str, &str, &str); 4] = [
    (
        icons::GLOBE,
        "#[query] · #[mutation]",
        "一套契约，多端暴露",
        "写一个业务函数，自动获得标准 REST 路由、/_rpc、OpenAPI 3.1 与多语言强类型 SDK。",
    ),
    (
        icons::CLOCK,
        "#[task] · #[resident]",
        "内置持久队列与实体",
        "无需额外部署消息中间件，单个 binary 自带持久 Task、Cron 定时计划、可靠事件与单实例串行 Resident。",
    ),
    (
        icons::LAYOUT,
        "Livecell · Templates · SPA",
        "多语言模板 SSR、后台与 SPA 托管",
        "支持 PHP/Blade 风格多语言模板 SSR（t()/csrf_field()/局部刷新/单二进制嵌入）、Fly 纯 Rust 后台、SPA 首屏 <head> 与初始态注入以及内置 SEO/GEO 原语。",
    ),
    (
        icons::SERVER,
        "Fabric Mesh",
        "单 binary 零改代码扩多实例",
        "单实例零外部依赖跑通，扩到多实例集群时按环境选择组网方式（multicast / storage / seeds），分摊任务并重平衡有状态房间。",
    ),
];

pub fn linked() -> impl Iterator<Item = &'static str> {
    capabilities::capability_links().chain([START])
}

pub struct HomePage {
    search: GlobalSearchState,
    library: Arc<Library>,
    backend: Backend,
    demos: Host,
    demo_sites: Arc<Vec<crate::config::Demo>>,
}

impl HomePage {
    pub fn new(site: &Site) -> Self {
        Self {
            search: site.search(),
            library: site.library.clone(),
            backend: site.backend.clone(),
            demos: Host::default(),
            demo_sites: site.demos.clone(),
        }
    }
}

impl LiveComponent for HomePage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.demos = Host::open(&live::blocks(), &self.backend);
        self.demos.mount(ctx).await
    }

    fn title(&self) -> Option<String> {
        Some(TITLE.into())
    }

    fn head(&self) -> Vec<HeadTag> {
        PageMeta::home(
            DESCRIPTION,
            env!("CARGO_PKG_VERSION"),
            &self.library.repository,
        )
        .head_tags(TITLE)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.demos.control(&event, ctx) {
            return Ok(());
        }
        let viewer = ctx.viewer().clone();
        if self.search.handle_event(&event, &viewer).await.is_applied() {
            return Ok(());
        }
        self.demos.event(event, ctx).await
    }

    fn streams(&self) -> Vec<StreamSpec> {
        self.demos.streams()
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.demos.on_stream(item, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let button = |label: &str, href: &str, class: &str| {
            HtmlA::new()
                .class(class.to_owned())
                .href(href.to_owned())
                .data("livecell-navigate", "")
                .child(Html::text(label))
                .to_html()
        };
        let title = ["一份代码，", "一个 binary，", "一个或多个实例"].map(|phrase| {
            HtmlSpan::new()
                .class("site-hero-phrase")
                .child(Html::text(phrase))
                .to_html()
        });
        let copy = HtmlDiv::new()
            .class("site-hero-copy")
            .child(HtmlH1::new().class("site-hero-title").children(title).to_html())
            .child(
                HtmlP::new()
                    .class("site-hero-lead")
                    .child(Html::text(
                        "开箱即用的全栈内聚 Rust 后端框架。把业务接口、数据库与认证、持久任务队列、有状态房间和纯 Rust 管理后台收进同一个可执行文件，从单机开发到多机集群无需改一行代码。",
                    ))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-actions")
                    .child(button(
                        "5 分钟快速上手",
                        self.library.route(START).unwrap_or("/docs/guide"),
                        "site-button site-button-primary site-button-lg",
                    ))
                    .child(button("全组件实时展厅", "/components", "site-button site-button-lg"))
                    .child(button("浏览文档总览", "/docs", "site-button site-button-lg"))
                    .child(button("在线演示与示例", "/examples", "site-button site-button-lg"))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-hero-cmd")
                    .child(Html::dangerously_from_raw(code_block("bash", QUICK_CMD)))
                    .to_html(),
            )
            .child(self.demos.render("presence/viewers", ctx));

        let hero = HtmlSection::new().class("site-hero").child(
            HtmlDiv::new()
                .class("site-hero-inner")
                .child(copy.to_html())
                .child(hero_visual())
                .to_html(),
        );

        let main = HtmlDiv::new()
            .class("site-home")
            .child(hero.to_html())
            .child(pillars_section())
            .child(features::features(&self.library, &self.demos, &ctx))
            .child(live::section(&self.library, &self.demos, &ctx))
            .child(demo_showcase(&self.demo_sites))
            .child(capabilities::capabilities_section(&self.library))
            .to_html();
        shell(
            &ctx,
            Shell {
                library: &self.library,
                place: Place::Home,
                search: &self.search,
                sidebar: None,
                main,
                toc: &[],
            },
        )
    }
}

fn pillars_section() -> Html {
    let cards = PILLARS.iter().map(|(icon, code, title, body)| {
        HtmlDiv::new()
            .class("site-pillar")
            .child(
                HtmlDiv::new()
                    .class("site-pillar-top")
                    .child(
                        HtmlSpan::new()
                            .class("site-pillar-icon")
                            .aria("hidden", "true")
                            .child(Html::dangerously_from_raw(*icon))
                            .to_html(),
                    )
                    .child(
                        HtmlCode::new()
                            .class("site-pillar-code")
                            .child(Html::text(code))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(
                HtmlH2::new()
                    .class("site-pillar-title")
                    .child(Html::text(title))
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-pillar-text")
                    .child(Html::text(body))
                    .to_html(),
            )
            .to_html()
    });
    HtmlSection::new()
        .class("site-pillars")
        .aria("label", "核心工程优势")
        .children(cards)
        .to_html()
}

fn hero_visual() -> Html {
    let tab_btn = |id: &str, label: &str| {
        HtmlButton::new()
            .r#type("button")
            .class("site-hero-tab")
            .attr("x-on:click", format!("select('{id}')"))
            .aria("selected", if id == "code" { "true" } else { "false" })
            .attr("x-bind:aria-selected", format!("ariaSelected('{id}')"))
            .role("tab")
            .child(Html::text(label))
            .to_html()
    };
    HtmlDiv::new()
        .class("site-hero-visual")
        .attr("x-data", "siteTabs('code')")
        .child(
            HtmlDiv::new()
                .class("site-hero-window-bar")
                .child(
                    HtmlDiv::new()
                        .class("site-hero-dots")
                        .aria("hidden", "true")
                        .child(HtmlSpan::new().to_html())
                        .child(HtmlSpan::new().to_html())
                        .child(HtmlSpan::new().to_html())
                        .to_html(),
                )
                .child(
                    HtmlDiv::new()
                        .class("site-hero-tabs")
                        .role("tablist")
                        .aria("label", "首屏视图切换")
                        .attr("x-on:keydown", "tabKey($event)")
                        .child(tab_btn("code", "一套契约 · 双模暴露"))
                        .child(tab_btn("cluster", "单 binary · 多实例集群"))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-hero-pane")
                .attr("x-show", "isSelected('code')")
                .child(
                    HtmlDiv::new()
                        .class("site-hero-code")
                        .child(Html::dangerously_from_raw(code_block("rust", HERO_CODE)))
                        .to_html(),
                )
                .child(
                    HtmlDiv::new()
                        .class("site-hero-badges")
                        .children(
                            [
                                "POST /orders -> 201",
                                "POST /_rpc/orders.create",
                                "OpenAPI 3.1 自动导出",
                                "TS / Java / PHP SDK",
                            ]
                            .map(|tag| {
                                HtmlCode::new()
                                    .class("site-hero-badge")
                                    .child(Html::text(tag))
                                    .to_html()
                            }),
                        )
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-hero-pane site-hero-art-pane")
                .attr("x-show", "isSelected('cluster')")
                .attr("x-cloak", "")
                .child(Html::dangerously_from_raw(HERO_ART.to_owned()))
                .to_html(),
        )
        .to_html()
}
