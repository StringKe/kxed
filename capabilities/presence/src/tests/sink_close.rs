use crate::frame::{FrameSendError, FrameSink};

/// close 期间在另一个线程绑定并解绑一个无关 uid：Presence 若在持锁时调用 close，
/// 这个探针会一直等到 close 返回，记录为 false。
struct ProbeSink {
    presence: Weak<PresenceRuntime>,
    probe: Uid,
    closed: AtomicBool,
    outcome: Arc<parking_lot::Mutex<Option<bool>>>,
}

impl FrameSink for ProbeSink {
    fn try_send(&self, _frame: ClientFrame, _wire_bytes: usize) -> Result<(), FrameSendError> {
        Ok(())
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let Some(presence) = self.presence.upgrade() else {
            return;
        };
        let probe = self.probe.clone();
        let runtime = tokio::runtime::Handle::try_current().ok();
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _runtime = runtime.as_ref().map(tokio::runtime::Handle::enter);
            let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
            let id = presence.conns.alloc();
            let bound = presence.bind_user(probe.clone(), id, sender).is_ok();
            let unbound = presence.unbind_user(&probe, id).is_ok();
            let _ = done.send(bound && unbound);
        });
        let completed = finished
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false);
        *self.outcome.lock() = Some(completed);
    }
}

fn probe_sink(
    presence: &Arc<PresenceRuntime>,
) -> (ProbeSink, Arc<parking_lot::Mutex<Option<bool>>>) {
    let outcome = Arc::new(parking_lot::Mutex::new(None));
    let sink = ProbeSink {
        presence: Arc::downgrade(presence),
        probe: Uid(Bytes::from_static(b"unrelated-probe")),
        closed: AtomicBool::new(false),
        outcome: outcome.clone(),
    };
    (sink, outcome)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_local_preemption_closes_the_old_sink_outside_presence_locks() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    presence.set_single_connection(true);
    let uid = Uid(Bytes::from_static(b"single-login-local-probe"));
    let (old, outcome) = probe_sink(&presence);
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), old)
        .unwrap();

    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), sender)
        .unwrap();

    assert_eq!(
        *outcome.lock(),
        Some(true),
        "an unrelated bind waited for the preempted sink to close"
    );
    assert_eq!(presence.conns.uid_count(), 1);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_preemption_closes_the_old_sink_outside_presence_locks() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    a_presence.set_single_connection(true);
    b_presence.set_single_connection(true);
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric.session_count() != 1 || b_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");

    let uid = Uid(Bytes::from_static(b"single-login-remote-probe"));
    let (old, outcome) = probe_sink(&a_presence);
    a_presence
        .bind_user(uid.clone(), a_presence.conns.alloc(), old)
        .unwrap();
    let a = a_fabric.local_id();
    tokio::time::timeout(Duration::from_secs(10), async {
        while b_fabric.presence().get_owner(&uid, a).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the old owner never became canonical on the new node");

    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    b_presence
        .bind_user(uid.clone(), b_presence.conns.alloc(), sender)
        .unwrap();
    let observed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(completed) = *outcome.lock() {
                return completed;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the old connection was never preempted");

    assert!(
        observed,
        "an unrelated bind waited for the remotely preempted sink to close"
    );
    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

use super::*;
