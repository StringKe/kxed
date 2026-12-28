//! 差分扫描的轮转收敛性测试：有界采样必须在有限轮内覆盖全部槽位，防止超出单轮上限的槽位漏掉主动回收。

use super::*;
use crate::resident::ResidentId;
use crate::resident::ownership::OwnershipGuard;
use std::collections::HashSet;
use std::sync::OnceLock;
use tokio::sync::{Notify, mpsc};

struct Installed {
    key: ResidentKey,
    digest: [u8; 16],
}

fn install(table: &ResidentTable, index: u16) -> Installed {
    let id = ResidentId::new(format!("room-{index}")).expect("valid id");
    let digest = ResidentTable::digest_of("kxed.resident.tests.table", id.as_str());
    let key = ResidentKey {
        kind: 40_000 + u64::from(index),
        id,
    };
    let (instance, id_bytes) = table.try_reserve(8).expect("capacity");
    let (inbox, _receiver) = mpsc::channel(1);
    let slot_key = key.clone();
    table
        .insert_if_absent(
            slot_key,
            &digest,
            || true,
            move || {
                ResidentSlot::new(
                    inbox,
                    Arc::new(ShutdownSignal::default()),
                    Arc::new(Notify::new()),
                    Arc::new(OwnershipGuard::new()),
                    u64::from(index),
                    digest,
                    0,
                    Arc::new(OnceLock::new()),
                    instance,
                    id_bytes,
                )
            },
        )
        .expect("guard admits the slot");
    Installed { key, digest }
}

/// `install` 把序号编进 `kind`，因此 fence 与 kind 是同一个序号。
fn fence_of(installed: &Installed) -> u64 {
    installed.key.kind - 40_000
}

fn digests(batch: SweepBatch) -> HashSet<[u8; 16]> {
    batch
        .entries
        .into_iter()
        .map(|entry| entry.key_digest)
        .collect()
}

/// 快照生成后新装入的 slot 留待下一轮扫描，同一轮内对每个已快照 slot 至多采样一次。
#[test]
fn a_slot_installed_after_the_snapshot_waits_for_the_next_round() {
    let table = ResidentTable::new(32, 4_096);
    let early: HashSet<[u8; 16]> = (0..7).map(|index| install(&table, index).digest).collect();
    let first = table.sample_active(3);
    assert!(!first.completed);
    let mut visited = digests(first);

    let late: HashSet<[u8; 16]> = (10..14)
        .map(|index| install(&table, index).digest)
        .collect();
    loop {
        let batch = table.sample_active(3);
        let completed = batch.completed;
        for digest in digests(batch) {
            assert!(visited.insert(digest), "同一轮里同一个 slot 被采样了两次");
        }
        if completed {
            break;
        }
    }
    assert_eq!(visited, early);

    let mut next = HashSet::new();
    loop {
        let batch = table.sample_active(3);
        let completed = batch.completed;
        next.extend(digests(batch));
        if completed {
            break;
        }
    }
    assert_eq!(next, early.union(&late).copied().collect());
}

/// 整轮采样总数等于实体数且无重复，调用次数为 `ceil(n / limit)`，单次至多扫描 `limit` 条使整轮代价与 `n` 呈线性。
#[test]
fn one_round_samples_every_slot_exactly_once_at_a_bounded_cost_per_call() {
    let table = ResidentTable::new(128, 8_192);
    let expected: HashSet<[u8; 16]> = (0..64).map(|index| install(&table, index).digest).collect();
    let mut calls = 0;
    let mut total = 0;
    let mut visited = HashSet::new();
    loop {
        let batch = table.sample_active(8);
        calls += 1;
        assert!(batch.entries.len() <= 8);
        total += batch.entries.len();
        let completed = batch.completed;
        for digest in digests(batch) {
            assert!(visited.insert(digest), "同一轮里同一个 slot 被采样了两次");
        }
        if completed {
            break;
        }
        assert!(calls <= 64, "轮转没有收敛");
    }
    assert_eq!(total, 64);
    assert_eq!(calls, 8);
    assert_eq!(visited, expected);
}

/// 快照期间被停用的 slot 查不到就跳过，剩下的仍然在同一轮里被采完。
#[test]
fn slots_removed_during_a_round_are_skipped_without_stalling_the_rest() {
    let table = ResidentTable::new(64, 4_096);
    let installed: Vec<Installed> = (0..10).map(|index| install(&table, index)).collect();
    let first = table.sample_active(2);
    assert_eq!(first.entries.len(), 2);
    let mut visited = digests(first);

    let mut survivors = HashSet::new();
    for (index, item) in installed.iter().enumerate() {
        if index % 2 == 0 {
            table.remove_if_fence_matches(&item.key, &item.digest, fence_of(item));
        } else {
            survivors.insert(item.digest);
        }
    }
    loop {
        let batch = table.sample_active(2);
        let completed = batch.completed;
        visited.extend(digests(batch));
        if completed {
            break;
        }
    }
    assert!(survivors.is_subset(&visited));
    assert_eq!(survivors.len(), 5);
}

#[test]
fn a_new_round_revisits_every_slot_even_if_the_previous_one_never_finished() {
    let table = ResidentTable::new(16, 4_096);
    let expected: HashSet<[u8; 16]> = (0..7).map(|index| install(&table, index).digest).collect();
    assert!(!table.sample_active(3).completed);

    // 放置视图推进后需开启新一轮扫描以重检全部在册 slot。
    table.begin_sweep_round();
    let mut visited = HashSet::new();
    loop {
        let batch = table.sample_active(3);
        let completed = batch.completed;
        visited.extend(digests(batch));
        if completed {
            break;
        }
    }
    assert_eq!(visited, expected);
}

