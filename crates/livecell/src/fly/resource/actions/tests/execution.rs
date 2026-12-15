use super::super::*;
use super::support::{action_event, MockContract, MockRunner};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{modal_field, modal_scope, EventCtx, LiveError, TextInput, ToggleAction, Viewer};
use serde_json::{json, Value};
use std::sync::Arc;

#[tokio::test]
async fn execute_enforces_visibility_predicates_and_namespace_isolation() {
    let contract = MockContract::default();
    let mut state_a =
        ActionState::for_list(vec![
            ResourceAction::new("approve", ActionScope::Record).when_field_eq("status", "pending")
        ])
        .with_namespace("alpha");
    let mut state_b =
        ActionState::for_list(vec![
            ResourceAction::new("approve", ActionScope::Record).when_field_eq("status", "pending")
        ])
        .with_namespace("beta");

    let viewer = Viewer::anonymous();
    state_a
        .refresh_rows(&contract, &viewer, None, ["1".to_owned(), "2".to_owned()])
        .await
        .unwrap();
    state_b
        .refresh_rows(&contract, &viewer, None, ["1".to_owned(), "2".to_owned()])
        .await
        .unwrap();
    state_a.set_record_values([
        ("1".to_owned(), json!({"id": 1, "status": "approved"})),
        ("2".to_owned(), json!({"id": 2, "status": "pending"})),
    ]);
    state_b.set_record_values([("1".to_owned(), json!({"id": 1, "status": "pending"}))]);

    // 1. alpha 收到 beta 的事件不响应（命名空间隔离）。
    let mut ctx = EventCtx::new(&viewer);
    let beta_event = action_event(state_b.method_for("approve"), vec![json!("1")]);
    assert!(state_a
        .dispatch(&contract, &beta_event, &mut ctx, None)
        .await
        .is_none());

    // 2. alpha 对已审批记录 1 伪造调用被服务端拒绝，不调用 run_action。
    let mut ctx = EventCtx::new(&viewer);
    let forged = action_event(state_a.method_for("approve"), vec![json!("1")]);
    assert_eq!(
        state_a.dispatch(&contract, &forged, &mut ctx, None).await,
        Some(false)
    );
    assert!(contract.take_calls().is_empty());

    // 3. alpha 对待审批记录 2 成功执行，且传给业务层的逻辑名是 "approve"。
    let mut ctx = EventCtx::new(&viewer);
    let valid = action_event(state_a.method_for("approve"), vec![json!("2")]);
    assert_eq!(
        state_a.dispatch(&contract, &valid, &mut ctx, None).await,
        Some(true)
    );
    assert_eq!(
        contract.take_calls(),
        vec![("approve".to_owned(), vec![2], json!({}))]
    );
}

#[tokio::test]
async fn execute_recomputes_toggle_from_record_snapshot_and_supports_select_value() {
    let contract = MockContract::default();
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("toggle_sale", ActionScope::Record).from_toggle(
            ToggleAction::make("ignored", "sale")
                .when_value("on_sale")
                .values("on_sale", "off_shelf")
                .value_field("sale_state")
                .turn_on_success("已上架")
                .turn_off_success("已下架"),
        ),
        ResourceAction::new("set_status", ActionScope::Record)
            .value_field("status")
            .success_notification_with(|ctx| {
                format!(
                    "更新 {}",
                    ctx.get("title").and_then(Value::as_str).unwrap_or("")
                )
            }),
    ]);

    let viewer = Viewer::anonymous();
    state
        .refresh_rows(&contract, &viewer, None, ["1".to_owned()])
        .await
        .unwrap();
    state.set_record_values([(
        "1".to_owned(),
        json!({"id": 1, "sale": "on_sale", "title": "键盘"}),
    )]);

    // 即使前端在 params 传了假值 "on_sale"，服务端仍按快照 on_sale -> off_shelf 重算。
    let mut ctx = EventCtx::new(&viewer);
    let ev = action_event(
        state.method_for("toggle_sale"),
        vec![json!("1"), json!("on_sale")],
    );
    assert_eq!(
        state.dispatch(&contract, &ev, &mut ctx, None).await,
        Some(true)
    );
    assert_eq!(
        contract.take_calls(),
        vec![(
            "toggle_sale".to_owned(),
            vec![1],
            json!({"sale_state": "off_shelf"})
        )]
    );
    let out = ctx.into_output();
    assert_eq!(out.notifications[0].message, "已下架");

    // ActionSelectColumn 单动作模式传 [raw, selected] 写入 data[value_field]。
    let mut ctx = EventCtx::new(&viewer);
    let ev = action_event(
        state.method_for("set_status"),
        vec![json!("1"), json!("closed")],
    );
    assert_eq!(
        state.dispatch(&contract, &ev, &mut ctx, None).await,
        Some(true)
    );
    assert_eq!(
        contract.take_calls(),
        vec![(
            "set_status".to_owned(),
            vec![1],
            json!({"status": "closed"})
        )]
    );
    let out = ctx.into_output();
    assert_eq!(out.notifications[0].message, "更新 键盘");
}

