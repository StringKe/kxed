//! facade 的 `notify` feature 端到端：站内信落库后，relay 经 facade 注入的推送面把通知送到
//! 收件人在线的 WebSocket，帧的 `body.id` 与站内信 id 相同。
use futures_util::StreamExt;
use kxed::net::Uid;
use kxed::plugins::notify::{Channels, Notification, NotifyPlugin, NotifyStore, Recipient};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{async_trait, MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use serde_json::{json, Value};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const USER: &str = "notify-user-42";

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

async fn websocket(mut socket: Ws) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(USER.as_bytes())))?;
    socket.send(Bound {})?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn next_json(socket: &mut WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>) -> Value {
    let message = tokio::time::timeout(kxed::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket message timeout")
        .expect("WebSocket stream ended")
        .expect("WebSocket read");
    serde_json::from_str(message.to_text().unwrap()).expect("frame JSON")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sent_notification_lands_in_the_inbox_and_reaches_the_online_socket() {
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
            router.ws("/socket", websocket);
        })
        .start()
        .await
        .expect("start");

    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    assert_eq!(next_json(&mut socket).await["kind"], "notify_test.Bound");

    let to = Recipient::user(USER);
    let sent = running
        .notify(&to, InvoicePaid { invoice: 7 })
        .await
        .expect("notify");
    assert_eq!(
        next_json(&mut socket).await,
        json!({
            "kind": "kxed.notification",
            "body": { "id": sent.id, "name": "invoice_paid", "body": { "invoice": 7 } },
        })
    );
    assert_eq!(running.notifications(&to).unread_count().await.unwrap(), 1);
    assert!(running
        .notifications(&to)
        .mark_read(&sent.id)
        .await
        .unwrap());
    assert_eq!(running.notifications(&to).unread_count().await.unwrap(), 0);

    socket.close(None).await.expect("WebSocket close");
    running.shutdown().await.expect("shutdown");
}
