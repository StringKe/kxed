use super::delivery::EffectDelivery;
use super::mount::MountTurn;
use super::retiring::{Requeue, Tombstone};
use super::{
    AuthorizeReason, LivecellRuntime, MountError, MountReason, MountedPage, NavigationDecision,
    PageState, navigation_target,
};
use crate::{
    Assets, CommandError, Dispatch, Effect, PROTOCOL_VERSION, RuntimeError, ServerMessage, Viewer,
};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::Instant;

#[derive(Clone, Default)]
pub(super) struct NavigationPayload {
    pub returns: Vec<Value>,
    pub dispatches: Vec<Dispatch>,
    pub effects: Vec<Effect>,
    pub assets: Assets,
    pub view_assets: kxed_view::Assets,
    pub error: Option<CommandError>,
}

impl LivecellRuntime {
    /// `None` 表示宿主要求整页加载，当前 page 保持原状，由调用方回一条 Redirect。
    pub(super) async fn navigate(
        &self,
        old_page: &str,
        old_state: &mut PageState,
        event_id: &str,
        url: &str,
        deadline: Instant,
    ) -> Result<Option<ServerMessage>, RuntimeError> {
        let viewer = old_state.viewer.clone();
        let session = old_state.session.clone();
        let locale = old_state.locale.clone();
        let supports_region_patch =
            super::current_client_region_patch_cap().unwrap_or(old_state.supports_region_patch);
        let Some(mounted) = self
            .mount_navigation(
                url,
                viewer,
                locale,
                &session,
                old_page,
                deadline,
                supports_region_patch,
            )
            .await?
        else {
            return Ok(None);
        };
        let payload = NavigationPayload::default();
        let notification_effect = self.inner.finalize_navigation_notifications(
            &mounted.session,
            old_page,
            &mounted.page,
            &mounted.locale,
            Vec::new(),
            |effect| {
                let response =
                    navigation_response(old_page, event_id, url, &mounted, &payload, effect);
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
            old_page,
            event_id,
            url,
            &mounted,
            &payload,
            &notification_effect,
        );
        self.complete_navigation(old_page, old_state, response, 0, deadline)
            .await
            .map(Some)
    }

    /// `None` 表示宿主裁决为整页加载，没有 mount 任何页面。`deadline` 是所在命令的截止时刻。
    /// drain 中本机不新建 page，导航同样改为整页加载：事件里的写入已提交，报错会让用户重复提交。
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn mount_navigation(
        &self,
        url: &str,
        viewer: Viewer,
        locale: crate::Locale,
        session: &str,
        old_page: &str,
        deadline: Instant,
        supports_region_patch: bool,
    ) -> Result<Option<MountedPage>, RuntimeError> {
        let (path, query) = navigation_target(url)?;
        if self
            .authorize_navigation(path, query, &viewer, AuthorizeReason::Navigate)
            .await?
            == NavigationDecision::Reload
        {
            return Ok(None);
        }
        let turn = MountTurn {
            reason: MountReason::Navigate,
            deadline,
            locale,
            supports_region_patch,
            #[cfg(feature = "fly")]
            recovery: None,
        };
        match self
            .mount_internal(path, query, viewer, Some(session), Some(old_page), turn)
            .await
        {
            Ok(mounted) => Ok(Some(mounted)),
            Err(MountError::Draining) => Ok(None),
            Err(error) => Err(RuntimeError::Navigation(error)),
        }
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

    /// 调用方全程持有原 page 的锁：新 page 已挂上后才摘除原 page，排队的重放与并发导航拿到锁时只能看到已退役的原 page，替换资格因此只被使用一次。
    /// 原组件释放到命令截止时刻仍未完成就交给释放队列，按收尾错误返回新 page，不让外层期限丢弃它。
    pub(super) async fn complete_navigation(
        &self,
        old_page: &str,
        old_state: &mut PageState,
        mut response: ServerMessage,
        operation_count: usize,
        deadline: Instant,
    ) -> Result<ServerMessage, RuntimeError> {
        if let Err(error) = self
            .retire_locked_until(old_page, old_state, Some(deadline))
            .await
        {
            response.error = Some(CommandError::finalization_error(
                &error,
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
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = state.lock().await;
        state.ensure_live()?;
        self.retire_locked(page, &mut state).await
    }

    pub(super) fn busy_page(&self, page: &str) -> Option<Arc<AsyncMutex<PageState>>> {
        let pages = self.inner.pages.read().unwrap_or_else(|e| e.into_inner());
        let shared = pages.get(page)?.shared();
        let busy = shared.try_lock().is_err();
        busy.then_some(shared)
    }

    /// 被替换页还在执行命令时重挂拿不到它的锁：命令结束后再按同一 viewer 与 session 摘除。
    /// 等锁以 command_timeout 为界，超时计入 command_lock_timeout_total，被替换页留到 resume_idle_timeout；
    /// 拿到锁时已在 drain 就交给 shutdown 释放；摘除开始后才进入 drain 的，shutdown 在窗口内等这次释放结束，窗口结束时取消。
    pub(super) fn retire_after_command(
        &self,
        page: String,
        old: Arc<AsyncMutex<PageState>>,
        viewer: Viewer,
        session: Option<String>,
    ) {
        let runtime = self.clone();
        let limit = self.inner.config.command_timeout;
        let mut deferred = self
            .inner
            .deferred_retirements
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while deferred.try_join_next().is_some() {}
        deferred.spawn(async move {
            let Ok(mut state) = tokio::time::timeout(limit, old.lock_owned()).await else {
                let _ = runtime.lock_timed_out(&page);
                return;
            };
            if !runtime.inner.accepting.load(Ordering::Acquire) {
                return;
            }
            if !state.retired
                && state.viewer == viewer
                && session.as_deref() == Some(state.session.as_str())
            {
                let _ = runtime.retire_locked(&page, &mut state).await;
            }
        });
    }

    /// 在已持有页锁时摘除 page：page 表、topic 索引与 session 登记同步摘除，组件换出后再释放；
    /// 释放途中被取消（命令期限、调用方断开）时组件回到释放队列，不会留下半摘除的 page。
    pub(super) async fn retire_locked(
        &self,
        page: &str,
        state: &mut PageState,
    ) -> Result<Vec<String>, RuntimeError> {
        self.retire_locked_until(page, state, None).await
    }

    pub(super) async fn retire_locked_until(
        &self,
        page: &str,
        state: &mut PageState,
        deadline: Option<Instant>,
    ) -> Result<Vec<String>, RuntimeError> {
        self.inner.forget_page(page);
        state.retired = true;
        state.loads.abort();
        self.retire_processed(page, state);
        self.inner.remove_page(&state.session, page);
        let topics = std::mem::take(&mut state.topics);
        let component = std::mem::replace(&mut state.component, Tombstone::boxed());
        let release = Requeue::new(&self.inner, page.to_string(), component).release();
        let released = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, release)
                .await
                .unwrap_or_else(|_| {
                    Err(crate::LiveError::internal(
                        "drop_component outlived the command deadline; queued for release",
                    ))
                }),
            None => release.await,
        };
        released.map_err(RuntimeError::Component)?;
        Ok(topics)
    }
}

impl super::RuntimeInner {
    /// 从 page 表与 topic 索引移除；返回 page 表里是否确有该项。
    pub(super) fn forget_page(&self, page: &str) -> bool {
        let mut pages = self.pages.write().unwrap_or_else(|e| e.into_inner());
        self.topics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(page);
        let removed = pages.remove(page);
        drop(pages);
        removed.is_some()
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
            html: mounted.html.clone(),
        },
        notification.effect.clone(),
        Effect::Navigate {
            url: url.to_string(),
        },
    ];
    effects.extend(payload.effects.iter().filter_map(|effect| match effect {
        Effect::Navigate { .. } | Effect::Redirect { .. } | Effect::Remount { .. } => None,
        Effect::Morph { target, .. } | Effect::Patch { target, .. }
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
    let descriptors = super::delivery::response_descriptors(
        &assets,
        &[
            &mounted.view_assets,
            &payload.view_assets,
            &notification.view_assets,
        ],
        super::current_client_region_patch_cap().unwrap_or(false),
    );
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
        assets: descriptors,
        effects,
    }
}
