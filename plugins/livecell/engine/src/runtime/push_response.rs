use super::delivery::EffectDelivery;
use super::session::SessionPush;
use super::{LivecellRuntime, RuntimeError};
use crate::{Effect, ServerMessage, Viewer, PROTOCOL_VERSION};

impl LivecellRuntime {
    pub async fn effect_response(
        &self,
        session: &str,
        page: &str,
        viewer: &Viewer,
        effect: Effect,
    ) -> Result<ServerMessage, RuntimeError> {
        self.delivery_response(session, page, viewer, &EffectDelivery::new(effect), None)
            .await
    }

    pub async fn push_response(
        &self,
        session: &str,
        page: &str,
        viewer: &Viewer,
        push: &SessionPush,
    ) -> Result<ServerMessage, RuntimeError> {
        let Some(delivery) = push.delivery() else {
            return Err(RuntimeError::InvalidResponse("lagged session push"));
        };
        self.delivery_response(session, page, viewer, delivery, push.rendered_at())
            .await
    }

    async fn delivery_response(
        &self,
        session: &str,
        page: &str,
        viewer: &Viewer,
        delivery: &EffectDelivery,
        rendered_at: Option<u64>,
    ) -> Result<ServerMessage, RuntimeError> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = state.lock().await;
        state.ensure_live()?;
        if state.session != session || &state.viewer != viewer {
            return Err(RuntimeError::Unauthorized);
        }
        let current;
        let delivery = match rendered_at {
            Some(revision) if revision != state.revision => {
                current = self.render_published(page, &mut state);
                &current
            }
            _ => delivery,
        };
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: page.to_string(),
            connection: None,
            csrf: None,
            event_id: None,
            revision: state.revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: None,
            assets: self.inner.check_delivery(delivery)?,
            effects: vec![delivery.effect.clone()],
        };
        self.inner.check_response(&response)?;
        self.inner.register_delivery(delivery);
        // 整页渲染已按送达时的状态交给连接，加载期间记下的未送达变化随之送达。
        if rendered_at.is_some() {
            state.loads.mark_sent();
        }
        Ok(response)
    }
}
