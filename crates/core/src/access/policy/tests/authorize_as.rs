//! 代某个身份判定：Task 与 Resident 没有请求身份，用发起方的身份走同一套 Policy 与 before 规则。

use super::super::{Decision, PolicyRegistry};
use super::{not_found, posts, Draft, Staff, HIDDEN, OTHERS, OWN};
use crate::access::{GuardAccessRegistry, SharedGuardAccess};
use crate::plugin::AppState;
use crate::testing::UNTESTED_DEADLINE;
use crate::{AppCtx, AppErr, GuardName, Identity, StatusCode, TaskIdentity};
use axum::response::IntoResponse;

fn task(policies: PolicyRegistry) -> AppCtx {
    let state = AppState::default();
    let mut access = GuardAccessRegistry::new();
    let source = SharedGuardAccess::new(Staff);
    assert!(access.register(user(), source, UNTESTED_DEADLINE));
    state.insert("test", access).unwrap();
    state.insert("test", policies).unwrap();
    AppCtx::new(state)
}

fn user() -> GuardName {
    GuardName::new("user").unwrap()
}

fn initiator(subject: &str) -> Identity {
    Identity::new(user(), subject, "session").unwrap()
}

fn send<T: Send>(value: T) -> T {
    value
}

#[tokio::test]
async fn a_context_without_a_request_decides_for_the_given_identity() {
    let ctx = task(posts());
    let author = initiator("7");
    send(ctx.authorize_as(&author, "update", &OWN))
        .await
        .unwrap();
    assert_eq!(
        ctx.authorize_as(&author, "update", &OTHERS)
            .await
            .unwrap_err(),
        AppErr::forbidden()
    );
    assert_eq!(
        ctx.authorize_as(&author, "view", &HIDDEN)
            .await
            .unwrap_err(),
        not_found()
    );
    assert!(send(ctx.can_as(&author, "update", &OWN)).await.unwrap());
    assert!(!ctx.can_as(&initiator("8"), "update", &OWN).await.unwrap());
    assert_eq!(
        send(ctx.inspect_as(&author, "view", &HIDDEN))
            .await
            .unwrap(),
        Decision::NotFound
    );
    assert_eq!(
        ctx.authorize("update", &OWN).await.unwrap_err(),
        AppErr::unauthorized(),
        "authorize still reads the request identity, which a Task does not have"
    );
}

/// 发起方把身份写进 Task payload，Task 读回的身份得到与请求内相同的判定。
#[tokio::test]
async fn an_identity_read_back_from_a_task_payload_gets_the_same_decisions() {
    let ctx = task(posts());
    let requester = initiator("7")
        .with_metadata([("plan", "pro")])
        .unwrap()
        .with_auth_session("session-token")
        .unwrap();
    let payload = serde_json::to_vec(&requester.for_task()).unwrap();
    let restored: TaskIdentity =
        crate::__private::decode_framework_payload(|| serde_json::from_slice(&payload)).unwrap();
    assert_eq!(restored.metadata("plan"), Some("pro"));
    for (action, resource) in [("update", &OWN), ("update", &OTHERS), ("view", &HIDDEN)] {
        assert_eq!(
            ctx.inspect_as(&restored, action, resource).await.unwrap(),
            ctx.inspect_as(&requester, action, resource).await.unwrap(),
            "{action}"
        );
    }
}

#[tokio::test]
async fn deciding_for_an_identity_keeps_before_gates_outages_and_missing_policies() {
    let mut registry = posts();
    registry.before(|_, grants| grants.has_role("super-admin").then_some(Decision::Allow));
    let ctx = task(registry);
    ctx.authorize_as(&initiator("9"), "update", &OTHERS)
        .await
        .unwrap();

    let outage = ctx
        .authorize_as(&initiator("5"), "view", &OWN)
        .await
        .unwrap_err();
    assert_eq!(outage, AppErr::authorization_unavailable());
    assert_eq!(
        ctx.can_as(&initiator("7"), "export", &OWN)
            .await
            .unwrap_err(),
        AppErr::authorization_unavailable()
    );

    let missing = ctx
        .authorize_as(&initiator("7"), "view", &Draft)
        .await
        .unwrap_err();
    assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(missing.code(), Some("policy_not_registered"));
}

/// 隐藏对象的 404 是固定的 JSON，不带资源名与对象 ID，handler 的找不到分支返回同一个 `AppErr` 就逐字节相同。
#[tokio::test]
async fn a_hidden_object_answers_with_the_fixed_not_found_body() {
    let ctx = task(posts());
    let hidden = ctx
        .authorize_as(&initiator("7"), "view", &HIDDEN)
        .await
        .unwrap_err()
        .into_response();
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let content_type = hidden.headers().get(axum::http::header::CONTENT_TYPE);
    assert_eq!(content_type.unwrap(), "application/json");
    let body = axum::body::to_bytes(hidden.into_body(), 1_024)
        .await
        .unwrap();
    assert_eq!(
        &body[..],
        br#"{"error":"not_found","message":"not found","status":404}"#
    );
}
