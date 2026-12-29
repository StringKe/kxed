# 通知

模拟两笔发票付款，给同一收件人写两封站内信。先在离线时检查未读数和收件人隔离，再连接 WebSocket 观察下一笔通知。

## 创建收件箱和付款接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-notifications"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["seaorm-sqlite", "seaorm-migration", "task-sqlite", "notify"] }
```

通知表与业务表共用一个库。把生成的 `billing.sqlite*` 文件加入 `.gitignore`。

新建 `config/database.toml`。

```toml
url = "sqlite://billing.sqlite?mode=rwc"
```

`InvoicePaid::via` 同时选择站内信和在线推送。`within(&transaction)` 把站内信和待投递记录写进同一事务，提交后由后台尝试推送。付款接口返回 201 时，收件人可能还没有看到实时消息。

示例只写通知，注释标出了实际更新发票的位置。业务接入时应在同一事务内检查付款状态，只在发票从未付变为已付时发送一次。直接重复调用示例的付款接口会生成新的通知。

新建 `src/inbox.rs`。

```rust
use kxed::net::{Uid, Ws};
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

/// 自定义协议：第一帧自报 `user` 并绑定，之后这条连接只接收推送。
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

新建 `src/main.rs`，注册 `NotifyPlugin`。这里显式列出 `NotifyStore::migrations()`，便于和业务表一起管理。使用 SeaORM 自动聚合迁移时，默认 SQL 通知插件也会声明这些表，框架按迁移名去重。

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

路径中的 `user` 和 WebSocket 首帧中的 `user` 都由客户端自报，只适合本地演示。上线时从已认证身份取得 `Uid` 来查询收件箱、标记已读和绑定连接。付款通知应按已核实的发票归属确定收件人。

## 验证

在空的示例数据库上运行 `cargo run`。先不连接 WebSocket，另开终端给 `alice` 提交 7 号和 8 号发票，再查询收件箱、标记已读并检查 `bob` 的未读数。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/users/alice/invoices/7/pay
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/users/alice/invoices/8/pay
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications; echo
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications/unread; echo
curl --fail --silent -X POST http://127.0.0.1:8080/users/alice/notifications/read; echo
curl --fail --silent http://127.0.0.1:8080/users/alice/notifications/unread; echo
curl --fail --silent http://127.0.0.1:8080/users/bob/notifications/unread; echo
```

列表按新到旧显示 8 号和 7 号。两条最初都未读，批量标记应修改两条，随后 `alice` 和 `bob` 的未读数都为 0。

```text output
201
201
{"data":[{"name":"invoice_paid","body":{"invoice":8},"read":false},{"name":"invoice_paid","body":{"invoice":7},"read":false}],"meta":{"limit":15,"next_cursor":null,"has_more":false},"links":{"first":"/users/alice/notifications","last":null,"prev":null,"next":null}}
{"unread":2}
{"marked":2}
{"unread":0}
{"unread":0}
```

再请求一次 `POST /users/alice/notifications/read`，应返回 `{"marked":0}`。重新读取列表时两条记录仍在，`read` 都变为 `true`。若重复运行整组命令，旧记录会保留，重新核对首轮输出时请另用一个空的测试库。

现在用 `websocat ws://127.0.0.1:8080/ws` 连接，首帧发送 `{"user":"alice"}`。绑定完成后，把第一条付款命令的发票号改为 9 再执行。连接应收到类似下面的通知，`body.id` 每次新建时都会变化。

```json
{"kind":"kxed.notification","body":{"id":"0123456789012345678","name":"invoice_paid","body":{"invoice":9}}}
```

离线期间的推送不会在重连后补发。客户端重连时重新读取收件箱，用 `body.id` 合并实时消息和站内信。示例的 `NotificationView` 为了固定输出省略了站内信 ID，实际列表接口需要把该字段一并返回。

## 自动化测试

测试使用独立的内存 SQLite。先从 HTTP 接口读取 `carol` 的未读数，再通过 `app.notifications(&uid)` 直接查询，确认两条路径都读到同一位收件人的一封信。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["testing"] }
```

新建 `src/tests.rs`。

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

运行 `cargo test` 前，`src/main.rs` 的完整内容是：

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

## 应用通道

实现 `NotifyChannel` 增加邮件或短信。投递不保留原始请求上下文，收件地址和正文要随任务保存。见[邮件通道实现](../../examples/mailer/src/notice.rs)。

## 检查外部投递结果

外部厂商的回执需要单独核对。调用网关时可用 `ChannelDelivery::outbox_id` 作为幂等键，另存厂商返回的投递标识。通道返回 `Uncertain` 时，消息进入死信。先用投递标识查厂商回执，确认没有发送后再补发。

需要延迟、批量发送或按区域选择短信服务时，见[通知通道](../../crates/plugins/docs/NOTIFY.md)和[待发消息](../../crates/plugins/docs/OUTBOX.md)。将用户权限检查放到实际发送前，尤其是延迟投递的敏感内容。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 发送通知时报错找不到 `kxed_notifications` 表 | 迁移未执行或连接了另一个库 | 核对实际的 `database.url` 和迁移记录。关闭插件自动聚合时，把 `NotifyStore::migrations()` 合入应用迁移再执行 |
| 站内信已落库，但在线 WebSocket 没收到实时帧 | 原生 `Ws` 连接建立后未调用 `socket.bind(uid)`，或两边的 `Uid` guard 名不一致 | 握手后调 `socket.bind(account)?`，确保与 `ctx.notify` 传入完全相同的 `Uid` |
| 给团队实体发通知返回 `400` | `Recipient::entity("team", id)` 非个人连接实体不支持实时 `push()` | 在 `via` 中根据 `_to` 判断，实体收件人只返回 `Channels::new().database()` |

继续阅读 [Notify plugin](../../crates/plugins/docs/NOTIFY.md)、[关系数据库](05-database.md)、[WebSocket](24-websocket.md)、[mailer 示例](../../examples/mailer/README.md)。
