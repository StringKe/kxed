use bytes::Bytes;
use futures_util::stream::FuturesUnordered;
use kxed_task::{
    InstalledTaskAdapter, LocalCronPlacement, RemoteExecuteError, RemoteExecuteFuture,
    TaskAffinity, TaskControlAdapter, TaskControlFanout, TaskControlFuture, TaskControlOperation,
    TaskControlUnreachable, TaskHandle, TaskId, TaskLookupError, TaskOwnerTag, TaskRoute,
    TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 把远端请求原样交给另一个进程内 `TaskService`：远端路径的行为在同一个测试
/// 进程里可观测，而 coordinator 侧的判据仍然走真实的 remote 分支。
pub struct ForwardAdapter {
    pub dest: Arc<TaskService>,
}

impl TaskRouteAdapter for ForwardAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let dest = self.dest.clone();
        Box::pin(async move {
            dest.accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

/// 固定失败的远端：用来锁定每一种 `RemoteExecuteError` 的收尾方式，
/// `calls` 证明 coordinator 只发了一次而不是静默重放。
pub struct DeadAdapter {
    pub error: RemoteExecuteError,
    pub calls: Arc<AtomicUsize>,
}

impl TaskRouteAdapter for DeadAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        _request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let error = self.error;
        Box::pin(async move { Err(error) })
    }
}

/// 进程内成员：一个不透明 tag 加它自己的 `TaskService`。
pub struct ControlPeer {
    pub tag: TaskOwnerTag,
    pub service: TaskService,
}

#[derive(Default)]
pub struct ControlCounts {
    pub status: AtomicUsize,
    pub result: AtomicUsize,
    pub cancel: AtomicUsize,
    pub progress: AtomicUsize,
}

impl ControlCounts {
    fn record(&self, op: TaskControlOperation) {
        self.counter(op).fetch_add(1, Ordering::AcqRel);
    }

    pub fn get(&self, op: TaskControlOperation) -> usize {
        self.counter(op).load(Ordering::Acquire)
    }

    fn counter(&self, op: TaskControlOperation) -> &AtomicUsize {
        match op {
            TaskControlOperation::Status => &self.status,
            TaskControlOperation::Result => &self.result,
            TaskControlOperation::Cancel => &self.cancel,
            TaskControlOperation::Progress => &self.progress,
        }
    }
}

pub const REACHABLE: u8 = 0;
pub const NOT_DELIVERED: u8 = 1;
pub const INDETERMINATE: u8 = 2;

/// 把控制请求原样交给同一测试进程里的另外几个 `TaskService`：非 coordinator
/// 进程的 lookup/status/result/cancel 因此可观测。`reachable` 改成非零之后
/// 所有投递都失败，用来分开「owner 说没有」与「问不到 owner」。
pub struct ForwardControlAdapter {
    pub peers: Vec<ControlPeer>,
    pub counts: Arc<ControlCounts>,
    pub reachable: Arc<AtomicU8>,
}

impl ForwardControlAdapter {
    pub fn new(peers: Vec<ControlPeer>) -> Self {
        Self {
            peers,
            counts: Arc::new(ControlCounts::default()),
            reachable: Arc::new(AtomicU8::new(REACHABLE)),
        }
    }
}

fn unreachable_for(code: u8) -> Option<TaskControlUnreachable> {
    match code {
        NOT_DELIVERED => Some(TaskControlUnreachable::NotDelivered),
        INDETERMINATE => Some(TaskControlUnreachable::Indeterminate),
        _ => None,
    }
}

/// 真实 wire 上调用方的 ask 期限先于对端应答到期，超时也归「问不到」。测试
/// adapter 必须同样在期限处截断，否则 owner 侧等待预算算错在这里看不出来。
async fn forward(
    service: TaskService,
    op: TaskControlOperation,
    request: Bytes,
    deadline: Duration,
) -> Result<Bytes, TaskControlUnreachable> {
    let call = service.accept_task_control(op, request);
    match tokio::time::timeout(deadline, call).await {
        Ok(reply) => reply.map_err(|_| TaskControlUnreachable::Indeterminate),
        Err(_) => Err(TaskControlUnreachable::Indeterminate),
    }
}

impl TaskControlAdapter for ForwardControlAdapter {
    fn broadcast(
        &self,
        op: TaskControlOperation,
        request: Bytes,
        deadline: Duration,
    ) -> TaskControlFanout {
        let targets: Vec<(TaskOwnerTag, TaskService)> = self
            .peers
            .iter()
            .map(|peer| (peer.tag, peer.service.clone()))
            .collect();
        let state = unreachable_for(self.reachable.load(Ordering::Acquire));
        let replies: FuturesUnordered<_> = targets
            .into_iter()
            .map(|(tag, service)| {
                self.counts.record(op);
                let request = request.clone();
                async move {
                    match state {
                        Some(error) => (tag, Err(error)),
                        None => (tag, forward(service, op, request, deadline).await),
                    }
                }
            })
            .collect();
        Box::pin(replies)
    }

    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOperation,
        request: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture {
        let service = self
            .peers
            .iter()
            .find(|peer| peer.tag == target)
            .map(|peer| peer.service.clone());
        let counts = self.counts.clone();
        let reachable = self.reachable.clone();
        Box::pin(async move {
            counts.record(op);
            if let Some(error) = unreachable_for(reachable.load(Ordering::Acquire)) {
                return Err(error);
            }
            match service {
                Some(service) => forward(service, op, request, deadline).await,
                None => Err(TaskControlUnreachable::NotDelivered),
            }
        })
    }
}

/// 非 coordinator 进程：本机没有任何记录，控制面全部经 adapter 打到 peer。
pub struct Follower {
    pub service: TaskService,
    pub counts: Arc<ControlCounts>,
    pub reachable: Arc<AtomicU8>,
}

impl Follower {
    pub fn new(peers: Vec<ControlPeer>) -> Self {
        Self::with_settings(TaskSettings::default(), peers)
    }

    pub fn with_settings(settings: TaskSettings, peers: Vec<ControlPeer>) -> Self {
        let adapter = ForwardControlAdapter::new(peers);
        let counts = adapter.counts.clone();
        let reachable = adapter.reachable.clone();
        let service = TaskService::with_adapters(
            settings,
            InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
            Arc::new(adapter),
        )
        .unwrap();
        Self {
            service,
            counts,
            reachable,
        }
    }

    pub async fn lookup_task<T: TaskSpec>(
        &self,
        id: TaskId,
    ) -> Result<TaskHandle<T>, TaskLookupError> {
        self.service.lookup_task::<T>(id).await
    }

    pub fn reach(&self, state: u8) {
        self.reachable.store(state, Ordering::Release);
    }
}

pub fn peer(tag: TaskOwnerTag, service: &TaskService) -> ControlPeer {
    ControlPeer {
        tag,
        service: service.clone(),
    }
}
