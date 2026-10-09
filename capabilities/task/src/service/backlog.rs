use super::TaskService;
use crate::TaskControlError;

/// 持久存储里一个声明（identity 与 version）未结束的记录数，含已排期、排队、执行中与等待子任务的记录；
/// Redis 存储不计入被 Map 并发上限挡住、暂未入队的 child。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TaskBacklog {
    pub identity: String,
    pub version: u32,
    pub unfinished: u64,
}

impl TaskService {
    /// 按声明统计共享存储里的积压，各进程读到同一结论；每次调用是一次聚合查询，供运维接口与定时采样使用。
    /// 内存模式没有持久记录，返回空列表；不按状态或队列细分，本进程负载看 `kxed_task_*` 指标。
    pub async fn backlog(&self) -> Result<Vec<TaskBacklog>, TaskControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok(Vec::new());
        };
        let counts = tokio::time::timeout(
            self.inner.settings.control_deadline(),
            durable.store.identity_census(),
        )
        .await
        .map_err(|_| TaskControlError::Timeout)?
        .map_err(TaskControlError::Storage)?;
        let mut backlog: Vec<TaskBacklog> = counts
            .into_iter()
            .map(|count| TaskBacklog {
                identity: count.identity,
                version: count.version,
                unfinished: count.pending,
            })
            .collect();
        backlog.sort();
        Ok(backlog)
    }
}
