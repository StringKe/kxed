use super::session::message;
use super::*;
use crate::PushTransport;

struct TransportPage(Option<PushTransport>);

impl LiveComponent for TransportPage {
    async fn event(&mut self, _: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        ctx.return_value("saved");
        ctx.navigate("/wt");
        Ok(())
    }

    fn push_transport(&self) -> Option<PushTransport> {
        self.0
    }

    fn styles(&self) -> Vec<crate::Style> {
        vec![crate::style!(file: "tests/fixtures/plugin.css")]
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<section>feed</section>");
    }
}

#[tokio::test]
async fn navigation_sets_and_clears_the_push_override_on_the_morphed_region() {
    let runtime = LivecellRuntime::default();
    runtime.page("/default", || TransportPage(None)).unwrap();
    runtime
        .page("/wt", || TransportPage(Some(PushTransport::WebTransport)))
        .unwrap();
    runtime
        .page("/quiet", || TransportPage(Some(PushTransport::None)))
        .unwrap();
    let viewer = Viewer::anonymous();
    let page = runtime
        .mount("/default", None, viewer.clone())
        .await
        .unwrap();
    assert!(!page.html.contains("data-livecell-push-override"));
    let mut cmd = message(&page, ClientKind::Navigate, "/wt");
    let styles = crate::Assets::default()
        .styles([crate::style!(file: "tests/fixtures/plugin.css")])
        .descriptors();
    for (url, mode) in [
        ("/wt", Some("webtransport")),
        ("/quiet", Some("none")),
        ("/default", None),
    ] {
        cmd.target = url.to_owned();
        cmd.event_id = format!("nav-{}", url.trim_start_matches('/'));
        let response = runtime.handle(cmd.clone(), &viewer).await.unwrap();
        assert!(response.error.is_none(), "{response:?}");
        let Effect::Morph { target, html } = &response.effects[0] else {
            panic!("切页必须替换页面内容");
        };
        assert_eq!(target, &cmd.page);
        assert!(html.starts_with(&format!("<div id=\"lc-{}\"", response.page)));
        match mode {
            Some(mode) => {
                assert!(html.contains(&format!("data-livecell-push-override=\"{mode}\"")))
            }
            None => assert!(!html.contains("data-livecell-push-override")),
        }
        assert_eq!(response.assets, styles);
        cmd.page = response.page;
        cmd.connection = response.connection.unwrap();
        cmd.csrf = response.csrf.unwrap();
        cmd.revision = response.revision;
    }
    let save = ClientMessage {
        page: cmd.page,
        connection: cmd.connection,
        csrf: cmd.csrf,
        revision: cmd.revision,
        ..message(&page, ClientKind::Event, "save")
    };
    let saved = runtime.handle(save, &viewer).await.unwrap();
    assert_eq!(saved.returns, [serde_json::json!("saved")]);
    assert_eq!(saved.assets, styles);
    assert!(matches!(&saved.effects[2], Effect::Navigate { url } if url == "/wt"));
}

struct SdkPage;

impl LiveComponent for SdkPage {
    fn scripts(&self) -> Vec<crate::Script> {
        vec![crate::asset::CLIENTS_SCRIPT]
    }

    fn push_transport(&self) -> Option<PushTransport> {
        Some(PushTransport::WebTransport)
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<section>client</section>");
    }
}

#[tokio::test]
async fn explicit_clients_script_remains_a_required_navigation_asset() {
    let runtime = LivecellRuntime::default();
    runtime.page("/default", || TransportPage(None)).unwrap();
    runtime.page("/sdk", || SdkPage).unwrap();
    let viewer = Viewer::anonymous();
    let page = runtime
        .mount("/default", None, viewer.clone())
        .await
        .unwrap();
    let response = runtime
        .handle(message(&page, ClientKind::Navigate, "/sdk"), &viewer)
        .await
        .unwrap();
    let assets = crate::Assets::default().scripts([crate::asset::CLIENTS_SCRIPT]);
    assert_eq!(response.assets, assets.descriptors());
}
