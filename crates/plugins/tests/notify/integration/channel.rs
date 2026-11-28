//! 应用通道：`with_channel` 登记、`Channels::custom` 选用、`to_channel` 给正文，与在线推送共用 outbox 的租约、退避与死信。

use crate::support::{
    manual, manual_with, outbox_rows, seaorm, sqlite, until_async, user, FakePush,
};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, ConfigLoader, StatusCode};
use kxed_plugins::notify::{
    ChannelDelivery, Channels, Notification, NotifyChannel, NotifyError, NotifyPlugin, NotifyRelay,
    NotifyStore, Recipient,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// 按脚本回应的应用通道：脚本用完后送达，每次投递都记下来。
#[derive(Clone, Default)]
struct FakeSms {
    seen: Arc<Mutex<Vec<ChannelDelivery>>>,
    script: Arc<Mutex<VecDeque<StatusCode>>>,
}

impl FakeSms {
    fn then(&self, status: StatusCode) -> &Self {
        self.script.lock().unwrap().push_back(status);
        self
    }

    fn seen(&self) -> Vec<ChannelDelivery> {
        self.seen.lock().unwrap().clone()
    }
}

impl NotifyChannel for FakeSms {
    type Error = AppErr;

    async fn deliver(&self, _ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        self.seen.lock().unwrap().push(delivery.clone());
        match self.script.lock().unwrap().pop_front() {
            None => Ok(()),
            Some(status) => {
                Err(AppErr::new(status, "sms gateway answered").with_code("sms_gateway"))
            }
        }
    }
}

struct Verify {
    code: u32,
    via: Channels,
}

impl Notification for Verify {
    const NAME: &'static str = "verify_phone";

    fn via(&self, _to: &Recipient) -> Channels {
        self.via.clone()
    }

    fn to_database(&self) -> Value {
        json!({ "code": self.code })
    }

    fn to_channel(&self, channel: &str) -> Value {
        json!({ "channel": channel, "text": format!("code {}", self.code) })
    }
}

fn sms(code: u32) -> Verify {
    Verify {
        code,
        via: Channels::new().database().custom("sms"),
    }
}

fn with_sms(url: &str, channel: &FakeSms) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("notify.poll_interval", "10ms")
        .config_override("notify.max_backoff", "20ms")
        .state(FakePush::new().installed())
        .plugin(seaorm())
        .plugin(NotifyPlugin::new().with_channel("sms", channel.clone()))
}

#[tokio::test]
async fn a_custom_channel_receives_its_body_with_the_outbox_id_as_key() {
    let db = sqlite();
    let channel = FakeSms::default();
    let mut running = manual_with(with_sms(&db.url, &channel)).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let sent = store.notify(&user("42"), sms(7)).await.unwrap();
    assert_eq!(sent.channels, Channels::new().custom("sms").database());

    let report = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!((report.claimed, report.delivered), (1, 1));
    assert!(outbox_rows(&db.url).await.is_empty());
    let seen = channel.seen();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].outbox_id > 0);
    assert_eq!(
        (
            seen[0].notification_id.as_str(),
            seen[0].name.as_str(),
            seen[0].attempts
        ),
        (sent.id.as_str(), "verify_phone", 1)
    );
    assert_eq!(seen[0].recipient, user("42"));
    assert_eq!(seen[0].body, json!({ "channel": "sms", "text": "code 7" }));
    let inbox = store
        .notifications(&user("42"))
        .unread_count()
        .await
        .unwrap();
    assert_eq!(inbox, 1, "the database channel is written alongside");
    let status = store.status().await.unwrap();
    let names: Vec<&str> = status
        .iter()
        .map(|channel| channel.channel.as_str())
        .collect();
    assert_eq!(names, ["push", "sms"]);
    running.shutdown().await.unwrap();
}

/// 503 与 502 计一次尝试并退避，同一行重试时幂等键不变；次数用尽进死信，原因带通道错误的 code。
#[tokio::test]
async fn a_retryable_channel_failure_backs_off_and_is_dead_lettered_at_the_limit() {
    let db = sqlite();
    let channel = FakeSms::default();
    channel
        .then(StatusCode::SERVICE_UNAVAILABLE)
        .then(StatusCode::BAD_GATEWAY);
    let harness = with_sms(&db.url, &channel).config_override("notify.max_attempts", 2);
    let mut running = manual_with(harness).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let state = running.app_state();
    store.notify(&user("42"), sms(1)).await.unwrap();

    let first = relay.run_once(&state).await.unwrap();
    assert_eq!((first.claimed, first.retried), (1, 1));
    assert_eq!(outbox_rows(&db.url).await, [(None, 1)]);
    until_async("the second attempt to give up", async || {
        relay.run_once(&state).await.unwrap().dead_lettered == 1
    })
    .await;

    let seen = channel.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].outbox_id, seen[1].outbox_id);
    assert_eq!((seen[0].attempts, seen[1].attempts), (1, 2));
    let letters = store.dead_letters(Some("sms"), None, 10).await.unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(
        (letters[0].channel.as_str(), letters[0].outbox_id),
        ("sms", seen[0].outbox_id)
    );
    assert!(
        letters[0]
            .reason
            .starts_with("gave up after 2 attempts: sms_gateway"),
        "{}",
        letters[0].reason
    );
    running.shutdown().await.unwrap();
}

