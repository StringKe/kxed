use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncBufReadExt;
use tokio::sync::{mpsc, oneshot};

use super::jsonl_writer::run_write_loop;
use super::{DiskSpoolOptions, DiskSpoolRecord};

#[derive(Serialize, Deserialize)]
pub(super) struct StoredLine {
    pub(super) seq: u64,
    pub(super) payload: String,
}

pub(super) struct AppendRequest {
    pub(super) entries: Vec<(u64, String, Vec<u8>)>,
    pub(super) done: oneshot::Sender<Result<(), String>>,
}

pub(super) enum WriterCommand {
    Append(AppendRequest),
    RetireIfEmpty {
        path: PathBuf,
        done: oneshot::Sender<Result<(), String>>,
    },
    Compact {
        done: oneshot::Sender<Result<(), String>>,
    },
}

#[derive(Default)]
pub(super) struct Ledger {
    pub(super) pending: BTreeMap<u64, String>,
    pub(super) pending_bytes: u64,
    pub(super) owner: HashMap<u64, PathBuf>,
    pub(super) outstanding: HashMap<PathBuf, HashSet<u64>>,
    pub(super) written_count: HashMap<PathBuf, usize>,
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
    tx: mpsc::Sender<WriterCommand>,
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
            .send(WriterCommand::Append(AppendRequest { entries, done }))
            .await
            .map_err(|_| "disk spool writer task exited".to_owned())?;
        wait.await
            .map_err(|_| "disk spool writer task dropped reply".to_owned())??;
        Ok(seqs)
    }

    /// 按 `seq` 升序取出待投递批次，受条数与字节双上限约束（至少取一条）。
    pub fn peek_batch(&self, max_items: usize, max_bytes: usize) -> Vec<DiskSpoolRecord> {
        self.peek_batch_excluding(max_items, max_bytes, &HashSet::new())
    }

    pub(super) fn peek_batch_excluding(
        &self,
        max_items: usize,
        max_bytes: usize,
        excluded: &HashSet<u64>,
    ) -> Vec<DiskSpoolRecord> {
        let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        let mut batch = Vec::new();
        let mut bytes = 0_usize;
        for (&seq, payload) in &ledger.pending {
            if excluded.contains(&seq) {
                continue;
            }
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

    /// 按 `seq` 销账，并清理所有记录均已核销的段文件（包括已全部确认的当前活动段）。
    pub async fn settle(&self, seqs: &[u64]) -> Result<(), String> {
        let (finished_retired, empty_current) = {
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
            let mut finished_retired = Vec::new();
            let mut empty_current = None;
            for path in touched {
                if !ledger.outstanding.get(&path).is_some_and(HashSet::is_empty) {
                    continue;
                }
                if Some(&path) == current.as_ref() {
                    empty_current = Some(path);
                } else {
                    ledger.outstanding.remove(&path);
                    ledger.written_count.remove(&path);
                    finished_retired.push(path);
                }
            }
            (finished_retired, empty_current)
        };

        for path in finished_retired {
            if let Err(error) = tokio::fs::remove_file(&path).await
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!(
                    "remove settled spool `{}`: {error}",
                    path.display()
                ));
            }
        }

        if let Some(path) = empty_current {
            let (done, wait) = oneshot::channel();
            if self
                .tx
                .send(WriterCommand::RetireIfEmpty { path, done })
                .await
                .is_ok()
            {
                wait.await
                    .map_err(|_| "disk spool writer task dropped retire reply".to_owned())??;
            }
        }
        Ok(())
    }

    /// 正常停机时安全清理已全部核销的活动段，并将部分核销段原子压缩为仅保留未结清记录。
    pub async fn compact(&self) -> Result<(), String> {
        let (done, wait) = oneshot::channel();
        self.tx
            .send(WriterCommand::Compact { done })
            .await
            .map_err(|_| "disk spool writer task exited".to_owned())?;
        wait.await
            .map_err(|_| "disk spool writer task dropped compact reply".to_owned())?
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
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".jsonl.tmp"))
        {
            let _ = tokio::fs::remove_file(&path).await;
            continue;
        }
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            files.push(path);
        }
    }
    files.sort();

    let mut line = String::new();
    for path in files {
        recover_segment_file(path, &mut line, ledger, max_seq, report).await?;
    }
    Ok(())
}

async fn recover_segment_file(
    path: PathBuf,
    line: &mut String,
    ledger: &mut Ledger,
    max_seq: &mut u64,
    report: &mut JsonlRecoveryReport,
) -> Result<(), String> {
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|error| format!("read spool file `{}`: {error}", path.display()))?;
    let mut reader = tokio::io::BufReader::with_capacity(64 * 1024, file);
    let mut file_seqs = HashSet::new();
    let mut total_lines = 0_usize;

    loop {
        line.clear();
        match reader.read_line(line).await {
            Ok(0) => break,
            Ok(_) => {
                if line.trim().is_empty() {
                    continue;
                }
                total_lines += 1;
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
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                total_lines += 1;
                report.corrupted_lines += 1;
            }
            Err(error) => {
                return Err(format!("read spool file `{}`: {error}", path.display()));
            }
        }
    }

    if file_seqs.is_empty() {
        let _ = tokio::fs::remove_file(&path).await;
    } else {
        ledger.written_count.insert(path.clone(), total_lines);
        ledger.outstanding.insert(path, file_seqs);
        report.recovered_files += 1;
    }
    Ok(())
}
