//! Fly 队列页与死信页的数据面。Fly 不依赖 `kxed-runtime::task`，只认识 `QueueAdmin`；这里用 `TaskService` 实现它，在 Task 之后、应用 plugin 之前启动，以 `Arc<dyn QueueAdmin>` 放进 AppState，应用 plugin 的 start 里就能取到。

use crate::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::CallFailure;
use kxed_livecell::fly::ops::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
use kxed_livecell::fly::sdui::{ComponentFuture, WarnWindow};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use kxed_plugins::livecell::{CronAdmin, CronSchedulePageView, CronScheduleView};
use kxed_runtime::task::{
    CronLookupError, CronReadError, CronScheduleId, CronTriggerError, DeadLetterCursor,
    DeadLetterQuery, QueueControlError, QueueState, TaskBacklog, TaskControlError, TaskService,
};
use std::sync::{Arc, LazyLock};

#[cfg(test)]
mod tests;

pub(crate) struct FlyQueueAdminPlugin;

impl Plugin for FlyQueueAdminPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<kxed_runtime::task::TaskPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let service = ctx.require_state::<TaskService>()?;
        let queue_admin: Arc<dyn QueueAdmin> = Arc::new(TaskQueueAdmin {
            service: service.clone(),
        });
        let cron_admin: Arc<dyn CronAdmin> = Arc::new(TaskQueueAdmin { service });
        ctx.provide(queue_admin)?;
        ctx.provide(cron_admin)?;
        Ok(())
    }
}

struct TaskQueueAdmin {
    service: Arc<TaskService>,
}

impl QueueAdmin for TaskQueueAdmin {
    fn queues(&self) -> ComponentFuture<'_, Result<Vec<QueueStatus>, ResourceError>> {
        Box::pin(async move {
            let states = self.service.queue_states().await.map_err(queue_error)?;
            let backlog = self.service.backlog().await.map_err(control_error)?;
            Ok(merge(states, backlog, |name| {
                declared_queue(&self.service, name)
            }))
        })
    }

    fn pause<'a>(&'a self, queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move { self.service.pause_queue(queue).await.map_err(queue_error) })
    }

    fn resume<'a>(&'a self, queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move { self.service.resume_queue(queue).await.map_err(queue_error) })
    }

    fn dead_letters<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<DeadLetterPage, ResourceError>> {
        Box::pin(async move {
            let after = after.map(str::parse::<DeadLetterCursor>).transpose();
            let after = after.map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?;
            let query = DeadLetterQuery {
                after,
                limit,
                ..DeadLetterQuery::default()
            };
            let page = self
                .service
                .dead_letters(query)
                .await
                .map_err(control_error)?;
            let letters = page.letters.into_iter().map(|letter| {
                let (failure_code, failure) = match letter.failure {
                    Some(failure) => (Some(failure.code.to_owned()), Some(failure.message)),
                    None => (None, None),
                };
                DeadLetter {
                    id: letter.id.to_string(),
                    name: letter.name,
                    failed_at: letter.failed_at,
                    failure_code,
                    failure,
                }
            });
            Ok(DeadLetterPage {
                letters: letters.collect(),
                next: page.next.map(|cursor| cursor.to_string()),
            })
        })
    }

    fn replay<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move {
            let replaced = self.service.requeue_dead(id).await.map_err(control_error)?;
            Ok(replaced.to_string())
        })
    }

    fn purge<'a>(&'a self, ids: &'a [String]) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        let ids = ids.iter().map(String::as_str);
        Box::pin(async move { self.service.purge_dead(ids).await.map_err(control_error) })
    }
}

impl CronAdmin for TaskQueueAdmin {
    fn schedules<'a>(
        &'a self,
        task: Option<&'a str>,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<CronSchedulePageView, ResourceError>> {
        Box::pin(async move {
            let after = after
                .map(str::parse::<CronScheduleId>)
                .transpose()
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?;
            let page = self
                .service
                .cron_schedule_page(task, after, limit)
                .await
                .map_err(cron_read_error)?;
            let rows = page
                .rows
                .into_iter()
                .map(|row| CronScheduleView {
                    id: row.info.id.to_string(),
                    name: row.info.name.unwrap_or_else(|| row.task.clone()),
                    label: row.info.label,
                    description: row.info.description,
                    task: row.task,
                    expression: row.info.expression,
                    misfire: "default".to_owned(),
                    overlap: "default".to_owned(),
                    declared: row.declared,
                    paused: row.info.paused,
                    next_fire_at: row.info.next_due,
                })
                .collect();
            Ok(CronSchedulePageView {
                rows,
                next: page.next.map(|id| id.to_string()),
            })
        })
    }

    fn trigger<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move {
            let task_id = self
                .service
                .trigger_cron(id)
                .await
                .map_err(cron_trigger_error)?;
            Ok(task_id.to_string())
        })
    }

    fn pause<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move {
            self.service
                .pause_cron(id)
                .await
                .map_err(|error| cron_lookup_error(error, "cron_pause"))
        })
    }

    fn resume<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move {
            self.service
                .resume_cron(id)
                .await
                .map_err(|error| cron_lookup_error(error, "cron_resume"))
        })
    }
}

