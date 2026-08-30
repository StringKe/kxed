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
            let dest = Dest::Node(fabric.least_busy());
            if dest == Dest::Node(fabric.local_id()) {
                return Err(TaskSubmitError::NoExecutor);
            }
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
