use crate::fly::audit::{AuditActorId, AuditStamp, RecordAudit};
use crate::fly::resource::{
    ActionScope, ActionTarget, OperationAction, OperationAuditEvent, OperationOutcome,
    OperationPreview, OperationRequest, ResourceAction, ResourceError, ResourceErrorKind,
    field_errors_to_resource_error,
};
use crate::sdui::{FieldErrors, Viewer};
use serde_json::json;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

struct TestAudit;

impl RecordAudit for TestAudit {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError> {
        let Some(subject) = viewer.subject() else {
            return Err(ResourceError::denied("unauthenticated actor"));
        };
        Ok(AuditStamp {
            actor_type: Arc::from("user"),
            actor_id: AuditActorId::Text(Arc::from(subject)),
        })
    }
}

#[tokio::test]
async fn operation_action_enforces_auth_preview_idempotency_and_audit() {
    let executed = Arc::new(AtomicUsize::new(0));
    let audited: Arc<Mutex<Vec<OperationAuditEvent<u64>>>> = Arc::new(Mutex::new(Vec::new()));
    let exec_count = executed.clone();
    let audit_log = audited.clone();

    let op = OperationAction::<u64>::record("post_ledger")
        .require_idempotency_key()
        .success_notification("Posted")
        .authorize(|ctx| Box::pin(async move { Ok(ctx.viewer().subject() == Some("finance-1")) }))
        .preview(|ctx| {
            Box::pin(async move {
                let ActionTarget::Record(id) = ctx.target() else {
                    unreachable!();
                };
                Ok(OperationPreview::new(format!("Will post entry #{id}"))
                    .affected_count(1)
                    .detail("Balance +100.00")
                    .confirm_token("tok-1"))
            })
        })
        .audit(Arc::new(TestAudit), move |event| {
            let audit_log = audit_log.clone();
            async move {
                audit_log.lock().unwrap().push(event);
            }
        })
        .handler(move |ctx| {
            let exec_count = exec_count.clone();
            Box::pin(async move {
                assert_eq!(ctx.idempotency_key(), Some("idem-42"));
                assert_eq!(ctx.confirm_token(), Some("tok-1"));
                assert!(ctx.actor().is_some());
                exec_count.fetch_add(1, Ordering::Relaxed);
                Ok(())
            })
        });

    assert_eq!(op.name(), "post_ledger");
    assert_eq!(op.scope(), ActionScope::Record);
    let converted: ResourceAction = op.clone().into();
    assert_eq!(converted.name(), "post_ledger");
    assert!(converted.has_preview());

    // 未授权时拒绝，不触发预览、执行与审计。
    let guest = Viewer::authenticated("guest");
    let denied = op
        .execute(&OperationRequest::record(guest, 7, json!({})).idempotency_key("idem-42"))
        .await;
    assert!(matches!(denied, OperationOutcome::Failed(e) if e.kind() == ResourceErrorKind::Denied));
    assert_eq!(executed.load(Ordering::Relaxed), 0);
    assert!(audited.lock().unwrap().is_empty());

    // 缺少幂等键时返回字段错误。
    let finance = Viewer::authenticated("finance-1");
    let missing_idem = op
        .execute(&OperationRequest::record(finance.clone(), 7, json!({})))
        .await;
    assert!(matches!(
        missing_idem,
        OperationOutcome::Failed(e) if e.field() == Some("idempotency_key")
    ));

    // 首次未确认时返回 R2 干跑影响摘要，不执行也不写审计。
    let first = op
        .execute(&OperationRequest::record(
            finance.clone(),
            7,
            json!({"idempotency_key": "idem-42"}),
        ))
        .await;
    assert_eq!(
        first,
        OperationOutcome::NeedsConfirmation(
            OperationPreview::new("Will post entry #7")
                .affected_count(1)
                .detail("Balance +100.00")
                .confirm_token("tok-1")
        )
    );
    assert_eq!(executed.load(Ordering::Relaxed), 0);
    assert!(audited.lock().unwrap().is_empty());

    // 二次确认后执行并触发 Actor 审计。
    let second = op
        .execute(
            &OperationRequest::record(finance.clone(), 7, json!({}))
                .idempotency_key("idem-42")
                .confirmed()
                .confirm_token("tok-1"),
        )
        .await;
    assert_eq!(second, OperationOutcome::Succeeded);
    assert_eq!(executed.load(Ordering::Relaxed), 1);
    let events = audited.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert!(events[0].succeeded);
    assert_eq!(events[0].idempotency_key.as_deref(), Some("idem-42"));
    assert_eq!(
        events[0].actor.actor_id,
        AuditActorId::Text(Arc::from("finance-1"))
    );
}

