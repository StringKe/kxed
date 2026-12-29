//! `ActionState` 动作弹窗的 `Select::options_async` / `options_async_with` 并发加载、`.live()` 级联刷新与显式清空哨兵测试。

use super::super::*;
use super::support::{MockContract, action_event};
use crate::sdui::actions::modal_open_field;
use crate::sdui::fields::select::async_options::ASYNC_OPTIONS_KEY;
use crate::sdui::fields::{CLEAR_ACTION_SENTINEL, ClearableChange};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, Schema, Select, SelectOption, Viewer,
    modal_field, modal_scope,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Barrier;

fn update_event(target: impl Into<String>, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: format!("field:{}", target.into()),
        operation: ComponentOperation::Update { value },
        payload: Value::Null,
    }
}

#[tokio::test]
async fn modal_open_loads_select_async_options_concurrently_and_never_leaks_on_submit() {
    let barrier = Arc::new(Barrier::new(2));
    let b1 = barrier.clone();
    let b2 = barrier.clone();
    let contract = MockContract::default();
    let action = ResourceAction::page("assign").configure(move |a| {
        a.label("分配").modal_schema(
            Schema::new()
                .component(Select::make("dept").options_async(move |_viewer| {
                    let b = b1.clone();
                    async move {
                        b.wait().await;
                        Ok(vec![
                            SelectOption::new("eng", "研发"),
                            SelectOption::new("ops", "运营"),
                        ])
                    }
                }))
                .component(Select::make("owner").options_async_with(move |input| {
                    let b = b2.clone();
                    async move {
                        b.wait().await;
                        let dept = input.get_str("dept").unwrap_or("default");
                        Ok(vec![SelectOption::new(
                            format!("{dept}_alice"),
                            format!("{dept}-Alice"),
                        )])
                    }
                })),
        )
    });
    let mut state = ActionState::new(vec![action]);
    let viewer = Viewer::anonymous();
    state
        .refresh(&contract, &viewer, None, std::iter::empty(), false)
        .await
        .unwrap();
    let key = state.action_key("assign", None);

    let mut ctx = EventCtx::new(&viewer);
    ctx.set_fields(Some((
        Arc::new(json!({ modal_scope(&key): { "dept": "eng" } })),
        Arc::new(Default::default()),
    )));
    let open_event = update_event(modal_open_field(&key), Value::Bool(true));
    assert!(state.apply(&open_event, &mut ctx).await);

    let form = state.forms.get(&key).expect("modal form state");
    assert_eq!(
        form.async_options()
            .get("dept")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        form.async_options()["owner"][0]["value"],
        json!("eng_alice")
    );

    let field_writes = ctx.take_field_writes();
    let async_path = modal_field(&key, ASYNC_OPTIONS_KEY);
    let written = field_writes
        .iter()
        .find(|(path, _)| path == &async_path)
        .map(|(_, val)| val)
        .expect("async options written to modal field store");
    assert_eq!(written["dept"][0]["label"], json!("研发"));
    assert_eq!(written["owner"][0]["value"], json!("eng_alice"));

    // 提交时 `$async_options` 不会泄漏进业务数据
    let mut submit_ctx = EventCtx::new(&viewer);
    submit_ctx.set_fields(Some((
        Arc::new(json!({
            modal_scope(&key): {
                "dept": "eng",
                "owner": "eng_alice",
                (ASYNC_OPTIONS_KEY): written.clone(),
            }
        })),
        Arc::new(Default::default()),
    )));
    let call = action_event(state.method_for("assign"), Vec::new());
    assert_eq!(
        state
            .dispatch(&contract, &call, &mut submit_ctx, None)
            .await,
        Some(true)
    );
    let calls = contract.take_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].2, json!({ "dept": "eng", "owner": "eng_alice" }));
}

