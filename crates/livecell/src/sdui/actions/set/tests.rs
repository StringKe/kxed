use crate::sdui::{
    modal_field, Action, ActionOutcome, ActionSet, ComponentEvent, ComponentFuture, Effect,
    EventCtx, LiveComponent, LiveError, LiveResult, LivecellRuntime, MountCtx, Popconfirm,
    ProcedureInfo, ProcedureKind, ProcedureRunner, ProcedureUsage, Record, RecordPage, RenderCtx,
    RenderSink, Schema, SchemaRender, Table, TableState, TextColumn, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::any::Any;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// 前 3 行可以关闭，第 4 行不行；`t.rename` 的 title 为空时按 procedure 校验失败返回字段错误。
#[derive(Default)]
struct Runner {
    calls: Mutex<Vec<(String, Value)>>,
    admits: Mutex<usize>,
    revoked: AtomicBool,
}

impl ProcedureRunner for Runner {
    fn call<'a>(
        &'a self,
        _viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            if name == "t.rename" && input["title"] == json!("") {
                let fields = [("title".to_owned(), vec!["Title is required".to_owned()])].into();
                return Err(LiveError::invalid("Check the highlighted fields.").with_fields(fields));
            }
            self.calls.lock().unwrap().push((name.to_owned(), input));
            Ok(Value::Null)
        })
    }

    fn admit_many<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        *self.admits.lock().unwrap() += 1;
        let revoked = self.revoked.load(Ordering::SeqCst);
        Box::pin(async move {
            if revoked {
                return Ok(vec![false; keys.len().max(1)]);
            }
            match keys.is_empty() {
                true => Ok(vec![true]),
                false => Ok(keys
                    .iter()
                    .map(|key| key.as_u64().is_some_and(|id| id <= 3))
                    .collect()),
            }
        })
    }

    fn validate<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _name: &'a str,
        _input: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }

    /// 页面注册时核对字面量名字：这里的动作都是 mutation。
    fn describe(&self, _name: &str) -> Option<ProcedureInfo> {
        Some(ProcedureInfo::new(ProcedureKind::Mutation, false, false))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct Board {
    table: TableState,
    actions: ActionSet,
}

impl Board {
    fn new() -> Self {
        let records = (1..=4).map(|id: u64| {
            Record::keyed(
                json!({"id": id, "title": format!("Ticket {id}")}),
                "id",
                id as usize,
            )
        });
        let rename = Action::make("rename")
            .label("Rename")
            .modal_schema(Schema::new().component(TextInput::make("title")))
            .run("t.rename");
        Self {
            table: TableState::preloaded("tickets", RecordPage::new(records)),
            actions: ActionSet::new()
                .row(Action::make("close").label("Close").run("t.close"))
                .row(rename),
        }
    }
}

impl LiveComponent for Board {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.actions.collect(&self.table, ctx.procedures()?).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.actions.handle(&event, ctx, &self.table).await? {
            ActionOutcome::Ignored => Err(LiveError::not_found("unknown event")),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(
            Table::make(&self.table)
                .column(TextColumn::make("title"))
                .row_actions(self.actions.row_actions()),
            sink,
        );
    }
}

fn runtime() -> (LivecellRuntime, Arc<Runner>) {
    let runtime = LivecellRuntime::default();
    let runner = Arc::new(Runner::default());
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime.page("/board", Board::new).unwrap();
    (runtime, runner)
}

#[tokio::test]
async fn only_admitted_rows_render_their_actions_after_one_projection_per_action() {
    let (runtime, runner) = runtime();
    let page = runtime
        .test("/board", Viewer::authenticated("ann"))
        .await
        .unwrap();
    let html = page.html();
    assert_eq!(
        html.matches("data-livecell-click=\"close\"").count(),
        3,
        "{html}"
    );
    assert!(html.contains("Ticket 4"));
    assert_eq!(*runner.admits.lock().unwrap(), 2);
}

#[tokio::test]
async fn forged_hidden_and_unknown_rows_are_refused_without_calling() {
    let (runtime, runner) = runtime();
    let mut page = runtime
        .test("/board", Viewer::authenticated("ann"))
        .await
        .unwrap();
    for key in [json!("4"), json!("99")] {
        let response = page.call("close", [key]).await.unwrap();
        let error = response
            .error
            .as_ref()
            .expect("a row outside the admitted snapshot is refused");
        assert_eq!(error.code, "component_forbidden");
    }
    assert!(runner.calls.lock().unwrap().is_empty());
    page.call("close", [json!("2")]).await.unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [("t.close".to_owned(), json!({"id": 2}))]
    );
}

