use crate::task::TaskId;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 与 HTTP 慢请求日志同一窗口：持续变慢的声明每 10 秒一条，其余计入下一条的 `suppressed`。
const WINDOW: Duration = Duration::from_secs(10);

struct Window {
    last: Option<Instant>,
    suppressed: u64,
}

/// 键是声明名，集合以注册表为界。
static WINDOWS: LazyLock<Mutex<HashMap<&'static str, Window>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 一次已经运行的 attempt：Normal Task 的 attempt 或图的 child attempt。
pub(in crate::task::runtime) struct RanAttempt {
    pub(in crate::task::runtime) task: &'static str,
    pub(in crate::task::runtime) task_id: TaskId,
    pub(in crate::task::runtime) attempt: u32,
    pub(in crate::task::runtime) elapsed: Duration,
}

/// 声明值覆盖全局值；结果为零时不判定。
fn threshold(global: Duration, declared: Option<Duration>) -> Option<Duration> {
    Some(declared.unwrap_or(global)).filter(|threshold| !threshold.is_zero())
}

pub(in crate::task::runtime) fn observe(
    global: Duration,
    declared: Option<Duration>,
    ran: &RanAttempt,
) {
    let Some(threshold) = threshold(global, declared) else {
        return;
    };
    if ran.elapsed > threshold {
        slow(ran, threshold);
    }
}

#[cold]
#[inline(never)]
fn slow(ran: &RanAttempt, threshold: Duration) {
    let Some(suppressed) = admit(ran.task, Instant::now()) else {
        return;
    };
    let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    tracing::warn!(
        task = ran.task,
        task_id = %ran.task_id,
        attempt = ran.attempt,
        elapsed_ms = millis(ran.elapsed),
        threshold_ms = millis(threshold),
        suppressed,
        "Task attempt exceeded its slow threshold"
    );
}

fn admit(task: &'static str, now: Instant) -> Option<u64> {
    let mut windows = WINDOWS.lock().unwrap_or_else(PoisonError::into_inner);
    let window = windows.entry(task).or_insert(Window {
        last: None,
        suppressed: 0,
    });
    let quiet = window
        .last
        .is_some_and(|last| now.saturating_duration_since(last) < WINDOW);
    if quiet {
        window.suppressed += 1;
        return None;
    }
    window.last = Some(now);
    Some(std::mem::take(&mut window.suppressed))
}
