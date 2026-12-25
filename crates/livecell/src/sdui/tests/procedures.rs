use crate::sdui::{
    ComponentEvent, ComponentFuture, Effect, EventCtx, FormState, LiveComponent, LiveError,
    LiveResult, LivecellRuntime, MountCtx, ProcedureInfo, ProcedureKind, ProcedureRecordsExt,
    ProcedureRunner, RenderCtx, Schema, SchemaRender, Select, SortDirection, Table, TableDensity,
    TableQuery, TableSort, TableState, TextColumn, TextInput, Viewer, list_input, record_failure,
    record_page,
};
use serde_json::{Value, json};
use std::any::Any;
use std::sync::{Arc, Mutex};

/// `t.save` 与 `t.check` 对空标题和非法优先级都给字段错误；`t.countries` 每页 2 条，共 3 条；`t.list` 返回两行。
#[derive(Default)]
pub(super) struct Runner {
    pub(super) calls: Mutex<Vec<(String, Value)>>,
}

impl ProcedureRunner for Runner {
    fn call<'a>(
        &'a self,
        _viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            self.calls
                .lock()
                .unwrap()
                .push((name.to_owned(), input.clone()));
            match name {
                "t.save" if input["title"] == json!("") => Err(invalid()),
                "t.countries" => {
                    let all = [("no", "Norway"), ("nz", "New Zealand"), ("np", "Nepal")];
                    let page = input["page"].as_u64().unwrap() as usize;
                    let rows: Vec<_> = all
                        .iter()
                        .filter(|(_, label)| label.contains(input["search"].as_str().unwrap()))
                        .collect();
                    let data: Vec<_> = rows
                        .iter()
                        .skip((page - 1) * 2)
                        .take(2)
                        .map(|(value, label)| json!({"value": value, "label": label}))
                        .collect();
                    Ok(
                        json!({"data": data, "meta": {"limit": 2, "next_cursor": null, "has_more": rows.len() > page * 2}}),
                    )
                }
                "t.list" => Ok(
                    json!({"data": [{"id": 1, "title": "One"}, {"id": 2, "title": "Two"}], "meta": {"page": 1, "per_page": 25, "total": 2, "last_page": 1}}),
                ),
                "t.denied" => Err(LiveError::forbidden("no")),
                _ => Ok(json!({"id": 9})),
            }
        })
    }

    fn admit_many<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move { Ok(vec![true; keys.len().max(1)]) })
    }

    fn validate<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async move {
            match input["title"] == json!("") {
                true => Err(invalid()),
                false => Ok(()),
            }
        })
    }

    /// 页面注册时核对字面量名字：读的两个是 query，其余是 mutation。
    fn describe(&self, name: &str) -> Option<ProcedureInfo> {
        let kind = match name {
            "t.list" | "t.countries" => ProcedureKind::Query,
            _ => ProcedureKind::Mutation,
        };
        Some(ProcedureInfo::new(kind, false, false))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn invalid() -> LiveError {
    let fields = [
        ("title".to_owned(), vec!["Title is required".to_owned()]),
        ("priority".to_owned(), vec!["Pick 1 to 5".to_owned()]),
    ]
    .into();
    LiveError::invalid("Check the highlighted fields.").with_fields(fields)
}

struct Editor {
    form: FormState,
    table: Option<TableState>,
}

impl Editor {
    fn schema(&self) -> Schema {
        Schema::bind("t.save")
            .component(TextInput::make("title"))
            .component(TextInput::make("priority"))
            .component(Select::make("country").remote("t.countries"))
    }
}

impl LiveComponent for Editor {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let mut table = TableState::new("notes", ctx.records("t.list")?);
        table.load().await;
        self.table = Some(table);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let schema = self.schema();
        if self.form.options(&schema, &event, ctx).await? {
            return Ok(());
        }
        if self.form.apply(&event, ctx.fields()) {
            return self.form.validate(&schema, ctx).await;
        }
        if let Some(saved) = self.form.call(&schema, ctx).await? {
            ctx.notify("success", saved["id"].to_string());
        }
        Ok(())
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        (
            ctx.render(self.schema()),
            self.table
                .as_ref()
                .map(|table| ctx.render(Table::make(table).column(TextColumn::make("title")))),
        )
    }
}

