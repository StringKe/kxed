//! 字段自声明联动健壮性验收：乱序序号保护、`options_async_with` 级联重拉与 Repeater 克隆行手填保留。

use crate::fly::resource::ResourceError;
use crate::sdui::{
    AsyncOptionsInput, ComponentEvent, ComponentOperation, EventCtx, FieldMutations, FormState,
    Repeater, Schema, Select, SelectOption, TextInput, Viewer,
};
use serde_json::{Value, json};

#[tokio::test]
async fn stale_out_of_order_async_mutations_are_dropped_by_sequence_guard() {
    let mut form = FormState::new();
    form.fill(json!({"code": "", "spec": ""}));
    let viewer = Viewer::anonymous();
    let mut ctx = EventCtx::new(&viewer);

    let ev1 = ComponentEvent {
        target: "field:code".to_owned(),
        payload: Value::Null,
        operation: ComponentOperation::Update {
            value: json!("OLD"),
        },
    };
    let schema = Schema::new()
        .component(TextInput::make("code").live())
        .component(TextInput::make("spec"));
    form.handle_schema_event(&schema, &ev1, &mut ctx)
        .await
        .unwrap();
    let seq1 = form.field_seq("code");

    let ev2 = ComponentEvent {
        target: "field:code".to_owned(),
        payload: Value::Null,
        operation: ComponentOperation::Update {
            value: json!("NEW"),
        },
    };
    form.handle_schema_event(&schema, &ev2, &mut ctx)
        .await
        .unwrap();
    let seq2 = form.field_seq("code");
    assert!(seq2 > seq1);

    let ev_spec = ComponentEvent {
        target: "field:spec".to_owned(),
        payload: Value::Null,
        operation: ComponentOperation::Update {
            value: json!("Custom"),
        },
    };
    form.handle_schema_event(&schema, &ev_spec, &mut ctx)
        .await
        .unwrap();

    // 迟到的事件 1 异步结果试图回写 spec = "STALE" -> 必须被序号守卫丢弃。
    let applied_old = form.apply_async_mutations(
        "code",
        seq1,
        None,
        FieldMutations::new().set("spec", "STALE"),
        &mut ctx,
    );
    assert!(
        !applied_old,
        "stale async mutation for seq1 must be dropped"
    );

    // 事件 2 的异步结果到达，但用户在 seq2 之后手改了 spec -> spec 跳过覆写，只写入未被改写的 hint。
    let applied_new = form.apply_async_mutations(
        "code",
        seq2,
        None,
        FieldMutations::new()
            .set("spec", "FROM_SEQ2")
            .set_sibling_hint("code_hint", "ok"),
        &mut ctx,
    );
    assert!(applied_new);
    let writes = ctx.take_field_writes();
    assert!(
        !writes.iter().any(|(k, _)| k == "spec"),
        "spec was edited after seq2 and must not be overwritten: {writes:?}"
    );
    assert!(
        writes
            .iter()
            .any(|(k, v)| k == "$code_hint" && v == &json!("ok")),
        "unmodified hint should still be written: {writes:?}"
    );
}

#[tokio::test]
async fn options_async_with_reloads_on_dependency_change_and_clears_invalid_selection() {
    let schema = Schema::new()
        .component(
            Select::make("region")
                .options([
                    SelectOption::new("ap", "APAC"),
                    SelectOption::new("eu", "EU"),
                ])
                .live(),
        )
        .component(
            Select::make("warehouse")
                .depends_on(["region"])
                .clear_when_not_in_options()
                .options_async_with(|input: AsyncOptionsInput| async move {
                    let region = input.get_str("region").unwrap_or("ap");
                    let options = match region {
                        "eu" => vec![SelectOption::new("fra", "Frankfurt")],
                        _ => vec![SelectOption::new("sgp", "Singapore")],
                    };
                    Ok(options)
                }),
        );
    let mut form = FormState::new();
    form.fill(json!({"region": "ap", "warehouse": "sgp"}));
    let viewer = Viewer::anonymous();
    let mut ctx = EventCtx::new(&viewer);
    let ev = ComponentEvent {
        target: "field:region".to_owned(),
        payload: Value::Null,
        operation: ComponentOperation::Update { value: json!("eu") },
    };
    form.handle_schema_event(&schema, &ev, &mut ctx)
        .await
        .unwrap();
    let writes = ctx.take_field_writes();
    assert!(
        writes
            .iter()
            .any(|(k, v)| k == "warehouse" && v == &json!("")),
        "sgp is invalid for eu and must be cleared: {writes:?}"
    );
    let async_opts = form.async_options();
    assert!(
        async_opts
            .get("warehouse")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|i| i["value"] == "fra")),
        "warehouse async options must reload for eu: {async_opts:?}"
    );
}

#[tokio::test]
async fn repeater_set_sibling_if_empty_preserves_manual_input_on_cloned_rows() {
    let schema = Schema::new().component(
        Repeater::make("skus").cloneable().schema(
            Schema::new()
                .component(
                    TextInput::make("code").after_state_updated_async(|input| async move {
                        let code = input.as_str().unwrap_or_default().to_owned();
                        Ok::<_, ResourceError>(
                            FieldMutations::new()
                                .set_sibling_if_empty("spec", format!("AUTO-{code}"))
                                .set_sibling_hint("code_hint", format!("ok:{code}")),
                        )
                    }),
                )
                .component(TextInput::make("spec")),
        ),
    );
    let mut form = FormState::new();
    form.fill(json!({
        "skus": [
            {"id": "r1", "code": "", "spec": "Manual"},
            {"id": "r2", "code": "", "spec": ""}
        ]
    }));
    let viewer = Viewer::anonymous();
    let mut ctx = EventCtx::new(&viewer);

    // 第 0 行已有手填 spec="Manual"，不应被 set_sibling_if_empty 覆盖。
    let ev0 = ComponentEvent {
        target: "field:skus.0.code".to_owned(),
        payload: Value::Null,
        operation: ComponentOperation::Update { value: json!("A1") },
    };
    form.handle_schema_event(&schema, &ev0, &mut ctx)
        .await
        .unwrap();
    let w0 = ctx.take_field_writes();
    assert!(!w0.iter().any(|(k, _)| k == "skus.0.spec"), "{w0:?}");
    assert!(
        w0.iter()
            .any(|(k, v)| k == "skus.0.$code_hint" && v == &json!("ok:A1")),
        "{w0:?}"
    );

    // 第 1 行 spec 为空，自动回填 AUTO-B2，且不干扰第 0 行。
    let ev1 = ComponentEvent {
        target: "field:skus.1.code".to_owned(),
        payload: Value::Null,
        operation: ComponentOperation::Update { value: json!("B2") },
    };
    form.handle_schema_event(&schema, &ev1, &mut ctx)
        .await
        .unwrap();
    let w1 = ctx.take_field_writes();
    assert!(
        w1.iter()
            .any(|(k, v)| k == "skus.1.spec" && v == &json!("AUTO-B2")),
        "{w1:?}"
    );
}
