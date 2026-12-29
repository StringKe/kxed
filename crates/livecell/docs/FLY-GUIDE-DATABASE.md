# 给文章后台接上数据库与登录

[Livecell](../README.md) · [店铺后台示例](../../../examples/full-admin/README.md)

本篇接着[内存版](FLY-GUIDE.md)的 `newsroom` 工程做。`src/articles.rs`、`src/home.rs` 和 `assets/app.css` 保持原样，完成后 `alice` 登录只能访问自己所属租户的文章。

## 7. 登录、账户与租户

先停止内存版服务。保留文章页、首页和 CSS，替换依赖、存储和入口。新地址为 `/t/{tenant}/articles`，未登录的浏览器会跳转到 `/account/login`。

下面会在本地创建数据库并回滚一次演示表。只在新建的 `newsroom` 目录操作。

### 依赖与配置

改用 SQLite、SeaORM 和账户插件。`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-fly-seaorm", "seaorm-sqlite", "seaorm-migration", "security"] }
```

将本地 HTTP 例外放在 `config/environments/local/`。生产环境设 `KXED_ENV=production` 并使用 HTTPS。

本地直连开发设来源 IP 策略为 `peer`，新建 `config/environments/local/security.toml`：

```toml
[trusted_proxy]
policy = "peer"
```

仅为本机 HTTP 调试关闭 Cookie 的 `Secure` 属性。新建 `config/environments/local/session.toml`。

```toml
[cookie]
secure = false
```

指定 SQLite 数据库文件（服务进程与命令行工具在同一目录下共用该文件），新建 `config/database.toml`：

```toml
url = "sqlite://newsroom.sqlite?mode=rwc"
max_connections = 8
```

开启 SQLite WAL，让运维命令与服务共享数据库。新建 `config/environments/local/database.toml`。

```toml
sqlite_journal_mode = "wal"
```

配置手机验证器扫码显示的签发方名称，新建 `config/fly.toml`：

```toml
[accounts]
totp_issuer = "newsroom"
```

