# Procedure：query、mutation 与 subscription

本篇用 `#[query]` 与 `#[mutation]` 编写便签和订单接口，同一份函数同时提供 REST 路由与 `POST /_rpc/{name}` 调用。跑通后掌握参数校验、角色拦截、单条记录鉴权与实时订阅。

```mermaid
flowchart LR
    rest["REST 路由"] --> check["检查登录与角色 -> Validate 校验参数 -> 加载记录并检查权限"]
    rpc["POST /_rpc/{name}"] --> check
    ws["/_rpc/ws · 桌面端 · MCP"] --> check
    check --> fn_body["执行你的业务函数"]
```

## 编写第一个读写接口

在 kxed 中，带强类型输入输出的服务端业务函数叫做 procedure。`prelude` 已内置校验宏 `Validate`。

新建 `Cargo.toml`：

```toml
[package]
name = "guide-procedures"
version = "0.0.1-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.1-alpha"
```

接着新建 `src/main.rs`，编写「创建便签」和「查询便签总数」两个接口：

```rust
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct NewNote {
    #[garde(length(chars, min = 1, max = 80))]
    pub text: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Note {
    pub id: u32,
    pub text: String,
}

/// 同时暴露 `POST /notes`（返回 201）与 `POST /_rpc/notes.create`（返回 200）；`public` 允许未登录访问。
#[mutation(name = "notes.create", public, post = "/notes", status = 201)]
async fn create(_ctx: &AppCtx, input: NewNote) -> Result<Note, AppErr> {
    let _ = input.pinned;
    Ok(Note { id: 1, text: input.text })
}

/// 同时暴露 `GET /notes/count` 与 `POST /_rpc/notes.count`。
#[query(name = "notes.count", public, get = "/notes/count")]
async fn count(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

甚至不用在 `App::new()` 里手动逐条注册函数，编译期就已经帮你把路由挂好了。上面的宏有三条核心规则：

- **按读写职责选宏**：只读查询标 `#[query]`（配 `get = ".."`），新增、修改或删除标 `#[mutation]`（配 `post`、`put`、`patch`、`delete` 及可选的 `status = 201` 或 `204`），持续推送实时数据流标 `#[subscription]`。
- **默认要求登录**：不写 `public` 的函数默认拦截未登录请求并返回 `401`；显式加上 `public` 后，REST 路径和 `/_rpc` 两边都允许匿名直接访问。
- **入参自动校验**：给请求结构体派生 `Validate` 后，标了 `#[garde(..)]` 的字段会在进入函数体之前自动检查，不满足条件直接返回 `422` 并列出违规字段；没加规则的普通字段（如 `pinned`）会自动放行。

