use super::delivery::EffectDelivery;
use super::relay::RelayTarget;
use super::session::SessionPush;
use super::{LivewireRuntime, RuntimeError};
use crate::{Effect, Html};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

impl LivewireRuntime {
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
            .expect("Livewire pages")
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
        let sessions = self.inner.sessions.lock().expect("Livewire sessions");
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
    pub async fn realtime(
        &self,
        topic: &str,
        target: impl Into<String>,
        html: Html,
    ) -> Result<usize, RuntimeError> {
        self.push_delivery(topic, EffectDelivery::morph(target, html))
            .await
    }

    pub fn broadcast(&self, effect: Effect) -> Result<usize, RuntimeError> {
        reject_remount(&effect)?;
        self.inner.check_effect(&effect)?;
        let sessions = self.inner.sessions.lock().expect("Livewire sessions");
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
