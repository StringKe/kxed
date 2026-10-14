use super::{record, scripts, RedisTaskStore};
use crate::storage::{ClaimLimit, ClaimedTasks, StoredTask, TaskStoreError, RESUME_BUDGET};
use fred::types::Value;

/// 一次领取最多执行的脚本轮数；每轮至多检查 128 条，剩余积压留给下一次领取。
const MAX_CLAIM_ROUNDS: usize = 8;

/// 领取脚本的一页回复：`(TaskId, 记录)` 列表、下一页位置（优先级层、声明序号、偏移）、脚本内已隔离的 TaskId，
/// 以及列表里因互斥键被占用而要由调用方结算的 TaskId。
type ClaimPage = (
    Vec<(String, Value)>,
    usize,
    usize,
    usize,
    Vec<String>,
    Vec<String>,
);

/// 脚本按优先级码升序扫的层数：High、Normal、Low。
const LEVELS: usize = 3;

/// 跨轮次的领取进度；每轮脚本各自生效，后续轮次失败时保留已领取的记录。
pub(super) struct ClaimRounds {
    limit: usize,
    level: usize,
    index: usize,
    offset: usize,
    rounds: usize,
    stopped: bool,
    started: tokio::time::Instant,
    tasks: Vec<StoredTask>,
    skipped: Vec<StoredTask>,
    interrupted: Option<TaskStoreError>,
}

impl ClaimRounds {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            level: 1,
            index: 1,
            offset: 0,
            rounds: 0,
            stopped: false,
            started: tokio::time::Instant::now(),
            tasks: Vec::with_capacity(limit),
            skipped: Vec::new(),
            interrupted: None,
        }
    }

    /// 下一轮脚本的 `(level, index, offset, limit)`；没有下一轮时返回 `None`。
    pub(super) fn next(&self) -> Option<(usize, usize, usize, usize)> {
        let spent = !self.tasks.is_empty() && self.started.elapsed() >= RESUME_BUDGET;
        (!self.stopped
            && !spent
            && self.level <= LEVELS
            && self.tasks.len() < self.limit
            && self.rounds < MAX_CLAIM_ROUNDS)
            .then(|| {
                let limit = self.limit - self.tasks.len();
                (self.level, self.index, self.offset, limit)
            })
    }

    /// 收下一轮回复，返回租约已写入却无法解码、需要隔离的 TaskId。
    pub(super) fn absorb(
        &mut self,
        reply: Result<Value, TaskStoreError>,
    ) -> Result<Vec<String>, TaskStoreError> {
        self.rounds += 1;
        let (records, level, index, offset, isolated, skipped) = match reply.and_then(page) {
            Ok(page) => page,
            // 前面轮次已写入的租约必须交给调用方执行，不能丢到租期结束。
            Err(error) if !self.tasks.is_empty() => {
                self.interrupted = Some(error);
                self.stopped = true;
                return Ok(Vec::new());
            }
            Err(error) => return Err(error),
        };
        quarantined(&isolated);
        let mut undecodable = Vec::new();
        for (id, value) in records {
            match record::decode(value) {
                Ok(task) if skipped.contains(&id) => self.skipped.push(task),
                Ok(task) => self.tasks.push(task),
                Err(_) => undecodable.push(id),
            }
        }
        self.level = level;
        self.index = index;
        self.offset = offset;
        Ok(undecodable)
    }

    pub(super) fn finish(self) -> ClaimedTasks {
        ClaimedTasks {
            tasks: self.tasks,
            interrupted: self.interrupted,
            contended: false,
            skipped: self.skipped,
        }
    }
}

fn page(value: Value) -> Result<ClaimPage, TaskStoreError> {
    type Raw = (Vec<Value>, usize, usize, usize, Vec<String>, Vec<String>);
    let (entries, level, index, offset, isolated, skipped): Raw =
        value.convert().map_err(record::corrupt)?;
    let records: Vec<(String, Value)> = entries
        .into_iter()
        .map(|entry| entry.convert().map_err(record::corrupt))
        .collect::<Result<_, TaskStoreError>>()?;
    Ok((records, level, index, offset, isolated, skipped))
}

/// 领取脚本按声明的 `type_hash` 查限额；同一声明的主名与别名指向同一个 `group`，没有限额的字段省略，脚本里不出现 `cjson.null`。
pub(super) fn limits(limits: &[ClaimLimit]) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for limit in limits {
        let mut entry = serde_json::Map::new();
        entry.insert("group".into(), limit.name().into());
        if let Some((rate, window)) = limit
            .rate
            .and_then(|rate| rate.window_millis().map(|window| (rate.limit(), window)))
        {
            entry.insert("rate".into(), rate.into());
            entry.insert("window".into(), window.into());
        }
        if let Some(slots) = limit.global_concurrency {
            entry.insert("slots".into(), slots.into());
        }
        for declaration in &limit.declarations {
            map.insert(
                record::declaration(declaration),
                serde_json::Value::Object(entry.clone()),
            );
        }
    }
    serde_json::Value::Object(map)
}

