use super::*;

impl LivecellRuntime {
    pub async fn mount(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
    ) -> Result<MountedPage, MountError> {
        self.mount_internal(path, query, viewer, None, None, MountReason::Initial)
            .await
    }

    pub async fn mount_in_session(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
    ) -> Result<MountedPage, MountError> {
        self.mount_internal(path, query, viewer, session, None, MountReason::Initial)
            .await
    }

    pub(super) async fn mount_internal(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
        replacing_page: Option<&str>,
        reason: MountReason,
    ) -> Result<MountedPage, MountError> {
        if !self.inner.accepting.load(Ordering::Acquire) {
            return Err(MountError::Draining);
        }
        self.expire_idle_pages();
        let matched = self
            .inner
            .routes
            .lock()
            .expect("Livecell route registry")
            .resolve(path)
            .ok_or(MountError::NotFound)?;
        // 满载时不执行组件 mount：它常带业务取数，拒绝已成定局就不该再付这份开销。
        // 登记时的复核仍保留，两次之间并发的 mount 可能先占满名额。
        if self.inner.pages_full(replacing_page) {
            return Err(self.inner.reject_capacity());
        }
        let page = self.inner.mint_page_token()?;
        let connection = opaque_token().map_err(|_| MountError::Entropy)?;
        let csrf = opaque_token().map_err(|_| MountError::Entropy)?;
        let mut component = unwind::guarded_sync(|| (matched.factory)())
            .map_err(|_| MountError::Component(mount_panic(path, "construct")))?;
        let mut context = MountContext::new(
            path,
            matched.pattern,
            matched.params,
            query,
            &viewer,
            reason,
        );
        let mounted = unwind::guarded(async { component.mount(&mut context).await })
            .await
            .unwrap_or_else(|_| Err(mount_panic(path, "mount")));
        if let Err(error) = mounted {
            discard_rejected(component.as_mut(), path).await;
            return Err(MountError::Component(error));
        }
        if context.access_denied() {
            discard_rejected(component.as_mut(), path).await;
            return Err(MountError::Forbidden);
        }
        let topics = context.into_topics();
        if topics.len() > self.inner.config.max_topics_per_page {
            discard_rejected(component.as_mut(), path).await;
            return Err(MountError::TooManyTopics);
        }
        let authorizer = self
            .inner
            .topic_authorizer
            .lock()
            .expect("Livecell topic authorizer")
            .clone();
        if topics
            .iter()
            .any(|topic| !authorizer.authorize(&viewer, topic))
        {
            discard_rejected(component.as_mut(), path).await;
            return Err(MountError::PrivateTopicUnauthorized);
        }
        let mut sensitive = BTreeSet::new();
        let mut collections = Default::default();
        let rendered = unwind::guarded_sync(|| {
            let html = render_page(
                component.as_ref(),
                RenderContext::new(&page, 0),
                &viewer,
                RenderOperation::Mount,
                &serde_json::Value::Object(Default::default()),
                Snapshot {
                    restore: self.inner.recovery_enabled(),
                    max_store_bytes: self.inner.max_store_bytes(),
                    known_sensitive: &mut sensitive,
                    collections: &mut collections,
                },
            );
            let chrome = crate::PageChrome::capture(component.as_ref());
            let assets = crate::Assets::default()
                .styles(component.styles())
                .scripts(component.scripts());
            (html, chrome, assets)
        });
        let Ok((html, chrome, mut assets)) = rendered else {
            discard_rejected(component.as_mut(), path).await;
            return Err(MountError::Component(mount_panic(path, "render")));
        };
        assets.extend(html.assets());
        // 预热集合外的渲染期 file 资产在其他节点注册表里不存在，响应改带 Inline 内容，
        // 使资产引用与 mount 顺序无关；注册表仍登记原始 File 源供本机 GET 服务。
        let prewarmed = self.inner.prewarmed_keys();
        let downgraded = prewarmed.as_ref().map(|keys| {
            let mut response_assets = assets.clone();
            response_assets.downgrade_unprewarmed(keys);
            response_assets
        });
        let descriptors = downgraded.as_ref().unwrap_or(&assets).descriptors();
        if let Err(error) = self
            .inner
            .check_html(html.as_str())
            .and_then(|()| self.inner.check_assets(&descriptors))
        {
            discard_rejected(component.as_mut(), path).await;
            return Err(budget::mount_limit(error));
        }
        {
            let mut registry = self.inner.assets.lock().expect("Livecell asset registry");
            registry.extend(&assets);
        }
        let mut state = Some(PageState {
            connection: connection.clone(),
            csrf: csrf.clone(),
            revision: 0,
            viewer: viewer.clone(),
            session: String::new(),
            topics: topics.clone(),
            component,
            field_store: std::sync::Arc::new(serde_json::Value::Object(Default::default())),
            store_bytes: crate::store::EMPTY_STORE_BYTES,
            sensitive,
            collections: std::sync::Arc::new(collections),
            processed: Default::default(),
            retired: false,
        });
        let registration = {
            let mut pages = self.inner.pages.lock().expect("Livecell pages");
            if !self.inner.accepting.load(Ordering::Acquire) {
                Err(MountError::Draining)
            } else if at_capacity(&pages, self.inner.config.max_pages, replacing_page) {
                Err(self.inner.reject_capacity())
            } else if pages.contains_key(&page) {
                Err(MountError::TokenCollision)
            } else {
                match self
                    .inner
                    .register_page(session, &page, &viewer, replacing_page)
                {
                    Ok(session) => {
                        let mut page_state = state.take().expect("unregistered page state");
                        page_state.session = session.clone();
                        pages.insert(page.clone(), Arc::new(PageCell::new(page_state)));
                        self.inner
                            .topics
                            .lock()
                            .expect("Livecell topics")
                            .insert(&page, &session, &topics);
                        Ok(session)
                    }
                    Err(RuntimeError::Unauthorized) => Err(MountError::SessionUnauthorized),
                    Err(RuntimeError::Addressing) => Err(MountError::Addressing),
                    Err(RuntimeError::ResourceLimit { resource, limit }) => {
                        Err(MountError::ResourceLimit { resource, limit })
                    }
                    Err(_) => Err(MountError::SessionUnavailable),
                }
            }
        };
        let session = match registration {
            Ok(session) => session,
            Err(error) => {
                let state = state
                    .as_mut()
                    .expect("failed registration retains page state");
                discard_rejected(state.component.as_mut(), path).await;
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
            html,
            topics,
            assets: downgraded.unwrap_or(assets),
            chrome,
        })
    }
}

