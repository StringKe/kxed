use super::mount::MountTurn;
use super::{navigation_target, LivecellRuntime, MountError, MountedPage, PageState, RuntimeError};
use crate::{
    ClientKind, ClientMessage, ComponentEvent, ComponentOperation, Effect, MountReason,
    RemountReason, RenderOperation, ServerMessage, Viewer, PROTOCOL_VERSION,
};
use serde_json::json;
use std::time::Instant;
use tokio::sync::OwnedMutexGuard;

/// 一次重挂产物的回放条目。键是客户端传来的旧 page token 与 event_id：
/// 与发起重挂所需的凭据同级，重放因此不引入新的可达面。
pub(super) struct RemountEcho {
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

impl LivecellRuntime {
    /// 在全新 incarnation 上重建 page：新 mount 的组件不执行 event()，只回放
    /// field: 前缀的表单态快照并整体重渲染。这条路径不携带可跨进程验证的凭据，
    /// 因此它不是写入端点；calls 已被协议层拒绝，updates 出现非 field: 前缀即失败。
    pub async fn remount(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
        session: Option<&str>,
    ) -> Result<Remounted, RuntimeError> {
        self.remount_in(message, viewer, session, self.default_locale())
            .await
    }

    pub(super) async fn remount_in(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
        session: Option<&str>,
        locale: crate::Locale,
    ) -> Result<Remounted, RuntimeError> {
        if !self.inner.is_recovery_enabled() || message.kind != ClientKind::Remount {
            return Err(RuntimeError::UnsupportedKind);
        }
        message
            .validate_with_limits(
                self.inner.config.max_request_bytes,
                self.inner.config.max_operations_per_message,
            )
            .map_err(|_| RuntimeError::InvalidMessage)?;
        let (path, query) = navigation_target(&message.target)?;
        self.authorize_navigation(path, query, viewer, super::AuthorizeReason::Remount)
            .await?;
        if let Some(echo) = self.replay_remount(&message, viewer) {
            return echo;
        }
        // 旧 page token 由客户端提供且不带凭据：只有同一 viewer 与同一 session 的 page
        // 才允许被摘除并让位，否则伪造 token 既能摘别人的页也能绕过 max_pages。
        // 旧页锁从这里一直持有到摘除，并发重挂拿不到锁就不能再用同一份容量豁免。
        let replacing = self.replaceable_page(&message.page, viewer, session);
        let busy = replacing
            .is_none()
            .then(|| self.busy_page(&message.page))
            .flatten();
        let replacing_page = replacing.as_ref().map(|_| message.page.as_str());
        let limit = self.inner.config.command_timeout;
        let turn = || MountTurn::fresh(MountReason::Remount, limit, locale.clone());
        let mounted = match self
            .mount_internal(path, query, viewer.clone(), session, replacing_page, turn())
            .await
        {
            Ok(mounted) => mounted,
            // 与 session_cookie::mount 同策略：旧 session 已死或归属不一致时，
            // 用全新 session 重试一次，宁可分叉也不让页面死亡。mount_internal
            // 把 register_page 的 SessionNotFound 归一成 SessionUnavailable。
            Err(MountError::SessionUnauthorized | MountError::SessionUnavailable)
                if session.is_some() =>
            {
                self.mount_internal(path, query, viewer.clone(), None, replacing_page, turn())
                    .await
                    .map_err(RuntimeError::Navigation)?
            }
            Err(error) => return Err(RuntimeError::Navigation(error)),
        };
        let session_changed = session != Some(mounted.session.as_str());
        let built = super::unwind::guarded(
            self.build_remount_response(&message, &mounted, viewer, replacing),
        )
        .await
        .unwrap_or_else(|_| {
            tracing::error!(target: "kxed::livecell", page = %mounted.page, "livecell component panicked during remount");
            Err(RuntimeError::Component(crate::LiveError::internal(
                "component panicked during remount",
            )))
        });
        let (response, restored) = match built {
            Ok(built) => built,
            Err(error) => {
                let _ = self.drop_page(&mounted.page).await;
                return Err(error);
            }
        };
        let remounted = Remounted {
            session: mounted.session,
            session_changed,
            response,
            restored,
        };
        self.remember_remount(&message, viewer, &remounted);
        if let Some(old) = busy {
            self.retire_after_command(
                message.page,
                old,
                viewer.clone(),
                session.map(str::to_owned),
            );
        }
        Ok(remounted)
    }

    /// 重放命中即回放同一份产物：再 mount 一次会让第一次建出的 page 无人 drop，
    /// 每次重放净泄漏一个 session 槽位直到 resume_idle_timeout 到期。守卫与 Event 回放同形，
    /// 否则拿到 page token 与 event_id 就能领走以受害者 viewer 渲染的 HTML 与凭据。
    fn replay_remount(
        &self,
        message: &ClientMessage,
        viewer: &Viewer,
    ) -> Option<Result<Remounted, RuntimeError>> {
        let mut echoes = self.inner.remounts.lock().expect("Livecell remount echoes");
        echoes.expire_while(|echo| {
            echo.completed_at.elapsed() >= self.inner.config.resume_idle_timeout
        });
        let echo = echoes.get(&(message.page.clone(), message.event_id.clone()))?;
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

    /// 旧 page 属于本次请求时返回它的锁：匿名 viewer 彼此相等，所以必须同时出示同一
    /// session，缺 cookie 的请求只能建自己的新 page。
    fn replaceable_page(
        &self,
        page: &str,
        viewer: &Viewer,
        session: Option<&str>,
    ) -> Option<OwnedMutexGuard<PageState>> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(page)
            .cloned()?;
        // 等锁会与页面自身的命令处理死锁；拿不到锁按不匹配处理。
        let state = state.shared().try_lock_owned().ok()?;
        (!state.retired && &state.viewer == viewer && session == Some(state.session.as_str()))
            .then_some(state)
    }

