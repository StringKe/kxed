//! 差分 sweep 的轮转合同：有界采样必须在若干轮内覆盖全部 slot，
//! 否则超出 limit 的 slot 永远不会被主动回收。

use super::*;
use std::collections::HashSet;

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
    table.insert_if_absent(slot_key, &digest, move || {
        ResidentSlot::new(
            inbox,
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
            u64::from(index),
            digest,
            0,
            instance,
            id_bytes,
        )
    });
    Installed { key, digest }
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

#[test]
fn rotation_still_covers_slots_that_were_installed_after_it_started() {
    let table = ResidentTable::new(32, 4_096);
    let early: HashSet<[u8; 16]> = (0..7).map(|index| install(&table, index).digest).collect();
    let first = table.sample_active(3);
    assert!(!first.completed);
    let mut visited = digests(first);

    // 采样之间插入新 slot：`HashMap` 的桶序因此改变，位置游标会漏掉一批，
    // 代际标记不会——本轮里每条记录都必须恰好被采到一次。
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
    assert_eq!(visited, early.union(&late).copied().collect());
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

#[test]
fn removed_slots_do_not_stall_the_rotation() {
    let table = ResidentTable::new(16, 4_096);
    let old: Vec<Installed> = (0..3).map(|index| install(&table, index)).collect();
    assert_eq!(table.sample_active(2).entries.len(), 2);
    for installed in &old {
        table.remove_if_fence_matches(
            &installed.key,
            &installed.digest,
            u64::from(installed.key.kind - 40_000),
        );
    }
    let fresh = install(&table, 9);
    assert_eq!(
        digests(table.sample_active(8)),
        HashSet::from([fresh.digest])
    );
}
