use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::jsonl::{AppendRequest, Ledger};

pub(super) async fn run_write_loop(
    dir: PathBuf,
    group_window: Duration,
    max_group_items: usize,
    rotate_interval: Duration,
    mut rx: mpsc::Receiver<AppendRequest>,
    ledger: Arc<Mutex<Ledger>>,
) {
    let mut active: Option<(PathBuf, tokio::fs::File, tokio::time::Instant)> = None;
    let mut file_seq = 0_u64;

    while let Some(first) = rx.recv().await {
        let deadline = tokio::time::Instant::now() + group_window;
        let mut item_count = first.entries.len();
        let mut group = vec![first];

        while item_count < max_group_items {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(req)) => {
                    item_count += req.entries.len();
                    group.push(req);
                }
                Ok(None) | Err(_) => break,
            }
        }

        if active
            .as_ref()
            .is_some_and(|(_, _, opened)| opened.elapsed() >= rotate_interval)
        {
            active = None;
        }

        let outcome = write_group(&dir, &mut active, &mut file_seq, &group).await;
        let mut retired = None;

        if outcome.is_ok() {
            if let Some((path, _, _)) = &active {
                let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
                let previous = guard.current.replace(path.clone()).filter(|p| p != path);
                for req in &group {
                    for (seq, payload, _) in &req.entries {
                        guard.pending_bytes =
                            guard.pending_bytes.saturating_add(payload.len() as u64);
                        guard.pending.insert(*seq, payload.clone());
                        guard.owner.insert(*seq, path.clone());
                        guard
                            .outstanding
                            .entry(path.clone())
                            .or_default()
                            .insert(*seq);
                    }
                }
                if let Some(prev) = previous
                    .filter(|prev| guard.outstanding.get(prev).is_none_or(HashSet::is_empty))
                {
                    guard.outstanding.remove(&prev);
                    retired = Some(prev);
                }
            }
        } else {
            active = None;
        }

        if let Some(prev) = retired {
            let _ = tokio::fs::remove_file(&prev).await;
        }

        for req in group {
            let _ = req.done.send(outcome.clone());
        }
    }
}

async fn write_group(
    dir: &Path,
    active: &mut Option<(PathBuf, tokio::fs::File, tokio::time::Instant)>,
    file_seq: &mut u64,
    group: &[AppendRequest],
) -> Result<(), String> {
    if active.is_none() {
        *file_seq = file_seq.saturating_add(1);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = dir.join(format!("spool-{ts:020}-{file_seq:06}.jsonl"));
        let handle = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .await
            .map_err(|error| format!("open `{}`: {error}", path.display()))?;
        *active = Some((path, handle, tokio::time::Instant::now()));
    }

    let Some((path, handle, _)) = active.as_mut() else {
        return Err("spool file not open".to_owned());
    };
    let mut bytes = Vec::new();
    for req in group {
        for (_, _, line) in &req.entries {
            bytes.extend_from_slice(line);
        }
    }
    handle
        .write_all(&bytes)
        .await
        .map_err(|error| format!("write `{}`: {error}", path.display()))?;
    handle
        .sync_data()
        .await
        .map_err(|error| format!("sync `{}`: {error}", path.display()))
}
