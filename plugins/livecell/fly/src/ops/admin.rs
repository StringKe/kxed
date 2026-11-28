use crate::ResourceError;
use kxed_livecell_sdui::ComponentFuture;
use std::time::SystemTime;

/// 一个队列的暂停状态与积压细分。积压按声明所在的队列合计共享存储里未结束的记录，各进程读到同一结论；
/// `waiting` 是 Map 与 MapReduce 在等子任务或归并的记录。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueStatus {
    pub name: String,
    pub paused: bool,
    /// 带期限的暂停自动恢复的时刻；没有暂停或一直暂停到恢复的为 `None`。
    pub paused_until: Option<SystemTime>,
    /// 按时刻排期（延迟提交、Cron 触发）且还没被领取的记录。
    pub scheduled: u64,
    /// 等待领取的记录。
    pub queued: u64,
    pub running: u64,
    pub waiting: u64,
}

impl QueueStatus {
    /// 四项之和，即这个队列未结束的记录数。
    pub fn unfinished(&self) -> u64 {
        self.scheduled + self.queued + self.running + self.waiting
    }
}

/// 一条死信。`id` 是 Task id 的文本；`failure_code` 与 `failure` 是最后一次失败的错误码与文本，结果已被回收或读不出时为 `None`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetter {
    pub id: String,
    pub name: String,
    pub failed_at: SystemTime,
    pub failure_code: Option<String>,
    pub failure: Option<String>,
}

/// 一页死信。`next` 是下一页的不透明游标，原样交回 [`QueueAdmin::dead_letters`]；为 `None` 时已读完。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadLetterPage {
    pub letters: Vec<DeadLetter>,
    pub next: Option<String>,
}

/// 队列与死信的运维面。kxed facade 在 `livecell-fly` feature 下用 `TaskService` 实现它，start 后以 `Arc<dyn QueueAdmin>` 放进 AppState；
/// 不经 kxed 的宿主自己实现。名字或 id 不存在是 `NotFound`，输入不合法是 `Invalid`，存储不可用或超时是 `Failed`。
pub trait QueueAdmin: Send + Sync + 'static {
    /// 每个声明或配置过的队列一行，按名字排序。
    fn queues(&self) -> ComponentFuture<'_, Result<Vec<QueueStatus>, ResourceError>>;

    /// 各进程在一个存储轮询间隔内停止领取这个队列的 Task，执行中的照常完成，一直暂停到 [`Self::resume`]。
    fn pause<'a>(&'a self, queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>>;

    /// 没有暂停的队列保持原样。
    fn resume<'a>(&'a self, queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>>;

    /// 第一页 `after` 为 `None`，之后传上一页的 `next`；`limit` 在 1..=100。
    fn dead_letters<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<DeadLetterPage, ResourceError>>;

    /// 用同一声明与输入重新入队并删除这条死信，返回新 Task 的 id；已不是死信时是 `NotFound`。
    fn replay<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>>;

    /// 删除仍是死信的记录，返回删除的条数，已不是死信的不计；一次至多 100 个 id。
    fn purge<'a>(&'a self, ids: &'a [String]) -> ComponentFuture<'a, Result<u64, ResourceError>>;
}
