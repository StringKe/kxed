use kxed::serde::Deserialize;

/// 预热段（第二个四分之一）到末段（最后四分之一）的 RSS 上限：比例加一个绝对余量，余量覆盖小进程的分配器粒度。
const MEMORY_DRIFT_RATIO: f64 = 1.10;
const MEMORY_DRIFT_SLACK_BYTES: u64 = 4 << 20;
const LATENCY_DRIFT_RATIO: u64 = 2;
/// tokio blocking pool 的空闲线程 10s 后才退出，线程数允许这一余量。
const THREAD_SLACK: u64 = 4;

#[derive(Clone, Debug, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Window {
    pub accepted: u64,
    pub rejected: u64,
    pub errors: u64,
    pub missed: u64,
    pub first_error: Option<String>,
    pub p99_us: u64,
    pub memory_bytes: u64,
    pub fds: u64,
    pub threads: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Snapshot {
    pub fds: u64,
    pub threads: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct End {
    pub idle: Snapshot,
    pub drained: Snapshot,
}

/// 返回失败描述；空表示该进程的 soak PASS。
/// `missed_bound` 是窗口截止时允许积压的计划数，超过才说明发送持续落后。
pub(crate) fn judge(
    label: &str,
    expected: usize,
    missed_bound: u64,
    windows: &[Window],
    end: Option<&End>,
) -> Vec<String> {
    let mut failures = Vec::new();
    if windows.len() != expected {
        failures.push(format!(
            "{label}: {} of {expected} windows reported",
            windows.len()
        ));
    }
    for (index, window) in windows.iter().enumerate() {
        if window.errors > 0
            || window.rejected > 0
            || window.missed > missed_bound
            || window.accepted == 0
        {
            failures.push(format!(
                "{label} window {index}: accepted={} rejected={} errors={} missed={} first_error={:?}",
                window.accepted, window.rejected, window.errors, window.missed, window.first_error
            ));
        }
    }
    let quarter = windows.len() / 4;
    if quarter > 0 {
        let (first, rest) = windows.split_at(quarter);
        let warm = &windows[quarter..quarter * 2];
        let tail = &windows[windows.len() - quarter..];
        let warm_memory = max(warm, |window| window.memory_bytes);
        let tail_memory = max(tail, |window| window.memory_bytes);
        let memory_bound =
            (warm_memory as f64 * MEMORY_DRIFT_RATIO) as u64 + MEMORY_DRIFT_SLACK_BYTES;
        if tail_memory > memory_bound {
            failures.push(format!("{label}: last-quarter RSS {tail_memory} exceeds {memory_bound} (second quarter {warm_memory})"));
        }
        let (first_fds, rest_fds) = (
            max(first, |window| window.fds),
            max(rest, |window| window.fds),
        );
        if rest_fds > first_fds {
            failures.push(format!(
                "{label}: descriptors rose to {rest_fds} after the first quarter peak {first_fds}"
            ));
        }
        let (first_threads, rest_threads) = (
            max(first, |window| window.threads),
            max(rest, |window| window.threads),
        );
        if rest_threads > first_threads + THREAD_SLACK {
            failures.push(format!("{label}: threads rose to {rest_threads} after the first quarter peak {first_threads}"));
        }
        let (warm_p99, tail_p99) = (
            median(warm, |window| window.p99_us),
            median(tail, |window| window.p99_us),
        );
        if tail_p99 > warm_p99 * LATENCY_DRIFT_RATIO {
            failures.push(format!("{label}: last-quarter median p99 {tail_p99}us exceeds twice the second quarter {warm_p99}us"));
        }
    }
    match end {
        None => failures.push(format!("{label}: worker did not report SOAK_END")),
        Some(end) => {
            if end.drained.fds > end.idle.fds {
                failures.push(format!(
                    "{label}: {} descriptors after stop, {} before setup",
                    end.drained.fds, end.idle.fds
                ));
            }
            if end.drained.threads > end.idle.threads + THREAD_SLACK {
                failures.push(format!(
                    "{label}: {} threads after stop, {} before setup",
                    end.drained.threads, end.idle.threads
                ));
            }
        }
    }
    failures
}

fn max(windows: &[Window], field: impl Fn(&Window) -> u64) -> u64 {
    windows.iter().map(field).max().unwrap_or(0)
}

fn median(windows: &[Window], field: impl Fn(&Window) -> u64) -> u64 {
    let mut values: Vec<u64> = windows.iter().map(field).collect();
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(memory_bytes: u64, fds: u64, p99_us: u64) -> Window {
        Window {
            accepted: 10,
            rejected: 0,
            errors: 0,
            missed: 0,
            first_error: None,
            p99_us,
            memory_bytes,
            fds,
            threads: 8,
        }
    }

    fn end(drained_fds: u64) -> End {
        let snapshot = |fds| Snapshot { fds, threads: 8 };
        End {
            idle: snapshot(10),
            drained: snapshot(drained_fds),
        }
    }

    #[test]
    fn steady_windows_pass_and_each_drift_fails() {
        let mut steady: Vec<Window> = (0..8).map(|_| window(100 << 20, 30, 500)).collect();
        steady[3].missed = 4;
        assert!(judge("S", 8, 4, &steady, Some(&end(10))).is_empty());
        let mut lagging = steady.clone();
        lagging[3].missed = 5;
        assert_eq!(judge("S", 8, 4, &lagging, Some(&end(10))).len(), 1);
        let mut leaking = steady.clone();
        leaking[7].memory_bytes = 120 << 20;
        assert_eq!(judge("S", 8, 4, &leaking, Some(&end(10))).len(), 1);
        let mut descriptors = steady.clone();
        descriptors[5].fds = 31;
        assert_eq!(judge("S", 8, 4, &descriptors, Some(&end(10))).len(), 1);
        let mut slow = steady.clone();
        slow[6].p99_us = 1001;
        slow[7].p99_us = 1001;
        assert_eq!(judge("S", 8, 4, &slow, Some(&end(10))).len(), 1);
        assert_eq!(judge("S", 8, 4, &steady, Some(&end(11))).len(), 1);
        assert_eq!(judge("S", 9, 4, &steady, None).len(), 2);
    }
}
