use crate::TaskSubmitError;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// N=1 只返回本机 route；Remote 不携带 NodeId，避免业务 API 选择执行面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRoute {
    Local,
    Remote,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteExecuteRequest {
    pub kind: u16,
    pub result_limit: u32,
    pub payload: Bytes,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RemoteExecuteReply {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    Codec,
    Panic,
    Lost,
}

pub type RemoteExecuteFuture = Pin<Box<dyn Future<Output = Result<Bytes, TaskSubmitError>> + Send>>;

pub trait TaskRouteAdapter: Send + Sync {
    fn route(&self) -> TaskRoute;
    fn execute_remote(&self, request: Bytes, deadline: Duration) -> RemoteExecuteFuture;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTaskAdapter;

impl TaskRouteAdapter for LocalTaskAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Local
    }

    fn execute_remote(&self, _request: Bytes, _deadline: Duration) -> RemoteExecuteFuture {
        Box::pin(async { Err(TaskSubmitError::NoExecutor) })
    }
}

#[derive(Clone)]
pub struct InstalledTaskAdapter {
    inner: Arc<dyn TaskRouteAdapter>,
}

impl InstalledTaskAdapter {
    pub fn new(adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        Self { inner: adapter }
    }

    pub fn local() -> Self {
        Self::new(Arc::new(LocalTaskAdapter))
    }

    pub fn inner(&self) -> Arc<dyn TaskRouteAdapter> {
        self.inner.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalTaskAdapter, TaskRoute, TaskRouteAdapter};

    #[test]
    fn n1_adapter_never_exposes_a_remote_identity() {
        assert_eq!(LocalTaskAdapter.route(), TaskRoute::Local);
    }
}
