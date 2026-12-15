//! 队列的运行期暂停、恢复与并发调整：共享存储模式下经控制行跨进程同步，显式内存模式下仅在本进程生效。

use super::super::{ServiceInner, TaskService};
use super::rows::ControlFault;
use crate::task::storage::{expiry_ms, ControlKind, ControlRow, TaskStoreError};
use crate::task::TaskControlError;
use crate::task::{CronScheduleId, DEFAULT_TASK_QUEUE, MAX_TASK_QUEUE_NAME_BYTES};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 一个队列的当前状态：暂停与并发覆盖来自共享控制行，`consume` 与 `running` 是本进程的。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueState {
    pub name: String,
    pub paused: bool,
    /// 带期限的暂停自动恢复的时刻（存储时钟）；一直暂停到 `resume_queue` 的为 `None`。
    pub paused_until: Option<SystemTime>,
    /// 当前生效的并发；未配置的 `default` 只受 `tasks.concurrency` 约束，为 `None`。
    pub concurrency: Option<usize>,
    /// 配置或声明给出的并发，撤销覆盖后回到它。
    pub configured: Option<usize>,
    /// 本进程是否从持久存储领取这个队列。
    pub consume: bool,
    /// 本进程正在执行的这个队列的 Task 数。
    pub running: usize,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum QueueControlError {
    #[error("no Task queue is named `{name}`; known queues: {known}")]
    UnknownQueue { name: String, known: String },
    #[error("queue concurrency must be in 1..={limit}, the value of tasks.concurrency")]
    InvalidConcurrency { limit: usize },
    #[error(
        "a pause must last between 1ms and 366 days; pause without a duration to hold until resumed"
    )]
    InvalidDuration,
    #[error("Task control operation timed out")]
    Timeout,
    #[error("{0}")]
    Storage(#[source] TaskStoreError),
}

impl QueueControlError {
    /// 存储错误与超时沿用 Task 控制面的 code 与分类。
    fn control(&self) -> Option<TaskControlError> {
        match self {
            Self::Storage(store) => Some(TaskControlError::Storage(*store)),
            Self::Timeout => Some(TaskControlError::Timeout),
            _ => None,
        }
    }
}

impl CallFailure for QueueControlError {
    fn code(&self) -> &'static str {
        self.control()
            .map_or("task_invalid_queue_control", |control| control.code())
    }

    fn class(&self) -> FailureClass {
        self.control()
            .map_or(FailureClass::Settled, |control| control.class())
    }
}

/// 名字或取值不对是调用方的问题，回 400 与同一个 code；存储错误沿用 Task 控制面的映射。
impl From<QueueControlError> for AppErr {
    fn from(error: QueueControlError) -> Self {
        if let Some(control) = error.control() {
            return control.into();
        }
        AppErr::new(StatusCode::BAD_REQUEST, error.to_string())
            .with_code(error.code())
            .with_failure(&error)
    }
}

impl From<ControlFault> for QueueControlError {
    fn from(fault: ControlFault) -> Self {
        match fault {
            ControlFault::Timeout => Self::Timeout,
            ControlFault::Storage(error) => Self::Storage(error),
        }
    }
}

impl TaskService {
    /// 暂停指定队列直至调用 [`resume_queue`](Self::resume_queue)：各节点在一个轮询周期内停止领取该队列的新任务，已在运行中的任务正常完成。
    pub async fn pause_queue(&self, name: &str) -> Result<(), QueueControlError> {
        self.pause(name, None).await
    }

    /// 暂停一段时间，到期后按存储时钟自动恢复。
    pub async fn pause_queue_for(
        &self,
        name: &str,
        duration: Duration,
    ) -> Result<(), QueueControlError> {
        self.pause(name, Some(duration)).await
    }

    async fn pause(&self, name: &str, duration: Option<Duration>) -> Result<(), QueueControlError> {
        self.known_queue(name)?;
        expiry_ms(duration).map_err(|_| QueueControlError::InvalidDuration)?;
        let row = ControlRow::new(ControlKind::QueuePause, name).with_state(1);
        Ok(self.put_control(row, duration).await?)
    }

    pub async fn resume_queue(&self, name: &str) -> Result<(), QueueControlError> {
        self.known_queue(name)?;
        Ok(self.delete_control(ControlKind::QueuePause, name).await?)
    }

    /// 覆盖一个队列在每个进程上的并发，`None` 撤销覆盖、回到配置的值。上限是 `tasks.concurrency`。
    pub async fn set_queue_concurrency(
        &self,
        name: &str,
        concurrency: Option<usize>,
    ) -> Result<(), QueueControlError> {
        self.known_queue(name)?;
        let Some(concurrency) = concurrency else {
            return Ok(self
                .delete_control(ControlKind::QueueConcurrency, name)
                .await?);
        };
        let limit = self.inner.settings.concurrency;
        let state = i64::try_from(concurrency)
            .ok()
            .filter(|_| (1..=limit).contains(&concurrency))
            .ok_or(QueueControlError::InvalidConcurrency { limit })?;
        let row = ControlRow::new(ControlKind::QueueConcurrency, name).with_state(state);
        Ok(self.put_control(row, None).await?)
    }

