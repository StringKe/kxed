//! 字段自声明异步联动与精准局部 `local_choices` 保留：
//! - Repeater 行内通过 `after_state_updated_async` 与 `set_sibling*` / `set_sibling_hint` 回填同行字段，复制行无需手写路径匹配；
//! - 给某字段增加异步联动时，无关的本地选择字段在新建页与编辑页继续保留浏览器本地处理能力。

use super::derived::field_errors;
use crate::fly::resource::{
    ACTION_SAVE, CreatePage, EditPage, FormScope, ListPage, ResourceAccess, ResourceContract,
    ResourceError, ResourceRoutes,
};
use crate::sdui::{
    ClosureCtx, Effect, FieldMutations, FieldUpdateInput, LivecellRuntime, MemoryRecords,
    Placeholder, RecordPage, RecordSource, Repeater, Schema, Select, SelectOption, ServerMessage,
    TableQuery, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const UNSAVED: &str = "data-kxed-unsaved";

#[derive(Clone, Default)]
struct Bindings {
    lookups: Arc<Mutex<Vec<String>>>,
    created: Arc<Mutex<Vec<Value>>>,
}

impl Bindings {
    fn lookups(&self) -> Vec<String> {
        self.lookups.lock().unwrap().clone()
    }
}

/// 推广员填邀请链接时认出站点；`boom` 模拟查询失败。
fn lookup(input: &str) -> Result<(Option<&'static str>, String), ResourceError> {
    if input == "boom" {
        return Err(ResourceError::failed("member lookup is down"));
    }
    if let Some(code) = input.strip_prefix("https://b.example/invite/") {
        return Ok((Some("site_b"), format!("member {code} on site_b")));
    }
    Ok((None, format!("member {input}")))
}

fn bindings_schema(lookups: Option<Arc<Mutex<Vec<String>>>>) -> Schema {
    let mut promoter = TextInput::make("promoter").live();
    if let Some(lookups) = lookups {
        promoter = promoter.after_state_updated_async(move |input: FieldUpdateInput| {
            let lookups = lookups.clone();
            async move {
                let text = input.as_str().unwrap_or_default().to_owned();
                lookups.lock().unwrap().push(text.clone());
                let (site, card) = lookup(&text)?;
                let mut mutations = FieldMutations::new().set_sibling_hint("$card", card);
                if let Some(site) = site {
                    mutations = mutations.set_sibling("target_ref", site);
                }
                Ok::<_, ResourceError>(mutations)
            }
        });
    }
    Schema::new()
        .component(TextInput::make("title"))
        .component(Select::make("currency").options([
            SelectOption::new("USD", "USD"),
            SelectOption::new("EUR", "EUR"),
        ]))
        .component(
            Repeater::make("rows").cloneable().schema(
                Schema::new()
                    .component(Select::make("target_ref").options([
                        SelectOption::new("site_a", "A"),
                        SelectOption::new("site_b", "B"),
                    ]))
                    .component(promoter)
                    .component(Placeholder::make("card").content(|ctx: &ClosureCtx<'_>| {
                        ctx.get("$card")
                            .and_then(Value::as_str)
                            .map(|card| format!("card:{card}"))
                            .unwrap_or_default()
                    })),
            ),
        )
}

