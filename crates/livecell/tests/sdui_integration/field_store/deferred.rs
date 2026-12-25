//! 非 live 字段不逐键回传，浏览器把它们的当前值与动作调用放进同一批次。这里按渲染出的 `data-livecell-bind` 路径组批，证明 recovery 开与关时提交面都拿到这些值，live 字段照常并存。

use kxed_livecell::sdui::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct OrderForm {
    form: FormState,
    saved: Arc<Mutex<Option<Value>>>,
}

impl LiveComponent for OrderForm {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.apply(&event, ctx.fields()) {
            return Ok(());
        }
        if event.target != "save" {
            return Err(LiveError::not_found(format!("unexpected {}", event.target)));
        }
        *self.saved.lock().unwrap() = Some(self.form.current(ctx.fields()));
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        (
            ctx.render(TextInput::make("reference")),
            ctx.render(TextInput::make("title").live()),
            ctx.render(
                Radio::make("plan")
                    .options([RadioOption::new("a", "A"), RadioOption::new("b", "B")]),
            ),
            ctx.render(CheckboxList::make("roles").options([
                CheckboxOption::new("ops", "Ops"),
                CheckboxOption::new("dev", "Dev"),
            ])),
            ctx.render(TextInput::make("secret").password()),
        )
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

#[tokio::test]
async fn non_live_values_in_the_action_batch_reach_the_submission_with_recovery_on_and_off() {
    for recovery in [false, true] {
        let saved = Arc::new(Mutex::new(None));
        let runtime = LivecellRuntime::default();
        runtime.set_recovery_enabled(recovery);
        let page_saved = saved.clone();
        runtime
            .page("/orders/create", move || OrderForm {
                form: FormState::new(),
                saved: page_saved.clone(),
            })
            .unwrap();
        let mut page = runtime
            .test("/orders/create", Viewer::anonymous())
            .await
            .unwrap();
        let html = page.html().to_owned();
        assert!(
            !html.contains("data-livecell-bind=\"field:title\""),
            "{html}"
        );
        let deferred = [
            ("reference", json!("ORD-7")),
            ("plan", json!("b")),
            ("roles", json!(["dev"])),
            ("secret", json!("hunter2")),
        ];
        for (name, value) in &deferred {
            let path = format!("field:{name}");
            let marker = format!("data-livecell-bind=\"{path}\"");
            assert!(html.contains(&marker), "recovery {recovery}: {html}");
            page.set(path, value);
        }
        page.set("field:title", "Desk");
        let response = page.submit("save").await.unwrap();
        assert_eq!(response.error, None, "recovery {recovery}");
        let saved = saved.lock().unwrap().clone().expect("save ran");
        for (name, value) in deferred {
            assert_eq!(saved[name], value, "recovery {recovery}: {saved}");
        }
        assert_eq!(
            saved["title"],
            json!("Desk"),
            "recovery {recovery}: {saved}"
        );
    }
}
