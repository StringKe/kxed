//! 主机休眠时本机单调时钟停走，墙钟与容器里数据源的时钟照走：期限判据与存储时钟都不再可信，失败的组合记 UNKNOWN 而不是 FAIL。

use anyhow::Result;
use std::fmt;
use std::time::{Duration, Instant, SystemTime};

/// 墙钟比单调时钟多走超过它才算休眠，校时的微调远小于它。
const SLEPT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Suspended(Duration);

impl fmt::Display for Suspended {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "the host was suspended for {}s while this combination ran, so its timing bounds and the storage clock prove nothing",
            self.0.as_secs()
        )
    }
}

impl std::error::Error for Suspended {}

pub fn guard<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    let (wall, monotonic) = (SystemTime::now(), Instant::now());
    let result = run();
    let slept = wall
        .elapsed()
        .unwrap_or_default()
        .saturating_sub(monotonic.elapsed());
    judge(result, slept)
}

fn judge<T>(result: Result<T>, slept: Duration) -> Result<T> {
    match result {
        Err(error) if slept > SLEPT => Err(error.context(Suspended(slept))),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;

    #[test]
    fn a_failure_across_a_host_suspension_is_marked_and_keeps_its_cause() {
        let error =
            judge::<()>(Err(anyhow!("result read 410")), Duration::from_secs(3379)).unwrap_err();
        assert!(error.downcast_ref::<Suspended>().is_some());
        let text = format!("{error:#}");
        assert!(
            text.starts_with("the host was suspended for 3379s"),
            "{text}"
        );
        assert!(text.ends_with("result read 410"), "{text}");
    }

    #[test]
    fn failures_without_a_suspension_and_passes_stay_as_they_are() {
        let error = judge::<()>(Err(anyhow!("submission 200")), SLEPT).unwrap_err();
        assert!(error.downcast_ref::<Suspended>().is_none());
        assert_eq!(judge(Ok(7), Duration::from_secs(600)).unwrap(), 7);
    }
}
