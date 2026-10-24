use bytes::Bytes;
use futures_util::stream::BoxStream;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// owner 进程的不透明标识。facade 往里装 `NodeId` 的 16 字节，`kxed-task` 只做
/// 相等比较与原样转发，不解释内容；业务 API 因此拿不到 NodeId。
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

/// 每种控制操作各占一条 wire kind，由 facade 负责映射。status 与 result 是
/// 纯读，cancel 幂等，progress 重写同一份进度，因此重发都安全。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskControlOperation {
    Status,
    Result,
    Cancel,
    /// 转发执行的 attempt 把 `ctx.checkpoint` 的进度送回持有该 attempt 的进程。
    Progress,
}

/// 控制请求没有拿到应答的两种结局。两者都不允许调用方推断 Task 的执行结果，
/// 区分只用于说明重发是否可能造成第二次投递。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskControlUnreachable {
    /// 请求确定没有到达 owner 的 handler：发送前被拒或本地编码失败。
    NotDelivered,
    /// 请求已经交给传输层但结果未知。
    Indeterminate,
}

/// 扇出里单个成员的结果：它的应答字节，或者它为什么没有给出结论。
pub type TaskControlReply = (TaskOwnerTag, Result<Bytes, TaskControlUnreachable>);

pub type TaskControlFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, TaskControlUnreachable>> + Send>>;

pub type TaskControlFanout = BoxStream<'static, TaskControlReply>;

/// 跨进程 Task 控制面的 SPI。请求与应答都是 `kxed-task` 自己编解码的不透明
/// 字节，实现者只负责路由与并发上限。
pub trait TaskControlAdapter: Send + Sync + 'static {
    /// 持久存储变更提示只缩短等待，丢失时由存储轮询恢复，不携带执行结果或租约。
    fn notify_storage(&self, _wire: Bytes) {}

    /// 新任务只需唤醒一个额外领取者，host 可据此避免所有成员争抢同一批记录。
    fn notify_admission(&self, wire: Bytes) {
        self.notify_storage(wire);
    }

    /// 向除本机以外的全部成员各发一次，按应答到达顺序逐个产出，并发上限由实现者施加。
    /// 不可达的成员也要产出一项：少一个成员的结论，`lookup_task` 就不能断言记录不存在。
    /// 调用方 drop 流即取消尚未完成的请求。
    fn broadcast(
        &self,
        op: TaskControlOperation,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFanout;

    /// 已经解析出 owner 之后的单目标投递。
    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOperation,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture;
}

/// `N=1` 默认实现：没有对端，扇出恒为空、单目标投递恒未送达，`lookup_task` 的行为
/// 与「不接入跨进程控制面」的历史版本完全一致。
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

/// facade 注入用的包装，与 [`crate::InstalledTaskAdapter`] 同形。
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
