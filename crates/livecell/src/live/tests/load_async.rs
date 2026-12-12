//! `MountCtx::load_async`：首屏不等慢加载，结果经 `info` 推送或随 connect 回执补发，页面摘除时取消，同 key 只采用最后一次。

use super::{connect, connect_message, loader_runtime, morphs, next_morph, until, Loader};
use crate::{ClientKind, ConnectOutcome, MountCtx, MountReason, Viewer};
use kxed_core::testing::EVENT_LIMIT;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

/// 把一次性的值交给每次 mount 都会调用的 `Fn` 闭包。
fn once<T>(value: T) -> Mutex<Option<T>> {
    Mutex::new(Some(value))
}

#[tokio::test]
async fn load_async_does_not_hold_the_first_screen() {
    let (release, gate) = oneshot::channel::<String>();
    let gate = once(gate);
    let (runtime, _) = loader_runtime(move |ctx| {
        let gate = gate.lock().unwrap().take().expect("mounted once");
        ctx.load_async("total", async move { gate.await.unwrap_or_default() });
    });
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/load", None, viewer.clone()).await.unwrap();
    assert!(
        mounted.html.as_str().contains("loading"),
        "the first screen renders before the load finishes"
    );
    let mut connected = connect(&runtime, &mounted, &viewer).await;
    assert!(
        morphs(&connected.response).is_empty(),
        "nothing has loaded yet"
    );
    release.send("42".to_string()).unwrap();
    let html = next_morph(&mut connected).await;
    assert!(html.contains("total=42"), "{html}");
}

#[tokio::test]
async fn load_async_finished_before_connect_arrives_with_the_connect_reply() {
    let (runtime, log) = loader_runtime(|ctx| {
        ctx.load_async("total", async { "7".to_string() });
    });
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/load", None, viewer.clone()).await.unwrap();
    until(|| !log.lock().unwrap().is_empty()).await;
    let connected = connect(&runtime, &mounted, &viewer).await;
    let morphs = morphs(&connected.response);
    assert_eq!(
        morphs.len(),
        1,
        "the connect reply carries the page rendered after the load"
    );
    assert!(morphs[0].contains("total=7"), "{}", morphs[0]);
    assert_eq!(
        connected.response.revision, mounted.revision,
        "a load does not advance the revision"
    );
}

#[tokio::test]
async fn load_async_is_cancelled_when_the_page_is_dropped() {
    let (alive, cancelled) = oneshot::channel::<()>();
    let (started, running) = oneshot::channel::<()>();
    let held = once((alive, started));
    let (runtime, log) = loader_runtime(move |ctx| {
        let (alive, started) = held.lock().unwrap().take().expect("mounted once");
        ctx.load_async("total", async move {
            let _alive = alive;
            let _ = started.send(());
            std::future::pending::<()>().await;
            "late".to_string()
        });
    });
    let mounted = runtime
        .mount("/load", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, running)
        .await
        .expect("the load starts before the deadline")
        .unwrap();
    runtime.drop_page(&mounted.page).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, cancelled)
        .await
        .expect("the pending load is dropped before the deadline");
    assert!(
        outcome.is_err(),
        "the load future was dropped, not completed"
    );
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn load_async_keeps_only_the_last_load_for_a_key() {
    let (alive, replaced) = oneshot::channel::<()>();
    let held = once(alive);
    let (runtime, log) = loader_runtime(move |ctx| {
        let alive = held.lock().unwrap().take().expect("mounted once");
        ctx.load_async("total", async move {
            let _alive = alive;
            "first".to_string()
        });
        ctx.load_async("total", async { "second".to_string() });
        ctx.load_async("count", async { "3".to_string() });
    });
    let mounted = runtime
        .mount("/load", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, replaced)
        .await
        .expect("the replaced load is dropped before the deadline");
    assert!(outcome.is_err(), "the replaced load never runs");
    until(|| log.lock().unwrap().len() == 2).await;
    let mut seen = log.lock().unwrap().clone();
    seen.sort();
    assert_eq!(seen, ["count=3", "total=second"]);
    runtime.drop_page(&mounted.page).await.unwrap();
}

