use super::delivery::{EffectDelivery, bypasses_page_render};
use super::session::SessionPush;
use super::{LivecellRuntime, RuntimeError};
use crate::{CommandError, Effect, PROTOCOL_VERSION, ServerMessage, Viewer};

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

    /// 页面推送通道落后时回一帧 `topic_lagged`：这一页错过事件，客户端重新拉取整页。
    /// 错误帧必须回显一条命令的 `event_id`，这里用连接最近处理的那一条。
    pub async fn lagged_response(
        &self,
        session: &str,
        page: &str,
        viewer: &Viewer,
        event_id: &str,
    ) -> Result<ServerMessage, RuntimeError> {
        let state = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let state = state.lock().await;
        state.ensure_live()?;
        if state.session != session || &state.viewer != viewer {
            return Err(RuntimeError::Unauthorized);
        }
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: page.to_string(),
            connection: None,
            csrf: None,
            event_id: Some(event_id.to_owned()),
            revision: state.revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: Some(CommandError::lagged(page.to_string())),
            assets: Vec::new(),
            effects: Vec::new(),
        };
        self.inner.check_response(&response)?;
        Ok(response)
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
            .read()
            .unwrap_or_else(|e| e.into_inner())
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
                current = self.render_published(page, &mut state).await?;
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
        } else {
            state.resync_page |= bypasses_page_render(&delivery.effect);
        }
        Ok(response)
    }
}
