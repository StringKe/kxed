# Notifications: inbox and online push

This page adds a notification to invoice payment: the payee gets an inbox entry and, while online, an immediate prompt on the page.

## Write the code

Create `Cargo.toml` with three features: the SQLite driver, the migration framework and notify:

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
use kxed::net::Uid;
use kxed::plugins::notify::{Channels, DatabaseNotification, Notification, Recipient};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

/// 本篇不接认证，用户 id 写在路径里，账户都归在应用自己起名的 guard `user` 下；同一个 uid 既是站内信的收件人，也是连接绑定的 uid。
fn account(user: &str) -> Uid {
    Uid::of("user", user)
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
    ctx.notify(account(&user), InvoicePaid { invoice }).within(&transaction).await?;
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
    let page = ctx.notifications(account(&user)).page(&query).await?;
    Ok(page.map(NotificationView::from))
}

pub(crate) async fn unread(ctx: AppCtx, Path(user): Path<String>) -> Result<Json<Value>, AppErr> {
    let unread = ctx.notifications(account(&user)).unread_count().await?;
    Ok(Json(json!({ "unread": unread })))
}

pub(crate) async fn read_all(ctx: AppCtx, Path(user): Path<String>) -> Result<Json<Value>, AppErr> {
    let marked = ctx.notifications(account(&user)).mark_all_read().await?;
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
    socket.bind(account(&join.user))?;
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

pub(crate) fn app() -> App {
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
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app().run().await
}
```

`NotifyStore::migrations()` comes first in `Migrator`, and the business table migrations follow it. Add `billing.sqlite` in the working directory and its `-wal` and `-shm` files to `.gitignore`.

This page has no authentication, so the guard of recipients and connections is a name the application picks itself, `user`, and `Uid::of` takes that string directly; a name that breaks the guard rules (such as `"User"`) makes `ctx.push` return 500 `push_invalid_guard` and notify return 400 instead of looking like an offline user. An application with [authentication](13-auth.md) does not write `account`: a handler takes the recipient as the signed-in identity's uid (`identity.uid()`), and a Task, Cron or command that only has an account id writes `Uid::of(&ctx.default_guard()?, id)`, which reads `auth.default_guard` (`user` by default); when the application changes its default guard, inbox entries and connection uids follow together.

The same uid value goes directly to `ctx.notify`, `ctx.push` and, for Livecell pages, `ctx.livecell()?.notify` (the several `notify` names are told apart in the [glossary](../../GLOSSARY.md#notify)); `Recipient::user_of(&guard, id)` takes its arguments in the same order as `Uid::of` and gives the same recipient. Recipients other than users (teams, stores) need no guard; write `Recipient::entity(kind, id)`, see [channels and transactions](#channels-and-transactions) below.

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

The curl calls above are a manual check; the next section automates it.

## Automated tests

`kxed::testing::TestApp` starts the whole `App` on a loopback ephemeral port; the test pays over HTTP, then reads the inbox both over HTTP and with `ctx.notifications(..)`. It lives in kxed's `testing` feature, enabled only for tests.

Append to the end of `Cargo.toml`:

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

Create `src/tests.rs`:

```rust
use kxed::net::Uid;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn paying_an_invoice_leaves_one_unread_notification() {
    // 业务库换成测试独享的内存库。
    let config = kxed::testing::ephemeral(ConfigLoader::new()).with_override("database.url", "sqlite::memory:").unwrap();
    let app = TestApp::start(crate::app().config(config)).await.unwrap();
    app.post("/users/carol/invoices/7/pay").await.assert_status(201);
    app.get("/users/carol/notifications/unread").await.assert_status(200).assert_json_path("/unread", 1);
    let carol = Uid::of("user", "carol");
    assert_eq!(app.notifications(&carol).unread_count().await.unwrap(), 1);
    app.shutdown().await.unwrap();
}
```

Mount the test module in `src/main.rs`; its full content at this point is:

```rust
mod inbox;
#[cfg(test)]
mod tests;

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

pub(crate) fn app() -> App {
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
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app().run().await
}
```

Then run `cargo test`. Online push goes through the relay, and with no connection in the test it settles as offline; to assert the frame a client receives, connect with `app.ws(path)` and receive, as shown in the [testing README](../../../crates/kxed/src/testing/README.md).

## Coming from Laravel

| Laravel | kxed |
|---|---|
| `php artisan make:notification InvoicePaid` | A type implementing `Notification`; `NAME` is the stable name |
| `via()` returning `['database', 'broadcast']` | `via` returning `Channels::new().database().push()` |
| `toArray()`, `toBroadcast()` | `to_database`; override `to_push` when the online push body differs |
| `toMail()`, custom channels | The framework ships no mail or SMS client: the application implements `NotifyChannel`, registers it with `NotifyPlugin::with_channel(name, ..)`, writes `Channels::custom(name)` in `via`, and returns the body from `to_channel(name)`; see [application channels](#application-channels) below |
| `$user->notify(new InvoicePaid($invoice))` | `ctx.notify(identity.uid(), InvoicePaid { .. }).await?`; with only an account id, `Uid::of(&ctx.default_guard()?, id)` |
| `Notification::fake()`, `assertSentTo` | Send as usual inside `TestApp`, then assert on the inbox with `app.notifications(&to)`; see [automated tests](#automated-tests) above |
| `afterCommit()` | `.within(&transaction)`: commits or rolls back with the business transaction |
| `$user->unreadNotifications`, `markAsRead()` | `ctx.notifications(&to).unread().page(&query)`, `mark_read(id)`, `mark_all_read()` |
| `php artisan notifications:table` | `NotifyStore::migrations()` joined into the application `Migrator` |
| `php artisan queue:failed`, `queue:retry`, `queue:prune-failed` | `cargo run -- notify dead list`, `notify dead retry`, `notify dead purge`; dead letters older than `notify.dead_letter_retention` are deleted automatically |

## Channels and transactions

`via` decides which channels a notification takes. `database()` is the inbox: it is written in the same transaction as the business write in `pay`, so a rollback leaves neither an inbox entry nor a push. `push()` is online push: the notification goes into an outbox first, and after commit a background relay pushes it to every connection the recipient has at that moment; offline recipients get no replay. Pick both channels for notifications the user must see.

Without `.within`, `ctx.notify(..).await?` opens and commits its own transaction. `Recipient::entity("team", id)` names a recipient other than a user; it can only receive inbox entries, and choosing `push` returns 400. User recipients come only from a uid that carries a guard (pass the `Uid` directly, or use `Recipient::user` or `user_of`); hand-writing the user kind as in `Recipient::entity("user", id)` and a bare uid without a guard both return 400 with code `notify_invalid_request`; the same bare uid passed to `ctx.livecell()?.notify` for Livecell pages ends the same way.

## Application channels

Channels such as mail, SMS and Slack are implemented by the application. The example below writes a shipping notification to the inbox and also sends an email:

<!-- not compiled: shows the shape only; Mailer, send_mail and the complete channel are in src/notice.rs of examples/mailer -->
```rust,ignore
struct MailChannel;

impl NotifyChannel for MailChannel {
    type Error = AppErr;

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        let mailer = ctx.require_state::<Mailer>()?;
        let to = delivery.body["to"].as_str().unwrap_or_default();
        let message_id = format!("<notify-{}@example.com>", delivery.outbox_id);
        send_mail(&mailer, &message_id, to, "Your order has shipped", String::new()).await
    }
}

