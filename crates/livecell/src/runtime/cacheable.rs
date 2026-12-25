use super::mount::MountTurn;
use super::retiring::Requeue;
use super::{
    LivecellRuntime, MountError, MountedPage, RuntimeError, Snapshot, budget, render_page, unwind,
};
use crate::{
    Assets, HydrateManifest, MountCtx, MountReason, PageChrome, RenderCtx, RenderOperation,
    ScopedRuntime, Viewer,
};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

/// 可缓存首屏与浏览器挂载请求共用的占位 page 标识：它不是 mint 出来的 token，不会命中任何已注册 page，HTML 因此对所有读者逐字节相同。
pub const DETACHED_PAGE: &str = "detached";

/// 开发期探针身份：与匿名视图渲染一遍对比，输出不同就说明页面内容跟着 viewer 变。
#[cfg(debug_assertions)]
const PROBE_SUBJECT: &str = "livecell-cacheable-probe";

struct Rendered {
    html: String,
    chrome: PageChrome,
    assets: Assets,
    view_assets: kxed_view::Assets,
    hydrate: Option<HydrateManifest>,
}

impl LivecellRuntime {
    /// 渲染可缓存页的首屏：匿名 viewer 与 `Initial` mount 一次后立即释放，不注册 page、不建 session。
    /// 页面没声明可缓存时返回 `NotCacheable`，输出含会话内容时返回 `CacheViolation`，判定见 LIVECELL.md 的「可缓存的匿名首屏」。
    pub async fn mount_cacheable(
        &self,
        path: &str,
        query: Option<&str>,
        guard: Option<&str>,
        locale: crate::Locale,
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
        if !matched.cacheable {
            return Err(MountError::NotCacheable);
        }
        let viewer = viewer_of(guard, None);
        let rendered = self
            .render_detached(path, query, &matched, &viewer, &locale)
            .await?;
        #[cfg(debug_assertions)]
        {
            let probe = viewer_of(guard, Some(PROBE_SUBJECT));
            let again = self
                .render_detached(path, query, &matched, &probe, &locale)
                .await?;
            if again.html != rendered.html || again.chrome != rendered.chrome {
                return Err(violation(
                    path,
                    "renders differently for different viewers or between requests",
                ));
            }
        }
        self.inner
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(&rendered.assets);
        Ok(MountedPage {
            page: DETACHED_PAGE.to_string(),
            connection: DETACHED_PAGE.to_string(),
            csrf: DETACHED_PAGE.to_string(),
            session: String::new(),
            guard: guard.map(str::to_string),
            // 可缓存首屏会被不同读者共用，不能带某个人的标识。
            viewer_scope: None,
            revision: 0,
            html: rendered.html,
            topics: Vec::new(),
            assets: rendered.assets,
            view_assets: rendered.view_assets,
            hydrate: rendered.hydrate,
            chrome: rendered.chrome,
            notices: crate::NoticeCopy::resolve(&self.inner.language(locale.clone())),
            locale,
            detached: true,
        })
    }

    /// 重挂请求的挂载原因：以占位 page 发来的是可缓存首屏的首次挂载（`Initial`），只对声明可缓存的路径生效；其余是 `Remount`。
    pub(super) fn mount_reason(
        &self,
        attach: bool,
        path: &str,
    ) -> Result<MountReason, RuntimeError> {
        if !attach {
            return Ok(MountReason::Remount);
        }
        let routes = self.inner.routes.lock().unwrap_or_else(|e| e.into_inner());
        match routes.resolve(path) {
            Some(matched) if matched.cacheable => Ok(MountReason::Initial),
            _ => Err(RuntimeError::UnsupportedKind),
        }
    }

