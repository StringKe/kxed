//! 停机时挂着一个不结束的 UDP handler，它的等待只能占 Transport 自己的切片，
//! Resident 的 `deactivate` 仍要在同一窗口内跑到。

use kxed::{
    App, AppErr, DeactivateReason, Resident, ResidentCtx, ResidentFuture, ResidentId,
    ResidentService, RuntimeConfig,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static HANDLER_ENTERED: AtomicUsize = AtomicUsize::new(0);
static DEACTIVATED: Mutex<Option<DeactivateReason>> = Mutex::new(None);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit;

struct Ledger;

#[kxed::resident(
    namespace = "kxed.tests.udp-shutdown-resident",
    call = Unit,
    reply = Unit,
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
    version = 1,
)]
impl Resident for Ledger {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(Self) })
    }

    fn handle<'a>(
        &'a mut self,
        _: Unit,
        _: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, String>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            *DEACTIVATED.lock().unwrap() = Some(reason);
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_udp_handler_does_not_starve_resident_deactivate() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_udp(|_packet, _ctx| async move {
            HANDLER_ENTERED.fetch_add(1, Ordering::Release);
            std::future::pending::<Result<(), AppErr>>().await
        })
        .start()
        .await
        .expect("start");
    let service = running
        .state::<ResidentService>()
        .expect("resident service");
    service
        .of::<Ledger>(ResidentId::new("ledger").unwrap())
        .call(Unit)
        .await
        .expect("activate the resident");
    assert_eq!(service.active(), 1);

    let target = running.udp.expect("UDP listener");
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("client socket");
    tokio::time::timeout(Duration::from_secs(5), async {
        while HANDLER_ENTERED.load(Ordering::Acquire) == 0 {
            client.send_to(b"hold", target).await.expect("send");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the UDP handler starts");

    let started = Instant::now();
    let shutdown = tokio::time::timeout(Duration::from_secs(20), running.shutdown())
        .await
        .expect("shutdown returns");
    let elapsed = started.elapsed();

    assert_eq!(
        *DEACTIVATED.lock().unwrap(),
        Some(DeactivateReason::Shutdown),
        "the stalled UDP handler consumed the Resident drain budget; shutdown={shutdown:?}"
    );
    assert_eq!(service.active(), 0);
    assert!(
        elapsed < Duration::from_secs(8),
        "UDP drain waited {elapsed:?}, close to the whole shutdown window"
    );
    let message = shutdown
        .expect_err("the cut-off handler is reported")
        .to_string();
    assert!(
        message.contains("UDP handler drain slice elapsed"),
        "{message}"
    );
    assert!(
        !message.contains("exceeded the shutdown deadline"),
        "{message}"
    );
}
