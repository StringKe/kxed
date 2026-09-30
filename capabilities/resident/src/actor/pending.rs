use super::CallReply;
use crate::error::ResidentCallError;
use crate::table::MailboxPermit;
use crate::Resident;
use tokio::sync::oneshot;

/// 一次 Call 与它的回执绑在一起。actor 被 abort 或意外退出时由 Drop 兜底回答：
/// 还没交给 handler 的调用原样交回（`Unavailable`，可换 owner 重试），已交给 handler 的
/// 回 `Interrupted`（可能已执行）。回执不会静默丢失，也不会与 owner 侧 handler panic 混同。
pub(crate) struct PendingCall<R: Resident> {
    call: Option<R::Call>,
    reply: Option<oneshot::Sender<CallReply<R>>>,
    _budget: Option<MailboxPermit>,
}

impl<R: Resident> PendingCall<R> {
    pub(crate) fn new(call: R::Call, reply: oneshot::Sender<CallReply<R>>) -> Self {
        Self {
            call: Some(call),
            reply: Some(reply),
            _budget: None,
        }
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
