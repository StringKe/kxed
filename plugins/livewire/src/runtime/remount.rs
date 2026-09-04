use super::{navigation_target, LivewireRuntime, MountError, MountedPage, RuntimeError};
use crate::{
    ClientKind, ClientMessage, ComponentEvent, ComponentOperation, Effect, MountReason,
    RemountReason, RenderOperation, ServerMessage, Viewer, PROTOCOL_VERSION,
};
use serde_json::json;
use std::time::Instant;

/// 一次重挂产物的回放条目。键是客户端传来的旧 page token 与 event_id：
/// 与发起重挂所需的凭据同级，重放因此不引入新的可达面。
pub(super) struct RemountEcho {
    page: String,
    event_id: String,
    viewer: Viewer,
    message: ClientMessage,
    session: String,
    session_changed: bool,
    response: ServerMessage,
    restored: usize,
    completed_at: Instant,
}

/// 一次重挂的结果。`session_changed` 为 true 时宿主必须覆盖浏览器 cookie，
/// 否则旧 cookie 指向的 session 已分裂或已死。
#[derive(Debug)]
pub struct Remounted {
    pub session: String,
    pub session_changed: bool,
    pub response: ServerMessage,
    pub restored: usize,
}

impl LivewireRuntime {
    /// 在全新 incarnation 上重建 page：新 mount 的组件不执行 event()，只回放
    /// field: 前缀的表单态快照并整体重渲染。这条路径不携带可跨进程验证的凭据，
    /// 因此它不是写入端点；calls 已被协议层拒绝，updates 出现非 field: 前缀即失败。
    pub async fn remount(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
        session: Option<&str>,
    ) -> Result<Remounted, RuntimeError> {
        if !self.inner.recovery_enabled() || message.kind != ClientKind::Remount {
            return Err(RuntimeError::UnsupportedKind);
        }
        message
            .validate_with_limits(
                self.inner.config.max_request_bytes,
                self.inner.config.max_operations_per_message,
            )
            .map_err(|_| RuntimeError::InvalidMessage)?;
        let (path, query) = navigation_target(&message.target)?;
        self.authorize_navigation(path, query, viewer, MountReason::Remount)
            .await?;
        if let Some(echo) = self.replay_remount(&message, viewer) {
            return echo;
        }
        // 旧 page token 由客户端提供且不带凭据：只有同一 viewer 与同一 session 的 page
        // 才允许被摘除并让位，否则伪造 token 既能摘别人的页也能绕过 max_pages。
        let replacing = self.replaceable_page(&message.page, viewer, session);
        let mounted = match self
            .mount_internal(
                path,
                query,
                viewer.clone(),
                session,
                replacing.then_some(message.page.as_str()),
                MountReason::Remount,
            )
            .await
        {
            Ok(mounted) => mounted,
            // 与 session_cookie::mount 同策略：旧 session 已死或归属不一致时，
            // 用全新 session 重试一次，宁可分叉也不让页面死亡。mount_internal
            // 把 register_page 的 SessionNotFound 归一成 SessionUnavailable。
            Err(MountError::SessionUnauthorized | MountError::SessionUnavailable)
                if session.is_some() =>
            {
                self.mount_internal(
                    path,
                    query,
                    viewer.clone(),
                    None,
                    replacing.then_some(message.page.as_str()),
                    MountReason::Remount,
                )
                .await
                .map_err(RuntimeError::Navigation)?
            }
            Err(error) => return Err(RuntimeError::Navigation(error)),
        };
        let session_changed = session != Some(mounted.session.as_str());
        let response = match self
            .build_remount_response(&message, &mounted, viewer, replacing)
            .await
        {
            Ok(response) => response,
            Err(error) => {
                let _ = self.drop_page(&mounted.page).await;
                return Err(error);
            }
        };
        let restored = message.updates.len();
        let remounted = Remounted {
            session: mounted.session,
            session_changed,
            response,
            restored,
        };
        self.remember_remount(&message, viewer, &remounted);
        Ok(remounted)
    }

    /// 重放命中即回放同一份产物：再 mount 一次会让第一次建出的 page 无人 drop，
    /// 每次重放净泄漏一个 session 槽位直到 resume_ttl 到期。守卫与 Event 回放同形，
    /// 否则拿到 page token 与 event_id 就能领走以受害者 viewer 渲染的 HTML 与凭据。
    fn replay_remount(
        &self,
        message: &ClientMessage,
        viewer: &Viewer,
    ) -> Option<Result<Remounted, RuntimeError>> {
        let mut echoes = self.inner.remounts.lock().expect("Livewire remount echoes");
        echoes.retain(|echo| echo.completed_at.elapsed() < self.inner.config.resume_ttl);
        let echo = echoes
            .iter()
            .find(|echo| echo.page == message.page && echo.event_id == message.event_id)?;
        if &echo.viewer != viewer {
            return Some(Err(RuntimeError::Unauthorized));
        }
        if &echo.message != message {
            return Some(Err(RuntimeError::EventIdConflict));
        }
        Some(Ok(Remounted {
            session: echo.session.clone(),
            session_changed: echo.session_changed,
            response: echo.response.clone(),
            restored: echo.restored,
        }))
    }

