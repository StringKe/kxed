use kxed_livecell::sdui::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// 三种集合字段都只有声明值，field store 里还没有它们的数组。
struct DefaultsPage;

impl LiveComponent for DefaultsPage {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        let email = || Schema::new().component(TextInput::make("email"));
        ctx.render(
            Schema::new()
                .component(TagsInput::make("labels").tags(["a", "b"]))
                .component(
                    KeyValue::make("headers")
                        .entries([KeyValueEntry::new("accept", "application/json")]),
                )
                .component(Repeater::make("members").items([
                    RepeaterItem::make("alice").schema(email()),
                    RepeaterItem::make("bob").schema(email()),
                ])),
        )
    }
}

/// 最近一条命令须成功，再取当前整页。
fn page_html<'a>(page: &'a LiveTest<'_>) -> &'a str {
    assert_eq!(page.response().expect("a command was sent").error, None);
    page.html()
}

#[tokio::test]
async fn field_calls_act_on_the_declared_items_the_page_showed() {
    let runtime = LivecellRuntime::default();
    runtime.page("/defaults", || DefaultsPage).unwrap();
    let mut page = runtime
        .test("/defaults", Viewer::anonymous())
        .await
        .unwrap();
    let first = page.html();
    assert_eq!(
        first.matches("data-livecell-key=\"tag:labels:").count(),
        2,
        "{first}"
    );

    page.call(FIELD_REMOVE, [json!("labels"), json!(0)])
        .await
        .unwrap();
    let html = page_html(&page);
    assert_eq!(
        html.matches("data-livecell-key=\"tag:labels:").count(),
        1,
        "{html}"
    );
    assert!(html.contains("value=\"b\""), "{html}");

    page.call(FIELD_ADD, [json!("headers")]).await.unwrap();
    let html = page_html(&page);
    assert_eq!(
        html.matches("data-livecell-key=\"key-value:headers:")
            .count(),
        2,
        "{html}"
    );
    assert!(html.contains("value=\"application/json\""), "{html}");

    page.call(FIELD_REMOVE, [json!("headers"), json!(0)])
        .await
        .unwrap();
    let html = page_html(&page);
    assert_eq!(
        html.matches("data-livecell-key=\"key-value:headers:")
            .count(),
        1,
        "{html}"
    );
    assert!(!html.contains("value=\"application/json\""), "{html}");

    page.call(FIELD_REMOVE, [json!("members"), json!(0)])
        .await
        .unwrap();
    let html = page_html(&page);
    assert!(!html.contains("repeater:members:alice"), "{html}");
    assert!(
        html.contains("data-livecell-key=\"repeater:members:bob\""),
        "{html}"
    );
    assert!(html.contains("name=\"members.0.email\""), "{html}");
}

#[tokio::test]
async fn declared_key_value_and_repeater_remove_first_still_morph() {
    let runtime = LivecellRuntime::default();
    runtime.page("/defaults-rm", || DefaultsPage).unwrap();
    let mut page = runtime
        .test("/defaults-rm", Viewer::anonymous())
        .await
        .unwrap();

    page.call(FIELD_REMOVE, [json!("headers"), json!(0)])
        .await
        .unwrap();
    let html = page_html(&page);
    assert_eq!(
        html.matches("data-livecell-key=\"key-value:headers:")
            .count(),
        0,
        "{html}"
    );

    page.call(FIELD_REMOVE, [json!("members"), json!(1)])
        .await
        .unwrap();
    let html = page_html(&page);
    assert!(
        html.contains("data-livecell-key=\"repeater:members:alice\""),
        "{html}"
    );
    assert!(!html.contains("repeater:members:bob"), "{html}");
}

/// 只有声明值的 KeyValue 表单：保存时记下 `FormState` 的提交面。
struct HeadersForm {
    form: FormState,
    saved: Arc<Mutex<Option<Value>>>,
}

impl LiveComponent for HeadersForm {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if !self.form.apply(&event, ctx.fields()) && event.target == "save" {
            *self.saved.lock().unwrap() = Some(self.form.current(ctx.fields()));
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        ctx.render(Schema::new().component(KeyValue::make("headers").entries([
            KeyValueEntry::new("accept", "application/json"),
            KeyValueEntry::new("x-trace", "on"),
        ])))
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

fn headers_runtime() -> (LivecellRuntime, Arc<Mutex<Option<Value>>>) {
    let saved = Arc::new(Mutex::new(None));
    let runtime = LivecellRuntime::default();
    let recorder = saved.clone();
    runtime
        .page("/headers", move || HeadersForm {
            form: FormState::new(),
            saved: recorder.clone(),
        })
        .unwrap();
    (runtime, saved)
}

#[tokio::test]
async fn saving_untouched_declared_entries_submits_what_the_page_shows() {
    let (runtime, saved) = headers_runtime();
    let mut page = runtime.test("/headers", Viewer::anonymous()).await.unwrap();
    let response = page.submit("save").await.unwrap();
    assert_eq!(response.error, None);
    assert_eq!(
        saved.lock().unwrap().clone().expect("save ran"),
        json!({"headers": [
            {"key": "accept", "value": "application/json"},
            {"key": "x-trace", "value": "on"},
        ]})
    );
}

#[tokio::test]
async fn a_save_batched_with_an_indexed_edit_submits_every_declared_entry() {
    let (runtime, saved) = headers_runtime();
    let mut page = runtime.test("/headers", Viewer::anonymous()).await.unwrap();
    // 浏览器在点击时把未发出的防抖输入和保存放进同一条消息，中间没有重新渲染。
    let response = page
        .set("field:headers.0.value", "text/html")
        .submit("save")
        .await
        .unwrap();
    assert_eq!(response.error, None);
    let submitted = saved.lock().unwrap().clone().expect("save ran");
    assert_eq!(
        submitted,
        json!({"headers": [
            {"key": "accept", "value": "text/html"},
            {"key": "x-trace", "value": "on"},
        ]})
    );
}
