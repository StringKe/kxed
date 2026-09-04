//! 放置变化的业务侧订阅。框架不保存实体清单，无法在「获得归属」时自动激活；
//! 业务持有清单，缺的只是一个「归属可能变了」的唤醒点与一个「这个 key 现在归
//! 不归我」的只读查询，这里给出前者。

use tokio::sync::watch;

/// 放置视图变化的订阅端。只暴露 epoch，不泄漏 `NodeId`、候选集或 owner——
/// 归属计算属于框架内部 Fabric，业务只需要知道「变了，该重新检查了」。
pub struct PlacementWatch {
    receiver: watch::Receiver<u64>,
}

impl PlacementWatch {
    pub(crate) fn new(receiver: watch::Receiver<u64>) -> Self {
        Self { receiver }
    }

    /// 当前视图 epoch；只用于判重与日志，不构成任何归属结论。
    pub fn epoch(&self) -> u64 {
        *self.receiver.borrow()
    }

    /// 等待下一次视图发布。发送端随 `ResidentService` 一起消失时立即返回，
    /// 调用方的扫描循环因此不会永久挂起。
    pub async fn changed(&mut self) {
        let _ = self.receiver.changed().await;
    }
}
