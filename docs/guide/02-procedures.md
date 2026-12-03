# Procedure

本篇用 `#[query]` 与 `#[mutation]` 编写便签和订单接口，一份业务函数同时暴露标准 REST 路由与 `POST /_rpc/{name}`。跑通后掌握参数校验、角色检查、自动查单与对象级权限判定。

```mermaid
flowchart LR
    rest["REST 路由"] --> check["检查登录与角色 -> Validate 校验参数 -> 加载记录并检查权限"]
    rpc["POST /_rpc/{name}"] --> check
    ws["/_rpc/ws · 桌面端 · MCP"] --> check
    check --> fn_body["执行你的业务函数"]
```

## 编写第一个读写接口

在 kxed 中，带强类型输入输出的服务端业务函数叫做 procedure。`prelude` 已内置参数校验宏 `Validate`。

新建 `Cargo.toml`：

```toml
[package]
name = "guide-procedures"
version = "0.0.10-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.10-alpha"
```

接着新建 `src/main.rs`，编写「创建便签」与「查询便签总数」两个接口：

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

无需在 `App::new()` 里逐条手工挂载路由，编译期宏已经完成自动注册。核心规则有三条：

- **按读写职责选宏**：只读查询标 `#[query]`（配 `get = ".."`），写入变更标 `#[mutation]`（配 `post`/`put`/`patch`/`delete` 及可选 `status = 201`/`204`）；流式推送见 [流式 Procedure](17-procedure-streams.md)。
- **默认要求登录**：未标 `public` 的函数在 REST 与 `/_rpc` 两侧均拦截匿名请求并返回 `401`；显式加 `public` 后放行匿名访问。
- **入参自动校验**：派生 `Validate` 后，标了 `#[garde(..)]` 的字段会在进入函数体前完成校验，不通过直接返回 `422` 与字段违规列表。