    /// 旧 page 是否属于本次请求：不属于就既不让位也不摘除，伪造 token 只能建自己的新 page。
    fn replaceable_page(&self, page: &str, viewer: &Viewer, session: Option<&str>) -> bool {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livewire pages")
            .get(page)
            .cloned();
        let Some(state) = state else {
            return false;
        };
        // 持锁跨 await 会与页面自身的命令处理死锁；拿不到锁按不匹配处理。
        let Ok(state) = state.try_lock() else {
            return false;
        };
        &state.viewer == viewer && session.is_none_or(|session| state.session == session)
    }

    fn remember_remount(&self, message: &ClientMessage, viewer: &Viewer, remounted: &Remounted) {
        let mut echoes = self.inner.remounts.lock().expect("Livewire remount echoes");
        echoes.push_back(RemountEcho {
            page: message.page.clone(),
            event_id: message.event_id.clone(),
            viewer: viewer.clone(),
            message: message.clone(),
            session: remounted.session.clone(),
            session_changed: remounted.session_changed,
            response: remounted.response.clone(),
            restored: remounted.restored,
            completed_at: Instant::now(),
        });
        while echoes.len() > self.inner.config.max_retired_events {
            echoes.pop_front();
        }
    }

    async fn build_remount_response(
        &self,
        message: &ClientMessage,
        mounted: &MountedPage,
        viewer: &Viewer,
        replacing: bool,
    ) -> Result<ServerMessage, RuntimeError> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livewire pages")
            .get(&mounted.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = state.lock().await;
        for update in &message.updates {
            let event = ComponentEvent {
                target: update.path.clone(),
                payload: json!({"value": update.value}),
                operation: ComponentOperation::Update {
                    value: update.value.clone(),
                },
            };
            if crate::schema::store::apply_field_operation(&mut state.field_store, &event)
                != crate::schema::store::FieldApply::Written
            {
                return Err(RuntimeError::InvalidMessage);
            }
        }
        let mut known_sensitive = std::mem::take(&mut state.sensitive);
        let rendered = super::render_page(
            state.component.as_ref(),
            crate::RenderContext::new(&mounted.page, 0),
            viewer,
            RenderOperation::Mount,
            &state.field_store,
            super::page_render::Snapshot {
                restore: true,
                max_store_bytes: self.inner.max_store_bytes(),
                known_sensitive: &mut known_sensitive,
            },
        );
        state.sensitive = known_sensitive;
        let mut assets = mounted.assets.clone();
        assets.extend(rendered.assets());
        self.inner
            .check_html(rendered.as_str())
            .and_then(|()| self.inner.check_assets(&assets.descriptors()))?;
        drop(state);
        self.inner
            .assets
            .lock()
            .expect("Livewire asset registry")
            .extend(&assets);
        // 旧 page 的注册让位给重挂产物，否则 max_pages_per_session 会在同一
        // session 内累积，第 32 次重挂起页面永久死亡。旧 token 可能已死，忽略结果。
        if replacing {
            let _ = self.drop_page(&message.page).await;
        }
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: mounted.page.clone(),
            connection: Some(mounted.connection.clone()),
            csrf: Some(mounted.csrf.clone()),
            event_id: Some(message.event_id.clone()),
            revision: mounted.revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: None,
            assets: assets.descriptors(),
            // Morph 必须以旧 token 为 target：浏览器 DOM 根上挂的是 lw-<旧 id>，
            // 写新 token 会让 morph 找不到目标而永久冻结页面。
            effects: vec![Effect::Morph {
                target: message.page.clone(),
                html: rendered.into_string(),
            }],
        };
        self.inner.check_response(&response)?;
        Ok(response)
    }
}

/// 死 page 的 WS connect 回执：回显客户端的 page 与 revision 才能通过浏览器的
/// 两道响应守卫；reason 用 Gone，因为本进程查不到即是 owner 侧的最终判死。
pub(super) fn connect_remount_signal(message: &ClientMessage) -> ServerMessage {
    ServerMessage {
        version: PROTOCOL_VERSION,
        page: message.page.clone(),
        connection: None,
        csrf: None,
        event_id: Some(message.event_id.clone()),
        revision: message.revision,
        returns: Vec::new(),
        dispatches: Vec::new(),
        error: None,
        assets: Vec::new(),
        effects: vec![Effect::Remount {
            reason: RemountReason::Gone,
        }],
    }
}
