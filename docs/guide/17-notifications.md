# 通知：站内信与在线推送

本篇给发票付款加一条通知：收款人收到站内信，在线时页面马上收到提示。

## 写代码

新建 `Cargo.toml`，打开 SQLite 驱动、迁移框架与通知三个 feature：

```toml
[package]
name = "guide-notifications"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "notify"] }
```

新建 `config/database.toml`，`SeaOrmPlugin` 按其中的 `url` 连接业务数据库，通知的三张表也建在这个库里：

```toml
url = "sqlite://billing.sqlite?mode=rwc"
```

新建 `src/inbox.rs`，写通知类型、付款、站内信与 WebSocket 四部分：

```rust
use kxed::identity::GuardName;
use kxed::net::Uid;
use kxed::plugins::notify::{Channels, DatabaseNotification, Notification, Recipient};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

/// 演示把用户 id 写在路径里，都按默认 guard `user` 的账户处理。
fn guard() -> GuardName {
    GuardName::new("user").expect("a valid guard name")
}

pub(crate) struct InvoicePaid {
    invoice: u64,
}

impl Notification for InvoicePaid {
    const NAME: &'static str = "invoice_paid";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().push()
    }

    fn to_database(&self) -> Value {
        json!({ "invoice": self.invoice })
    }
}

pub(crate) async fn pay(ctx: AppCtx, Path((user, invoice)): Path<(String, u64)>) -> Result<StatusCode, AppErr> {
    let transaction = ctx.db()?.begin_write().await?;
    // 把发票标成已付的业务写入用同一个 transaction。
    ctx.notify(&Recipient::user_of(&guard(), &user), InvoicePaid { invoice }).within(&transaction).await?;
    transaction.commit().await?;
    Ok(StatusCode::CREATED)
}

#[derive(Serialize)]
pub(crate) struct NotificationView {
    name: String,
    body: Value,
    read: bool,
}

impl From<DatabaseNotification> for NotificationView {
    fn from(notification: DatabaseNotification) -> Self {
        Self { name: notification.name, body: notification.body, read: notification.read_at.is_some() }
    }
}

pub(crate) async fn index(ctx: AppCtx, Path(user): Path<String>, query: CursorQuery) -> Result<Collection<NotificationView>, AppErr> {
    let page = ctx.notifications(&Recipient::user_of(&guard(), &user)).page(&query).await?;
    Ok(page.map(NotificationView::from))
}

pub(crate) async fn unread(ctx: AppCtx, Path(user): Path<String>) -> Result<Json<Value>, AppErr> {
    let unread = ctx.notifications(&Recipient::user_of(&guard(), &user)).unread_count().await?;
    Ok(Json(json!({ "unread": unread })))
}

pub(crate) async fn read_all(ctx: AppCtx, Path(user): Path<String>) -> Result<Json<Value>, AppErr> {
    let marked = ctx.notifications(&Recipient::user_of(&guard(), &user)).mark_all_read().await?;
    Ok(Json(json!({ "marked": marked })))
}

#[derive(Deserialize)]
struct Join {
    user: String,
}

/// 第一帧自报 `user` 并绑定，之后这条连接只接收推送。
pub(crate) async fn socket(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    socket.bind(Uid::of(&guard(), &join.user))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}
```

`src/main.rs`：

```rust
mod inbox;

use kxed::plugins::notify::{NotifyPlugin, NotifyStore};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{async_trait, MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("billing.migrations")))
        .plugin(NotifyPlugin::new())
        .routes(|router| {
            router
                .route("/users/{user}/invoices/{invoice}/pay", post(inbox::pay))
                .route("/users/{user}/notifications", get(inbox::index))
                .route("/users/{user}/notifications/unread", get(inbox::unread))
                .route("/users/{user}/notifications/read", post(inbox::read_all));
        })
        .ws("/ws", inbox::socket)
        .run()
        .await
}
```

`NotifyStore::migrations()` 排在 `Migrator` 最前面，业务表的迁移接在它后面。工作目录里的 `billing.sqlite` 及其 `-wal`、`-shm` 文件加进 `.gitignore`。

## 验证