#[tokio::test]
async fn operation_action_maps_field_errors_and_supports_page_and_bulk_scopes() {
    let viewer = Viewer::authenticated("ops-1");
    let page_op = OperationAction::page("reconcile").handler(|_| {
        Box::pin(async {
            let mut fields = FieldErrors::new();
            fields.insert("amount".to_string(), vec!["must be positive".to_string()]);
            Err(field_errors_to_resource_error(
                ResourceErrorKind::Invalid,
                "invalid input",
                fields,
            ))
        })
    });

    let outcome = page_op
        .execute(&OperationRequest::page(viewer.clone(), json!({})))
        .await;
    assert!(matches!(
        outcome,
        OperationOutcome::Failed(e)
            if e.kind() == ResourceErrorKind::Invalid && e.field() == Some("amount")
    ));

    // 批量场景：空选中被拒绝，非空选中通过并记录审计。
    let bulk_count = Arc::new(AtomicUsize::new(0));
    let counter = bulk_count.clone();
    let bulk_op = OperationAction::<u64>::bulk("approve_batch")
        .audit(Arc::new(TestAudit), |_| async {})
        .handler(move |ctx| {
            let counter = counter.clone();
            Box::pin(async move {
                if let ActionTarget::Bulk(ids) = ctx.target() {
                    counter.fetch_add(ids.len(), Ordering::Relaxed);
                }
                Ok(())
            })
        });

    let empty = bulk_op
        .execute(&OperationRequest::bulk(viewer.clone(), vec![], json!({})))
        .await;
    assert!(matches!(empty, OperationOutcome::Failed(e) if e.kind() == ResourceErrorKind::Invalid));

    let ok = bulk_op
        .execute(&OperationRequest::bulk(
            viewer.clone(),
            vec![1, 2, 3],
            json!({}),
        ))
        .await;
    assert_eq!(ok, OperationOutcome::Succeeded);
    assert_eq!(bulk_count.load(Ordering::Relaxed), 3);

    // 匿名用户无法通过 RecordAudit 定桩，操作直接失败且不执行。
    let anon = bulk_op
        .execute(&OperationRequest::bulk(
            Viewer::anonymous(),
            vec![1],
            json!({}),
        ))
        .await;
    assert!(matches!(anon, OperationOutcome::Failed(e) if e.kind() == ResourceErrorKind::Denied));
    assert_eq!(bulk_count.load(Ordering::Relaxed), 3);
}

#[test]
#[should_panic(expected = "cannot mix")]
fn mixing_run_procedure_with_inline_handler_panics() {
    let _ = OperationAction::<u64>::record("conflict")
        .run("items.check")
        .handler(|_| Box::pin(async { Ok(()) }));
}

