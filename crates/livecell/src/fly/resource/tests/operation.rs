use crate::fly::audit::{AuditActorId, AuditStamp, RecordAudit};
use crate::fly::resource::{
    ActionScope, ActionTarget, OperationAction, OperationAuditEvent, OperationOutcome,
    OperationPreview, OperationRequest, ResourceError, ResourceErrorKind,
    field_errors_to_resource_error,
};
use crate::live::EventCtx;
use crate::sdui::{FieldErrors, Viewer, modal_field};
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
    assert_eq!(op.resource_action().name(), "post_ledger");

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

    // 二次确认后执行并触发 Actor 审计与成功 Toast。
    let mut ctx = EventCtx::new(&finance);
    let second = op
        .execute_in_event(
            &OperationRequest::record(finance.clone(), 7, json!({}))
                .idempotency_key("idem-42")
                .confirmed()
                .confirm_token("tok-1"),
            &mut ctx,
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
    let output = ctx.into_output();
    assert_eq!(output.notifications.len(), 1);
    assert_eq!(output.notifications[0].level, "success");
    assert_eq!(output.notifications[0].message, "Posted");
}

#[tokio::test]
async fn operation_action_maps_field_errors_and_supports_page_and_bulk_scopes() {
    let viewer = Viewer::authenticated("ops-1");
    let page_op = OperationAction::<u64>::page("reconcile").handler(|_| {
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

    let mut ctx = EventCtx::new(&viewer);
    let modal_key = "$resource.action.reconcile";
    let outcome = page_op
        .execute_in_event(
            &OperationRequest::page(viewer.clone(), json!({})).modal_key(modal_key),
            &mut ctx,
        )
        .await;
    assert!(matches!(
        outcome,
        OperationOutcome::Failed(e) if e.kind() == ResourceErrorKind::Invalid
    ));
    let output = ctx.into_output();
    assert_eq!(
        output
            .validation_errors
            .get(&modal_field(modal_key, "amount")),
        Some(&vec!["must be positive".to_string()])
    );
    assert_eq!(output.notifications.len(), 1);
    assert_eq!(output.notifications[0].level, "warning");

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

#[tokio::test]
async fn operation_preview_writes_confirm_state_and_completes_on_second_call() {
    let executed = Arc::new(AtomicUsize::new(0));
    let count = executed.clone();
    let op = OperationAction::<u64>::record("void_invoice")
        .success_notification("Voided")
        .preview(|_| {
            Box::pin(async {
                Ok(OperationPreview::new("将作废 1 张发票")
                    .affected_count(1)
                    .detail("不可撤销")
                    .confirm_token("tok-void-1"))
            })
        })
        .handler(move |ctx| {
            let count = count.clone();
            Box::pin(async move {
                assert_eq!(ctx.confirm_token(), Some("tok-void-1"));
                count.fetch_add(1, Ordering::Relaxed);
                Ok(())
            })
        });

    let viewer = Viewer::authenticated("ops");
    let mut first_ctx = EventCtx::new(&viewer);
    let first = op
        .execute_in_event(
            &OperationRequest::record(viewer.clone(), 9, json!({})),
            &mut first_ctx,
        )
        .await;
    assert!(matches!(first, OperationOutcome::NeedsConfirmation(_)));
    assert_eq!(executed.load(Ordering::Relaxed), 0);
    let writes = first_ctx.take_field_writes();
    let confirm_path = op.confirm_state_path(None);
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, confirm_path);
    assert_eq!(writes[0].1["pending"], json!(true));
    assert_eq!(writes[0].1["confirm_token"], json!("tok-void-1"));
    assert_eq!(writes[0].1["summary"], json!("将作废 1 张发票"));
    let first_out = first_ctx.into_output();
    assert_eq!(first_out.notifications.len(), 1);
    assert_eq!(first_out.notifications[0].level, "info");
    assert!(
        first_out.notifications[0]
            .message
            .contains("将作废 1 张发票")
    );
    assert_eq!(first_out.dispatches.len(), 1);
    assert_eq!(first_out.dispatches[0].name, "$operation.confirm");

    // 二次携带 field_store 里的确认态与 confirm_token 自动放行并清空确认态。
    let mut second_ctx = EventCtx::new(&viewer);
    second_ctx.set_fields(Some((
        Arc::new(json!({
            "$operation": {
                "void_invoice": {
                    "confirm": writes[0].1.clone()
                }
            }
        })),
        Arc::new(Default::default()),
    )));
    let second = op
        .execute_in_event(
            &OperationRequest::record(viewer.clone(), 9, json!({"confirm_token": "tok-void-1"})),
            &mut second_ctx,
        )
        .await;
    assert_eq!(second, OperationOutcome::Succeeded);
    assert_eq!(executed.load(Ordering::Relaxed), 1);
    let cleared = second_ctx.take_field_writes();
    assert_eq!(cleared, vec![(confirm_path, serde_json::Value::Null)]);
    let second_out = second_ctx.into_output();
    assert_eq!(second_out.notifications[0].level, "success");
}