impl Notification for OrderShipped {
    const NAME: &'static str = "order_shipped";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().custom("mail")
    }

    fn to_database(&self) -> Value {
        json!({ "order": self.order_id })
    }

    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "to": self.email, "order": self.order_id })
    }
}

App::new().plugin(NotifyPlugin::new().with_channel("mail", MailChannel))
```

Rows for the `mail` channel go into the same outbox as online push and are delivered by the same relay. The error `deliver` returns is classified by `CallFailure`: failures that can be resent, such as 503 and 502, retry with the `notify.*` backoff and move to the dead letters once attempts run out, while settled failures such as 4xx move to the dead letters at once; list them with `notify dead list --channel mail` and replay them with `notify dead retry`. Delivery is at least once, and `delivery.outbox_id` stays the same across retries and takeover by another process, so use it as the mail `Message-ID` or the SMS service's deduplication key. The recipient address goes into the `to_channel` body: the relay delivers at another moment, possibly in another process, when the requester's identity is gone.

When `via` picks a channel name that is not registered, `notify` returns 400 with code `notify_invalid_request`. To just POST the body to a webhook (Slack, a Feishu bot) you do not write a channel: turn on the `http-client` feature, register `HttpClientPlugin` and register `HttpChannel::post_json(url)`. Channel name rules, the outcome table and the retry rules of `HttpChannel` are in [application channels in the Notify README](../../../plugins/notify/README.md#应用通道).

## Read the inbox

Every operation on `ctx.notifications(&to)` carries the recipient condition, so alice's handle can neither read nor change bob's notifications. `page` pages newest first; its argument is `CursorQuery` (`?after=<cursor>&limit=20`) and it returns `{data, meta, links}`. `mark_read(id)` and `delete(id)` return `false` for ids that do not belong to the recipient.

For the demo this page puts the user in the path, so anyone can read anyone's inbox. A real application takes the recipient only from the authenticated identity: `ctx.require_identity().await?.uid()`, and the WebSocket writes `socket.bind(socket.require_identity().await?.uid())?`; see [authentication](13-auth.md). Recipients and connections are both keyed by `<guard>:<subject>`, so the same subject under two guards never receives the other's notifications.

## The client

Connect with `websocat ws://127.0.0.1:8080/ws`, send the first frame `{"user":"alice"}`, then pay an invoice for alice with curl. The connection receives:

