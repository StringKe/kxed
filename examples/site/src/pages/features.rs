//! 首页五大核心能力交互切换展台：一个紧凑的 5-Tab 切换容器替代冗长的纵向堆叠，零服务端往返秒切代码示例、实时任务与后台预览。

use super::live;
use crate::brand::{SCREEN_DARK, SCREEN_LIGHT};
use crate::demos::Host;
use crate::library::{code_block, diagram, Library};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDd, HtmlDiv, HtmlDl, HtmlDt, HtmlH2, HtmlH3, HtmlImg, HtmlP,
    HtmlSection, ToHtml,
};
use kxed::plugins::livecell::sdui::{Html, RenderCtx};

const PROCEDURE: &str = "#[query(name = \"orders.get\", public, get = \"/api/orders/{id}\")]\nasync fn get_order(_ctx: &AppCtx, input: LookupOrder) -> Result<OrderView, AppErr> {\n    Ok(OrderView { id: input.id, sku: \"A-1\".into(), qty: 2 })\n}\n\n#[mutation(\n    name = \"orders.ship\",\n    role = \"admin\",\n    can = \"ship\",\n    post = \"/api/orders/{id}/ship\",\n    status = 204,\n)]\nasync fn ship_order(ctx: &AppCtx, found: Found<Entity>) -> Result<(), AppErr> {\n    orders::mark_shipped(ctx.db()?, found.id).await\n}";

const TASK: &str = "#[task(dead_letter, retry = \"at_least_once\")]\nimpl NormalTask for WordCount {\n    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> {\n        u32::try_from(self.text.split_whitespace().count())\n            .map_err(|_| AppErr::unprocessable(\"text has too many words\"))\n    }\n}\n\nlet handle = ctx.submit(WordCount { text: request.text }).await?;\nlet words = handle.output().await?;";

const RESIDENT: &str = "#[resident(idle = \"5m\")]\npub struct Room { online: u32, messages: u64 }\n\n#[handles]\nimpl Handles<PostMessage> for Room {\n    type Reply = u64;\n    async fn handle(&mut self, msg: PostMessage, ctx: &ResidentCtx) -> Result<u64, AppErr> {\n        self.messages += 1;\n        let topic = format!(\"room.{}\", ctx.id());\n        ctx.broadcast(&topic, msg.into_event()).await?;\n        Ok(self.messages)\n    }\n}";

const CLUSTER: &str = "# config/fabric.toml（全体实例共用同一份静态配置，通过环境变量 KXED__FABRIC__PSK 注入 >= 32 字节共享密钥）\nadvertise_cidr = \"private\"\n\n[cluster]\nbind = \"0.0.0.0:7900\"\n\n# 按环境选择组网方式：本机或局域网用 \"multicast\"，云 VPC 用 \"storage\"，K8s 固定种子用 \"seeds\"\n[discovery]\nmode = \"storage\"\n\n[placement]\nexpected_nodes = 3";

include!(concat!(env!("OUT_DIR"), "/cluster_diagram.rs"));

