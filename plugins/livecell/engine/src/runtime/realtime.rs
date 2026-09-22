use super::delivery::EffectDelivery;
use super::relay::RelayTarget;
use super::session::SessionPush;
use super::{LivecellRuntime, RuntimeError};
use crate::{Effect, Html};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

impl LivecellRuntime {
    /// 返回值是本进程内匹配 topic 并投递成功的 page 数。N>1 时跨节点扇出是
    /// fire-and-forget，其它节点的投递数不计入，因此不能用它判断房间是否为空；
    /// 存活的权威判据是 Resident。
    pub async fn push(&self, topic: &str, effect: Effect) -> Result<usize, RuntimeError> {
        reject_remount(&effect)?;
        self.push_delivery(topic, EffectDelivery::new(effect)).await
    }

    async fn push_delivery(
        &self,
        topic: &str,
        delivery: EffectDelivery,
    ) -> Result<usize, RuntimeError> {
        self.inner.check_delivery(&delivery)?;
        self.sweep_expired().await;
        let pages: Vec<_> = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .iter()
            .map(|(page, state)| (page.clone(), state.clone()))
            .collect();
        let mut targets: HashMap<String, HashSet<String>> = HashMap::new();
        for (page, state) in pages {
            let state = state.lock().await;
            if state.topics.iter().any(|candidate| candidate == topic) {
                targets
                    .entry(state.session.clone())
                    .or_default()
                    .insert(page);
            }
        }
        let sessions = self.inner.sessions.lock().expect("Livecell sessions");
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
                        self.inner.config.resume_ttl,
                        self.inner.config.connection_ttl,
                    )
                })
            });
            if include_pages.is_empty() {
                continue;
            }
            delivered += include_pages.len();
            let _ = state.sender.send(SessionPush {
                exclude_page: None,
                include_pages: Some(include_pages),
                delivery: delivery.clone(),
            });
        }
        self.inner.register_delivery(&delivery);
        // 本地投递完成后交给宿主向其余 live 节点扇出；未注入 ClusterRelay（N=1）时是 no-op。
        self.inner
            .relay_delivery(RelayTarget::Topic(topic.to_string()), &delivery);
        Ok(delivered)
    }
    /// 返回值语义同 push：只统计本进程投递到的 page 数，不含其它节点。
    pub async fn realtime(
        &self,
        topic: &str,
        target: impl Into<String>,
        html: Html,
    ) -> Result<usize, RuntimeError> {
        self.push_delivery(topic, EffectDelivery::morph(target, html))
            .await
    }

    /// 返回值是本进程内收到该 effect 的 page 数；N>1 时其它节点各自本地投递，
    /// 计数不回填，禁止用它推断全集群在线页面数。
    pub fn broadcast(&self, effect: Effect) -> Result<usize, RuntimeError> {
        reject_remount(&effect)?;
        self.inner.check_effect(&effect)?;
        let sessions = self.inner.sessions.lock().expect("Livecell sessions");
        let mut delivered = 0;
        let now = Instant::now();
        for state in sessions.values() {
            let include_pages = state.live_pages(
                now,
                self.inner.config.resume_ttl,
                self.inner.config.connection_ttl,
            );
            if include_pages.is_empty() {
                continue;
            }
            delivered += include_pages.len();
            let _ = state.sender.send(SessionPush {
                exclude_page: None,
                include_pages: Some(include_pages),
                delivery: EffectDelivery::new(effect.clone()),
            });
        }
        self.inner
            .relay_delivery(RelayTarget::All, &EffectDelivery::new(effect.clone()));
        Ok(delivered)
    }
}

fn reject_remount(effect: &Effect) -> Result<(), RuntimeError> {
    if matches!(effect, Effect::Remount { .. }) {
        return Err(RuntimeError::InvalidResponse("remount effect"));
    }
    Ok(())
}