    /// 每个声明或配置过的队列一行，按名字排序；读取同时把最新的控制行应用到本进程。
    pub async fn queue_states(&self) -> Result<Vec<QueueState>, QueueControlError> {
        let rows = self.refresh_queue_control().await?;
        let until = |name: &str| {
            let paused =
                |row: &&ControlRow| row.kind == ControlKind::QueuePause && row.name == name;
            let millis = rows.iter().find(paused)?.until_unix_ms;
            let millis = u64::try_from(millis).ok().filter(|millis| *millis > 0)?;
            UNIX_EPOCH.checked_add(Duration::from_millis(millis))
        };
        let bounded = |value: usize| (value != usize::MAX).then_some(value);
        let mut states: Vec<QueueState> = self
            .inner
            .runtime
            .queue_slots
            .states()
            .into_iter()
            .map(|slot| QueueState {
                paused_until: until(&slot.name),
                paused: slot.paused,
                concurrency: bounded(slot.concurrency),
                configured: bounded(slot.configured),
                consume: slot.consume,
                running: slot.running,
                name: slot.name,
            })
            .collect();
        if !states.iter().any(|state| state.name == DEFAULT_TASK_QUEUE) {
            states.push(QueueState {
                name: DEFAULT_TASK_QUEUE.to_owned(),
                paused: false,
                paused_until: None,
                concurrency: None,
                configured: None,
                consume: true,
                running: 0,
            });
            states.sort_by(|left, right| left.name.cmp(&right.name));
        }
        Ok(states)
    }

    /// 已注册、已配置或声明过的队列名，`default` 总在其中；写错的名字在写入控制行之前被拒绝。
    pub(crate) fn known_queue(&self, name: &str) -> Result<(), QueueControlError> {
        let mut known: BTreeSet<String> = self
            .inner
            .runtime
            .queue_slots
            .states()
            .into_iter()
            .map(|slot| slot.name)
            .collect();
        known.insert(DEFAULT_TASK_QUEUE.to_owned());
        if let Ok(tasks) = crate::task::validate_registry() {
            known.extend(tasks.queues().into_iter().map(str::to_owned));
        }
        if name.len() <= MAX_TASK_QUEUE_NAME_BYTES && known.contains(name) {
            return Ok(());
        }
        Err(QueueControlError::UnknownQueue {
            name: name.chars().take(MAX_TASK_QUEUE_NAME_BYTES).collect(),
            known: known.into_iter().collect::<Vec<_>>().join(", "),
        })
    }

    /// 读回控制行，应用到本机队列计数器并发布维护快照；后台循环、每次写入之后与 `queue_states` 都走这里。
    pub(in crate::task::service) async fn refresh_queue_control(
        &self,
    ) -> Result<Vec<ControlRow>, ControlFault> {
        let read = self.control_rows().await;
        self.publish_maintenance(read.as_deref().ok()).await;
        let rows = read?;
        let mut paused = BTreeSet::new();
        let mut paused_crons = HashSet::new();
        let mut limits = BTreeMap::new();
        let ceiling = self.inner.settings.concurrency;
        for row in &rows {
            match row.kind {
                ControlKind::QueuePause => {
                    paused.insert(row.name.clone());
                }
                ControlKind::QueueConcurrency => {
                    let limit = usize::try_from(row.state).unwrap_or(ceiling);
                    limits.insert(row.name.clone(), limit.min(ceiling).max(1));
                }
                ControlKind::CronPause => {
                    if let Ok(id) = row.name.parse::<CronScheduleId>() {
                        paused_crons.insert(id);
                    }
                }
                _ => {}
            }
        }
        let queue_changed = self.inner.runtime.queue_slots.apply(&paused, &limits);
        let cron_changed = self.inner.runtime.cron.apply_paused(&paused_crons);
        if queue_changed || cron_changed {
            self.inner.runtime.notify.notify_one();
        }
        Ok(rows)
    }

    /// 后台轮询控制行直至停机或服务销毁；读取失败时维持上一轮已生效的队列暂停与维护状态。
    pub(in crate::task::service) fn spawn_queue_control(&self) {
        let inner = Arc::downgrade(&self.inner);
        let stopped = self.inner.runtime.lease_stop.clone();
        let _ = self.inner.runtime.remote_tasks.spawn(async move {
            let mut failing = false;
            loop {
                let Some(inner) = inner.upgrade().filter(running) else {
                    return;
                };
                let service = TaskService { inner };
                let refreshed = service.refresh_queue_control().await;
                let interval = service.control_refresh_interval();
                drop(service);
                if let (Err(error), false) = (&refreshed, failing) {
                    tracing::warn!(?error, "reading the Task control rows failed; queue control and maintenance keep the last known state");
                }
                failing = refreshed.is_err();
                tokio::select! {
                    () = stopped.cancelled() => return,
                    () = tokio::time::sleep(interval) => {}
                }
            }
        });
    }
}

fn running(inner: &Arc<ServiceInner>) -> bool {
    !inner.runtime.stopping.load(Ordering::Acquire)
}