常用宏参数与校验规则速查（完整表见 [Procedure 参考](../PROCEDURE.md#4-固定-8-步流水线与宏属性速查)）：

| 宏参数 / 校验属性 | 示例 | 作用 |
| --- | --- | --- |
| `public` / `internal` | `#[query(public)]` | `public` 放行匿名访问；`internal` 仅允许服务端内部 `ctx.system().call` 调用（外部返回 `404`） |
| REST 投影与状态码 | `post = "/notes", status = 201` | 除 `POST /_rpc/{name}` 外同时绑定 REST 路径与成功状态码 |
| 角色、权限与行级鉴权 | `role = "admin", can = "ship"` | 核验角色或 `permission`，配合 `Found<Entity>` 自动查库并调 `Policy` 鉴权 |
| 限流、二次确认与幂等 | `rate_limit = Q, recent_auth = "15m"` | 按账户扣减 `RateQuota`、要求近期确认密码，或加 `idempotent` 防重提交 |
| 长度、数值范围与嵌套校验 | `#[garde(length(chars, min = 1, max = 80))]` | 支持 `length`、`range`、`email`、`url`、`alphanumeric`、`pattern(..)` 与嵌套 `dive` |

## 验证

在工程目录运行 `cargo run` 启动服务，另开终端验证创建、查询和输入校验。终端操作见[怎么读](README.md#怎么读)。

```bash exec
curl --silent -X POST http://127.0.0.1:8080/_rpc/notes.create -H 'content-type: application/json' -d '{"text":"hello"}'
echo
curl --silent http://127.0.0.1:8080/notes/count
echo
curl --silent -X POST http://127.0.0.1:8080/_rpc/notes.count -H 'content-type: application/json' -d '{}'
echo
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/notes -H 'content-type: application/json' -d '{"text":""}'
```

预期输出：

```text output
{"id":1,"text":"hello"}
1
1
422
```

- 第 1 条请求通过 `POST /_rpc/notes.create` 调用 `create` 拿到新建便签。
- 第 2 和第 3 条请求分别用 REST 和 RPC 调用同一个 `count` 函数，均返回 `1`。
- 第 4 条请求向 `POST /notes` 提交空文本。校验在进入函数前返回 `422`。

完成后，可以接入[关系数据库](05-database.md)或[认证](07-auth.md)，也可继续尝试下面的在线查询。

## 在线运行

官网的在线演示使用只读函数 `docs.search`。它同时提供 `GET /api/docs/search` 和 `POST /_rpc/docs.search`。在官网浏览本页时，可输入关键词查看返回结果。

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

真实业务接口通常需要结合数据库与对象级鉴权。下面在同一个工程接入 SQLite 与认证插件（完整数据库与认证讲解见 [关系数据库](05-database.md) 与 [认证](07-auth.md)）。

1. 开启认证与 SQLite 支持，`Cargo.toml` 的完整内容是：

```toml
[package]
name = "guide-procedures"
version = "0.0.10-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.10-alpha", features = ["auth", "seaorm-sqlite", "seaorm-migration"] }
```

2. 新建 `config/database.toml`：

```toml
url = "sqlite://orders.sqlite?mode=rwc"
```

3. 内置 `admin` 与 `member` 演示账号并提供免登录的 `POST /login` 签发令牌。新建 `src/auth.rs`：

```rust
use kxed::access::{AccessError, GuardAccess};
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

4. 新建 `src/orders.rs`，演示受控分页 `ListSpec`、自动查单与 `Policy` 鉴权（`Found<Entity>` + `can = "ship"`）以及 `ctx.call` 内部复用：

```rust
use kxed::identity::Identity;
use kxed::plugins::seaorm::sea_orm::entity::prelude::*;
use kxed::plugins::seaorm::sea_orm::sea_query::{Expr, Table};
use kxed::plugins::seaorm::sea_orm::{self, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use kxed::plugins::seaorm::{async_trait, audit, ListSpec};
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
    Ok(())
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

/// 经 `ctx.call` 逐条调用删除，每条都会带着当前登录身份重跑校验与 `OrderPolicy`。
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
> 参数使用 `Found<Entity>` 时，宏上必须写明 `can = "动作名"`，否则编译报错。`member` 用户调用 `ship_order` 因具备 `"view"` 权限但无 `"ship"` 权限返回 `403`；记录不存在或连 `"view"` 权限都没有时统一返回 `404`。

5. 挂载策略、数据库迁移与认证插件，`src/main.rs` 的完整内容是：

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

## 内部复用与生成前端客户端

在业务函数内复用另一个 Procedure 直接写 `ctx.call(delete_order, Id::new(*id)).await?`；仅供后台任务或定时任务调用的函数在宏上标 `internal` 并用 `ctx.system().call(..)` 触发。

需要生成强类型前端 SDK 时，开启 `rpc-ts`（或 `rpc-java` / `rpc-php`）运行 `./app rpc describe > server.json` 与 `./app rpc ts server.json src/kxed-rpc.ts`，即可生成零外部依赖客户端（详见 [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md) 与 [Livecell 调用 procedure](../../crates/livecell/docs/LIVECELL.md#调用-procedure)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 请求返回 `401` `unauthorized` | Procedure 默认要求已登录，未放行匿名请求 | 公开接口在宏上加 `public`，受保护接口携带 `Authorization: Bearer <token>` |
| 编译提示 `binds a record with Found<..>` | 参数用了 `Found<Entity>` 但宏上漏写 `can` | 补写 `can = "动作名"` 并在 `App::new().policy::<Model>(..)` 注册策略 |
| 列表请求返回 `422` | 传入了未在 `ListSpec::sort` / `search` 白名单放行的列名 | 在 `ListSpec` 中显式放行该列名，或修正前端查询参数 |
| 函数内 `let` 赋值报 `E0308` / `E0530` | 局部变量与当前 Procedure 同名，撞上宏生成的单元结构体 | 将函数内局部变量改名（见下方说明） |

### 同名的局部变量与参数

`#[query]`、`#[mutation]` 与 `#[subscription]` 会展开为同名单元结构体供 `ctx.call` 传参。若在 `async fn total` 内定义 `let total = 1u32;`，编译器会按结构体模式解构报 `E0308`，把局部变量改为 `sum` 即可。

## 参考

- [Procedure 参考](../PROCEDURE.md)：REST 投影、状态码定制、8 步安全流水线与完整宏属性
- [流式 Procedure](17-procedure-streams.md)：`Streamed<T>` 流式导入导出与 `#[subscription]` 实时订阅
- [SPEC 第 4 节](../SPEC.md#4-入站执行模型)：各检查步骤的精确错误码
