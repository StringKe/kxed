use kxed::plugins::livecell::elements::{HtmlButton, HtmlH1, HtmlPre, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, ComponentFuture, DomEvent, EventAction, EventContext, Html, LiveBinding,
    LiveComponent, LiveError, RenderContext, Schema, SchemaRender, Select, SelectOption, TextInput,
};
use kxed::serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct EventsPage {
    values: BTreeMap<String, Value>,
    actions: BTreeMap<String, Value>,
    counts: BTreeMap<String, u64>,
}

impl LiveComponent for EventsPage {
    fn title(&self) -> Option<String> {
        Some("Live events".into())
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if let Some(field) = event.target.strip_prefix("field:") {
                self.values
                    .insert(field.to_string(), event.payload["value"].clone());
            } else {
                match event.target.as_str() {
                    "focused" | "blurred" | "search" | "save" => {
                        self.actions.insert(event.target.clone(), event.payload);
                    }
                    target => return Err(LiveError::not_found(format!("unknown event {target}"))),
                }
            }
            *self.counts.entry(event.target).or_default() += 1;
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let schema = Schema::new()
            .component(
                TextInput::make("typing")
                    .label("Input with debounce")
                    .live(),
            )
            .component(
                TextInput::make("leaving")
                    .label("Update on blur")
                    .live_with(LiveBinding::new().on_blur()),
            )
            .component(
                TextInput::make("entering")
                    .label("Update on Enter")
                    .live_with(LiveBinding::new().on_enter()),
            )
            .component(
                TextInput::make("throttled")
                    .label("Input with throttle")
                    .live_with(LiveBinding::input().throttle(300)),
            )
            .component(
                Select::make("choice")
                    .label("Update on change")
                    .options([SelectOption::new("a", "A"), SelectOption::new("b", "B")])
                    .live_with(LiveBinding::new().on_change()),
            )
            .component(
                TextInput::make("actions")
                    .label("Focus, blur and Enter actions")
                    .on(DomEvent::Focus, EventAction::new("focused"))
                    .on(DomEvent::Blur, EventAction::new("blurred").value())
                    .on(
                        DomEvent::KeyDown,
                        EventAction::new("search")
                            .key("Enter")
                            .value()
                            .prevent_default(),
                    ),
            );
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Live events")))
            .child(context.render(schema))
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .on(DomEvent::Click, EventAction::new("save"))
                    .child(Html::text("Save")),
            )
            .child(
                HtmlPre::new().id("event-state").child(Html::text(
                    &json!({"values":self.values,"actions":self.actions,"counts":self.counts})
                        .to_string(),
                )),
            )
            .to_html()
    }
}