fn runtime() -> (LivecellRuntime, Arc<Runner>) {
    let runtime = LivecellRuntime::default();
    let runner = Arc::new(Runner::default());
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime
        .page("/edit", move || Editor {
            form: FormState::new(),
            table: None,
        })
        .unwrap();
    (runtime, runner)
}

fn errors(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Validation { errors } => Some(
                errors
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, _)| key.clone())
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn a_bound_form_submits_through_its_procedure_and_lands_every_field_error() {
    let (runtime, runner) = runtime();
    let mut page = runtime
        .test("/edit", Viewer::authenticated("ann"))
        .await
        .unwrap();
    page.set("field:title", "");
    page.call("save", []).await.unwrap();
    assert_eq!(errors(page.effects()), ["priority", "title"]);
    page.set("field:title", "Lamp").set("field:priority", "3");
    page.call("save", []).await.unwrap();
    let calls = runner.calls.lock().unwrap();
    let (name, input) = calls
        .iter()
        .rev()
        .find(|(name, _)| name == "t.save")
        .unwrap();
    assert_eq!(
        (name.as_str(), &input["title"], &input["priority"]),
        ("t.save", &json!("Lamp"), &json!("3"))
    );
}

#[tokio::test]
async fn live_validation_only_reports_the_fields_the_user_touched() {
    let (runtime, _) = runtime();
    let mut page = runtime
        .test("/edit", Viewer::authenticated("ann"))
        .await
        .unwrap();
    page.set("field:title", "");
    page.sync().await.unwrap();
    assert_eq!(errors(page.effects()), ["title"]);
}

#[tokio::test]
async fn remote_options_search_replaces_and_load_more_appends() {
    let (runtime, runner) = runtime();
    let mut page = runtime
        .test("/edit", Viewer::authenticated("ann"))
        .await
        .unwrap();
    page.set("field:country:search", "N");
    page.sync().await.unwrap();
    page.call("$field.loadMore", [json!("country"), json!("N")])
        .await
        .unwrap();
    let pages: Vec<_> = runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, _)| name == "t.countries")
        .map(|(_, input)| (input["search"].clone(), input["page"].clone()))
        .collect();
    assert_eq!(pages, [(json!("N"), json!(1)), (json!("N"), json!(2))]);
    let html = runtime
        .test("/edit", Viewer::authenticated("ann"))
        .await
        .unwrap()
        .html()
        .to_owned();
    assert!(
        html.contains("One") && html.contains("Two"),
        "ctx.records loads the list procedure: {html}"
    );
}

#[test]
fn every_table_query_field_maps_to_the_list_input_or_is_left_out_on_purpose() {
    let query = TableQuery::new()
        .with_tree("parent_id")
        .with_search("lamp")
        .with_column_search("sku", "L-1")
        .with_sort(TableSort::new("created_at", SortDirection::Descending))
        .with_group(crate::sdui::TableGroup::ascending("status"))
        .with_filter("status", json!(["open"]))
        .with_visible_columns(["title"])
        .with_column_order(["title", "sku"])
        .with_density(TableDensity::Small)
        .with_per_page(50)
        .with_page(3)
        .with_capabilities(crate::sdui::TableCapabilities::new().sortable(["created_at"]));
    let input = Value::Object(list_input(&query));
    let expected = json!({
        "search": "lamp",
        "col_search": {"sku": "L-1"},
        "sort": [{"column": "created_at", "direction": "desc"}],
        "group": "status",
        "filters": {"status": ["open"]},
        "parent": "parent_id",
        "page": 3,
        "per_page": 50,
    });
    assert_eq!(input, expected);
    let cursor = TableQuery::new().cursor_pagination();
    let mut after = cursor.clone();
    after.set_cursor(Some("c-2".into()));
    assert_eq!(Value::Object(list_input(&cursor)), json!({"per_page": 25}));
    assert_eq!(Value::Object(list_input(&after))["after"], json!("c-2"));
}

