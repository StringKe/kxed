use super::*;
use crate::{
    ClientKind, ClientMessage, DETACHED_PAGE, LiveComponent, MountCtx, MountReason, RenderCtx,
};
use std::sync::Mutex;

fn message(page: &str, revision: u64, event_id: &str, target: &str) -> ClientMessage {
    ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: "placeholder".to_string(),
        page: page.to_string(),
        guard: None,
        csrf: "placeholder".to_string(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Remount,
        target: target.to_string(),
        payload: serde_json::json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

/// 只读文档页：mount 记下来由，viewer 与话题由测试决定是否介入。
#[derive(Clone, Default)]
struct DocPage {
    reasons: Arc<Mutex<Vec<MountReason>>>,
    greet_viewer: bool,
    topic: bool,
    load: bool,
    greeting: String,
}

impl LiveComponent for DocPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        self.reasons.lock().unwrap().push(ctx.reason());
        if self.greet_viewer {
            self.greeting = ctx.viewer().subject().unwrap_or("guest").to_string();
        }
        if self.topic {
            ctx.subscribe("news");
        }
        if self.load {
            ctx.load_async("later", async { 1 });
        }
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut crate::EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::PreEscaped(format!("<p>docs {}</p>", self.greeting))
    }
}

fn runtime_with(page: DocPage) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime
        .cacheable_page("/docs/{name}", move || page.clone())
        .unwrap();
    runtime.page("/account", DocPage::default).unwrap();
    runtime
}

async fn mount_cached(runtime: &LivecellRuntime, path: &str) -> Result<MountedPage, MountError> {
    runtime
        .mount_cacheable(path, None, None, runtime.default_locale())
        .await
}

#[tokio::test]
async fn a_cacheable_first_screen_has_no_page_and_the_same_bytes_for_every_reader() {
    let runtime = runtime_with(DocPage::default());
    let first = mount_cached(&runtime, "/docs/a").await.unwrap();
    let second = mount_cached(&runtime, "/docs/a").await.unwrap();
    assert!(first.detached && first.session.is_empty());
    assert_eq!(first.page, DETACHED_PAGE);
    assert!(first.html.as_str().contains("id=\"lc-detached\""));
    assert_eq!(first.html.as_str(), second.html.as_str());
    assert!(runtime.inner.pages.read().unwrap().is_empty());
    assert_eq!(runtime.inner.sessions.read().unwrap().len(), 0);
}

#[tokio::test]
async fn a_page_that_is_not_declared_cacheable_is_refused() {
    let runtime = runtime_with(DocPage::default());
    let refused = mount_cached(&runtime, "/account").await.err();
    assert_eq!(refused, Some(MountError::NotCacheable));
    let unknown = mount_cached(&runtime, "/missing/deep/path").await.err();
    assert_eq!(unknown, Some(MountError::NotFound));
}

#[tokio::test]
async fn topics_and_background_loads_are_session_content_and_fail_the_mount() {
    for (page, reason) in [
        (
            DocPage {
                topic: true,
                ..DocPage::default()
            },
            "topic",
        ),
        (
            DocPage {
                load: true,
                ..DocPage::default()
            },
            "load",
        ),
    ] {
        let runtime = runtime_with(page);
        let error = mount_cached(&runtime, "/docs/a")
            .await
            .err()
            .expect("fails");
        assert!(
            matches!(error, MountError::CacheViolation { .. }),
            "{reason}: {error:?}"
        );
        assert!(runtime.inner.pages.read().unwrap().is_empty());
    }
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn output_that_follows_the_viewer_is_caught_while_developing() {
    let runtime = runtime_with(DocPage {
        greet_viewer: true,
        ..DocPage::default()
    });
    let error = mount_cached(&runtime, "/docs/a")
        .await
        .err()
        .expect("fails");
    assert!(
        matches!(error, MountError::CacheViolation { .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn the_first_interaction_mounts_a_real_page_without_recovery() {
    let reasons = Arc::new(Mutex::new(Vec::new()));
    let runtime = runtime_with(DocPage {
        reasons: reasons.clone(),
        ..DocPage::default()
    });
    assert!(!runtime.is_recovery_enabled());
    let attached = runtime
        .remount(
            message(DETACHED_PAGE, 0, "a1", "/docs/a?x=1"),
            &Viewer::anonymous(),
            None,
        )
        .await
        .unwrap();
    assert!(attached.session_changed && !attached.session.is_empty());
    let response = &attached.response;
    assert_ne!(response.page, DETACHED_PAGE);
    assert!(response.connection.is_some() && response.csrf.is_some());
    assert!(matches!(
        &response.effects[..],
        [Effect::Morph { target, .. }] if target == DETACHED_PAGE
    ));
    assert!(
        runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&response.page)
    );
    assert_eq!(*reasons.lock().unwrap(), vec![MountReason::Initial]);
}

#[tokio::test]
async fn only_cacheable_pages_accept_the_placeholder_page() {
    let runtime = runtime_with(DocPage::default());
    let error = runtime
        .remount(
            message(DETACHED_PAGE, 0, "a2", "/account"),
            &Viewer::anonymous(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error, RuntimeError::UnsupportedKind);
    let error = runtime
        .remount(
            message("some-dead-page", 0, "a3", "/docs/a"),
            &Viewer::anonymous(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error, RuntimeError::UnsupportedKind);
    assert!(runtime.inner.pages.read().unwrap().is_empty());
}
