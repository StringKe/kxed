use super::retiring::Requeue;
use super::{
    budget, opaque_token, render_page, unwind, LivecellRuntime, MountError, MountedPage, PageCell,
    PageState, PatchHistoryRing, RuntimeInner, Snapshot,
};
use crate::{
    BlockArena, HydrateManifest, MountCtx, MountReason, RenderCtx, RenderOperation, ScopedRuntime,
    Viewer,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::time::Instant;

/// mount 的来由与截止时刻。命令内的导航 mount 沿用所在命令的截止时刻，mount 自己的超时因此先于命令期限判定，组件经释放队列拿到 `drop_component`。
#[derive(Clone)]
pub(super) struct MountTurn {
    pub(super) reason: MountReason,
    pub(super) deadline: Instant,
    pub(super) locale: crate::Locale,
    #[cfg(feature = "fly")]
    pub(super) recovery: Option<super::recovery::Origin>,
}

impl MountTurn {
    pub(super) fn fresh(
        reason: MountReason,
        limit: std::time::Duration,
        locale: crate::Locale,
    ) -> Self {
        Self {
            reason,
            deadline: Instant::now() + limit,
            locale,
            #[cfg(feature = "fly")]
            recovery: None,
        }
    }
}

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
        let component = unwind::guarded_sync(|| (matched.factory)())
            .map_err(|_| MountError::Component(mount_panic(path, "construct")))?;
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
        let language = self.inner.language(turn.locale.clone());
        let mut reactive = ScopedRuntime::with_limits(self.inner.config.reactive_limits());
        let rendered = unwind::guarded_sync(|| {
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
                    language: &language,
                },
            );
            let chrome = crate::PageChrome::capture(&component);
            let assets = crate::Assets::default()
                .styles(component.styles())
                .scripts(component.scripts());
            (rendered, chrome, assets)
        });
        let Ok((rendered, chrome, assets)) = rendered else {
            self.inner.discard_rejected(&page, component, path).await;
            return Err(MountError::Component(mount_panic(path, "render")));
        };
        let mut descriptors = assets.descriptors();
        descriptors.extend(crate::asset::view_assets_to_descriptors(
            &rendered.view_assets,
        ));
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
            topics: topics.clone(),
            component,
            field_store: std::sync::Arc::new(serde_json::Value::Object(Default::default())),
            store_bytes: crate::store::EMPTY_STORE_BYTES,
            sensitive,
            collections: std::sync::Arc::new(collections),
            processed: Default::default(),
            retired: false,
            written_failure: None,
            loads: Default::default(),
            reactive,
            block_arena,
            diff_scratch: kxed_view::DiffScratch::default(),
            patch_seq: 0,
            patch_history: PatchHistoryRing::new(
                self.inner.config.max_patch_history,
                self.inner.config.max_patch_history_bytes,
            ),
            last_html,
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

/// 在途 mount 占用的名额，登记完成或 mount 失败时归还。
struct MountSlot<'a>(Option<&'a AtomicUsize>);

impl Drop for MountSlot<'_> {
    fn drop(&mut self) {
        if let Some(mounting) = self.0 {
            mounting.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl RuntimeInner {
    /// 检查与预留在同一把 `pages` 锁下完成；替换本进程仍在册 page 的重挂不改变名额，不占预留。
    fn reserve_mount(&self, replacing_page: Option<&str>) -> Option<MountSlot<'_>> {
        let pages = self.pages.write().unwrap_or_else(|e| e.into_inner());
        if replacing_page.is_some_and(|old| pages.contains_key(old)) {
            return Some(MountSlot(None));
        }
        if pages.len() + self.mounting.load(Ordering::Acquire) >= self.config.max_pages {
            return None;
        }
        self.mounting.fetch_add(1, Ordering::AcqRel);
        Some(MountSlot(Some(&self.mounting)))
    }

    fn record_mount_timeout(&self, path: &str) {
        self.counters.mount_timeouts.fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = self.counters.timeout_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", path, timeout_ms = self.config.command_timeout.as_millis() as u64, suppressed, "livecell component mount exceeded its deadline");
        }
    }

    fn reject_capacity(&self) -> MountError {
        self.mount_capacity_reject_total
            .fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = self.capacity_warnings.admit() {
            tracing::warn!(
                target: "kxed::livecell",
                max_pages = self.config.max_pages,
                suppressed,
                "livecell page capacity exhausted, mount rejected"
            );
        }
        MountError::Capacity
    }
}

/// 重挂替换本进程仍在册的 page 时名额不变，不算满载。
fn at_capacity(
    pages: &HashMap<String, Arc<PageCell>>,
    max_pages: usize,
    replacing_page: Option<&str>,
) -> bool {
    pages.len() >= max_pages && !replacing_page.is_some_and(|old| pages.contains_key(old))
}

fn mount_panic(path: &str, stage: &'static str) -> crate::LiveError {
    tracing::error!(target: "kxed::livecell", path, stage, "livecell component panicked during mount");
    crate::LiveError::internal(format!("component panicked during {stage}"))
}
