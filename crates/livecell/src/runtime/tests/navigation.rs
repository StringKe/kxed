use super::support::{Counter, message};
use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct AssetCounter(Counter);

struct EventNavigator {
    dropped: Arc<AtomicBool>,
}

impl LiveComponent for EventNavigator {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "go" => {
                ctx.return_value("mounted-b");
                ctx.dispatch("navigation:complete", [json!({"source": "a"})]);
                ctx.effect(
                    Effect::custom("plugin:navigation", json!({"phase": "before"})).unwrap(),
                );
                ctx.notify("success", "moving to B");
                ctx.navigate("/event-b?tab=details");
                Ok(())
            }
            "invalid" => {
                ctx.navigate("/event-b");
                ctx.add_error("name", "Name is required");
                Ok(())
            }
            "fail" => {
                ctx.navigate("/event-b");
                Err(crate::LiveError::conflict("navigation rejected"))
            }
            _ => Err(crate::LiveError::not_found("unknown event")),
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        "Page A"
    }

    async fn drop_component(&mut self) -> crate::LiveResult {
        self.dropped.store(true, Ordering::Release);
        Ok(())
    }
}

struct MountProbe {
    mounts: Arc<AtomicUsize>,
}

impl LiveComponent for MountProbe {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        self.mounts.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        "Page B"
    }
}

impl LiveComponent for AssetCounter {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        self.0.event(event, ctx).await
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl crate::RenderSsr + 'a {
        self.0.render(ctx)
    }

    fn styles(&self) -> Vec<crate::Style> {
        vec![crate::style!(file: "tests/fixtures/plugin.css")]
    }

    fn scripts(&self) -> Vec<crate::Script> {
        vec![crate::script!(remote: "https://example.test/navigation.js")]
    }
}