#[tokio::test]
async fn quick_edit_prefills_from_record_and_binds_field_errors_with_namespace() {
    let contract = MockContract::default();
    let mut state =
        ActionState::for_list(vec![ResourceAction::new("quick_edit", ActionScope::Record)
            .quick_edit((
                TextInput::make("title").required(),
                TextInput::make("note").required(),
            ))])
        .with_namespace("tasks");

    let viewer = Viewer::anonymous();
    state
        .refresh_rows(&contract, &viewer, None, ["1".to_owned()])
        .await
        .unwrap();
    state.set_record_values([(
        "1".to_owned(),
        json!({"id": 1, "title": "旧标题", "note": "保留备注"}),
    )]);

    let key = state.action_key("quick_edit", Some("1"));
    assert_eq!(key, "fly-action:tasks:quick_edit:1");
    let title_path = modal_field(&key, "title");

    // 只改 title、未改 note：提交时 note 由快照预填并保留。
    let store = json!({
        modal_scope(&key): { "title": "新标题" }
    });
    let mut ctx = EventCtx::new(&viewer);
    ctx.set_fields(Some((Arc::new(store), Arc::new(Default::default()))));
    let ev = action_event(state.method_for("quick_edit"), vec![json!("1")]);
    assert_eq!(
        state.dispatch(&contract, &ev, &mut ctx, None).await,
        Some(true)
    );
    assert_eq!(
        contract.take_calls(),
        vec![(
            "quick_edit".to_owned(),
            vec![1],
            json!({"title": "新标题", "note": "保留备注"})
        )]
    );

    // 后端字段报错时精确落回 modal_field(key, "title")。
    *contract.next_error.lock().unwrap() =
        Some(ResourceError::new(ResourceErrorKind::Invalid, "标题重复").on_field("title"));
    let mut ctx = EventCtx::new(&viewer);
    assert_eq!(
        state.dispatch(&contract, &ev, &mut ctx, None).await,
        Some(false)
    );
    let out = ctx.into_output();
    assert_eq!(
        out.validation_errors.get(&title_path).unwrap(),
        &vec!["标题重复"]
    );
}

#[tokio::test]
async fn bulk_set_and_procedure_actions_inject_fields_and_enforce_guards() {
    let contract = MockContract::default();
    let runner = Arc::new(MockRunner {
        admitted: vec![json!(1), json!(2)],
        ..MockRunner::default()
    });
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("mark_paid", ActionScope::Bulk)
            .bulk_set("status", "paid")
            .bulk_set("settled", true)
            .run("orders.mark_paid"),
        ResourceAction::new("set_tier", ActionScope::Record)
            .when_field_eq("active", true)
            .run("orders.set_tier"),
    ]);

    let viewer = Viewer::anonymous();
    state
        .refresh_rows(
            &contract,
            &viewer,
            Some(runner.as_ref()),
            ["1".to_owned(), "2".to_owned()],
        )
        .await
        .unwrap();
    state.set_record_values([
        ("1".to_owned(), json!({"id": 1, "active": false})),
        ("2".to_owned(), json!({"id": 2, "active": true})),
    ]);

    // 1. bulk_set 注入预设字段到 procedure input。
    let mut ctx = EventCtx::new(&viewer).with_runner(Some(runner.clone()));
    let ev = action_event(state.method_for("mark_paid"), Vec::new());
    let sel = vec!["1".to_owned(), "2".to_owned()];
    assert_eq!(
        state.dispatch(&contract, &ev, &mut ctx, Some(&sel)).await,
        Some(true)
    );
    assert_eq!(
        runner.calls.lock().unwrap().as_slice(),
        [(
            "orders.mark_paid".to_owned(),
            json!({"ids": [1, 2], "status": "paid", "settled": true})
        )]
    );

    // 2. procedure 动作同样受 record 谓词校验保护。
    let mut ctx = EventCtx::new(&viewer).with_runner(Some(runner.clone()));
    let forged = action_event(state.method_for("set_tier"), vec![json!("1")]);
    assert_eq!(
        state.dispatch(&contract, &forged, &mut ctx, None).await,
        Some(false)
    );

    // 3. ActionSelectColumn 单动作走 procedure 时注入 value 字段（默认 "value"），失败字段绑定回 modal。
    let mut ctx = EventCtx::new(&viewer).with_runner(Some(runner.clone()));
    let valid = action_event(
        state.method_for("set_tier"),
        vec![json!("2"), json!("gold")],
    );
    assert_eq!(
        state.dispatch(&contract, &valid, &mut ctx, None).await,
        Some(true)
    );
    assert_eq!(
        runner.calls.lock().unwrap().last().unwrap(),
        &(
            "orders.set_tier".to_owned(),
            json!({"id": 2, "value": "gold"})
        )
    );
    let _ = LiveError::invalid("x");
}
