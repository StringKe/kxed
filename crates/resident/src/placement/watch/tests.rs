//! 差分 sweep 的连续性合同：一次视图变化之后，有界轮转必须在若干个 tick 内
//! 覆盖全部激活 slot，而不是只跑一轮就停——超过一轮上限的实体否则会与新
//! owner 上的实例长期并存。

use super::*;
use crate::table::{ResidentKey, ResidentSlot};
use crate::ResidentId;
use kxed_fabric::NodeId;
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};

const LIMIT: usize = 3;

fn install(table: &ResidentTable, index: u16) -> Arc<Notify> {
    let id = ResidentId::new(format!("room-{index}")).expect("valid id");
    let digest = ResidentTable::digest_of("kxed.resident.tests.watch", id.as_str());
    let key = ResidentKey {
        kind: 40_700 + index,
        id,
    };
    let (instance, id_bytes) = table.try_reserve(8).expect("capacity");
    // 不 spawn actor：sweep 只发 relocate 信号，收不收得到由 actor 自己决定，
    // 这里断言的是「谁被通知到」而不是「谁真的停用了」。
    let (inbox, _receiver) = mpsc::channel(1);
    let relocate = Arc::new(Notify::new());
    let handed = relocate.clone();
    table.insert_if_absent(key, &digest, move || {
        ResidentSlot::new(
            inbox,
            Arc::new(Notify::new()),
            handed,
            u64::from(index),
            digest,
            0,
            instance,
            id_bytes,
        )
    });
    relocate
}

async fn was_notified(notify: &Notify) -> bool {
    tokio::time::timeout(Duration::from_millis(20), notify.notified())
        .await
        .is_ok()
}

fn foreign_view(local: NodeId, owner: NodeId) -> PlacementView {
    let now = Instant::now();
    let bootstrap = PlacementView::bootstrap(local, now);
    PlacementView::build(local, &bootstrap, &[(owner, 1)], false, now)
}

#[tokio::test]
async fn one_bounded_pass_does_not_finish_and_the_rotation_covers_every_slot() {
    let table = ResidentTable::new(16, 4_096);
    let signals: Vec<Arc<Notify>> = (0..7).map(|index| install(&table, index)).collect();
    let view = foreign_view(NodeId(1), NodeId(2));

    assert!(
        !sweep_yield(&view, &table, LIMIT),
        "7 个 slot 不可能被一轮 limit=3 的采样覆盖完"
    );
    let mut passes = 1;
    while !sweep_yield(&view, &table, LIMIT) {
        passes += 1;
        assert!(passes < 10, "轮转必须在有界次数内收敛");
    }
    for (index, signal) in signals.iter().enumerate() {
        assert!(
            was_notified(signal).await,
            "slot {index} 从未被标记 relocate"
        );
    }
}

#[tokio::test]
async fn the_rotation_still_covers_every_slot_when_the_table_changes_between_passes() {
    let table = ResidentTable::new(32, 4_096);
    let early: Vec<Arc<Notify>> = (0..7).map(|index| install(&table, index)).collect();
    let view = foreign_view(NodeId(1), NodeId(2));

    assert!(!sweep_yield(&view, &table, LIMIT));
    // 两次采样之间表被改动：位置游标会因此错过一批 slot，代际标记不会。
    let late: Vec<Arc<Notify>> = (10..14).map(|index| install(&table, index)).collect();
    let mut passes = 1;
    while !sweep_yield(&view, &table, LIMIT) {
        passes += 1;
        assert!(passes < 20, "轮转必须在有界次数内收敛");
    }
    for signal in early.iter().chain(late.iter()) {
        assert!(was_notified(signal).await, "活表上的轮转漏掉了一个 slot");
    }
}

#[tokio::test]
async fn slots_that_still_belong_here_are_never_asked_to_yield() {
    let table = ResidentTable::new(16, 4_096);
    let local = NodeId(1);
    let signals: Vec<Arc<Notify>> = (0..4).map(|index| install(&table, index)).collect();
    let view = foreign_view(local, local);

    assert!(sweep_yield(&view, &table, 16));
    for signal in &signals {
        assert!(!was_notified(signal).await);
    }
}
