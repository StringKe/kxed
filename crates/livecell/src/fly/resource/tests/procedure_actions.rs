//! `ResourceAction::run`：放行按 procedure 的 `admit` 一页判一次，执行时按名字调用，字段错误落回 modal。

use super::derived::{field_errors, runtime_with};
use super::support::Drafts;
use crate::fly::{ActionScope, ResourceAction};
use crate::sdui::{
    ComponentFuture, LiveError, LiveResult, ProcedureInfo, ProcedureRunner, Viewer, modal_field,
};
use serde_json::{Value, json};
use std::any::Any;
use std::sync::{Arc, Mutex};

const SHIP: &str = "$resource.action.ship";

/// 只放行 `admitted` 里的记录，缺省一条都不放行；title 为空时按 procedure 校验失败返回字段错误。
#[derive(Default)]
pub(super) struct ShipRunner {
    admitted: Vec<Value>,
    calls: Mutex<Vec<Value>>,
    admits: Mutex<usize>,
}

impl ProcedureRunner for ShipRunner {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            if input["title"].as_str().is_none_or(str::is_empty) {
                let fields = [("title".to_owned(), vec!["Title is required".to_owned()])].into();
                return Err(LiveError::invalid("Check the highlighted fields.").with_fields(fields));
            }
            self.calls.lock().unwrap().push(input);
            Ok(Value::Null)
        })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        *self.admits.lock().unwrap() += 1;
        Box::pin(async move { Ok(keys.iter().map(|key| self.admitted.contains(key)).collect()) })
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
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn ship_title(id: &str) -> String {
    modal_field(
        &ResourceAction::new("ship", ActionScope::Record).key(Some(id)),
        "title",
    )
}

#[tokio::test]
async fn a_procedure_action_shows_only_on_admitted_rows_and_keeps_the_modal_open_on_violations() {
    let drafts = Drafts::seed();
    drafts
        .data()
        .rows
        .push(json!({"id": 2, "title": "Other", "status": "draft", "owner": "owner-7"}));
    let runner = Arc::new(ShipRunner {
        admitted: vec![json!(1)],
        ..ShipRunner::default()
    });
    let runtime = runtime_with(&drafts, runner.clone());
    let viewer = Viewer::anonymous();
    let mut page = runtime.test("/draft-notes", viewer).await.unwrap();
    for id in ["1", "2"] {
        let key = format!("{SHIP}:{id}");
        let open = format!("field:{}", crate::sdui::actions::modal_open_field(&key));
        page.set(open, true).sync().await.unwrap();
    }
    page.assert_see(&ship_title("1"))
        .assert_dont_see(&ship_title("2"));
    assert_eq!(
        *runner.admits.lock().unwrap(),
        1,
        "one projection for the whole page"
    );

    page.call(SHIP, [json!("2")]).await.unwrap();
    assert!(runner.calls.lock().unwrap().is_empty());

    let empty = page.call(SHIP, [json!("1")]).await.unwrap();
    assert_eq!(field_errors(empty), [ship_title("1")]);
    assert!(runner.calls.lock().unwrap().is_empty());

    page.set(format!("field:{}", ship_title("1")), "Go")
        .call(SHIP, [json!("1")])
        .await
        .unwrap();
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [json!({"id": 1, "title": "Go"})]
    );
}

#[tokio::test]
async fn a_procedure_action_enforces_its_form_validator_and_file_upload_rules_before_calling_backend()
 {
    use crate::fly::{ResourceAccess, ResourceContract, ResourceError};
    use crate::sdui::{
        FileUpload, LivecellRuntime, Modal, PageLanguage, Schema, TableQuery, TextInput,
    };

    #[derive(Default)]
    struct BlindRunner(Mutex<Vec<Value>>);

    impl ProcedureRunner for BlindRunner {
        fn call<'a>(
            &'a self,
            _: &'a Viewer,
            _: &'a str,
            input: Value,
        ) -> ComponentFuture<'a, LiveResult<Value>> {
            self.0.lock().unwrap().push(input);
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
            None
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[derive(Clone, Default)]
    struct Attachments;

    impl ResourceContract for Attachments {
        type Record = Value;
        type Id = u64;

        fn label() -> String {
            "Attachment".to_owned()
        }

        fn plural_label() -> String {
            "Attachments".to_owned()
        }

        fn record_label(_: &Value, _: &impl PageLanguage) -> String {
            "Attachment".to_owned()
        }

        fn form() -> Schema {
            Schema::new().component(TextInput::make("title").required())
        }

        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }

        async fn list(
            &self,
            _: &Viewer,
            _: &TableQuery,
        ) -> Result<crate::sdui::table::RecordPage, ResourceError> {
            Ok(crate::sdui::table::RecordPage::new(Vec::new()))
        }

        async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
            Err(ResourceError::not_found("none"))
        }

        async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
            Ok(1)
        }

        async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
            Ok(())
        }

        async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
            Ok(())
        }

        fn actions(&self) -> Vec<ResourceAction> {
            let key = crate::sdui::UploadTokenKey::from_secret(&[9; 32]).unwrap();
            let modal = Modal::make("Upload").schema((
                TextInput::make("note").label("Note").required(),
                FileUpload::make("image")
                    .image()
                    .max_size(1_u64)
                    .verify_token(move |token, viewer| {
                        crate::sdui::UploadTokenKey::metadata(token).is_some()
                            && key.open(token, viewer).is_some()
                    }),
            ));
            vec![
                ResourceAction::new("attach", ActionScope::Page)
                    .configure(|action| action.label("Attach").modal(modal))
                    .run("attachments.attach"),
            ]
        }
    }

    let runner = Arc::new(BlindRunner::default());
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(runner.clone()));
    let routes = Attachments::routes();
    runtime
        .page(routes.index_pattern(), || {
            crate::fly::ListPage::make(Attachments)
        })
        .unwrap();

    let viewer = Viewer::authenticated("alice").with_tenant("7");
    let mut page = runtime.test("/attachments", viewer.clone()).await.unwrap();
    let method = "$resource.action.attach";
    let note_field = modal_field(method, "note");
    let image_field = modal_field(method, "image");

    let missing = page.call(method, []).await.unwrap();
    assert_eq!(field_errors(missing), [note_field.as_str()]);
    assert!(runner.0.lock().unwrap().is_empty());

    let key = crate::sdui::UploadTokenKey::from_secret(&[9; 32]).unwrap();
    let pdf = key.sign_file("uploads/p/a.pdf", 20_480, "application/pdf", &viewer);
    let forged = page
        .set(format!("field:{note_field}"), "Ready")
        .set(
            format!("field:{image_field}"),
            json!({"token": pdf, "name": "a.png", "content_type": "image/png", "size": 100}),
        )
        .call(method, [])
        .await
        .unwrap();
    assert_eq!(field_errors(forged), [image_field.as_str()]);
    assert!(runner.0.lock().unwrap().is_empty());

    let png = key.sign_file("uploads/p/ok.png", 512, "image/png", &viewer);
    page.set(
        format!("field:{image_field}"),
        json!({"token": png, "name": "ok.png", "content_type": "image/png", "size": 512}),
    )
    .call(method, [])
    .await
    .unwrap();
    assert_eq!(runner.0.lock().unwrap().len(), 1);
}
