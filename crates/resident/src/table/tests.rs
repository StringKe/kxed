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

fn digests(batch: Vec<ActiveEntry>) -> HashSet<[u8; 16]> {
    batch.into_iter().map(|entry| entry.key_digest).collect()
}

#[test]
fn bounded_sweep_rotates_until_every_slot_has_been_visited() {
    let table = ResidentTable::new(16, 4_096);
    let expected: HashSet<[u8; 16]> = (0..7).map(|index| install(&table, index).digest).collect();

    let mut visited = HashSet::new();
    for _ in 0..3 {
        let batch = table.sample_active(3);
        assert!(batch.len() <= 3);
        visited.extend(digests(batch));
    }
    assert_eq!(visited, expected, "三轮 limit=3 必须覆盖 7 个 slot");

    // 回绕后再次从头开始：又一轮完整覆盖。
    let mut again = HashSet::new();
    for _ in 0..3 {
        again.extend(digests(table.sample_active(3)));
    }
    assert_eq!(again, expected);
}

#[test]
fn sweep_cursor_beyond_the_shrunken_table_restarts_from_the_beginning() {
    let table = ResidentTable::new(16, 4_096);
    let old: Vec<Installed> = (0..3).map(|index| install(&table, index)).collect();
    assert_eq!(table.sample_active(2).len(), 2);
    // cursor 停在 2；此时旧 slot 全部收回，只剩一个新 slot，采样不能空转一轮。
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
