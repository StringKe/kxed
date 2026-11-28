use super::record::decoded;
use super::{TestApp, EVENT_LIMIT};
use kxed_runtime::task::testing::{decode_input, Submitted};
use kxed_runtime::task::{
    Exclusive, TaskOutcome, TaskPriority, TaskService, TaskSpec, TaskStatus, Unique,
};
use std::fmt::Write as _;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime};

pub(super) const DRAIN_POLL: Duration = Duration::from_millis(20);

/// [`TestApp::submissions`] 的一行：解回的输入与提交选项。队列是类型级常量 `TaskSpec::QUEUE`，不在这里。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Submission<T> {
    pub input: T,
    /// 提交未写 `.priority(..)` 时是声明的优先级。
    pub priority: TaskPriority,
    /// `.at(..)` 或 `.after(..)` 定下的执行时刻；立即执行的提交为 `None`。
    pub run_at: Option<SystemTime>,
    pub key: Option<String>,
    /// `.deadline(..)` 的绝对截止时刻；`.timeout(..)` 是相对时限，不记在这里。
    pub deadline: Option<SystemTime>,
    /// 互斥键与处置：`.exclusive(k)` 沿用声明的处置，`.exclusive_or_skip(k)` 是 `Skip`，`.exclusive_or_queue(k)` 是 `Queue`。
    pub exclusive: Option<Exclusive>,
    /// 唯一键与阶段：`.unique(k)` 沿用声明的阶段，`.unique_until_started(k)` 与 `.unique_until_finished(k)` 是同名的阶段。
    pub unique: Option<Unique>,
}

/// [`TestApp::drain_tasks`] 的结算计数：本进程自上一次 drain 起结算的记录数，按记录计，Map 的根与 child 各算一条。
/// 取消、截止与丢失的记录不在三项里。声明了 `dead_letter` 的 Task 最终失败进 `dead`，不进 `failed`。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrainReport {
    pub succeeded: u64,
    pub failed: u64,
    pub dead: u64,
}

impl DrainReport {
    pub(super) fn totals(tasks: &TaskService) -> Self {
        Self {
            succeeded: tasks.settled_total(TaskStatus::Succeeded),
            failed: tasks.settled_total(TaskStatus::Failed),
            dead: tasks.settled_total(TaskStatus::Dead),
        }
    }

    fn since(self, earlier: Self) -> Self {
        Self {
            succeeded: self.succeeded - earlier.succeeded,
            failed: self.failed - earlier.failed,
            dead: self.dead - earlier.dead,
        }
    }
}

impl TestApp {
    /// `start` 返回之后本进程准入成功的 `T` 提交，按提交顺序；Task 照常执行，只断言提交时覆盖 `tasks.execution.enabled = false`。
    /// 被拒的提交与 `TestCluster` 子进程里的提交不在内；`.within(..)` 的提交在事务提交、本进程领取时才出现，按领取顺序排，带 `.after`/`.at` 的到期领取后才出现，回滚的与关掉 `tasks.execution.enabled` 时都不出现。
    pub fn submissions<T: TaskSpec>(&self) -> Vec<Submission<T>> {
        self.record
            .submissions()
            .into_iter()
            .filter(|submitted| submitted.name == T::NAME)
            .map(|submitted| Submission {
                input: decoded(T::NAME, submitted.decode::<T>()),
                priority: submitted.priority,
                run_at: submitted.run_at,
                key: submitted.key,
                deadline: submitted.deadline,
                exclusive: submitted.exclusive,
                unique: submitted.unique,
            })
            .collect()
    }

    /// 至少一条 `T` 的提交满足 `matches`，否则 panic 并列出全部 `T` 的提交。
    #[track_caller]
    pub fn assert_submitted<T: TaskSpec>(&self, matches: impl Fn(&Submission<T>) -> bool) {
        if !self.submissions::<T>().iter().any(matches) {
            panic!(
                "no {} submission matched; recorded: {}",
                T::NAME,
                self.describe(Some(T::NAME))
            );
        }
    }

