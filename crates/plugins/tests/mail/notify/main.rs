//! `NotifyPlugin` + `SmtpChannel` + `MailFake` 端到端集成测试：事务同提交、临时失败退避重试、永久 5xx 死信与能力依赖。

mod support;

use kxed_core::AppCtx;
use kxed_core::testing::PluginHarness;
use kxed_plugins::mail::{MailError, MailFake, MailPlugin};
use kxed_plugins::notify::{
    AppCtxNotify, Channels, Notification, NotifyPlugin, NotifyRelay, NotifyStore, Recipient,
    SmtpChannel, SmtpChannelMessage,
};
use kxed_plugins::seaorm::AppCtxDatabase;
use kxed_plugins::seaorm::sea_orm::TransactionTrait;
use serde_json::{Value, json};
use support::{FakePush, manual_with, seaorm, sqlite, until_async, user};

struct OrderNotice {
    email: String,
    order_id: u64,
}

impl Notification for OrderNotice {
    const NAME: &'static str = "order_shipped";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().custom("email")
    }

    fn to_database(&self) -> Value {
        json!({ "order_id": self.order_id })
    }

    fn to_channel(&self, _channel: &str) -> Value {
        SmtpChannelMessage::new(&self.email, format!("Order #{} shipped", self.order_id))
            .cc("audit@example.com")
            .text(format!("Your order #{} is on the way.", self.order_id))
            .html(format!("<p>Order <b>#{}</b> shipped.</p>", self.order_id))
            .header("X-Order-Id", self.order_id.to_string())
            .to_value()
    }
}

struct BadPayloadNotice {
    body: Value,
}

impl Notification for BadPayloadNotice {
    const NAME: &'static str = "bad_mail";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("email")
    }

    fn to_database(&self) -> Value {
        json!({})
    }

    fn to_channel(&self, _channel: &str) -> Value {
        self.body.clone()
    }
}

fn smtp_harness(url: &str, fake: &MailFake) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("notify.poll_interval", "10ms")
        .config_override("notify.max_backoff", "20ms")
        .config_override("mail.smtp.from_address", "noreply@example.com")
        .state(FakePush::new().installed())
        .plugin(seaorm())
        .plugin(MailPlugin::fake(fake.clone()))
        .plugin(NotifyPlugin::new().with_channel("email", SmtpChannel::new()))
}

#[tokio::test]
async fn transactional_notify_delivers_email_only_after_commit() {
    let db = sqlite();
    let fake = MailFake::new();
    let mut running = manual_with(smtp_harness(&db.url, &fake)).await;
    let state = running.app_state();
    let ctx = AppCtx::new(state.clone());
    let relay = running.require_state::<NotifyRelay>().unwrap();

    let rolled_back = ctx.db().unwrap().begin().await.unwrap();
    ctx.notify(
        user("1"),
        OrderNotice {
            email: "rollback@example.com".to_owned(),
            order_id: 100,
        },
    )
    .within(&rolled_back)
    .await
    .unwrap();
    rolled_back.rollback().await.unwrap();
    let empty_round = relay.run_once(&state).await.unwrap();
    assert_eq!(empty_round.claimed, 0);
    fake.assert_nothing_sent();

    let committed = ctx.db().unwrap().begin().await.unwrap();
    ctx.notify(
        user("2"),
        OrderNotice {
            email: "alice@example.com".to_owned(),
            order_id: 200,
        },
    )
    .within(&committed)
    .await
    .unwrap();
    committed.commit().await.unwrap();

    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.delivered, report.dead_lettered),
        (1, 1, 0)
    );
    fake.assert_sent_count(1);
    fake.assert_sent_to("alice@example.com");
    fake.assert_sent_to("audit@example.com");
    let mail = &fake.sent()[0];
    assert_eq!(mail.subject(), "Order #200 shipped");
    assert_eq!(mail.header("x-order-id"), Some("200"));
    assert!(mail.message_id().unwrap().starts_with("<notify-"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn transient_smtp_errors_retry_with_stable_message_id_until_delivered() {
    let db = sqlite();
    let fake = MailFake::new();
    fake.fail_next(MailError::Transient {
        status: Some(421),
        reason: "busy".to_owned(),
    })
    .fail_next(MailError::Timeout {
        reason: "read timed out".to_owned(),
    });
    let mut running = manual_with(smtp_harness(&db.url, &fake)).await;
    let state = running.app_state();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();

    store
        .notify(
            &user("42"),
            OrderNotice {
                email: "retry@example.com".to_owned(),
                order_id: 301,
            },
        )
        .await
        .unwrap();

    let first = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (first.claimed, first.retried, first.dead_lettered),
        (1, 1, 0)
    );
    fake.assert_nothing_sent();

    until_async("second transient retry", async || {
        relay.run_once(&state).await.unwrap().retried == 1
    })
    .await;
    fake.assert_nothing_sent();

    until_async("final delivery after backoff", async || {
        relay.run_once(&state).await.unwrap().delivered == 1
    })
    .await;

    fake.assert_sent_count(1);
    fake.assert_sent_to("retry@example.com");
    let attempts = fake.attempts();
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[0].message_id(), attempts[1].message_id());
    assert_eq!(attempts[1].message_id(), attempts[2].message_id());
    assert!(
        store
            .dead_letters(Some("email"), None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn permanent_5xx_rejection_and_invalid_payload_go_straight_to_dead_letter() {
    let db = sqlite();
    let fake = MailFake::new();
    fake.fail_next(MailError::Rejected {
        status: Some(550),
        reason: "5.1.1 user unknown".to_owned(),
    });
    let mut running = manual_with(smtp_harness(&db.url, &fake)).await;
    let state = running.app_state();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();

    store
        .notify(
            &user("50"),
            OrderNotice {
                email: "missing@example.com".to_owned(),
                order_id: 500,
            },
        )
        .await
        .unwrap();
    store
        .notify(
            &user("51"),
            BadPayloadNotice {
                body: json!({
                    "to": "alice@example.com",
                    "subject": "Injected\r\nBcc: evil@attacker.test",
                    "text": "nope"
                }),
            },
        )
        .await
        .unwrap();

    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.retried, report.dead_lettered),
        (2, 0, 2)
    );
    fake.assert_nothing_sent();
    assert_eq!(fake.attempts().len(), 1);

    let letters = store.dead_letters(Some("email"), None, 10).await.unwrap();
    assert_eq!(letters.len(), 2);
    assert!(
        letters
            .iter()
            .any(|item| item.reason.starts_with("mail_rejected: ")),
        "{letters:#?}"
    );
    assert!(
        letters
            .iter()
            .any(|item| item.reason.starts_with("mail_invalid_request: ")),
        "{letters:#?}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn smtp_channel_requires_mail_plugin_during_boot() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .state(FakePush::new().installed())
        .plugin(seaorm())
        .plugin(NotifyPlugin::new().with_channel("email", SmtpChannel::new()));
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail when MailPlugin is not registered");
        }
        Err(error) => assert!(error.to_string().contains("MailCapability"), "{error}"),
    }
}
