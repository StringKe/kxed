use super::super::delivery::EffectDelivery;
use super::super::RuntimeInner;
use super::SessionState;
use crate::{Assets, Effect};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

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
    _charge: Option<Arc<PushCharge>>,
}

impl SessionPush {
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

impl SessionState {
    /// 返回这条推送是否进入了通道。预算按通道里尚未释放的字节计，空通道总接纳一条，
    /// 单条最大的推送不会被永远拒绝；超出时改发落后标记。
    pub(in crate::runtime) fn send_push(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
    ) -> bool {
        let retained = self.retained.load(Ordering::Acquire);
        if retained > 0 && retained.saturating_add(bytes) > inner.config.max_session_push_bytes {
            inner
                .counters
                .session_push_lagged
                .fetch_add(1, Ordering::Relaxed);
            let _ = self.sender.send(SessionPush {
                pages,
                delivery: None,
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
            _charge: Some(Arc::new(charge)),
        });
        true
    }
}
