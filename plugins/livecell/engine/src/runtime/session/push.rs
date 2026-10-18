use super::super::delivery::EffectDelivery;
use super::super::RuntimeInner;
use super::SessionState;
use crate::{Assets, Effect};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::broadcast;

/// 一条推送仍在 session 通道里或正被 receiver 处理时占用的字节；tokio broadcast 在最后一个
/// receiver 读走或槽位被覆盖时释放通道里的值，最后一份 clone 释放时字节归还预算。
#[derive(Debug)]
struct PushCharge {
    retained: Arc<AtomicUsize>,
    bytes: usize,
}

impl Drop for PushCharge {
    fn drop(&mut self) {
        self.retained.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[derive(Clone, Debug)]
pub struct SessionPush {
    pages: HashSet<String>,
    delivery: Option<Arc<EffectDelivery>>,
    /// publish 整页渲染时的 page revision：送达前有命令推进过它，这份 HTML 已过时，按送达时的状态重渲染。
    rendered_at: Option<u64>,
    _charge: Option<Arc<PushCharge>>,
}

impl SessionPush {
    pub(in crate::runtime) fn rendered_at(&self) -> Option<u64> {
        self.rendered_at
    }

    pub fn applies_to(&self, page: &str) -> bool {
        self.pages.contains(page)
    }

    /// 落后标记：session 推送字节预算已满，这条推送没有进入通道，宿主按通道 lagging 处理。
    pub fn is_lagged(&self) -> bool {
        self.delivery.is_none()
    }

    pub fn delivery(&self) -> Option<&Arc<EffectDelivery>> {
        self.delivery.as_ref()
    }

    pub fn effect(&self) -> Option<Effect> {
        self.delivery
            .as_ref()
            .map(|delivery| delivery.effect.clone())
    }

    pub fn assets(&self) -> Option<&Assets> {
        self.delivery.as_ref().map(|delivery| &delivery.assets)
    }
}

/// session 的推送通道与字节预算；可克隆出 sessions 锁外使用。
#[derive(Clone)]
pub(in crate::runtime) struct PushChannel {
    pub(in crate::runtime) sender: broadcast::Sender<SessionPush>,
    /// 通道里尚未释放的推送字节，上限是 `max_session_push_bytes`。
    pub(in crate::runtime) retained: Arc<AtomicUsize>,
}

impl SessionState {
    pub(in crate::runtime) fn send_push(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
    ) -> bool {
        self.channel.send_push(inner, pages, delivery, bytes)
    }
}

impl PushChannel {
    pub(in crate::runtime) fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self {
            sender,
            retained: Arc::default(),
        }
    }

    /// 返回这条推送是否进入了通道。预算按通道里尚未释放的字节计，空通道总接纳一条，
    /// 单条最大的推送不会被永远拒绝；超出时改发落后标记。
    pub(in crate::runtime) fn send_push(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
    ) -> bool {
        self.send_rendered(inner, pages, delivery, bytes, None)
    }

    /// `rendered_at` 只由 publish 的整页渲染带上，其余推送的内容与 page revision 无关。
    pub(in crate::runtime) fn send_rendered(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
        rendered_at: Option<u64>,
    ) -> bool {
        let retained = self.retained.load(Ordering::Acquire);
        if retained > 0 && retained.saturating_add(bytes) > inner.config.max_session_push_bytes {
            inner
                .counters
                .session_push_lag_total
                .fetch_add(1, Ordering::Relaxed);
            let _ = self.sender.send(SessionPush {
                pages,
                delivery: None,
                rendered_at: None,
                _charge: None,
            });
            return false;
        }
        self.retained.fetch_add(bytes, Ordering::AcqRel);
        let charge = PushCharge {
            retained: Arc::clone(&self.retained),
            bytes,
        };
        let _ = self.sender.send(SessionPush {
            pages,
            delivery: Some(delivery),
            rendered_at,
            _charge: Some(Arc::new(charge)),
        });
        true
    }
}