impl ResourceContract for Bindings {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Binding".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/bindings")
    }

    fn form() -> Schema {
        bindings_schema(None)
    }

    fn form_for(&self, _scope: FormScope) -> Schema {
        bindings_schema(Some(self.lookups.clone()))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn blank_form(&self) -> Value {
        json!({
            "currency": "USD",
            "rows": [
                {"id": "r1", "target_ref": "", "promoter": ""},
                {"id": "r2", "target_ref": "site_a", "promoter": ""}
            ]
        })
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(MemoryRecords::new(vec![record()]).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(record())
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.created.lock().unwrap().push(data.clone());
        Ok(2)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

fn record() -> Value {
    json!({
        "id": 1,
        "title": "T",
        "currency": "USD",
        "rows": [{"id": "r1", "target_ref": "site_a", "promoter": "alice"}],
    })
}

fn runtime(bindings: &Bindings) -> LivecellRuntime {
    let routes = Bindings::routes();
    let runtime = LivecellRuntime::default();
    let list = bindings.clone();
    runtime
        .page(routes.index_pattern(), move || ListPage::make(list.clone()))
        .expect("list route");
    let create = bindings.clone();
    runtime
        .page(routes.create_pattern(), move || {
            CreatePage::make(create.clone())
        })
        .expect("create route");
    let edit = bindings.clone();
    runtime
        .page(routes.edit_pattern(), move || EditPage::make(edit.clone()))
        .expect("edit route");
    runtime
}

fn rendered(reply: &ServerMessage) -> String {
    let mut out = String::new();
    for effect in &reply.effects {
        match effect {
            Effect::Morph { html, .. } => out.push_str(html),
            Effect::Patch { frame, .. } => {
                for op in &frame.ops {
                    match op {
                        kxed_view::PatchOp::RegionPatch { html, .. }
                        | kxed_view::PatchOp::RegionInsert { html, .. } => out.push_str(html),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn extract_local_choices(html: &str) -> Vec<String> {
    html.split_once("data-livecell-key=\"lc-local\">")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .and_then(|(json, _)| serde_json::from_str::<Vec<String>>(json).ok())
        .unwrap_or_default()
}

#[tokio::test]
async fn an_invite_link_fills_the_row_site_and_shows_a_card_without_submitting_it() {
    let bindings = Bindings::default();
    let runtime = runtime(&bindings);
    let mut page = runtime
        .test("/bindings/create", Viewer::anonymous())
        .await
        .unwrap();
    let reply = page
        .set("field:rows.@r1.promoter", "https://b.example/invite/ABC")
        .sync()
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    let html = rendered(reply);
    assert!(html.contains("card:member ABC on site_b"), "{html}");
    assert_eq!(bindings.lookups(), ["https://b.example/invite/ABC"]);

    let saved = page.submit(ACTION_SAVE).await.unwrap();
    assert_eq!(saved.error, None);
    let created = bindings.created.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    let row0 = &created[0]["rows"][0];
    let row1 = &created[0]["rows"][1];
    assert_eq!(row0["target_ref"], "site_b");
    assert_eq!(row0["promoter"], "https://b.example/invite/ABC");
    assert!(row0.get("$card").is_none(), "{row0}");
    // 第二行未受第一行联动串扰。
    assert_eq!(row1["target_ref"], "site_a");
}

#[tokio::test]
async fn the_edit_page_runs_the_hook_and_display_state_alone_is_not_unsaved() {
    let bindings = Bindings::default();
    let runtime = runtime(&bindings);
    let mut page = runtime
        .test("/bindings/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    page.set("field:rows.@r1.promoter", "bob")
        .sync()
        .await
        .unwrap();
    let changed = rendered(page.response().unwrap());
    assert!(changed.contains("card:member bob"), "{changed}");
    assert!(changed.contains(UNSAVED), "{changed}");
    page.set("field:rows.@r1.promoter", "alice")
        .sync()
        .await
        .unwrap();
    let html = rendered(page.response().unwrap());
    assert!(html.contains("card:member alice"), "{html}");
    assert!(!html.contains(UNSAVED), "{html}");
    assert_eq!(bindings.lookups(), ["bob", "alice"]);
}

#[tokio::test]
async fn a_failing_hook_marks_only_its_field_and_the_next_input_still_works() {
    let bindings = Bindings::default();
    let runtime = runtime(&bindings);
    let mut page = runtime
        .test("/bindings/create", Viewer::anonymous())
        .await
        .unwrap();
    let failed = page
        .set("field:rows.@r1.promoter", "boom")
        .sync()
        .await
        .unwrap();
    assert_eq!(failed.error, None);
    assert_eq!(field_errors(failed), ["rows.0.promoter"]);

    let next = page
        .set("field:rows.@r1.promoter", "carol")
        .sync()
        .await
        .unwrap();
    assert_eq!(next.error, None);
    assert!(field_errors(next).is_empty());
    assert!(rendered(next).contains("card:member carol"));
}

#[tokio::test]
async fn successive_inputs_leave_the_last_lookup_on_screen() {
    let bindings = Bindings::default();
    let runtime = runtime(&bindings);
    let mut page = runtime
        .test("/bindings/create", Viewer::anonymous())
        .await
        .unwrap();
    let reply = page
        .set("field:rows.@r1.promoter", "https://b.example/invite/OLD")
        .set("field:rows.@r1.promoter", "dave")
        .sync()
        .await
        .unwrap();
    let html = rendered(reply);
    assert!(html.contains("card:member dave"), "{html}");
    assert!(!html.contains("card:member OLD"), "{html}");
    assert_eq!(bindings.lookups(), ["https://b.example/invite/OLD", "dave"]);
}

#[tokio::test]
async fn an_unchanged_value_or_a_client_written_display_path_does_not_call_the_hook() {
    let bindings = Bindings::default();
    let runtime = runtime(&bindings);
    let mut page = runtime
        .test("/bindings/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    page.set("field:rows.@r1.promoter", "alice")
        .set("field:rows.@r1.$card", "forged")
        .sync()
        .await
        .unwrap();
    assert!(bindings.lookups().is_empty());
}

#[tokio::test]
async fn async_hook_on_one_field_keeps_unrelated_currency_in_local_choices_on_create_and_edit() {
    let bindings = Bindings::default();
    let runtime = runtime(&bindings);
    for path in ["/bindings/create", "/bindings/1/edit"] {
        let page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        let local = extract_local_choices(page.html());
        assert!(
            local.iter().any(|item| item == "currency"),
            "{path} expected `currency` in lc-local, got {local:?}"
        );
    }
}
