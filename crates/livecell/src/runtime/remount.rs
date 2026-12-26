use super::dispatch::update_event;
use super::mount::MountTurn;
use super::{
    DETACHED_PAGE, LivecellRuntime, MountError, MountedPage, PageState, RuntimeError,
    navigation_target,
};
use crate::{
    ClientKind, ClientMessage, Effect, PROTOCOL_VERSION, RenderOperation, ServerMessage, Viewer,
};
use std::time::Instant;
use tokio::sync::OwnedMutexGuard;

/// 一次重挂产物的回放条目。键是客户端传来的 page token 与 event_id，与发起重挂所需的凭据同级，重放因此不引入新的可达面。
pub(super) struct RemountEcho {
    viewer: Viewer,
    message: ClientMessage,
    session: String,
    session_changed: bool,
    response: ServerMessage,
    restored: usize,
    completed_at: Instant,
}

/// 一次重挂的结果。`session_changed` 为 true 时宿主必须覆盖浏览器 cookie，避免原 cookie 指向已分裂或已失效的 session。
#[derive(Debug)]
pub struct Remounted {
    pub session: String,
    pub session_changed: bool,
    pub response: ServerMessage,
    pub restored: usize,
}

impl LivecellRuntime {
    /// 在全新 incarnation 上重建 page：新 mount 的组件不执行 `event()`，只回放 `field:` 前缀的表单态快照并整体重渲染。
    /// 版本封条只传给 mount；表单值仍不可信。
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
        // 以占位 page 发来的重挂是可缓存首屏的首次挂载，不依赖 recovery 开关：页面无在册 page 需恢复。
        let attach = message.page == DETACHED_PAGE;
        if message.kind != ClientKind::Remount || !(attach || self.inner.is_recovery_enabled()) {
            return Err(RuntimeError::UnsupportedKind);
        }
        message
            .validate_with_limits(
                self.inner.config.max_request_bytes,
                self.inner.config.max_operations_per_message,
            )
            .map_err(|_| RuntimeError::InvalidMessage)?;
        let (path, query) = navigation_target(&message.target)?;
        let reason = self.mount_reason(attach, path)?;
        self.authorize_navigation(path, query, viewer, super::AuthorizeReason::Remount)
            .await?;
        if let Some(echo) = self.replay_remount(&message, viewer) {
            return echo;
        }
        // 只有 viewer 与 session 都匹配的页面才能摘除让位；持锁防止并发复用容量豁免。
        let replacing = self.replaceable_page(&message.page, viewer, session);
        let busy = replacing
            .is_none()
            .then(|| self.busy_page(&message.page))
            .flatten();
        let replacing_page = replacing.as_ref().map(|_| message.page.as_str());
        let limit = self.inner.config.command_timeout;
        #[cfg(feature = "fly")]
        let origin = super::recovery::Origin::from_message(&message);
        let cap = super::current_client_region_patch_cap().unwrap_or(false);
        let turn = || {
            let t = MountTurn::fresh(reason, limit, locale.clone()).with_region_patch(cap);
            #[cfg(feature = "fly")]
            let t = t.with_recovery(origin.clone());
            t
        };
        let mounted = match self
            .mount_internal(path, query, viewer.clone(), session, replacing_page, turn())
            .await
        {
            Ok(mounted) => mounted,
            // 与 session_cookie::mount 同策略：传入的 session 已失效或归属不一致时用全新 session 重试一次，把 SessionNotFound 归一为 SessionUnavailable。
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

    /// 重放命中即回放同一份产物，避免重复 mount 泄漏 session 槽位；校验 viewer 与请求体一致以防跨身份冒领。
    fn replay_remount(
        &self,
        message: &ClientMessage,
        viewer: &Viewer,
    ) -> Option<Result<Remounted, RuntimeError>> {
        let mut echoes = self
            .inner
            .remounts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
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

    /// 目标 page 属于当前 viewer 与同一 session 时返回其独占锁；匿名请求若缺 cookie 则另建新 page。
    fn replaceable_page(
        &self,
        page: &str,
        viewer: &Viewer,
        session: Option<&str>,
    ) -> Option<OwnedMutexGuard<PageState>> {
        let state = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .cloned()?;
        // 等锁会与页面自身的命令处理死锁；拿不到锁按不匹配处理。
        let state = state.shared().try_lock_owned().ok()?;
        (!state.retired && &state.viewer == viewer && session == Some(state.session.as_str()))
            .then_some(state)
    }

    fn remember_remount(&self, message: &ClientMessage, viewer: &Viewer, remounted: &Remounted) {
        let bytes = crate::store::json_len(message) + crate::store::json_len(&remounted.response);
        let mut echoes = self
            .inner
            .remounts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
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
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&mounted.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = state.lock().await;
        state.ensure_live()?;
        let mut restored = 0;
        for update in &message.updates {
            let mut event = update_event(&update.path, update.value.clone());
            let page = &mut *state;
            let limit = page.store_limit(&event, self.inner.config.max_field_store_bytes);
            // 数组快照按身份或指纹绑到新组件条目，无法绑定的整份丢弃并回退到新组件 state；下标脏路径按首屏渲染登记建立数组。
            let component = &page.component;
            let load = || component.schema_state();
            let base =
                crate::store::CollectionBase::lazy(&load).with_collections(&page.collections);
            match crate::store::apply_field_operation_capped(
                std::sync::Arc::make_mut(&mut page.field_store),
                &mut page.store_bytes,
                limit,
                &mut event,
                &base,
            ) {
                // 弹窗开合这类 `$ui:` 界面状态写入同样落地（Consumed），重挂后照原样打开。
                Ok(crate::store::FieldApply::Written | crate::store::FieldApply::Consumed) => {
                    restored += 1
                }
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
                // 超出字节预算、路径深度或数组条目上限的单条记录跳过，保持已落地条目并继续回放其余快照。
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
        let page_state = &mut *state;
        let rendered = super::render_page(
            &page_state.component,
            &mut page_state.reactive,
            crate::RenderCtx::new(&mounted.page, 0),
            viewer,
            RenderOperation::Mount,
            &page_state.field_store,
            super::page_render::Snapshot {
                restore: true,
                max_store_bytes: self.inner.max_store_bytes(),
                known_sensitive: &mut known_sensitive,
                collections: &mut collections,
                long: &mut page_state.long,
                language: &language,
                push_transport: page_state.push_transport,
                #[cfg(feature = "sdui")]
                rich_text: self.rich_text_settings(),
            },
        );
        state.sensitive = known_sensitive;
        state.collections = std::sync::Arc::new(collections);
        state.advance_render_epoch();
        if let Some(snap) = rendered.snapshot {
            state.record_snapshot_baseline(snap);
        } else {
            state.invalidate_snapshot_baseline();
        }
        state.last_html = Some(rendered.html.clone());
        state.patch_seq = 0;
        state.last_morph_patch_seq = None;
        state.patch_history.reset_evicted(0);
        let assets = mounted.assets.clone();
        let descriptors = super::delivery::remount_descriptors(
            &assets,
            &[&rendered.view_assets],
            state.supports_region_patch,
            &mut state.loaded_before_alpine_scripts,
        );
        self.inner
            .check_html(&rendered.html)
            .and_then(|()| self.inner.check_assets(&descriptors))?;
        drop(state);
        self.inner
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(&assets);
        // 被替换的 page 立即摘除让位，避免同一 session 内重挂累积占满 max_pages_per_session。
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
            assets: descriptors,
            // Morph 以请求携带的原 page token 为 target，匹配浏览器 DOM 根节点上的 `lc-<page>`。
            effects: vec![Effect::Morph {
                target: message.page.clone(),
                html: rendered.html,
            }],
        };
        self.inner.check_response(&response)?;
        Ok((response, restored))
    }
}
