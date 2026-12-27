use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::jsonl::{AppendRequest, Ledger, StoredLine, WriterCommand};

pub(super) async fn run_write_loop(
    dir: PathBuf,
    group_window: Duration,
    max_group_items: usize,
    rotate_interval: Duration,
    mut rx: mpsc::Receiver<WriterCommand>,
    ledger: Arc<Mutex<Ledger>>,
) {
    let mut active: Option<(PathBuf, tokio::fs::File, tokio::time::Instant)> = None;
    let mut file_seq = 0_u64;

    let mut pending = None;
    while let Some(command) = match pending.take() {
        Some(cmd) => Some(cmd),
        None => rx.recv().await,
    } {
        match command {
            WriterCommand::RetireIfEmpty { path, done } => {
                let _ = done.send(retire_if_empty(&dir, &mut active, &ledger, &path).await);
            }
            WriterCommand::Compact { done } => {
                let _ = done.send(compact_segments(&dir, &mut active, &ledger).await);
            }
            WriterCommand::Append(first) => {
                let deadline = tokio::time::Instant::now() + group_window;
                let mut item_count = first.entries.len();
                let mut group = vec![first];

                while item_count < max_group_items {
                    match tokio::time::timeout_at(deadline, rx.recv()).await {
                        Ok(Some(WriterCommand::Append(req))) => {
                            item_count += req.entries.len();
                            group.push(req);
                        }
                        Ok(Some(other)) => {
                            pending = Some(other);
                            break;
                        }
                        Ok(None) | Err(_) => break,
                    }
                }

                flush_append_group(
                    &dir,
                    rotate_interval,
                    &mut active,
                    &mut file_seq,
                    &ledger,
                    group,
                )
                .await;
            }
        }
    }

    let _ = compact_segments(&dir, &mut active, &ledger).await;
}

async fn flush_append_group(
    dir: &Path,
    rotate_interval: Duration,
    active: &mut Option<(PathBuf, tokio::fs::File, tokio::time::Instant)>,
    file_seq: &mut u64,
    ledger: &Arc<Mutex<Ledger>>,
    group: Vec<AppendRequest>,
) {
    if active
        .as_ref()
        .is_some_and(|(_, _, t)| t.elapsed() >= rotate_interval)
    {
        *active = None;
    }

    let outcome = write_group(dir, active, file_seq, &group).await;
    let mut retired = None;
    if outcome.is_ok() {
        if let Some((path, _, _)) = active.as_ref() {
            let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
            let previous = guard.current.replace(path.clone()).filter(|p| p != path);
            let mut added = 0_usize;
            for req in &group {
                for (seq, payload, _) in &req.entries {
                    added += 1;
                    guard.pending_bytes = guard.pending_bytes.saturating_add(payload.len() as u64);
                    guard.pending.insert(*seq, payload.clone());
                    guard.owner.insert(*seq, path.clone());
                    guard
                        .outstanding
                        .entry(path.clone())
                        .or_default()
                        .insert(*seq);
                }
            }
            *guard.written_count.entry(path.clone()).or_default() += added;
            if let Some(prev) =
                previous.filter(|prev| guard.outstanding.get(prev).is_none_or(HashSet::is_empty))
            {
                guard.outstanding.remove(&prev);
                guard.written_count.remove(&prev);
                retired = Some(prev);
            }
        }
    } else {
        *active = None;
    }
    if let Some(prev) = retired {
        let _ = tokio::fs::remove_file(&prev).await;
    }
    for req in group {
        let _ = req.done.send(outcome.clone());
    }
}

async fn retire_if_empty(
    dir: &Path,
    active: &mut Option<(PathBuf, tokio::fs::File, tokio::time::Instant)>,
    ledger: &Arc<Mutex<Ledger>>,
    path: &Path,
) -> Result<(), String> {
    let should_remove = {
        let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
        let empty = guard.outstanding.get(path).is_some_and(HashSet::is_empty);
        if empty {
            if active.as_ref().is_some_and(|(p, _, _)| p == path) {
                *active = None;
            }
            if guard.current.as_deref() == Some(path) {
                guard.current = None;
            }
            guard.outstanding.remove(path);
            guard.written_count.remove(path);
        }
        empty
    };

    if should_remove {
        remove_file_if_exists(path).await?;
        sync_dir_best_effort(dir).await;
    }
    Ok(())
}

