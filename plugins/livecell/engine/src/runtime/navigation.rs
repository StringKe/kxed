use super::delivery::EffectDelivery;
use super::{navigation_target, LivecellRuntime, MountReason, MountedPage, NavigationDecision};
use crate::{
    Assets, CommandError, Dispatch, Effect, RuntimeError, ServerMessage, Viewer, PROTOCOL_VERSION,
};
use serde_json::Value;

#[derive(Clone, Default)]
pub(super) struct NavigationPayload {
    pub returns: Vec<Value>,
    pub dispatches: Vec<Dispatch>,
    pub effects: Vec<Effect>,
    pub assets: Assets,
    pub error: Option<CommandError>,
}

impl LivecellRuntime {
    /// `None` 表示宿主要求整页加载，旧 page 保持原状，由调用方回一条 Redirect。
    pub(super) async fn navigate(
        &self,
        old_page: String,
        event_id: String,
        url: String,
        viewer: Viewer,
        session: String,
    ) -> Result<Option<ServerMessage>, RuntimeError> {
        let Some(mounted) = self
            .mount_navigation(&url, viewer, &session, &old_page)
            .await?
        else {
            return Ok(None);
        };
        let payload = NavigationPayload::default();
        let notification_effect = self.inner.finalize_navigation_notifications(
            &mounted.session,
            &old_page,
            &mounted.page,
            Vec::new(),
            |effect| {
                let response =
                    navigation_response(&old_page, &event_id, &url, &mounted, &payload, effect);
                self.inner.check_navigation_response(&response)
            },
        );
        let notification_effect = match notification_effect {
            Ok(effect) => effect,
            Err(error) => {
                let _ = self.drop_page(&mounted.page).await;
                return Err(error);
            }
        };
        let response = navigation_response(
            &old_page,
            &event_id,
            &url,
            &mounted,
            &payload,
            &notification_effect,
        );
        self.complete_navigation(old_page, response, 0)
            .await
            .map(Some)
    }

    /// `None` 表示宿主裁决为整页加载，没有 mount 任何页面。
    pub(super) async fn mount_navigation(
        &self,
        url: &str,
        viewer: Viewer,
        session: &str,
        old_page: &str,
    ) -> Result<Option<MountedPage>, RuntimeError> {
        let (path, query) = navigation_target(url)?;
        if self
            .authorize_navigation(path, query, &viewer, MountReason::Navigate)
            .await?
            == NavigationDecision::Reload
        {
            return Ok(None);
        }
        self.mount_internal(
            path,
            query,
            viewer,
            Some(session),
            Some(old_page),
            MountReason::Navigate,
        )
        .await
        .map(Some)
        .map_err(RuntimeError::Navigation)
    }

    pub(super) fn reload_response(
        &self,
        page: &str,
        event_id: &str,
        revision: u64,
        url: &str,
    ) -> Result<ServerMessage, RuntimeError> {
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: page.to_string(),
            connection: None,
            csrf: None,
            event_id: Some(event_id.to_string()),
            revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: None,
            assets: Vec::new(),
            effects: vec![Effect::Redirect {
                url: url.to_string(),
            }],
        };
        self.inner.check_response(&response)?;
        Ok(response)
    }

    pub(super) async fn complete_navigation(
        &self,
        old_page: String,
        mut response: ServerMessage,
        operation_count: usize,
    ) -> Result<ServerMessage, RuntimeError> {
        if let Err(error) = self.drop_page(&old_page).await {
            response.error = Some(CommandError::finalization(
                error.to_string(),
                operation_count,
                response.error,
            ));
        }
        self.inner.check_response(&response)?;
        Ok(response)
    }

    pub async fn drop_page(&self, page: &str) -> Result<Vec<String>, RuntimeError> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .remove(page)
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = state.lock().await;
        let drop_result = state
            .component
            .drop_component()
            .await
            .map_err(RuntimeError::Component);
        self.inner.remove_page(&state.session, page);
        let topics = std::mem::take(&mut state.topics);
        drop_result.map(|()| topics)
    }
}

pub(super) fn navigation_response(
    old_page: &str,
    event_id: &str,
    url: &str,
    mounted: &MountedPage,
    payload: &NavigationPayload,
    notification: &EffectDelivery,
) -> ServerMessage {
    let mut effects = vec![
        Effect::Morph {
            target: old_page.to_string(),
            html: mounted.html.as_str().to_string(),
        },
        notification.effect.clone(),
        Effect::Navigate {
            url: url.to_string(),
        },
    ];
    effects.extend(payload.effects.iter().filter_map(|effect| match effect {
        Effect::Navigate { .. } | Effect::Redirect { .. } | Effect::Remount { .. } => None,
        Effect::Morph { target, .. }
            if target == old_page
                || target == &mounted.page
                || target == "livecell-notifications" =>
        {
            None
        }
        effect => Some(effect.clone()),
    }));
    let mut assets = mounted.assets.clone();
    assets.extend(&payload.assets);
    assets.extend(&notification.assets);
    ServerMessage {
        version: PROTOCOL_VERSION,
        page: mounted.page.clone(),
        connection: Some(mounted.connection.clone()),
        csrf: Some(mounted.csrf.clone()),
        event_id: Some(event_id.to_string()),
        revision: mounted.revision,
        returns: payload.returns.clone(),
        dispatches: payload.dispatches.clone(),
        error: payload.error.clone(),
        assets: assets.descriptors(),
        effects,
    }
}
