# 关系数据库

用 SQLite 保存笔记。访客能查看列表和详情，只有演示账号 `alice` 可以增删改。

## 配置数据库与默认访问策略

新建 `Cargo.toml`。

```toml
[package]
name = "guide-database"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["seaorm-sqlite", "seaorm-migration", "auth"] }
```

常驻服务首次启动时，`mode=rwc` 会创建数据库。若[在命令行执行迁移](06-migrations.md#常见排错)，指向相对路径的 SQLite 文件需已存在。把 `notes.sqlite` 及对应的 `-wal`、`-shm` 文件加入 `.gitignore`。

新建 `config/database.toml`。

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

允许匿名阅读，写接口单独检查身份。

新建 `config/auth.toml`。

```toml
default_policy = "anonymous"
```

## 定义数据表与建表迁移

`CreateNotes` 按 `Model` 建表。保留 `sea_orm::{self, ..}` 里的 `self`，派生宏需要它。

新建 `src/note.rs`。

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

## 增删改查与分页

`PageQuery` 读取分页参数。`Found` 按路径主键查找记录，找不到返回 `404`。`Valid` 在写库前校验标题和正文。

新建 `src/notes.rs`。

```rust
use crate::note;
use kxed::http::extract::Valid;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, QueryOrder};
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

#[derive(Deserialize, Validate)]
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
    crate::auth::require_editor(&ctx).await?;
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
    crate::auth::require_editor(&ctx).await?;
    let mut changes = note::ActiveModel::from(current);
    changes.title = Set(input.title);
    changes.body = Set(input.body);
    let db = ctx.db()?;
    Ok(Json(changes.update(&*db).await?.into()))
}

pub(crate) async fn destroy(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    crate::auth::require_editor(&ctx).await?;
    let db = ctx.db()?;
    let deleted = note::Entity::delete_by_id(id).exec(&*db).await?;
    if deleted.rows_affected == 0 {
        return Err(AppErr::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}
```

## 接入登录并挂载路由

`alice` 和 `bob` 的演示密码都是 `correct horse battery`。新建 `src/auth.rs`，按服务端校验后的用户 ID 限制写入。

```rust
use kxed::config::SecretString;
use kxed::plugins::auth::{AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession};
use kxed::prelude::*;

const PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw";
const ACCOUNTS: [(&str, &str); 2] = [("1", "alice"), ("2", "bob")];

pub(crate) struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS.iter().any(|(id, _)| *id == session.principal.subject))
    }
}

pub(crate) async fn require_editor(ctx: &AppCtx) -> Result<(), AppErr> {
    if ctx.require_identity().await?.subject() != "1" {
        return Err(AppErr::forbidden());
    }
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: SecretString,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let account = ACCOUNTS.iter().find(|(_, name)| *name == login.name);
    let hash = account.map(|_| PASSWORD_HASH.to_owned());
    let matched = ctx.password_verifier()?.verify_and_upgrade(login.password, hash).await?.is_valid();
    let Some((id, _)) = account.filter(|_| matched) else {
        return Err(AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials").with_code("invalid_credentials"));
    };
    let issued = ctx.auth_sessions()?.issue_token(AuthPrincipal::new(*id), LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

新建 `src/main.rs`。服务启动时自动执行迁移。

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
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(1024)?, auth::Accounts))
        .routes(|router| {
            router
                .route("/login", post(auth::login))
                .route("/notes", get(notes::index))
                .route("/notes/{id}", get(notes::show))
                .group("/admin", |admin| {
                    admin
                        .route("/notes", post(notes::store))
                        .route("/notes/{id}", put(notes::update).delete(notes::destroy));
                });
        })
        .run()
        .await
}
```

## 验证

用空库运行 `cargo run`，另开终端测试匿名请求、只读账号和空标题，再创建三条笔记。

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

前三次请求依次被身份、写权限和标题校验拦下。在全新数据库中，第一个有效请求得到 ID `1`，随后列表总数应为 `3`。如果得到更大的 ID，先确认是否沿用了上次练习的数据库文件。

```text output
401
403
422
{"id":1,"title":"Plan","body":"Plan the release."}
{"id":2,"title":"Build","body":"Build the release."}
{"id":3,"title":"Ship","body":"Ship the release."}
```

接着不带令牌直接匿名请求分页列表、单条详情与越界分页参数：

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/notes?per_page=2'; echo
curl --fail --silent 'http://127.0.0.1:8080/notes?page=2&per_page=2'; echo
curl --fail --silent http://127.0.0.1:8080/notes/2; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/notes?per_page=500'
```

预期输出如下。

```text output
{"data":[{"id":1,"title":"Plan","body":"Plan the release."},{"id":2,"title":"Build","body":"Build the release."}],"meta":{"page":1,"per_page":2,"total":3,"last_page":2},"links":{"first":"/notes?per_page=2&page=1","last":"/notes?per_page=2&page=2","prev":null,"next":"/notes?per_page=2&page=2"}}
{"data":[{"id":3,"title":"Ship","body":"Ship the release."}],"meta":{"page":2,"per_page":2,"total":3,"last_page":2},"links":{"first":"/notes?per_page=2&page=1","last":"/notes?per_page=2&page=2","prev":"/notes?per_page=2&page=1","next":null}}
{"id":2,"title":"Build","body":"Build the release."}
400
```

最后更新第 3 条笔记并删掉第 1 条，验证已删记录读取和重复删除均返回 `404`：

```bash exec
ALICE=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail --silent -X PUT -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Ship","body":"Ship on Friday."}' http://127.0.0.1:8080/admin/notes/3; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/admin/notes/1
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/notes/1
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/admin/notes/1
```

预期输出如下。

```text output
{"id":3,"title":"Ship","body":"Ship on Friday."}
204
404
404
```

重新读取未删除的第 3 条笔记。正文应仍为修改后的 `Ship on Friday.`。这一步还能确认删除第 1 条时没有影响其他记录。

```bash exec
curl --fail --silent http://127.0.0.1:8080/notes/3; echo
```

```text output
{"id":3,"title":"Ship","body":"Ship on Friday."}
```

## 按租户隔离数据

`#[kxed::tenant]` 默认按 `tenant_id` 隔离。路径带 `{tenant}` 时，在路由组加 `tenant_route("tenant")`。查询和写入必须传租户上下文，见[多租户作用域](../../crates/plugins/docs/SEAORM.md#多租户作用域)。

## 自动审计列与软删除

开启 `#[kxed::audit]` 后，用 `audit::soft_delete` 和 `audit::restore` 删除和恢复记录。需跟踪字段变更时，改用 `#[kxed::audit(history)]`。见[审计字段](../reference/AUDIT.md)。

## 事务、第二个数据库与乐观锁

| 场景需求 | 推荐写法 | 关键行为 |
| --- | --- | --- |
| 冲突自动重试事务 | `ctx.transaction(3, \|txn\| async move { .. })` | 死锁、序列化冲突或 SQLite 写锁繁忙（`503` `database_busy`）自动回滚，最多尝试 3 次（含首次，最多重跑 2 次），外部调用放事务外（见 [事务与冲突重试](../../crates/plugins/docs/SEAORM.md#事务与冲突重试)） |
| 整笔事务限制时间 | `ctx.transaction_for(budget, work)` | 先判断超时阶段，再等待回滚句柄。提交时超时需按业务键核实结果。见[回滚实测](33-transaction-timeout.md) |
| 自管事务只限制其中一步 | `CancellableTransaction::begin_on(&db)` | 在执行语句前登记会话。超时后用 `cancel_and_rollback` 消耗事务，按[数据库实际确认结果](../../crates/plugins/docs/SEAORM.md#带超时的事务取消与回滚确认)处理 |
| 第二个库与读写分离 | `ctx.db_of("analytics")?`、`ctx.read_db()?` | 配 `database.connections.analytics` 后按名取连接（漏配返 `500` `database_connection_missing`），只读查询调 `read_db`（见 [具名连接](../../crates/plugins/docs/SEAORM.md#具名连接)、[读写分离](../../crates/plugins/docs/SEAORM.md#读写分离)、[第二个数据库的迁移](06-migrations.md#第二个数据库)） |
| 乐观锁防并发覆盖 | `#[kxed::lock_version]` + `model.update_checked(&db)` | 版本号落后时返回 `409` `database_version_conflict`（多租户实体传 `(&ctx, &db)`，见 [乐观锁](../../crates/plugins/docs/SEAORM.md#乐观锁)） |
| 跨数据库错误分类与重试 | `is_unique_violation`、`is_retryable_tx_conflict`、`with_tx_retry` | 统一识别 SQLite、PostgreSQL、MySQL 与 TiDB 的唯一键冲突及可重试事务冲突，按等幅抖动退避重试（见 [事务与冲突重试](../../crates/plugins/docs/SEAORM.md#事务与冲突重试)） |
| 分布式任务单写者租约 | `WorkerLeaseStore` + `verify_owned_for_update` / `spawn_renewer` | 统一使用数据库服务端时钟避免本机时钟漂移双主，事务内行锁校验归属并自动续租（见 [分布式任务租约](../../crates/plugins/docs/SEAORM.md#分布式任务租约)） |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `.insert(&db)` 或 `.exec(&db)` 编译类型不匹配 | `ctx.db()?` 返回 `Arc<DatabaseConnection>`，SeaORM 原生方法要求传连接本身的引用 | kxed 封装方法（如 `paginate_json`、`audit::soft_delete`）传 `&db`，SeaORM 原生方法解引用传 `&*db` |
| `DeriveEntityModel` 展开提示找不到 `sea_orm` | 模块只导入了子项，未把 `sea_orm` 模块名本身引入当前作用域 | 导入时保留 `use kxed::plugins::seaorm::sea_orm::{self, ..};` |
| SQLite 并发写入偶发 `503` `database_busy` | 手工调 `db.begin()` 开了延迟读事务，升级写锁时撞锁 | 改用 `ctx.transaction(3, ..)`。开启 `task-sqlite` 后也可用 `db.begin_write().await?` |
| 租户实体 `Entity::find()` 编译缺参数 | `#[kxed::tenant]` 实体要求显式绑定租户上下文 | 改为 `Entity::find(&ctx)?`，写操作首参同样传 `&ctx` |

## 参考

- [迁移](06-migrations.md)：回滚重建表结构、填充初始数据与隔离测试数据库
- [SeaORM plugin](../../crates/plugins/docs/SEAORM.md) 与 [plugin-stack 示例](../../examples/plugin-stack/README.md)
