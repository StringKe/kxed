use bytes::Bytes;
use futures_util::stream::{Stream, StreamExt};
use kxed_runtime::fabric::{
    AskError, Dest, FabricHandle, NodeId, KIND_TASK_CANCEL, KIND_TASK_PROGRESS, KIND_TASK_RESULT,
    KIND_TASK_SETTLE, KIND_TASK_STATUS,
};
use kxed_runtime::task::{
    TaskControlAdapter, TaskControlFanout, TaskControlFuture, TaskControlOperation,
    TaskControlReply, TaskControlUnreachable, TaskOwnerTag,
};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 一次 lookup 扇出的并发上限。活进程上限是 32，全并发会让一个 lookup 同时占 31 条 ask 通道，挤掉执行面的在途预算。
/// 全部 ask 共用一个 control_timeout，到期仍未发出的对端记为未送达：卡住的对端占满并发槽时，查询也不会成倍拉长。
const FANOUT_CONCURRENCY: usize = 8;

/// facade 私有控制面 adapter：把 owner 的 `NodeId` 装进不透明 tag，`kxed-runtime::task` 与业务代码都拿不到 NodeId。
#[derive(Clone)]
pub(crate) struct FabricTaskControlAdapter {
    fabric: FabricHandle,
    admission_cursor: Arc<AtomicUsize>,
}

impl FabricTaskControlAdapter {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        Self {
            fabric,
            admission_cursor: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl TaskControlAdapter for FabricTaskControlAdapter {
    fn notify_admission(&self, wire: Bytes) {
        let local = self.fabric.local_id();
        // 只有具备执行资格的成员会领取，提示落到网关等进程上等于丢掉这次唤醒。
        let peers: Vec<_> = self
            .fabric
            .eligible_task_executors()
            .into_iter()
            .filter(|peer| *peer != local)
            .collect();
        if !peers.is_empty() {
            let index = self.admission_cursor.fetch_add(1, Ordering::Relaxed) % peers.len();
            // 存储仍决定归属；轮转提示只减少空闲等待和同时领取造成的事务争抢。
            let _ = self
                .fabric
                .tell(Dest::Node(peers[index]), KIND_TASK_SETTLE, wire);
        }
    }

    fn notify_storage(&self, wire: Bytes) {
        let local = self.fabric.local_id();
        for peer in self
            .fabric
            .live_nodes()
            .into_iter()
            .filter(|peer| *peer != local)
        {
            // 提示不重试、不占 ask 槽；背压或断线时依靠持久存储轮询恢复。
            let _ = self
                .fabric
                .tell(Dest::Node(peer), KIND_TASK_SETTLE, wire.clone());
        }
    }

    fn broadcast(
        &self,
        op: TaskControlOperation,
        request: Bytes,
        deadline: Duration,
    ) -> TaskControlFanout {
        let local = self.fabric.local_id();
        let targets: Vec<NodeId> = self
            .fabric
            .live_nodes()
            .into_iter()
            .filter(|node| *node != local)
            .collect();
        let fabric = self.fabric.clone();
        let kind = wire_kind(op);
        fan_out(targets, deadline, move |target, remaining| {
            let fabric = fabric.clone();
            let request = request.clone();
            async move {
                fabric
                    .ask(Dest::Node(target), kind, request, remaining)
                    .await
            }
        })
        .boxed()
    }

    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOperation,
        request: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture {
        let fabric = self.fabric.clone();
        let dest = Dest::Node(node_of(target));
        let kind = wire_kind(op);
        Box::pin(async move {
            let reply = fabric.ask(dest, kind, request, deadline).await;
            reply.map_err(classify)
        })
    }
}

fn fan_out<F, Fut>(
    targets: Vec<NodeId>,
    deadline: Duration,
    ask: F,
) -> impl Stream<Item = TaskControlReply> + Send + 'static
where
    F: Fn(NodeId, Duration) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Bytes, AskError>> + Send + 'static,
{
    let until = tokio::time::Instant::now() + deadline;
    futures_util::stream::iter(targets)
        .map(move |target| {
            let remaining = until.saturating_duration_since(tokio::time::Instant::now());
            let asked = (!remaining.is_zero()).then(|| ask(target, remaining));
            async move {
                let reply = match asked {
                    Some(asked) => asked.await.map_err(classify),
                    None => Err(TaskControlUnreachable::NotDelivered),
                };
                (tag_of(target), reply)
            }
        })
        .buffer_unordered(FANOUT_CONCURRENCY)
}

const fn wire_kind(op: TaskControlOperation) -> u16 {
    match op {
        TaskControlOperation::Status => KIND_TASK_STATUS,
        TaskControlOperation::Result => KIND_TASK_RESULT,
        TaskControlOperation::Cancel => KIND_TASK_CANCEL,
        TaskControlOperation::Progress => KIND_TASK_PROGRESS,
    }
}

pub(crate) fn tag_of(node: NodeId) -> TaskOwnerTag {
    TaskOwnerTag::from_bytes(node.0.to_le_bytes())
}

fn node_of(tag: TaskOwnerTag) -> NodeId {
    NodeId(u128::from_le_bytes(*tag.as_bytes()))
}

/// 发送前被拒与背压都表示请求没有到达 owner 的 handler；其余结局结果未知。
/// 两者都不允许调用方推断 Task 的执行结果，区分只用于说明重发的安全性。
fn classify(error: AskError) -> TaskControlUnreachable {
    if error.is_never_delivered() || error.is_backpressure() {
        TaskControlUnreachable::NotDelivered
    } else {
        TaskControlUnreachable::Indeterminate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owner_tag_round_trips_without_exposing_a_node_identity() {
        let node = NodeId(0x0123_4567_89ab_cdef_0011_2233_4455_6677);
        assert_eq!(node_of(tag_of(node)), node);
        assert_eq!(wire_kind(TaskControlOperation::Status), KIND_TASK_STATUS);
        assert_eq!(wire_kind(TaskControlOperation::Result), KIND_TASK_RESULT);
        assert_eq!(wire_kind(TaskControlOperation::Cancel), KIND_TASK_CANCEL);
        assert_eq!(
            wire_kind(TaskControlOperation::Progress),
            KIND_TASK_PROGRESS
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stuck_peers_beyond_the_concurrency_limit_share_one_deadline() {
        let deadline = Duration::from_secs(1);
        let stuck = (FANOUT_CONCURRENCY * 2) as u128;
        let targets: Vec<NodeId> = (1..=stuck + 1).map(NodeId).collect();
        let started = tokio::time::Instant::now();
        let replies: Vec<_> = fan_out(targets, deadline, |_target, remaining| async move {
            tokio::time::sleep(remaining).await;
            Err::<Bytes, _>(AskError::Timeout)
        })
        .collect()
        .await;
        assert_eq!(started.elapsed(), deadline);
        let unsent = replies
            .iter()
            .filter(|(_, reply)| *reply == Err(TaskControlUnreachable::NotDelivered))
            .count();
        assert_eq!(replies.len(), stuck as usize + 1);
        assert_eq!(unsent, replies.len() - FANOUT_CONCURRENCY);
    }

    #[test]
    fn transport_failures_never_become_a_task_outcome() {
        assert_eq!(
            classify(AskError::PeerDead),
            TaskControlUnreachable::NotDelivered
        );
        assert_eq!(
            classify(AskError::Busy),
            TaskControlUnreachable::NotDelivered
        );
        assert_eq!(
            classify(AskError::Timeout),
            TaskControlUnreachable::Indeterminate
        );
        assert_eq!(
            classify(AskError::Interrupted),
            TaskControlUnreachable::Indeterminate
        );
    }
}
