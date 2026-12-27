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

    while let Some(command) = rx.recv().await {
        match command {
            WriterCommand::RetireIfEmpty { path, done } => {
                let res = retire_if_empty(&dir, &mut active, &ledger, &path).await;
                let _ = done.send(res);
            }
            WriterCommand::Compact { done } => {
                let res = compact_segments(&dir, &mut active, &ledger).await;
                let _ = done.send(res);
            }
            WriterCommand::Append(first) => {
                let deadline = tokio::time::Instant::now() + group_window;
                let mut item_count = first.entries.len();
                let mut group = vec![first];
                let mut deferred: Option<WriterCommand> = None;

                while item_count < max_group_items {
                    match tokio::time::timeout_at(deadline, rx.recv()).await {
                        Ok(Some(WriterCommand::Append(req))) => {
                            item_count += req.entries.len();
                            group.push(req);
                        }
                        Ok(Some(other)) => {
                            deferred = Some(other);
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

                if let Some(other) = deferred {
                    match other {
                        WriterCommand::RetireIfEmpty { path, done } => {
                            let res = retire_if_empty(&dir, &mut active, &ledger, &path).await;
                            let _ = done.send(res);
                        }
                        WriterCommand::Compact { done } => {
                            let res = compact_segments(&dir, &mut active, &ledger).await;
                            let _ = done.send(res);
                        }
                        WriterCommand::Append(_) => {}
                    }
                }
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
        .is_some_and(|(_, _, opened)| opened.elapsed() >= rotate_interval)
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
        if guard.outstanding.get(path).is_some_and(HashSet::is_empty) {
            if active.as_ref().is_some_and(|(p, _, _)| p == path) {
                *active = None;
            }
            if guard.current.as_deref() == Some(path) {
                guard.current = None;
            }
            guard.outstanding.remove(path);
            guard.written_count.remove(path);
            true
        } else {
            false
        }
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
                let mut rows = Vec::with_capacity(sorted.len());
                for seq in sorted {
                    if let Some(payload) = guard.pending.get(&seq) {
                        rows.push((seq, payload.clone()));
                    }
                }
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
        rewrite_segment_atomic(&path, &rows).await?;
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

async fn rewrite_segment_atomic(path: &Path, rows: &[(u64, String)]) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let mut bytes = Vec::new();
    for (seq, payload) in rows {
        let line = serde_json::to_vec(&StoredLine {
            seq: *seq,
            payload: payload.clone(),
        })
        .map_err(|error| format!("serialize compacted spool line: {error}"))?;
        bytes.extend_from_slice(&line);
        bytes.push(b'\n');
    }
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)
        .await
        .map_err(|error| format!("open compact temp `{}`: {error}", tmp.display()))?;
    file.write_all(&bytes)
        .await
        .map_err(|error| format!("write compact temp `{}`: {error}", tmp.display()))?;
    file.sync_data()
        .await
        .map_err(|error| format!("sync compact temp `{}`: {error}", tmp.display()))?;
    drop(file);
    tokio::fs::rename(&tmp, path)
        .await
        .map_err(|error| format!("replace compacted spool `{}`: {error}", path.display()))
}

async fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!(
            "remove settled spool `{}`: {error}",
            path.display()
        ));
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
