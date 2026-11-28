//! 放置视图变更的业务侧订阅通知。

use crate::resident::ResidentError;
use tokio::sync::watch;

/// 放置视图变更订阅句柄，仅暴露单调递增的视图 epoch，供持有实体清单的业务按需重检本地归属。
pub struct PlacementWatch {
    receiver: watch::Receiver<u64>,
}

impl PlacementWatch {
    pub(crate) fn new(receiver: watch::Receiver<u64>) -> Self {
        Self { receiver }
    }

    /// 返回当前观察到的视图 epoch，仅用于去重与诊断记录。
    pub fn epoch(&self) -> u64 {
        *self.receiver.borrow()
    }

    /// 异步等待下一次视图变更；[`crate::resident::ResidentService`] 排空或销毁后立即返回 `Err(ResidentError::Closed)`。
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
    use crate::fabric::NodeId;
    use crate::resident::placement::PlacementState;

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
