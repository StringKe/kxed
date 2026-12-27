//! `ResourceContract::procedures`：不手写数据方法时，列表、取数、写入与放行都按槽位调用 procedure，身份是本页 viewer。

use super::derived::field_errors;
use crate::fly::{ACTION_SAVE, EditPage, ListPage, ResourceContract, ResourceProcedures};
use crate::sdui::{
    ComponentFuture, EventCtx, LiveComponent, LiveError, LiveResult, LivecellRuntime, MountCtx,
    ProcedureInfo, ProcedureKind, ProcedureRunner, RenderCtx, RenderSsr, Schema, TextInput,
    TopicMessage, Viewer,
};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use std::any::Any;
use std::sync::{Arc, Mutex};

/// 两条记录；`g.update` 的 title 为空时给字段错误；`g.delete` 谁都不放行，用来证明放行从槽位派生。
#[derive(Default)]
struct Slots {
    calls: Mutex<Vec<(String, Value)>>,
    admissions: Mutex<Vec<(String, usize)>>,
}

impl ProcedureRunner for Slots {
    fn call<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push((
                format!("{name}@{}", viewer.subject().unwrap_or("-")),
                input.clone(),
            ));
            match name {
                "g.list" => Ok(
                    json!({"data": [{"id": 1, "title": "Lamp"}, {"id": 2, "title": "Desk"}], "meta": {"page": 1, "per_page": 25, "total": 2, "last_page": 1}}),
                ),
                "g.find" => Ok(json!({"id": input["id"], "title": "Lamp"})),
                "g.update" if input["title"] == json!("") => Err(LiveError::invalid(
                    "Check the highlighted fields.",
                )
                .with_fields([("title".to_owned(), vec!["Title is required".to_owned()])].into())),
                _ => Ok(Value::Null),
            }
        })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        self.admissions
            .lock()
            .unwrap()
            .push((name.to_owned(), keys.len()));
        Box::pin(async move { Ok(vec![name != "g.delete"; keys.len().max(1)]) })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }

    fn describe(&self, name: &str) -> Option<ProcedureInfo> {
        Some(ProcedureInfo::new(
            ProcedureKind::Mutation,
            false,
            name != "g.list",
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct Gadgets;

impl ResourceContract for Gadgets {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Gadget".into()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .list("g.list")
                .find("g.find")
                .update("g.update")
                .delete("g.delete"),
        )
    }
}

fn runtime() -> (LivecellRuntime, Arc<Slots>) {
    let runtime = LivecellRuntime::default();
    let slots = Arc::new(Slots::default());
    assert!(runtime.set_procedure_runner(slots.clone()));
    let routes = Gadgets::routes();
    runtime
        .page(routes.index_pattern(), || ListPage::make(Gadgets))
        .unwrap();
    runtime
        .page(routes.edit_pattern(), || EditPage::make(Gadgets))
        .unwrap();
    (runtime, slots)
}

#[tokio::test]
async fn panel_shell_resolves_navigation_as_the_visitor_and_releases_the_scope() {
    use crate::fly::{FrameVisit, Panel, PanelAccess, collect_shells};

    struct Navigation;
    impl PanelAccess for Navigation {
        async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, String> {
            let current = crate::current_procedures().expect("panel navigation needs procedures");
            assert_eq!(current.procedures().viewer().subject(), viewer.subject());
            Ok(true)
        }
    }

    let (runtime, _) = runtime();
    let (registered, shells) = collect_shells(|| {
        Panel::new("admin", "/admin", Arc::new(Navigation))
            .page("/work", "Work", || ListPage::make(Gadgets))
            .register(&runtime)
    });
    registered.unwrap();
    let shell = shells.first().unwrap();
    for visitor in ["ann", "bob"] {
        for active_path in [None, Some("/admin/work".to_owned())] {
            let frame = (shell.framer)(FrameVisit {
                viewer: Viewer::authenticated(visitor),
                active_path,
                params: Default::default(),
                language: Default::default(),
                return_to: "/admin/work".to_owned(),
            })
            .await
            .unwrap();
            assert!(frame.is_some());
            assert!(crate::current_procedures().is_none());
        }
    }
}

#[tokio::test]
async fn the_list_reads_its_procedure_as_the_page_viewer_and_derives_delete_from_admit() {
    let (runtime, slots) = runtime();
    let mounted = runtime
        .mount(
            &Gadgets::routes().index(),
            None,
            Viewer::authenticated("ann"),
        )
        .await
        .unwrap();
    let html = mounted.html.as_str();
    assert!(html.contains("Lamp") && html.contains("Desk"), "{html}");
    assert!(
        !html.contains("$resource.delete"),
        "delete is not admitted: {html}"
    );
    let calls = slots.calls.lock().unwrap();
    assert_eq!(calls[0].0, "g.list@ann");
    assert_eq!(calls[0].1["per_page"], json!(25));
}

/// 只在后台加载里走槽位取数，读到的标题随结果回来。
#[derive(Default)]
struct BackgroundReader(String);

impl LiveComponent for BackgroundReader {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let viewer = ctx.viewer().clone();
        ctx.load_async("gadget", async move {
            match Gadgets.find(&viewer, &1).await {
                Ok(record) => record["title"].clone(),
                Err(error) => json!(error.to_string()),
            }
        });
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.0 = message.decode()?;
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        format!("gadget=[{}]", self.0)
    }
}

#[tokio::test]
async fn a_background_load_reads_through_slots_as_the_page_viewer() {
    let (runtime, slots) = runtime();
    runtime
        .page("/background", BackgroundReader::default)
        .unwrap();
    let mut page = runtime
        .test("/background", Viewer::authenticated("ann"))
        .await
        .unwrap();
    page.wait_loaded(EVENT_LIMIT)
        .await
        .assert_see("gadget=[Lamp]");
    assert_eq!(slots.calls.lock().unwrap()[0].0, "g.find@ann");
}

#[tokio::test]
async fn a_page_of_rows_is_admitted_once_per_slot() {
    let (runtime, slots) = runtime();
    runtime
        .mount(
            &Gadgets::routes().index(),
            None,
            Viewer::authenticated("ann"),
        )
        .await
        .unwrap();
    let admissions = slots.admissions.lock().unwrap();
    let mut whole_page: Vec<_> = admissions
        .iter()
        .filter(|(_, keys)| *keys == 2)
        .map(|(name, _)| name.as_str())
        .collect();
    whole_page.sort_unstable();
    assert_eq!(
        whole_page,
        ["g.delete", "g.find", "g.update"],
        "{admissions:?}"
    );
    assert!(
        admissions
            .iter()
            .filter(
                |(name, keys)| *keys == 1 || (*keys == 0 && name != "g.list" && name != "g.find")
            )
            .count()
            == 0,
        "one whole-page find check, no per-row admit_many call: {admissions:?}"
    );
}

#[tokio::test]
async fn the_edit_page_finds_and_updates_through_slots_and_keeps_field_errors_on_the_form() {
    let (runtime, slots) = runtime();
    let viewer = Viewer::authenticated("ann");
    let mut page = runtime
        .test(&Gadgets::routes().edit("1"), viewer)
        .await
        .unwrap();
    page.assert_see("Lamp");
    let empty = page
        .set("field:title", "")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(field_errors(empty), ["title"]);
    page.set("field:title", "Lamp 2")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    let calls = slots.calls.lock().unwrap();
    let (_, input) = calls
        .iter()
        .rev()
        .find(|(name, _)| name == "g.update@ann")
        .unwrap();
    assert_eq!(input, &json!({"id": "1", "title": "Lamp 2"}));
}