    fn remember_remount(&self, message: &ClientMessage, viewer: &Viewer, remounted: &Remounted) {
        let bytes = crate::store::json_len(message) + crate::store::json_len(&remounted.response);
        let mut echoes = self.inner.remounts.lock().expect("Livecell remount echoes");
        echoes.push(
            (message.page.clone(), message.event_id.clone()),
            RemountEcho {
                viewer: viewer.clone(),
                message: message.clone(),
                session: remounted.session.clone(),
                session_changed: remounted.session_changed,
                response: remounted.response.clone(),
                restored: remounted.restored,
                completed_at: Instant::now(),
            },
            bytes,
            self.inner.config.max_retired_events,
            self.inner.config.max_replay_bytes,
        );
    }

    async fn build_remount_response(
        &self,
        message: &ClientMessage,
        mounted: &MountedPage,
        viewer: &Viewer,
        replacing: Option<OwnedMutexGuard<PageState>>,
    ) -> Result<(ServerMessage, usize), RuntimeError> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(&mounted.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = state.lock().await;
        state.ensure_live()?;
        let mut restored = 0;
        for update in &message.updates {
            let mut event = ComponentEvent {
                target: update.path.clone(),
                payload: json!({"value": update.value}),
                operation: ComponentOperation::Update {
                    value: update.value.clone(),
                },
            };
            let page = &mut *state;
            // 快照里的数组整份回放，引用按身份或指纹绑到新取回的组件条目；绑不上的数组整份丢弃，
            // 页面显示新组件 state，不按位置错配。DOM 脏值的下标路径按首屏渲染登记建立数组。
            let component = &page.component;
            let load = || component.schema_state();
            let base =
                crate::store::CollectionBase::lazy(&load).with_collections(&page.collections);
            match crate::store::apply_field_operation_within(
                std::sync::Arc::make_mut(&mut page.field_store),
                &mut page.store_bytes,
                self.inner.config.max_field_store_bytes,
                &mut event,
                &base,
            ) {
                Ok(crate::store::FieldApply::Written) => restored += 1,
                Ok(crate::store::FieldApply::Dropped) => {
                    if let Some(suppressed) = self.inner.counters.remount_warnings.admit() {
                        tracing::warn!(
                            target: "kxed::livecell",
                            path = %update.path,
                            suppressed,
                            "remount snapshot no longer matches the component state"
                        );
                    }
                }
                // 浏览器会原样重发同一份快照，整次失败只会耗尽重挂预算让页面过期；超出字节预算、
                // 路径结构或数组条目上限的这一条不落地（store 保持原样），其余能放下的继续回放。
                Err(limit) => {
                    if let Some(suppressed) = self.inner.counters.remount_warnings.admit() {
                        tracing::warn!(
                            target: "kxed::livecell",
                            path = %update.path,
                            limit = ?limit,
                            suppressed,
                            "remount snapshot entry exceeds a field store limit"
                        );
                    }
                }
                _ => return Err(RuntimeError::InvalidMessage),
            }
        }
        let mut known_sensitive = std::mem::take(&mut state.sensitive);
        let mut collections = Default::default();
        let language = self.inner.language(mounted.locale.clone());
        let rendered = super::render_page(
            &state.component,
            crate::RenderCtx::new(&mounted.page, 0),
            viewer,
            RenderOperation::Mount,
            &state.field_store,
            super::page_render::Snapshot {
                restore: true,
                max_store_bytes: self.inner.max_store_bytes(),
                known_sensitive: &mut known_sensitive,
                collections: &mut collections,
                language: &language,
            },
        );
        state.sensitive = known_sensitive;
        state.collections = std::sync::Arc::new(collections);
        let mut assets = mounted.assets.clone();
        assets.extend(rendered.assets());
        self.inner
            .check_html(rendered.rendered())
            .and_then(|()| self.inner.check_assets(&assets.descriptors()))?;
        drop(state);
        self.inner
            .assets
            .lock()
            .expect("Livecell asset registry")
            .extend(&assets);
        // 旧 page 的注册让位给重挂产物，否则 max_pages_per_session 会在同一
        // session 内累积，第 32 次重挂起页面永久死亡。旧组件 drop 失败不影响重挂结果。
        if let Some(mut old) = replacing {
            let _ = self.retire_locked(&message.page, &mut old).await;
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
            // Morph 必须以旧 token 为 target：浏览器 DOM 根上挂的是 lc-<旧 id>，
            // 写新 token 会让 morph 找不到目标而永久冻结页面。
            effects: vec![Effect::Morph {
                target: message.page.clone(),
                html: rendered.into_string(),
            }],
        };
        self.inner.check_response(&response)?;
        Ok((response, restored))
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
