# 关系数据库：增删改查

本篇用 SeaORM 和 SQLite 写一组笔记接口：迁移建表、分页列表、查看、新建、修改与删除，写操作只给编辑角色。

## 写代码

新建 `Cargo.toml`，打开 SQLite 驱动、迁移框架、认证与请求体校验四个 feature。`garde` 的 derive 展开引用 `::garde`，应用要直接依赖它，版本跟随 kxed 根 `Cargo.toml` 的 `[workspace.dependencies]`：

```toml
[package]
name = "guide-database"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "auth", "validate"] }
garde = { version = "0.23", features = ["derive"] }
```

新建 `config/database.toml`，`SeaOrmPlugin` 按其中的 `url` 连接业务数据库：

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

新建 `config/auth.toml`，读接口公开、写接口在路由上要求角色，所以认证的缺省策略改成匿名：

```toml
default_policy = "anonymous"
```

新建 `src/note.rs`，写实体和建表迁移：

```rust
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::entity::prelude::*;
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{self, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
    pub body: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

impl kxed::plugins::seaorm::RouteBinding for Entity {}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes)]
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        "m20261013_000001_create_notes"
    }
}

#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(Entity)).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Entity).to_owned()).await
    }
}
```

`use ..::sea_orm::{self, ..}` 把 `sea_orm` 这个名字引入当前模块：`DeriveEntityModel` 等派生宏展开成 `sea_orm::..` 路径，应用不直接依赖 sea-orm 时靠这一行解析，漏写时编译报找不到 `sea_orm`。迁移名手写 `MigrationName`，按 `m<日期>_<序号>_<动作>` 命名，顺序与名字一致。`garde` 的版本与 kxed 不一致时编译报 garde 的 trait 不匹配，把版本改成 kxed 根 `Cargo.toml` 里的那一个。

新建 `src/notes.rs`，写五个 handler：

```rust
use crate::note;
use kxed::http::extract::Valid;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, QueryOrder};
use kxed::plugins::seaorm::Found;
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct NoteView {
    id: i64,
    title: String,
    body: String,
}

impl From<note::Model> for NoteView {
    fn from(model: note::Model) -> Self {
        Self { id: model.id, title: model.title, body: model.body }
    }
}

#[derive(Deserialize, garde::Validate)]
pub(crate) struct NoteInput {
    #[garde(length(min = 1, max = 200))]
    title: String,
    #[garde(length(max = 10000))]
    body: String,
}

pub(crate) async fn index(ctx: AppCtx, page: PageQuery) -> Result<Collection<NoteView>, AppErr> {
    let db = ctx.db()?;
    let notes = note::Entity::find().order_by_asc(note::Column::Id);
    Ok(notes.paginate_json(&db, &page).await?.map(NoteView::from))
}

pub(crate) async fn show(Found(current): Found<note::Entity>) -> Json<NoteView> {
    Json(current.into())
}

pub(crate) async fn store(ctx: AppCtx, Valid(Json(input)): Valid<Json<NoteInput>>) -> Result<(StatusCode, Json<NoteView>), AppErr> {
    let db = ctx.db()?;
    let created = note::ActiveModel {
        title: Set(input.title),
        body: Set(input.body),
        ..Default::default()
    }
    .insert(&*db)
    .await?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

pub(crate) async fn update(ctx: AppCtx, Found(current): Found<note::Entity>, Valid(Json(input)): Valid<Json<NoteInput>>) -> Result<Json<NoteView>, AppErr> {
    let mut changes = note::ActiveModel::from(current);
    changes.title = Set(input.title);
    changes.body = Set(input.body);
    let db = ctx.db()?;
    Ok(Json(changes.update(&*db).await?.into()))
}

pub(crate) async fn destroy(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    let db = ctx.db()?;
    let deleted = note::Entity::delete_by_id(id).exec(&*db).await?;
    if deleted.rows_affected == 0 {
        return Err(AppErr::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}
```

kxed 自己收连接的入口（`paginate_json`、`cursor_json`、租户实体与 `#[kxed::lock_version]` 生成的方法、`audit::soft_delete` 等）收 `&impl AsConnection`，`ctx.db()?` 返回的 `Arc` 直接写 `&db`；SeaORM 自己的 `.insert`、`.update`、`.all`、`.exec` 对 `ConnectionTrait` 泛型，要写 `&*db` 取出连接。

新建 `src/auth.rs`，写登录与角色来源：

