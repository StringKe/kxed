use super::{Found, Note, NoteTable, anonymous, as_user, state};
use crate::procedure::{
    AppCtxProcedures, Caller, Id, Procedure, WireOutput, WithId, execute, find, mutation, query,
};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::to_bytes;
use kxed_core::{AppCtx, AppErr, StatusCode};

#[derive(serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
struct Rename {
    #[garde(length(chars, min = 1, max = 8))]
    title: String,
}

#[query]
async fn whoami(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[query(public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[query(can = "view")]
async fn note_owner(_ctx: &AppCtx, note: Found<NoteTable>) -> Result<String, AppErr> {
    Ok(note.0.owner.to_owned())
}

#[mutation(can = "update")]
async fn rename_note(
    _ctx: &AppCtx,
    note: Found<NoteTable>,
    input: Rename,
) -> Result<String, AppErr> {
    Ok(format!("{}:{}", note.0.id, input.title))
}

#[mutation(permission = "note.write", role = ["staff", "editor"])]
async fn publish(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[mutation(internal)]
async fn sweep(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(3)
}

#[mutation(permission = "note.write")]
async fn rename_via_call(ctx: &AppCtx, input: WithId<u64, Rename>) -> Result<String, AppErr> {
    let (id, rename) = input.into_parts();
    ctx.call(rename_note, WithId::new(id, rename)).await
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
async fn anonymous_callers_are_rejected_unless_the_procedure_is_public() {
    let state = state();
    let error = anonymous(&state).call(whoami, ()).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous(&state).call(ping, ()).await.unwrap(), "pong");
    assert_eq!(
        as_user(&state, "ann").call(whoami, ()).await.unwrap(),
        "ann"
    );
}

#[tokio::test]
async fn a_refused_record_reads_exactly_like_a_missing_one() {
    let state = state();
    let bob = as_user(&state, "bob");
    let refused = bob.call(note_owner, Id::new(1)).await.unwrap_err();
    let missing = bob.call(note_owner, Id::new(99)).await.unwrap_err();
    assert_eq!(body(refused).await, body(missing).await);
    assert_eq!(body(AppErr::not_found()).await.0, StatusCode::NOT_FOUND);

    let sam = as_user(&state, "sam");
    assert_eq!(sam.call(note_owner, Id::new(1)).await.unwrap(), "ann");
    let forbidden = sam
        .call(rename_note, WithId::new(1, Rename { title: "x".into() }))
        .await
        .unwrap_err();
    assert_eq!(
        forbidden.status(),
        StatusCode::FORBIDDEN,
        "sam may view, so the refusal is not hidden"
    );
}

#[tokio::test]
async fn invalid_input_reports_the_rule_and_its_parameters_after_authorization() {
    let state = state();
    let ann = as_user(&state, "ann");
    let long = Rename {
        title: "名字超过了八个字符的标题".into(),
    };
    let error = ann
        .call(rename_note, WithId::new(1, long))
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let violation = &error.violations()[0];
    assert_eq!(
        (violation.field(), violation.rule()),
        ("title", "length_max")
    );
    let params: std::collections::HashMap<_, _> = violation.params().collect();
    assert_eq!(params.get("max").copied(), Some("8"));
    let chinese = Rename {
        title: "八个中文字符标题".into(),
    };
    assert_eq!(
        ann.call(rename_note, WithId::new(1, chinese))
            .await
            .unwrap(),
        "1:八个中文字符标题"
    );

    let guest = anonymous(&state);
    let refused = guest
        .call(
            rename_note,
            WithId::new(
                1,
                Rename {
                    title: String::new(),
                },
            ),
        )
        .await;
    assert_eq!(refused.unwrap_err().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn role_and_permission_groups_all_have_to_match() {
    let state = state();
    let error = as_user(&state, "ann").call(publish, ()).await.unwrap_err();
    assert_eq!(
        error.status(),
        StatusCode::FORBIDDEN,
        "ann has the permission but no listed role"
    );
    let error = as_user(&state, "sam").call(publish, ()).await.unwrap_err();
    assert_eq!(
        error.status(),
        StatusCode::FORBIDDEN,
        "sam has the role but not the permission"
    );
}

#[tokio::test]
async fn internal_procedures_are_hidden_from_external_callers_and_open_to_the_system() {
    let state = state();
    let ann = as_user(&state, "ann");
    let hidden = execute::<sweep>(&ann, Caller::remote(None), ())
        .await
        .unwrap_err();
    assert_eq!(body(hidden).await, body(AppErr::not_found()).await);
    assert_eq!(ann.call(sweep, ()).await.unwrap(), 3);
    assert_eq!(
        AppCtx::new(state.clone())
            .system()
            .call(sweep, ())
            .await
            .unwrap(),
        3
    );
    let error = AppCtx::new(state)
        .system()
        .call(whoami, ())
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_nested_call_runs_the_callee_checks_with_the_same_caller() {
    let state = state();
    let ann = as_user(&state, "ann");
    let renamed = ann
        .call(
            rename_via_call,
            WithId::new(1, Rename { title: "ok".into() }),
        )
        .await;
    assert_eq!(renamed.unwrap(), "1:ok");
    let refused = ann
        .call(
            rename_via_call,
            WithId::new(2, Rename { title: "ok".into() }),
        )
        .await;
    assert_eq!(refused.unwrap_err().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_json_entry_decodes_ids_and_flat_fields() {
    let state = state();
    let ann = as_user(&state, "ann");
    let registration = find("rename_note").expect("registered");
    let input = serde_json::json!({ "id": 1, "title": "json" });
    let output = (registration.call)(ann.clone(), Caller::remote(None), input)
        .await
        .unwrap();
    assert!(matches!(output, WireOutput::Value(value) if value == "1:json"));
    let unknown = serde_json::json!({ "id": 1, "title": "json", "extra": true });
    let error = (registration.call)(ann.clone(), Caller::remote(None), unknown)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    let ping_procedure = find("ping").unwrap();
    for empty in [serde_json::json!(null), serde_json::json!({})] {
        assert!(
            (ping_procedure.call)(ann.clone(), Caller::remote(None), empty)
                .await
                .is_ok()
        );
    }
    let _ = (Note { id: 0, owner: "" }, whoami::descriptor());
}
