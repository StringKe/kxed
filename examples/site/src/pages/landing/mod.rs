//! 文档首页与各分区的导览。

mod overview;
mod plugins;

pub use overview::overview;

use crate::library::{Library, ReadingPath};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlDiv, HtmlH1, HtmlH2, HtmlLi, HtmlOl, HtmlP, HtmlSection, HtmlSpan,
    HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

const TASKS: &[(&str, &str, &str)] = &[
    (
        "写业务 API",
        "用同一个 Rust 函数提供 REST 和 RPC。",
        "docs/guide/02-procedures.md",
    ),
    (
        "接入数据库",
        "持久化业务数据，验证查询与增删改查。",
        "docs/guide/05-database.md",
    ),
    (
        "给接口加登录",
        "接入账号认证、会话与权限控制。",
        "docs/guide/07-auth.md",
    ),
    (
        "运行后台任务",
        "提交任务，查看重试和最终结果。",
        "docs/guide/10-tasks.md",
    ),
    (
        "搭建管理后台",
        "用 Fly 搭建表格、表单与管理页面。",
        "crates/livecell/docs/FLY-GUIDE.md",
    ),
    (
        "接入 Vite 与 SPA",
        "同步客户端类型，用同源代理调用后端。",
        "docs/guide/31-frontend-vite.md",
    ),
    (
        "部署多个实例",
        "选择组网方式，核对共享存储和服务前提。",
        "docs/guide/16-cluster.md",
    ),
];

pub fn linked() -> impl Iterator<Item = &'static str> {
    TASKS.iter().map(|(_, _, path)| *path)
}

pub(super) fn link(href: &str, class: &str, text: &str) -> Html {
    HtmlA::new()
        .class(class.to_owned())
        .href(href.to_owned())
        .data("livecell-navigate", "")
        .child(Html::text(text))
        .to_html()
}

pub(super) fn text(class: &str, body: &str) -> Html {
    HtmlP::new()
        .class(class.to_owned())
        .child(Html::text(body))
        .to_html()
}

pub fn intro(library: &Library) -> Html {
    let start = library.quick_start().map(quick_start).unwrap_or_default();
    let tasks = TASKS
        .iter()
        .filter_map(|(title, desc, path)| Some(entry(library.route(path)?, title, desc)));
    HtmlArticle::new()
        .class("site-prose site-landing")
        .child(HtmlH1::new().child(Html::text("文档")).to_html())
        .child(start)
        .child(list_section("按任务找教程", tasks))
        .child(reference_sections(library))
        .to_html()
}

pub(super) fn reference_sections(library: &Library) -> Html {
    let sections = library
        .sections()
        .iter()
        .filter(|section| section.key != "plugins")
        .map(|section| entry(&section.landing, &section.title, &section.summary))
        .chain([
            entry(
                "/plugins",
                "插件",
                "按用途选择官方插件，查 feature 与接入方式。",
            ),
            entry(
                "/components",
                "SDUI 组件库",
                "操作表单、表格和图表，查看组件源码。",
            ),
        ]);
    list_section("查阅文档", sections)
}

fn list_section(title: &str, items: impl Iterator<Item = Html>) -> Html {
    HtmlSection::new()
        .class("site-landing-block")
        .child(HtmlH2::new().child(Html::text(title)).to_html())
        .child(
            HtmlUl::new()
                .class("site-doc-index")
                .children(items)
                .to_html(),
        )
        .to_html()
}

fn entry(href: &str, title: &str, summary: &str) -> Html {
    HtmlLi::new()
        .child(link(href, "site-doc-index-title", title))
        .child(text("site-lesson-summary", summary))
        .to_html()
}

pub(super) fn steps(path: &ReadingPath) -> Html {
    let items = path
        .steps
        .iter()
        .enumerate()
        .map(|(index, (route, title))| {
            HtmlLi::new()
                .class("site-step-item")
                .child(
                    HtmlSpan::new()
                        .class("site-step-num")
                        .aria("hidden", "true")
                        .child(Html::text(&(index + 1).to_string()))
                        .to_html(),
                )
                .child(link(route, "site-step", title))
                .to_html()
        });
    HtmlOl::new().class("site-steps").children(items).to_html()
}

pub(super) fn topics(path: &ReadingPath) -> Html {
    let items = path.steps.iter().map(|(route, title)| {
        HtmlLi::new()
            .child(link(route, "site-step", title))
            .to_html()
    });
    HtmlUl::new().class("site-steps").children(items).to_html()
}

pub(super) fn quick_start(path: &ReadingPath) -> Html {
    HtmlSection::new()
        .class("site-quick-start")
        .child(
            HtmlDiv::new()
                .child(HtmlH2::new().child(Html::text(&path.title)).to_html())
                .child(text("site-quick-start-copy", &path.text))
                .to_html(),
        )
        .child(steps(path))
        .to_html()
}