#[tokio::test]
async fn modal_live_field_change_refreshes_dependent_and_stateful_async_options_and_clears_stale() {
    let dependent_loads = Arc::new(AtomicUsize::new(0));
    let unscoped_loads = Arc::new(AtomicUsize::new(0));
    let dep_counter = dependent_loads.clone();
    let unscoped_counter = unscoped_loads.clone();

    let contract = MockContract::default();
    let action = ResourceAction::page("route").configure(move |a| {
        a.label("配置路由").modal_schema(
            Schema::new()
                .component(
                    Select::make("region")
                        .live()
                        .options([SelectOption::new("us", "US"), SelectOption::new("eu", "EU")]),
                )
                .component(
                    Select::make("city")
                        .depends_on("region")
                        .clear_when_not_in_options()
                        .options_async_with(move |input| {
                            let counter = dep_counter.clone();
                            async move {
                                counter.fetch_add(1, Ordering::SeqCst);
                                let opts = match input.get_str("region") {
                                    Some("eu") => vec![SelectOption::new("fra", "Frankfurt")],
                                    _ => vec![SelectOption::new("nyc", "New York")],
                                };
                                Ok(opts)
                            }
                        }),
                )
                .component(
                    Select::make("backup_pool").options_async_with(move |input| {
                        let counter = unscoped_counter.clone();
                        async move {
                            counter.fetch_add(1, Ordering::SeqCst);
                            let region = input.get_str("region").unwrap_or("none");
                            Ok(vec![SelectOption::new(
                                format!("pool_{region}"),
                                format!("Pool {region}"),
                            )])
                        }
                    }),
                ),
        )
    });

    let mut state = ActionState::new(vec![action]);
    let viewer = Viewer::anonymous();
    state
        .refresh(&contract, &viewer, None, std::iter::empty(), false)
        .await
        .unwrap();
    let key = state.action_key("route", None);

    // 1) 打开弹窗时加载初始选项（region=us）
    let mut open_ctx = EventCtx::new(&viewer);
    open_ctx.set_fields(Some((
        Arc::new(json!({ modal_scope(&key): { "region": "us", "city": "nyc" } })),
        Arc::new(Default::default()),
    )));
    assert!(
        state
            .apply(
                &update_event(modal_open_field(&key), Value::Bool(true)),
                &mut open_ctx
            )
            .await
    );
    assert_eq!(dependent_loads.load(Ordering::SeqCst), 1);
    assert_eq!(unscoped_loads.load(Ordering::SeqCst), 1);
    assert_eq!(
        state.forms[&key].async_options()["city"][0]["value"],
        json!("nyc")
    );

    // 2) 切换 `.live()` 字段 region -> eu：级联刷新 city 且不重复调用，同时清理失效旧值 nyc，并刷新未声明 depends_on 的 backup_pool
    let mut change_ctx = EventCtx::new(&viewer);
    change_ctx.set_fields(Some((
        Arc::new(json!({ modal_scope(&key): { "region": "eu", "city": "nyc" } })),
        Arc::new(Default::default()),
    )));
    let region_change = update_event(modal_field(&key, "region"), json!("eu"));
    assert!(state.apply(&region_change, &mut change_ctx).await);

    assert_eq!(dependent_loads.load(Ordering::SeqCst), 2);
    assert_eq!(unscoped_loads.load(Ordering::SeqCst), 2);
    assert_eq!(
        state.forms[&key].async_options()["city"][0]["value"],
        json!("fra")
    );
    assert_eq!(
        state.forms[&key].async_options()["backup_pool"][0]["value"],
        json!("pool_eu")
    );

    let field_writes = change_ctx.take_field_writes();
    let city_path = modal_field(&key, "city");
    assert!(
        field_writes
            .iter()
            .any(|(path, val)| path == &city_path && val == &json!("")),
        "stale city selection should be cleared: {:?}",
        field_writes
    );
}

#[tokio::test]
async fn quick_edit_modal_open_passes_record_values_to_options_async_with_and_supports_clear_sentinel()
 {
    let contract = MockContract::default();
    let action = ResourceAction::new("quick_assign", ActionScope::Record).quick_edit((
        Select::make("assignee")
            .clear_action_option("清空负责人")
            .clear_when_not_in_options()
            .options_async_with(|input| async move {
                let team = input.get_str("team").unwrap_or("core");
                Ok(vec![SelectOption::new(
                    format!("{team}_u1"),
                    format!("{team} U1"),
                )])
            }),
    ));
    let mut state = ActionState::for_list(vec![action]);
    let viewer = Viewer::anonymous();
    state
        .refresh_rows(&contract, &viewer, None, [String::from("42")])
        .await
        .unwrap();
    state.set_record_values([(
        String::from("42"),
        json!({ "id": 42, "team": "growth", "assignee": "growth_u1" }),
    )]);
    let key = state.action_key("quick_assign", Some("42"));

    let mut open_ctx = EventCtx::new(&viewer);
    assert!(
        state
            .apply(
                &update_event(modal_open_field(&key), Value::Bool(true)),
                &mut open_ctx
            )
            .await
    );
    assert_eq!(
        state.forms[&key].async_options()["assignee"][0]["value"],
        json!("growth_u1")
    );

    // 显式选择清空哨兵提交
    let mut clear_ctx = EventCtx::new(&viewer);
    clear_ctx.set_fields(Some((
        Arc::new(json!({
            modal_scope(&key): { "assignee": CLEAR_ACTION_SENTINEL }
        })),
        Arc::new(Default::default()),
    )));
    let call = action_event(state.method_for("quick_assign"), vec![json!("42")]);
    assert_eq!(
        state.dispatch(&contract, &call, &mut clear_ctx, None).await,
        Some(true)
    );
    let calls = contract.take_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        ClearableChange::from_field(&calls[0].2, "assignee"),
        ClearableChange::Clear
    );

    // 留空提交则解析为 Unchanged（防空值误清）
    let mut empty_ctx = EventCtx::new(&viewer);
    empty_ctx.set_fields(Some((
        Arc::new(json!({
            modal_scope(&key): { "assignee": "" }
        })),
        Arc::new(Default::default()),
    )));
    assert_eq!(
        state.dispatch(&contract, &call, &mut empty_ctx, None).await,
        Some(true)
    );
    let calls = contract.take_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        ClearableChange::from_field(&calls[0].2, "assignee"),
        ClearableChange::Unchanged
    );
}
