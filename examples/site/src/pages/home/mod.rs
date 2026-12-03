//! 产品首页与可运行的接口演示。

mod proof;
mod showcase;
mod topology;

pub(super) use showcase::demo_showcase;

use super::{search_event, Site};
use crate::layout::{shell, Place, Shell};
use crate::meta::PageMeta;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlCode, HtmlDiv, HtmlH1, HtmlH2, HtmlLi, HtmlOl, HtmlP, HtmlPre, HtmlSection,
    HtmlSpan, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveResult,
    RenderCtx,
};

const TITLE: &str = "kxed · 用 Rust 写后端，从单机跑到集群";
const DESCRIPTION: &str = "用 Rust 写业务接口、后台任务和管理后台。一个业务函数可以同时提供 REST 与 RPC，同一个可执行文件可配置成单实例或多实例运行。";
const CLUSTER_EXAMPLE: &str = include_str!("../../../../procedure-cluster/README.md");

pub struct HomePage {
    search: GlobalSearchState,
    site: Site,
}

impl HomePage {
    pub fn new(site: &Site) -> Self {
        Self {
            search: site.search(),
            site: site.clone(),
        }
    }
}

impl LiveComponent for HomePage {
    fn title(&self) -> Option<String> {
        Some(TITLE.into())
    }

    fn head(&self) -> Vec<HeadTag> {
        PageMeta::home(
            DESCRIPTION,
            env!("CARGO_PKG_VERSION"),
            &self.site.library.repository,
        )
        .head_tags(TITLE)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        search_event(&mut self.search, event, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let library = &self.site.library;
        let start = library
            .quick_start()
            .and_then(|path| path.steps.first())
            .map_or("/docs/guide", |(route, _)| route.as_str());
        let main = HtmlDiv::new()
            .class("site-home")
            .child(hero(start))
            .child(
                HtmlDiv::new()
                    .class("site-home-demo")
                    .id("try-request")
                    .child(proof::panel(&library.repository))
                    .to_html(),
            )
            .child(demo_showcase(&self.site.demos))
            .child(cluster())
            .to_html();
        shell(
            &ctx,
            Shell {
                library,
                place: Place::Home,
                search: &self.search,
                sidebar: None,
                main,
                toc: &[],
            },
        )
    }
}

fn action(href: &str, class: &str, label: &str) -> Html {
    HtmlA::new()
        .href(href.to_owned())
        .class(class.to_owned())
        .data("livecell-navigate", "")
        .child(Html::text(label))
        .to_html()
}

fn hero(start: &str) -> Html {
    let title = HtmlH1::new()
        .class("site-hero-title")
        .child(
            HtmlSpan::new()
                .child(Html::text("用 Rust 写后端"))
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .child(Html::text("从单机跑到集群"))
                .to_html(),
        )
        .to_html();
    let copy = HtmlDiv::new()
        .class("site-hero-copy")
        .child(title)
        .child(HtmlP::new().class("site-hero-lead")
            .child(Html::text("用同一份 Rust 代码写接口、后台任务与有状态服务。构建一个可执行文件，本地启动一个实例，部署时按需组成集群。"))
            .to_html())
        .child(HtmlDiv::new().class("site-actions")
            .child(action(start, "site-button site-button-primary site-button-lg", "快速上手"))
            .child(HtmlA::new().href("#try-request").class("site-hero-example-link")
                .child(Html::text("试一次请求")).to_html())
            .to_html())
        .to_html();
    HtmlSection::new()
        .class("site-hero")
        .child(
            HtmlDiv::new()
                .class("site-hero-inner")
                .child(copy)
                .child(topology::diagram())
                .to_html(),
        )
        .to_html()
}

fn cluster() -> Html {
    let stages = [
        ("提交任务", "一个实例接收请求，将任务写入共享 SQLite。"),
        ("执行进程退出", "已领取任务仍在共享存储中。"),
        ("另一个进程接管", "租约到期后，存活实例领取任务并完成。"),
    ];
    HtmlSection::new().class("site-cluster").id("cluster-run")
        .child(HtmlDiv::new().class("site-cluster-copy")
            .child(HtmlH2::new().child(Html::text("两个实例接管同一个任务")).to_html())
            .child(HtmlP::new()
                .child(Html::text("同一个可执行文件启动两个进程。退出正在执行任务的进程后，另一个进程接管并完成任务。下方是一次本地双进程测试的记录。"))
                .to_html())
            .child(action("/examples/procedure-cluster#一次接管实录", "site-hero-example-link", "查看实录与复现步骤"))
            .to_html())
        .child(HtmlDiv::new().class("site-cluster-trace")
            .child(HtmlOl::new().children(stages.into_iter().map(|(title, description)| {
                HtmlLi::new()
                    .child(HtmlDiv::new().class("site-cluster-stage").child(Html::text(title)).to_html())
                    .child(HtmlP::new().child(Html::text(description)).to_html())
                    .to_html()
            })).to_html())
            .child(cluster_record())
            .child(HtmlCode::new()
                .child(Html::text("cargo test --locked -p kxed-example-procedure-cluster"))
                .to_html())
            .to_html())
        .to_html()
}

fn cluster_record() -> Html {
    let record = CLUSTER_EXAMPLE
        .split_once("\n## 一次接管实录\n")
        .and_then(|(_, example)| example.split_once("```text\n"))
        .and_then(|(_, example)| example.split_once("\n```"))
        .map(|(record, _)| record);
    record
        .map(|record| {
            HtmlPre::new()
                .class("site-cluster-log")
                .data("site-cluster-record", "")
                .child(HtmlCode::new().child(Html::text(record)).to_html())
                .to_html()
        })
        .unwrap_or_default()
}