fn cron_read_error(error: CronReadError) -> ResourceError {
    match error {
        CronReadError::InvalidLimit | CronReadError::UnknownTask(_) => {
            ResourceError::operation(ResourceErrorKind::Invalid)
        }
        _ => failed("cron_read_storage"),
    }
}

fn cron_lookup_error(error: CronLookupError, code: &'static str) -> ResourceError {
    match error {
        CronLookupError::NotFound => ResourceError::operation(ResourceErrorKind::NotFound),
        CronLookupError::InvalidId(_) => ResourceError::operation(ResourceErrorKind::Invalid),
        _ => failed(code),
    }
}

fn cron_trigger_error(error: CronTriggerError) -> ResourceError {
    match error {
        CronTriggerError::Lookup(lookup) => cron_lookup_error(lookup, "cron_trigger"),
        _ => failed("cron_trigger"),
    }
}

/// 别名名下的记录仍由当前声明领取，计入当前声明的队列（`tasks.routes` 改投过的按改投后的队列）；
/// 没有声明认领的名字不归任何队列，不计入。
fn declared_queue(service: &TaskService, name: &str) -> Option<String> {
    let tasks = kxed_runtime::task::validate_registry().ok()?;
    let declaration = tasks.get_by_name(name)?;
    let routed = service.settings().routes.get(declaration.name);
    Some(routed.map_or(declaration.queue, String::as_str).to_owned())
}

fn merge<Q: AsRef<str>>(
    states: Vec<QueueState>,
    backlog: Vec<TaskBacklog>,
    queue_of: impl Fn(&str) -> Option<Q>,
) -> Vec<QueueStatus> {
    let mut queues: Vec<QueueStatus> = states
        .into_iter()
        .map(|state| QueueStatus {
            name: state.name,
            paused: state.paused,
            paused_until: state.paused_until,
            ..QueueStatus::default()
        })
        .collect();
    for counts in backlog {
        let Some(queue) = queue_of(&counts.name) else {
            continue;
        };
        let queue = queue.as_ref();
        let at = match queues.iter().position(|row| row.name == queue) {
            Some(at) => at,
            None => {
                queues.push(QueueStatus {
                    name: queue.to_owned(),
                    ..QueueStatus::default()
                });
                queues.len() - 1
            }
        };
        let row = &mut queues[at];
        row.scheduled += counts.scheduled;
        row.queued += counts.queued;
        row.running += counts.running;
        row.waiting += counts.mapping + counts.waiting_children + counts.reducing;
    }
    queues.sort_by(|left, right| left.name.cmp(&right.name));
    queues
}

/// 存储不可用时每次打开页面都会走到这里，按时间窗口合并。
static UNAVAILABLE: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

/// 页面只显示通用的读取失败，存储错误的原文可能带连接信息，日志只记错误码。
fn failed(code: &'static str) -> ResourceError {
    if let Some(suppressed) = UNAVAILABLE.admit() {
        tracing::warn!(target: "kxed::livecell", code, suppressed, "the Fly queues or dead letters page could not reach the Task storage");
    }
    ResourceError::operation(ResourceErrorKind::Failed)
}

fn control_error(error: TaskControlError) -> ResourceError {
    match error {
        TaskControlError::NotFound => ResourceError::operation(ResourceErrorKind::NotFound),
        TaskControlError::InvalidId(_) | TaskControlError::InvalidLimit => {
            ResourceError::operation(ResourceErrorKind::Invalid)
        }
        other => failed(other.code()),
    }
}

fn queue_error(error: QueueControlError) -> ResourceError {
    match error {
        QueueControlError::UnknownQueue { .. } => {
            ResourceError::operation(ResourceErrorKind::NotFound)
        }
        QueueControlError::InvalidConcurrency { .. } | QueueControlError::InvalidDuration => {
            ResourceError::operation(ResourceErrorKind::Invalid)
        }
        other => failed(other.code()),
    }
}
