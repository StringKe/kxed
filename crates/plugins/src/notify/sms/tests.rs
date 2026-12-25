use super::{SmsChannel, SmsError, SmsMessage, SmsOutcome, SmsProvider, SmsReceipt, SmsSendFuture};
use crate::notify::channel::ChannelRegistry;
use crate::notify::relay::NotifyRelay;
use crate::notify::store::schema::create_statements;
use crate::notify::store::sql::now_ms;
use crate::notify::store::{NotifyStore, NotifyTables, OUTBOX_TABLE};
use crate::notify::{Channels, Notification, NotifyConfig, Recipient};
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement,
};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{AppCtx, CallFailure, FailureClass, GuardName, Uid};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Default)]
struct FakeSmsProvider {
    replies: Mutex<VecDeque<Result<SmsOutcome, SmsError>>>,
    sent: Mutex<Vec<SmsMessage>>,
}

impl FakeSmsProvider {
    fn push(&self, reply: Result<SmsOutcome, SmsError>) {
        self.replies.lock().unwrap().push_back(reply);
    }

    fn recorded(&self) -> Vec<SmsMessage> {
        self.sent.lock().unwrap().clone()
    }
}

impl SmsProvider for FakeSmsProvider {
    fn name(&self) -> &str {
        "fake-sms"
    }

    fn send<'a>(&'a self, _ctx: &'a AppCtx, message: &'a SmsMessage) -> SmsSendFuture<'a> {
        self.sent.lock().unwrap().push(message.clone());
        let reply = self.replies.lock().unwrap().pop_front().unwrap_or_else(|| {
            Ok(SmsOutcome::accepted(SmsReceipt::new(
                "fake-sms",
                "msg-default",
            )))
        });
        Box::pin(std::future::ready(reply))
    }
}

struct SmsNotice {
    message: SmsMessage,
}

impl Notification for SmsNotice {
    const NAME: &'static str = "sms_notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("sms")
    }

    fn to_database(&self) -> Value {
        json!({})
    }

    fn to_channel(&self, _channel: &str) -> Value {
        self.message.to_value()
    }
}

async fn setup_relay(
    channel: SmsChannel<Arc<FakeSmsProvider>>,
) -> (Arc<DatabaseConnection>, Arc<NotifyStore>, NotifyRelay) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    for sql in create_statements(SqlDialect::Sqlite, &NotifyTables::default()) {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let mut registry = ChannelRegistry::default();
    registry.register("sms".to_owned(), channel);
    let store = Arc::new(NotifyStore::new(db.clone()).with_channels(Arc::new(registry)));
    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(NotifyConfig::default()),
    );
    (db, store, relay)
}

fn recipient() -> Recipient {
    Recipient::user_of(GuardName::new("user").unwrap(), "42")
}

#[tokio::test]
async fn sync_otp_send_validates_payload_applies_default_sender_and_returns_tri_state() {
    let provider = Arc::new(FakeSmsProvider::default());
    provider.push(Ok(SmsOutcome::accepted(
        SmsReceipt::new("itnio", "sms-101")
            .with_segments(1)
            .with_status("queued"),
    )));
    provider.push(Ok(SmsOutcome::uncertain("socket closed after write")));

    let channel = SmsChannel::new(provider.clone()).with_default_sender("7PLAY");
    let ctx = AppCtx::new(AppState::default());

    let bad = channel
        .send(&ctx, SmsMessage::new("   ", "Your code is 123456"))
        .await
        .unwrap_err();
    assert!(matches!(bad, SmsError::InvalidRequest(_)));
    assert_eq!(bad.class(), FailureClass::Settled);

    let no_content = channel
        .send(&ctx, SmsMessage::new("+971500000001", "   "))
        .await
        .unwrap_err();
    assert!(matches!(no_content, SmsError::InvalidRequest(_)));

    let accepted = channel
        .send(&ctx, SmsMessage::new("+971500000001", "OTP: 882910"))
        .await
        .unwrap();
    assert!(matches!(
        accepted,
        SmsOutcome::Accepted(ref r) if r.message_id == "sms-101" && r.segments == Some(1)
    ));

    let uncertain = channel
        .send(
            &ctx,
            SmsMessage::template("+971500000001", "otp_v1").template_param("code", "112233"),
        )
        .await
        .unwrap();
    assert!(matches!(uncertain, SmsOutcome::Uncertain { .. }));

    let recorded = provider.recorded();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].sender.as_deref(), Some("7PLAY"));
    assert_eq!(recorded[1].template_id.as_deref(), Some("otp_v1"));
}

