# kxed-livecell

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-livecell` 是服务端驱动界面（Server-Driven UI）三层合一 crate，在一个包内按 feature 分层提供组件运行时、通用 SDUI 组件库与 Fly 管理后台应用层，且不依赖宿主插件层，避免任何循环依赖。

## 分层与 Feature

| Feature | 导出模块 | 职责与依赖边界 |
| --- | --- | --- |
| 默认（无 feature） | 顶层 `kxed_livecell::*` | 组件生命周期、字段存储、DOM morph 协议、Fluent 多语言与静态资产表 |
| `testing` | `kxed_livecell::LiveBrowser` | 真实 Chrome 浏览器端到端测试驱动 |
| `sdui` | `kxed_livecell::sdui` | 声明式 `Schema`、表单字段、校验器、表格、Infolist、图表卡片与导航外壳 |
| `fly` | `kxed_livecell::fly`（自动开启 `sdui`） | 多面板管理后台、`Resource` 增删改查四页、仪表盘、账户流程与运维页 trait |
| `fly-seaorm` | `kxed_livecell::fly::seaorm`（自动开启 `fly`） | SeaORM 数据存储、软删除回收站、关联页与账户表适配器（不开则零数据库依赖） |
| `fly-sqlite` / `fly-postgres` / `fly-mysql` | 同上 | 按关系数据库引擎启用对应 SQLx 驱动 |

## 快速上手

单独依赖时按需启用 feature：

```toml
[dependencies]
kxed-livecell = { version = "0.0.17-alpha", features = ["sdui"] }
```

在 `kxed` 主包中启用对应 feature 后，直接经由 `kxed` 的 re-export 接入运行时、SDUI、Fly 与宿主插件。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::elements::{HtmlButton, HtmlP, HtmlSection, ToHtml};
use kxed_livecell::{ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LiveResult, LivecellRuntime, RenderCtx, Viewer};

#[derive(Default)]
struct Counter(u32);

impl LiveComponent for Counter {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "inc" => Ok(self.0 += 1),
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlP::new().child(Html::text(&format!("Count: {}", self.0))))
            .child(HtmlButton::new().r#type("button").data("livecell-click", "inc").child(Html::text("+1")))
            .to_html()
    }
}

let runtime = LivecellRuntime::default();
runtime.page("/", Counter::default)?;
let mut page = runtime.test("/", Viewer::anonymous()).await?;
```

## 核心入口

- **运行时层（顶层）**：`LivecellRuntime`、`LiveComponent`、`MountCtx`、`EventCtx`、`RenderCtx`、`Html`、`elements`、`html!`、`style!`、`script!`、`Catalog`、`LiveTest`。
- **SDUI 层（`sdui`）**：`Schema`、`SchemaRender`、`Closure`、`TextInput`/`Select`/`DatePicker`/`RichText` 等字段、`Rule`/`Validator`/`Dehydrator`、`Table`/`RecordSource`、`Infolist`、`Widgets`、`PanelLayout`、`field_builders!`。
- **Fly 应用层（`fly`）**：`Panel`、`PanelAccess`、`ResourceContract`、`DashboardContract`、`account::AccountService`、`ops` 运维页 trait，以及 `fly-seaorm` 下的 `seaorm::SeaOrmStore` 与 `seaorm::SeaOrmAccountService`。

## 文档与验证

- [Livecell 运行时合同](docs/LIVECELL.md)
- [SDUI 组件合同](docs/SDUI.md) · [自定义组件指南](docs/LIVECELL-COMPONENT.md)
- [Fly 上手教程](docs/FLY-GUIDE.md) · [Fly 应用层合同](docs/FLY.md) · [Fly 设计规范](docs/FLY-DESIGN.md)

本地验证命令：

```bash
cargo test --locked -p kxed-livecell --no-default-features
cargo test --locked -p kxed-livecell --all-features
```
