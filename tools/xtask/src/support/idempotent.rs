//! 带 `Idempotency-Key` 的 Task 提交与对账。504 `task_commit_unknown` 里的 TaskId 只是这次提交的候选 id：
//! 用同一个键重提得到 R 后，候选要么就是 R（原写入已落盘），要么永远查不到，否则同一个键产生了两个 Task。

use crate::support;
use anyhow::{bail, Result};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const RETRY_PAUSE: Duration = Duration::from_millis(200);

/// 本轮运行内唯一的键：随机前缀区分运行，计数区分提交。
pub struct Keys {
    prefix: String,
    next: AtomicU64,
}

impl Keys {
    pub fn new(label: &str) -> Result<Self> {
        Ok(Self {
            prefix: format!("{label}-{}", support::random_hex(8)?),
            next: AtomicU64::new(0),
        })
    }

    pub fn next(&self) -> String {
        format!(
            "{}-{}",
            self.prefix,
            self.next.fetch_add(1, Ordering::Relaxed)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Submitted {
    Accepted(String),
    /// 503：这次提交确定没有写入。
    Unavailable,
    /// 504 `task_commit_unknown`：可能已经接纳，带候选 TaskId。
    CommitUnknown(String),
    /// 没有拿到 HTTP 应答。
    Unreachable,
    Other,
}

pub fn classify(status: Option<u16>, body: &Value) -> Submitted {
    let id = |field: &str| {
        body[field]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    };
    match status {
        Some(200) => id("id").map_or(Submitted::Other, Submitted::Accepted),
        Some(503) => Submitted::Unavailable,
        Some(504) if body["error"] == "task_commit_unknown" => {
            id("task_id").map_or(Submitted::Other, Submitted::CommitUnknown)
        }
        None => Submitted::Unreachable,
        Some(_) => Submitted::Other,
    }
}

/// 收到 504 的提交：恢复后用 `key` 重提 `path`，再对账 `candidate`。
#[derive(Clone, Debug)]
pub struct Unconfirmed {
    pub key: String,
    pub path: String,
    pub candidate: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// 原写入已落盘，重提按键返回了候选 id。
    Landed,
    /// 原写入没有落盘，候选 id 查不到，重提接纳了新 Task。
    Replaced,
}

/// 用同一个键重提直到 200；503、504 与连接失败都按原键继续，其余状态（如 409）与超时判失败。
pub fn resubmit(
    key: &str,
    path: &str,
    within: Duration,
    mut send: impl FnMut(&str, &str) -> (Option<u16>, Value),
) -> Result<String> {
    let deadline = Instant::now() + within;
    loop {
        let (status, body) = send(path, key);
        match classify(status, &body) {
            Submitted::Accepted(id) => return Ok(id),
            Submitted::Other => {
                bail!("resubmitting {path} with key {key} returned {status:?} {body}")
            }
            _ if Instant::now() >= deadline => bail!(
                "resubmitting {path} with key {key} was not accepted within {}ms: {status:?} {body}",
                within.as_millis()
            ),
            _ => std::thread::sleep(RETRY_PAUSE),
        }
    }
}

/// `lookup` 返回 `GET /tasks/{id}` 的状态码；503 与连接失败是暂时读不到，期限内继续读。
pub fn resolve(
    candidate: &str,
    resubmitted: &str,
    within: Duration,
    mut lookup: impl FnMut(&str) -> Option<u16>,
) -> Result<Settled> {
    if candidate == resubmitted {
        return Ok(Settled::Landed);
    }
    let deadline = Instant::now() + within;
    loop {
        match lookup(candidate) {
            Some(404) => return Ok(Settled::Replaced),
            Some(503) | None if Instant::now() < deadline => std::thread::sleep(RETRY_PAUSE),
            status => bail!(
                "key resubmission was accepted as {resubmitted}, but candidate {candidate} answered {status:?}: one key produced two Tasks or the candidate is unresolved"
            ),
        }
    }
}

/// 对账结果计数，输出里能看出各 harness 实际走到了哪一支。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub landed: usize,
    pub replaced: usize,
}

impl Tally {
    pub fn record(&mut self, settled: Settled) {
        match settled {
            Settled::Landed => self.landed += 1,
            Settled::Replaced => self.replaced += 1,
        }
    }
}

impl std::fmt::Display for Tally {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "task_commit_unknown landed={} replaced={}",
            self.landed, self.replaced
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn responses_are_classified_by_status_and_body() {
        assert_eq!(
            classify(Some(200), &json!({"id": "a"})),
            Submitted::Accepted("a".into())
        );
        assert_eq!(classify(Some(200), &json!({})), Submitted::Other);
        assert_eq!(classify(Some(503), &json!("busy")), Submitted::Unavailable);
        let unknown = json!({"error": "task_commit_unknown", "task_id": "c"});
        assert_eq!(
            classify(Some(504), &unknown),
            Submitted::CommitUnknown("c".into())
        );
        assert_eq!(
            classify(
                Some(504),
                &json!({"error": "task_commit_unknown", "task_id": ""})
            ),
            Submitted::Other
        );
        assert_eq!(classify(Some(504), &json!("timeout")), Submitted::Other);
        assert_eq!(classify(Some(409), &json!("conflict")), Submitted::Other);
        assert_eq!(classify(None, &Value::Null), Submitted::Unreachable);
    }

    #[test]
    fn resubmission_keeps_the_key_until_accepted() {
        let mut replies = vec![
            (Some(200), json!({"id": "r"})),
            (
                Some(504),
                json!({"error": "task_commit_unknown", "task_id": "x"}),
            ),
            (None, Value::Null),
            (Some(503), json!("busy")),
        ];
        let mut keys = Vec::new();
        let id = resubmit(
            "k-1",
            "/tasks/sleep?ms=5",
            Duration::from_secs(5),
            |path, key| {
                assert_eq!(path, "/tasks/sleep?ms=5");
                keys.push(key.to_owned());
                replies.pop().unwrap()
            },
        )
        .unwrap();
        assert_eq!(id, "r");
        assert_eq!(keys, vec!["k-1"; 4]);
    }

    #[test]
    fn a_conflicting_or_late_resubmission_fails() {
        let conflict = resubmit("k", "/p", Duration::from_secs(5), |_, _| {
            (Some(409), json!("idempotency conflict"))
        });
        assert!(conflict.unwrap_err().to_string().contains("409"));
        let late = resubmit("k", "/p", Duration::ZERO, |_, _| (Some(503), json!("busy")));
        assert!(late.unwrap_err().to_string().contains("not accepted"));
    }

    #[test]
    fn a_candidate_is_either_the_resubmitted_task_or_never_found() {
        let never = |_: &str| -> Option<u16> { panic!("an identical id needs no lookup") };
        assert_eq!(
            resolve("x", "x", Duration::ZERO, never).unwrap(),
            Settled::Landed
        );
        let mut reads = vec![Some(404), Some(503), None];
        let settled = resolve("x", "r", Duration::from_secs(5), |_| reads.pop().unwrap());
        assert_eq!(settled.unwrap(), Settled::Replaced);
        let duplicate = resolve("x", "r", Duration::from_secs(5), |_| Some(200));
        assert!(duplicate.unwrap_err().to_string().contains("two Tasks"));
        let unresolved = resolve("x", "r", Duration::ZERO, |_| Some(503));
        assert!(unresolved.is_err());
    }

    #[test]
    fn keys_are_unique_within_a_run_and_visible_ascii() {
        let keys = Keys::new("disk-full").unwrap();
        let (first, second) = (keys.next(), keys.next());
        assert_ne!(first, second);
        assert!(first.starts_with("disk-full-") && first.len() <= 256);
        assert!(first.bytes().all(|byte| byte.is_ascii_graphic()));
    }

    #[test]
    fn the_tally_counts_each_branch() {
        let mut tally = Tally::default();
        tally.record(Settled::Landed);
        tally.record(Settled::Replaced);
        tally.record(Settled::Replaced);
        assert_eq!(tally.to_string(), "task_commit_unknown landed=1 replaced=2");
    }
}
