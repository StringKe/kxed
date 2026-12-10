use crate::http_client::{HttpClient, HttpFake};
use crate::notify::channel::ChannelRegistry;
use crate::notify::fcm::{FcmChannel, FcmConfig, FcmMessage};
use crate::notify::relay::NotifyRelay;
use crate::notify::store::schema::create_statements;
use crate::notify::store::NotifyStore;
use crate::notify::{Channels, Notification, NotifyConfig, Recipient};
use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};
use crate::seaorm::SqlDialect;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{GuardName, Uid};
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) const TEST_RSA_PEM: &str = include_str!("../../../auth/tests/keys/rsa-test-private.pem");
pub(super) const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
pub(super) const SEND_URL: &str = "https://fcm.googleapis.com/v1/projects/demo-proj/messages:send";

struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

pub(super) struct FcmNotice {
    pub(super) message: FcmMessage,
}

impl Notification for FcmNotice {
    const NAME: &'static str = "fcm_notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("fcm")
    }

    fn to_database(&self) -> Value {
        json!({})
    }

    fn to_channel(&self, _channel: &str) -> Value {
        self.message.to_value()
    }
}

pub(super) fn fcm_config() -> FcmConfig {
    FcmConfig::new(
        "demo-proj",
        "sender@demo-proj.iam.gserviceaccount.com",
        TEST_RSA_PEM,
    )
}

pub(super) fn recipient(subject: &str) -> Recipient {
    Recipient::user_of(GuardName::new("user").unwrap(), subject)
}

pub(super) async fn setup_relay(
    channel: FcmChannel,
    fake: &HttpFake,
) -> (
    Arc<DatabaseConnection>,
    Arc<NotifyStore>,
    NotifyRelay,
    AppState,
) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    for sql in create_statements(
        SqlDialect::Sqlite,
        &crate::notify::store::NotifyTables::default(),
    ) {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let mut registry = ChannelRegistry::default();
    registry.register("fcm".to_owned(), channel);
    let store = Arc::new(NotifyStore::new(db.clone()).with_channels(Arc::new(registry)));
    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(NotifyConfig::default()),
    );
    let state = AppState::default();
    state.insert("test", HttpClient::fake(fake)).unwrap();
    (db, store, relay, state)
}