enum Visual {
    Code(&'static str, &'static str),
    CodeDemo(&'static str, &'static str, &'static str),
    Screen,
    Cluster,
}

struct Feature {
    tab: &'static str,
    title: &'static str,
    text: &'static str,
    terms: &'static [(&'static str, &'static str)],
    link: (&'static str, &'static str),
    visual: Visual,
}

const FEATURES: [Feature; 5] = [
    Feature {
        tab: "Procedure 双模契约",
        title: "写一个业务函数，同时拥有标准 REST 与强类型 RPC",
        text: "#[query]、#[mutation]、#[subscription] 在核心流水线里统一完成身份解析、角色权限、Validate 参数校验、Found<E> 记录绑定与 Policy 对象级授权。同一函数同时服务 REST 路由、/_rpc、Livecell、Tauri IPC、gRPC 与 MCP。",
        terms: &[
            (
                "Procedure",
                "带类型的服务端业务函数，八步安全流水线保证函数体未获授权绝不执行。",
            ),
            (
                "Found<E>",
                "按主键自动加载数据库记录并叠加租户与软删除过滤，强制配合 can 策略授权。",
            ),
        ],
        link: ("阅读 Procedure 教程", "docs/guide/02-procedures.md"),
        visual: Visual::Code("rust", PROCEDURE),
    },
    Feature {
        tab: "持久后台任务",
        title: "持久队列、定时调度与可靠事件内建在同一个 binary",
        text: "#[task] 编译期自动登记，调用 ctx.submit 即可异步入队或随业务数据库事务原子同提交。重试退避、死信保留、互斥锁与队列并发直接声明在宏属性上，切换 SQLite、PostgreSQL、MySQL 或 Redis 无需改动业务代码。",
        terms: &[
            (
                ".within(&txn)",
                "让后台任务或 durable 事件与业务 SQL 写入在同一个数据库事务里提交，不丢消息。",
            ),
            (
                "死信",
                "重试耗尽仍未成功的任务记录，支持用命令行或管理后台查看并重放。",
            ),
        ],
        link: ("阅读后台任务教程", "docs/guide/10-tasks.md"),
        visual: Visual::CodeDemo("rust", TASK, "task/doc-stats"),
    },
    Feature {
        tab: "有状态 Resident",
        title: "按业务 ID 全集群单实例串行，告别复杂的分布式锁",
        text: "房间、牌桌、实时文档或设备会话声明为 #[resident] 后，集群内任意节点收到 ctx.resident::<Room>(id).call(..) 都会透明路由到当前唯一 owner 实例串行执行，节点下线自动经接管门控安全迁移。",
        terms: &[
            (
                "Resident",
                "全集群同一时刻至多存在一个激活实例的有状态实体，方法调用天然互斥。",
            ),
            (
                "fence",
                "每次激活单调递增的纪元令牌，用于拦截前任节点延迟到达的过期存储写入。",
            ),
        ],
        link: ("阅读 Resident 教程", "docs/guide/14-residents.md"),
        visual: Visual::Code("rust", RESIDENT),
    },
    Feature {
        tab: "纯 Rust 管理后台",
        title: "无需前端打包链路，用服务端 Rust 搭出企业级后台",
        text: "Fly 在 SDUI 组件库之上提供完整的 Panel、Resource CRUD 表格与表单、全局搜索、CSV 导入导出、队列看板与带 TOTP 的多租户账户体系，浏览器只负责轻量 DOM 差量更新。",
        terms: &[
            (
                "SDUI",
                "Server-Driven UI：界面结构与交互状态留在服务端 Rust，天然复用后端权限模型。",
            ),
            (
                "Resource",
                "围绕业务实体声明列表筛选、新建编辑表单、行级动作与回收站的后台模块。",
            ),
        ],
        link: ("阅读 Fly 后台教程", "crates/livecell/docs/FLY-GUIDE.md"),
        visual: Visual::Screen,
    },
    Feature {
        tab: "零改代码扩多实例",
        title: "从单实例扩到多实例集群，业务代码一行不改",
        text: "全部实例共用同一份 config/fabric.toml，按环境选择组网方式（multicast / storage / seeds），Fabric 加密网格即同步成员视图、分摊持久任务并按 HRW 一致性哈希重平衡 Resident 归属。",
        terms: &[
            (
                "Fabric",
                "框架内置的节点间成员发现与加密传输层，对业务代码完全透明。",
            ),
            (
                "HRW",
                "最高随机权重哈希：全体节点根据一致成员视图独立算出相同 owner，无单点主节点。",
            ),
        ],
        link: ("阅读多实例集群教程", "docs/guide/16-cluster.md"),
        visual: Visual::Cluster,
    },
];

pub fn linked() -> impl Iterator<Item = &'static str> {
    FEATURES.iter().map(|feature| feature.link.1)
}

