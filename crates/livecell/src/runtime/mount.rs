pub(super) use super::mount_support::MountTurn;
use super::mount_support::{at_capacity, mount_panic};
use super::retiring::Requeue;
use super::{
    LivecellRuntime, MountError, MountedPage, PageCell, PageState, PatchHistoryRing, RuntimeInner,
    Snapshot, budget, opaque_token, render_page, unwind,
};
use crate::{
    BlockArena, HydrateManifest, MountCtx, MountReason, RenderCtx, RenderOperation, ScopedRuntime,
    Viewer,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl LivecellRuntime {
    pub async fn mount(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
    ) -> Result<MountedPage, MountError> {
        self.mount_in_session(path, query, viewer, None).await
    }

    pub async fn mount_in_session(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
    ) -> Result<MountedPage, MountError> {
        self.mount_localized(path, query, viewer, session, self.default_locale())
            .await
    }

    /// 组件在 mount 或拒绝后的释放途中被取消（首屏 GET 断开、转发方撤回）时交给释放队列，不会不经 `drop_component` 就被丢弃。
    pub(super) async fn mount_internal(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
        replacing_page: Option<&str>,
        turn: MountTurn,
    ) -> Result<MountedPage, MountError> {
        Box::pin(self.mount_internal_inner(path, query, viewer, session, replacing_page, turn))
            .await
    }

    async fn mount_internal_inner(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
        replacing_page: Option<&str>,
        turn: MountTurn,
    ) -> Result<MountedPage, MountError> {
        if !self.inner.accepting.load(Ordering::Acquire) {
            return Err(MountError::Draining);
        }
        let matched = self
            .inner
            .routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resolve(path)
            .ok_or(MountError::NotFound)?;
        // 满载时不执行组件 mount：它常带业务取数，拒绝已成定局就不该再付这份开销。
        // 名额在 mount 之前原子预留，并发的 mount 不会各自通过检查后一起占满。满载时才全量扫描 lease 回收过期 page，常态 mount 不付 O(pages) 的扫描代价，其余由周期 sweep 回收。
        let slot = match self.inner.reserve_mount(replacing_page) {
            Some(slot) => slot,
            None => {
                self.expire_idle_pages();
                self.inner
                    .reserve_mount(replacing_page)
                    .ok_or_else(|| self.inner.reject_capacity())?
            }
        };
        let page = self.inner.mint_page_token()?;
        let connection = opaque_token().map_err(|_| MountError::Entropy)?;
        let csrf = opaque_token().map_err(|_| MountError::Entropy)?;
        #[cfg(feature = "fly")]
        let viewer = if turn.reason == MountReason::Initial {
            viewer.with_redirect_result(query)
        } else {
            viewer
        };
        let viewer_scope = self.inner.viewer_scope(&viewer)?;
        let component = unwind::guarded_sync(|| (matched.factory)())
            .map_err(|_| MountError::Component(mount_panic(path, "construct")))?;
        let pattern = kxed_core::debug_trace::is_recording().then(|| matched.pattern.clone());
        let ctx = MountCtx::new(
            path,
            matched.pattern,
            matched.params,
            query,
            &viewer,
            turn.reason,
        )
        .with_language(self.inner.language(turn.locale.clone()))
        .with_runner(self.procedure_runner());
        #[cfg(feature = "fly")]
        let ctx = ctx.with_recovery(super::recovery::MountRecovery::new(
            self.inner.recovery_keys(),
            &page,
            path,
            query,
            &viewer,
            turn.recovery,
        ));
        let mut ctx = ctx;
        let mount_started = std::time::Instant::now();
        let mut pending = Requeue::new(&self.inner, page.clone(), component);
        let mounted = tokio::time::timeout_at(
            turn.deadline,
            crate::live::within(
                self.procedure_runner(),
                &viewer,
                unwind::guarded(async { pending.component().mount(&mut ctx).await }),
            ),
        )
        .await;
        let mount_us = u64::try_from(mount_started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let component = pending.into_component();
        // 超时的组件多半也卡在 drop：同步交给释放队列，所在命令的期限不会在这之后先把它截断。
        let Ok(mounted) = mounted else {
            self.inner.record_mount_timeout(path);
            self.inner.queue_retiring(page, component);
            return Err(MountError::Timeout);
        };
        let mounted = mounted.unwrap_or_else(|_| Err(mount_panic(path, "mount")));
        if let Err(error) = mounted {
            self.inner.discard_rejected(&page, component, path).await;
            return Err(MountError::Component(error));
        }
        let (topics, loads) = ctx.into_parts();
        if topics.len() > self.inner.config.max_topics_per_page {
            self.inner.discard_rejected(&page, component, path).await;
            return Err(MountError::TooManyTopics);
        }
        let mut sensitive = BTreeSet::new();
        let mut collections = Default::default();
        let mut long = crate::store::LongFields::new(self.inner.config.max_long_field_bytes);
        let language = self.inner.language(turn.locale.clone());
        let render_started = std::time::Instant::now();
        let mut reactive = ScopedRuntime::with_limits(self.inner.config.reactive_limits());
        let rendered = unwind::guarded_sync(|| {
            let chrome = crate::PageChrome::capture(&component);
            let rendered = render_page(
                &component,
                &mut reactive,
                RenderCtx::new(&page, 0),
                &viewer,
                RenderOperation::Mount,
                &serde_json::Value::Object(Default::default()),
                Snapshot {
                    restore: self.inner.is_recovery_enabled(),
                    max_store_bytes: self.inner.max_store_bytes(),
                    known_sensitive: &mut sensitive,
                    collections: &mut collections,
                    long: &mut long,
                    language: &language,
                    push_transport: chrome.push_transport,
                    #[cfg(feature = "sdui")]
                    rich_text: self.rich_text_settings(),
                },
            );
            let assets = crate::Assets::default()
                .styles(component.styles())
                .scripts(component.scripts());
            (rendered, chrome, assets)
        });
        let Ok((rendered, chrome, assets)) = rendered else {
            self.inner.discard_rejected(&page, component, path).await;
            return Err(MountError::Component(mount_panic(path, "render")));
        };
        let render_us = super::trace::elapsed_us(render_started);
        let descriptors = super::delivery::merged_descriptors(&assets, &[&rendered.view_assets]);
        let loaded_before_alpine_scripts =
            super::delivery::before_alpine_script_stems(&descriptors);
        if let Some(pattern) = pattern.as_deref() {
            super::trace::record_mount(
                path,
                pattern,
                mount_us,
                render_us,
                rendered.html.len(),
                descriptors.len(),
                topics.len(),
            );
        }
        if let Err(error) = self
            .inner
            .check_html(&rendered.html)
            .and_then(|()| self.inner.check_assets(&descriptors))
        {
            self.inner.discard_rejected(&page, component, path).await;
            return Err(budget::mount_limit(error));
        }
        {
            let mut registry = self.inner.assets.lock().unwrap_or_else(|e| e.into_inner());
            registry.extend(&assets);
        }
        let mut block_arena = BlockArena::new();
        let mut snapshot_epoch = None;
        let hydrate = rendered
            .snapshot
            .map(|snap| {
                let manifest = HydrateManifest {
                    version: 1,
                    seq: 0,
                    root_template: snap.template_id,
                    slot_count: snap.slots.len() as u32,
                    templates: Vec::new(),
                };
                block_arena.push_current(snap);
                snapshot_epoch = Some(0);
                manifest
            })
            .or_else(|| super::page_render::auto_hydrate_manifest(&rendered.html));
        let last_html = Some(rendered.html.clone());
        let mut state = Some(PageState {
            connection: connection.clone(),
            csrf: csrf.clone(),
            revision: 0,
            viewer: viewer.clone(),
            session: String::new(),
            locale: turn.locale.clone(),
            push_transport: chrome.push_transport,
            topics: topics.clone(),
            component,
            field_store: std::sync::Arc::new(serde_json::Value::Object(Default::default())),
            store_bytes: crate::store::EMPTY_STORE_BYTES,
            sensitive,
            collections: std::sync::Arc::new(collections),
            processed: Default::default(),
            retired: false,
            written_failure: None,
            long,
            resync_page: false,
            loads: Default::default(),
            reactive,
            block_arena,
            render_epoch: 0,
            snapshot_epoch,
            diff_scratch: kxed_view::DiffScratch::default(),
            patch_seq: 0,
            last_morph_patch_seq: None,
            patch_history: PatchHistoryRing::new(
                self.inner.config.max_patch_history,
                self.inner.config.max_patch_history_bytes,
            ),
            last_html,
            supports_region_patch: turn.supports_region_patch,
            loaded_before_alpine_scripts,
        });
        let mut loads = Some(loads);
        let mut evicted = false;
        let registration = loop {
            let attempt = {
                let mut pages = self.inner.pages.write().unwrap_or_else(|e| e.into_inner());
                if !self.inner.accepting.load(Ordering::Acquire) {
                    Err(MountError::Draining)
                } else if at_capacity(&pages, self.inner.config.max_pages, replacing_page) {
                    Err(self.inner.reject_capacity())
                } else if pages.contains_key(&page) {
                    Err(MountError::TokenCollision)
                } else {
                    match self.inner.register_page(
                        session,
                        &page,
                        &viewer,
                        &turn.locale,
                        replacing_page,
                    ) {
                        Ok((session, queued_commands)) => {
                            let mut page_state = state.take().expect("unregistered page state");
                            page_state.session = session.clone();
                            self.start_page_work(&page, &mut page_state, loads.take().unwrap());
                            let route = (path.to_string(), query.map(str::to_string));
                            let cell = PageCell::new(page_state, route, queued_commands);
                            pages.insert(page.clone(), Arc::new(cell));
                            self.inner
                                .topics
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(&page, &session, &topics);
                            Ok(session)
                        }
                        Err(error) => Err(RuntimeInner::map_register_error(error)),
                    }
                }
            };
            if let (Err(err), Some(sid)) = (&attempt, session) {
                if !evicted
                    && RuntimeInner::should_evict_for_session_limit(err)
                    && self.evict_session_idle_page(sid)
                {
                    evicted = true;
                    continue;
                }
                if evicted {
                    self.inner.prune_empty_session(sid);
                }
            }
            break attempt;
        };
        drop(slot);
        let session = match registration {
            Ok(session) => session,
            Err(error) => {
                let state = state
                    .take()
                    .expect("failed registration retains page state");
                self.inner
                    .discard_rejected(&page, state.component, path)
                    .await;
                return Err(error);
            }
        };
        Ok(MountedPage {
            page,
            connection,
            csrf,
            session,
            guard: viewer.guard().map(str::to_string),
            viewer_scope,
            revision: 0,
            html: rendered.html,
            topics,
            assets,
            view_assets: rendered.view_assets,
            hydrate,
            chrome,
            notices: match turn.reason {
                MountReason::Initial => {
                    crate::NoticeCopy::resolve(&self.inner.language(turn.locale.clone()))
                }
                MountReason::Navigate | MountReason::Remount => crate::NoticeCopy::default(),
            },
            locale: turn.locale,
            detached: false,
        })
    }
}