三宏常用参数与 `Validate` 校验规则速查如下（完整列表见 [Procedure 参考](../PROCEDURE.md#4-固定-8-步流水线与宏属性速查)）：

| 宏参数 / 校验属性 | 示例 | 作用 |
| --- | --- | --- |
| `public` / `internal` | `#[query(public)]` | `public` 放行匿名访问；`internal` 仅允许服务端内部 `ctx.system().call` 调用（外部返回 `404`） |
| REST 投影与状态码 | `post = "/notes", status = 201` | 除 `POST /_rpc/{name}` 外同时绑定 REST 路径（`get`/`post`/`put`/`patch`/`delete`）与成功状态码 |
| 角色、权限与行级鉴权 | `role = "admin", can = "ship"` | 检查角色或 `permission`，配合 `Found<Entity>` 自动查库并调用 `Policy` 校验单条记录 |
| 限流、二次确认与幂等 | `rate_limit = Q, recent_auth = "15m"` | 按账户扣减 `RateQuota`、要求近期验证过密码，或加 `idempotent` 开启幂等键去重 |
| 长度、数值范围与嵌套校验 | `#[garde(length(chars, min = 1, max = 80))]` | 支持 `length`、`range(min = .., max = ..)`、`email`、`url`、`alphanumeric`、`pattern(..)` 与嵌套结构体 `dive` |

## 验证

在工程目录运行 `cargo run` 启动服务，另开一个终端执行下面三条请求（操作方式见 [怎么读](README.md#怎么读)）：

```bash exec
curl --silent -X POST http://127.0.0.1:8080/_rpc/notes.create -H 'content-type: application/json' -d '{"text":"hello"}'
echo
curl --silent http://127.0.0.1:8080/notes/count
echo
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/notes -H 'content-type: application/json' -d '{"text":""}'
```

预期输出：

```text output
{"id":1,"text":"hello"}
1
422
```

三行输出证明 REST 与 `/_rpc` 走的是同一套逻辑：

- 第 1 条请求通过 `POST /_rpc/notes.create` 调用了 `create`，拿到新建的便签 JSON。
- 第 2 条请求通过 REST 路径 `GET /notes/count` 调用了 `count`，拿到数字 `1`。
- 第 3 条请求向 `POST /notes` 提交了空字符串，还没进入 `create` 函数体就被参数校验拦下并返回 `422`。

## 在线运行

文档站顶部的搜索框背后就是一个真实的只读接口 `docs.search`，同时挂载了 `GET /api/docs/search` 和 `POST /_rpc/docs.search`。在官网浏览本页时，可以直接输入关键词（如 `#[query]` 或 `task`）点击按钮查看实时请求与返回结果：

<!-- 不编译：由官网 examples/site 编译并在页面上方实时运行 -->
```rust,ignore demo=rpc/docs-search
#[derive(Serialize, Deserialize, Validate, ToSchema)]
struct SearchDocs {
    #[garde(length(chars, min = 1, max = 40))]
    query: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct DocHit {
    title: String,
    route: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct Found {
    hits: Vec<DocHit>,
}

/// 同时暴露 `GET /api/docs/search` 与 `POST /_rpc/docs.search`；`public` 允许未登录访问。
#[query(name = "docs.search", public, get = "/api/docs/search")]
async fn search_docs(ctx: &AppCtx, input: SearchDocs) -> Result<Found, AppErr> {
    let library = &ctx.require_state::<Live>()?.library;
    let hits = library
        .search(&input.query, 6)
        .into_iter()
        .map(|result| DocHit {
            title: result.title().to_owned(),
            route: result.url().to_owned(),
        })
        .collect();
    Ok(Found { hits })
}
```

## 列表、记录绑定与发货

真实业务里的订单接口需要识别当前登录用户、查询数据库，并判断当前用户有没有权限发货或删除。下面在同一个工程里接入 SQLite 与登录插件（详见 [关系数据库](16-database.md) 与 [认证](13-auth.md)）。

1. 开启认证与 SQLite 支持，`Cargo.toml` 的完整内容是：

```toml
[package]
name = "guide-procedures"
version = "0.0.1-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.1-alpha", features = ["auth", "seaorm-sqlite", "seaorm-migration"] }
```

2. 新建 `config/database.toml`：

```toml
url = "sqlite://orders.sqlite?mode=rwc"
```

3. 内置 `admin` 与 `member` 两个演示账号并提供免登录的 `POST /login` 签发令牌。新建 `src/auth.rs`：

```rust
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::identity::Identity;
use kxed::plugins::auth::{AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession};
use kxed::prelude::*;

const ACCOUNTS: [(&str, &str); 2] = [("1", "admin"), ("2", "member")];

pub(crate) struct Accounts;
impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS.iter().any(|(id, _)| *id == session.principal.subject))
    }
}

pub(crate) struct Roles;
impl GuardAccess for Roles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let role = ACCOUNTS.iter().find(|(id, _)| *id == identity.subject()).map(|(_, r)| *r);
        Ok(Grants::roles_only(role)?)
    }
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct DemoLogin {
    #[garde(length(chars, min = 1, max = 16))]
    pub role: String,
}

#[mutation(name = "demo.login", public, post = "/login")]
pub async fn demo_login(ctx: &AppCtx, input: DemoLogin) -> Result<String, AppErr> {
    let Some((id, _)) = ACCOUNTS.iter().find(|(_, r)| *r == input.role) else {
        return Err(AppErr::unauthorized());
    };
    let issued = ctx.auth_sessions()?.issue_token(AuthPrincipal::new(*id), LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

4. 接下来的订单模块用到三种核心写法：
- **受控分页 `ListSpec`**：限制只允许按 `reference`、`amount` 排序，按 `reference`、`title` 搜索，传未授权列名直接返回 `422`。
- **自动查单与鉴权 `Found<Entity>`**：按路径 `{id}` 自动查出未软删除的订单，再按宏上的 `can = "ship"` 调用 `OrderPolicy` 鉴权。
- **实时流 `#[subscription]`**：`watch_order` 返回 `Streamed<OrderShipped>`，同时支持 SSE 与 `/_rpc/ws` 订阅（进阶见 [流式 Procedure](24-procedure-streams.md)）。

新建 `src/orders.rs`：

```rust
use kxed::identity::Identity;
use kxed::plugins::seaorm::sea_orm::entity::prelude::*;
use kxed::plugins::seaorm::sea_orm::sea_query::{Expr, Table};
use kxed::plugins::seaorm::sea_orm::{self, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use kxed::plugins::seaorm::{async_trait, audit, AppCtxDatabase, AppCtxList, Found, ListSpec};
use kxed::prelude::*;

#[kxed::audit]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub reference: String,
    pub title: String,
    pub amount: i64,
    pub shipped_at: Option<audit::DateTimeUtc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

pub const ORDER_LIST: ListSpec = ListSpec::new()
    .sort(&["reference", "amount"])
    .search(&["reference", "title"])
    .with_trashed("orders.restore");

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    pub id: i64,
    pub reference: String,
    pub title: String,
    pub amount: i64,
    pub shipped: bool,
}

impl From<Model> for OrderView {
    fn from(row: Model) -> Self {
        Self { id: row.id, reference: row.reference, title: row.title, amount: row.amount, shipped: row.shipped_at.is_some() }
    }
}

#[event]
#[derive(ToSchema)]
pub struct OrderShipped {
    pub order: i64,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct CancelOrders {
    #[garde(length(min = 1, max = 100))]
    pub ids: Vec<i64>,
}

#[query(name = "orders.list", role = ["admin", "member"])]
pub async fn list_orders(ctx: &AppCtx, input: ListInput) -> Result<Collection<OrderView>, AppErr> {
    let page = ctx.list::<Entity>(&input, &ORDER_LIST).await?;
    Ok(Collection { data: page.data.into_iter().map(OrderView::from).collect(), meta: page.meta, links: page.links })
}

#[mutation(name = "orders.ship", post = "/orders/{id}/ship", status = 204, role = ["admin", "member"], can = "ship")]
pub async fn ship_order(ctx: &AppCtx, found: Found<Entity>) -> Result<(), AppErr> {
    let shipped = Entity::update_many()
        .col_expr(Column::ShippedAt, Expr::value(audit::now()))
        .filter(Column::Id.eq(found.id))
        .filter(Column::ShippedAt.is_null())
        .filter(Column::DeletedAt.is_null())
        .exec(ctx.db()?.as_ref())
        .await?;
    if shipped.rows_affected == 0 {
        return Err(AppErr::conflict("the order has shipped").with_code("order_shipped"));
    }
    let _ = ctx.broadcast(&format!("orders.{}", found.id), OrderShipped { order: found.id }).await;
    Ok(())
}

/// 实时订阅单张订单的发货通知，同时暴露 `GET /orders/{id}/events` SSE 流与 `/_rpc/ws`。
#[subscription(name = "orders.watch", get = "/orders/{id}/events", role = ["admin", "member"], can = "view")]
pub async fn watch_order(ctx: &AppCtx, found: Found<Entity>) -> Result<Streamed<OrderShipped>, AppErr> {
    let events = ctx.subscribe_topic(&format!("orders.{}", found.id))?.into_events::<OrderShipped>();
    Ok(Streamed::new(events))
}

#[mutation(name = "orders.delete", delete = "/orders/{id}", status = 204, role = ["admin", "member"], can = "delete")]
pub async fn delete_order(ctx: &AppCtx, found: Found<Entity>) -> Result<(), AppErr> {
    audit::soft_delete::<Entity>(&ctx.db()?, Column::Id.eq(found.id)).await?;
    Ok(())
}

#[mutation(name = "orders.restore", post = "/orders/{id}/restore", status = 204, role = "admin")]
pub async fn restore_order(ctx: &AppCtx, input: Id<i64>) -> Result<(), AppErr> {
    audit::restore::<Entity>(&ctx.db()?, Column::Id.eq(input.into_inner())).await?;
    Ok(())
}

/// 通过 `ctx.call` 逐张调用单条删除，每张都会重新检查当前用户的角色与 `OrderPolicy`。
#[mutation(name = "orders.cancel", post = "/orders/cancel", role = ["admin", "member"])]
pub async fn cancel_orders(ctx: &AppCtx, input: CancelOrders) -> Result<u32, AppErr> {
    for id in &input.ids {
        ctx.call(delete_order, Id::new(*id)).await?;
    }
    Ok(input.ids.len() as u32)
}

pub struct OrderPolicy;
impl Policy<Model> for OrderPolicy {
    async fn check(&self, _who: &Identity, grants: &Grants, action: &str, _order: &Model) -> Decision {
        match action {
            "view" => Decision::Allow,
            "delete" | "ship" => grants.has_role("admin").into(),
            _ => Decision::Deny,
        }
    }
}

pub(crate) struct Migrator;
#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> { vec![Box::new(CreateOrders)] }
}

struct CreateOrders;
impl MigrationName for CreateOrders {
    fn name(&self) -> &str { "m20261119_000001_create_orders" }
}
#[async_trait]
impl MigrationTrait for CreateOrders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.create_table(Schema::new(manager.get_database_backend()).create_table_from_entity(Entity)).await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Entity).to_owned()).await
    }
}
```

> [!IMPORTANT]
> 函数参数使用了 `Found<Entity>` 时，宏上必须写明 `can = "动作名"`，否则编译直接报错。`member` 用户调用 `ship_order` 时因为有 `"view"` 权限但无 `"ship"` 权限返回 `403`；若订单不存在或连 `"view"` 权限都没有，统一返回 `404` 防止外部探测订单号。

5. 把权限策略、数据库插件和认证插件挂进入口，`src/main.rs` 的完整内容是：

```rust
mod auth;
mod orders;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .policy::<orders::Model>(orders::OrderPolicy)
        .plugin(SeaOrmPlugin::new().migrate::<orders::Migrator>(MigrationLock::new("orders.migrations")))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(1024)?, auth::Accounts)
                .with_access(auth::Roles),
        )
        .run()
        .await
}
```

## 进程内复用与生成前端客户端

在服务端内部，一个业务函数想复用另一个业务函数时（如上面的批量取消 `cancel_orders`），直接写 `ctx.call(delete_order, Id::new(*id)).await?`，它会带着当前登录者身份把参数校验和权限检查完整跑一遍。如果某个函数只给后台任务或定时任务调用、不想暴露给外部 HTTP 访问，在宏上加 `internal`（外部访问会返回 `404`），改用 `ctx.system().call(..)` 调用。

给前端或跨语言调用方生成强类型 SDK 时，开启 `rpc-ts` feature 后运行 `./app rpc describe > server.json` 和 `./app rpc ts server.json src/kxed-rpc.ts`，即可生成零外部依赖的 TypeScript 客户端（点分接口名会自动变成嵌套属性，详见 [kxed-plugin-rpc-ts](../../plugins/rpc-ts/README.md)；在服务端组件里直接绑定的写法见 [Livecell 的调用 procedure](../../plugins/livecell/engine/docs/LIVECELL.md#调用-procedure)）：

```ts
import { createRpc, fetchTransport } from './kxed-rpc'

const rpc = createRpc({ transport: fetchTransport('http://127.0.0.1:8080', { token: () => bearerToken }) })
const page = await rpc.orders.list({})
for await (const moved of rpc.orders.watch({ id: 1 })) console.log(moved.order)
```

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 请求返回 `401` `unauthorized` | Procedure 默认要求已登录，未显式声明匿名可访问 | 公开接口在宏上加 `public`，受保护接口在请求头携带 `Authorization: Bearer <token>` |
| 编译提示 `binds a record with Found<..>` | 参数用了 `Found<Entity>` 自动查单，但宏上漏写了 `can` | 在宏上补 `can = "动作名"`，并在 `App::new().policy::<Model>(..)` 注册策略 |
| 列表请求返回 `422` | 查询传入了未在 `ListSpec::sort` 或 `search` 白名单开放的列名 | 在 `ListSpec` 中显式放行该列名，或修正前端传入的排序搜索参数 |
| 函数内 `let` 赋值出现 `E0308` / `E0530` | 局部变量与当前 Procedure 函数重名，撞上宏生成的同名单元结构体 | 将函数体内的局部变量改名（见下方说明） |

### 同名的局部变量与参数

`#[query]`、`#[mutation]` 和 `#[subscription]` 展开时会生成同名单元结构体（供 `ctx.call(delete_order, ..)` 传参）。若在 `async fn total` 内定义同名变量 `let total = 1u32;`，编译器会按结构体模式匹配解析并给出 `E0308`，把局部变量改成 `sum` 即可。

## 参考

- [Procedure 参考](../PROCEDURE.md)：REST 路径绑定、状态码定制、8 步安全检查顺序与全部宏参数
- [流式 Procedure](24-procedure-streams.md)：带初始快照的 `#[subscription]` 与流式导入导出
- [SPEC 第 4 节](../SPEC.md#4-入站执行模型)：每个检查步骤对应的精确错误码
