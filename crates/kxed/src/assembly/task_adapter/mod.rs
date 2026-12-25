mod pool;

use bytes::Bytes;
use kxed_runtime::fabric::{
    AskError, Dest, FabricHandle, HANDLER_PANIC_PAYLOAD, KIND_TASK_EXECUTE, NodeId,
    ProcessCapabilities,
};
use kxed_runtime::task::{
    LocalTaskAdapter, MAX_REMOTE_ENCODED_BYTES, RemoteExecuteError, RemoteExecuteFuture,
    TaskAffinity, TaskRoute, TaskRouteAdapter,
};
use pool::RoutePool;
use std::time::Duration;

/// 声明期的 `MAX_REMOTE_ENCODED_BYTES` fail-closed 只有在它真的落在 Fabric 单帧上限之内时才成立；两个常量分属两个 crate，这里把它们绑在编译期。
const _: () = assert!(MAX_REMOTE_ENCODED_BYTES < kxed_runtime::fabric::MAX_PAYLOAD);

/// 发送前被拒时改投次优候选的最大轮数。选路快照按 100ms 采样再经 gossip 传播，滞后窗口内所有 Task 会打向同一个远端；轮数太多则把一次 attempt 的 deadline 切得过碎。
const MAX_ROUTE_ATTEMPTS: usize = 3;

/// 视图未变时亲和重试打的是同一个目标，退避取剩余预算的这一份额：轮数固定，除数比轮数大一档，三轮退避之和仍留有余量给最后一次 ask 本身。
const AFFINE_BACKOFF_DIVISOR: u32 = 2 * MAX_ROUTE_ATTEMPTS as u32;

/// facade 私有 adapter：选路用负载快照，不把 NodeId 交给业务代码。
#[derive(Clone)]
pub(crate) struct FabricTaskAdapter {
    fabric: FabricHandle,
    reserved: RoutePool,
}

