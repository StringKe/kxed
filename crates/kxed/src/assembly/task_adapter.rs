use bytes::Bytes;
use kxed_fabric::{AskErr, Dest, FabricHandle, KIND_TASK_EXECUTE};
use kxed_task::{
    LocalTaskAdapter, RemoteExecuteFuture, TaskRoute, TaskRouteAdapter, TaskSubmitError,
};
use std::time::Duration;

/// facade 私有 adapter：选路用负载快照，不把 NodeId 交给业务代码。
pub(crate) struct FabricTaskAdapter {
    fabric: FabricHandle,
}

impl FabricTaskAdapter {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        Self { fabric }
    }
}

impl TaskRouteAdapter for FabricTaskAdapter {
    fn route(&self) -> TaskRoute {
        let local = self.fabric.local_id();
        let remote = self
            .fabric
            .eligible_task_loads()
            .into_iter()
            .min_by_key(|(node, depth)| (*depth, *node))
            .is_some_and(|(node, _)| node != local);
        if remote {
            TaskRoute::Remote
        } else {
            LocalTaskAdapter.route()
        }
    }

    fn execute_remote(&self, request: Bytes, deadline: Duration) -> RemoteExecuteFuture {
        let fabric = self.fabric.clone();
        Box::pin(async move {
            // 与 route() 用同一个活体快照（eligible_task_load_snapshot）选目标，
            // 过滤掉本机后取 (depth, node) 最小者；不再读 least_busy() 的独立缓存，
            // 避免两次判定各自看到不同的“最新状态”而互相矛盾导致 NoExecutor 误判。
            let local = fabric.local_id();
            let target = fabric
                .eligible_task_load_snapshot()
                .iter()
                .filter(|(node, _)| *node != local)
                .min_by_key(|(node, depth)| (*depth, *node))
                .map(|(node, _)| *node);
            let Some(target) = target else {
                return Err(TaskSubmitError::NoExecutor);
            };
            let dest = Dest::Node(target);
            match fabric.ask(dest, KIND_TASK_EXECUTE, request, deadline).await {
                Ok(reply) => Ok(reply),
                Err(AskErr::Busy | AskErr::Overloaded | AskErr::Timeout) => {
                    Err(TaskSubmitError::AdmissionTimeout)
                }
                Err(AskErr::TooLarge) => Err(TaskSubmitError::TooLarge),
                Err(_) => Err(TaskSubmitError::NoExecutor),
            }
        })
    }
}
