use kxed::{dispatch, App, AppErr, ConfigLoader, RuntimeConfig};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Default)]
struct Observed {
    started: Notify,
    release: Notify,
    effects: AtomicUsize,
}

static OBSERVED: LazyLock<[Observed; 4]> = LazyLock::new(Default::default);
const IDENTITY: &str = concat!(env!("CARGO_CRATE_NAME"), "::", "controlled_dispatch");

#[dispatch]
async fn controlled_dispatch(_ctx: &kxed::AppCtx, id: u8, wait: bool) -> Result<(), AppErr> {
    let observed = &OBSERVED[usize::from(id)];
    if wait {
        observed.started.notify_one();
        observed.release.notified().await;
    }
    observed.effects.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

#[tokio::test]
async fn an_expired_dispatch_route_does_not_invoke_the_registered_local_handler() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let route = kxed::__private::dispatch_route(running.app()).unwrap();
    assert!(route.is_local());
    let payload = kxed::__private::dispatch_request_bytes(
        kxed::__private::key_of(IDENTITY),
        IDENTITY,
        1,
        kxed::__private::postcard_bytes(&(0u8, false)).unwrap(),
    )
    .unwrap();
    let result =
        kxed::__private::dispatch_remote_until(route, payload, tokio::time::Instant::now()).await;
    let effects = OBSERVED[0].effects.load(Ordering::Relaxed);
    running.shutdown().await.unwrap();

    assert_eq!(effects, 0);
    assert_eq!(result.unwrap_err(), kxed::DispatchError::Timeout);
}

#[tokio::test]
async fn a_dispatch_macro_call_does_not_resume_business_after_its_deadline() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let mut call = Box::pin(controlled_dispatch(&ctx, 1, true));
    assert!(call
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        .is_pending());
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        OBSERVED[1].started.notified(),
    )
    .await
    .unwrap();
    // 暂停 poll 调用方，App 继续使用真实时钟运行，避免混用暂停时钟和进程退出 deadline。
    tokio::time::sleep(Duration::from_millis(5_100)).await;
    OBSERVED[1].release.notify_one();
    let result = call.await;
    let effects_after_deadline = OBSERVED[1].effects.load(Ordering::Relaxed);
    let live = controlled_dispatch(&ctx, 1, false).await;
    running.shutdown().await.unwrap();

    assert_eq!(effects_after_deadline, 0);
    assert_eq!(result.unwrap_err().status().as_u16(), 504);
    live.unwrap();
    assert_eq!(OBSERVED[1].effects.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn dispatch_load_is_published_until_the_call_is_dropped() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let fabric = running.state::<kxed_fabric::FabricHandle>().unwrap();
    let ctx = running.app().clone();
    let mut call = Box::pin(controlled_dispatch(&ctx, 2, true));
    assert!(call
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        .is_pending());
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fabric.queue_depth() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("dispatch execution must be advertised");
    drop(call);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fabric.queue_depth() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cancellation must release dispatch load");
    assert_eq!(OBSERVED[2].effects.load(Ordering::Relaxed), 0);
    running.shutdown().await.unwrap();
}

fn config_with_dispatch_timeout(timeout: &str) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("dispatch.timeout", timeout),
    ] {
        loader = loader.with_override(path, value).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

#[tokio::test]
async fn the_configured_dispatch_timeout_bounds_a_macro_call() {
    let running = App::new()
        .runtime_config(config_with_dispatch_timeout("200ms"))
        .start()
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let result = controlled_dispatch(running.app(), 3, true).await;
    let elapsed = started.elapsed();
    OBSERVED[3].release.notify_one();
    running.shutdown().await.unwrap();

    assert_eq!(result.unwrap_err().status().as_u16(), 504);
    // 区分配置的 200ms 与缺省的 5s `dispatch.timeout`。
    let bound =
        kxed_core::testing::geometric_midpoint(Duration::from_millis(200), Duration::from_secs(5));
    assert!(elapsed < bound, "took {elapsed:?}");
}
