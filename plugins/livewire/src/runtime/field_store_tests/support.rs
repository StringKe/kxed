use super::super::*;
use crate::{
    Builder, BuilderType, Checkbox, ComponentCall, ComponentFuture, ComponentUpdate, EventContext,
    Html, KeyValue, Radio, RadioOption, Repeater, Schema, Select, SelectOption, Slider, Step,
    TagsInput, TextInput, Toggle, Wizard,
};
use serde_json::json;

pub(super) struct OwnedFields;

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

pub(super) fn call(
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

pub(super) fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap()
}

pub(super) fn follow(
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

pub(super) fn update(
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

pub(super) fn patch(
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
