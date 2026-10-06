use super::*;
use crate::{AssetDescriptor, AssetDescriptorSource, AssetSource, Assets, RemountReason};
use crate::{Catalog, ComponentFuture, Locale};
use serde_json::json;

fn effects() -> Vec<(Effect, bool)> {
    vec![
        (
            Effect::Morph {
                target: "#room".to_string(),
                html: "<p>hi</p>".to_string(),
            },
            true,
        ),
        (
            Effect::Event {
                name: "room:updated".to_string(),
                payload: json!({"n": 1}),
            },
            true,
        ),
        (
            Effect::Custom {
                kind: "toast".to_string(),
                payload: json!({}),
            },
            true,
        ),
        (
            Effect::Redirect {
                url: "/next".to_string(),
            },
            true,
        ),
        (
            Effect::Navigate {
                url: "/next".to_string(),
            },
            true,
        ),
        (
            Effect::Validation {
                errors: json!({"name": ["required"]}),
            },
            false,
        ),
        (
            Effect::Remount {
                reason: RemountReason::Gone,
            },
            false,
        ),
    ]
}

#[test]
fn relayed_deliveries_admit_only_the_server_push_effect_kinds() {
    let runtime = LivecellRuntime::default();
    for (effect, admitted) in effects() {
        assert_eq!(
            runtime.check_relayed(&effect, &[]).is_ok(),
            admitted,
            "{effect:?}"
        );
    }
}

#[test]
fn relayed_deliveries_reuse_the_outbound_size_and_url_checks() {
    let runtime = LivecellRuntime::default();
    let oversized = Effect::Morph {
        target: "#room".to_string(),
        html: "x".repeat(runtime.config().max_html_bytes + 1),
    };
    assert!(runtime.check_relayed(&oversized, &[]).is_err());
    for url in ["javascript:alert(1)", "data:text/html,x"] {
        let redirect = Effect::Redirect {
            url: url.to_string(),
        };
        assert!(runtime.check_relayed(&redirect, &[]).is_err(), "{url}");
    }
    let bogus = AssetDescriptor::Script {
        key: "script:remote:javascript:x".to_string(),
        source: AssetDescriptorSource::Remote {
            url: "javascript:alert(1)".into(),
        },
        defer: true,
        module: false,
        order: crate::ScriptOrder::Application,
    };
    let morph = effects().remove(0).0;
    assert!(runtime.check_relayed(&morph, &[bogus]).is_err());
}

#[test]
fn the_registry_returns_static_sources_for_compiled_and_rendered_assets() {
    let runtime = LivecellRuntime::default();
    let declared = Assets::default()
        .scripts([crate::script!(remote: "https://cdn.example.test/app.js")])
        .descriptors();
    let compiled = Assets::livecell().descriptors();
    let AssetDescriptor::Style {
        source: AssetDescriptorSource::File { url },
        ..
    } = &compiled[0]
    else {
        panic!("the first livecell asset is a file style");
    };
    let request = url.strip_prefix("assets/").unwrap();
    let Some(AssetSource::File { logical_path, .. }) = runtime.registered_file(request) else {
        panic!("compiled file assets resolve on every node");
    };
    assert_eq!(logical_path, "assets/tokens.css");
    assert!(runtime
        .registered_file("0000000000000000/tokens.css")
        .is_none());
    assert_eq!(
        runtime.registered_remote("https://cdn.example.test/app.js"),
        Some("https://cdn.example.test/app.js")
    );
    assert!(runtime
        .registered_remote("https://evil.example.test/x.js")
        .is_none());
    assert_eq!(declared.len(), 1);
}

struct Greeting;

impl LiveComponent for Greeting {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let locale = context.locale().to_string();
        Box::pin(async move {
            assert!(!locale.is_empty());
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::text(&format!("{}:{}", context.locale(), context.t("greeting")))
    }
}

#[tokio::test]
async fn a_localized_mount_renders_with_the_negotiated_locale() {
    let runtime = LivecellRuntime::default();
    let catalog = Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .build();
    let en = Locale::en();
    let zh = Locale::parse("zh-CN").unwrap();
    runtime
        .i18n(catalog, en.clone(), vec![en.clone(), zh.clone()])
        .unwrap();
    assert!(runtime
        .i18n(Catalog::empty(), en.clone(), vec![en.clone()])
        .is_err());
    runtime.page("/hello", || Greeting).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount_localized("/hello", None, viewer.clone(), None, zh.clone())
        .await
        .unwrap();
    assert_eq!(mounted.locale, zh);
    assert!(mounted.html.rendered().contains("zh-CN:你好"));
    let unsupported = Locale::parse("fr").unwrap();
    let fallback = runtime
        .mount_localized("/hello", None, viewer.clone(), None, unsupported)
        .await
        .unwrap();
    assert_eq!(
        fallback.locale, en,
        "a locale outside the supported set falls back"
    );
    let plain = runtime.mount("/hello", None, viewer).await.unwrap();
    assert!(plain.html.rendered().contains("en:Hello"));
}