async fn compact_segments(
    dir: &Path,
    active: &mut Option<(PathBuf, tokio::fs::File, tokio::time::Instant)>,
    ledger: &Arc<Mutex<Ledger>>,
) -> Result<(), String> {
    *active = None;

    let (to_remove, to_rewrite) = {
        let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
        guard.current = None;
        let mut to_remove = Vec::new();
        let mut to_rewrite = Vec::new();
        let paths: Vec<PathBuf> = guard.outstanding.keys().cloned().collect();
        for path in paths {
            let seqs = guard.outstanding.get(&path).cloned().unwrap_or_default();
            if seqs.is_empty() {
                guard.outstanding.remove(&path);
                guard.written_count.remove(&path);
                to_remove.push(path);
                continue;
            }
            let written = guard.written_count.get(&path).copied().unwrap_or(0);
            if seqs.len() < written {
                let mut sorted: Vec<u64> = seqs.into_iter().collect();
                sorted.sort_unstable();
                let rows: Vec<_> = sorted
                    .into_iter()
                    .filter_map(|seq| guard.pending.get(&seq).map(|p| (seq, p.clone())))
                    .collect();
                to_rewrite.push((path, rows));
            }
        }
        (to_remove, to_rewrite)
    };

    let mut dir_changed = false;
    for path in to_remove {
        remove_file_if_exists(&path).await?;
        dir_changed = true;
    }
    for (path, rows) in to_rewrite {
        if rows.is_empty() {
            remove_file_if_exists(&path).await?;
            let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
            guard.outstanding.remove(&path);
            guard.written_count.remove(&path);
            dir_changed = true;
            continue;
        }
        let rewritten_count = rows.len();
        rewrite_segment_atomic(
            &path,
            &rows,
            #[cfg(test)]
            None,
        )
        .await?;
        let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
        if guard.outstanding.contains_key(&path) {
            guard.written_count.insert(path, rewritten_count);
        }
        dir_changed = true;
    }
    if dir_changed {
        sync_dir_best_effort(dir).await;
    }
    Ok(())
}

struct TempFileGuard(Option<PathBuf>);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
fn check_fail(at: Option<&str>, step: &str, msg: &str) -> Result<(), String> {
    (at != Some(step))
        .then_some(())
        .ok_or_else(|| format!("{msg}: injected failure"))
}

fn io_err(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("{action} `{}`: {error}", path.display())
}

pub(super) async fn rewrite_segment_atomic(
    path: &Path,
    rows: &[(u64, String)],
    #[cfg(test)] fail_stage: Option<&str>,
) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let mut bytes = Vec::new();
    for (seq, payload) in rows {
        let row = StoredLine {
            seq: *seq,
            payload: payload.clone(),
        };
        serde_json::to_writer(&mut bytes, &row)
            .map_err(|error| format!("serialize compacted spool line: {error}"))?;
        bytes.push(b'\n');
    }
    let mut guard = TempFileGuard(None);
    {
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)
            .await
            .map_err(|e| io_err("open compact temp", &tmp, e))?;
        guard.0 = Some(tmp.clone());
        #[cfg(test)]
        check_fail(fail_stage, "write", "write compact temp")?;
        file.write_all(&bytes)
            .await
            .map_err(|e| io_err("write compact temp", &tmp, e))?;
        #[cfg(test)]
        check_fail(fail_stage, "flush", "flush compact temp")?;
        file.flush()
            .await
            .map_err(|e| io_err("flush compact temp", &tmp, e))?;
        #[cfg(test)]
        check_fail(fail_stage, "sync", "sync compact temp")?;
        file.sync_data()
            .await
            .map_err(|e| io_err("sync compact temp", &tmp, e))?;
    }
    #[cfg(test)]
    check_fail(fail_stage, "rename", "replace compacted spool")?;
    tokio::fs::rename(&tmp, path)
        .await
        .map_err(|e| io_err("replace compacted spool", path, e))?;
    guard.0 = None;
    Ok(())
}

async fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(io_err("remove settled spool", path, error));
    }
    Ok(())
}

async fn sync_dir_best_effort(dir: &Path) {
    if let Ok(handle) = tokio::fs::File::open(dir).await {
        let _ = handle.sync_all().await;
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
            .map_err(|e| io_err("open", &path, e))?;
        *active = Some((path, handle, tokio::time::Instant::now()));
    }

    let Some((path, handle, _)) = active.as_mut() else {
        return Err("spool file not open".to_owned());
    };
    let bytes: Vec<u8> = group
        .iter()
        .flat_map(|req| req.entries.iter().flat_map(|(_, _, line)| line))
        .copied()
        .collect();
    handle
        .write_all(&bytes)
        .await
        .map_err(|e| io_err("write", path, e))?;
    handle
        .sync_data()
        .await
        .map_err(|e| io_err("sync", path, e))
}
