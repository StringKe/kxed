//! 以文件模拟业务存储：每个实体一行 `<fence> <value>`，写入按 fence 做
//! compare-and-set。被接管过的旧 owner 带着更小的 fence 迟到写入时被拒绝，
//! 存储值因此不会回退——这是 `RESIDENT.md` 第 7 节里的「最后一道防线」。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static RELEASE: (Mutex<BTreeSet<String>>, Condvar) = (Mutex::new(BTreeSet::new()), Condvar::new());
static DISPATCHED: AtomicU64 = AtomicU64::new(0);
static ENTERED: AtomicU64 = AtomicU64::new(0);
static REJECTED: AtomicU64 = AtomicU64::new(0);

pub(super) fn install(root: PathBuf) -> std::io::Result<()> {
    std::fs::create_dir_all(&root)?;
    let _ = ROOT.set(root);
    Ok(())
}

fn path(id: &str) -> PathBuf {
    ROOT.get()
        .expect("KXED_BENCH_RESIDENT_STORE is installed before the App starts")
        .join(id)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Record {
    pub fence: u64,
    pub value: u64,
}

pub(super) fn read(id: &str) -> Result<Record, String> {
    match std::fs::read_to_string(path(id)) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Record::default()),
        Err(error) => Err(error.to_string()),
    }
}

fn parse(text: &str) -> Result<Record, String> {
    let mut parts = text.split_whitespace();
    let fence = field(parts.next(), "fence")?;
    let value = field(parts.next(), "value")?;
    Ok(Record { fence, value })
}

fn field(raw: Option<&str>, name: &str) -> Result<u64, String> {
    raw.ok_or_else(|| format!("store record is missing {name}"))?
        .parse::<u64>()
        .map_err(|error| format!("store {name}: {error}"))
}

/// 只有 fence 不小于存储里已记录的 fence 才允许覆盖。同一个 owner 在同一次
/// 激活里反复写入用的是同一个 fence，所以相等必须放行；严格小于才是「被接管
/// 之后的迟到写入」，拒绝、计数并返回 `Ok(false)`。
pub(super) fn commit(id: &str, fence: u64, value: u64) -> Result<bool, String> {
    Ok(compare_and_set(id, fence, |_| value)?.is_some())
}

/// `activate` 的 fencing 写：比较 fence、只抬 fence、返回存储值在同一把锁内完成。
/// 读若早于抬 fence，前任在两者之间提交的写入会被新 owner 用旧值覆盖。
pub(super) fn fence_and_read(id: &str, fence: u64) -> Result<Option<u64>, String> {
    compare_and_set(id, fence, |current| current)
}

fn compare_and_set(
    id: &str,
    fence: u64,
    next: impl FnOnce(u64) -> u64,
) -> Result<Option<u64>, String> {
    let text = |error: std::io::Error| error.to_string();
    // 多个进程共享同一目录，读、比较、写必须在同一把文件锁内完成，否则迟到写入能让 fence 回退。
    let lock = std::fs::File::create(path(&format!("{id}.lock"))).map_err(text)?;
    lock.lock().map_err(text)?;
    let current = read(id)?;
    if fence < current.fence {
        REJECTED.fetch_add(1, Ordering::Relaxed);
        return Ok(None);
    }
    let value = next(current.value);
    // 先写临时文件再 rename，不加锁的 `read` 只会看到完整的旧值或新值。
    let staging = path(&format!("{id}.{}.staging", std::process::id()));
    std::fs::write(&staging, format!("{fence} {value}")).map_err(text)?;
    std::fs::rename(&staging, path(id)).map_err(text)?;
    Ok(Some(value))
}

/// 慢调用的闸门：一直阻塞到 orchestrator 经 `POST /release/{id}` 放行，或者到达
/// 硬上限。放行走进程内信号而不是共享目录里的文件，NFS 的负向 lookup 缓存会让
/// 新文件迟到数十秒；冻结、接管与迟到写入的先后因此由 orchestrator 确定。
pub(super) fn gate(id: &str, cap: Duration) {
    let (released, opened) = &RELEASE;
    let deadline = Instant::now() + cap;
    let mut released = released.lock().unwrap_or_else(PoisonError::into_inner);
    while !released.contains(id) {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return;
        };
        released = opened
            .wait_timeout(released, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

pub(super) fn release(id: String) {
    let (released, opened) = &RELEASE;
    released
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id);
    opened.notify_all();
}

/// 本进程 HTTP 端点交给 Resident 的调用数：R7 据此确认排队调用已经发出，再冻结 owner。
pub(super) fn dispatch() {
    DISPATCHED.fetch_add(1, Ordering::Relaxed);
}

pub(super) fn dispatched() -> u64 {
    DISPATCHED.load(Ordering::Relaxed)
}

/// handler 真正开始执行的唯一自增点。接管窗口过后旧 owner 不应再执行任何已
/// 排队的 envelope，这个计数是它有没有执行过的外部可见证据。
pub(super) fn enter_handle() {
    ENTERED.fetch_add(1, Ordering::Relaxed);
}

pub(super) fn entered() -> u64 {
    ENTERED.load(Ordering::Relaxed)
}

pub(super) fn rejected() -> u64 {
    REJECTED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_fence_returns_the_predecessor_write_and_rejects_later_ones() {
        let dir = tempfile::tempdir().expect("tempdir");
        install(dir.path().to_path_buf()).expect("install store");
        let id = "fenced";
        assert!(commit(id, 1, 5).expect("seed"));
        assert!(commit(id, 1, 6).expect("predecessor write before takeover"));
        assert_eq!(fence_and_read(id, 3).expect("fence"), Some(6));
        assert!(!commit(id, 1, 7).expect("late predecessor write"));
        assert_eq!(fence_and_read(id, 2).expect("stale activation"), None);
        let stored = read(id).expect("read");
        assert_eq!((stored.fence, stored.value), (3, 6));
    }

    #[test]
    fn gate_waits_for_its_own_release_or_the_cap() {
        let started = Instant::now();
        gate("never-released", Duration::from_millis(50));
        assert!(started.elapsed() >= Duration::from_millis(50));
        let waiter = std::thread::spawn(|| {
            let started = Instant::now();
            gate("released", Duration::from_secs(30));
            started.elapsed()
        });
        std::thread::sleep(Duration::from_millis(20));
        release("released".to_string());
        assert!(waiter.join().expect("gate thread") < Duration::from_secs(5));
    }
}
