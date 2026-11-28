//! 有认证存储时，页面 viewer 必须经存储核对换成身份：无会话的 viewer（JWT guard）调用 procedure 被拒，组件回调的审计操作者取自核对后的身份，凭据失效时不回落为 viewer 自报的用户。

use super::{edited, fixture, viewer};
use crate::livecell::app_ctx::LivecellAppCtx;
use crate::livecell::procedures::HostProcedures;
use kxed_core::audit::{current_actor, Actor};
use kxed_core::{AppCtx, StatusCode};
use kxed_livecell::{LiveError, LiveErrorKind, LivecellRuntime, ProcedureRunner, Viewer};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[tokio::test]
async fn a_viewer_without_a_session_is_refused_without_reading_the_store() {
    let fixture = fixture().await;
    let resolved = fixture.resolved.load(Ordering::SeqCst);
    let unverified = Viewer::authenticated("ann").with_guard("user");
    let error = fixture
        .runner
        .call(
            &unverified,
            "lc.tickets.edit",
            json!({"title": "unverified", "priority": 1}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Forbidden);
    assert_eq!(original_code(&error).as_deref(), Some("unauthorized"));
    assert!(!edited("unverified"), "the body ran on a forged identity");
    assert_eq!(fixture.resolved.load(Ordering::SeqCst), resolved);
    let checked = fixture
        .runner
        .call(
            &viewer("ann"),
            "lc.tickets.edit",
            json!({"title": "checked", "priority": 1}),
        )
        .await;
    assert!(checked.is_ok(), "{checked:?}");
    fixture.finish().await;
}

/// 页面上 401 与 403 同是 `Forbidden`，原始 code 留在 source 里。
fn original_code(error: &LiveError) -> Option<String> {
    std::error::Error::source(error).map(ToString::to_string)
}

#[tokio::test]
async fn an_unavailable_authentication_store_answers_503_instead_of_a_refusal() {
    let fixture = fixture().await;
    fixture.unavailable.store(true, Ordering::SeqCst);
    let error = fixture
        .runner
        .call(
            &viewer("ann"),
            "lc.tickets.edit",
            json!({"title": "store-down", "priority": 1}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Unavailable);
    assert_eq!(
        StatusCode::SERVICE_UNAVAILABLE,
        crate::livecell::error_response::live_status(&error)
    );
    assert_eq!(
        original_code(&error).as_deref(),
        Some("authentication_unavailable")
    );
    assert!(!edited("store-down"), "the body ran without an identity");
    fixture.unavailable.store(false, Ordering::SeqCst);
    let recovered = fixture
        .runner
        .call(
            &viewer("ann"),
            "lc.tickets.edit",
            json!({"title": "store-back", "priority": 1}),
        )
        .await;
    assert!(recovered.is_ok(), "{recovered:?}");
    fixture.finish().await;
}

#[tokio::test]
async fn the_audit_operator_is_anonymous_while_the_authentication_store_is_unavailable() {
    let fixture = fixture().await;
    let app = LivecellAppCtx::default();
    app.install(AppCtx::new(fixture.state.clone()));
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(HostProcedures::new(app))));
    let operator = |viewer: Viewer| {
        let runtime = runtime.clone();
        async move {
            crate::livecell::assembly::as_viewer(&runtime, &viewer, async { current_actor() }).await
        }
    };
    fixture.unavailable.store(true, Ordering::SeqCst);
    let down = operator(viewer("ann")).await;
    assert_eq!(down, Actor::anonymous("user").unwrap());
    assert_ne!(down, Actor::new("user", "ann").unwrap());
    assert_ne!(down, Actor::system());
    fixture.unavailable.store(false, Ordering::SeqCst);
    assert_eq!(
        operator(viewer("ann")).await,
        Actor::new("user", "ann").unwrap()
    );
    fixture.finish().await;
}

#[tokio::test]
async fn the_audit_operator_comes_from_the_checked_identity() {
    let fixture = fixture().await;
    let app = LivecellAppCtx::default();
    app.install(AppCtx::new(fixture.state.clone()));
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(HostProcedures::new(app))));
    let operator = |viewer: Viewer| {
        let runtime = runtime.clone();
        async move {
            crate::livecell::assembly::as_viewer(&runtime, &viewer, async { current_actor() }).await
        }
    };
    assert_eq!(
        operator(viewer("ann")).await,
        Actor::new("user", "ann").unwrap()
    );
    fixture
        .revoked
        .lock()
        .unwrap()
        .insert("ann-session".to_owned());
    let revoked = operator(viewer("ann")).await;
    assert_eq!(revoked, Actor::anonymous("user").unwrap());
    let forged = operator(Viewer::authenticated("root").with_guard("user")).await;
    assert_eq!(forged, Actor::anonymous("user").unwrap());
    assert_ne!(forged, Actor::system());
    fixture.finish().await;
}
