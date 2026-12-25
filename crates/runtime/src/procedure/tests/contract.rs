use super::{anonymous, as_user, state};
use crate::procedure::{
    AUTH_PASSWORD_CONFIRMATION_REQUIRED, AppCtxProcedures, CallMeta, CallRequest, Caller,
    Capabilities, Origin, ProcedureLayers, RecentAuthVerifier, Session, error_code, error_codes,
    execute, find, mutation, query, validate_error_codes, verify_recent_auth,
};
use kxed_core::{AppCtx, AppErr, Identity, StatusCode};
use std::sync::Arc;
use std::time::Duration;

error_code!(pub SEAT_TAKEN = "seat_taken", 409, "someone else holds the seat");

#[mutation(recent_auth = "15m", errors = [SEAT_TAKEN])]
async fn close_account(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Err(SEAT_TAKEN.err("taken"))
}

#[mutation(idempotent)]
async fn set_nickname(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query]
async fn nickname(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

struct OnlyToken;

impl RecentAuthVerifier for OnlyToken {
    fn verify(
        &self,
        _ctx: &AppCtx,
        _who: &Identity,
        confirmation: Option<&str>,
        max_age: Duration,
    ) -> Result<(), AppErr> {
        assert_eq!(max_age, Duration::from_secs(900));
        match confirmation {
            Some("fresh") => Ok(()),
            _ => Err(AUTH_PASSWORD_CONFIRMATION_REQUIRED.err("password confirmation is required")),
        }
    }
}

fn confirmed(token: Option<&str>) -> Caller {
    Caller::remote(None).with_meta(CallMeta {
        confirmation: token.map(Into::into),
        ..CallMeta::default()
    })
}

#[tokio::test]
async fn recent_auth_gates_external_callers_and_trusts_in_process_calls() {
    let state = state();
    state
        .insert("test", Arc::new(OnlyToken) as Arc<dyn RecentAuthVerifier>)
        .unwrap();
    let ann = as_user(&state, "ann");
    let stale = execute::<close_account>(&ann, confirmed(None), ())
        .await
        .unwrap_err();
    assert_eq!(stale.status(), StatusCode::FORBIDDEN);
    assert_eq!(stale.code(), Some("auth_password_confirmation_required"));
    let fresh = execute::<close_account>(&ann, confirmed(Some("fresh")), ())
        .await
        .unwrap_err();
    assert_eq!(
        (fresh.status(), fresh.code()),
        (StatusCode::CONFLICT, Some("seat_taken"))
    );
    let nested = ann.call(close_account, ()).await.unwrap_err();
    assert_eq!(
        nested.code(),
        Some("seat_taken"),
        "in-process calls skip entry checks"
    );
}

#[tokio::test]
async fn recent_auth_without_a_verifier_is_a_wiring_error() {
    let state = state();
    let ann = as_user(&state, "ann");
    let error = execute::<close_account>(&ann, confirmed(Some("fresh")), ())
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        verify_recent_auth(false)
            .unwrap_err()
            .contains("close_account")
    );
    assert_eq!(verify_recent_auth(true), Ok(()));
}

#[test]
fn the_public_view_carries_idempotency_recent_auth_and_declared_errors() {
    let view = |name: &str| {
        find(name)
            .unwrap()
            .descriptor
            .public_view(None::<&ProcedureLayers>)
    };
    let close = view("close_account");
    assert_eq!(close["recent_auth"], 900);
    assert_eq!(close["errors"], serde_json::json!(["seat_taken"]));
    assert_eq!(close["idempotent"], false);
    assert_eq!(view("set_nickname")["idempotent"], true);
    assert_eq!(view("nickname")["idempotent"], true);
    assert!(
        error_codes()
            .iter()
            .any(|code| code.code == "seat_taken" && code.status == 409)
    );
    assert_eq!(validate_error_codes(), Ok(()));
}

#[tokio::test]
async fn reject_decode_error_runs_full_admission_including_recent_auth() {
    let state = state();
    state
        .insert("test", Arc::new(OnlyToken) as Arc<dyn RecentAuthVerifier>)
        .unwrap();
    let bad_decode = AppErr::bad_request("malformed protobuf").with_code("invalid_json");

    let anon = Session::open(
        anonymous(&state),
        Origin::Remote { client_ip: None },
        None,
        Capabilities::GRPC,
    )
    .unwrap();
    let unauth = anon
        .reject_decode_error(
            CallRequest::new("close_account", serde_json::Value::Null),
            bad_decode.clone(),
        )
        .await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let authed = Session::open(
        as_user(&state, "ann"),
        Origin::Remote { client_ip: None },
        None,
        Capabilities::GRPC,
    )
    .unwrap();
    let stale = authed
        .reject_decode_error(
            CallRequest::new("close_account", serde_json::Value::Null),
            bad_decode.clone(),
        )
        .await;
    assert_eq!(stale.status(), StatusCode::FORBIDDEN);
    assert_eq!(stale.code(), Some("auth_password_confirmation_required"));

    let fresh = authed
        .reject_decode_error(
            CallRequest::new("close_account", serde_json::Value::Null).with_meta(CallMeta {
                confirmation: Some("fresh".into()),
                ..CallMeta::default()
            }),
            bad_decode,
        )
        .await;
    assert_eq!(fresh.status(), StatusCode::BAD_REQUEST);
    assert_eq!(fresh.code(), Some("invalid_json"));
}
