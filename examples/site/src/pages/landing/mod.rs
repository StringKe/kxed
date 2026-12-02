//! 站点生成的两种落地页：文档门户首页（`/docs`，给出新手四步路线、高频开发任务直达与各大区入口）
//! 与每个大区的总览（给出场景路线与按阅读顺序排列的全部篇目）。

mod overview;

pub use overview::overview;

use crate::layout::icons;
use crate::library::Library;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlDiv, HtmlH1, HtmlH2, HtmlLi, HtmlP, HtmlSection, HtmlSpan, HtmlUl,
    ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

const START_HERE: [&str; 4] = [
    "docs/guide/01-start.md",
    "docs/guide/02-procedures.md",
    "docs/guide/05-database.md",
    "docs/MODEL.md",
];

const QUICK_TASKS: [(&str, &str, &str, &str); 8] = [
    (
        icons::GLOBE,
        "写业务 API（REST + RPC）",
        "用 #[query]、#[mutation]、#[subscription] 声明类型化接口与参数校验。",
        "docs/PROCEDURE.md",
    ),
    (
        icons::DATABASE,
        "读写数据库与表迁移",
        "接入 SeaORM 连接池、分页查询、事务重试、多租户作用域与串行迁移。",
        "crates/plugins/docs/SEAORM.md",
    ),
    (
        icons::SHIELD,
        "登录认证与权限控制",
        "配置会话或 Token 登录、TOTP 两步验证、角色权限与对象级 Policy。",
        "docs/guide/07-auth.md",
    ),
    (
        icons::CLOCK,
        "后台任务与定时调度",
        "用 #[task] 提交持久队列任务，配置自动重试、死信重放与 Cron 计划。",
        "docs/guide/10-tasks.md",
    ),
    (
        icons::LAYOUT,
        "纯 Rust 搭建管理后台",
        "使用 Fly 与 SDUI 在服务端声明 CRUD 表格、表单、仪表盘与多租户面板。",
        "crates/livecell/docs/FLY-GUIDE.md",
    ),
    (
        icons::TERMINAL,
        "前后端分离与 Vite 集成",
        "用 ./app vite plugin 导出单文件插件，支持非根 base 同源代理 /_rpc、自动同步 TS 类型，并用 static_files.spas 托管多 SPA 与 clean_urls 伪静态。",
        "docs/guide/31-frontend-vite.md",
    ),
    (
        icons::LAYERS,
        "通用前端游戏框架",
        "使用 @stringke/game-framework-{core,pixi,web}（SolidJS + PixiJS 8 + Spine 4.2 + GSAP）构建 60/90/120fps 单时钟游戏。",
        "packages/game-framework-core/README.md",
    ),
    (
        icons::SERVER,
        "查配置键与多实例扩容",
        "查阅全量 TOML 配置键、环境变量覆盖规则，以及从单实例扩到多实例集群的核对表。",
        "docs/SCALING.md",
    ),
];

const GLOSSARY: &str = "docs/GLOSSARY.md";
const INTRO: &str = "按目的找文档：首次接触建议顺着「新手四步上手路线」跑通第一个服务；日常开发可从下方按任务直达对应指南与插件手册。";

pub fn linked() -> impl Iterator<Item = &'static str> {
    START_HERE
        .into_iter()
        .chain(QUICK_TASKS.iter().map(|(_, _, _, path)| *path))
        .chain([GLOSSARY])
}

fn section_icon(key: &str) -> &'static str {
    match key {
        "tutorial" => icons::TERMINAL,
        "concepts" => icons::LAYERS,
        "reference" => icons::BOOK,
        "architecture" => icons::CPU,
        "operations" => icons::SERVER,
        "faq" => icons::HELP,
        _ => icons::COMPASS,
    }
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
    let start = START_HERE.iter().enumerate().filter_map(|(index, path)| {
        let doc = library.doc(library.route(path)?)?;
        Some(card(
            &doc.route,
            &doc.title,
            &doc.summary,
            Badge::Step(index + 1),
        ))
    });
    let tasks = QUICK_TASKS.iter().filter_map(|(icon, title, desc, path)| {
        let route = library.route(path)?;
        Some(card(route, title, desc, Badge::Icon(icon)))
    });
    let sections = section_cards(library);
    HtmlArticle::new()
        .class("site-prose site-landing")
        .child(HtmlH1::new().child(Html::text("文档总览")).to_html())
        .child(text("site-lead", INTRO))
        .child(block("新手四步上手路线", "site-card-grid", start))
        .child(block("高频开发场景直达", "site-card-grid", tasks))
        .child(block("全部文档分区", "site-card-grid", sections))
        .child(
            HtmlDiv::new()
                .class("site-landing-foot")
                .child(text(
                    "site-landing-note",
                    "遇到陌生的概念或导出类型，可按 ⌘K 全局检索，或打开术语表查看一句话释义。",
                ))
                .child(link(
                    library.route(GLOSSARY).unwrap_or("/docs"),
                    "site-feature-link",
                    "查看术语表",
                ))
                .to_html(),
        )
        .to_html()
}

enum Badge<'a> {
    Step(usize),
    Icon(&'a str),
}

pub(super) fn section_cards(library: &Library) -> impl Iterator<Item = Html> + '_ {
    library
        .sections()
        .iter()
        .map(|section| {
            card(
                &section.landing,
                &section.title,
                &section.summary,
                Badge::Icon(section_icon(&section.key)),
            )
        })
        .chain([card(
            "/examples",
            "示例与在线演示",
            "全部 24 个只用公开 API 的独立可运行工程，附在线可登录后台演示与验证命令。",
            Badge::Icon(icons::COMPASS),
        )])
}

pub(super) fn block(title: &str, class: &str, cards: impl Iterator<Item = Html>) -> Html {
    HtmlSection::new()
        .class("site-landing-block")
        .child(HtmlH2::new().child(Html::text(title)).to_html())
        .child(
            HtmlUl::new()
                .class(class.to_owned())
                .children(cards)
                .to_html(),
        )
        .to_html()
}

fn card(href: &str, title: &str, summary: &str, badge: Badge<'_>) -> Html {
    let badge_html = match badge {
        Badge::Step(n) => HtmlSpan::new()
            .class("site-card-number")
            .child(Html::text(&format!("{n:02}")))
            .to_html(),
        Badge::Icon(svg) => HtmlSpan::new()
            .class("site-card-icon")
            .aria("hidden", "true")
            .child(Html::dangerously_from_raw(svg))
            .to_html(),
    };
    let head = HtmlDiv::new()
        .class("site-card-head")
        .child(badge_html)
        .child(
            HtmlSpan::new()
                .class("site-card-title")
                .child(Html::text(title))
                .to_html(),
        )
        .to_html();
    let mut anchor = HtmlA::new()
        .class("site-card")
        .href(href.to_owned())
        .data("livecell-navigate", "")
        .child(head);
    if !summary.is_empty() {
        anchor = anchor.child(
            HtmlSpan::new()
                .class("site-card-text")
                .child(Html::text(summary))
                .to_html(),
        );
    }
    HtmlLi::new()
        .class("site-card-item")
        .child(anchor.to_html())
        .to_html()
}
