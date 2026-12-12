//! Transfer、Cascader、Mentions 与 Autocomplete 的 `remote(query)`：与 `Select::remote` 同一份 `OptionsInput` 与 `Collection`，由 `FormState::options` 在各自的触发事件上调用，取回的选项进入控件渲染。

use super::procedures::Runner;
use crate::sdui::{
    Autocomplete, Cascader, ComponentEvent, EventCtx, FormState, LiveComponent, LiveError,
    LiveResult, LivecellRuntime, Mentions, RenderCtx, RenderSink, Schema, SchemaRender, Transfer,
    Viewer,
};
use serde_json::json;
use std::sync::Arc;

#[derive(Default)]
struct Picker {
    form: FormState,
}

impl Picker {
    fn schema() -> Schema {
        Schema::new()
            .component(Transfer::make("members").remote("t.countries"))
            .component(Cascader::make("region").remote("t.countries"))
            .component(Mentions::make("note").remote("t.countries"))
            .component(Autocomplete::make("city").remote("t.countries"))
    }
}

impl LiveComponent for Picker {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.form.options(&Self::schema(), &event, ctx).await? {
            true => Ok(()),
            false => Err(LiveError::not_found("unknown event")),
        }
    }

    fn schema_state(&self) -> serde_json::Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(Self::schema(), sink);
    }
}

fn runtime() -> (LivecellRuntime, Arc<Runner>) {
    let runtime = LivecellRuntime::default();
    let runner = Arc::new(Runner::default());
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime.page("/pick", Picker::default).unwrap();
    (runtime, runner)
}

#[tokio::test]
async fn each_remote_field_queries_on_its_own_trigger_and_renders_the_result() {
    let (runtime, runner) = runtime();
    let mut page = runtime
        .test("/pick", Viewer::authenticated("ann"))
        .await
        .unwrap();
    for (target, value) in [
        ("field:members:search", "N"),
        ("field:region:search", "Ne"),
        ("field:note:mention", "@Nor"),
        ("field:city", "Nep"),
    ] {
        page.set(target, value);
        page.sync().await.unwrap();
    }
    let searched: Vec<_> = runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, _)| name == "t.countries")
        .map(|(_, input)| (input["search"].clone(), input["page"].clone()))
        .collect();
    assert_eq!(
        searched,
        [
            (json!("N"), json!(1)),
            (json!("Ne"), json!(1)),
            (json!("Nor"), json!(1)),
            (json!("Nep"), json!(1)),
        ]
    );
    let html = page.html();
    for label in ["Norway", "New Zealand", "Nepal"] {
        assert!(html.contains(label), "{label}: {html}");
    }
}
