use super::{CaptureChannel, MemoryNotifyStore, NoopPush, Ping};
use crate::notify::plugin::NotifyPlugin;
use crate::notify::store::NotifyStore;
use crate::notify::{ChannelDelivery, NotifyChannel, Recipient};
use kxed_core::plugin::BackgroundDrain;
use kxed_core::push_spi::InstalledUserPush;
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, GuardName};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const POLL_STEP: Duration = Duration::from_millis(10);
const QUIET_WINDOW: Duration = Duration::from_millis(120);

#[derive(Clone)]
struct GateChannel {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    gate_first: Arc<AtomicBool>,
    delivered: Arc<Mutex<Vec<String>>>,
}

impl NotifyChannel for GateChannel {
    type Error = AppErr;

    async fn deliver(&self, _ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        if self.gate_first.swap(false, Ordering::SeqCst) {
            self.entered.notify_waiters();
            self.release.notified().await;
        }
        self.delivered
            .lock()
            .unwrap()
            .push(delivery.notification_id.clone());
        Ok(())
    }
}

#[tokio::test]
async fn notify_relay_pauses_tracks_in_flight_and_resumes_with_background_drain() {
    let memory = Arc::new(MemoryNotifyStore::default());
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let channel = GateChannel {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
        gate_first: Arc::new(AtomicBool::new(true)),
        delivered: Arc::new(Mutex::new(Vec::new())),
    };

    let mut running = PluginHarness::new()
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .config_override("notify.poll_interval", "25s")
        .plugin(
            NotifyPlugin::new()
                .with_store(memory)
                .with_channel("webhook", channel.clone()),
        )
        .boot()
        .await
        .expect("boot notify plugin with BackgroundDrain");

    let drain = running.require_state::<BackgroundDrain>().unwrap();
    let store = running.require_state::<NotifyStore>().unwrap();
    let to = Recipient::user_of(GuardName::new("user").unwrap(), "7");

    let first_entered = entered.notified();
    let first = store.notify(&to, Ping).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, first_entered)
        .await
        .expect("first notification must enter delivery");
    assert_eq!(drain.in_flight(), 1);

    drain.begin_drain();
    release.notify_waiters();
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain.in_flight() != 0 || channel.delivered.lock().unwrap().is_empty() {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("in-flight round must finish and release BackgroundBatchGuard");

    let second = store.notify(&to, Ping).await.unwrap();
    tokio::time::sleep(QUIET_WINDOW).await;
    assert_eq!(
        *channel.delivered.lock().unwrap(),
        vec![first.id.clone()],
        "draining notify relay must not claim new notifications"
    );

    assert!(drain.cancel_drain());
    tokio::time::timeout(EVENT_LIMIT, async {
        while channel.delivered.lock().unwrap().len() < 2 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("resumed notify relay must deliver queued notification");
    assert_eq!(
        *channel.delivered.lock().unwrap(),
        vec![first.id, second.id]
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn notify_without_redis_falls_back_to_local_notify() {
    let memory = Arc::new(MemoryNotifyStore::default());
    let channel = CaptureChannel::default();
    let mut running = PluginHarness::new()
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .config_override("notify.poll_interval", "25s")
        .plugin(
            NotifyPlugin::new()
                .with_store(memory)
                .with_channel("webhook", channel.clone()),
        )
        .boot()
        .await
        .expect("boot notify without redis");

    let store = running.require_state::<NotifyStore>().unwrap();
    let to = Recipient::user_of(GuardName::new("user").unwrap(), "11");
    let sent = store.notify(&to, Ping).await.unwrap();

    tokio::time::timeout(EVENT_LIMIT, async {
        while channel.delivered.lock().unwrap().is_empty() {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("local Notify must deliver without waiting 25s poll_interval");
    assert_eq!(*channel.delivered.lock().unwrap(), vec![sent.id]);

    running.shutdown().await.unwrap();
}

#[cfg(feature = "redis")]
#[tokio::test]
async fn notify_redis_wakeup_across_web_and_worker_handles() {
    use crate::outbox::wakeup::mock_server::MockRedisPubsubServer;
    use crate::outbox::wakeup_channel_name;
    use crate::redis::RedisPlugin;
    use kxed_core::ProcessRole;

    let server = MockRedisPubsubServer::start().await;
    let channel_name = wakeup_channel_name(Some("shop"), "notify");
    let shared_store = Arc::new(MemoryNotifyStore::default());
    let web_channel = CaptureChannel::default();
    let worker_channel = CaptureChannel::default();

    let mut worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .config_override("app.slug", "shop")
        .config_override("redis.url", server.url())
        .config_override("redis.pool_size", 1)
        .config_override("notify.poll_interval", "25s")
        .plugin(RedisPlugin::new())
        .plugin(
            NotifyPlugin::new()
                .with_store(shared_store.clone())
                .with_channel("webhook", worker_channel.clone()),
        )
        .boot()
        .await
        .expect("boot worker notify plugin with redis");

    tokio::time::timeout(EVENT_LIMIT, server.wait_for_subscriber(&channel_name))
        .await
        .expect("worker notify relay must subscribe to derived redis channel");

    let mut web = PluginHarness::new()
        .state(ProcessRole::Web)
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .config_override("app.slug", "shop")
        .config_override("redis.url", server.url())
        .config_override("redis.pool_size", 1)
        .config_override("notify.poll_interval", "25s")
        .plugin(RedisPlugin::new())
        .plugin(
            NotifyPlugin::new()
                .with_store(shared_store)
                .with_channel("webhook", web_channel.clone()),
        )
        .boot()
        .await
        .expect("boot web notify plugin with redis");

    let web_store = web.require_state::<NotifyStore>().unwrap();
    assert_eq!(
        web_store.wakeup().redis_channel(),
        Some(channel_name.as_str())
    );
    let to = Recipient::user_of(GuardName::new("user").unwrap(), "99");
    let sent = web_store.notify(&to, Ping).await.unwrap();

    tokio::time::timeout(EVENT_LIMIT, async {
        while worker_channel.delivered.lock().unwrap().is_empty() {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("web notify write must wake worker relay across Redis within EVENT_LIMIT");

    assert_eq!(*worker_channel.delivered.lock().unwrap(), vec![sent.id]);
    assert!(
        web_channel.delivered.lock().unwrap().is_empty(),
        "web role must not run background notify relay"
    );

    web.shutdown().await.unwrap();
    worker.shutdown().await.unwrap();
}
