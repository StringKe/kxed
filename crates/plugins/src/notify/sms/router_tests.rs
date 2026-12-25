use super::{
    SmsCapabilities, SmsChannel, SmsDeliveryReceipt, SmsDeliveryReport, SmsDeliveryStatus,
    SmsError, SmsMessage, SmsOutcome, SmsProvider, SmsReceipt, SmsReceiptResolver, SmsReportFuture,
    SmsReportOutcome, SmsRouter, SmsSendFuture,
};
use crate::notify::channel::ChannelRegistry;
use crate::notify::relay::NotifyRelay;
use crate::notify::store::schema::create_statements;
use crate::notify::store::{NotifyStore, NotifyTables};
use crate::notify::{Channels, Notification, NotifyConfig, Recipient};
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database};
use jiff::Timestamp;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{AppCtx, GuardName, Uid};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

struct StubProvider {
    name: String,
    replies: Mutex<VecDeque<Result<SmsOutcome, SmsError>>>,
    sent: Mutex<Vec<SmsMessage>>,
}

impl StubProvider {
    fn new(name: &str) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            replies: Mutex::new(VecDeque::new()),
            sent: Mutex::new(Vec::new()),
        })
    }

    fn push(&self, reply: Result<SmsOutcome, SmsError>) {
        self.replies.lock().unwrap().push_back(reply);
    }

    fn calls(&self) -> usize {
        self.sent.lock().unwrap().len()
    }
}

impl SmsProvider for StubProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn send<'a>(&'a self, _ctx: &'a AppCtx, message: &'a SmsMessage) -> SmsSendFuture<'a> {
        self.sent.lock().unwrap().push(message.clone());
        let reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(SmsOutcome::accepted(SmsReceipt::new(&self.name, "msg-ok"))));
        Box::pin(std::future::ready(reply))
    }
}

struct StubReceiptResolver {
    caps: SmsCapabilities,
    report: Option<SmsDeliveryReport>,
}

impl SmsReceiptResolver for StubReceiptResolver {
    fn capabilities(&self) -> SmsCapabilities {
        self.caps
    }

    fn query_report<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        provider_message_id: &'a str,
    ) -> SmsReportFuture<'a> {
        let out = match &self.report {
            Some(r) => Ok(r.clone()),
            None => Ok(SmsDeliveryReport::not_found(provider_message_id)),
        };
        Box::pin(std::future::ready(out))
    }

    fn parse_receipts(&self, raw_body: &str) -> Result<Vec<SmsDeliveryReceipt>, SmsError> {
        let parsed: Vec<SmsDeliveryReceipt> = serde_json::from_str(raw_body)
            .map_err(|e| SmsError::InvalidRequest(format!("invalid receipt json: {e}")))?;
        Ok(parsed)
    }
}

struct MinimalReceiptResolver;

impl SmsReceiptResolver for MinimalReceiptResolver {
    fn capabilities(&self) -> SmsCapabilities {
        SmsCapabilities::default()
    }
}

struct RoutedSmsNotice {
    message: SmsMessage,
}

