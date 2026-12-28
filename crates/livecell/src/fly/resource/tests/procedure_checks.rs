//! `Panel::register` 核对 Resource 引用的 procedure：名字要存在且 kind 对得上，表格的可排序列要在 `ListSpec` 清单里。

use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::{ResourceContract, ResourceProcedures};
use crate::sdui::table::{Table, TableState};
use crate::sdui::{
    ComponentFuture, LiveResult, LivecellRuntime, MountError, ProcedureInfo, ProcedureKind,
    ProcedureRunner, Schema, TextColumn, TextInput, Viewer,
};
use serde_json::Value;
use std::any::Any;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

struct Open;

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

/// 只回答 describe：每个名字都是 `kind`，`None` 表示没有这个 procedure。
struct Kinds(Option<ProcedureKind>);

impl ProcedureRunner for Kinds {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async { Ok(Value::Null) })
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
        self.0.map(|kind| ProcedureInfo::new(kind, false, false))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

macro_rules! gadget {
    ($name:ident, $slots:expr) => {
        #[derive(Clone)]
        struct $name;

        impl ResourceContract for $name {
            type Record = Value;
            type Id = u64;

            fn label() -> String {
                stringify!($name).into()
            }

            fn form() -> Schema {
                Schema::new().component(TextInput::make("title"))
            }

            fn table(state: &TableState) -> Table {
                Table::make(state).column(TextColumn::make("title").sortable())
            }

            fn procedures() -> Option<ResourceProcedures> {
                Some($slots)
            }
        }
    };
}

gadget!(
    Listed,
    ResourceProcedures::new()
        .list("g.list")
        .sortable(&["title", "id"])
);
gadget!(
    Unlisted,
    ResourceProcedures::new().list("g.list").sortable(&["id"])
);
gadget!(Acting, ResourceProcedures::new().actions("g.act"));

fn register<R: ResourceContract + Clone>(
    resource: R,
    kind: Option<ProcedureKind>,
) -> Result<(), MountError> {
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(Kinds(kind))));
    Panel::new("admin", "/admin", Arc::new(Open))
        .resource(resource)
        .register(&runtime)
}

fn mismatch(result: Result<(), MountError>) -> String {
    match result {
        Err(MountError::ProcedureMismatch(message)) => message,
        other => panic!("expected a procedure mismatch, got {other:?}"),
    }
}

#[test]
fn a_misnamed_or_wrong_kind_slot_fails_registration() {
    let missing = mismatch(register(Listed, None));
    assert!(
        missing.contains("Resource Listed") && missing.contains("g.list"),
        "{missing}"
    );
    let wrong = mismatch(register(Listed, Some(ProcedureKind::Mutation)));
    assert!(wrong.contains("not a Query"), "{wrong}");
    register(Listed, Some(ProcedureKind::Query)).unwrap();
}

#[test]
fn the_actions_slot_must_name_an_existing_mutation() {
    let missing = mismatch(register(Acting, None));
    assert!(
        missing.contains("Resource Acting") && missing.contains("g.act"),
        "{missing}"
    );
    let wrong = mismatch(register(Acting, Some(ProcedureKind::Query)));
    assert!(wrong.contains("not a Mutation"), "{wrong}");
    register(Acting, Some(ProcedureKind::Mutation)).unwrap();
}

#[derive(Clone)]
struct Handwritten;

impl ResourceContract for Handwritten {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Handwritten".into()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title"))
    }
}

/// 记下 `kxed::livecell` 的 INFO 事件，每条一行 `字段=值` 拼接。
#[derive(Clone, Default)]
struct Infos(Arc<Mutex<Vec<String>>>);

impl Visit for Infos {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let line = format!("{}={value:?}", field.name());
        self.0.lock().unwrap().push(line);
    }
}

impl Subscriber for Infos {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::INFO && metadata.target() == "kxed::livecell"
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[test]
fn resources_without_procedures_are_named_in_one_startup_log() {
    let infos = Infos::default();
    tracing::subscriber::with_default(infos.clone(), || {
        kxed_core::testing::pin_callsite_interest();
        let runtime = LivecellRuntime::default();
        assert!(runtime.set_procedure_runner(Arc::new(Kinds(Some(ProcedureKind::Query)))));
        Panel::new("admin", "/admin", Arc::new(Open))
            .resource(Listed)
            .resource(Handwritten)
            .register(&runtime)
            .unwrap();
    });
    let logged = infos.0.lock().unwrap().join(" ");
    assert!(logged.contains("panel=\"admin\""), "{logged}");
    assert!(
        logged.contains("resources=[\"Handwritten\"]"),
        "only the unslotted Resource is listed: {logged}"
    );
    assert!(logged.contains("return no procedures()"), "{logged}");
}

#[test]
fn a_sortable_column_outside_the_list_spec_fails_registration() {
    let unlisted = mismatch(register(Unlisted, Some(ProcedureKind::Query)));
    assert!(unlisted.contains("[\"title\"]"), "{unlisted}");
}
