//! 主机休眠时本机单调时钟停走，墙钟与容器里数据源的时钟照走：期限判据与存储时钟均失去效力，失败的组合记 UNKNOWN 而不是 FAIL。

use crate::support::idempotent::Tally;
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

/// 汇总已经全部跑完的组合或格子：真实失败优先于休眠造成的 UNKNOWN 报出，其余失败写到 stderr，全部通过时累加计数。
pub fn settle(results: Vec<Result<Tally>>) -> Result<Tally> {
    let mut total = Tally::default();
    let (mut real, mut suspended) = (Vec::new(), Vec::new());
    for result in results {
        match result {
            Ok(tally) => {
                total.landed += tally.landed;
                total.replaced += tally.replaced;
            }
            Err(error) if error.downcast_ref::<Suspended>().is_some() => suspended.push(error),
            Err(error) => real.push(error),
        }
    }
    real.append(&mut suspended);
    let mut errors = real.into_iter();
    let Some(first) = errors.next() else {
        return Ok(total);
    };
    for other in errors {
        eprintln!("{other:?}");
    }
    Err(first)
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

    fn slept(cause: &str) -> Result<Tally> {
        judge(Err(anyhow!(cause.to_owned())), Duration::from_secs(600))
    }

    fn counted(landed: usize, replaced: usize) -> Result<Tally> {
        Ok(Tally { landed, replaced })
    }

    #[test]
    fn a_real_failure_after_a_suspended_one_is_reported_first() {
        let error = settle(vec![
            slept("pg stop"),
            counted(1, 0),
            Err(anyhow!("mysql readiness 200")),
        ])
        .unwrap_err();
        assert!(error.downcast_ref::<Suspended>().is_none());
        assert_eq!(error.to_string(), "mysql readiness 200");
    }

    #[test]
    fn only_suspended_failures_settle_as_suspended_and_passes_add_up() {
        let error = settle(vec![counted(1, 0), slept("pg stop")]).unwrap_err();
        assert!(error.downcast_ref::<Suspended>().is_some());
        let total = settle(vec![counted(1, 2), counted(3, 0)]).unwrap();
        assert_eq!((total.landed, total.replaced), (4, 2));
    }
}