#[test]
fn load_async_is_not_registered_on_remount() {
    let viewer = Viewer::authenticated("alice");
    for (reason, registered) in [
        (MountReason::Initial, 1),
        (MountReason::Navigate, 1),
        (MountReason::Remount, 0),
    ] {
        let mut ctx = MountCtx::new(
            "/load",
            Arc::from("/load"),
            BTreeMap::new(),
            None,
            &viewer,
            reason,
        );
        ctx.load_async("total", async { 1 });
        let (_, loads) = ctx.into_parts();
        assert_eq!(loads.len(), registered, "{reason:?}");
    }
}

/// 比每页（8）与每 session（32）的命令排队名额都多的一批结果同时到达，全部交给 `info`，没有一条被丢。
#[tokio::test]
async fn load_async_delivers_a_burst_beyond_the_command_queue_limits() {
    const BURST: usize = 40;
    let (runtime, log) = loader_runtime(|ctx| {
        for index in 0..BURST {
            ctx.load_async(format!("card{index}"), async move { index.to_string() });
        }
    });
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/load", None, viewer.clone()).await.unwrap();
    until(|| log.lock().unwrap().len() == BURST).await;
    let connected = connect(&runtime, &mounted, &viewer).await;
    let morphs = morphs(&connected.response);
    assert_eq!(
        morphs.len(),
        1,
        "the connect reply carries the page after the burst"
    );
    assert!(morphs[0].contains("card39=39"), "{}", morphs[0]);
    let stats = runtime.metrics_snapshot();
    assert_eq!(stats.async_load_drop_total, 0);
    assert_eq!(stats.command_busy_reject_total, 0);
}

/// 推送已交给传输层但客户端未确认基线时，重连必须带上目标页的最新加载结果。
#[tokio::test]
async fn load_async_after_navigation_resyncs_unconfirmed_morph_on_reconnect() {
    let (runtime, _) = loader_runtime(|ctx| {
        ctx.load_async("total", async { "7".to_string() });
    });
    runtime
        .page("/start", || Loader {
            setup: Arc::new(|_| {}),
            seen: Vec::new(),
            log: Arc::default(),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let start = runtime.mount("/start", None, viewer.clone()).await.unwrap();
    let mut connected = connect(&runtime, &start, &viewer).await;
    let mut navigate = connect_message(&start);
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/load".to_string();
    navigate.event_id = "navigate".to_string();
    let navigated = runtime.handle(navigate, &viewer).await.unwrap();
    let receiver = &mut connected.receiver;
    let push = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let push = receiver.recv().await.unwrap();
            if push.applies_to(&navigated.page) {
                return push;
            }
        }
    })
    .await
    .expect("the load result is pushed before the deadline");
    runtime
        .transfer_connection(&connected.session, &start.page, &navigated.page)
        .unwrap();
    let delivered = runtime
        .push_response(&connected.session, &navigated.page, &viewer, &push)
        .await
        .unwrap();
    assert!(morphs(&delivered)[0].contains("total=7"), "{delivered:?}");
    runtime.disconnect(&connected.session, &navigated.page);
    let mut reconnect = connect_message(&start);
    reconnect.page.clone_from(&navigated.page);
    reconnect.connection = navigated.connection.clone().unwrap();
    reconnect.csrf = navigated.csrf.clone().unwrap();
    reconnect.revision = navigated.revision;
    let reconnected = match runtime.connect(reconnect, &viewer).await.unwrap() {
        ConnectOutcome::Attached(reconnected) => reconnected,
        ConnectOutcome::Remount(_) => panic!("expected an attached page"),
    };
    let restored = morphs(&reconnected.response);
    assert_eq!(restored.len(), 1);
    assert!(restored[0].contains("total=7"));
    assert_eq!(reconnected.response.revision, navigated.revision);
}

/// 空 topic 只属于本页的加载结果，`publish` 不能冒充它。
#[tokio::test]
async fn load_async_topic_cannot_be_published() {
    let (runtime, _) = loader_runtime(|_| {});
    let rejected = runtime.publish("", "total", 1).await;
    assert!(
        matches!(rejected, Err(crate::RuntimeError::InvalidMessage)),
        "{rejected:?}"
    );
}
