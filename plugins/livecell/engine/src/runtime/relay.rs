use super::delivery::EffectDelivery;
use super::RuntimeInner;
use std::sync::Arc;

/// 服务端主动路径的集群扇出回调。engine 本地投递完成后把载荷交给宿主，
/// 由宿主经 fabric 向其余 live 节点转发、接收侧再调本地投递；engine 不认识
/// 节点、mesh 与 wire，寻址与传输全部发生在宿主闭包内部。
#[derive(Clone)]
pub struct ClusterRelay(Arc<dyn Fn(RelayFrame) + Send + Sync>);

impl ClusterRelay {
    pub fn new(relay: impl Fn(RelayFrame) + Send + Sync + 'static) -> Self {
        Self(Arc::new(relay))
    }

    pub(super) fn relay(&self, frame: RelayFrame) {
        (self.0)(frame)
    }
}

/// 一次跨节点扇出的载荷。扇出单位是 effect 连同它携带的 assets：只传 effect 会让
/// 接收节点的 ServerMessage.assets 为空，浏览器 morph 进无样式 DOM。
pub struct RelayFrame {
    pub target: RelayTarget,
    pub delivery: Arc<EffectDelivery>,
}

/// 扇出目标：Topic 只达订阅该 topic 的 page，All 达全部 live page。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelayTarget {
    Topic(String),
    All,
}

impl RuntimeInner {
    /// 注入 ClusterRelay 时把本地投递交给宿主扇出；未注入（N=1）时是零构造 no-op。
    pub(super) fn relay_delivery(&self, target: RelayTarget, delivery: &Arc<EffectDelivery>) {
        let relay = self
            .cluster_relay
            .lock()
            .expect("Livecell cluster relay")
            .clone();
        let Some(relay) = relay else {
            return;
        };
        relay.relay(RelayFrame {
            target,
            delivery: Arc::clone(delivery),
        });
    }
}