```json
{"kind":"kxed.notification","body":{"id":"0199c2f0a1b27c3e9d4f5a6b7c8d9e0f","name":"invoice_paid","body":{"invoice":9}}}
```

`body.id` equals the inbox entry id: a notification may be pushed twice on retry, and the client deduplicates by it. Like [WebSocket](03-websocket.md), `socket` lets the client claim its uid; a real application uses `socket.require_identity()`.

## Operations and multiple processes

`cargo run -- notify status` lists the backlog and dead letters per channel. When a push is known not to have arrived (the connection send queue is full or the target process is unavailable) it retries with backoff and moves to the dead letters after `notify.max_attempts`; `notify dead list` lists them and `notify dead retry` puts them back for delivery, `notify dead purge` deletes them, and dead letters are kept for 7 days by default before the relay deletes them. Configuration keys are in the [Notify README](../../../plugins/notify/README.md#配置). When upgrading from a version whose connection uids did not carry a guard, `notify recipient update --guard <name>` rewrites the old user rows into `<guard>:<subject>`; see [connection-uid-guard in UPGRADING](../../UPGRADING.md#connection-uid-guard) for when to run it.

In a multi-process deployment the three tables live in the shared database and every serving process runs one relay; they split the work by outbox leases, and when a process crashes or freezes longer than `notify.lease_duration`, the rows it claimed are taken over by another process. Pushes are routed by uid to the process holding the connection; see [N>1 in the Notify README](../../../plugins/notify/README.md#n1).

## Reference

- [Notify plugin](../../../plugins/notify/README.md): delivery outcomes, configuration, commands, metrics and error codes
- [Relational database](16-database.md): migrations, transactions and pagination
- [WebSocket](03-websocket.md): binding a uid to a connection and `push`
- [mailer example](../../../examples/mailer/README.md): an application-built mail channel and its tests