pub fn features(library: &Library, demos: &Host, ctx: &RenderCtx<'_>) -> Html {
    let tabs = FEATURES.iter().enumerate().map(|(index, feature)| {
        HtmlButton::new()
            .r#type("button")
            .class("site-showcase-tab")
            .role("tab")
            .aria("selected", if index == 0 { "true" } else { "false" })
            .attr("x-on:click", format!("select('{index}')"))
            .attr("x-bind:aria-selected", format!("ariaSelected('{index}')"))
            .child(Html::text(feature.tab))
            .to_html()
    });
    let panels = FEATURES
        .iter()
        .enumerate()
        .map(|(index, feature)| feature_panel(library, demos, ctx, index, feature));
    HtmlSection::new()
        .class("site-home-section site-showcase")
        .attr("x-data", "siteTabs('0')")
        .child(
            HtmlDiv::new()
                .class("site-section-head")
                .child(
                    HtmlH2::new()
                        .class("site-home-heading")
                        .child(Html::text("一套连贯的后端工程体验"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-section-sub")
                        .child(Html::text(
                            "从接口契约、异步任务、有状态房间到管理后台与集群扩容，所有能力共享同一套上下文 AppCtx 与错误分类。",
                        ))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-showcase-tabs")
                .role("tablist")
                .aria("label", "核心能力展示")
                .attr("x-on:keydown", "tabKey($event)")
                .children(tabs)
                .to_html(),
        )
        .children(panels)
        .to_html()
}

fn feature_panel(
    library: &Library,
    demos: &Host,
    ctx: &RenderCtx<'_>,
    index: usize,
    feature: &Feature,
) -> Html {
    let mut copy = HtmlDiv::new()
        .class("site-feature-copy")
        .child(
            HtmlH3::new()
                .class("site-feature-title")
                .child(Html::text(feature.title))
                .to_html(),
        )
        .child(
            HtmlP::new()
                .class("site-feature-text")
                .child(Html::text(feature.text))
                .to_html(),
        );
    if !feature.terms.is_empty() {
        copy = copy.child(terms(feature.terms));
    }
    let copy = copy.child(
        HtmlA::new()
            .class("site-feature-link")
            .href(library.route(feature.link.1).unwrap_or("/docs"))
            .data("livecell-navigate", "")
            .child(Html::text(feature.link.0))
            .to_html(),
    );
    let visual = match feature.visual {
        Visual::Code(language, body) => HtmlDiv::new()
            .class("site-feature-code")
            .child(Html::dangerously_from_raw(code_block(language, body)))
            .to_html(),
        Visual::CodeDemo(language, body, demo) => HtmlDiv::new()
            .class("site-feature-stack")
            .child(
                HtmlDiv::new()
                    .class("site-feature-code")
                    .child(Html::dangerously_from_raw(code_block(language, body)))
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-feature-caption")
                    .child(Html::text(
                        "在当前进程立即试跑：点击按钮提交真实后台 Task，观察排队、进度回报与重试。",
                    ))
                    .to_html(),
            )
            .child(live::stage(demos.render(demo, *ctx)))
            .to_html(),
        Visual::Screen => HtmlA::new()
            .class("site-feature-screen")
            .href("/examples/full-admin")
            .data("livecell-navigate", "")
            .aria("label", "查看 full-admin 示例")
            .child(screen(SCREEN_LIGHT, "site-screen-light"))
            .child(screen(SCREEN_DARK, "site-screen-dark"))
            .to_html(),
        Visual::Cluster => HtmlDiv::new()
            .class("site-feature-stack")
            .child(Html::dangerously_from_raw(diagram(CLUSTER_DIAGRAM)))
            .child(
                HtmlP::new()
                    .class("site-feature-caption")
                    .child(Html::text(
                        "按环境选择组网方式（multicast / storage / seeds），全体实例共用同一份静态配置：",
                    ))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-feature-code")
                    .child(Html::dangerously_from_raw(code_block("toml", CLUSTER)))
                    .to_html(),
            )
            .to_html(),
    };
    let mut panel = HtmlDiv::new()
        .class(if matches!(feature.visual, Visual::Screen) {
            "site-feature site-feature-shot"
        } else {
            "site-feature"
        })
        .role("tabpanel")
        .attr("x-show", format!("isSelected('{index}')"));
    if index > 0 {
        panel = panel.attr("x-cloak", "");
    }
    panel.child(copy.to_html()).child(visual).to_html()
}

fn terms(entries: &[(&str, &str)]) -> Html {
    let rows = entries.iter().flat_map(|(term, meaning)| {
        [
            HtmlDt::new().child(Html::text(term)).to_html(),
            HtmlDd::new().child(Html::text(meaning)).to_html(),
        ]
    });
    HtmlDl::new().class("site-terms").children(rows).to_html()
}

fn screen(src: &str, class: &str) -> Html {
    HtmlImg::new()
        .class(class.to_owned())
        .src(src.to_owned())
        .alt("full-admin 示例的分析页：近 30 天核心指标卡与销售趋势图")
        .width(2848)
        .height(1250)
        .to_html()
}
