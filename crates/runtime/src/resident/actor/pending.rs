use super::{CallReply, Envelope};
use crate::resident::error::ResidentCallError;
use crate::resident::table::MailboxPermit;
use crate::resident::Resident;
use tokio::sync::oneshot;

/// 单条排队消息除按类型计算的槽位外的固定字节开销：含 oneshot 计数与状态字、两个 waker、`Box<dyn Any>` 胖指针及堆分配对齐余量。
const MESSAGE_OVERHEAD: usize = 128;

/// 一条消息占用的邮箱字节：编码负载之外，装箱的 `Envelope<R>` 与 oneshot 里的 `CallReply<R>` 也常驻内存。
/// 只按编码长度计费时 0 字节调用不受预算约束。Notify 没有 oneshot，按同一上界计费。
pub(crate) fn mailbox_charge<R: Resident>(encoded_len: usize) -> usize {
    encoded_len
        .saturating_add(std::mem::size_of::<Envelope<R>>())
        .saturating_add(std::mem::size_of::<CallReply<R>>())
        .saturating_add(MESSAGE_OVERHEAD)
}

/// 绑定调用载荷与应答通道；当 actor 任务被强制取消或提前退出时，由 `Drop` 自动退回未执行调用（`Unavailable`）或标记执行中断（`Interrupted`）。
pub(crate) struct PendingCall<R: Resident> {
    call: Option<R::Call>,
    reply: Option<oneshot::Sender<CallReply<R>>>,
    _budget: Option<MailboxPermit>,
    span: tracing::Span,
}

impl<R: Resident> PendingCall<R> {
    /// 捕获当前调用方的追踪 span，使跨任务执行的 `handle` 挂接在同一调用链下。
    pub(crate) fn new(call: R::Call, reply: oneshot::Sender<CallReply<R>>) -> Self {
        Self {
            call: Some(call),
            reply: Some(reply),
            _budget: None,
            span: tracing::Span::current(),
        }
    }

    pub(crate) fn span(&self) -> tracing::Span {
        self.span.clone()
    }

    /// 绑定邮箱字节预算，随这次调用被处理或丢弃时归还。
    pub(crate) fn with_budget(mut self, budget: MailboxPermit) -> Self {
        self._budget = Some(budget);
        self
    }

    /// 回执接收端已被丢弃：本地调用方等满截止时间，或远端 owner 的入站等待已到期。
    pub(crate) fn abandoned(&self) -> bool {
        self.reply.as_ref().is_some_and(oneshot::Sender::is_closed)
    }

    /// 取出调用交给 handler；此后被丢弃即按「可能已执行」回答。
    pub(crate) fn begin(&mut self) -> R::Call {
        self.call.take().expect("a pending call is begun once")
    }

    pub(crate) fn finish(mut self, result: Result<R::Reply, ResidentCallError<R::Error>>) {
        self.send(CallReply::Done(result));
    }

    pub(crate) fn hand_back(mut self, error: ResidentCallError<R::Error>) {
        let call = self
            .call
            .take()
            .expect("only an unbegun call is handed back");
        self.send(CallReply::Returned(error, call));
    }

    /// 投递被邮箱拒绝时取回调用：这条路径上调用方不等回执。
    pub(crate) fn into_call(mut self) -> R::Call {
        self.reply = None;
        self.call.take().expect("a rejected call was never begun")
    }

    fn send(&mut self, outcome: CallReply<R>) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(outcome);
        }
    }
}

impl<R: Resident> Drop for PendingCall<R> {
    fn drop(&mut self) {
        let outcome = match self.call.take() {
            Some(call) => CallReply::Returned(ResidentCallError::Unavailable, call),
            None => CallReply::Done(Err(ResidentCallError::Interrupted)),
        };
        self.send(outcome);
    }
}