#[test]
fn collections_and_failures_become_record_pages_and_the_four_load_states() {
    let offset = record_page(json!({"data": [{"id": 4}], "meta": {"page": 1, "per_page": 1, "total": 7, "last_page": 7}}), "id").unwrap();
    assert_eq!((offset.records()[0].key(), offset.total()), ("4", Some(7)));
    let cursor = record_page(
        json!({"data": [], "meta": {"limit": 5, "next_cursor": "n", "has_more": true}}),
        "id",
    )
    .unwrap();
    assert!(cursor.has_more());
    assert!(record_page(json!([1]), "id").is_err());
    assert!(
        record_failure(LiveError::forbidden("x"))
            .unwrap_err()
            .is_forbidden()
    );
    assert!(
        record_failure(LiveError::not_found("x"))
            .unwrap()
            .is_empty()
    );
    assert!(
        !record_failure(LiveError::invalid("x"))
            .unwrap_err()
            .is_retryable()
    );
    assert!(
        record_failure(LiveError::unavailable("x"))
            .unwrap_err()
            .is_retryable()
    );
}

#[test]
fn record_failure_localizes_default_errors_and_honors_app_ftl_overrides() {
    use crate::sdui::i18n::{Language, Locale, catalog_builder};

    let zh = Language::from(Locale::parse("zh-CN").unwrap());
    let en = Language::from(Locale::en());
    let hi = Language::from(Locale::parse("hi").unwrap());

    // Unconfirmed 默认文案在中文/英文/印地语下均按内置目录本地化，message() 保留英文兼容。
    let unconfirmed = record_failure(LiveError::unconfirmed(
        "The operation may have taken effect. Check the result before retrying.",
    ))
    .unwrap_err();
    assert!(unconfirmed.is_retryable());
    assert_eq!(
        unconfirmed.message(),
        "The operation may have taken effect. Check the result before retrying."
    );
    assert_eq!(
        unconfirmed.localized_message(&zh),
        "操作可能已经生效，请先核对结果再决定是否重试"
    );
    assert_eq!(
        unconfirmed.localized_message(&en),
        "The operation may have taken effect. Check the result before retrying."
    );
    assert_eq!(
        unconfirmed.localized_message(&hi),
        "यह कार्रवाई शायद लागू हो गई है। फिर से प्रयास करने से पहले परिणाम जाँचें।"
    );

    // Unavailable（含 Reject::Busy 等附带框架机器码的情况）均本地化且可重试。
    let unavailable =
        record_failure(LiveError::unavailable("db pool exhausted").with_code("busy")).unwrap_err();
    assert!(unavailable.is_retryable());
    assert_eq!(
        unavailable.localized_message(&zh),
        "列表暂时无法加载，请稍后重试"
    );
    assert_eq!(
        unavailable.localized_message(&en),
        "This list is temporarily unavailable. Please try again later."
    );

    // Forbidden 默认文案本地化且标记 forbidden；业务自定义文案不被覆盖。
    let default_forbidden = record_failure(LiveError::forbidden(
        "You do not have permission to do this.",
    ))
    .unwrap_err();
    assert!(default_forbidden.is_forbidden());
    assert!(!default_forbidden.is_retryable());
    assert_eq!(
        default_forbidden.localized_message(&zh),
        "你没有查看此列表的权限"
    );
    assert_eq!(
        default_forbidden.localized_message(&en),
        "You do not have permission to view this list."
    );

    let custom_forbidden = record_failure(LiveError::forbidden("仅财务主管可见")).unwrap_err();
    assert!(custom_forbidden.is_forbidden());
    assert_eq!(custom_forbidden.localized_message(&zh), "仅财务主管可见");
    assert_eq!(custom_forbidden.localized_message(&en), "仅财务主管可见");

    let custom_unconfirmed = record_failure(
        LiveError::unconfirmed("支付结果确认中，请稍候查看").with_code("payment_pending"),
    )
    .unwrap_err();
    assert!(custom_unconfirmed.builtin_message().is_none());
    assert_eq!(
        custom_unconfirmed.localized_message(&zh),
        "支付结果确认中，请稍候查看"
    );

    // 应用通过 .ftl 覆写 sdui-record-error-unconfirmed 后立即在对应 locale 生效。
    let app_catalog = catalog_builder()
        .unwrap()
        .override_sources(&[(
            "zh-CN",
            "sdui-record-error-unconfirmed = 系统处理超时，请刷新后确认状态",
        )])
        .unwrap()
        .build();
    let zh_locale = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh_locale, Some(&app_catalog));
    assert_eq!(
        unconfirmed.localized_message(&page),
        "系统处理超时，请刷新后确认状态"
    );
}
