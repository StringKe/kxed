//! 远程下拉的第一页：编辑页打开时带着已选值取数，已选项不在第一页也显示名称，搜索与翻页接在这一页后面。

use crate::fly::resource::{
    EditPage, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::fields::select::async_options::{ASYNC_OPTIONS_KEY, load_stateful_schema_options};
use crate::sdui::{
    ComponentFuture, Language, LiveError, LiveResult, LivecellRuntime, ProcedureInfo,
    ProcedureKind, ProcedureRunner, RemoteOptionsPage, RemoteOptionsQuery, Repeater, Schema,
    SchemaComponentExt, Select, SelectOption, Viewer,
};
use serde_json::{Value, json};
use std::any::Any;
use std::sync::{Arc, Mutex};

const PEOPLE: [Person; 5] = [
    ("u1", "Ada"),
    ("u2", "Bob"),
    ("u3", "Cleo"),
    ("u4", "Dan"),
    ("u5", "Eve"),
];

type Calls = Arc<Mutex<Vec<(String, String, u64, Vec<String>)>>>;

type Person = (&'static str, &'static str);

/// 每页 2 条；没有搜索词的第一页附带已选值。
fn people(search: &str, page: u64, selected: &[String]) -> (Vec<Person>, bool) {
    let found: Vec<_> = PEOPLE
        .into_iter()
        .filter(|(_, name)| name.contains(search))
        .collect();
    let start = (page as usize - 1) * 2;
    let mut rows: Vec<_> = found.iter().skip(start).take(2).copied().collect();
    if search.is_empty() && page == 1 {
        let missing = PEOPLE
            .into_iter()
            .filter(|row| selected.iter().any(|value| value == row.0) && !rows.contains(row))
            .collect::<Vec<_>>();
        rows.extend(missing);
    }
    (rows, found.len() > start + 2)
}

fn remote(name: &'static str, calls: &Calls) -> Select {
    let calls = calls.clone();
    Select::make(name).remote_options(move |query: RemoteOptionsQuery| {
        calls.lock().unwrap().push((
            query.field.clone(),
            query.search.clone(),
            query.page,
            query.selected.clone(),
        ));
        let (rows, more) = people(&query.search, query.page, &query.selected);
        async move {
            let options = rows
                .into_iter()
                .map(|(id, name)| SelectOption::new(id, name));
            Ok::<_, ResourceError>(RemoteOptionsPage::new(options, more))
        }
    })
}

#[derive(Clone, Default)]
struct Tickets(Calls);

impl ResourceContract for Tickets {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Ticket".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/tickets")
    }

    fn form() -> Schema {
        Tickets::default().form_for(crate::fly::resource::FormScope::Edit)
    }

    fn form_for(&self, _: crate::fly::resource::FormScope) -> Schema {
        Schema::new()
            .component(remote("owner", &self.0).options([
                SelectOption::new("system", "System"),
                SelectOption::new("u1", "Ada (static)"),
            ]))
            .component(remote("watchers", &self.0).multiple())
            .component(Select::make("reviewer").remote("t.people"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": 1, "owner": "u5", "watchers": ["u4", "gone"], "reviewer": "u3"}))
    }
}

struct People;

impl ProcedureRunner for People {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            let selected: Vec<String> = serde_json::from_value(input["values"].clone())
                .map_err(|error| LiveError::internal(error.to_string()))?;
            let (rows, more) = people(
                input["search"].as_str().unwrap(),
                input["page"].as_u64().unwrap(),
                &selected,
            );
            let data: Vec<_> = rows
                .into_iter()
                .map(|(value, label)| json!({"value": value, "label": label}))
                .collect();
            Ok(json!({"data": data, "meta": {"has_more": more}}))
        })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move { Ok(vec![true; keys.len().max(1)]) })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }

    fn describe(&self, _: &str) -> Option<ProcedureInfo> {
        Some(ProcedureInfo::new(ProcedureKind::Query, false, false))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn runtime(resource: &Tickets) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(People)));
    let resource = resource.clone();
    runtime
        .page(Tickets::routes().edit_pattern(), move || {
            EditPage::make(resource.clone())
        })
        .unwrap();
    runtime
}

fn options(html: &str, field: &str) -> Vec<String> {
    html.split(&format!("data-livecell-key=\"option:{field}:"))
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect()
}

fn tags(html: &str) -> Vec<(String, String)> {
    crate::fly::strip_kx_anchors(html)
        .split("data-kxed-select-tag-value=\"")
        .skip(1)
        .map(|rest| {
            let (value, rest) = rest.split_once('"').unwrap();
            let label = rest.split_once("<span>").unwrap().1;
            let label = label.split_once("</span>").unwrap().0;
            (value.to_owned(), label.to_owned())
        })
        .collect()
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
        .collect()
}

