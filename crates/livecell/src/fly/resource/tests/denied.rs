use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::{ResourceAccess, ResourceOperation, ACTION_DELETE};
use crate::live::{
    ComponentFuture, DeniedSubmit, LiveError, LiveResult, ProcedureInfo, ProcedureRunner,
    SubmitRejection, SubmitRejectionKind,
};
use crate::sdui::{LivecellRuntime, Viewer};
use serde_json::{json, Value};
use std::any::Any;
use std::sync::{Arc, Mutex};

/// 只记下页面交来的被拒提交与闸门拒绝事件；Notes 不走 procedure 槽位，其余入口不会被调用。
#[derive(Clone, Default)]
struct Denials {
    denied: Arc<Mutex<Vec<DeniedSubmit>>>,
    rejections: Arc<Mutex<Vec<SubmitRejection>>>,
}

impl Denials {
    fn install(runtime: &LivecellRuntime) -> Self {
        let denials = Self::default();
        assert!(runtime.set_procedure_runner(Arc::new(denials.clone())));
        denials
    }

    fn taken(&self) -> Vec<(String, String, Vec<String>)> {
        std::mem::take(&mut *self.denied.lock().unwrap())
            .into_iter()
            .map(|submit| (submit.subject, submit.operation, submit.ids))
            .collect()
    }

    fn taken_rejections(&self) -> Vec<SubmitRejection> {
        std::mem::take(&mut *self.rejections.lock().unwrap())
    }
}

impl ProcedureRunner for Denials {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async { Err(LiveError::unavailable("no procedures")) })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async { Err(LiveError::unavailable("no procedures")) })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Err(LiveError::unavailable("no procedures")) })
    }

    fn describe(&self, _: &str) -> Option<ProcedureInfo> {
        None
    }

    fn denied<'a>(&'a self, _: &'a Viewer, submit: DeniedSubmit) -> ComponentFuture<'a, ()> {
        self.denied.lock().unwrap().push(submit);
        Box::pin(async {})
    }

    fn submit_rejected<'a>(
        &'a self,
        _: &'a Viewer,
        rejection: SubmitRejection,
    ) -> ComponentFuture<'a, ()> {
        self.rejections.lock().unwrap().push(rejection);
        Box::pin(async {})
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn denial(operation: &str, ids: &[&str]) -> (String, String, Vec<String>) {
    let ids = ids.iter().map(|id| (*id).to_owned()).collect();
    ("Note".to_owned(), operation.to_owned(), ids)
}

#[tokio::test]
async fn a_forged_row_action_is_recorded_once_and_rendering_records_nothing() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let denials = Denials::install(&runtime);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.assert_dont_see("$resource.action.rename");
    assert_eq!(
        denials.taken(),
        [],
        "hiding ungranted buttons is not a submit"
    );

    page.call("$resource.action.rename", [json!("99")])
        .await
        .unwrap();
    assert_eq!(denials.taken(), [denial("rename", &["99"])]);
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}

#[tokio::test]
async fn a_rejected_form_is_not_a_denial() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    let runtime = runtime_for(&notes);
    let denials = Denials::install(&runtime);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert_eq!(
        denials.taken(),
        [],
        "an empty required title fails validation, not authorization"
    );
    let rejected = denials.taken_rejections();
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].operation, "rename");
    assert_eq!(rejected[0].kind, SubmitRejectionKind::Validation);
    assert_eq!(rejected[0].ids, vec!["1".to_owned()]);
    assert!(!rejected[0].fields.is_empty());
}

#[tokio::test]
async fn opening_a_record_the_viewer_may_not_see_is_recorded() {
    let notes = Notes::seed();
    notes.set_record_access(2, ResourceAccess::none());
    let runtime = runtime_for(&notes);
    let denials = Denials::install(&runtime);
    runtime.test("/notes/1", Viewer::anonymous()).await.unwrap();
    assert_eq!(denials.taken(), []);
    runtime.test("/notes/2", Viewer::anonymous()).await.unwrap();
    runtime
        .test("/notes/2/edit", Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(
        denials.taken(),
        [denial("view", &["2"]), denial("edit", &["2"])]
    );
}

#[tokio::test]
async fn deleting_a_record_without_the_grant_is_recorded() {
    let notes = Notes::seed();
    notes.set_record_access(2, ResourceAccess::none().allow(ResourceOperation::View));
    let runtime = runtime_for(&notes);
    let denials = Denials::install(&runtime);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.call(ACTION_DELETE, [json!(2)]).await.unwrap();
    assert_eq!(denials.taken(), [denial("delete", &["2"])]);
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}