/// 视图每个 tick 都在变时，每次采样前都会开启新一轮；游标若回到环首，排在尾部的 slot 永远采不到。
#[test]
fn view_churn_between_samples_still_covers_every_slot_within_a_bounded_number_of_samples() {
    const LIMIT: usize = 256;
    let total = 2 * LIMIT + 1;
    let table = ResidentTable::new(total, 1 << 20);
    let expected: HashSet<[u8; 16]> = (0..total)
        .map(|index| install(&table, index as u16).digest)
        .collect();
    let bound = total.div_ceil(LIMIT) + 1;
    let mut visited = HashSet::new();
    for _ in 0..bound {
        table.begin_sweep_round();
        visited.extend(digests(table.sample_active(LIMIT)));
    }
    assert_eq!(
        visited.len(),
        expected.len(),
        "{bound} 次采样内有 slot 没被采到"
    );
    assert_eq!(visited, expected);
}

#[test]
fn removed_slots_do_not_stall_the_rotation() {
    let table = ResidentTable::new(16, 4_096);
    let old: Vec<Installed> = (0..3).map(|index| install(&table, index)).collect();
    assert_eq!(table.sample_active(2).entries.len(), 2);
    for installed in &old {
        table.remove_if_fence_matches(&installed.key, &installed.digest, fence_of(installed));
    }
    let fresh = install(&table, 9);

    // 本轮快照里只剩一条已经消失的记录：跳过它就把这一轮走完，不报错也不卡住。
    let rest = table.sample_active(8);
    assert!(rest.entries.is_empty());
    assert!(rest.completed);
    assert_eq!(
        digests(table.sample_active(8)),
        HashSet::from([fresh.digest])
    );
}

#[test]
fn a_completed_round_releases_its_snapshot_and_keeps_rotating() {
    let table = ResidentTable::new(16, 4_096);
    let expected: HashSet<[u8; 16]> = (0..4).map(|index| install(&table, index).digest).collect();
    assert!(!table.sample_active(3).completed);
    assert_eq!(table.sweep_snapshot_len(), 4);
    assert!(table.sample_active(3).completed);
    assert_eq!(table.sweep_snapshot_len(), 0, "走完一圈后须释放快照克隆");
    assert_eq!(digests(table.sample_active(8)), expected);
}

/// 提交点复核失败时既不装入槽位也不变动活跃计数，闭合 `route()` 判定与落表之间的挂起竞态窗口。
#[test]
fn a_rejecting_guard_neither_installs_a_slot_nor_moves_the_counter() {
    let table = ResidentTable::new(16, 4_096);
    let id = ResidentId::new("room-guard").expect("valid id");
    let digest = ResidentTable::digest_of("kxed.resident.tests.table", id.as_str());
    let key = ResidentKey { kind: 41_000, id };
    let (instance, id_bytes) = table.try_reserve(8).expect("capacity");
    let (inbox, _receiver) = mpsc::channel(1);
    let make = move || {
        ResidentSlot::new(
            inbox,
            Arc::new(ShutdownSignal::default()),
            Arc::new(Notify::new()),
            Arc::new(OwnershipGuard::new()),
            1,
            digest,
            0,
            Arc::new(OnceLock::new()),
            instance,
            id_bytes,
        )
    };

    assert!(
        table
            .insert_if_absent(key.clone(), &digest, || false, make)
            .is_none()
    );
    assert_eq!(table.active(), 0);
    assert!(table.get(&key, &digest).is_none());
}

fn reinstall(table: &Arc<ResidentTable>, key: &ResidentKey, digest: &[u8; 16]) -> bool {
    let Ok((instance, id_bytes)) = table.try_reserve(8) else {
        return false;
    };
    let (inbox, _receiver) = mpsc::channel(1);
    let slot_digest = *digest;
    table
        .insert_if_absent(
            key.clone(),
            digest,
            || true,
            move || {
                ResidentSlot::new(
                    inbox,
                    Arc::new(ShutdownSignal::default()),
                    Arc::new(Notify::new()),
                    Arc::new(OwnershipGuard::new()),
                    7,
                    slot_digest,
                    0,
                    Arc::new(OnceLock::new()),
                    instance,
                    id_bytes,
                )
            },
        )
        .is_some()
}

/// `activate` 立即失败时 `remove_if_fence_matches` 会与插入并发，两侧都在分片锁内改计数，
/// 避免 `active` 的减法越过加法造成无符号下溢。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_install_and_removal_never_wrap_the_active_counter() {
    let table = Arc::new(ResidentTable::new(16, 4_096));
    let id = ResidentId::new("room-race").expect("valid id");
    let digest = ResidentTable::digest_of("kxed.resident.tests.table", id.as_str());
    let key = ResidentKey { kind: 41_001, id };

    let workers: Vec<_> = (0..4)
        .map(|_| {
            let table = table.clone();
            let key = key.clone();
            tokio::spawn(async move {
                for _ in 0..2_000 {
                    reinstall(&table, &key, &digest);
                    assert!(table.active() <= 16, "active 环绕或越过容量上限");
                    table.remove_if_fence_matches(&key, &digest, 7);
                    assert!(table.active() <= 16, "active 环绕或越过容量上限");
                }
            })
        })
        .collect();
    for worker in workers {
        worker.await.expect("worker did not panic");
    }

    let expected = usize::from(table.get(&key, &digest).is_some());
    assert_eq!(table.active(), expected);
}