#[tokio::test]
async fn admission_is_decided_again_when_the_event_arrives() {
    let (runtime, runner) = runtime();
    let mut page = runtime
        .test("/board", Viewer::authenticated("ann"))
        .await
        .unwrap();
    assert!(page.html().contains("data-livecell-click=\"close\""));
    runner.revoked.store(true, Ordering::SeqCst);
    let response = page.call("close", [json!("2")]).await.unwrap();
    let error = response
        .error
        .as_ref()
        .expect("a permission revoked after render is refused");
    assert_eq!(error.code, "component_forbidden");
    assert!(runner.calls.lock().unwrap().is_empty());
    runner.revoked.store(false, Ordering::SeqCst);
    page.call("close", [json!("2")]).await.unwrap();
    assert_eq!(runner.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_modal_keeps_its_field_errors_and_merges_the_row_key_last() {
    let (runtime, runner) = runtime();
    let mut page = runtime
        .test("/board", Viewer::authenticated("ann"))
        .await
        .unwrap();
    let title = format!("field:{}", modal_field("rename:1", "title"));
    page.set(title.clone(), "");
    let response = page.call("rename", [json!("1")]).await.unwrap();
    let error_path = modal_field("rename:1", "title");
    assert!(
        response.effects.iter().any(|effect| matches!(effect, Effect::Validation { errors } if errors.get(&error_path).is_some())),
        "{:?}",
        response.effects
    );
    assert!(runner.calls.lock().unwrap().is_empty());
    page.set(title, "Renamed");
    page.call("rename", [json!("1")]).await.unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [("t.rename".to_owned(), json!({"id": 1, "title": "Renamed"}))]
    );
}

#[test]
#[should_panic(expected = "mixes .run with .arguments or .metadata")]
fn run_then_explicit_arguments_fails_while_building_the_action() {
    let _ = Action::make("close")
        .run("t.close")
        .arguments(vec![json!(1)]);
}

#[test]
#[should_panic(expected = "mixes .run with .arguments or .metadata")]
fn metadata_then_run_fails_while_building_the_action() {
    let _ = Action::make("close")
        .metadata(json!({"a": 1}))
        .run("t.close");
}

/// 行内确认：确认按钮带行 key，经同一套放行与 input 构造调用 procedure，成功后发通知。
struct Confirming(Board);

impl LiveComponent for Confirming {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.0.mount(ctx).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.0.event(event, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        self.0.render(ctx, sink);
    }
}

#[tokio::test]
async fn a_popconfirm_runs_its_procedure_with_the_row_key() {
    let runtime = LivecellRuntime::default();
    let runner = Arc::new(Runner::default());
    assert!(runtime.set_procedure_runner(runner.clone()));
    runtime
        .page("/confirm", || {
            let mut board = Board::new();
            board.actions = ActionSet::new().row(
                Popconfirm::make("archive")
                    .label("Archive")
                    .run("t.archive")
                    .success("Archived"),
            );
            Confirming(board)
        })
        .unwrap();
    let mut page = runtime
        .test("/confirm", Viewer::authenticated("ann"))
        .await
        .unwrap();
    let html = page.html();
    assert_eq!(
        html.matches("data-livecell-click=\"archive\"").count(),
        3,
        "{html}"
    );
    let refused = page.call("archive", [json!("4")]).await.unwrap();
    assert_eq!(refused.error.as_ref().unwrap().code, "component_forbidden");
    page.call("archive", [json!("2")]).await.unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [("t.archive".to_owned(), json!({"id": 2}))]
    );
    assert!(
        page.effects().iter().any(|effect| matches!(effect, Effect::Morph { target, html } if target == "livecell-notifications" && html.contains("Archived"))),
        "{:?}",
        page.effects()
    );
}

#[test]
#[should_panic(expected = "mixes .run with .arguments or .metadata")]
fn a_popconfirm_with_run_refuses_explicit_arguments() {
    let _ = Popconfirm::make("archive")
        .run("t.archive")
        .arguments(vec![json!(1)]);
}

#[test]
fn an_action_set_lists_its_procedures_with_their_usage() {
    let uses = Board::new().actions.procedure_uses();
    assert_eq!(
        uses,
        [
            ("t.close", ProcedureUsage::Action),
            ("t.rename", ProcedureUsage::Action)
        ]
    );
    let form = Schema::bind("t.save")
        .component(crate::sdui::Select::make("country").remote("t.countries"));
    assert_eq!(
        form.procedure_uses(),
        [
            ("t.save", ProcedureUsage::Form),
            ("t.countries", ProcedureUsage::Options)
        ]
    );
}

#[test]
fn an_action_without_run_is_reported_by_collect() {
    let set = ActionSet::new().row(Action::make("plain"));
    assert_eq!(set.misconfigured.len(), 1);
}

#[test]
#[should_panic(expected = "declares .rule(..)")]
fn a_bound_form_with_a_field_rule_fails_while_building_the_schema() {
    let _ = Schema::bind("t.rename")
        .component(TextInput::make("title").rule(crate::sdui::Rule::required()));
}
