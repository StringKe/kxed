use super::delivery::EffectDelivery;
use super::{RuntimeError, RuntimeInner, TopicMessage};
use crate::{Effect, Viewer};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type PublishRelay = Arc<dyn Fn(&TopicMessage) + Send + Sync>;
type NotifyRelay = Arc<dyn Fn(&Viewer, &str, &str) + Send + Sync>;

/// 宿主转交到持有进程的一次会话操作。
pub type SessionFuture<T> = Pin<Box<dyn Future<Output = Result<T, RuntimeError>> + Send>>;

/// 会话操作的跨进程转交：`notification_action` 先问它，会话由本进程持有时它返回 `None`，
/// runtime 就地执行；否则由宿主按 session token 单跳交给持有进程，或直接给出 `SessionNotFound`。
pub trait SessionRelay: Send + Sync + 'static {
    fn notification_action(
        &self,
        session: &str,
        page: &str,
        id: &str,
        close: bool,
    ) -> Option<SessionFuture<Effect>>;
}

/// 服务端主动路径的集群扇出回调。engine 本地投递完成后把载荷交给宿主，
/// 由宿主经 fabric 向其余 live 节点转发、接收侧再调本地投递；engine 不认识
/// 节点、mesh 与 wire，寻址与传输全部发生在宿主闭包内部。
#[derive(Clone)]
pub struct ClusterRelay {
    deliveries: Arc<dyn Fn(RelayFrame) + Send + Sync>,
    publish: Option<PublishRelay>,
    notify: Option<NotifyRelay>,
    sessions: Option<Arc<dyn SessionRelay>>,
}

impl ClusterRelay {
    pub fn new(relay: impl Fn(RelayFrame) + Send + Sync + 'static) -> Self {
        Self {
            deliveries: Arc::new(relay),
            publish: None,
            notify: None,
            sessions: None,
        }
    }

    /// 通知动作的转交，见 [`SessionRelay`]。
    pub fn with_sessions(mut self, relay: impl SessionRelay) -> Self {
        self.sessions = Some(Arc::new(relay));
        self
    }

    /// `publish` 的扇出：转发的是消息本身，接收节点按各自 page 的 viewer 调 `info` 再渲染。
    pub fn with_publish(mut self, relay: impl Fn(&TopicMessage) + Send + Sync + 'static) -> Self {
        self.publish = Some(Arc::new(relay));
        self
    }

    /// `notify_viewer` 的扇出：回调收到收件人、level 与 message，接收节点调 `notify_relayed` 写自己持有的会话。
    pub fn with_notify(
        mut self,
        relay: impl Fn(&Viewer, &str, &str) + Send + Sync + 'static,
    ) -> Self {
        self.notify = Some(Arc::new(relay));
        self
    }

    pub(super) fn relay(&self, frame: RelayFrame) {
        (self.deliveries)(frame)
    }

    pub(super) fn relay_publish(&self, message: &TopicMessage) {
        if let Some(publish) = &self.publish {
            publish(message);
        }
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
        let Some(relay) = self.installed_relay() else {
            return;
        };
        relay.relay(RelayFrame {
            target,
            delivery: Arc::clone(delivery),
        });
    }

    pub(super) fn relay_publish(&self, message: &TopicMessage) {
        if let Some(relay) = self.installed_relay() {
            relay.relay_publish(message);
        }
    }

    pub(super) fn relay_notify(&self, to: &Viewer, level: &str, message: &str) {
        if let Some(notify) = self.installed_relay().and_then(|relay| relay.notify) {
            notify(to, level, message);
        }
    }

    pub(super) fn session_relay(&self) -> Option<Arc<dyn SessionRelay>> {
        self.installed_relay()?.sessions
    }

    fn installed_relay(&self) -> Option<ClusterRelay> {
        self.cluster_relay
            .lock()
            .expect("Livecell cluster relay")
            .clone()
    }
}
