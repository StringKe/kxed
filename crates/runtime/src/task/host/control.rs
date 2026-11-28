use bytes::Bytes;
use futures_util::stream::BoxStream;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// 任务持有节点的不透明 16 字节标签，由宿主装入节点标识并在控制面原样比对与转发。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TaskOwnerTag([u8; 16]);

impl TaskOwnerTag {
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// 跨进程控制操作类型；所有操作均具备只读或幂等语义，支持安全重发。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskControlOperation {
    Status,
    Result,
    Cancel,
    /// 将远端执行尝试中 `ctx.checkpoint` 写入的进度回传至协调进程。
    Progress,
}

/// 跨进程控制请求未取得应答的原因分类，用于区分请求未发出与传输结局未知。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskControlUnreachable {
    /// 请求在发送前被拒绝或编码失败，确定未送达目标节点。
    NotDelivered,
    /// 请求已交付传输层但未获应答，结局未知。
    Indeterminate,
}

/// 广播扇出中单个成员返回的应答字节或不可达原因。
pub type TaskControlReply = (TaskOwnerTag, Result<Bytes, TaskControlUnreachable>);

pub type TaskControlFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, TaskControlUnreachable>> + Send>>;

pub type TaskControlFanout = BoxStream<'static, TaskControlReply>;

/// 跨进程任务控制面 SPI，负责不透明字节载荷的广播、定向投递与存储唤醒通知。
pub trait TaskControlAdapter: Send + Sync + 'static {
    /// 广播持久化存储变更提示以缩短空闲轮询等待；消息丢失不影响正确性。
    fn notify_storage(&self, _wire: Bytes) {}

    /// 通知单个空闲节点立即拉取新任务，避免全集群同时争抢同一批记录。
    fn notify_admission(&self, wire: Bytes) {
        self.notify_storage(wire);
    }

    /// 向除本机外的全部成员扇出控制请求并按到达顺序产出结果；不可达成员同样产出一项以保证回查完整性。
    fn broadcast(
        &self,
        op: TaskControlOperation,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFanout;

    /// 向已知持有节点发送单目标控制请求。
    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOperation,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture;
}

/// 单进程默认任务控制适配器：无远端对端，广播返回空流，定向发送返回 `NotDelivered`。
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTaskControlAdapter;

impl TaskControlAdapter for LocalTaskControlAdapter {
    fn broadcast(
        &self,
        _op: TaskControlOperation,
        _wire: Bytes,
        _deadline: Duration,
    ) -> TaskControlFanout {
        Box::pin(futures_util::stream::empty())
    }

    fn send_to(
        &self,
        _target: TaskOwnerTag,
        _op: TaskControlOperation,
        _wire: Bytes,
        _deadline: Duration,
    ) -> TaskControlFuture {
        Box::pin(async { Err(TaskControlUnreachable::NotDelivered) })
    }
}

/// facade 注入用的包装，与 [`crate::task::InstalledTaskAdapter`] 同形。
#[derive(Clone)]
pub struct InstalledTaskControlAdapter {
    inner: Arc<dyn TaskControlAdapter>,
}

impl InstalledTaskControlAdapter {
    pub fn new(adapter: Arc<dyn TaskControlAdapter>) -> Self {
        Self { inner: adapter }
    }

    pub fn local() -> Self {
        Self::new(Arc::new(LocalTaskControlAdapter))
    }

    pub fn inner(&self) -> Arc<dyn TaskControlAdapter> {
        self.inner.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;

    #[tokio::test]
    async fn the_n1_adapter_reports_no_members_instead_of_a_fake_answer() {
        let adapter = LocalTaskControlAdapter;
        let wire = Bytes::from_static(b"x");
        let budget = Duration::from_secs(1);
        let op = TaskControlOperation::Status;
        let fanout: Vec<_> = adapter.broadcast(op, wire.clone(), budget).collect().await;
        assert!(fanout.is_empty());
        let tag = TaskOwnerTag::from_bytes([0; 16]);
        let single = adapter.send_to(tag, op, wire, budget).await;
        assert_eq!(single, Err(TaskControlUnreachable::NotDelivered));
    }
}
