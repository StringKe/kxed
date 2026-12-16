use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use super::jsonl_writer::run_write_loop;
use super::{DiskSpoolOptions, DiskSpoolRecord};

#[derive(Serialize, Deserialize)]
struct StoredLine {
    seq: u64,
    payload: String,
}

pub(super) struct AppendRequest {
    pub(super) entries: Vec<(u64, String, Vec<u8>)>,
    pub(super) done: oneshot::Sender<Result<(), String>>,
}

#[derive(Default)]
pub(super) struct Ledger {
    pub(super) pending: BTreeMap<u64, String>,
    pub(super) pending_bytes: u64,
    pub(super) owner: HashMap<u64, PathBuf>,
    pub(super) outstanding: HashMap<PathBuf, HashSet<u64>>,
    pub(super) current: Option<PathBuf>,
}

/// 启动打开 JSONL Spool 目录时的恢复统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JsonlRecoveryReport {
    pub recovered_items: u64,
    pub corrupted_lines: u64,
    pub recovered_files: usize,
}

/// Group-commit JSONL 磁盘 Spool：合并短窗口写入一次 `sync_data`，轮换后按条销账并自动清理旧段文件。
#[derive(Clone)]
pub struct JsonlDiskSpool {
    tx: mpsc::Sender<AppendRequest>,
    ledger: Arc<Mutex<Ledger>>,
    next_seq: Arc<AtomicU64>,
    corrupted_lines: Arc<AtomicU64>,
}

impl JsonlDiskSpool {
    pub async fn open(options: &DiskSpoolOptions) -> Result<(Self, JsonlRecoveryReport), String> {
        tokio::fs::create_dir_all(&options.dir)
            .await
            .map_err(|error| format!("create spool dir `{}`: {error}", options.dir.display()))?;

        let mut ledger = Ledger::default();
        let mut max_seq = 0_u64;
        let mut report = JsonlRecoveryReport::default();
        recover_dir(&options.dir, &mut ledger, &mut max_seq, &mut report).await?;

        let (tx, rx) = mpsc::channel(4_096);
        let ledger = Arc::new(Mutex::new(ledger));
        let next_seq = Arc::new(AtomicU64::new(max_seq.saturating_add(1)));
        let corrupted_lines = Arc::new(AtomicU64::new(report.corrupted_lines));

        tokio::spawn(run_write_loop(
            options.dir.clone(),
            options.group_commit_window,
            options.max_group_items,
            options.rotate_interval,
            rx,
            Arc::clone(&ledger),
        ));

        Ok((
            Self {
                tx,
                ledger,
                next_seq,
                corrupted_lines,
            },
            report,
        ))
    }

    /// 批量追加记录并在 `sync_data` 落盘后返回各条分配的 `seq`。
    pub async fn append_batch(&self, payloads: Vec<String>) -> Result<Vec<u64>, String> {
        if payloads.is_empty() {
            return Ok(Vec::new());
        }
        let mut entries = Vec::with_capacity(payloads.len());
        let mut seqs = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
            let mut line = serde_json::to_vec(&StoredLine {
                seq,
                payload: payload.clone(),
            })
            .map_err(|error| format!("serialize spool line: {error}"))?;
            line.push(b'\n');
            seqs.push(seq);
            entries.push((seq, payload, line));
        }

        let (done, wait) = oneshot::channel();
        self.tx
            .send(AppendRequest { entries, done })
            .await
            .map_err(|_| "disk spool writer task exited".to_owned())?;
        wait.await
            .map_err(|_| "disk spool writer task dropped reply".to_owned())??;
        Ok(seqs)
    }

    /// 按 `seq` 升序取出待投递批次，受条数与字节双上限约束（至少取一条）。
    pub fn peek_batch(&self, max_items: usize, max_bytes: usize) -> Vec<DiskSpoolRecord> {
        let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        let mut batch = Vec::new();
        let mut bytes = 0_usize;
        for (&seq, payload) in &ledger.pending {
            if batch.len() >= max_items {
                break;
            }
            let len = payload.len();
            if !batch.is_empty() && bytes.saturating_add(len) > max_bytes {
                break;
            }
            bytes = bytes.saturating_add(len);
            batch.push(DiskSpoolRecord {
                seq,
                payload: payload.clone(),
                payload_bytes: len,
            });
        }
        batch
    }

    /// 按 `seq` 销账，并删除已轮换且所有记录均已核销的历史段文件。
    pub async fn settle(&self, seqs: &[u64]) -> Result<(), String> {
        let finished = {
            let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
            let mut touched = HashSet::new();
            for &seq in seqs {
                if let Some(payload) = ledger.pending.remove(&seq) {
                    ledger.pending_bytes =
                        ledger.pending_bytes.saturating_sub(payload.len() as u64);
                }
                if let Some(path) = ledger.owner.remove(&seq) {
                    if let Some(outstanding) = ledger.outstanding.get_mut(&path) {
                        outstanding.remove(&seq);
                    }
                    touched.insert(path);
                }
            }
            let current = ledger.current.clone();
            let finished: Vec<PathBuf> = touched
                .into_iter()
                .filter(|path| {
                    Some(path) != current.as_ref()
                        && ledger.outstanding.get(path).is_some_and(HashSet::is_empty)
                })
                .collect();
            for path in &finished {
                ledger.outstanding.remove(path);
            }
            finished
        };

        for path in finished {
            if let Err(error) = tokio::fs::remove_file(&path).await {
                if error.kind() != std::io::ErrorKind::NotFound {
                    return Err(format!(
                        "remove settled spool `{}`: {error}",
                        path.display()
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn pending_items(&self) -> u64 {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .len() as u64
    }

    pub fn pending_bytes(&self) -> u64 {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_bytes
    }

    pub fn corrupted_lines(&self) -> u64 {
        self.corrupted_lines.load(Ordering::Relaxed)
    }
}

async fn recover_dir(
    dir: &Path,
    ledger: &mut Ledger,
    max_seq: &mut u64,
    report: &mut JsonlRecoveryReport,
) -> Result<(), String> {
    let mut entries = tokio::fs::read_dir(dir)
        .await
        .map_err(|error| format!("read spool dir `{}`: {error}", dir.display()))?;
    let mut files = Vec::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|error| format!("iterate spool dir `{}`: {error}", dir.display()))?
    {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            files.push(path);
        }
    }
    files.sort();

    for path in files {
        let content = tokio::fs::read_to_string(&path)
            .await
            .map_err(|error| format!("read spool file `{}`: {error}", path.display()))?;
        let mut file_seqs = HashSet::new();
        for line in content.lines().filter(|line| !line.trim().is_empty()) {
            match serde_json::from_str::<StoredLine>(line) {
                Ok(parsed) => {
                    *max_seq = (*max_seq).max(parsed.seq);
                    ledger.pending_bytes = ledger
                        .pending_bytes
                        .saturating_add(parsed.payload.len() as u64);
                    ledger.pending.insert(parsed.seq, parsed.payload);
                    ledger.owner.insert(parsed.seq, path.clone());
                    file_seqs.insert(parsed.seq);
                    report.recovered_items += 1;
                }
                Err(_) => {
                    report.corrupted_lines += 1;
                }
            }
        }
        if file_seqs.is_empty() {
            let _ = tokio::fs::remove_file(&path).await;
        } else {
            ledger.outstanding.insert(path, file_seqs);
            report.recovered_files += 1;
        }
    }
    Ok(())
}
