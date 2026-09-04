use bytes::Bytes;
use kxed_fabric::{AskErr, Dest, FabricHandle, HANDLER_PANIC_PAYLOAD, KIND_TASK_EXECUTE};
use kxed_task::{
    LocalTaskAdapter, RemoteExecuteError, RemoteExecuteFuture, TaskRoute, TaskRouteAdapter,
    MAX_REMOTE_ENCODED_BYTES,
};
use std::time::Duration;

/// 声明期的 `MAX_REMOTE_ENCODED_BYTES` fail-closed 只有在它真的落在 Fabric
/// 单帧上限之内时才成立；两个常量分属两个 crate，这里把它们绑在编译期。
const _: () = assert!(MAX_REMOTE_ENCODED_BYTES < kxed_fabric::MAX_PAYLOAD);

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
                return Err(RemoteExecuteError::NotAttempted);
            };
            let dest = Dest::Node(target);
            match fabric.ask(dest, KIND_TASK_EXECUTE, request, deadline).await {
                Ok(reply) => Ok(reply),
                // Timeout 与 Interrupted 是唯二「帧已交给传输层、结果未知」的
                // 结局；其余都在 handler 之前失败，coordinator 回落本机是安全的。
                Err(AskErr::Timeout | AskErr::Interrupted) => {
                    Err(RemoteExecuteError::Indeterminate)
                }
                Err(AskErr::Handler(payload)) if payload == HANDLER_PANIC_PAYLOAD => {
                    Err(RemoteExecuteError::Panic)
                }
                Err(_) => Err(RemoteExecuteError::NotAttempted),
            }
        })
    }
}
