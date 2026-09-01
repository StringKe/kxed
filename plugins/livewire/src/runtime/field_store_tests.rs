use super::*;
use crate::{
    Builder, BuilderType, Checkbox, ComponentCall, ComponentFuture, ComponentUpdate, EventContext,
    Html, KeyValue, Radio, RadioOption, Repeater, Schema, Select, SelectOption, Slider, Step,
    TagsInput, TextInput, Toggle, Wizard, FIELD_ADD, FIELD_NEXT, FIELD_REMOVE, FIELD_REORDER,
    FIELD_SELECT,
};
use serde_json::json;

struct OwnedFields;

impl LiveComponent for OwnedFields {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(format!("unexpected {}", event.target)) })
    }

    fn render(&self, context: crate::RenderContext<'_>) -> Html {
        Html::fragment([
            context.render(
                Repeater::make("members")
                    .schema(Schema::new().component(TextInput::make("email").live())),
            ),
            context.render(
                Select::make("status")
                    .options([
                        SelectOption::new("open", "Open"),
                        SelectOption::new("closed", "Closed"),
                    ])
                    .searchable(),
            ),
            context.render(Wizard::make("onboarding").steps([
                Step::make("Profile").schema(Schema::new().component(TextInput::make("name"))),
                Step::make("Team").schema(Schema::new().component(TextInput::make("role"))),
            ])),
            context.render(KeyValue::make("headers").live()),
            context.render(TagsInput::make("tags").live()),
            context.render(
                Builder::make("content").types([BuilderType::new("hero", "Hero")
                    .schema(Schema::new().component(TextInput::make("headline").live()))]),
            ),
            context.render(Checkbox::make("agree").live()),
            context.render(Toggle::make("enabled").live()),
            context.render(Slider::make("volume").live()),
            context.render(
                Radio::make("choice")
                    .options([RadioOption::new("a", "A"), RadioOption::new("b", "B")])
                    .live(),
            ),
        ])
    }
}

fn call(
    mounted: &MountedPage,
    event_id: &str,
    method: &str,
    params: Vec<serde_json::Value>,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: method.to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: method.to_string(),
            params,
            metadata: json!({}),
        }],
    }
}

#[tokio::test]
async fn collection_select_and_wizard_persist_across_render_event_render() {
    let runtime = LivewireRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();
    assert!(mounted
        .html
        .as_str()
        .contains("data-livewire-click=\"$field.add\""));
    assert!(mounted
        .html
        .as_str()
        .contains("data-livewire-click=\"$field.select\""));
    assert!(mounted
        .html
        .as_str()
        .contains("data-livewire-wizard=\"onboarding\""));
    assert!(mounted.html.as_str().contains("name=\"name\""));
    assert!(!mounted.html.as_str().contains("name=\"role\""));

    let mut add = call(&mounted, "add-1", FIELD_ADD, vec![json!("members")]);
    add.revision = 0;
    let added = runtime.handle(add, &viewer).await.unwrap();
    assert!(added.error.is_none());
    let html = added
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("name=\"members.0.email\""));
    assert!(html.contains("data-livewire-model=\"field:members.0.email\""));

    let mut headers = call(&mounted, "headers-1", FIELD_ADD, vec![json!("headers")]);
    headers.revision = added.revision;
    headers.connection = mounted.connection.clone();
    headers.page = mounted.page.clone();
    headers.csrf = mounted.csrf.clone();
    let added_headers = runtime.handle(headers, &viewer).await.unwrap();
    let html = added_headers
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("data-livewire-model=\"field:headers.0.key\""));

    let mut content = call(
        &mounted,
        "content-1",
        FIELD_ADD,
        vec![json!("content"), json!("hero")],
    );
    content.revision = added_headers.revision;
    content.connection = mounted.connection.clone();
    content.page = mounted.page.clone();
    content.csrf = mounted.csrf.clone();
    let added_content = runtime.handle(content, &viewer).await.unwrap();
    let html = added_content
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("data-builder-type=\"hero\""));
    assert!(html.contains("data-livewire-model=\"field:content.0.headline\""));

    let mut select = call(
        &mounted,
        "select-1",
        FIELD_SELECT,
        vec![json!("status"), json!("open")],
    );
    select.revision = added_content.revision;
    select.connection = mounted.connection.clone();
    select.page = mounted.page.clone();
    select.csrf = mounted.csrf.clone();
    let selected = runtime.handle(select, &viewer).await.unwrap();
    let html = selected
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("aria-selected=\"true\""));
    assert!(
        html.contains("data-livewire-params=\"[&quot;status&quot;,&quot;open&quot;]\"")
            || html.contains("value=\"open\"")
    );

    let mut next = call(&mounted, "next-1", FIELD_NEXT, vec![json!("onboarding")]);
    next.revision = selected.revision;
    next.connection = mounted.connection.clone();
    next.page = mounted.page.clone();
    next.csrf = mounted.csrf.clone();
    let stepped = runtime.handle(next, &viewer).await.unwrap();
    let html = stepped
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("name=\"name\"") || html.matches("name=\"name\"").count() == 0);
}

fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap()
}

