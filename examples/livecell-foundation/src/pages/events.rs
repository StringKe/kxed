use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, Lazy, LiveBinding, LiveComponent, LiveError, LiveResult, RenderCtx,
    RenderSink, RenderSsr as _, Schema, SchemaRender, Select, SelectOption, TextInput,
};
use kxed::serde_json::{json, Value};
use kxed::view::view;
use std::collections::BTreeMap;
use std::time::Duration;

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

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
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
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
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
                    .live_with(LiveBinding::input().throttle(Duration::from_millis(300))),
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
                    .extra_input_attribute(
                        "data-livecell-on-focus",
                        json!({ "method": "focused" }).to_string(),
                    )
                    .extra_input_attribute(
                        "data-livecell-on-blur",
                        json!({ "method": "blurred", "value": true }).to_string(),
                    )
                    .extra_input_attribute(
                        "data-livecell-on-keydown",
                        json!({ "method": "search", "key": "Enter", "value": true, "prevent": true })
                            .to_string(),
                    ),
            );
        let save_action = json!({ "method": "save" }).to_string();
        let state = json!({"values":self.values,"actions":self.actions,"counts":self.counts})
            .to_string();
        view! {
            <section>
                <h1>"Live events"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&schema, sink))}
                <button type="button" data-livecell-on-click={save_action.as_str()}>"Save"</button>
                <pre id="event-state">{state}</pre>
            </section>
        }
        .render_to(sink);
    }
}