演示密钥仅供本地使用。上线前通过 `KXED__APP__KEY` 注入[独立密钥](../../../deploy/README.md#密钥生成)。新建 `config/environments/local/app.toml`。

```toml
key = "ZmVkY2JhOTg3NjU0MzIxMGZlZGNiYTk4NzY1NDMyMTBmZWRjYmE5ODc2NTQzMjEwZmVkY2JhOTg3NjU0MzIxMA=="
```

### 表与迁移

迁移和插件共用 `AccountTables`。先合入账户迁移，再建文章表。用 `DemoSeeder` 添加[演示数据](../../../docs/guide/06-migrations.md#演示数据)。认证和会话表由账户插件创建。

新建 `src/db.rs`：

```rust
use crate::store::entity as article;
use kxed::plugins::livecell::fly::seaorm::AccountTables;
use kxed::plugins::livecell::FlyAccountPlugin;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::{Seed, Seeder};
use kxed::prelude::AppErr;

/// 演示文章所属的租户；租户本身用 `fly tenant create` 建出。
pub(crate) const TENANT: &str = "acme";

/// 演示文章的标题、状态与正文，由 `DemoSeeder` 写入。
const SEED: [(&str, &str, &str); 3] = [
    ("Ship the admin panel", "published", "Panel skeleton, navigation and one resource."),
    ("Draft the release notes", "draft", "Collect the changes worth announcing."),
    ("Interview the on-call team", "draft", "Ask what breaks most often."),
];

pub(crate) fn account_tables() -> AccountTables {
    AccountTables::with_prefix("newsroom_account").expect("valid account table prefix")
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = FlyAccountPlugin::migrations(account_tables());
        migrations.push(Box::new(CreateArticles));
        migrations
    }
}

struct CreateArticles;

impl MigrationName for CreateArticles {
    fn name(&self) -> &str {
        "m20261006_000001_create_articles"
    }
}

#[async_trait]
impl MigrationTrait for CreateArticles {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(article::Entity)).await
    }

    /// `migrate down` 只回滚实现了 `down` 的迁移；文章表连同其中的文章一起删除。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(article::Entity).to_owned()).await
    }
}

pub(crate) struct DemoSeeder;

/// `db seed` 每运行一次写入一份；三篇在同一个写事务里，任一条失败时全部回滚。
impl Seeder for DemoSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        for (title, status, body) in SEED {
            article::ActiveModel {
                tenant_id: Set(TENANT.to_owned()),
                title: Set(title.to_owned()),
                status: Set(status.to_owned()),
                body: Set(body.to_owned()),
                ..Default::default()
            }
            .insert(db)
            .await?;
        }
        Ok(())
    }
}
```

### 按租户存取

沿用内存版的方法签名。`member_role_of` 复核当前成员资格，查询、更新和删除都要加 `Column::TenantId.eq(tenant)`。

`src/store.rs` 的完整内容是：

```rust
use kxed::plugins::livecell::fly::{into_resource_error, ResourceError};
use kxed::plugins::livecell::sdui::Viewer;
use kxed::plugins::livecell::FlyAccounts;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder,
};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

pub(crate) mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "newsroom_articles")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
        pub status: String,
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity, Model};

pub(crate) struct Article {
    pub(crate) title: String,
    pub(crate) status: String,
    pub(crate) body: String,
}

#[derive(Clone)]
pub(crate) struct Store {
    db: DatabaseConnection,
    accounts: Arc<FlyAccounts>,
}

fn row(model: Model) -> Value {
    json!({ "id": model.id, "title": model.title, "status": model.status, "body": model.body })
}

impl Store {
    pub(crate) fn new(db: DatabaseConnection, accounts: Arc<FlyAccounts>) -> Self {
        Self { db, accounts }
    }

    pub(crate) async fn tenant(&self, viewer: &Viewer) -> Result<Option<String>, ResourceError> {
        let role = self.accounts.member_role_of(viewer).await.map_err(into_resource_error)?;
        Ok(role.and(viewer.tenant()).map(str::to_owned))
    }

    pub(crate) async fn list(&self, tenant: &str) -> Result<Vec<Value>, ResourceError> {
        let models = Entity::find()
            .filter(Column::TenantId.eq(tenant))
            .order_by_asc(Column::Id)
            .all(&self.db)
            .await?;
        Ok(models.into_iter().map(row).collect())
    }

    pub(crate) async fn count(&self, tenant: &str, status: Option<&str>) -> Result<u64, ResourceError> {
        let mut query = Entity::find().filter(Column::TenantId.eq(tenant));
        if let Some(status) = status {
            query = query.filter(Column::Status.eq(status));
        }
        Ok(query.count(&self.db).await?)
    }

    pub(crate) async fn find(&self, tenant: &str, id: i64) -> Result<Option<Value>, ResourceError> {
        let model = Entity::find_by_id(id)
            .filter(Column::TenantId.eq(tenant))
            .one(&self.db)
            .await?;
        Ok(model.map(row))
    }

    pub(crate) async fn create(&self, tenant: &str, article: Article) -> Result<i64, ResourceError> {
        let model = ActiveModel {
            tenant_id: Set(tenant.to_owned()),
            title: Set(article.title),
            status: Set(article.status),
            body: Set(article.body),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(model.id)
    }

    pub(crate) async fn update(&self, tenant: &str, id: i64, article: Article) -> Result<bool, ResourceError> {
        let result = Entity::update_many()
            .set(ActiveModel {
                title: Set(article.title),
                status: Set(article.status),
                body: Set(article.body),
                ..Default::default()
            })
            .filter(Column::Id.eq(id))
            .filter(Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    pub(crate) async fn delete(&self, tenant: &str, id: i64) -> Result<bool, ResourceError> {
        let result = Entity::delete_many()
            .filter(Column::Id.eq(id))
            .filter(Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await?;
        Ok(result.rows_affected > 0)
    }
}
```

### 注册插件和面板

用 `FlyAccountPlugin::seaorm` 注册账户路由和数据库会话。它已提供 `SessionPlugin` 和 `AuthPlugin`。启用 `Tenancy::Multi`，在 `with_panels` 中登记面板。

`src/main.rs` 的完整内容是：

```rust
mod articles;
mod db;
mod home;
mod store;

use kxed::plugins::livecell::fly::{account::Tenancy, Panel};
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{style, FlyAccountPlugin, Layout, LivecellPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let livecell = LivecellPlugin::new().with_layout(Layout::new().with_styles([style!(file: "assets/app.css")]));
    let pages = livecell.runtime();
    let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/articles", db::account_tables())?
        .with_tenancy(Tenancy::Multi)
        .with_panels(move |ready| {
            let store = store::Store::new(ready.connection(), ready.accounts());
            let articles = articles::Articles::new(store.clone());
            Panel::new("newsroom", "/t/{tenant}", ready.accounts())
                .tenant_parameter("tenant")
                .brand(Brand::make("Newsroom"))
                .dashboard("/", move || home::Home::new(store.clone()))
                .resource(articles)
                .register(&pages)?;
            Ok(())
        });
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<db::Migrator>(MigrationLock::new("newsroom.migrations"))
                .seed::<db::DemoSeeder>(),
        )
        .bundle(accounts)
        .run()
        .await
}
```

成员管理页、邀请接口和自助注册是可选功能，跑通下面的验证后按[扩展后台](FLY-GUIDE-EXTEND.md#可选的成员用户和租户管理页)接入。

### 验证

1. 启动服务并自动迁移。

```bash run
cargo run
```

2. 另开终端，进入同一目录。新建租户 `acme`，创建账户 `alice` 并赋予 `admin` 角色。下例使用临时密码文件，测试后删除它和 `cookies.txt`。

```bash exec
printf '%s\n' 'newsroom-demo-password' > password.txt
```

```bash exec
cargo run -- fly tenant create acme "Acme News"
```

```bash exec
cargo run -- fly user create alice --display-name Alice < password.txt
```

```bash exec
cargo run -- fly member add acme alice --role admin
```

3. 在演示数据库上回滚文章表，检查迁移状态，再重新建表并添加数据。

```bash exec
cargo run -- migrate down --force
```

预期输出：

```text output
MIGRATION
m20261006_000001_create_articles
```

```bash exec
cargo run -- migrate status
```

预期输出中，账户插件带来的审计表、账户表和会话表保持 `applied`，文章表变为 `pending`：

```text output
MIGRATION                                            STATUS
m20261022_000001_kxed_audit_log                      applied
m20261211_000001_kxed_audit_log_created_at_id        applied
m20261211_000002_kxed_audit_log_actor_created_at_id  applied
m20261220_000001_kxed_audit_log_comments             applied
m20261221_000001_identity_schema_newsroom_account    applied
m20261221_000001_kxed_session_tables                 applied
m20261221_000002_kxed_session_comments               applied
m20261006_000001_create_articles                     pending
```

```bash exec
cargo run -- migrate up
```

预期输出：

```text output
MIGRATION
m20261006_000001_create_articles
```

灌入演示文章数据：

```bash exec
cargo run -- db seed --force
```

预期输出：

```text output
SEEDER
DemoSeeder
```

4. 未登录的 curl 请求应返回 401。获取 CSRF 令牌并登录后，检查跳转地址与文章标题。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/t/acme/articles
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/login | grep -o '<input[^>]*name="csrf"[^>]*>' | sed -n 's/.*value="\([^"]*\)".*/\1/p' | head -n 1)
test -n "$CSRF"
curl --silent --output /dev/null --write-out '%{http_code} %header{location}\n' --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode username=alice --data-urlencode password=newsroom-demo-password http://127.0.0.1:8080/account/login
curl --silent --cookie cookies.txt http://127.0.0.1:8080/t/acme/articles | grep -o 'Ship the admin panel' | head -n 1
```

预期输出：

```text output
401
303 /t/acme/articles
Ship the admin panel
```

浏览器打开 `http://127.0.0.1:8080/t/acme/articles`，以 `alice` 和 `newsroom-demo-password` 登录。页面应返回文章列表。账户只属于 `acme`，顶栏不会出现租户切换菜单。访问未加入的租户，不能看到任何文章。

## 8. 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 本地 `http://127.0.0.1` 登录成功后又跳回登录页 | Session Cookie 默认开启 `Secure` 仅在 HTTPS 下发送 | 在本地开发环境配置 `config/environments/local/session.toml` 设 `cookie.secure = false` |
| 接入 `FlyAccountPlugin::seaorm` 后启动报插件冲突 | 同时手动注册了 `SessionPlugin` 或默认 guard 的 `AuthPlugin` | 删掉重复的 `SessionPlugin` 与 `AuthPlugin`（`FlyAccountPlugin::seaorm` 已自动配齐两者） |
| 创建用户后访问 `/t/acme/articles` 显示无权限 | 仅执行了 `fly user create`，尚未将该账号加入 `acme` 租户 | 运行 `cargo run -- fly member add acme <user> --role admin` 绑定租户角色 |
| 子站已登录，侧栏仍看不到应用切换器 | 当前用户可见的入口少于两个，或子站没收到清单 | 先核对总台 `snapshot()` 和子站 `pull_once` 的结果，再检查用户对各 `app:<slug>` 的访问权限 |
| 已经打开的记录被收回权限，操作被拒后仍显示旧内容 | 面板仍允许访问，内页动作单独被拒 | 在需要清空内容的资源注册后调用 `.clear_on_forbidden_event()`，按[失权场景](FLY.md#授权复核与超时收紧)复测 |
| 自定义 CSS 换了 `--kxed-primary` 但输入框焦点框还是蓝色 | 焦点环 `--kxed-ring` 在根节点已完成求值 | 在 `.kxed-fly` 规则块内一并声明 `--kxed-ring: var(--kxed-primary);` |

## 下一步

[扩展后台](FLY-GUIDE-EXTEND.md)、[账户运维](FLY.md#账户运维命令)、[页面设计](FLY-DESIGN.md)、[组件测试](LIVECELL.md#组件测试驱动)、[多租户示例](../../../examples/fly-tenant/README.md)、[多实例部署](../../../deploy/README.md#livecell-多进程)
