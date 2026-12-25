//! facade 的 `notify` feature 端到端：站内信落库后，relay 经 facade 注入的推送面把通知送到收件人在线的 WebSocket，帧的 `body.id` 与站内信 id 相同；另一个 guard 的同名 subject 收不到。
use futures_util::StreamExt;
use kxed::identity::GuardName;
use kxed::net::{Uid, Ws};
use kxed::plugins::notify::{Channels, Notification, NotifyPlugin, NotifyStore, Recipient};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin, async_trait};
use kxed::prelude::*;
use serde_json::{Value, json};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const SUBJECT: &str = "42";

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

struct InvoicePaid {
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

#[event(name = "notify_test.Bound")]
struct Bound {}

fn guard(name: &str) -> GuardName {
    GuardName::new(name).unwrap()
}

/// 模拟两个 guard 各自登记的连接：`/user` 绑 `user:42`，`/staff` 绑 `staff:42`。
async fn websocket(mut socket: Ws, name: &'static str) -> Result<(), AppErr> {
    socket.bind(Uid::of(guard(name), SUBJECT))?;
    socket.send(Bound {})?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_json(socket: &mut Socket) -> Value {
    let message = tokio::time::timeout(kxed::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket message timeout")
        .expect("WebSocket stream ended")
        .expect("WebSocket read");
    serde_json::from_str(message.to_text().unwrap()).expect("frame JSON")
}

async fn bound(running: &kxed::app::Running, path: &str) -> Socket {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}{path}", running.http))
        .await
        .expect("WebSocket connect");
    assert_eq!(next_json(&mut socket).await["kind"], "notify_test.Bound");
    socket
}

fn pushed(id: &str, invoice: u64) -> Value {
    json!({
        "kind": "kxed.notification",
        "body": { "id": id, "name": "invoice_paid", "body": { "invoice": invoice } },
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sent_notification_lands_in_the_inbox_and_reaches_only_that_guards_socket() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("app.db").display()
    );
    let running = App::new()
        .config(crate::transport_limits::transport_config(&[(
            "database.url",
            json!(url),
        )]))
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(NotifyPlugin::new())
        .routes(|router| {
            router.ws("/user", |socket: Ws| websocket(socket, "user"));
            router.ws("/staff", |socket: Ws| websocket(socket, "staff"));
        })
        .start()
        .await
        .expect("start");

    let mut user = bound(&running, "/user").await;
    let mut staff = bound(&running, "/staff").await;

    // 连接绑定的 uid 原样当作收件人；`Recipient::user_of` 与 `Uid::of` 同序，得到同一个收件人。
    let to = Uid::of(guard("user"), SUBJECT);
    let sent = running
        .notify(&to, InvoicePaid { invoice: 7 })
        .await
        .expect("notify");
    assert_eq!(next_json(&mut user).await, pushed(&sent.id, 7));
    let other = Recipient::user_of(guard("staff"), SUBJECT);
    let second = running
        .notify(&other, InvoicePaid { invoice: 8 })
        .await
        .expect("notify");
    assert_eq!(
        next_json(&mut staff).await,
        pushed(&second.id, 8),
        "staff:42 never receives the notification sent to user:42"
    );

    assert_eq!(running.notifications(&to).unread_count().await.unwrap(), 1);
    assert_eq!(
        running.notifications(&other).unread_count().await.unwrap(),
        1
    );
    assert!(
        running
            .notifications(&to)
            .mark_read(&sent.id)
            .await
            .unwrap()
    );
    assert_eq!(running.notifications(&to).unread_count().await.unwrap(), 0);

    user.close(None).await.expect("WebSocket close");
    staff.close(None).await.expect("WebSocket close");
    running.shutdown().await.expect("shutdown");
}