impl Notification for RoutedSmsNotice {
    const NAME: &'static str = "routed_sms_notice";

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

fn ctx() -> AppCtx {
    AppCtx::new(AppState::default())
}

#[test]
fn route_resolution_follows_four_tier_priority_and_normalizes_keys() {
    let mut router = SmsRouter::new();
    router
        .set_route(" IN ", " OTP ", ["ch_in_otp_1", "ch_in_otp_2"])
        .set_region_default("in", ["ch_in_default"])
        .set_scene_default("OTP", ["ch_global_otp"])
        .set_default_route(["ch_fallback"]);

    assert_eq!(
        router.resolve_channels("in", "otp"),
        &["ch_in_otp_1", "ch_in_otp_2"]
    );
    assert_eq!(
        router.resolve_channels(" IN ", "marketing"),
        &["ch_in_default"]
    );
    assert_eq!(router.resolve_channels("us", " otp "), &["ch_global_otp"]);
    assert_eq!(router.resolve_channels("us", "notify"), &["ch_fallback"]);

    // 空路由条目回落到下一优先级，而非遮蔽后续兜底。
    router.set_route("in", "empty_override", Vec::<String>::new());
    assert_eq!(
        router.resolve_channels("in", "empty_override"),
        &["ch_in_default"]
    );
}

#[tokio::test]
async fn rejected_primary_fails_over_to_backup_with_complete_trace() {
    let primary = StubProvider::new("primary");
    primary.push(Ok(
        SmsOutcome::rejected_retryable("upstream busy").with_provider_code("503")
    ));
    let backup = StubProvider::new("backup");
    backup.push(Ok(SmsOutcome::accepted(SmsReceipt::new("backup", "bk-99"))));

    let mut router = SmsRouter::new()
        .with_provider("primary", primary.clone())
        .with_provider("backup", backup.clone());
    router.set_route("in", "otp", ["primary", "backup"]);

    let res = router
        .send_routed(
            &ctx(),
            "IN",
            "OTP",
            &SmsMessage::new("+919876543210", "123456"),
        )
        .await
        .unwrap();

    assert!(res.is_accepted());
    assert!(!res.is_rejected());
    assert!(!res.is_uncertain());
    assert_eq!(res.channel.as_deref(), Some("backup"));
    assert_eq!(res.attempts.len(), 2);
    assert_eq!(res.attempts[0].attempt_index, 1);
    assert_eq!(res.attempts[0].channel, "primary");
    assert!(matches!(
        res.attempts[0].outcome,
        SmsOutcome::Rejected { .. }
    ));
    assert_eq!(res.attempts[1].attempt_index, 2);
    assert_eq!(res.attempts[1].channel, "backup");
    assert!(matches!(
        res.attempts[1].outcome,
        SmsOutcome::Accepted(ref r) if r.message_id == "bk-99"
    ));
    assert_eq!(primary.calls(), 1);
    assert_eq!(backup.calls(), 1);
}

#[tokio::test]
async fn uncertain_primary_never_fails_over_to_backup() {
    let primary = StubProvider::new("primary");
    primary.push(Ok(SmsOutcome::uncertain("timeout after request sent")));
    let backup = StubProvider::new("backup");

    let mut router = SmsRouter::new()
        .with_provider("primary", primary.clone())
        .with_provider("backup", backup.clone());
    router.set_default_route(["primary", "backup"]);

    let res = router
        .send_routed(
            &ctx(),
            "",
            "",
            &SmsMessage::new("+971501234567", "OTP 7788"),
        )
        .await
        .unwrap();

    assert!(res.is_uncertain());
    assert_eq!(res.channel.as_deref(), Some("primary"));
    assert_eq!(res.attempts.len(), 1);
    assert_eq!(primary.calls(), 1);
    assert_eq!(backup.calls(), 0);

    // Provider 直接返回 Err(SmsError::Uncertain) 时同样立刻止损。
    primary.push(Err(SmsError::Uncertain {
        reason: "read timeout".to_owned(),
    }));
    let err = router
        .send_routed(
            &ctx(),
            "",
            "",
            &SmsMessage::new("+971501234567", "OTP 9900"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, SmsError::Uncertain { .. }));
    assert_eq!(backup.calls(), 0);
}

#[tokio::test]
async fn all_rejected_returns_last_rejection_and_full_attempts() {
    let ch1 = StubProvider::new("ch1");
    ch1.push(Ok(SmsOutcome::rejected_permanent("blocked_1")));
    let ch2 = StubProvider::new("ch2");
    ch2.push(Ok(
        SmsOutcome::rejected_permanent("blocked_2").with_provider_code("E2")
    ));

    let mut router = SmsRouter::new()
        .with_provider("ch1", ch1)
        .with_provider("ch2", ch2);
    router.set_default_route(["ch1", "ch2"]);

    let res = router
        .send_routed(
            &ctx(),
            "ae",
            "notify",
            &SmsMessage::new("+971500000000", "hi"),
        )
        .await
        .unwrap();

    assert!(res.is_rejected());
    assert_eq!(res.channel.as_deref(), Some("ch2"));
    assert_eq!(res.attempts.len(), 2);
    assert!(matches!(
        res.final_outcome,
        SmsOutcome::Rejected {
            ref provider_code,
            ref reason,
            ..
        } if provider_code.as_deref() == Some("E2") && reason == "blocked_2"
    ));
}

#[tokio::test]
async fn unregistered_channel_skips_to_backup_and_empty_route_returns_no_route() {
    let empty_router = SmsRouter::new();
    let empty = empty_router
        .send_routed(&ctx(), "in", "otp", &SmsMessage::new("+919876543210", "hi"))
        .await
        .unwrap();
    assert!(empty.is_rejected());
    assert_eq!(empty.channel, None);
    assert!(empty.attempts.is_empty());
    assert!(matches!(
        empty.final_outcome,
        SmsOutcome::Rejected { ref reason, .. } if reason == "no_route_configured"
    ));

    let backup = StubProvider::new("backup");
    backup.push(Ok(SmsOutcome::accepted(SmsReceipt::new("backup", "ok-2"))));
    let mut router = SmsRouter::new().with_provider("backup", backup.clone());
    router.set_default_route(["missing_ch", "backup"]);

    let res = router
        .send_routed(&ctx(), "in", "otp", &SmsMessage::new("+919876543210", "hi"))
        .await
        .unwrap();
    assert!(res.is_accepted());
    assert_eq!(res.channel.as_deref(), Some("backup"));
    assert_eq!(res.attempts.len(), 2);
    assert!(matches!(
        res.attempts[0].outcome,
        SmsOutcome::Rejected { ref reason, .. } if reason == "channel_not_registered:missing_ch"
    ));

    let via = router
        .send_via(
            &ctx(),
            "backup",
            &SmsMessage::new("+919876543210", "direct"),
        )
        .await
        .unwrap();
    assert!(via.is_accepted());
    assert_eq!(via.attempts.len(), 1);
    assert_eq!(backup.calls(), 2);
}

#[tokio::test]
async fn router_integrates_with_sms_channel_and_notify_outbox() {
    let primary = StubProvider::new("primary");
    primary.push(Ok(SmsOutcome::rejected_permanent("quota exceeded")));
    primary.push(Ok(SmsOutcome::uncertain("socket dropped")));
    let backup = StubProvider::new("backup");
    backup.push(Ok(SmsOutcome::accepted(SmsReceipt::new(
        "backup", "outbox-1",
    ))));

    let mut router = SmsRouter::new()
        .with_provider("primary", primary.clone())
        .with_provider("backup", backup.clone());
    router.set_route("in", "otp", ["primary", "backup"]);
    router.set_default_route(["primary", "backup"]);

    let channel = SmsChannel::new(router.clone()).with_default_sender("KXED");

    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    for sql in create_statements(SqlDialect::Sqlite, &NotifyTables::default()) {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let mut registry = ChannelRegistry::default();
    registry.register("sms".to_owned(), channel);
    let store = Arc::new(NotifyStore::new(db).with_channels(Arc::new(registry)));
    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(NotifyConfig::default()),
    );
    let to = Recipient::user_of(GuardName::new("user").unwrap(), "7");

    store
        .notify(
            &to,
            RoutedSmsNotice {
                message: SmsMessage::new("+919876543210", "OTP 1111")
                    .metadata_entry("region", "IN")
                    .metadata_entry("scene", "otp"),
            },
        )
        .await
        .unwrap();
    store
        .notify(
            &to,
            RoutedSmsNotice {
                message: SmsMessage::new("+971501112222", "Alert"),
            },
        )
        .await
        .unwrap();

    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(
        (
            report.claimed,
            report.delivered,
            report.retried,
            report.dead_lettered
        ),
        (2, 1, 0, 1)
    );
    assert_eq!(primary.calls(), 2);
    assert_eq!(backup.calls(), 1);
}

#[tokio::test]
async fn receipt_resolver_supports_query_report_parse_receipts_and_defaults() {
    let ts: Timestamp = "2026-06-01T12:00:00Z".parse().unwrap();
    let mut expected_report = SmsDeliveryReport::found("msg-77", SmsDeliveryStatus::Delivered);
    expected_report.fee_amount = Some("0.015".to_owned());
    expected_report.fee_currency = Some("USD".to_owned());
    expected_report.billed_units = Some(1);
    expected_report.reported_at = Some(ts);

    let resolver = Arc::new(StubReceiptResolver {
        caps: SmsCapabilities {
            delivery_report: true,
            pushed_receipts: true,
            template_params: false,
        },
        report: Some(expected_report.clone()),
    });

    let router = SmsRouter::new()
        .with_receipt_resolver("ch_a", resolver)
        .with_receipt_resolver("ch_min", Arc::new(MinimalReceiptResolver));

    assert_eq!(
        router.capabilities("ch_a"),
        Some(SmsCapabilities {
            delivery_report: true,
            pushed_receipts: true,
            template_params: false,
        })
    );
    assert_eq!(router.capabilities("unknown"), None);

    let report = router.query_report(&ctx(), "ch_a", "msg-77").await.unwrap();
    assert_eq!(report.outcome, SmsReportOutcome::Found);
    assert_eq!(report, expected_report);

    let mut sample = SmsDeliveryReceipt::new("ch_a", SmsDeliveryStatus::Delivered);
    sample.provider_message_id = Some("msg-77".to_owned());
    sample.destination = Some("+919876543210".to_owned());
    sample.reported_at = Some(ts);
    let raw = serde_json::to_string(&vec![sample.clone()]).unwrap();
    let parsed = router.parse_receipts("ch_a", &raw).unwrap();
    assert_eq!(parsed, vec![sample]);

    assert!(matches!(
        router.query_report(&ctx(), "ch_min", "msg-1").await,
        Err(SmsError::ProviderFailed(_))
    ));
    assert!(matches!(
        router.parse_receipts("ch_min", "[]"),
        Err(SmsError::ProviderFailed(_))
    ));
    assert!(matches!(
        router.query_report(&ctx(), "unregistered", "msg-1").await,
        Err(SmsError::ProviderFailed(_))
    ));
}