    #[track_caller]
    pub fn assert_submitted_times<T: TaskSpec>(&self, times: usize) {
        let found = self.submissions::<T>().len();
        if found != times {
            panic!(
                "expected {times} {} submissions, found {found}: {}",
                T::NAME,
                self.describe(Some(T::NAME))
            );
        }
    }

    /// 任何类型的 Task 都没有提交。
    #[track_caller]
    pub fn assert_nothing_submitted(&self) {
        if !self.record.submissions().is_empty() {
            panic!("expected no submissions, recorded: {}", self.describe(None));
        }
    }

    pub(super) fn task_service(&self) -> Arc<TaskService> {
        self.running
            .app()
            .state::<TaskService>()
            .expect("the default assembly installs TaskService")
    }

    /// 等到本进程看到的积压里没有可执行或正在执行的记录，即已提交的 Task 与它们派生的 Task 都执行完，上限 `EVENT_LIMIT`。
    /// 未到期的延迟提交与尚未到期的 Cron occurrence 不等，已到期的排期记录（含 `sync_cron_clock` 补出的 occurrence）都等到执行完，否则后台领取还没轮到时就会提前返回；关掉 `tasks.execution.enabled` 时积压不会消化，超时 panic。
    /// 返回值是上一次 `drain_tasks`（没有则自启动起）之后本进程结算的记录数。
    pub async fn drain_tasks(&self) -> DrainReport {
        let tasks = self.task_service();
        let settled = tokio::time::timeout(EVENT_LIMIT, async {
            let mut previous = None;
            loop {
                let backlog = tasks
                    .backlog()
                    .await
                    .unwrap_or_else(|error| panic!("reading the Task backlog failed: {error}"));
                let empty = backlog.iter().all(|row| !row.has_active_work());
                // 存储里记录离开积压与计数器累加之间隔着一次 await，积压为空且计数连续两轮不变才算结算完。
                let totals = DrainReport::totals(&tasks);
                if empty && previous == Some(totals) {
                    return totals;
                }
                previous = empty.then_some(totals);
                tokio::time::sleep(DRAIN_POLL).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the Task backlog did not drain within EVENT_LIMIT"));
        let mut seen = self.drained.lock().unwrap_or_else(PoisonError::into_inner);
        let report = settled.since(*seen);
        *seen = settled;
        report
    }

    /// 提交 `task` 并等到它的结局，等同 handler 里 `submit` 加 `outcome`；提交被拒、读结果失败或 `EVENT_LIMIT` 内没有结局时 panic。
    pub async fn perform<T: TaskSpec>(&self, task: T) -> Arc<TaskOutcome<T::Output, T::Error>> {
        let handle = self
            .task_service()
            .submit(task)
            .await
            .unwrap_or_else(|error| panic!("submitting {} failed: {error}", T::NAME));
        let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome())
            .await
            .unwrap_or_else(|_| panic!("{} had no outcome within EVENT_LIMIT", T::NAME));
        outcome.unwrap_or_else(|error| panic!("reading the {} outcome failed: {error}", T::NAME))
    }

    /// 输入按 JSON 写出，`T` 不必实现 `Debug`。
    fn describe(&self, name: Option<&str>) -> String {
        let mut lines = String::new();
        let recorded = self.record.submissions();
        for submitted in recorded
            .iter()
            .filter(|submitted| name.is_none_or(|name| submitted.name == name))
        {
            let _ = write!(lines, "\n  {} {}", submitted.name, input_json(submitted));
            let _ = write!(
                lines,
                " priority={:?} run_at={:?} key={:?}",
                submitted.priority, submitted.run_at, submitted.key
            );
            let _ = write!(
                lines,
                " deadline={:?} exclusive={:?} unique={:?}",
                submitted.deadline, submitted.exclusive, submitted.unique
            );
        }
        if lines.is_empty() {
            lines.push_str("none");
        }
        lines
    }
}

fn input_json(submitted: &Submitted) -> String {
    decode_input::<serde_json::Value>(&submitted.input).map_or_else(
        || format!("<{} bytes>", submitted.input.len()),
        |value| value.to_string(),
    )
}