/// 脚本已把这些记录移入 `:quarantine`，错误值不带 TaskId，只有这条日志能指出是哪条记录。
pub(super) fn quarantined(task_ids: &[String]) {
    for task_id in task_ids {
        let task_id = task_id.as_str();
        tracing::error!(task_id, "corrupt Task record moved to the quarantine set");
    }
}

impl RedisTaskStore {
    /// 租约已由本次领取写入，记录却无法按本版本解释：移出 ready 索引，避免每个租期被重新领取并让整次领取失败。
    /// 隔离失败时记录保持租约，到期后下一次领取会再次尝试隔离。
    pub(super) async fn quarantine(&self, task_id: String) {
        let task_id = task_id.as_str();
        let request = serde_json::json!({"id": task_id});
        match self.eval(&scripts::CLAIM, "quarantine", request, &[]).await {
            Ok(_) => tracing::error!(task_id, "corrupt Task record moved to the quarantine set"),
            Err(error) => {
                tracing::error!(task_id, %error, "corrupt Task record could not be quarantined");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{StoredTaskType, TaskAdmission};
    use crate::TaskId;
    use bytes::Bytes;
    use kxed_core::audit::{Actor, ActorIdKind};

    fn entry() -> Value {
        let input = Bytes::from_static(b"payload");
        let admission = TaskAdmission {
            id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
            task_type: StoredTaskType {
                kind: 100,
                name: "redis-claim".into(),
                version: 1,
            },
            input: input.clone(),
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(&input).as_bytes(),
            actor: Actor::system(),
            priority: crate::TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: None,
        };
        let record = record::Record::new(&admission, ActorIdKind::BigInt).unwrap();
        let metadata = serde_json::to_string(&record).unwrap();
        let task = Value::Array(vec![Value::from(metadata), Value::from(input), Value::Null]);
        Value::Array(vec![Value::from(admission.id.to_string()), task])
    }

    fn reply(entries: Vec<Value>) -> Value {
        page_of(Value::Array(entries))
    }

    fn page_of(entries: Value) -> Value {
        Value::Array(vec![
            entries,
            Value::from(1i64),
            Value::from(1i64),
            Value::from(1i64),
            Value::Array(Vec::new()),
            Value::Array(Vec::new()),
        ])
    }

    #[tokio::test]
    async fn a_malformed_later_round_keeps_the_tasks_already_claimed() {
        let mut rounds = ClaimRounds::new(4);
        assert!(rounds.absorb(Ok(reply(vec![entry()]))).unwrap().is_empty());
        assert!(rounds.next().is_some());
        let malformed = reply(vec![Value::from(1i64)]);
        assert!(rounds.absorb(Ok(malformed)).unwrap().is_empty());
        assert!(rounds.next().is_none());
        let claimed = rounds.finish();
        assert_eq!(claimed.tasks.len(), 1);
        assert_eq!(claimed.interrupted, Some(TaskStoreError::CorruptRecord));
    }

    #[tokio::test]
    async fn a_malformed_first_round_fails_the_claim() {
        let mut rounds = ClaimRounds::new(4);
        let corrupt = Err(TaskStoreError::CorruptRecord);
        assert_eq!(rounds.absorb(Ok(Value::from(1i64))), corrupt);
        assert_eq!(rounds.absorb(Ok(page_of(Value::from(1i64)))), corrupt);
    }

    #[tokio::test(start_paused = true)]
    async fn claimed_rounds_stop_once_the_resume_budget_is_spent() {
        let mut rounds = ClaimRounds::new(4);
        tokio::time::advance(RESUME_BUDGET / 2).await;
        assert!(rounds.absorb(Ok(reply(vec![entry()]))).unwrap().is_empty());
        assert!(rounds.next().is_some());
        tokio::time::advance(RESUME_BUDGET / 2).await;
        assert!(rounds.next().is_none());
        let claimed = rounds.finish();
        assert_eq!(claimed.tasks.len(), 1);
        assert_eq!(claimed.interrupted, None);
    }

    #[tokio::test(start_paused = true)]
    async fn empty_rounds_are_not_limited_by_the_resume_budget() {
        let mut rounds = ClaimRounds::new(4);
        tokio::time::advance(RESUME_BUDGET * 2).await;
        assert!(rounds.absorb(Ok(reply(Vec::new()))).unwrap().is_empty());
        assert!(rounds.next().is_some());
    }
}