```rust
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::config::SecretString;
use kxed::identity::Identity;
use kxed::plugins::auth::{AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession};
use kxed::prelude::*;

/// 两个演示账户的密码都是 `correct horse battery`。真实应用把账户、Argon2id 哈希与角色存在数据库里。
const PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw";

const ACCOUNTS: [(&str, &str); 2] = [("1", "alice"), ("2", "bob")];

pub(crate) struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS.iter().any(|(id, _)| *id == session.principal.subject))
    }
}

/// alice 是编辑，bob 没有角色。
pub(crate) struct Roles;

impl GuardAccess for Roles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only((identity.subject() == "1").then_some("editor"))?)
    }
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: SecretString,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let account = ACCOUNTS.iter().find(|(_, name)| *name == login.name);
    let hash = account.map(|_| PASSWORD_HASH.to_owned());
    let matched = ctx
        .password_verifier()?
        .verify_and_upgrade(login.password, hash)
        .await?
        .is_valid();
    let Some((id, _)) = account.filter(|_| matched) else {
        return Err(AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials").with_code("invalid_credentials"));
    };
    let issued = ctx
        .auth_sessions()?
        .issue_token(AuthPrincipal::new(*id), LoginOptions::default())
        .await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

`src/main.rs`：

```rust
mod auth;
mod note;
mod notes;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<note::Migrator>(MigrationLock::new("notes.migrations")))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(1024)?, auth::Accounts)
                .with_access(auth::Roles),
        )
        .routes(|router| {
            router
                .route("/login", post(auth::login))
                .route("/notes", get(notes::index))
                .route("/notes/{id}", get(notes::show))
                .group("/admin", |admin| {
                    admin
                        .layer(require_role("editor"))
                        .route("/notes", post(notes::store))
                        .route("/notes/{id}", put(notes::update).delete(notes::destroy));
                });
        })
        .run()
        .await
}
```

`SeaOrmPlugin::migrate` 在发布连接之前执行 `Migrator`，迁移失败即启动失败。`/admin` 组里的三条写路由都经过 `require_role("editor")`，公开的读路由不经过它。工作目录里的 `notes.sqlite` 及其 `-wal`、`-shm` 文件加进 `.gitignore`。

演示账户是常量，`login` 只取 `is_valid()`，这会丢掉 `Rehashed` 带回的新哈希；账户存在表里时 match `Rehashed` 写回，见 [auth README 的登录时升级哈希](../../plugins/auth/README.md#登录时升级哈希)。

## 验证

从一个新的 `notes.sqlite` 开始。先确认写接口的三道关：没登录、登录了但不是编辑、请求体不合规，再由 alice 新建三条笔记：

```bash exec
ALICE=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
BOB=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"bob","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"title":"Plan","body":"Plan the release."}' http://127.0.0.1:8080/admin/notes
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $BOB" -H 'content-type: application/json' -d '{"title":"Plan","body":"Plan the release."}' http://127.0.0.1:8080/admin/notes
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"","body":""}' http://127.0.0.1:8080/admin/notes
curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Plan","body":"Plan the release."}' http://127.0.0.1:8080/admin/notes; echo
curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Build","body":"Build the release."}' http://127.0.0.1:8080/admin/notes; echo
curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Ship","body":"Ship the release."}' http://127.0.0.1:8080/admin/notes; echo
```

预期输出，依次是没登录、bob 缺编辑角色、标题为空，然后是三条新笔记：

```text output
401
403
422
{"id":1,"title":"Plan","body":"Plan the release."}
{"id":2,"title":"Build","body":"Build the release."}
{"id":3,"title":"Ship","body":"Ship the release."}
```

不登录也能读：每页两条翻两页，再查看一条，最后是越界的每页条数：

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/notes?per_page=2'; echo
curl --fail --silent 'http://127.0.0.1:8080/notes?page=2&per_page=2'; echo
curl --fail --silent http://127.0.0.1:8080/notes/2; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/notes?per_page=500'
```

预期输出：

```text output
{"data":[{"id":1,"title":"Plan","body":"Plan the release."},{"id":2,"title":"Build","body":"Build the release."}],"meta":{"page":1,"per_page":2,"total":3,"last_page":2},"links":{"first":"/notes?per_page=2&page=1","last":"/notes?per_page=2&page=2","prev":null,"next":"/notes?per_page=2&page=2"}}
{"data":[{"id":3,"title":"Ship","body":"Ship the release."}],"meta":{"page":2,"per_page":2,"total":3,"last_page":2},"links":{"first":"/notes?per_page=2&page=1","last":"/notes?per_page=2&page=2","prev":"/notes?per_page=2&page=1","next":null}}
{"id":2,"title":"Build","body":"Build the release."}
400
```

