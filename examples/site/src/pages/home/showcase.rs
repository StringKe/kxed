use crate::layout::icons;
use crate::library::{example_route, Library};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlCode, HtmlDiv, HtmlH2, HtmlH3, HtmlLi, HtmlP, HtmlSection, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

struct Capability {
    title: &'static str,
    icon: &'static str,
    text: &'static str,
    pages: &'static [&'static str],
}

const CAPABILITIES: [Capability; 6] = [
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
    },
    Capability {
        title: "数据、账本与状态机",
        icon: icons::DATABASE,
        text: "SeaORM 连接池与串行迁移、多租户作用域、持久化状态机、Sans-I/O 复式账本、Redis 缓存锁与全文检索。",
        pages: &[
            "docs/guide/05-database.md",
            "docs/guide/26-state-machine.md",
            "docs/guide/27-ledger.md",
            "docs/guide/09-search.md",
        ],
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
                            "按需通过 Cargo feature 选入模块，全部遵循统一的启动预检、就绪探针与有界停机生命周期。",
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
    let pages = docs.iter().map(|doc| {
        HtmlLi::new()
            .child(
                HtmlA::new()
                    .href(doc.route.clone())
                    .data("livecell-navigate", "")
                    .child(Html::text(&doc.title))
                    .to_html(),
            )
            .to_html()
    });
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

pub fn demo_showcase(demos: &[crate::config::Demo]) -> Html {
    if demos.is_empty() {
        return Html::default();
    }
    let cards = demos.iter().map(|demo| {
        let (title, summary, tags): (&str, &str, &[&str]) = match demo.example.as_str() {
            "full-admin" => (
                "电商与运营管理后台",
                "完整演示商品、订单、客户 CRUD、近 30 天销售分析图表、队列与死信监控、请求调试及 TOTP 两步登录。",
                &["Fly", "SeaORM", "队列看板", "TOTP"],
            ),
            "fly-tenant" => (
                "多租户 SaaS 协作后台",
                "演示租户隔离作用域 #[tenant]、成员邀请与角色管理、对象级权限控制及跨页面即时通知推送。",
                &["多租户", "RBAC", "Procedure", "实时通知"],
            ),
            "livecell-foundation" => (
                "Livecell 协议与底座体验站",
                "演示纯 Rust 服务端状态同步、WebSocket/POST 传输回退、跨页面 DOM Morph 导航、面板布局及流式直传；完整 SDUI 组件画廊见官网 /components。",
                &["Livecell", "DOM Morph", "直传上传", "无障碍"],
            ),
            other => (other, "可直接在线操作的完整示例部署。", &["kxed", "Livecell"]),
        };
        let chips = tags.iter().map(|tag| {
            HtmlSpan::new()
                .class("site-demo-chip")
                .child(Html::text(tag))
                .to_html()
        });
        let mut card = HtmlLi::new()
            .class("site-demo-card")
            .child(
                HtmlDiv::new()
                    .class("site-demo-card-head")
                    .child(
                        HtmlH3::new()
                            .class("site-demo-card-title")
                            .child(Html::text(title))
                            .to_html(),
                    )
                    .child(
                        HtmlCode::new()
                            .class("site-demo-card-slug")
                            .child(Html::text(&demo.example))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-demo-card-text")
                    .child(Html::text(summary))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-demo-chips")
                    .children(chips)
                    .to_html(),
            );
        if let Some(note) = &demo.note {
            card = card.child(
                HtmlP::new()
                    .class("site-demo-card-note")
                    .child(Html::text(note))
                    .to_html(),
            );
        }
        card.child(
            HtmlDiv::new()
                .class("site-demo-card-actions")
                .child(
                    HtmlA::new()
                        .class("site-button site-button-primary")
                        .href(demo.url.clone())
                        .attr("rel", "noopener")
                        .child(Html::text("打开在线演示"))
                        .to_html(),
                )
                .child(
                    HtmlA::new()
                        .class("site-button")
                        .href(example_route(&demo.example))
                        .data("livecell-navigate", "")
                        .child(Html::text("示例说明与源码"))
                        .to_html(),
                )
                .to_html(),
        )
        .to_html()
    });
    HtmlSection::new()
        .class("site-home-section")
        .child(
            HtmlDiv::new()
                .class("site-section-head")
                .child(
                    HtmlH2::new()
                        .class("site-home-heading")
                        .child(Html::text("在线演示应用"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-section-sub")
                        .child(Html::text(
                            "三个真实部署在生产容器上的完整示例应用，免本地编译即可直接在浏览器里登录体验。",
                        ))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlUl::new()
                .class("site-demo-showcase")
                .children(cards)
                .to_html(),
        )
        .to_html()
}