从一个新的 `billing.sqlite` 开始。给 alice 付两张发票，读她的站内信和未读数，全部标为已读后再读一次：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/users/alice/invoices/7/pay
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/users/alice/invoices/8/pay
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications; echo
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications/unread; echo
curl --fail --silent -X POST http://127.0.0.1:8080/users/alice/notifications/read; echo
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications/unread; echo
curl --fail --silent http://127.0.0.1:8080/users/bob/notifications/unread; echo
```

预期输出，新的通知在前，bob 看不到 alice 的通知：

```text output
201
201
{"data":[{"name":"invoice_paid","body":{"invoice":8},"read":false},{"name":"invoice_paid","body":{"invoice":7},"read":false}],"meta":{"limit":15,"next_cursor":null,"has_more":false},"links":{"first":"/users/alice/notifications","last":null,"prev":null,"next":null}}
{"unread":2}
{"marked":2}
{"unread":0}
{"unread":0}
```

## 对照 Laravel

| Laravel | kxed |
|---|---|
| `php artisan make:notification InvoicePaid` | 实现 `Notification` 的类型，`NAME` 是稳定名字 |
| `via()` 返回 `['database', 'broadcast']` | `via` 返回 `Channels::new().database().push()` |
| `toArray()`、`toBroadcast()` | `to_database`，在线推送正文不同时覆写 `to_push` |
| `$user->notify(new InvoicePaid($invoice))` | `ctx.notify(&Recipient::user(&identity), InvoicePaid { .. }).await?`，只有账户 id 时用 `Recipient::user_of(&guard, id)` |
| `afterCommit()` | `.within(&transaction)`：随业务事务提交或回滚 |
| `$user->unreadNotifications`、`markAsRead()` | `ctx.notifications(&to).unread().page(&query)`、`mark_read(id)`、`mark_all_read()` |
| `php artisan notifications:table` | `NotifyStore::migrations()` 并进应用的 `Migrator` |
| `php artisan queue:failed`、`queue:retry`、`queue:prune-failed` | `cargo run -- notify dead list`、`notify dead retry`、`notify dead purge`，到期死信按 `notify.dead_letter_retention` 自动删除 |

## 通道与事务

`via` 决定一条通知走哪些通道。`database()` 是站内信：它与 `pay` 里的业务写入在同一个事务里落库，事务回滚时既没有站内信也不会推送。`push()` 是在线推送：通知先写进 outbox，提交后由后台 relay 推给收件人此刻在线的全部连接，离线不补发。需要用户一定看到的通知两个通道都选。

不带 `.within` 时 `ctx.notify(..).await?` 自己开事务并提交。`Recipient::of("team", id)` 表示用户之外的收件人，它只能收站内信，选 `push` 时返回 400。

## 读站内信

`ctx.notifications(&to)` 的每个操作都带收件人条件，alice 的句柄读不到、也改不了 bob 的通知。`page` 按新的在前分页，参数是 `CursorQuery`（`?after=<游标>&limit=20`），返回 `{data, meta, links}`；`mark_read(id)` 与 `delete(id)` 对不属于这个收件人的 id 返回 `false`。

本篇为了演示把用户写在路径里，任何人都能读别人的站内信。真实应用只从认证身份取收件人：`Recipient::user(&ctx.require_identity().await?)`，WebSocket 写 `socket.bind(socket.require_identity().await?.uid())?`，写法见 [认证](13-auth.md)。收件人与连接都按 `<guard>:<subject>` 区分，两个 guard 的同名 subject 互相收不到。

## 客户端

用 `websocat ws://127.0.0.1:8080/ws` 连上，发送第一帧 `{"user":"alice"}`，再用 curl 给 alice 付一张发票，连接收到：

```json
{"kind":"kxed.notification","body":{"id":"0199c2f0a1b27c3e9d4f5a6b7c8d9e0f","name":"invoice_paid","body":{"invoice":9}}}
```

`body.id` 与站内信的 id 相同：同一条通知在重试时可能推送两次，客户端按它去重。`socket` 与 [WebSocket](03-websocket.md) 一样让客户端自报 uid，真实应用改用 `socket.require_identity()`。

## 运维与多进程

`cargo run -- notify status` 列出各通道的积压与死信数。推送确定没送达（连接发送队列满、目标进程不可用）时退避重试，超过 `notify.max_attempts` 进死信；`notify dead list` 列出死信，`notify dead retry` 放回重投，`notify dead purge` 删除，死信缺省保留 7 天后由 relay 删除，配置键见 [Notify README](../../plugins/notify/README.md#配置)。

多进程部署时三张表在共享库里，每个服务进程各跑一个 relay，靠 outbox 的租约分工：进程崩溃或冻结超过 `notify.lease_duration` 后，它领走的行由其他进程接手。推送按 uid 经框架路由到持有连接的进程，见 [Notify README 的 N>1](../../plugins/notify/README.md#n1)。

## 参考

- [Notify plugin](../../plugins/notify/README.md)：投递结局、配置、命令、指标与错误码
- [关系数据库](16-database.md)：迁移、事务与分页
- [WebSocket](03-websocket.md)：连接绑定 uid 与 `push`
