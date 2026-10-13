//! 积压告警：每分钟用 `TaskService::backlog()` 读共享存储里 `ExportReport` 等待领取的条数，超过阈值发布业务事件。
//! 积压统计读的是共享存储，各进程得到同一结论；阈值按声明写在计划的输入里，改阈值就是改这一行计划。

use crate::jobs::ExportReport;
use kxed::prelude::*;
use kxed::task::{TaskService, TaskSpec};

pub(crate) const PLAN: &str = "report-backlog";
pub(crate) const REPORT_BACKLOG_LIMIT: u64 = 100;

#[derive(Serialize, Deserialize)]
pub(crate) struct WatchReportBacklog {
    pub(crate) limit: u64,
}

/// 积压超过阈值时发布；订阅者负责通知值班或扩容，本示例只发布不订阅。
#[event]
pub(crate) struct ReportBacklogHigh {
    pub(crate) queued: u64,
    pub(crate) limit: u64,
}

#[task(max_input = 64)]
impl NormalTask for WatchReportBacklog {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let backlog = ctx.require_state::<TaskService>()?.backlog().await?;
        let queued = backlog
            .iter()
            .filter(|row| row.name == ExportReport::NAME)
            .map(|row| row.queued)
            .sum::<u64>();
        if queued > self.limit {
            ctx.emit(ReportBacklogHigh {
                queued,
                limit: self.limit,
            })
            .await?;
        }
        Ok(())
    }
}