fn follow(
    mounted: &MountedPage,
    previous: &ServerMessage,
    event_id: &str,
    method: &str,
    params: Vec<serde_json::Value>,
) -> ClientMessage {
    let mut message = call(mounted, event_id, method, params);
    message.revision = previous.revision;
    message
}

fn update(
    mounted: &MountedPage,
    previous: &ServerMessage,
    event_id: &str,
    path: &str,
    value: serde_json::Value,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision: previous.revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: path.to_string(),
        payload: json!({"value": value}),
        updates: vec![ComponentUpdate {
            path: path.to_string(),
            value,
        }],
        calls: Vec::new(),
    }
}

#[tokio::test]
async fn repeater_reorder_moves_values_and_stable_keys() {
    let runtime = LivewireRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();
    let first = runtime
        .handle(
            call(&mounted, "add-1", FIELD_ADD, vec![json!("members")]),
            &viewer,
        )
        .await
        .unwrap();
    let second = runtime
        .handle(
            follow(&mounted, &first, "add-2", FIELD_ADD, vec![json!("members")]),
            &viewer,
        )
        .await
        .unwrap();
    let alice = runtime
        .handle(
            update(
                &mounted,
                &second,
                "email-1",
                "field:members.0.email",
                json!("alice@x.test"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let bob = runtime
        .handle(
            update(
                &mounted,
                &alice,
                "email-2",
                "field:members.1.email",
                json!("bob@x.test"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let before = morph_html(&bob);
    assert!(
        before.find("value=\"alice@x.test\"").unwrap()
            < before.find("value=\"bob@x.test\"").unwrap()
    );
    assert!(
        before.find("repeater:members:1").unwrap() < before.find("repeater:members:2").unwrap()
    );

    let reordered = runtime
        .handle(
            follow(
                &mounted,
                &bob,
                "reorder-1",
                FIELD_REORDER,
                vec![json!("members"), json!(1), json!(-1)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(reordered.error.is_none());
    let after = morph_html(&reordered);
    assert!(
        after.find("value=\"bob@x.test\"").unwrap() < after.find("value=\"alice@x.test\"").unwrap()
    );
    assert!(after.find("repeater:members:2").unwrap() < after.find("repeater:members:1").unwrap());
    assert!(after.contains("name=\"members.0.email\""));
    assert!(after.contains("name=\"members.1.email\""));
}

fn patch(
    mounted: &MountedPage,
    revision: u64,
    event_id: &str,
    path: &str,
    value: serde_json::Value,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: path.to_string(),
        payload: json!({"value": value}),
        updates: vec![ComponentUpdate {
            path: path.to_string(),
            value,
        }],
        calls: Vec::new(),
    }
}

#[tokio::test]
async fn scalar_and_collection_fields_keep_store_values_after_morph() {
    let runtime = LivewireRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();

    let volume = runtime
        .handle(
            patch(&mounted, 0, "vol", "field:volume", json!("42")),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&volume).contains("value=\"42\""));
    let agree = runtime
        .handle(
            patch(
                &mounted,
                volume.revision,
                "agree",
                "field:agree",
                json!(true),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&agree).contains("name=\"agree\""));
    assert!(morph_html(&agree).contains(" checked"));
    let enabled = runtime
        .handle(
            patch(
                &mounted,
                agree.revision,
                "enabled",
                "field:enabled",
                json!(true),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&enabled).contains("role=\"switch\""));
    assert!(morph_html(&enabled).contains(" checked"));
    let choice = runtime
        .handle(
            patch(
                &mounted,
                enabled.revision,
                "choice",
                "field:choice",
                json!("b"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&choice).contains("value=\"b\""));
    assert!(morph_html(&choice).contains(" checked"));

    let headers = runtime
        .handle(
            follow(&mounted, &choice, "kv-1", FIELD_ADD, vec![json!("headers")]),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&headers);
    assert!(html.contains("key-value:headers:1"));
    assert!(!html.contains("name=\"headers[0][key]\"") || !html.contains("value=\"1\""));
    let named = runtime
        .handle(
            patch(
                &mounted,
                headers.revision,
                "hk",
                "field:headers.0.key",
                json!("accept"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&named).contains("value=\"accept\""));
    assert!(morph_html(&named).contains("key-value:headers:1"));

    let tagged = runtime
        .handle(
            patch(
                &mounted,
                named.revision,
                "tags",
                "field:tags",
                json!(["rust", "alpine"]),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&tagged).contains(">rust<"));
    assert!(morph_html(&tagged).contains(">alpine<"));
    let removed = runtime
        .handle(
            follow(
                &mounted,
                &tagged,
                "tag-rm",
                FIELD_REMOVE,
                vec![json!("tags"), json!(0)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(!morph_html(&removed).contains(">rust<"));
    assert!(morph_html(&removed).contains(">alpine<"));

    let block = runtime
        .handle(
            follow(
                &mounted,
                &removed,
                "block-1",
                FIELD_ADD,
                vec![json!("content"), json!("hero")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let headline = runtime
        .handle(
            patch(
                &mounted,
                block.revision,
                "hd",
                "field:content.0.headline",
                json!("Hello"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&headline).contains("value=\"Hello\""));
}