#[tokio::test]
async fn edit_page_opens_with_a_first_page_and_names_for_every_selected_value() {
    let resource = Tickets::default();
    let runtime = runtime(&resource);
    let page = runtime
        .test("/tickets/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html();

    // 静态选项在前，同值只出现一次，不在第一页的已选值也有名称。
    assert_eq!(options(html, "owner"), ["system", "u1", "u2", "u5"]);
    assert!(!html.contains("Ada (static)"), "{html}");
    assert!(html.contains("placeholder=\"Eve\""), "{html}");
    // 按过程名取数的写法相同。
    assert_eq!(options(html, "reviewer"), ["u1", "u2", "u3"]);
    assert!(html.contains("placeholder=\"Cleo\""), "{html}");
    // 取数函数也不认识的值用原值显示，不会变成没选。
    assert_eq!(tags(html), owned(&[("u4", "Dan"), ("gone", "gone")]));

    let calls = resource.0.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            ("owner".to_owned(), String::new(), 1, vec!["u5".to_owned()]),
            (
                "watchers".to_owned(),
                String::new(),
                1,
                vec!["u4".to_owned(), "gone".to_owned()]
            ),
        ]
    );
}

#[tokio::test]
async fn searching_keeps_the_names_of_selected_values_and_restarts_paging() {
    let resource = Tickets::default();
    let runtime = runtime(&resource);
    let mut page = runtime
        .test("/tickets/1/edit", Viewer::anonymous())
        .await
        .unwrap();

    // 「加载更多」接在打开时的第一页后面。
    page.call("$field.loadMore", [json!("owner"), json!("")])
        .await
        .unwrap();
    assert_eq!(
        options(page.html(), "owner"),
        ["system", "u1", "u2", "u5", "u3", "u4"]
    );

    // 换词后只剩命中的，已选项的名称还在。
    page.set("field:owner:search", "e").sync().await.unwrap();
    page.set("field:watchers:search", "Bob")
        .sync()
        .await
        .unwrap();
    assert_eq!(options(page.html(), "owner"), ["system", "u1", "u3", "u5"]);
    assert_eq!(options(page.html(), "watchers"), ["u2"]);
    assert_eq!(tags(page.html()), owned(&[("u4", "Dan"), ("gone", "gone")]));

    // 搜到并选中的值，换到没有它的结果后仍显示名称。
    page.set("field:owner", "u3").sync().await.unwrap();
    page.set("field:owner:search", "").sync().await.unwrap();
    page.set("field:owner:search", "Bob").sync().await.unwrap();
    page.assert_see("placeholder=\"Cleo\"");

    page.set("field:owner:search", "").sync().await.unwrap();
    page.call("$field.loadMore", [json!("owner"), json!("")])
        .await
        .unwrap();
    let calls = resource.0.lock().unwrap().clone();
    let (_, search, last_page, _) = calls.last().unwrap();
    assert_eq!(
        (search.as_str(), *last_page),
        ("", 2),
        "换过词后从第 2 页接"
    );
}

#[tokio::test]
async fn blank_values_are_not_selected_and_a_failing_first_page_is_skipped() {
    let calls = Calls::default();
    let broken = Select::make("broken").remote_options(|_: RemoteOptionsQuery| async {
        Err::<RemoteOptionsPage, _>(LiveError::unavailable("down"))
    });
    let schema = Schema::new()
        .component(remote("owner", &calls))
        .component(broken);
    let loaded = load_stateful_schema_options(
        &schema,
        &Viewer::anonymous(),
        &Language::default(),
        &json!({"owner": "", "broken": "u1"}),
        None,
    )
    .await
    .unwrap();

    assert_eq!(calls.lock().unwrap()[0].3, Vec::<String>::new());
    assert!(loaded.contains_key("owner:options"));
    assert!(!loaded.contains_key("broken:options"));
}

#[tokio::test]
async fn repeater_rows_share_one_first_page_unless_they_depend_on_row_values() {
    let calls = Calls::default();
    let item = Schema::new()
        .component(remote("owner", &calls))
        .component(remote("backup", &calls).depends_on("owner"));
    let schema = Schema::new().component(Repeater::make("rows").schema(item));
    let state = json!({"rows": [
        {"id": "a", "owner": "u4", "backup": "u1"},
        {"id": "b", "owner": "u5", "backup": "u3"},
    ]});

    let loaded = load_stateful_schema_options(
        &schema,
        &Viewer::anonymous(),
        &Language::default(),
        &state,
        None,
    )
    .await
    .unwrap();

    let mut calls = calls.lock().unwrap().clone();
    calls.sort();
    let fetched: Vec<_> = calls
        .into_iter()
        .map(|(field, _, _, selected)| (field, selected.join(",")))
        .collect();
    assert_eq!(
        fetched,
        owned(&[
            ("rows.*.owner", "u4,u5"),
            ("rows.0.backup", "u1"),
            ("rows.1.backup", "u3"),
        ])
    );

    let mut state = state;
    state[ASYNC_OPTIONS_KEY] = Value::Object(loaded);
    let (errors, viewer) = (std::collections::BTreeMap::new(), Viewer::anonymous());
    let ctx = crate::sdui::schema::ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let html = schema.render_schema_to_string(&ctx);
    for name in ["Dan", "Eve", "Ada", "Cleo"] {
        assert!(
            html.contains(&format!("placeholder=\"{name}\"")),
            "{name}: {html}"
        );
    }
}
