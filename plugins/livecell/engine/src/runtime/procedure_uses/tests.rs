use crate::{
    ComponentFuture, LiveResult, LivecellRuntime, MountError, ProcedureInfo, ProcedureKind,
    ProcedureRunner, ProcedureUsage, Viewer,
};
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;

/// `m.save` 是 mutation，`q.list` 是 query，`q.feed` 是流式 query，其余名字不存在。
struct Described;

impl ProcedureRunner for Described {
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
        _: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async { Ok(vec![true]) })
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
        match name {
            "m.save" => Some(ProcedureInfo::new(ProcedureKind::Mutation, false, false)),
            "q.list" => Some(ProcedureInfo::new(ProcedureKind::Query, false, false)),
            "q.feed" => Some(ProcedureInfo::new(ProcedureKind::Query, true, false)),
            _ => None,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn mismatch(result: Result<(), MountError>) -> String {
    match result {
        Err(MountError::ProcedureMismatch(message)) => message,
        other => panic!("expected a mismatch, got {other:?}"),
    }
}

#[test]
fn declarations_before_the_runner_are_checked_when_it_arrives() {
    let runtime = LivecellRuntime::default();
    runtime
        .declare_procedure("Resource Orders", "m.svae", ProcedureUsage::Form)
        .unwrap();
    assert!(runtime.check_procedures().is_ok(), "no runner yet");
    assert!(runtime.set_procedure_runner(Arc::new(Described)));
    let message = mismatch(runtime.check_procedures());
    assert!(
        message.contains("Resource Orders") && message.contains("m.svae"),
        "{message}"
    );
}

#[test]
fn each_usage_requires_its_kind_and_a_single_value() {
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(Described)));
    runtime
        .declare_procedure("form", "m.save", ProcedureUsage::Form)
        .unwrap();
    runtime
        .declare_procedure("list", "q.list", ProcedureUsage::List)
        .unwrap();
    let kind = mismatch(runtime.declare_procedure("action", "q.list", ProcedureUsage::Action));
    assert!(kind.contains("Query"), "{kind}");
    let stream = mismatch(runtime.declare_procedure("options", "q.feed", ProcedureUsage::Options));
    assert!(stream.contains("streams"), "{stream}");
}

struct Uses;

impl crate::LiveComponent for Uses {
    fn render(&self, _ctx: crate::RenderCtx<'_>) -> crate::Html {
        crate::Html::default()
    }

    fn procedure_uses() -> Vec<(&'static str, ProcedureUsage)> {
        vec![
            ("m.save", ProcedureUsage::Form),
            ("q.list", ProcedureUsage::Action),
        ]
    }
}

/// 不写 `procedure_uses()`：名字只在构造与渲染时登记。
struct Records;

impl crate::LiveComponent for Records {
    fn render(&self, _ctx: crate::RenderCtx<'_>) -> crate::Html {
        crate::record_procedure_use("q.list", ProcedureUsage::Action);
        crate::record_procedure_use("q.list", ProcedureUsage::Action);
        crate::Html::default()
    }
}

struct CannotRenderFresh;

impl crate::LiveComponent for CannotRenderFresh {
    fn render(&self, _ctx: crate::RenderCtx<'_>) -> crate::Html {
        panic!("rendered before mount")
    }
}

#[test]
fn names_recorded_while_a_page_renders_are_declared_without_procedure_uses() {
    let installed = LivecellRuntime::default();
    assert!(installed.set_procedure_runner(Arc::new(Described)));
    let message = mismatch(installed.page("/records", || Records));
    assert!(
        message.contains("page /records") && message.contains("not a Mutation"),
        "{message}"
    );
    assert!(installed.paths().is_empty(), "a refused page is not routed");
}

#[test]
fn recording_is_scoped_to_the_probe_and_deduplicated() {
    crate::record_procedure_use("m.save", ProcedureUsage::Form);
    assert!(!crate::is_recording_procedure_uses());
    let uses = crate::probe_page_uses("/records", &|| Records).unwrap();
    assert_eq!(uses, vec![("q.list", ProcedureUsage::Action)]);
    assert!(!crate::is_recording_procedure_uses());
}

#[test]
fn a_page_that_cannot_render_before_mount_fails_registration_and_leaves_no_recorder_behind() {
    let runtime = LivecellRuntime::default();
    let error = runtime.page("/boom", || CannotRenderFresh).unwrap_err();
    assert!(
        matches!(&error, MountError::Component(_)) && error.to_string().contains("/boom"),
        "{error}"
    );
    assert!(!crate::is_recording_procedure_uses());
    assert!(runtime.paths().is_empty());
}

#[test]
fn a_page_declares_its_procedure_uses_when_it_is_registered() {
    let pending = LivecellRuntime::default();
    pending.page("/orders", || Uses).unwrap();
    assert!(pending.set_procedure_runner(Arc::new(Described)));
    let message = mismatch(pending.check_procedures());
    assert!(
        message.contains("page /orders") && message.contains("q.list"),
        "{message}"
    );
    let installed = LivecellRuntime::default();
    assert!(installed.set_procedure_runner(Arc::new(Described)));
    let message = mismatch(installed.page("/orders", || Uses));
    assert!(message.contains("not a Mutation"), "{message}");
    assert!(installed.paths().is_empty(), "a refused page is not routed");
}