impl RuntimeInner {
    fn pages_full(&self, replacing_page: Option<&str>) -> bool {
        let pages = self.pages.lock().expect("Livecell pages");
        at_capacity(&pages, self.config.max_pages, replacing_page)
    }

    fn reject_capacity(&self) -> MountError {
        self.capacity_rejected.fetch_add(1, Ordering::Relaxed);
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

/// 重挂替换本进程仍在册的旧 page 时名额不变，不算满载。
fn at_capacity(
    pages: &HashMap<String, Arc<PageCell>>,
    max_pages: usize,
    replacing_page: Option<&str>,
) -> bool {
    pages.len() >= max_pages && !replacing_page.is_some_and(|old| pages.contains_key(old))
}

/// mount 已被拒绝，调用方要返回的是拒绝原因；释放失败只能记录，否则组件资源泄漏无人可见。
async fn discard_rejected(component: &mut dyn LiveComponent, path: &str) {
    if let Err(error) = unwind::drop_component(component).await {
        tracing::warn!(path, error = %error, "Livecell component drop failed after rejected mount");
    }
}

fn mount_panic(path: &str, stage: &'static str) -> String {
    tracing::error!(target: "kxed::livecell", path, stage, "livecell component panicked during mount");
    format!("component panicked during {stage}")
}
