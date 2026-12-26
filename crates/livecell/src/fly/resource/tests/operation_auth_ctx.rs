//! F23 回归测试：统一展示期目标授权（`authorize_target`）与提交期表单数据授权（`authorize`），
//! 确保页面提交路径与直接 `OperationAction::execute` 路径传入一致的已校验表单数据。

use crate::fly::{
    ActionTarget, OperationAction, OperationOutcome, OperationRequest, ResourceAccess,
    ResourceAction, ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes, ViewPage,
};
use crate::sdui::{LivecellRuntime, Modal, Schema, TextInput, Viewer, modal_field};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[tokio::test]
async fn page_submit_and_direct_execute_pass_same_validated_data_to_authorize() {
    let allow_target = Arc::new(AtomicBool::new(true));
    let seen_notes = Arc::new(Mutex::new(Vec::<String>::new()));
    let handled = Arc::new(AtomicUsize::new(0));

    let make_op = {
        let allow_target = allow_target.clone();
        let seen_notes = seen_notes.clone();
        let handled = handled.clone();
        move || {
            let allow_target = allow_target.clone();
            let seen_notes = seen_notes.clone();
            let handled = handled.clone();
            OperationAction::<u64>::record("approve")
                .configure(|a| {
                    a.label("Approve").modal(Modal::make("Approve").schema(
                        Schema::new().component(TextInput::make("note").label("Note").required()),
                    ))
                })
                .authorize_target(move |ctx| {
                    let allow = allow_target.clone();
                    Box::pin(async move {
                        Ok(allow.load(Ordering::SeqCst)
                            && ctx.viewer().subject() == Some("alice")
                            && matches!(ctx.target(), ActionTarget::Record(1)))
                    })
                })
                .authorize(move |ctx| {
                    let seen_notes = seen_notes.clone();
                    Box::pin(async move {
                        let note = ctx.data()["note"].as_str().unwrap_or("").to_owned();
                        seen_notes.lock().unwrap().push(note.clone());
                        Ok(note == "ok")
                    })
                })
                .handler(move |ctx| {
                    let handled = handled.clone();
                    Box::pin(async move {
                        assert_eq!(ctx.data()["note"], json!("ok"));
                        handled.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                })
        }
    };

    #[derive(Clone)]
    struct Docs(Arc<dyn Fn() -> OperationAction<u64> + Send + Sync>);
    impl ResourceContract for Docs {
        type Id = u64;
        type Record = Value;
        fn label() -> String {
            "Doc".into()
        }
        fn routes() -> ResourceRoutes {
            ResourceRoutes::new("/docs")
        }
        fn form() -> Schema {
            Schema::new().component(TextInput::make("title"))
        }
        fn actions(&self) -> Vec<ResourceAction> {
            vec![(self.0)().into()]
        }
        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }
        async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
            Ok(json!({"id": *id, "title": "Spec"}))
        }
    }

    let factory = Arc::new(make_op);
    let runtime = LivecellRuntime::default();
    let docs = Docs(factory.clone());
    runtime
        .page("/docs/{id}", move || ViewPage::make(docs.clone()))
        .unwrap();

    let alice = Viewer::authenticated("alice");
    let mut view = runtime.test("/docs/1", alice.clone()).await.unwrap();
    // 渲染期仅运行 authorize_target，不运行依赖提交数据的 authorize。
    view.assert_see("Approve");
    assert!(seen_notes.lock().unwrap().is_empty());

    let method = factory().method();
    let key = factory().key(Some("1"));

    // 1. 页面提交 note="bad"：通过表单必填校验，但被提交期 authorize 拦截，不执行 handler。
    view.set(format!("field:{}", modal_field(&key, "note")), "bad")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(handled.load(Ordering::SeqCst), 0);
    assert_eq!(&*seen_notes.lock().unwrap(), &["bad"]);

    // 2. 页面提交 note="ok"：authorize 收到真实 "ok" 并执行 1 次。
    view.set(format!("field:{}", modal_field(&key, "note")), "ok")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    assert_eq!(handled.load(Ordering::SeqCst), 1);
    assert_eq!(&*seen_notes.lock().unwrap(), &["bad", "ok"]);

    // 3. 直接 execute 路径：同样收到真实 note（bad 拒、ok 放行）。
    let direct_bad = factory()
        .execute(&OperationRequest::record(
            alice.clone(),
            1,
            json!({"note": "bad"}),
        ))
        .await;
    assert!(matches!(
        direct_bad,
        OperationOutcome::Failed(e) if e.kind() == ResourceErrorKind::Denied
    ));
    let direct_ok = factory()
        .execute(&OperationRequest::record(
            alice.clone(),
            1,
            json!({"note": "ok"}),
        ))
        .await;
    assert_eq!(direct_ok, OperationOutcome::Succeeded);
    assert_eq!(handled.load(Ordering::SeqCst), 2);
    assert_eq!(&*seen_notes.lock().unwrap(), &["bad", "ok", "bad", "ok"]);

    // 4. 撤权后（authorize_target=false）：即便提交 note="ok"，页面与直接路径均拒绝。
    allow_target.store(false, Ordering::SeqCst);
    view.set(format!("field:{}", modal_field(&key, "note")), "ok")
        .call(&method, [json!("1")])
        .await
        .unwrap();
    let direct_revoked = factory()
        .execute(&OperationRequest::record(alice, 1, json!({"note": "ok"})))
        .await;
    assert!(matches!(
        direct_revoked,
        OperationOutcome::Failed(e) if e.kind() == ResourceErrorKind::Denied
    ));
    assert_eq!(handled.load(Ordering::SeqCst), 2);
}
