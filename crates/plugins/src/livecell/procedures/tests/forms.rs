use super::*;
use kxed_runtime::procedure::AppCtxProcedures;

#[tokio::test]
async fn form_strings_are_converted_before_the_procedure_runs() {
    let fixture = fixture().await;
    let title = "工".repeat(30);
    let output = fixture
        .runner
        .call(
            &viewer("ann"),
            "lc.tickets.edit",
            json!({"title": title, "priority": "3"}),
        )
        .await
        .unwrap();
    assert_eq!(output, json!(3));
    assert!(edited(&title));
    fixture.finish().await;
}

#[tokio::test]
async fn livecell_and_app_ctx_report_the_same_violations() {
    let fixture = fixture().await;
    let input = json!({"title": "", "priority": "9"});
    let live = fixture
        .runner
        .validate(&viewer("ann"), "lc.tickets.edit", input.clone())
        .await
        .unwrap_err();
    assert_eq!(live.kind(), LiveErrorKind::Invalid);
    let request = RequestContext::new("request", fixture.state.clone());
    request
        .set_identity(Arc::new(Identity::new(guard(), "ann", "s").unwrap()))
        .unwrap();
    let edit: Edit = serde_json::from_value(json!({"title": "", "priority": 9})).unwrap();
    let direct = AppCtx::with_request(request)
        .call(edit_ticket, edit)
        .await
        .unwrap_err();
    let mut expected = kxed_livecell::FieldErrors::new();
    for (field, message) in direct.field_errors() {
        expected
            .entry(field.clone())
            .or_default()
            .push(message.clone());
    }
    assert_eq!(live.fields(), &expected);
    assert_eq!(
        live.fields().keys().collect::<Vec<_>>(),
        ["priority", "title"]
    );
    let called = fixture
        .runner
        .call(&viewer("ann"), "lc.tickets.edit", input)
        .await
        .unwrap_err();
    assert_eq!(called.fields(), &expected);
    assert!(!edited(""), "validation failures never run the body");
    fixture.finish().await;
}

#[tokio::test]
async fn validating_a_partly_filled_form_reports_fields_instead_of_a_decode_failure() {
    let fixture = fixture().await;
    let error = fixture
        .runner
        .validate(&viewer("ann"), "lc.tickets.edit", json!({"title": ""}))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Invalid);
    assert_eq!(error.fields().keys().collect::<Vec<_>>(), ["title"]);
    fixture
        .runner
        .validate(&viewer("ann"), "lc.tickets.edit", json!({"title": "ok"}))
        .await
        .unwrap();
    fixture.finish().await;
}

#[tokio::test]
async fn a_type_violation_and_a_garde_violation_arrive_together_on_both_paths() {
    let fixture = fixture().await;
    let input = json!({"title": "", "priority": "high"});
    let validated = fixture
        .runner
        .validate(&viewer("ann"), "lc.tickets.edit", input.clone())
        .await
        .unwrap_err();
    assert_eq!(
        validated.fields().keys().collect::<Vec<_>>(),
        ["priority", "title"]
    );
    assert_eq!(validated.fields()["priority"], ["Enter a whole number."]);
    let called = fixture
        .runner
        .call(&viewer("ann"), "lc.tickets.edit", input)
        .await
        .unwrap_err();
    assert_eq!(called.fields(), validated.fields());
    assert!(!edited(""), "type violations never run the body");
    let anonymous = fixture
        .runner
        .validate(
            &Viewer::anonymous(),
            "lc.tickets.edit",
            json!({"priority": "high"}),
        )
        .await
        .unwrap_err();
    assert!(
        anonymous.fields().is_empty(),
        "no field details before authorization"
    );
    fixture.finish().await;
}
