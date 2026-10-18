use super::gate::GateStore;
use super::spec::{Call, Cursor, Record, Seen, Sem, View};
use crate::service_support::Probe;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdvance, CronStore, StoredCronSchedule, TaskAdmission, TaskStoreError,
};
use kxed_task::{CronHandle, CronScheduleError, CronScheduleId, TaskId, TaskService};
use std::sync::Arc;
use std::time::Duration;

pub(super) const SEVEN: &str = "0 0 9 * * 1-5 *";
pub(super) const FIVE: &str = "0 9 * * 1-5";
/// 旧记录的游标停在 `origin` 之前这么久，积压中的触发点都早于数据库时钟。
pub(super) const BACKLOG_MILLIS: i64 = 3 * 86_400_000;

/// 模板首字节是 format 标记；游标按起算时刻 `origin` 分为积压中的第 k 个点或之后新起算的点。
pub(super) fn view(record: &StoredCronSchedule, origin: i64) -> View {
    let sem = match record.admission.input[0] {
        2 => Sem::Legacy,
        4 => Sem::Seven,
        3 => Sem::Five,
        format => panic!("unexpected template format {format}"),
    };
    let cursor = record.next_due_unix_millis.map(|due| {
        if due > origin {
            return Cursor::Fresh;
        }
        let offset = due - (origin - BACKLOG_MILLIS);
        assert!(
            (0..16).contains(&offset),
            "cursor {due} outside the planted backlog"
        );
        Cursor::Backlog(offset)
    });
    View {
        sem,
        cancelled: record.cancelled,
        cursor,
    }
}

pub(super) struct Process {
    pub pid: usize,
    pub service: TaskService,
    pub gate: Arc<GateStore>,
    pub probe: Probe,
    pub legacy: CronHandle<Probe>,
    pub id: CronScheduleId,
    pub origin: i64,
}

pub(super) type Performed = Vec<(Record, Option<CronHandle<Probe>>)>;

impl Process {
    pub async fn perform(self, script: Vec<Call>) -> Performed {
        let mut performed = Vec::new();
        let mut read = None;
        for call in script {
            let begin = self.gate.log.lock().unwrap().len();
            let mut handle = None;
            let seen = match call {
                Call::Schedule(sem) => match self.schedule(sem).await {
                    Ok(scheduled) => {
                        handle = Some(scheduled);
                        Seen::Scheduled
                    }
                    Err(CronScheduleError::Storage(TaskStoreError::IdempotencyConflict)) => {
                        Seen::Conflict
                    }
                    Err(error) => Seen::Failed(format!("{error:?}")),
                },
                Call::CancelLegacy => match self.legacy.cancel().await {
                    Ok(outcome) => Seen::Cancel(outcome),
                    Err(error) => Seen::Failed(format!("{error:?}")),
                },
                Call::Read => match self.gate.get_cron(self.id).await {
                    Ok(Some(record)) => {
                        let seen = Seen::Read(view(&record, self.origin));
                        read = Some(record);
                        seen
                    }
                    other => Seen::Failed(format!("{:?}", other.map(|found| found.is_some()))),
                },
                Call::Advance => match read.take().filter(|record| !record.cancelled) {
                    Some(record) if view(&record, self.origin).cursor != Some(Cursor::Fresh) => {
                        match self.gate.advance_cron(self.advance(&record)).await {
                            Ok(fired) => Seen::Advanced(fired),
                            Err(error) => Seen::Failed(format!("{error:?}")),
                        }
                    }
                    _ => continue,
                },
            };
            let ops = self.gate.log.lock().unwrap()[begin..]
                .iter()
                .enumerate()
                .filter(|(_, pid)| **pid == self.pid)
                .map(|(offset, _)| begin + offset)
                .collect();
            let record = Record {
                pid: self.pid,
                call,
                seen,
                ops,
            };
            performed.push((record, handle));
        }
        performed
    }

    async fn schedule(&self, sem: Sem) -> Result<CronHandle<Probe>, CronScheduleError> {
        let expression = if sem == Sem::Five { FIVE } else { SEVEN };
        let expression = super::cron(expression);
        self.service
            .schedule_cron(expression, self.probe.clone())
            .await
    }

    /// 与调度器相同：以扫描读到的代次和游标推进一格，Task 到期时间放在一天后，测试期间不被执行。
    fn advance(&self, record: &StoredCronSchedule) -> CronAdvance {
        let scheduled = record.next_due_unix_millis.unwrap();
        CronAdvance {
            id: self.id,
            incarnation: record.incarnation,
            scheduled_unix_millis: scheduled,
            next_due_unix_millis: Some(scheduled + 1),
            task: TaskAdmission {
                id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
                task_type: record.admission.task_type.clone(),
                input: Bytes::from_static(b"cron-model"),
                due_unix_millis: self.origin + 86_400_000,
                scheduled: true,
                idempotency: None,
                fingerprint: [7; 32],
                actor: Actor::cron(),
                priority: kxed_task::TaskPriority::Normal,
                trace: None,
                exclusive: None,
                unique: None,
            },
            retention: Duration::from_secs(60),
            admit: true,
        }
    }
}