impl FabricTaskAdapter {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        Self {
            fabric,
            reserved: RoutePool::new(),
        }
    }

    /// 与 `route()` 用同一个活体快照选目标：过滤掉本机与已排除节点，再按 `(depth + 本地在途预留, node)` 取最小者。
    /// 本地预留可防止快照未更新时并发提交集中打向同一远端。
    fn select(&self, excluded: &[NodeId]) -> Option<NodeId> {
        let local = self.fabric.local_id();
        self.fabric
            .eligible_task_load_snapshot()
            .iter()
            .filter(|(node, _)| *node != local && !excluded.contains(node))
            .map(|(node, depth)| (*node, self.reserved.adjusted_depth(*node, *depth)))
            .min_by_key(|(node, depth)| (*depth, *node))
            .map(|(node, _)| node)
    }

    /// 与 Resident 归属共用同一次 HRW：namespace 取 `Resident::NAME`、id 取实体 id 文本。
    /// drain 中的 host 仍是 Resident 候选但不收新 Task，从 HRW 输入里剔除它只移动它名下的 key。
    /// 放置面 degraded 或剩余候选为空时返回 `None`，表示这一刻没有亲和判定可言。
    fn affine_owner(&self, affinity: &TaskAffinity, excluded: &[NodeId]) -> Option<NodeId> {
        let hosts = self.fabric.resident_hosts();
        if hosts.is_degraded() {
            return None;
        }
        let digest =
            kxed_runtime::fabric::placement::key_digest(affinity.namespace(), affinity.key_str());
        let nodes: Vec<NodeId> = hosts
            .as_slice()
            .iter()
            .map(|(node, _)| *node)
            .filter(|node| !excluded.contains(node) && self.fabric.is_work_intake_open_on(*node))
            .collect();
        kxed_runtime::fabric::placement::hrw_winner(digest, &nodes)
    }

    /// 放置面不可用时退回本机而不是让整条链失败：Task 自己有重试与 ledger。
    /// 本机没有 execution 资格则不能退回本机，只能沿远端路径走。
    fn route_affine(&self, affinity: &TaskAffinity) -> TaskRoute {
        let owner = self.affine_owner(affinity, &[]);
        if !self.allows_local_execution() {
            return if owner.is_some() {
                TaskRoute::Affine
            } else {
                TaskRoute::Remote
            };
        }
        match owner {
            Some(owner) if owner != self.fabric.local_id() => TaskRoute::Affine,
            _ => TaskRoute::Local,
        }
    }

    /// 一次 ask，带在途预留；预留只在这次调用期间成立，用于把并发提交摊开。
    async fn ask_once(&self, target: NodeId, request: Bytes, remaining: Duration) -> Attempt {
        let reply = {
            let _reservation = self.reserved.reserve(target);
            self.fabric
                .ask(Dest::Node(target), KIND_TASK_EXECUTE, request, remaining)
                .await
        };
        classify(reply)
    }

    /// 亲和投递：目标由 HRW 唯一决定，换成最闲节点会让亲和无效且无声，耗尽轮数后交回 `RetryPolicy`。
    /// 打不通时退避后按当前视图重算 HRW，视图没变目标就不变；目标以 Closed 拒收说明它已退出新工作，剔除它重算。
    async fn execute_affine(
        &self,
        request: Bytes,
        expires_at: tokio::time::Instant,
        affinity: &TaskAffinity,
        mut target: NodeId,
    ) -> Result<Bytes, RemoteExecuteError> {
        let mut withdrawn = Vec::new();
        for round in 1..=MAX_ROUTE_ATTEMPTS {
            let remaining = expires_at.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(RemoteExecuteError::Indeterminate);
            }
            match self.ask_once(target, request.clone(), remaining).await {
                Attempt::Done(result) => return result,
                Attempt::Withdrawn => {
                    withdrawn.push(target);
                    match self.affine_owner(affinity, &withdrawn) {
                        Some(owner) if owner == self.fabric.local_id() => {
                            return Err(RemoteExecuteError::LocalOwner);
                        }
                        Some(owner) => target = owner,
                        None => return self.execute_balanced(request, expires_at).await,
                    }
                }
                Attempt::NextCandidate if round == MAX_ROUTE_ATTEMPTS => break,
                // PeerDead 与 NoRoute 立刻返回，紧挨着重发同一个目标只会连吃三次同样的拒绝；退避从本次 attempt 的剩余预算里切，不写死常量。
                Attempt::NextCandidate => {
                    let remaining =
                        expires_at.saturating_duration_since(tokio::time::Instant::now());
                    tokio::time::sleep(remaining / AFFINE_BACKOFF_DIVISOR).await;
                    // 退避期间 membership 可能已移走失联目标；算不出判据时留在原目标，不改投最闲节点。
                    match self.affine_owner(affinity, &withdrawn) {
                        Some(owner) if owner == self.fabric.local_id() => {
                            return Err(RemoteExecuteError::LocalOwner);
                        }
                        Some(owner) => target = owner,
                        None => {}
                    }
                }
            }
        }
        Err(RemoteExecuteError::AffinityUnavailable)
    }

    /// 负载投递：目标是当前最闲的合格节点，被拒时逐个排除改投次优候选。
    async fn execute_balanced(
        &self,
        request: Bytes,
        expires_at: tokio::time::Instant,
    ) -> Result<Bytes, RemoteExecuteError> {
        let mut excluded = Vec::new();
        loop {
            let Some(target) = self.select(&excluded) else {
                return Err(self.no_target());
            };
            let remaining = expires_at.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(RemoteExecuteError::Indeterminate);
            }
            match self.ask_once(target, request.clone(), remaining).await {
                Attempt::Done(result) => return result,
                Attempt::NextCandidate | Attempt::Withdrawn => {
                    excluded.push(target);
                    if excluded.len() >= MAX_ROUTE_ATTEMPTS {
                        return Err(self.no_target());
                    }
                }
            }
        }
    }

    /// 没有可达的 execution peer 时的结局：本机有 execution 资格才允许回落本机执行，否则一个声明为 scheduling-only 的进程会照样跑业务 handler。
    fn no_target(&self) -> RemoteExecuteError {
        if self.allows_local_execution() {
            RemoteExecuteError::NotAttempted
        } else {
            RemoteExecuteError::NoExecutor
        }
    }
}

