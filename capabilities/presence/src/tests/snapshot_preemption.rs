//! 单登录经全量快照 Entry 生效的路径：Entry 在 LWW 中胜出才改 canonical route 并关闭本机旧连接，
//! 落败时 route 与旧连接都保持原样。B 的 id 与 generation 是真实成员的，Entry 才能通过存活守卫。

struct Pair {
    a_fabric: FabricHandle,
    a_presence: Arc<PresenceRuntime>,
    b_fabric: FabricHandle,
    b_presence: Arc<PresenceRuntime>,
}

impl Pair {
    async fn boot() -> Self {
        let (a_fabric, a_presence, _) = boot_network_presence_without_reconcile(
            FabricSettings::with_isolated_ephemeral_ports().unwrap(),
        )
        .await;
        let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
        b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
        b_config.placement_quorum = 2;
        let (b_fabric, b_presence, _) = boot_network_presence_without_reconcile(b_config).await;
        tokio::time::timeout(EVENT_LIMIT, async {
            while a_fabric.live_node_generation(b_fabric.local_id())
                != Some(b_fabric.local_generation())
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Fabric pair did not converge");
        a_presence.set_single_connection(true);
        b_presence.set_single_connection(true);
        Self {
            a_fabric,
            a_presence,
            b_fabric,
            b_presence,
        }
    }

    /// 以 B 的身份向 A 注入一轮只含一条 Entry 的完整快照。
    fn inject_snapshot_entry(&self, uid: &Uid, seq: u64) {
        let node = self.b_fabric.local_id().0;
        let generation = self.b_fabric.local_generation();
        let revision = self.a_presence.next_sequence();
        let sync = |frame: SyncFrame| self.a_presence.apply_sync_frame(frame);
        sync(SyncFrame::Begin {
            node,
            generation,
            revision,
            count: 1,
        })
        .expect("Begin from a live owner");
        sync(SyncFrame::Entry {
            node,
            generation,
            revision,
            uid: uid.clone(),
            seq,
        })
        .expect("Entry from a live owner");
        sync(SyncFrame::End {
            node,
            generation,
            revision,
            count: 1,
        })
        .expect("a complete snapshot is acknowledged");
    }

    async fn shutdown(self) {
        self.a_presence.shutdown().await.unwrap();
        self.b_presence.shutdown().await.unwrap();
        self.a_fabric.shutdown().await;
        self.b_fabric.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_newer_snapshot_entry_closes_the_local_single_login_connection() {
    let pair = Pair::boot().await;
    let uid = Uid(Bytes::from_static(b"snapshot-preempts"));
    let (stale_sender, mut stale_receiver) = mpsc::channel(4);
    pair.a_presence
        .bind_user(uid.clone(), pair.a_presence.conns.alloc(), stale_sender)
        .expect("local bind");

    let newer = pair.a_presence.next_sequence();
    pair.inject_snapshot_entry(&uid, newer);

    assert_eq!(
        pair.a_fabric.presence().get(&uid).map(|entry| entry.node),
        Some(pair.b_fabric.local_id()),
        "a winning Entry did not move the canonical route"
    );
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, stale_receiver.recv())
            .await
            .expect("the superseded connection was never closed"),
        None
    );
    assert!(!pair.a_presence.conns.has_live(&uid));
    pair.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_snapshot_entry_that_loses_lww_keeps_the_local_connection() {
    let pair = Pair::boot().await;
    let uid = Uid(Bytes::from_static(b"snapshot-loses"));
    let (kept_sender, mut kept_receiver) = mpsc::channel(4);
    pair.a_presence
        .bind_user(uid.clone(), pair.a_presence.conns.alloc(), kept_sender)
        .expect("local bind");
    let local_seq = pair.a_fabric.presence().get(&uid).expect("local route").seq;

    pair.inject_snapshot_entry(&uid, local_seq - 1);

    assert_eq!(
        pair.a_fabric.presence().get(&uid).map(|entry| entry.node),
        Some(pair.a_fabric.local_id()),
        "a losing Entry replaced the canonical route"
    );
    assert!(pair.a_presence.conns.has_live(&uid));
    assert!(
        matches!(
            kept_receiver.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "the LWW winner connection was closed"
    );
    pair.shutdown().await;
}

use super::*;