#[tokio::test]
async fn operation_action_in_field_slots_and_section_header_actions_runs_once() {
    use crate::fly::{CreatePage, FormScope, ResourceAccess, ResourceContract, ResourceRoutes};
    use crate::sdui::{LivecellRuntime, Schema, Section, TextInput};
    use serde_json::Value;

    #[derive(Clone)]
    struct SlottedItems {
        handler: Arc<AtomicUsize>,
        host_run: Arc<AtomicUsize>,
    }

    impl SlottedItems {
        fn op(&self, name: &str, label: &str) -> OperationAction {
            let handler = self.handler.clone();
            let label = label.to_owned();
            OperationAction::page(name)
                .configure(move |action| action.label(label))
                .handler(move |_| {
                    let handler = handler.clone();
                    Box::pin(async move {
                        handler.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                })
        }
    }

    impl ResourceContract for SlottedItems {
        type Id = u64;
        type Record = Value;

        fn label() -> String {
            "Slotted".into()
        }

        fn routes() -> ResourceRoutes {
            ResourceRoutes::new("/slotted")
        }

        fn form() -> Schema {
            Schema::new().component(TextInput::make("code").label("Code"))
        }

        fn form_for(&self, _scope: FormScope) -> Schema {
            let after_label_op = self.op("slot_after_label", "AfterLabelCheck");
            let after_content_op = self.op("slot_after_content", "AfterContentCheck");
            let section_op = self.op("section_header_op", "SectionHeaderRun");
            Schema::new().component(
                Section::make("Spec").header_actions(section_op).schema(
                    Schema::new().component(
                        TextInput::make("code")
                            .label("Code")
                            .after_label(("提示", after_label_op))
                            .after_content(after_content_op),
                    ),
                ),
            )
        }

        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }

        async fn run_action(
            &self,
            _: &Viewer,
            _: &str,
            _: &ActionTarget<u64>,
            _: &Value,
        ) -> Result<(), ResourceError> {
            self.host_run.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let handler = Arc::new(AtomicUsize::new(0));
    let host_run = Arc::new(AtomicUsize::new(0));
    let res = SlottedItems {
        handler: handler.clone(),
        host_run: host_run.clone(),
    };
    let runtime = LivecellRuntime::default();
    let r = res.clone();
    runtime
        .page("/slotted/create", move || CreatePage::make(r.clone()))
        .unwrap();

    let mut page = runtime
        .test("/slotted/create", Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.assert_see("AfterLabelCheck")
        .assert_see("AfterContentCheck")
        .assert_see("SectionHeaderRun");

    for method in [
        "$resource.action.slot_after_label",
        "$resource.action.slot_after_content",
        "$resource.action.section_header_op",
    ] {
        page.call(method, []).await.unwrap();
    }
    assert_eq!(handler.load(Ordering::SeqCst), 3);
    assert_eq!(host_run.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn bulk_preview_rejects_confirmation_when_selection_changes_after_preview() {
    use crate::fly::{ListPage, ResourceAccess, ResourceContract, ResourceRoutes};
    use crate::sdui::{LivecellRuntime, Record, RecordPage, Schema, TableQuery, TextInput};
    use serde_json::Value;

    #[derive(Clone)]
    struct BulkItems {
        previewed: Arc<AtomicUsize>,
        executed: Arc<AtomicUsize>,
    }

    impl ResourceContract for BulkItems {
        type Id = u64;
        type Record = Value;

        fn label() -> String {
            "BulkItem".into()
        }

        fn routes() -> ResourceRoutes {
            ResourceRoutes::new("/bulk-items")
        }

        fn form() -> Schema {
            Schema::new().component(TextInput::make("name").label("Name"))
        }

        fn actions(&self) -> Vec<ResourceAction> {
            let previewed = self.previewed.clone();
            let executed = self.executed.clone();
            vec![
                OperationAction::<u64>::bulk("purge_batch")
                    .configure(|a| a.label("PurgeBatch"))
                    .preview(move |ctx| {
                        let previewed = previewed.clone();
                        Box::pin(async move {
                            previewed.fetch_add(1, Ordering::SeqCst);
                            let count = match ctx.target() {
                                ActionTarget::Bulk(ids) => ids.len(),
                                _ => 0,
                            };
                            Ok(OperationPreview::new(format!("Will purge {count}"))
                                .affected_count(count))
                        })
                    })
                    .handler(move |_| {
                        let executed = executed.clone();
                        Box::pin(async move {
                            executed.fetch_add(1, Ordering::SeqCst);
                            Ok(())
                        })
                    })
                    .into(),
            ]
        }

        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }

        async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
            Ok(RecordPage::new(vec![
                Record::new("1", json!({"id": 1, "name": "One"})),
                Record::new("2", json!({"id": 2, "name": "Two"})),
            ]))
        }
    }

    let previewed = Arc::new(AtomicUsize::new(0));
    let executed = Arc::new(AtomicUsize::new(0));
    let items = BulkItems {
        previewed: previewed.clone(),
        executed: executed.clone(),
    };
    let runtime = LivecellRuntime::default();
    let r = items.clone();
    runtime
        .page("/bulk-items", move || ListPage::make(r.clone()))
        .unwrap();

    let mut list = runtime
        .test("/bulk-items", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let method = "$resource.action.purge_batch";
    let preview_method = format!("{method}.preview");

    // 第 1 步选 ["1"] 预览成功。
    list.set("field:$table.bulk-items.selected", json!(["1"]))
        .call(&preview_method, [])
        .await
        .unwrap();
    assert_eq!(previewed.load(Ordering::SeqCst), 1);
    assert_eq!(executed.load(Ordering::SeqCst), 0);

    // 篡改选区为 ["1", "2"] 后直接点确认：必须拒绝且清空预览态。
    list.set("field:$table.bulk-items.selected", json!(["1", "2"]))
        .call(method, [])
        .await
        .unwrap();
    assert_eq!(executed.load(Ordering::SeqCst), 0);

    // 即使再把选区改回 ["1"] 直接确认，也因预览态已清空而拒绝；必须重新预览后才能执行。
    list.set("field:$table.bulk-items.selected", json!(["1"]))
        .call(method, [])
        .await
        .unwrap();
    assert_eq!(executed.load(Ordering::SeqCst), 0);

    list.call(&preview_method, []).await.unwrap();
    list.call(method, []).await.unwrap();
    assert_eq!(previewed.load(Ordering::SeqCst), 2);
    assert_eq!(executed.load(Ordering::SeqCst), 1);
}
