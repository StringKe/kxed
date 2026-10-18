# Notifications: inbox and online push

This page adds a notification to invoice payment: the payee gets an inbox entry and, while online, an immediate prompt on the page.

## Write the code

Create `Cargo.toml` with the SQLite driver, the migration framework and the notify features:

```toml
[package]
name = "guide-notifications"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "notify"] }
```

Create `config/database.toml`; `SeaOrmPlugin` connects to the business database at its `url`, and the three notification tables live in the same database:

```toml
url = "sqlite://billing.sqlite?mode=rwc"
```

Create `src/inbox.rs` with four parts: the notification type, payment, the inbox and the WebSocket:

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

`src/main.rs`:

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

`NotifyStore::migrations()` comes first in `Migrator`, and the business table migrations follow it. Add `billing.sqlite` in the working directory and its `-wal` and `-shm` files to `.gitignore`.

## Verification

Start from a fresh `billing.sqlite`. Pay two invoices for alice, read her inbox and unread count, mark everything read and read again:

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/users/alice/invoices/7/pay
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/users/alice/invoices/8/pay
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications; echo
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications/unread; echo
curl --fail --silent -X POST http://127.0.0.1:8080/users/alice/notifications/read; echo
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications/unread; echo
curl --fail --silent http://127.0.0.1:8080/users/bob/notifications/unread; echo
```

Expected output, newest notification first; bob does not see alice's notifications:

```text output
201
201
{"data":[{"name":"invoice_paid","body":{"invoice":8},"read":false},{"name":"invoice_paid","body":{"invoice":7},"read":false}],"meta":{"limit":15,"next_cursor":null,"has_more":false},"links":{"first":"/users/alice/notifications","last":null,"prev":null,"next":null}}
{"unread":2}
{"marked":2}
{"unread":0}
{"unread":0}
```

## Coming from Laravel

| Laravel | kxed |
|---|---|
| `php artisan make:notification InvoicePaid` | A type implementing `Notification`; `NAME` is the stable name |
| `via()` returning `['database', 'broadcast']` | `via` returning `Channels::new().database().push()` |
| `toArray()`, `toBroadcast()` | `to_database`; override `to_push` when the online push body differs |
| `$user->notify(new InvoicePaid($invoice))` | `ctx.notify(&Recipient::user(&identity), InvoicePaid { .. }).await?`; with only an account id, `Recipient::user_of(&guard, id)` |
| `afterCommit()` | `.within(&transaction)`: commits or rolls back with the business transaction |
| `$user->unreadNotifications`, `markAsRead()` | `ctx.notifications(&to).unread().page(&query)`, `mark_read(id)`, `mark_all_read()` |
| `php artisan notifications:table` | `NotifyStore::migrations()` joined into the application `Migrator` |
| `php artisan queue:failed`, `queue:retry`, `queue:prune-failed` | `cargo run -- notify dead list`, `notify dead retry`, `notify dead purge`; dead letters older than `notify.dead_letter_retention` are deleted automatically |

## Channels and transactions

`via` decides which channels a notification takes. `database()` is the inbox: it is written in the same transaction as the business write in `pay`, so a rollback leaves neither an inbox entry nor a push. `push()` is online push: the notification goes into an outbox first, and after commit a background relay pushes it to every connection the recipient has at that moment; offline recipients get no replay. Pick both channels for notifications the user must see.

Without `.within`, `ctx.notify(..).await?` opens and commits its own transaction. `Recipient::of("team", id)` names a recipient other than a user; it can only receive inbox entries, and choosing `push` returns 400.

## Read the inbox

Every operation on `ctx.notifications(&to)` carries the recipient condition, so alice's handle can neither read nor change bob's notifications. `page` pages newest first; its argument is `CursorQuery` (`?after=<cursor>&limit=20`) and it returns `{data, meta, links}`. `mark_read(id)` and `delete(id)` return `false` for ids that do not belong to the recipient.

For the demo this page puts the user in the path, so anyone can read anyone's inbox. A real application takes the recipient only from the authenticated identity: `Recipient::user(&ctx.require_identity().await?)`, and the WebSocket writes `socket.bind(socket.require_identity().await?.uid())?`; see [authentication](13-auth.md). Recipients and connections are both keyed by `<guard>:<subject>`, so the same subject under two guards never receives the other's notifications.

## The client

Connect with `websocat ws://127.0.0.1:8080/ws`, send the first frame `{"user":"alice"}`, then pay an invoice for alice with curl. The connection receives:

```json
{"kind":"kxed.notification","body":{"id":"0199c2f0a1b27c3e9d4f5a6b7c8d9e0f","name":"invoice_paid","body":{"invoice":9}}}
```

`body.id` equals the inbox entry id: a notification may be pushed twice on retry, and the client deduplicates by it. Like [WebSocket](03-websocket.md), `socket` lets the client claim its uid; a real application uses `socket.require_identity()`.

## Operations and multiple processes

`cargo run -- notify status` lists the backlog and dead letters per channel. When a push is known not to have arrived (the connection send queue is full or the target process is unavailable) it retries with backoff and moves to the dead letters after `notify.max_attempts`; `notify dead list` lists them and `notify dead retry` puts them back for delivery, `notify dead purge` deletes them, and dead letters are kept for 7 days by default before the relay deletes them. Configuration keys are in the [Notify README](../../../plugins/notify/README.md#配置).

In a multi-process deployment the three tables live in the shared database and every serving process runs one relay; they split the work by outbox leases, and when a process crashes or freezes longer than `notify.lease_duration`, the rows it claimed are taken over by another process. Pushes are routed by uid to the process holding the connection; see [N>1 in the Notify README](../../../plugins/notify/README.md#n1).

## Reference

- [Notify plugin](../../../plugins/notify/README.md): delivery outcomes, configuration, commands, metrics and error codes
- [Relational database](16-database.md): migrations, transactions and pagination
- [WebSocket](03-websocket.md): binding a uid to a connection and `push`
