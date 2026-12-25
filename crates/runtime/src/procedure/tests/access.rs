//! 入口属性的组合规则：列表任一满足、同一属性写两次都要满足、Policy 的 `NotFound` 一律 404。

use super::{Found, NoteTable, as_user, state};
use crate::procedure::{AppCtxProcedures, Id, mutation, query};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::to_bytes;
use kxed_core::{AppCtx, AppErr, StatusCode};

#[query(can = ["update", "view"])]
async fn access_update_or_view(_ctx: &AppCtx, note: Found<NoteTable>) -> Result<u64, AppErr> {
    Ok(note.0.id)
}

#[query(can = "view", can = "update")]
async fn access_view_and_update(_ctx: &AppCtx, note: Found<NoteTable>) -> Result<u64, AppErr> {
    Ok(note.0.id)
}

#[query(can = "purge")]
async fn access_purge(_ctx: &AppCtx, note: Found<NoteTable>) -> Result<u64, AppErr> {
    Ok(note.0.id)
}

#[query(can = ["purge", "update"])]
async fn access_purge_or_update(_ctx: &AppCtx, note: Found<NoteTable>) -> Result<u64, AppErr> {
    Ok(note.0.id)
}

#[mutation(permission = ["note.write", "note.read"])]
async fn access_either_permission(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[mutation(permission = "note.write", permission = "note.read")]
async fn access_both_permissions(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[mutation(role = "staff", role = "editor")]
async fn access_both_roles(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[mutation(role = "editor", permission = "note.read")]
async fn access_role_and_permission(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[tokio::test]
async fn idempotency_keys_with_colons_in_tenant_or_client_key_do_not_collide() {
    let state = state();
    let ctx_of = |who: kxed_core::Identity| {
        let request = kxed_core::RequestContext::new("test", state.clone());
        request.set_identity(std::sync::Arc::new(who)).unwrap();
        AppCtx::with_request(request)
    };
    let key_for = |tenant: Option<&str>, client_key: &str| {
        let mut who =
            kxed_core::Identity::new(kxed_core::GuardName::new("user").unwrap(), "kim", "bearer")
                .unwrap();
        if let Some(tenant) = tenant {
            who = who.with_tenant(tenant).unwrap();
        }
        let ctx = ctx_of(who);
        crate::procedure::auth::delegate::with_idempotency(
            Some(std::sync::Arc::from(client_key)),
            async move { crate::procedure::idempotency_key(&ctx).unwrap().unwrap() },
        )
    };
    let first = key_for(Some("a:b"), "k").await;
    let second = key_for(Some("a"), "b:user:3:kim:k").await;
    let third = key_for(None, "import-7:acme").await;
    let fourth = key_for(Some("acme"), "import-7").await;
    assert_ne!(first, second);
    assert_ne!(third, fourth);
}

async fn body(error: AppErr) -> (StatusCode, bytes::Bytes) {
    let response = error.into_response();
    let status = response.status();
    (
        status,
        to_bytes(response.into_body(), usize::MAX).await.unwrap(),
    )
}

#[tokio::test]
async fn a_can_list_passes_when_any_action_is_allowed() {
    let state = state();
    for user in ["ann", "sam"] {
        let result = as_user(&state, user)
            .call(access_update_or_view, Id::new(1))
            .await;
        assert_eq!(result.unwrap(), 1, "{user} may update or view");
    }
    let error = as_user(&state, "bob")
        .call(access_update_or_view, Id::new(1))
        .await
        .unwrap_err();
    assert_eq!(body(error).await, body(AppErr::not_found()).await);
}

#[tokio::test]
async fn can_written_twice_needs_both_actions() {
    let state = state();
    let ann = as_user(&state, "ann");
    assert_eq!(
        ann.call(access_view_and_update, Id::new(1)).await.unwrap(),
        1
    );
    let error = as_user(&state, "sam")
        .call(access_view_and_update, Id::new(1))
        .await
        .unwrap_err();
    assert_eq!(
        error.status(),
        StatusCode::FORBIDDEN,
        "sam passes view and fails update"
    );
}

#[tokio::test]
async fn a_denied_action_returns_403_when_view_is_allowed_and_404_otherwise() {
    let state = state();
    for user in ["ann", "sam"] {
        let error = as_user(&state, user)
            .call(access_purge, Id::new(1))
            .await
            .unwrap_err();
        assert_eq!(
            error.status(),
            StatusCode::FORBIDDEN,
            "{user} may view the note, so denied purge returns 403"
        );
    }
    let error = as_user(&state, "bob")
        .call(access_purge, Id::new(1))
        .await
        .unwrap_err();
    assert_eq!(
        body(error).await,
        body(AppErr::not_found()).await,
        "bob cannot view the note, so denied purge conceals existence as 404"
    );
}

#[tokio::test]
async fn a_denied_action_yields_to_an_allowed_one_in_the_same_list() {
    let state = state();
    let allowed = as_user(&state, "ann")
        .call(access_purge_or_update, Id::new(1))
        .await;
    assert_eq!(allowed.unwrap(), 1);
    let error = as_user(&state, "sam")
        .call(access_purge_or_update, Id::new(1))
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::FORBIDDEN);
}

#[test]
fn procedure_auth_registry_strictly_validates_missing_and_conflicting_decls() {
    use crate::procedure::{ProcedureAuthRegistry, find};
    use kxed_core::auth::RouteAuthDecl;

    let desc = find("access_either_permission")
        .expect("registered")
        .descriptor;
    let empty = ProcedureAuthRegistry::new();
    let errors = empty.validate_descriptors([desc]).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("missing RouteAuthDecl"));

    let mut reg = ProcedureAuthRegistry::new();
    reg.declare(
        "access_either_permission",
        RouteAuthDecl::Action("note.write".to_owned()),
    )
    .unwrap();
    assert!(reg.validate_descriptors([desc]).is_ok());

    let conflict = reg.declare_public("access_either_permission", "health");
    assert!(conflict.is_err());
}

#[tokio::test]
async fn permission_lists_pass_on_any_and_repeated_permissions_need_every_one() {
    let state = state();
    for user in ["ann", "sam", "kim"] {
        let result = as_user(&state, user)
            .call(access_either_permission, ())
            .await;
        assert!(result.is_ok(), "{user} holds one of the listed permissions");
    }
    let error = as_user(&state, "bob")
        .call(access_either_permission, ())
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::FORBIDDEN);

    for user in ["ann", "sam"] {
        let error = as_user(&state, user)
            .call(access_both_permissions, ())
            .await
            .unwrap_err();
        assert_eq!(
            error.status(),
            StatusCode::FORBIDDEN,
            "{user} holds only one"
        );
    }
    let kim = as_user(&state, "kim");
    assert!(kim.call(access_both_permissions, ()).await.is_ok());
}

#[tokio::test]
async fn repeated_roles_and_a_role_with_a_permission_need_every_group() {
    let state = state();
    let kim = as_user(&state, "kim");
    assert!(kim.call(access_both_roles, ()).await.is_ok());
    assert!(kim.call(access_role_and_permission, ()).await.is_ok());
    for (user, procedure_name) in [
        ("sam", "access_both_roles"),
        ("sam", "access_role_and_permission"),
        ("ann", "access_role_and_permission"),
    ] {
        let ctx = as_user(&state, user);
        let error = match procedure_name {
            "access_both_roles" => ctx.call(access_both_roles, ()).await.unwrap_err(),
            _ => ctx.call(access_role_and_permission, ()).await.unwrap_err(),
        };
        assert_eq!(
            error.status(),
            StatusCode::FORBIDDEN,
            "{user} fails {procedure_name}"
        );
    }
}