    async fn render_detached(
        &self,
        path: &str,
        query: Option<&str>,
        matched: &super::routes::MatchedRoute,
        viewer: &Viewer,
        locale: &crate::Locale,
    ) -> Result<Rendered, MountError> {
        let turn = MountTurn::fresh(
            MountReason::Initial,
            self.inner.config.command_timeout,
            locale.clone(),
        );
        let component = unwind::guarded_sync(|| (matched.factory)()).map_err(|_| {
            MountError::Component(crate::LiveError::internal(
                "component panicked during construct",
            ))
        })?;
        let mut ctx = MountCtx::new(
            path,
            matched.pattern.clone(),
            matched.params.clone(),
            query,
            viewer,
            turn.reason,
        )
        .with_language(self.inner.language(locale.clone()))
        .with_runner(self.procedure_runner());
        let mut pending = Requeue::new(&self.inner, DETACHED_PAGE.to_string(), component);
        let mounted = tokio::time::timeout_at(
            turn.deadline,
            crate::live::within(
                self.procedure_runner(),
                viewer,
                unwind::guarded(async { pending.component().mount(&mut ctx).await }),
            ),
        )
        .await;
        let component = pending.into_component();
        let Ok(mounted) = mounted else {
            self.inner
                .queue_retiring(DETACHED_PAGE.to_string(), component);
            return Err(MountError::Timeout);
        };
        let mounted = mounted.unwrap_or_else(|_| {
            Err(crate::LiveError::internal(
                "component panicked during mount",
            ))
        });
        if let Err(error) = mounted {
            self.inner
                .discard_rejected(DETACHED_PAGE, component, path)
                .await;
            return Err(MountError::Component(error));
        }
        let (topics, loads) = ctx.into_parts();
        if !topics.is_empty() || !loads.is_empty() {
            self.inner
                .discard_rejected(DETACHED_PAGE, component, path)
                .await;
            return Err(violation(
                path,
                "subscribes to topics or registers a background load, which need a page",
            ));
        }
        let language = self.inner.language(locale.clone());
        let mut reactive = ScopedRuntime::with_limits(self.inner.config.reactive_limits());
        let rendered = unwind::guarded_sync(|| {
            let chrome = PageChrome::capture(&component);
            let rendered = render_page(
                &component,
                &mut reactive,
                RenderCtx::new(DETACHED_PAGE, 0),
                viewer,
                RenderOperation::Mount,
                &serde_json::Value::Object(Default::default()),
                Snapshot {
                    restore: true,
                    max_store_bytes: self.inner.max_store_bytes(),
                    known_sensitive: &mut BTreeSet::new(),
                    collections: &mut Default::default(),
                    long: &mut crate::store::LongFields::new(0),
                    language: &language,
                    push_transport: chrome.push_transport,
                    #[cfg(feature = "sdui")]
                    rich_text: self.rich_text_settings(),
                },
            );
            let assets = Assets::default()
                .styles(component.styles())
                .scripts(component.scripts());
            (rendered, chrome, assets)
        });
        let Ok((rendered, chrome, assets)) = rendered else {
            self.inner
                .discard_rejected(DETACHED_PAGE, component, path)
                .await;
            return Err(MountError::Component(crate::LiveError::internal(
                "component panicked during render",
            )));
        };
        let descriptors = super::delivery::merged_descriptors(&assets, &[&rendered.view_assets]);
        let checked = self
            .inner
            .check_html(&rendered.html)
            .and_then(|()| self.inner.check_assets(&descriptors));
        self.inner
            .discard_rejected(DETACHED_PAGE, component, path)
            .await;
        checked.map_err(budget::mount_limit)?;
        let hydrate = rendered
            .snapshot
            .map(|snap| HydrateManifest {
                version: 1,
                seq: 0,
                root_template: snap.template_id,
                slot_count: snap.slots.len() as u32,
                templates: Vec::new(),
            })
            .or_else(|| super::page_render::auto_hydrate_manifest(&rendered.html));
        Ok(Rendered {
            html: rendered.html,
            chrome,
            assets,
            view_assets: rendered.view_assets,
            hydrate,
        })
    }
}

fn violation(path: &str, reason: &'static str) -> MountError {
    tracing::error!(target: "kxed::livecell", path, reason, "cacheable livecell page holds session-bound content");
    MountError::CacheViolation {
        path: path.to_string(),
        reason,
    }
}

fn viewer_of(guard: Option<&str>, subject: Option<&str>) -> Viewer {
    let viewer = match subject {
        Some(subject) => Viewer::authenticated(subject).with_tenant(subject),
        None => Viewer::anonymous(),
    };
    match guard {
        Some(guard) => viewer.with_guard(guard),
        None => viewer,
    }
}