#[tokio::test]
async fn sms_channel_uncertain_never_retries_and_moves_directly_to_dead_letter() {
    let provider = Arc::new(FakeSmsProvider::default());
    provider.push(Ok(SmsOutcome::uncertain("gateway timed out after submit")));
    provider.push(Err(SmsError::Uncertain {
        reason: "read timeout".to_owned(),
    }));

    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = observed.clone();
    let channel = SmsChannel::new(provider.clone())
        .with_default_sender("7PLAY")
        .on_uncertain(move |_ctx, msg, reason, delivery| {
            let sink = sink.clone();
            async move {
                sink.lock()
                    .unwrap()
                    .push((msg.to, reason, delivery.map(|d| d.notification_id)));
            }
        });
    let (db, store, relay) = setup_relay(channel).await;

    for phone in ["+971501111111", "+971502222222"] {
        store
            .notify(
                &recipient(),
                SmsNotice {
                    message: SmsMessage::new(phone, "Verify code 665544"),
                },
            )
            .await
            .unwrap();
    }

    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(
        (
            report.claimed,
            report.delivered,
            report.retried,
            report.dead_lettered
        ),
        (2, 0, 0, 2)
    );
    // 再次执行 relay 不会重发任何短信。
    let second = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(second.claimed, 0);
    assert_eq!(provider.recorded().len(), 2);
    assert!(
        provider.recorded()[0]
            .idempotency_key
            .as_deref()
            .is_some_and(|k| k.starts_with("notify-"))
    );

    let remaining = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT id FROM {OUTBOX_TABLE}"),
        ))
        .await
        .unwrap();
    assert!(remaining.is_empty());

    let dead = store.dead_letters(Some("sms"), None, 10).await.unwrap();
    assert_eq!(dead.len(), 2);
    assert!(dead[0].reason.starts_with("notify_sms_timeout:"));
    assert_eq!(observed.lock().unwrap().len(), 1);
    assert_eq!(observed.lock().unwrap()[0].0, "+971501111111");
}

#[tokio::test]
async fn sms_channel_distinguishes_permanent_retryable_and_retry_after_rejections() {
    let provider = Arc::new(FakeSmsProvider::default());
    provider.push(Ok(
        SmsOutcome::rejected_permanent("invalid destination").with_provider_code("ERR_NUM")
    ));
    provider.push(Ok(
        SmsOutcome::rejected_retryable("upstream busy").with_provider_code("ERR_BUSY")
    ));
    provider.push(Ok(SmsOutcome::rejected_retry_after(
        Duration::from_secs(90),
        "rate limit",
    )
    .with_provider_code("429")));
    provider.push(Ok(SmsOutcome::accepted(SmsReceipt::new(
        "fake-sms", "ok-1",
    ))));

    let (db, store, relay) = setup_relay(SmsChannel::new(provider.clone())).await;
    for idx in 1..=3 {
        let to = Recipient::user_of(GuardName::new("user").unwrap(), &idx.to_string());
        store
            .notify(
                &to,
                SmsNotice {
                    message: SmsMessage::new(format!("+97150000000{idx}"), "hello"),
                },
            )
            .await
            .unwrap();
    }

    let before = now_ms();
    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(
        (
            report.claimed,
            report.delivered,
            report.retried,
            report.dead_lettered
        ),
        (3, 0, 2, 1)
    );

    let dead = store.dead_letters(Some("sms"), None, 10).await.unwrap();
    assert_eq!(dead.len(), 1);
    assert!(dead[0].reason.contains("ERR_NUM"));

    let rows = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT lease_until, last_error FROM {OUTBOX_TABLE} ORDER BY id"),
        ))
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    let wait_retry_after = rows[1].try_get_by_index::<i64>(0).unwrap() - before;
    assert!(
        (89_000..=95_000).contains(&wait_retry_after),
        "expected ~90s Retry-After, got {wait_retry_after}ms"
    );
    assert!(
        rows[0]
            .try_get_by_index::<String>(1)
            .unwrap()
            .contains("ERR_BUSY")
    );
}