/// 4xx 是确定的结局：首次即进死信；重放按新的 outbox 行投递，幂等键随之改变。
#[tokio::test]
async fn a_settled_channel_failure_is_dead_lettered_at_once_and_replays_under_a_new_key() {
    let db = sqlite();
    let channel = FakeSms::default();
    channel.then(StatusCode::UNPROCESSABLE_ENTITY);
    let mut running = manual_with(with_sms(&db.url, &channel)).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let state = running.app_state();
    store.notify(&user("42"), sms(3)).await.unwrap();

    let first = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (first.claimed, first.retried, first.dead_lettered),
        (1, 0, 1)
    );
    let letters = store.dead_letters(None, None, 10).await.unwrap();
    assert_eq!(letters[0].attempts, 1);
    assert!(
        letters[0].reason.starts_with("sms_gateway: "),
        "{}",
        letters[0].reason
    );

    let replay = store.replay_dead_letters_by_id(&[letters[0].id]).await;
    assert_eq!(replay.replayed, 1);
    let second = relay.run_once(&state).await.unwrap();
    assert_eq!(second.delivered, 1);
    let seen = channel.seen();
    assert_ne!(seen[0].outbox_id, seen[1].outbox_id);
    assert_eq!(seen[0].notification_id, seen[1].notification_id);
    running.shutdown().await.unwrap();
}

/// 没有登记的通道名在发送时拒绝，站内信也不落库；没有登记这个通道的进程领到它的行时退还尝试，留给认识它的进程。
#[tokio::test]
async fn an_unregistered_channel_is_rejected_on_send_and_left_to_processes_that_know_it() {
    let db = sqlite();
    let channel = FakeSms::default();
    let mut owner = manual_with(with_sms(&db.url, &channel)).await;
    let mut other = manual(&db.url, &FakePush::new()).await;
    let plain = other.require_state::<NotifyStore>().unwrap();
    let error = plain.notify(&user("42"), sms(1)).await.unwrap_err();
    assert!(matches!(error, NotifyError::InvalidRequest(_)), "{error:?}");
    assert!(
        error.to_string().contains("\"sms\" is not registered"),
        "{error}"
    );
    assert_eq!(
        plain
            .notifications(&user("42"))
            .unread_count()
            .await
            .unwrap(),
        0
    );

    let store = owner.require_state::<NotifyStore>().unwrap();
    store.notify(&user("42"), sms(2)).await.unwrap();
    let foreign = other.require_state::<NotifyRelay>().unwrap();
    let report = foreign.run_once(&other.app_state()).await.unwrap();
    assert_eq!((report.claimed, report.unavailable), (1, 1));
    assert_eq!(outbox_rows(&db.url).await, [(None, 0)]);
    let relay = owner.require_state::<NotifyRelay>().unwrap();
    until_async("the owning process to deliver", async || {
        relay.run_once(&owner.app_state()).await.unwrap().delivered == 1
    })
    .await;
    assert_eq!(channel.seen().len(), 1);
    other.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

/// 内置名、非法名与重复登记在 `config check` 预检与启动里都是配置错误。
#[tokio::test]
async fn invalid_channel_registrations_fail_the_config_check_and_start_alike() {
    let channel = FakeSms::default;
    let cases = [
        ("push", NotifyPlugin::new().with_channel("push", channel())),
        (
            "must be 1 to 32 bytes",
            NotifyPlugin::new().with_channel("Sms Gateway", channel()),
        ),
        (
            "registered twice",
            NotifyPlugin::new()
                .with_channel("sms", channel())
                .with_channel("sms", channel()),
        ),
    ];
    for (expected, plugin) in cases {
        let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
        let checked = plugin.check_config(&probe).expect_err(expected);
        assert!(checked.to_string().contains(expected), "{checked}");
        let db = sqlite();
        let harness = PluginHarness::new()
            .config_override("database.url", db.url.as_str())
            .state(FakePush::new().installed())
            .plugin(seaorm())
            .plugin(plugin);
        match harness.boot().await {
            Ok(mut running) => {
                running.shutdown().await.unwrap();
                panic!("boot must fail closed: {expected}");
            }
            Err(error) => {
                assert!(error.to_string().contains(expected), "{error}");
                assert!(error.is_configuration(), "{error}");
            }
        }
    }
}