impl TaskRouteAdapter for FabricTaskAdapter {
    fn route(&self, affinity: Option<&TaskAffinity>) -> TaskRoute {
        if let Some(affinity) = affinity {
            return self.route_affine(affinity);
        }
        // execution 资格是进程能力声明而不是负载偏好：没有它就绝不本机执行，让 dispatch 走远端路径并在无候选时落成终态 NoExecutor。
        if !self.allows_local_execution() {
            return TaskRoute::Remote;
        }
        let local = self.fabric.local_id();
        let remote = self
            .fabric
            .eligible_task_load_snapshot()
            .iter()
            .map(|(node, depth)| (*node, self.reserved.adjusted_depth(*node, *depth)))
            .min_by_key(|(node, depth)| (*depth, *node))
            .is_some_and(|(node, _)| node != local);
        if remote {
            TaskRoute::Remote
        } else {
            LocalTaskAdapter.route(None)
        }
    }

    fn allows_local_execution(&self) -> bool {
        self.fabric
            .capabilities()
            .contains(ProcessCapabilities::TASK_EXECUTION)
    }

    /// 亲和目标算不出来（放置面 degraded 或候选集为空）时退回负载选路，与 `route_affine` 在同一情形下退回 `Local` 同源；只有「算出了目标但打不通」才 fail-closed，记 `kxed_task_remote_execute_total{outcome="affinity_unavailable"}`。
    fn execute_remote(
        &self,
        request: Bytes,
        deadline: Duration,
        affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let adapter = self.clone();
        Box::pin(async move {
            // 轮次共用一个绝对时刻：每轮各给一次完整 remote_deadline 会让一次 attempt 的墙钟上限翻倍，coordinator 的 retry 与 context deadline 随之失真。
            let expires_at = tokio::time::Instant::now() + deadline;
            let target = affinity
                .as_ref()
                .and_then(|key| adapter.affine_owner(key, &[]));
            match (affinity.as_ref(), target) {
                (Some(key), Some(target)) => {
                    adapter
                        .execute_affine(request, expires_at, key, target)
                        .await
                }
                _ => adapter.execute_balanced(request, expires_at).await,
            }
        })
    }
}

enum Attempt {
    Done(Result<Bytes, RemoteExecuteError>),
    NextCandidate,
    /// 目标以 Closed 拒收：它已退出新工作（drain 中或已停止），handler 没跑过。
    Withdrawn,
}

/// 发送前失败表示 handler 一次也没跑过，可以改投次优候选；其余结局立即返回。
fn classify(reply: Result<Bytes, AskError>) -> Attempt {
    match reply {
        Ok(bytes) => Attempt::Done(Ok(bytes)),
        // Timeout 与 Interrupted 是「帧已交给传输层、结果未知」的结局；TooLarge 与 Handler 只可能来自 handler 跑完之后的应答，同样不能当成从未尝试而在本机重跑一次副作用。
        Err(AskError::Timeout | AskError::Interrupted | AskError::TooLarge) => {
            Attempt::Done(Err(RemoteExecuteError::Indeterminate))
        }
        Err(AskError::Handler(payload)) if payload == HANDLER_PANIC_PAYLOAD => {
            Attempt::Done(Err(RemoteExecuteError::Panic))
        }
        Err(AskError::Handler(_)) => Attempt::Done(Err(RemoteExecuteError::Indeterminate)),
        Err(AskError::Closed) => Attempt::Withdrawn,
        Err(AskError::Busy | AskError::Overloaded | AskError::PeerDead | AskError::NoRoute) => {
            Attempt::NextCandidate
        }
    }
}

#[cfg(test)]
mod tests;
