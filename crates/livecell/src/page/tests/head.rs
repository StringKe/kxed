use super::super::Layout;
use crate::{HeadTag, RenderSink};

#[tokio::test]
async fn component_head_tags_are_injected_and_override_site_defaults() {
    struct ArticlePage {
        slug: String,
    }

    impl crate::LiveComponent for ArticlePage {
        async fn mount(&mut self, ctx: &mut crate::MountCtx<'_>) -> crate::LiveResult {
            self.slug = ctx.param("slug").unwrap_or_default().to_string();
            Ok(())
        }

        fn title(&self) -> Option<String> {
            Some(format!("{} - Docs", self.slug))
        }

        fn head(&self) -> Vec<HeadTag> {
            vec![
                HeadTag::meta_name("description", format!("Guide for {}", self.slug)),
                HeadTag::canonical(format!("https://example.test/docs/{}", self.slug)),
                HeadTag::meta_property("og:title", format!("{} - Docs", self.slug)),
                HeadTag::json_ld(&serde_json::json!({
                    "@context": "https://schema.org",
                    "@type": "Article",
                    "headline": format!("Guide </script> {}", self.slug),
                })),
            ]
        }

        fn render(&self, _ctx: crate::RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_static("article");
        }
    }

    let runtime = crate::LivecellRuntime::default();
    runtime
        .page("/docs/{slug}", || ArticlePage {
            slug: String::new(),
        })
        .expect("docs route");
    let mounted = runtime
        .mount("/docs/intro", None, crate::Viewer::anonymous())
        .await
        .expect("mount docs");

    let layout = Layout::new().with_head(|head| {
        head.extend([
            HeadTag::meta_name("description", "站点默认描述"),
            HeadTag::canonical("https://example.test/"),
            HeadTag::meta_property("og:site_name", "Example"),
            HeadTag::Meta(std::collections::BTreeMap::from([
                ("content".to_string(), "#ffffff".to_string()),
                (
                    "media".to_string(),
                    "(prefers-color-scheme: light)".to_string(),
                ),
                ("name".to_string(), "theme-color".to_string()),
            ])),
            HeadTag::Meta(std::collections::BTreeMap::from([
                ("content".to_string(), "#111111".to_string()),
                (
                    "media".to_string(),
                    "(prefers-color-scheme: dark)".to_string(),
                ),
                ("name".to_string(), "theme-color".to_string()),
            ])),
        ]);
    });

    let html = layout
        .document(mounted.chrome.title_or("/docs/intro"), &mounted)
        .to_html()
        .unwrap();
    let head = &html[..html.find("</head>").expect("head end")];

    assert!(
        head.contains(r#"content="Guide for intro" name="description""#),
        "{head}"
    );
    assert!(!head.contains("站点默认描述"), "{head}");
    assert_eq!(head.matches(r#"name="description""#).count(), 1, "{head}");
    assert!(
        head.contains(r#"href="https://example.test/docs/intro" rel="canonical""#),
        "{head}"
    );
    assert!(
        !head.contains(r#"href="https://example.test/" rel="canonical""#),
        "{head}"
    );
    assert_eq!(head.matches(r#"rel="canonical""#).count(), 1, "{head}");
    assert!(
        head.contains(r#"content="intro - Docs" property="og:title""#),
        "{head}"
    );
    assert!(
        head.contains(r#"content="Example" property="og:site_name""#),
        "{head}"
    );
    assert!(
        head.contains("#ffffff") && head.contains("#111111"),
        "{head}"
    );

    let ld_prefix = r#"<script type="application/ld+json">"#;
    let ld_start = head.find(ld_prefix).expect("json-ld present") + ld_prefix.len();
    let ld_end = ld_start + head[ld_start..].find("</script>").expect("json-ld end");
    let parsed: serde_json::Value =
        serde_json::from_str(&head[ld_start..ld_end]).expect("valid json-ld");
    assert_eq!(parsed["headline"], "Guide </script> intro");
}

#[tokio::test]
async fn layout_injects_default_favicon_and_title_suffix_with_override_support() {
    #[derive(Default)]
    struct IntroPage;

    impl crate::LiveComponent for IntroPage {
        fn title(&self) -> Option<String> {
            Some("Intro".to_string())
        }

        fn render(&self, _ctx: crate::RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_static("intro");
        }
    }

    let runtime = crate::LivecellRuntime::default();
    runtime.page("/", IntroPage::default).unwrap();
    let mounted = runtime
        .mount("/", None, crate::Viewer::anonymous())
        .await
        .unwrap();

    let default_html = Layout::new()
        .with_title_suffix("增长后台")
        .document(mounted.chrome.title_or("/"), &mounted)
        .to_html()
        .unwrap();
    assert!(
        default_html.contains("<title>Intro · 增长后台</title>"),
        "{default_html}"
    );
    assert!(
        default_html.contains(r#"href="/_livecell/favicon.svg" rel="icon" type="image/svg+xml""#),
        "{default_html}"
    );
    assert_eq!(default_html.matches(r#"rel="icon""#).count(), 1);

    let root_fallback = Layout::new()
        .with_title_suffix("客户门户")
        .format_title("/");
    assert_eq!(root_fallback, "客户门户");

    let custom_html = Layout::new()
        .with_favicon("/brand.png")
        .document("Intro · 增长后台", &mounted)
        .to_html()
        .unwrap();
    assert!(
        custom_html.contains(r#"href="/brand.png" rel="icon""#),
        "{custom_html}"
    );
    assert!(
        !custom_html.contains("/_livecell/favicon.svg"),
        "{custom_html}"
    );
    assert_eq!(custom_html.matches(r#"rel="icon""#).count(), 1);
}

#[test]
fn document_emits_command_transport_attribute_only_for_websocket() {
    let page = super::mounted();
    let default_html = Layout::new().document("t", &page).to_html().unwrap();
    assert!(
        !default_html.contains("data-livecell-command-transport"),
        "{default_html}"
    );
    let ws_html = Layout::new()
        .with_command_transport(crate::CommandTransport::Websocket)
        .document("t", &page)
        .to_html()
        .unwrap();
    assert!(
        ws_html.contains(r#"data-livecell-command-transport="websocket""#),
        "{ws_html}"
    );
}

#[test]
fn document_emits_push_transport_and_allows_page_chrome_override() {
    let mut page = super::mounted();
    let default_html = Layout::new().document("t", &page).to_html().unwrap();
    assert!(!default_html.contains("data-livecell-push-default"));
    assert!(
        default_html.contains(r#"data-livecell-push="sse""#),
        "{default_html}"
    );
    let wt_html = Layout::new()
        .with_push_transport(crate::PushTransport::WebTransport)
        .document("t", &page)
        .to_html()
        .unwrap();
    assert!(
        wt_html.contains(r#"data-livecell-push="webtransport""#),
        "{wt_html}"
    );
    page.chrome.push_transport = Some(crate::PushTransport::None);
    let none_html = Layout::new()
        .with_push_transport(crate::PushTransport::Websocket)
        .document("t", &page)
        .to_html()
        .unwrap();
    assert!(none_html.contains(r#"data-livecell-push-default="websocket""#));
    assert!(
        none_html.contains(r#"data-livecell-push="none""#),
        "{none_html}"
    );
}

#[cfg(feature = "sdui")]
#[test]
fn view_assets_keep_endpoint_file_identity_order_and_integrity() {
    use crate::sdui::{bundles, push_style, render_with_assets};
    let mut page = super::mounted();
    let render = |sink: &mut RenderSink<'_>| {
        bundles::push_sdui_components(sink);
        bundles::push_form_widgets(sink);
        push_style(sink, crate::style!(file: "assets/widget.css"));
        sink.push_asset(crate::ViewAsset::Script {
            src: "https://example.test/kxed-sdui-components.js".into(),
            defer: true,
            is_module: false,
            integrity: Some("sha384-abc".into()),
        });
    };
    page.view_assets = render_with_assets(render).1;
    let layout = Layout::new().with_endpoint("/custom/");
    let html = layout
        .clone()
        .with_scripts([bundles::FORM_WIDGETS_SCRIPT])
        .document("page", &page)
        .to_html()
        .unwrap();
    let assets = crate::asset::view_assets_to_descriptors(&page.view_assets);
    assert_eq!(assets.len(), 4);
    let component = &assets[0];
    let crate::AssetDescriptor::Script {
        source: crate::AssetDescriptorSource::File { url },
        order: crate::ScriptOrder::BeforeAlpine,
        ..
    } = component
    else {
        panic!("{component:?}")
    };
    assert!(html.contains(&format!("src=\"/custom/{url}\"")));
    assert!(html.contains(&format!("data-kxed-asset=\"{}\"", component.key())));
    assert!(html.find(url).unwrap() < html.find("alpine-csp.min.js").unwrap());
    assert!(!html.contains("/_livecell/assets/"));
    assert!(!html.contains("/widget.css\""));
    assert_eq!(html.matches("/kxed-form-widgets.js\"").count(), 1);
    assert!(html.find("/kxed-form-widgets.js").unwrap() < html.find("alpine-csp.min.js").unwrap());
    assert!(matches!(
        &assets[1],
        crate::AssetDescriptor::Script {
            order: crate::ScriptOrder::BeforeAlpine,
            ..
        }
    ));
    assert!(matches!(
        &assets[3],
        crate::AssetDescriptor::Script {
            source: crate::AssetDescriptorSource::Remote { .. },
            order: crate::ScriptOrder::Application,
            ..
        }
    ));
    assert!(html.contains("integrity=\"sha384-abc\""));
    let html = layout.static_document(
        crate::StaticDocumentOptions::new("t"),
        crate::Lazy::new(render),
    );
    assert!(html.contains(&format!("src=\"/custom/{url}\"")));
    assert!(!html.contains("/_livecell/assets/"));
}

#[test]
fn client_sdk_tracks_the_effective_mode_and_can_be_requested_explicitly() {
    let mut page = super::mounted();
    let count = |layout: Layout, page: &crate::MountedPage| {
        layout
            .document("page", page)
            .to_html()
            .unwrap()
            .matches("/kxed-clients.js\"")
            .count()
    };
    let layout = Layout::new();
    let clients_hash =
        crate::asset::static_content_hash(crate::asset::CLIENTS_SCRIPT.source.content());
    assert!(layout
        .document("page", &page)
        .to_html()
        .unwrap()
        .contains(&format!("clients:{clients_hash:016x}")));
    assert_eq!(count(layout.clone(), &page), 0);
    page.chrome.push_transport = Some(crate::PushTransport::WebTransport);
    assert_eq!(count(layout.clone(), &page), 1);
    assert_eq!(count(layout.clone().with_clients_sdk(), &page), 1);
    page.chrome.push_transport = Some(crate::PushTransport::None);
    assert_eq!(
        count(
            layout
                .clone()
                .with_push_transport(crate::PushTransport::WebTransport),
            &page
        ),
        0
    );
    assert_eq!(count(layout.with_clients_sdk(), &page), 1);
}
