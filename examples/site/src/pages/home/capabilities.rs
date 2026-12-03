//! 首页底部「全栈模块与文档入口」卡片矩阵。

use crate::layout::icons;
use crate::library::Library;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlDiv, HtmlH2, HtmlH3, HtmlLi, HtmlP, HtmlSection, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

struct Capability {
    title: &'static str,
    icon: &'static str,
    text: &'static str,
    pages: &'static [&'static str],
    extra: &'static [(&'static str, &'static str)],
}

const CAPABILITIES: [Capability; 8] = [
    Capability {
        title: "Procedure 与网络协议",
        icon: icons::GLOBE,
        text: "#[query]、#[mutation]、#[subscription] 一处声明同时暴露标准 REST 路由、/_rpc、gRPC 与 MCP，并与原生 HTTP、WebSocket、TCP、UDP 共存。",
        pages: &[
            "docs/PROCEDURE.md",
            "docs/guide/02-procedures.md",
            "docs/guide/18-http.md",
            "docs/guide/24-websocket.md",
        ],
        extra: &[],
    },
    Capability {
        title: "持久队列与实时状态",
        icon: icons::CLOCK,
        text: "内置持久 Task、Cron 周期计划、durable 事件订阅与全集群单实例串行的 Resident 实体，无需外部消息中间件。",
        pages: &[
            "docs/guide/10-tasks.md",
            "docs/guide/11-cron.md",
            "docs/guide/12-events.md",
            "docs/guide/14-residents.md",
        ],
        extra: &[],
    },
    Capability {
        title: "服务端驱动界面",
        icon: icons::LAYOUT,
        text: "纯服务端 Rust 声明页面结构与交互，浏览器按需增量更新 DOM；Fly 直接提供 CRUD 后台、仪表盘与多租户面板。",
        pages: &[
            "crates/livecell/docs/FLY-GUIDE.md",
            "crates/livecell/docs/FLY.md",
            "crates/livecell/docs/SDUI.md",
            "crates/livecell/docs/LIVECELL.md",
        ],
        extra: &[],
    },
    Capability {
        title: "前后端分离、多语言 SSR 与 SEO/GEO",
        icon: icons::TERMINAL,
        text: "内置 PHP/Blade 风格多语言模板 SSR（t()/csrf_field()/局部块刷新/单二进制嵌入）、SPA 首屏 <head> 与初始态注入、robots.txt/llms.txt/JSON-LD 原语及单文件 Vite 插件。",
        pages: &[
            "crates/plugins/docs/TEMPLATES.md",
            "docs/guide/21-i18n-templates.md",
            "docs/guide/31-frontend-vite.md",
            "docs/HTTP.md",
        ],
        extra: &[("web-spa 示例", "/examples/web-spa")],
    },
    Capability {
        title: "通用前端游戏框架",
        icon: icons::LAYERS,
        text: "@stringke/game-framework-{core,pixi,web} 基于 SolidJS、PixiJS 8、Spine 4.2 与 GSAP，提供 60/90/120fps 单时钟渲染，支持 Web、kxed-tauri 与移动端。",
        pages: &[
            "packages/game-framework-core/README.md",
            "packages/game-framework-pixi/README.md",
            "packages/game-framework-web/README.md",
            "desktop/README.md",
        ],
        extra: &[],
    },
    Capability {
        title: "数据、邮件与状态机",
        icon: icons::DATABASE,
        text: "SeaORM 连接池与串行迁移、多租户、状态机、复式账本、Redis 缓存锁、全文检索，以及 SMTP 多账号 / IMAP / POP3 邮件客户端。",
        pages: &[
            "docs/guide/05-database.md",
            "docs/guide/26-state-machine.md",
            "docs/guide/27-ledger.md",
            "crates/plugins/docs/MAIL.md",
        ],
        extra: &[],
    },
    Capability {
        title: "认证授权与安全",
        icon: icons::SHIELD,
        text: "可撤销 Session / Token、JWT、TOTP 两步验证、角色权限、Found<E> 对象级 Policy 防线、无状态 CSRF 与分档限流。",
        pages: &[
            "docs/guide/07-auth.md",
            "SECURITY.md",
            "docs/guide/23-signing-webhooks.md",
            "crates/plugins/docs/SECURITY.md",
        ],
        extra: &[],
    },
    Capability {
        title: "集群、共识与部署",
        icon: icons::SERVER,
        text: "强类型配置与 config check 启动预检，支持多实例横向扩容与可插拔 Raft 复制状态机，提供 Compose、K8s 与 EC2 编排清单。",
        pages: &[
            "docs/CONFIGURATION.md",
            "docs/guide/28-consensus.md",
            "docs/SCALING.md",
            "deploy/README.md",
        ],
        extra: &[],
    },
];

pub(super) fn capability_links() -> impl Iterator<Item = &'static str> {
    CAPABILITIES
        .iter()
        .flat_map(|capability| capability.pages.iter().copied())
}

pub(super) fn capabilities_section(library: &Library) -> Html {
    let cards = CAPABILITIES
        .iter()
        .filter_map(|item| render_capability(library, item));
    HtmlSection::new()
        .class("site-home-section")
        .child(
            HtmlDiv::new()
                .class("site-section-head")
                .child(
                    HtmlH2::new()
                        .class("site-home-heading")
                        .child(Html::text("全栈模块与文档入口"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-section-sub")
                        .child(Html::text(
                            "按需通过 Cargo feature 选入后端模块，并配套单文件 Vite 集成插件与前端游戏框架包，遵循统一契约与安全门禁。",
                        ))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-capabilities")
                .children(cards)
                .to_html(),
        )
        .to_html()
}

fn render_capability(library: &Library, capability: &Capability) -> Option<Html> {
    let docs: Vec<_> = capability
        .pages
        .iter()
        .filter_map(|path| library.doc(library.route(path)?))
        .collect();
    let first = docs.first()?;
    let pages = docs
        .iter()
        .map(|doc| link_item(&doc.route, &doc.title))
        .chain(
            capability
                .extra
                .iter()
                .map(|(label, route)| link_item(route, label)),
        );
    Some(
        HtmlDiv::new()
            .class("site-capability")
            .child(
                HtmlDiv::new()
                    .class("site-capability-head")
                    .child(
                        HtmlSpan::new()
                            .class("site-capability-icon")
                            .aria("hidden", "true")
                            .child(Html::dangerously_from_raw(capability.icon))
                            .to_html(),
                    )
                    .child(
                        HtmlH3::new()
                            .class("site-capability-title")
                            .child(
                                HtmlA::new()
                                    .href(first.route.clone())
                                    .data("livecell-navigate", "")
                                    .child(Html::text(capability.title))
                                    .to_html(),
                            )
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-capability-text")
                    .child(Html::text(capability.text))
                    .to_html(),
            )
            .child(
                HtmlUl::new()
                    .class("site-capability-links")
                    .children(pages)
                    .to_html(),
            )
            .to_html(),
    )
}

fn link_item(href: &str, title: &str) -> Html {
    HtmlLi::new()
        .child(
            HtmlA::new()
                .href(href.to_owned())
                .data("livecell-navigate", "")
                .child(Html::text(title))
                .to_html(),
        )
        .to_html()
}