修改第 3 条，删除第 1 条，再查看和删除同一条：

```bash exec
ALICE=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail --silent -X PUT -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Ship","body":"Ship on Friday."}' http://127.0.0.1:8080/admin/notes/3; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/admin/notes/1
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/notes/1
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/admin/notes/1
```

预期输出：

```text output
{"id":3,"title":"Ship","body":"Ship on Friday."}
204
404
404
```

## 对照 Laravel

| Laravel | kxed |
|---|---|
| Eloquent model | `DeriveEntityModel` 实体，读写经 `ActiveModel` |
| `Note::paginate(10)`、`cursorPaginate(10)` | 参数写 `PageQuery` 或 `CursorQuery`，`find()` 链以 `.paginate_json(&db, &page)` 或 `.cursor_json(&db, &query, [..])` 收尾，得到 `Collection` |
| 路由模型绑定 `fn show(Note $note)` | handler 参数写 `Found(note): Found<note::Entity>`，实体上写 `impl RouteBinding for Entity {}`；`withTrashed()` 对应 `FoundWithTrashed<E>`，嵌套路由不像 `scopeBindings()` 约束父资源，要在 handler 里核对 |
| `Note::findOrFail($id)` | `find_by_id(id).one(..)` 得到 `Option`，`None` 时返回 `AppErr::not_found()`（404 `not_found`，与 Policy 隐藏对象的响应相同） |
| `$request->validate([...])` | 请求体类型上写 `#[garde(..)]` 规则，参数写 `Valid<Json<T>>` |
| API Resource | `NoteView` 这类 `#[derive(Serialize)]` struct，只输出想公开的字段 |
| `Route::prefix('admin')->middleware(..)->group(..)` | `group("/admin", \|admin\| { admin.layer(require_role("editor")) .. })` |
| 全局 scope 加 `tenant_id`（如 `BelongsToTenant` trait） | 实体写 `#[kxed::tenant]`（租户列缺省 `tenant_id`），读 `Entity::find(&ctx)?`，写 `model.insert(&ctx, &db)`、`update`、`delete`；漏写租户编译不过 |
| 租户表上的 `upsert`、`insertOrIgnore` | `Entity::insert(&ctx, model)?.on_conflict_update([..], [..])?` 与 `.on_conflict_do_nothing()`，冲突行属于别的租户时不写入；`on_conflict_do_nothing` 只忽略主键冲突，PostgreSQL 与 SQLite 上其他唯一键冲突是 409。要知道是否被跳过时，PostgreSQL 与 SQLite 上看 `exec` 的 409 或 `exec_without_returning` 的 0；MySQL 与 TiDB 上两种冲突处理都执行，但跳过的行也报 1 行，那里在事务里先 `find_by_id` 再 `update` 或 `insert`，见 [按租户隔离数据](#按租户隔离数据) 与 [冲突结局](../../plugins/seaorm/README.md#冲突结局) |
| `DB::transaction(fn, 3)` | `ctx.transaction(3, \|txn\| async move { .. })`，冲突时整段重放 |
| `DB::connection('analytics')` | `ctx.db_of("analytics")?` |
| `SoftDeletes` 与 `created_by` 这类列 | 实体写 `#[kxed::audit]`，见 [审计列与软删除](#审计列与软删除) |
| 乐观锁（版本列，并发编辑不互相覆盖） | 实体写 `#[kxed::lock_version]`，更新用 `model.update_checked(&db)`，租户实体是 `model.update_checked(&ctx, &db)`，版本不符返回 409 `database_version_conflict`；这三行见 [事务、第二个数据库与乐观锁](#事务第二个数据库与乐观锁) |

## 实体与迁移

`src/note.rs` 的 `Model` 是一行笔记，`DeriveEntityModel` 由它生成 `Entity`、`Column`、`ActiveModel` 等类型，建表语句也从它推出。主键 `id` 是自增整数。

`Migrator` 列出全部迁移，服务进程启动时在迁移锁 `notes.migrations` 下执行。迁移的写法、`migrate` 命令、演示数据与测试数据见 [迁移与演示数据](20-migrations.md)。

换 PostgreSQL 或 MySQL 时，feature `seaorm-sqlite` 换成 `seaorm-postgres` 或 `seaorm-mysql`，`database.url` 换成对应的连接串，代码不用改。这两个 feature 要在 `Cargo.toml` 里照抄 README 的 [依赖补丁](../../README.md#依赖补丁)，漏掉时编译失败；多进程部署时各进程连同一个库，见 [扩容指南](../SCALING.md)。

## 增删改查与分页

handler 用 `ctx.db()?` 取连接，SeaORM 返回的 `DbErr` 直接用 `?` 转成 `AppErr`：拿不到连接时是 503，库错误原文只进日志。

- show 与 update 的参数 `Found<note::Entity>` 按路径里的 `{id}` 取一行，没有就 404 `not_found`，`id` 不是整数时 400 `invalid_path`；实体上的 `impl RouteBinding for Entity {}` 允许这样绑定，`#[kxed::tenant]` 与 `#[kxed::audit]`（审计列与软删除，见 [下文](#审计列与软删除)）实体不写这一行，宏自带只取当前租户、排除软删除行的版本。路由有多个参数时要指明主键在哪个参数（`const PARAM: Option<&'static str> = Some("note");`，宏实体写 `#[kxed::tenant(param = "note")]`），没指明或指明的参数不在其中是 500 `invalid_path`；只有一个参数的路由照旧取唯一参数，加了 `PARAM` 之后 `/notes/{id}` 不受影响。绑定不做授权，`/teams/{team}/notes/{note}` 取到的 note 不一定属于 team，要在 handler 里核对父键或 `ctx.authorize`，见 [路由模型绑定](../../plugins/seaorm/README.md#路由模型绑定)。update 把取到的行转成 `ActiveModel`，只改 `Set` 过的列。
- `destroy` 按受影响的行数判断这一行是否存在，删第二次得到 404。
- `index` 的参数 `PageQuery` 读 `?page=&per_page=`，`per_page` 缺省 15、上限 100，越界是 400 `invalid_page`；`paginate_json` 先数同一条件下的总数，再取本页，返回 `{data, meta, links}` 的 `Collection`，`map` 把实体转成 `NoteView`。查询要自带 `order_by`。

响应体用 `NoteView`，不直接序列化实体：表里加了内部字段时，接口不会跟着多输出一列。大表翻到很深的页时 `OFFSET` 变慢，把参数换成 `CursorQuery`，收尾换成 `.cursor_json_desc(&db, &query, [note::Column::Id])`：它按给出的列做 keyset 分页，列的组合要唯一，通常是排序列加主键，见 [SeaORM plugin 的分页](../../plugins/seaorm/README.md#分页)。

## 请求体校验

`Valid<Json<NoteInput>>` 先按 JSON 解析，再执行 `#[garde(..)]` 规则。不通过时 handler 不运行，响应是 422，`error` 为 `validation_failed`，`fields` 按字段列出失败原因。每个字段都要写规则，不需要校验的字段写 `#[garde(skip)]`。

查询串与路径参数解析失败分别是 400 `invalid_query` 与 `invalid_path`，错误写法的完整表见 [HTTP 路由的返回错误](02-http.md#返回错误)。

## 按角色保护写操作

`require_role("editor")` 是普通 tower layer，判定与 handler 里写 `ctx.require_role("editor").await?` 相同：没有身份 401，缺少角色 403 `forbidden`，在解析请求体之前就拒绝。按权限放行写 `require_permission("note.write")`。

角色从 `src/auth.rs` 的 `Roles` 来：它实现 `GuardAccess`，按身份返回 `Grants`，在 `AuthPlugin` 上用 `with_access` 注册。登录、撤销、限流与把 token 存进共享数据库的写法见 [认证](13-auth.md)，`MemoryAuthStore` 只适合单进程。

## 按租户隔离数据

多个租户共用 `notes` 表时，在实体上写 `#[kxed::tenant]`（取 `tenant_id` 列）。这个实体的查询和写入从此都先传租户：`note::Entity::find(&ctx)?`、`note::Entity::find_by_id(&ctx, id)?`、`model.insert(&ctx, &db)`、`model.update(&ctx, &db)`、`model.delete(&ctx, &db)`，忘了传就编译不过。租户取登录身份的 `Identity::tenant()`，请求体里的 `tenant_id` 会被覆盖；别的租户的行查不到，改和删都是 404。

`note::Entity::insert(&ctx, model)?`、`insert_many` 与 `update_many` 返回 `TenantInsert`、`TenantInsertMany` 与 `TenantUpdateMany`，只能执行，不能再接 SeaORM 的 `on_conflict`。upsert 写 `.on_conflict_update([note::Column::Id], [note::Column::Title])?`，冲突行属于别的租户时不改写。

MySQL 与 TiDB 上 `exec` 与 `exec_without_returning` 分不清写入与跳过，带冲突处理的 `exec_with_returning` 是 500 `database_backend_unsupported`、不发出语句。要知道是否写入时，不加冲突处理直接执行并匹配 409，或在 `ctx.transaction(3, |txn| ..)` 里先 `note::Entity::find_by_id(&ctx, id)?.one(&txn).await?` 读出已有的行，再 `model.update(&ctx, &txn)` 或 `model.insert(&ctx, &txn)`。各执行方法在各后端的结局见 [冲突结局](../../plugins/seaorm/README.md#冲突结局)。

路径形如 `/tenants/{tenant}/notes` 的路由组再加 `tenant_route("tenant")`，路径里的租户与身份不符时 403 `tenant_mismatch`。不带租户条件的写法清单与 Task 里的用法见 [SeaORM plugin](../../plugins/seaorm/README.md#多租户作用域)。

## 审计列与软删除

要记录每行由谁、何时创建、修改与删除时，实体加 `#[kxed::audit]`：宏注入 `created_at`、`created_by_id`、`created_by_type`、对应的三个 `updated_*` 与可空的三个 `deleted_*`，`ActiveModel` 的 `insert` 与 `update` 按当前操作者自动写入，调用方对这些字段的赋值被覆盖。操作者取登录身份，Task 里取提交者，没有身份时是 `system`。逐次记录修改写 `#[kxed::audit(history)]`，见 [变更历史](../AUDIT.md#变更历史)。

`ActiveModel::delete` 返回错误，删除写 `audit::soft_delete::<E>(&db, condition)`，它写 `deleted_*`，同时把 `updated_*` 更新为当前操作者，已删除的行重复删除不改写第一次的删除者；`audit::restore` 恢复，`audit::force_delete` 物理删除；`E::find()` 不过滤已删除的行，读未删除的行用 `audit::find_visible::<E>()`。列的类型、操作者的来源与定期清理软删除行的写法见 [审计字段](../AUDIT.md)，建表与批量写入见 [SeaORM plugin 的审计实体](../../plugins/seaorm/README.md#审计实体)。

## 事务、第二个数据库与乐观锁

`ctx.transaction(3, |txn| async move { .. })` 遇到死锁、序列化冲突、锁等待超时或 SQLite BUSY（503 `database_busy`）时回滚，把整个闭包从头重放，最多 3 次。闭包是 `FnMut`，捕获的值先在闭包里 clone 再 move 进 `async` 块：`|txn| { let title = title.clone(); async move { .. } }`。发消息、调外部接口放到它返回之后，见 [事务与冲突重试](../../plugins/seaorm/README.md#事务与冲突重试)。

报表库这类第二个数据库写在 `database.connections.<name>` 下，handler 用 `ctx.db_of("analytics")?` 取连接池，名字没配置时是 500 `database_connection_missing`。在它上面开重放事务写 `ctx.transaction_of("analytics", 3, work)`，与缺省连接的 `ctx.transaction(3, work)` 同形，见 [具名连接](../../plugins/seaorm/README.md#具名连接)。只读副本配成具名连接再设 `database.read_connection`，只读查询用 `ctx.read_db()?`，见 [读写分离](../../plugins/seaorm/README.md#读写分离)。

并发编辑同一条记录时，实体加 `#[kxed::lock_version]` 与 `lock_version: i64` 列，表单带上读出的版本，提交时用宏生成的 `model.update_checked(&db)`：版本不符返回 409 `database_version_conflict`，不写入，客户端重新读取后再提交。实体同时写了 `#[kxed::tenant]` 时这个方法是 `model.update_checked(&ctx, &db)`，与 `insert`、`update` 一样漏传租户编译不过，别的租户的行同样得到 409。规则见 [乐观锁](../../plugins/seaorm/README.md#乐观锁)，这一节的三种写法连同测试在 [plugin-stack 示例](../../examples/plugin-stack/README.md#审计业务表) 里可以直接运行。

plugin-stack 示例直接依赖各个 plugin crate，写的是 `#[kxed_plugin_seaorm::lock_version]` 与 `kxed_plugin_seaorm::AppCtxDatabase`；只依赖 facade 的应用对应写 `#[kxed::lock_version]` 与 `kxed::plugins::seaorm::AppCtxDatabase`，两者是同一个实现。

## 参考

- [迁移与演示数据](20-migrations.md)：`migrate` 各命令、Seeder 与测试数据
- [SeaORM plugin](../../plugins/seaorm/README.md)：连接池、健康探测与业务表迁移
- [plugin-stack 示例](../../examples/plugin-stack/README.md)：带审计列的 CRUD 与测试
