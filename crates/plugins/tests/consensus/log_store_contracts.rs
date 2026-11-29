use kxed_plugins::consensus::testing::{log_store_contract_tests, MemoryLogStore};
use kxed_plugins::consensus::{FileWalLogStore, LogEntry, LogId, LogStore, Snapshot, VoteState};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use tempfile::TempDir;

#[test]
fn memory_log_store_passes_contract_suite() {
    log_store_contract_tests::run_all(MemoryLogStore::new);
}

#[test]
fn file_wal_log_store_passes_contract_and_persistence_suite() {
    log_store_contract_tests::run_all(|| {
        let dir = TempDir::new().unwrap();
        // Keep TempDir alive for the test closure by opening in a unique subdir under temp_dir.
        let path = dir.keep();
        FileWalLogStore::open(path).unwrap()
    });

    let dir = TempDir::new().unwrap();
    log_store_contract_tests::run_persistence(|| FileWalLogStore::open(dir.path()).unwrap());
}

#[test]
fn file_wal_recovers_from_partial_and_corrupted_tail_frames() {
    let dir = TempDir::new().unwrap();
    let wal_path;
    {
        let store = FileWalLogStore::open(dir.path()).unwrap();
        wal_path = store.wal_path();
        store.save_vote(VoteState::new(2, Some(1))).unwrap();
        store
            .append_batch(&[
                LogEntry::normal(1, 1, b"alpha".to_vec(), None),
                LogEntry::normal(2, 1, b"beta".to_vec(), None),
            ])
            .unwrap();
        store
            .append_batch(&[LogEntry::normal(3, 2, b"gamma".to_vec(), None)])
            .unwrap();
        store.flush().unwrap();
    }

    // 1. 在 WAL 尾部模拟崩溃半写帧（仅有魔数与部分头/载荷，无完整校验和）。
    let valid_len = std::fs::metadata(&wal_path).unwrap().len();
    {
        let mut f = OpenOptions::new().append(true).open(&wal_path).unwrap();
        f.write_all(b"KWAL\x01\x01\x64\x00\x00\x00partial-bytes")
            .unwrap();
        f.sync_data().unwrap();
    }

    {
        let recovered = FileWalLogStore::open(dir.path()).unwrap();
        assert_eq!(recovered.last_log_id().unwrap(), LogId::new(2, 3));
        assert_eq!(recovered.read_range(1, 4).unwrap().len(), 3);
        assert_eq!(std::fs::metadata(&wal_path).unwrap().len(), valid_len);

        // 恢复后继续追加新条目
        recovered
            .append_batch(&[LogEntry::normal(4, 2, b"delta".to_vec(), None)])
            .unwrap();
    }

    // 2. 破坏最后一条帧的最后一个字节（校验和损坏），验证打开时自动截断回退到 index 3。
    {
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&wal_path)
            .unwrap();
        let len = f.metadata().unwrap().len();
        f.seek(SeekFrom::Start(len - 1)).unwrap();
        let mut last = [0u8; 1];
        f.read_exact(&mut last).unwrap();
        last[0] ^= 0xFF;
        f.seek(SeekFrom::Start(len - 1)).unwrap();
        f.write_all(&last).unwrap();
        f.sync_data().unwrap();
    }

    let recovered_again = FileWalLogStore::open(dir.path()).unwrap();
    assert_eq!(
        recovered_again.read_vote().unwrap(),
        VoteState::new(2, Some(1))
    );
    assert_eq!(recovered_again.last_log_id().unwrap(), LogId::new(2, 3));
    assert_eq!(recovered_again.read_range(1, 5).unwrap().len(), 3);
}

#[test]
fn file_wal_compaction_preserves_state_across_reopen() {
    let dir = TempDir::new().unwrap();
    {
        // 使用极小压缩阈值强制触发 WAL 重写压缩
        let store = FileWalLogStore::open_with_compact_threshold(dir.path(), 64).unwrap();
        let entries: Vec<LogEntry> = (1..=20)
            .map(|i| LogEntry::normal(i, 1, vec![b'x'; 32], None))
            .collect();
        store.append_batch(&entries).unwrap();
        let snap = Snapshot::build(15, 1, b"snap-15".to_vec());
        store.save_snapshot(&snap).unwrap();
        store.purge_up_to(15, 1).unwrap();
        store.flush().unwrap();
    }

    let reopened = FileWalLogStore::open(dir.path()).unwrap();
    assert_eq!(reopened.first_log_index().unwrap(), 16);
    assert_eq!(reopened.last_log_id().unwrap(), LogId::new(1, 20));
    assert_eq!(reopened.entry_term(15).unwrap(), Some(1));
    assert_eq!(reopened.read_range(16, 21).unwrap().len(), 5);
    let snap = reopened.load_snapshot().unwrap().unwrap();
    assert_eq!(snap.meta.last_included_index, 15);
    assert_eq!(snap.data, b"snap-15");
}
