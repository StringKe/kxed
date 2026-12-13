use super::delivery::EffectDelivery;
use super::relay::RelayTarget;
use super::{LivecellRuntime, RuntimeError};
use crate::{Assets, Effect, RenderSsr};
use std::sync::Arc;
use std::time::Instant;

impl LivecellRuntime {
    /// 与 `ctx.livecell()?.broadcast(topic, effect)` 同名同址。返回本进程内投递成功的 page 数；
    /// N>1 时跨节点扇出是 fire-and-forget，其它节点不计入，不能用它判断房间是否为空，存活的权威判据是 Resident。
    pub async fn broadcast(&self, topic: &str, effect: Effect) -> Result<usize, RuntimeError> {
        self.deliver(
            RelayTarget::Topic(topic.to_owned()),
            EffectDelivery::new(effect),
            true,
        )
    }

    /// 宿主已按本机注册表重建资源。入站帧只送本地订阅者，避免再次扇出。
    #[doc(hidden)]
    pub fn deliver_relayed(
        &self,
        target: RelayTarget,
        effect: Effect,
        assets: Assets,
    ) -> Result<usize, RuntimeError> {
        let mut delivery = EffectDelivery::new(effect);
        delivery.assets = assets;
        self.deliver(target, delivery, false)
    }

    fn deliver(
        &self,
        target: RelayTarget,
        delivery: EffectDelivery,
        relay: bool,
    ) -> Result<usize, RuntimeError> {
        reject_remount(&delivery.effect)?;
        let bytes = self.inner.delivery_bytes(&delivery)?;
        let delivery = Arc::new(delivery);
        let delivered = match &target {
            RelayTarget::Topic(topic) => self.deliver_to_topic(topic, &delivery, bytes),
            RelayTarget::All => self.deliver_to_all(&delivery, bytes),
        };
        self.inner.register_delivery(&delivery);
        if relay {
            self.inner.relay_delivery(target, &delivery);
        }
        Ok(delivered)
    }

    fn deliver_to_topic(&self, topic: &str, delivery: &Arc<EffectDelivery>, bytes: usize) -> usize {
        let targets = self
            .inner
            .topics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscribers(topic);
        self.expire_stale_subscribers(&targets);
        let sessions = self
            .inner
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let mut delivered = 0;
        let now = Instant::now();
        for (session, mut include_pages) in targets {
            let Some(state) = sessions.get(&session) else {
                continue;
            };
            include_pages.retain(|page| {
                state.pages.get(page).is_some_and(|lease| {
                    lease.is_live(
                        now,
                        self.inner.config.resume_idle_timeout,
                        self.inner.config.connection_idle_timeout,
                    )
                })
            });
            if include_pages.is_empty() {
                continue;
            }
            let pages = include_pages.len();
            if state.send_push(&self.inner, include_pages, Arc::clone(delivery), bytes) {
                delivered += pages;
            }
        }
        delivered
    }
    /// 返回值语义同 `broadcast`：只统计本进程投递到的 page 数，不含其它节点。
    pub async fn realtime(
        &self,
        topic: &str,
        target: impl Into<String>,
        view: impl RenderSsr,
    ) -> Result<usize, RuntimeError> {
        self.deliver(
            RelayTarget::Topic(topic.to_owned()),
            EffectDelivery::morph(target, view),
            true,
        )
    }

    /// 与 `ctx.livecell()?.broadcast_all(effect)` 同名同址：不按 topic 也不按用户筛选。
    /// 返回本进程内收到该 effect 的 page 数；N>1 时其它节点各自本地投递、计数不回填，不能用它推断全集群在线页面数。
    pub fn broadcast_all(&self, effect: Effect) -> Result<usize, RuntimeError> {
        self.deliver(RelayTarget::All, EffectDelivery::new(effect), true)
    }

    fn deliver_to_all(&self, delivery: &Arc<EffectDelivery>, bytes: usize) -> usize {
        let sessions = self
            .inner
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let mut delivered = 0;
        let now = Instant::now();
        for state in sessions.values() {
            let include_pages = state.live_pages(
                now,
                self.inner.config.resume_idle_timeout,
                self.inner.config.connection_idle_timeout,
            );
            if include_pages.is_empty() {
                continue;
            }
            let pages = include_pages.len();
            if state.send_push(&self.inner, include_pages, Arc::clone(delivery), bytes) {
                delivered += pages;
            }
        }
        delivered
    }
}

fn reject_remount(effect: &Effect) -> Result<(), RuntimeError> {
    if matches!(effect, Effect::Remount { .. }) {
        return Err(RuntimeError::InvalidResponse("remount effect"));
    }
    Ok(())
}
