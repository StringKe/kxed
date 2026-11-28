# Fly 后台应用层

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-livecell-fly` 是构建在 `kxed-livecell-sdui` 之上的企业管理后台应用层，提供 `Panel` 面板、声明式 `Resource` 增删改查四页、关联管理、自定义动作、仪表盘以及后台登录与多租户流程。在 `kxed` 主包中启用 `livecell-fly`（搭配关系库时启用 `livecell-fly-seaorm` 与对应 `seaorm-*`）后，直接从 `kxed::plugins::livecell::fly` 导入全部接口。

## 快速上手

业务应用推荐启用主包 `kxed = { version = "0.0.1-alpha", features = ["livecell-fly"] }`（见[仓库 README 快速开始](../../../README.md#快速开始)）。单独依赖本 crate 时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-livecell-fly = "0.0.1-alpha"
```

- **Feature 选择**：对接自定义数据源时使用默认空 feature；使用内置 SeaORM 数据服务与账户表时按数据库开启 `seaorm`、`storage-sqlite`、`storage-postgres` 或 `storage-mysql`（含 MySQL 与 TiDB）。

<!-- 不编译：本 README 未挂入 lib.rs doctest，完整可运行后台工程见 docs/FLY-GUIDE.md -->
```rust,ignore
use kxed_livecell_fly::sdui::{LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Schema, TableQuery, TextInput, Viewer};
use kxed_livecell_fly::{Panel, PanelAccess, ResourceAccess, ResourceContract, ResourceError};
use serde_json::{json, Value};
use std::sync::Arc;

struct AllowAll;
impl PanelAccess for AllowAll {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> { Ok(true) }
}

struct Notes;
impl ResourceContract for Notes {
    type Record = Value;
    type Id = i64;
    fn label() -> String { "Note".to_owned() }
    fn form() -> Schema { Schema::new().component(TextInput::make("title").required()) }
    async fn access(&self, _viewer: &Viewer, _id: Option<&i64>) -> Result<ResourceAccess, ResourceError> { Ok(ResourceAccess::all()) }
    async fn list(&self, _viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(MemoryRecords::new(vec![json!({"id": 1, "title": "Hello Fly"})]).load(query).await?)
    }
    async fn find(&self, _viewer: &Viewer, _id: &i64) -> Result<Value, ResourceError> { Ok(json!({"id": 1, "title": "Hello Fly"})) }
}

let runtime = LivecellRuntime::default();
Panel::new("admin", "/admin", Arc::new(AllowAll)).resource(Notes).register(&runtime)?;
```

## 核心入口

| 核心入口 / 配置域 | 职责与主参考 |
| --- | --- |
| `Panel`、`PanelAccess`、`Layout` | 后台骨架、侧栏/顶栏/混合导航、多标签栏、全局搜索与通知中心，见 [FLY 合同](docs/FLY.md#panel) |
| `ResourceContract`、`ResourceAccess`、`ResourceAction` | 声明列表、新建、详情、编辑四页与行/批量动作，默认从 `form()` 与 `plural_label()` 派生 |
| `DashboardContract`、`DashboardWidget` | 按卡片独立并发取数、超时与错误隔离的后台仪表盘，见 [仪表盘](docs/FLY.md#仪表盘) |
| `account::AccountService`、`AccountAdmin`、`seaorm::SeaOrmAccountService` | 用户名密码、三维登录限流、加密 TOTP、加盐恢复码与管理面，见 [账户与会话](docs/FLY.md#账户与会话) |
| `seaorm::SeaOrmStore`、`RelationPages` | 标准 CRUD、软删除回收站、乐观锁、审计列与一对多/多对多关联页（`seaorm` feature） |
| `ops::QueuesResource`、`DeadLettersResource`、`RequestsResource` | 经 `QueueAdmin` 与 `RequestLog` trait 接入的队列、死信与请求记录运维页 |
| `fly.accounts.*`（宿主配置） | `totp_key`、`previous_totp_keys`、`totp_issuer`、`challenge_lifetime`、`max_form_bytes`、`max_credential_bytes`，缺省值见 [配置参考](../../../docs/CONFIGURATION.md) |

关键边界：

- **字段白名单投影**：`ResourceContract` 的数据方法直接写成 `async fn`（`seaorm` 下 `DbErr` 可直接 `?` 转为 `ResourceError`）；只有 `key_field` 与表单显式声明的未禁用字段会进入 `create` 与 `update` 提交面。
- **账户与运维页解耦**：账户 HTTP 路由、Session 与 `fly` CLI 运维命令由 [`kxed-plugin-livecell`](../plugin/README.md) 的 `FlyAccountPlugin` 接线（见 [账户运维命令](docs/FLY.md#账户运维命令)）；`ops` 模块仅定义 `QueueAdmin` 与 `RequestLog` trait，由 `kxed` 主包按需注入实现（见 [队列页与死信页](docs/FLY.md#队列页与死信页) 与 [请求记录页](docs/FLY.md#请求记录页)）。
- **多语言集成**：应用文案编译为 `Builtin` 后传给 `LivecellPlugin::with_messages(&MESSAGES)`，自动合并 SDUI 与 Fly 内置的 `en`、`hi`、`zh-CN` 目录，受 `i18n.default_locale` 与 `i18n.supported` 统一管控（见 [Fly 界面语言](docs/FLY.md#界面语言)）。

## 文档与本地验证

- [Fly 上手教程](docs/FLY-GUIDE.md)：从零搭建完整 CRUD 与多租户管理后台。
- [Fly 应用层合同](docs/FLY.md) · [Fly 设计规范](docs/FLY-DESIGN.md)：完整 API 合同与企业后台布局交互规范。
- [livecell-foundation 示例](../../../examples/livecell-foundation/README.md) · [fly-tenant 示例](../../../examples/fly-tenant/README.md) · [SeaORM consumer](../../../tests/repo/fixtures/fly-seaorm-consumer)：可运行工程参考。

运行内存与 SQLite 套件：

```bash
cargo test --locked -p kxed-livecell-fly
cargo test --locked -p kxed-livecell-fly --all-features
```

共享网络数据库（PostgreSQL、MySQL、TiDB）集成测试通过根 `compose.yaml` 预建的 `kxed_task_test` 库执行，连接变量 `KXED_TEST_FLY_DATABASE_URL` 由 `cargo xtask services env --sql <pg|mysql|tidb>` 生成（详见 [贡献指南](../../../CONTRIBUTING.md#本地测试服务)）：

```bash
cargo test --locked -p kxed-livecell-fly --all-features --lib seaorm::tests:: -- --ignored
```
