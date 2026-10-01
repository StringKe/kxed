//! 差分 sweep 的轮转合同：有界采样必须在若干轮内覆盖全部 slot，
//! 否则超出 limit 的 slot 永远不会被主动回收。

use super::*;
use crate::ownership::OwnershipGuard;
use crate::ResidentId;
use std::collections::HashSet;
use std::sync::OnceLock;
use tokio::sync::{mpsc, Notify};

struct Installed {
    key: ResidentKey,
    digest: [u8; 16],
}

fn install(table: &ResidentTable, index: u16) -> Installed {
    let id = ResidentId::new(format!("room-{index}")).expect("valid id");
    let digest = ResidentTable::digest_of("kxed.resident.tests.table", id.as_str());
    let key = ResidentKey {
        kind: 40_000 + index,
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
    u64::from(installed.key.kind - 40_000)
}

fn digests(batch: SweepBatch) -> HashSet<[u8; 16]> {
    batch
        .entries
        .into_iter()
        .map(|entry| entry.key_digest)
        .collect()
}

#[test]
fn bounded_sweep_rotates_until_every_slot_has_been_visited() {
    let table = ResidentTable::new(16, 4_096);
    let expected: HashSet<[u8; 16]> = (0..7).map(|index| install(&table, index).digest).collect();

    let mut visited = HashSet::new();
    let mut completed = false;
    for _ in 0..3 {
        let batch = table.sample_active(3);
        assert!(batch.entries.len() <= 3);
        completed = batch.completed;
        visited.extend(digests(batch));
    }
    assert_eq!(visited, expected, "三轮 limit=3 必须覆盖 7 个 slot");
    assert!(completed, "覆盖完最后一条时必须报告本轮完成");

    // 回绕后再次从头开始：又一轮完整覆盖。
    let mut again = HashSet::new();
    for _ in 0..3 {
        again.extend(digests(table.sample_active(3)));
    }
    assert_eq!(again, expected);
}

/// 计划快照之后新装的 slot 本轮不采，下一轮才轮到——这是把整轮代价压到 O(n)
/// 的代价，也是 `sample_active` 的 rustdoc 写明的合同。同一轮里绝不重复采样。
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

/// 整轮的总采样条数恰好等于实体数且互不重复，调用次数是 ceil(n/limit)：每次
/// 调用只走 `limit` 条，整轮总代价因此线性于 n，不是每次都重扫全表。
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

    // 视图变化：上一轮的覆盖结论按旧候选集做出，必须整轮重来。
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
    assert_eq!(table.sweep_snapshot_len(), 0, "走完一圈后不再持有 key 克隆");
    assert_eq!(digests(table.sample_active(8)), expected);
}

/// 提交点复核失败时既不装 slot 也不动计数：`route()` 的冷激活路径靠这条把
/// 「判定之后、插入之前被挂起」的窗口堵死。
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

    assert!(table
        .insert_if_absent(key.clone(), &digest, || false, make)
        .is_none());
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

/// activate 秒失败时 `remove_if_fence_matches` 会与还没记完账的 inserter 并
/// 发。计数留在锁外时 `fetch_sub` 可以先于 `fetch_add`，`active` 从 0 环绕成
/// `usize::MAX`，此后租约永不续约、该进程所有 Resident 调用永久 Unavailable。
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
