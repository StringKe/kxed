//! 弹窗字段按所属记录显隐：提交与渲染读同一条服务端记录，填的值不丢、必填不跳过，客户端改不了判断依据。

use super::super::*;
use super::support::{MockContract, MockRunner, action_event};
use crate::sdui::{ClosureCtx, EventCtx, TextInput, Viewer, modal_field, modal_scope};
use serde_json::{Value, json};
use std::sync::Arc;

fn secret_field() -> TextInput {
    TextInput::make("token")
        .required()
        .visible(|ctx: &ClosureCtx<'_>| {
            ctx.record().and_then(|record| record.get("can_manage")) == Some(&json!(true))
        })
}

fn modal_action(name: &str) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record)
        .configure(|a| a.modal_schema(Schema::new().component(secret_field())))
}

async fn state_with(contract: &MockContract, runner: &MockRunner) -> ActionState {
    let mut state = ActionState::for_list(vec![
        modal_action("switch"),
        ResourceAction::new("edit", ActionScope::Record).quick_edit((secret_field(),)),
        modal_action("call").run("items.switch"),
    ]);
    state
        .refresh_rows(
            contract,
            &Viewer::anonymous(),
            Some(runner),
            ["1", "2"].map(String::from),
        )
        .await
        .unwrap();
    state.set_record_values([
        (String::from("1"), json!({"id": 1, "can_manage": true})),
        (String::from("2"), json!({"id": 2, "can_manage": false})),
    ]);
    state
}

async fn submit(
    state: &mut ActionState,
    contract: &MockContract,
    runner: &Arc<MockRunner>,
    (name, id): (&str, &str),
    fields: Value,
) -> (Option<bool>, crate::live::EventOutput) {
    let viewer = Viewer::anonymous();
    let key = state.action_key(name, Some(id));
    let mut ctx = EventCtx::new(&viewer).with_runner(Some(runner.clone()));
    ctx.set_fields(Some((
        Arc::new(json!({ modal_scope(&key): fields })),
        Arc::new(Default::default()),
    )));
    let event = action_event(state.method_for(name), vec![json!(id)]);
    let done = state.dispatch(contract, &event, &mut ctx, None).await;
    (done, ctx.into_output())
}

#[tokio::test]
async fn a_field_shown_for_the_record_is_validated_and_submitted() {
    let contract = MockContract::default();
    let runner = Arc::new(MockRunner {
        admitted: vec![json!(1), json!(2)],
        ..MockRunner::default()
    });
    let mut state = state_with(&contract, &runner).await;
    for name in ["switch", "edit", "call"] {
        let (done, output) = submit(
            &mut state,
            &contract,
            &runner,
            (name, "1"),
            json!({"token": ""}),
        )
        .await;
        assert_eq!(done, Some(false), "{name}");
        let path = modal_field(&state.action_key(name, Some("1")), "token");
        assert!(output.validation_errors.contains_key(&path), "{name}");

        let filled = json!({"token": "s3cret"});
        let (done, _) = submit(&mut state, &contract, &runner, (name, "1"), filled).await;
        assert_eq!(done, Some(true), "{name}");
    }
    let calls = contract.take_calls();
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| call.2 == json!({"token": "s3cret"}))
    );
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [(
            String::from("items.switch"),
            json!({"id": 1, "token": "s3cret"})
        )]
    );
}

#[tokio::test]
async fn a_field_hidden_for_the_record_is_dropped_even_when_the_client_forges_it() {
    let contract = MockContract::default();
    let runner = Arc::new(MockRunner::default());
    let mut state = state_with(&contract, &runner).await;
    let forged = json!({"token": "forged", "can_manage": true});
    for name in ["switch", "edit"] {
        let (done, _) = submit(&mut state, &contract, &runner, (name, "2"), forged.clone()).await;
        assert_eq!(done, Some(true), "{name}");
    }
    for call in contract.take_calls() {
        assert_eq!(call.2.get("token"), None, "{call:?}");
    }
}

#[tokio::test]
async fn a_modal_submit_without_a_server_side_record_is_refused() {
    let contract = MockContract::default();
    let runner = Arc::new(MockRunner::default());
    let mut state = state_with(&contract, &runner).await;
    state.set_record_values([]);
    let filled = json!({"token": "s3cret"});
    let (done, output) = submit(&mut state, &contract, &runner, ("switch", "1"), filled).await;
    assert_eq!(done, Some(false));
    assert!(!output.notifications.is_empty());
    assert!(contract.take_calls().is_empty());
}