#[tokio::test]
async fn navigation_mounts_new_page_and_drops_old_page() {
    let runtime = LivecellRuntime::default();
    let old_dropped = Arc::new(AtomicBool::new(false));
    let old_probe = old_dropped.clone();
    runtime
        .page("/a", move || Counter {
            value: 1,
            dropped: old_probe.clone(),
        })
        .unwrap();
    runtime
        .page("/b", || {
            AssetCounter(Counter {
                value: 2,
                dropped: Arc::new(AtomicBool::new(false)),
            })
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.target = "/b?tab=one".to_string();
    navigate.calls.clear();

    let response = runtime.handle(navigate.clone(), &viewer).await.unwrap();
    assert_eq!(runtime.handle(navigate, &viewer).await.unwrap(), response);
    assert_ne!(response.page, mounted.page);
    assert!(response.connection.is_some() && response.csrf.is_some());
    assert!(
        matches!(&response.effects[0], Effect::Morph { target, html } if target == &mounted.page && html.contains(">2</div>"))
    );
    assert!(
        matches!(&response.effects[1], Effect::Morph { target, html } if target == "livecell-notifications" && !html.contains("data-notification-id"))
    );
    assert!(matches!(&response.effects[2], Effect::Navigate { url } if url == "/b?tab=one"));
    assert_eq!(response.assets.len(), 2);
    assert_eq!(
        serde_json::to_value(&response).unwrap()["assets"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let assets = serde_json::to_value(&response.assets).unwrap();
    assert_eq!(assets[0]["kind"], "style");
    assert!(
        assets[0]["source"]["url"]
            .as_str()
            .unwrap()
            .starts_with("assets/")
    );
    assert_eq!(assets[1]["kind"], "script");
    assert_eq!(
        assets[1]["source"]["url"],
        "https://example.test/navigation.js"
    );
    assert!(old_dropped.load(Ordering::Acquire));

    let navigate_back = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: response.connection.clone().unwrap(),
        page: response.page.clone(),
        guard: None,
        csrf: response.csrf.clone().unwrap(),
        revision: response.revision,
        event_id: "navigate-back".to_string(),
        kind: ClientKind::Navigate,
        target: "/a".to_string(),
        payload: serde_json::json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    };
    let returned = runtime
        .handle(navigate_back.clone(), &viewer)
        .await
        .unwrap();
    assert_eq!(
        runtime.handle(navigate_back, &viewer).await.unwrap(),
        returned
    );
    assert_ne!(returned.page, mounted.page);
    assert_ne!(returned.page, response.page);
    assert_eq!(returned.revision, 0);
    assert!(
        matches!(&returned.effects[0], Effect::Morph { target, html } if target == &response.page && html.contains(">1</div>"))
    );

    let mut after_navigation = message(&mounted);
    after_navigation.event_id = "after-navigation".to_string();
    assert_eq!(
        runtime.handle(after_navigation, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
}

#[tokio::test]
async fn event_navigation_runs_the_page_lifecycle_and_retires_the_original_event() {
    let runtime = LivecellRuntime::default();
    let dropped = Arc::new(AtomicBool::new(false));
    let dropped_probe = dropped.clone();
    runtime
        .page("/event-a", move || EventNavigator {
            dropped: dropped_probe.clone(),
        })
        .unwrap();
    runtime
        .page("/event-b", || {
            AssetCounter(Counter {
                value: 10,
                dropped: Arc::new(AtomicBool::new(false)),
            })
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/event-a", None, viewer.clone())
        .await
        .unwrap();
    let mut request = message(&mounted);
    request.event_id = "event-navigation".to_string();
    request.target = "go".to_string();
    request.calls[0].method = "go".to_string();

    let response = runtime.handle(request.clone(), &viewer).await.unwrap();
    assert_ne!(response.page, mounted.page);
    assert_eq!(response.revision, 0);
    assert!(response.connection.is_some() && response.csrf.is_some());
    assert_eq!(response.returns, [json!("mounted-b")]);
    assert_eq!(response.dispatches[0].name, "navigation:complete");
    assert_eq!(response.assets.len(), 2);
    assert!(
        matches!(&response.effects[0], Effect::Morph { target, html } if target == &mounted.page && html.contains(">10</div>"))
    );
    assert!(
        matches!(&response.effects[1], Effect::Morph { html, .. } if html.contains("moving to B"))
    );
    assert!(
        matches!(&response.effects[2], Effect::Navigate { url } if url == "/event-b?tab=details")
    );
    assert!(
        matches!(&response.effects[3], Effect::Custom { kind, .. } if kind == "plugin:navigation")
    );
    assert!(dropped.load(Ordering::Acquire));
    assert_eq!(runtime.handle(request, &viewer).await.unwrap(), response);

    let next = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: response.connection.clone().unwrap(),
        page: response.page.clone(),
        guard: None,
        csrf: response.csrf.clone().unwrap(),
        revision: response.revision,
        event_id: "event-on-b".to_string(),
        kind: ClientKind::Event,
        target: "increment".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![crate::ComponentCall {
            method: "increment".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    };
    let next_response = runtime.handle(next, &viewer).await.unwrap();
    assert_eq!(next_response.revision, 1);
    assert!(
        matches!(&next_response.effects[0], Effect::Morph { html, .. } if html.contains(">11</div>"))
    );
}

#[tokio::test]
async fn validation_or_component_failure_cancels_deferred_navigation() {
    for target in ["invalid", "fail"] {
        let runtime = LivecellRuntime::default();
        runtime
            .page("/event-a", || EventNavigator {
                dropped: Arc::new(AtomicBool::new(false)),
            })
            .unwrap();
        let mounts = Arc::new(AtomicUsize::new(0));
        let mount_probe = mounts.clone();
        runtime
            .page("/event-b", move || MountProbe {
                mounts: mount_probe.clone(),
            })
            .unwrap();
        let viewer = Viewer::anonymous();
        let mounted = runtime
            .mount("/event-a", None, viewer.clone())
            .await
            .unwrap();
        let mut request = message(&mounted);
        request.event_id = format!("cancel-{target}");
        request.target = target.to_string();
        request.calls[0].method = target.to_string();

        let response = runtime.handle(request, &viewer).await.unwrap();
        assert_eq!(response.page, mounted.page);
        assert!(response.connection.is_none() && response.csrf.is_none());
        assert!(response.assets.is_empty());
        assert!(
            !response
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Navigate { .. }))
        );
        assert_eq!(mounts.load(Ordering::Acquire), 0);
        if target == "invalid" {
            assert!(response.error.is_none());
            assert!(
                response
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Validation { .. }))
            );
        } else {
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, "component_conflict");
            assert_eq!(error.message, "navigation rejected");
        }
    }
}

#[test]
fn navigation_rejects_external_or_fragment_urls() {
    for url in [
        "https://example.com",
        "//example.com",
        "/page#fragment",
        "/\\example.com",
        "/\t/example.com",
    ] {
        assert_eq!(navigation_target(url), Err(RuntimeError::InvalidNavigation));
    }
}
