use super::{as_user, state};
use crate::procedure::{
    mutation, query, AppCtxProcedures, CallRequest, Capabilities, Origin, Procedure,
    ProcedureGovernance, ProcedureLayers, ProcedureRisk, Session, WireOutput,
};
use kxed_core::{AppCtx, AppErr};
use serde_json::{json, Value};

#[query(name = "gov.inspect", public, group = "billing", risk = "low")]
async fn inspect_billing(ctx: &AppCtx) -> Result<Value, AppErr> {
    Ok(json!({
        "dry_run": ctx.is_dry_run(),
        "expected_version": ctx.expected_version(),
    }))
}

#[mutation(
    name = "gov.refund_preview",
    public,
    group = "billing",
    risk = "high",
    dry_run
)]
async fn refund_preview(ctx: &AppCtx) -> Result<Value, AppErr> {
    let nested = ctx.call(inspect_billing, ()).await?;
    Ok(json!({
        "dry_run": ctx.is_dry_run(),
        "expected_version": ctx.expected_version(),
        "nested": nested,
    }))
}

#[mutation(
    name = "gov.medium_action",
    public,
    group = "ops",
    risk = "medium",
    supports_dry_run
)]
async fn medium_action(_ctx: &AppCtx) -> Result<bool, AppErr> {
    Ok(true)
}

#[query(name = "gov.default_meta", public)]
async fn default_meta(_ctx: &AppCtx) -> Result<bool, AppErr> {
    Ok(true)
}

#[test]
fn procedure_macro_records_governance_metadata_with_safe_defaults() {
    assert_eq!(
        default_meta::descriptor().governance,
        ProcedureGovernance::DEFAULT
    );
    assert_eq!(
        inspect_billing::descriptor().governance,
        ProcedureGovernance {
            group: Some("billing"),
            risk: ProcedureRisk::Low,
            supports_dry_run: false,
        }
    );
    assert_eq!(
        refund_preview::descriptor().governance,
        ProcedureGovernance {
            group: Some("billing"),
            risk: ProcedureRisk::High,
            supports_dry_run: true,
        }
    );
    assert_eq!(
        medium_action::descriptor().governance,
        ProcedureGovernance {
            group: Some("ops"),
            risk: ProcedureRisk::Medium,
            supports_dry_run: true,
        }
    );

    let view = refund_preview::descriptor().public_view(None::<&ProcedureLayers>);
    assert_eq!(
        view["governance"],
        json!({
            "group": "billing",
            "risk": "high",
            "supports_dry_run": true,
        })
    );
}

#[tokio::test]
async fn session_call_propagates_dry_run_and_expected_version_into_nested_calls() {
    let state = state();
    let ann = as_user(&state, "ann");
    let session = Session::open(
        ann.clone(),
        Origin::Remote { client_ip: None },
        None,
        Capabilities::MCP,
    )
    .unwrap();

    let preview = session
        .call(
            CallRequest::new("gov.refund_preview", Value::Null)
                .with_dry_run(true)
                .with_expected_version(Some(7)),
        )
        .await
        .unwrap();
    let WireOutput::Value(payload) = preview else {
        panic!("expected value output");
    };
    assert_eq!(
        payload,
        json!({
            "dry_run": true,
            "expected_version": 7,
            "nested": {
                "dry_run": true,
                "expected_version": 7,
            },
        })
    );

    let live = session
        .call(CallRequest::new("gov.refund_preview", Value::Null))
        .await
        .unwrap();
    let WireOutput::Value(payload) = live else {
        panic!("expected value output");
    };
    assert_eq!(payload["dry_run"], false);
    assert_eq!(payload["expected_version"], Value::Null);
    assert!(!ann.is_dry_run());
    assert_eq!(ann.expected_version(), None);
}
