//! 放置变化的业务侧订阅。框架不保存实体清单，无法在「获得归属」时自动激活；
//! 业务持有清单，缺的只是一个「归属可能变了」的唤醒点与一个「这个 key 现在归
//! 不归我」的只读查询，这里给出前者。

use crate::ResidentError;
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

    /// 等待下一次视图发布。`ResidentService` drain、shutdown 或被 drop 后每次都立即返回
    /// `Err(ResidentError::Closed)`，调用方据此退出扫描循环，不会空转。
    pub async fn changed(&mut self) -> Result<(), ResidentError> {
        self.receiver
            .changed()
            .await
            .map_err(|_| ResidentError::Closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::PlacementState;
    use kxed_fabric::NodeId;

    #[tokio::test]
    async fn changed_reports_closed_after_the_publisher_is_dropped() {
        let state = PlacementState::fixed_foreign(NodeId(1), NodeId(2));
        let mut watch = PlacementWatch::new(state.subscribe_epoch());
        state.publish_single(NodeId(1), NodeId(1));
        assert_eq!(watch.changed().await, Ok(()));
        drop(state);
        assert_eq!(watch.changed().await, Err(ResidentError::Closed));
        assert_eq!(watch.changed().await, Err(ResidentError::Closed));
    }

    #[tokio::test]
    async fn changed_reports_closed_once_subscriptions_close_while_the_state_lives() {
        let state = PlacementState::fixed_foreign(NodeId(1), NodeId(2));
        let mut watch = PlacementWatch::new(state.subscribe_epoch());
        state.close_subscriptions();
        assert_eq!(watch.changed().await, Err(ResidentError::Closed));
        let mut late = PlacementWatch::new(state.subscribe_epoch());
        assert_eq!(late.epoch(), state.epoch());
        assert_eq!(late.changed().await, Err(ResidentError::Closed));
    }
}
