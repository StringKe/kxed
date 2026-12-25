use super::*;
use crate::{ComponentCall, ComponentUpdate};
use serde_json::json;

struct Form;

impl LiveComponent for Form {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::PreEscaped("<form></form>")
    }
}

fn batch(mounted: &MountedPage, round: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: round,
        event_id: format!("batch-{round}"),
        kind: ClientKind::Event,
        target: "batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

async fn store_len(runtime: &LivecellRuntime, page: &str) -> usize {
    let state = runtime
        .inner
        .pages
        .read()
        .unwrap()
        .get(page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    serde_json::to_vec(&*state.field_store).unwrap().len()
}

#[tokio::test]
async fn field_writes_stop_growing_the_page_store_at_its_byte_budget() {
    let runtime = LivecellRuntime::default();
    runtime.page("/form", || Form).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let value = json!("v".repeat(400));
    let mut rejected = None;
    for round in 0..64 {
        let mut message = batch(&mounted, round);
        message.updates = (0..128)
            .map(|n| ComponentUpdate {
                path: format!("field:k{round}x{n}"),
                value: value.clone(),
                part: None,
            })
            .collect();
        let response = runtime.handle(message, &viewer).await.unwrap();
        if let Some(error) = response.error {
            rejected = Some((round, error));
            break;
        }
    }
    let (round, error) = rejected.expect("the page store budget rejects further growth");
    assert_eq!(error.code, "resource_limit");
    assert_eq!(error.message, "Livecell field store bytes exceeds 1048576");
    let full = store_len(&runtime, &mounted.page).await;
    assert!(full <= 1024 * 1024, "store grew to {full} bytes");

    let mut again = batch(&mounted, round + 1);
    again.updates = vec![ComponentUpdate {
        path: "field:overflow".to_string(),
        value: json!("x".repeat(60 * 1024)),
        part: None,
    }];
    let response = runtime.handle(again, &viewer).await.unwrap();
    assert_eq!(response.error.unwrap().code, "resource_limit");
    assert_eq!(store_len(&runtime, &mounted.page).await, full);

    let mut shrink = batch(&mounted, round + 2);
    shrink.updates = vec![ComponentUpdate {
        path: "field:k0x0".to_string(),
        value: json!(""),
        part: None,
    }];
    let response = runtime.handle(shrink, &viewer).await.unwrap();
    assert_eq!(response.error, None);
    assert!(store_len(&runtime, &mounted.page).await < full);
}

/// 服务端在同一动作里改写刚送达的字段时，页面内容可能与上次渲染一样；增量 Diff 为空，浏览器就会留着用户的旧值。
#[tokio::test]
async fn rewriting_a_just_delivered_field_syncs_the_whole_page() {
    struct Clearing;
    impl LiveComponent for Clearing {
        async fn event(
            &mut self,
            event: ComponentEvent,
            ctx: &mut EventCtx<'_>,
        ) -> crate::LiveResult {
            if event.target == "clear" {
                ctx.write_field("body", json!(""));
            }
            Ok(())
        }

        // 带一个自动槽位，页面才走得了增量 Diff。
        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            crate::PreEscaped("<form><!--kx:t-->same<!--/kx:t--></form>")
        }
    }

    let runtime = LivecellRuntime::default();
    runtime.page("/clearing", || Clearing).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/clearing", None, viewer.clone())
        .await
        .unwrap();
    for (round, (path, value, method, whole_page)) in [
        ("field:body", "typed", "clear", true),
        ("field:body", "typed", "keep", false),
        ("field:body", "", "clear", false),
        ("field:title", "typed", "clear", false),
        ("field:body.text", "typed", "clear", true),
    ]
    .into_iter()
    .enumerate()
    {
        let mut message = batch(&mounted, round as u64);
        message.updates = vec![ComponentUpdate {
            path: path.to_string(),
            value: json!(value),
            part: None,
        }];
        message.calls = vec![ComponentCall {
            method: method.to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }];
        let response = runtime.handle(message, &viewer).await.unwrap();
        assert_eq!(response.error, None);
        assert_eq!(
            matches!(&response.effects[..], [crate::Effect::Morph { .. }]),
            whole_page,
            "{path} then {method}: {:?}",
            response.effects
        );
    }
}

/// 送达的写法（身份段、`$field.*`）与组件写回的按位置路径不同，仍要认出是同一个字段。
/// 字段送达后没有渲染整页，或改写随校验错误一起返回时，由下一次渲染整页补上，且只补一次。
#[tokio::test]
async fn deliveries_are_matched_by_position_and_survive_a_skipped_render() {
    struct Lines;
    impl LiveComponent for Lines {
        async fn event(
            &mut self,
            event: ComponentEvent,
            ctx: &mut EventCtx<'_>,
        ) -> crate::LiveResult {
            match event.target.as_str() {
                "clear" => ctx.write_field("lines.0.body", json!(null)),
                "reject" => {
                    ctx.write_field("lines.0.body", json!(null));
                    ctx.add_error("title", "required");
                }
                "field:status" => ctx.write_field("status", json!("draft")),
                "field:note" | "quiet" => ctx.skip_render(),
                "reset" => {
                    ctx.write_field("note", json!(""));
                    ctx.render_page();
                }
                _ => {}
            }
            Ok(())
        }

        fn schema_state(&self) -> serde_json::Value {
            json!({"lines": [{"id": "a", "body": null}], "status": "draft", "note": ""})
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            crate::store::rendered::show("lines");
            crate::PreEscaped("<form><!--kx:t-->same<!--/kx:t--></form>")
        }
    }

    let runtime = LivecellRuntime::default();
    runtime.page("/lines", || Lines).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/lines", None, viewer.clone()).await.unwrap();
    let typed = |path: &str| {
        vec![ComponentUpdate {
            path: path.to_string(),
            value: json!("typed"),
            part: None,
        }]
    };
    let call = |method: &str, params: &[&str]| {
        vec![ComponentCall {
            method: method.to_string(),
            params: params.iter().map(|param| json!(param)).collect(),
            metadata: json!({}),
        }]
    };
    for (round, (updates, calls, expected)) in [
        (typed("field:lines.@a.body"), call("keep", &[]), "patch"),
        (typed("field:lines.@a.body"), call("clear", &[]), "morph"),
        (
            vec![],
            call(crate::FIELD_SELECT, &["status", "published"]),
            "morph",
        ),
        (
            vec![],
            call(crate::FIELD_SELECT, &["status", "draft"]),
            "patch",
        ),
        (typed("field:note"), vec![], "none"),
        (vec![], call("quiet", &[]), "none"),
        (vec![], call("reset", &[]), "morph"),
        (vec![], call("keep", &[]), "patch"),
        (vec![], call("quiet", &[]), "none"),
        (vec![], call("keep", &[]), "patch"),
        (typed("field:lines.@a.body"), call("reject", &[]), "invalid"),
        (vec![], call("keep", &[]), "morph"),
        (vec![], call("keep", &[]), "patch"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut message = batch(&mounted, round as u64);
        message.updates = updates;
        message.calls = calls;
        let response = runtime.handle(message, &viewer).await.unwrap();
        assert_eq!(response.error, None, "round {round}");
        let sent = match &response.effects[..] {
            [] => "none",
            [crate::Effect::Morph { .. }] => "morph",
            [crate::Effect::Patch { .. }] => "patch",
            [
                crate::Effect::Morph { .. },
                crate::Effect::Validation { .. },
            ] => "invalid",
            other => panic!("round {round}: {other:?}"),
        };
        assert_eq!(sent, expected, "round {round}");
    }
}

#[tokio::test]
async fn field_add_stops_at_the_array_item_limit() {
    let runtime = LivecellRuntime::default();
    runtime.page("/form", || Form).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let mut rejected = None;
    for round in 0..40 {
        let mut message = batch(&mounted, round);
        message.calls = (0..128)
            .map(|_| ComponentCall {
                method: crate::FIELD_ADD.to_string(),
                params: vec![json!("rows")],
                metadata: json!({}),
            })
            .collect();
        let response = runtime.handle(message, &viewer).await.unwrap();
        if let Some(error) = response.error {
            rejected = Some(error);
            break;
        }
    }
    let error = rejected.expect("the item limit rejects further $field.add calls");
    assert_eq!(error.code, "resource_limit");
    assert_eq!(error.message, "Livecell field items exceeds 4096");
    let state = runtime
        .inner
        .pages
        .read()
        .unwrap()
        .get(&mounted.page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    assert_eq!(
        state.field_store["rows"].as_array().map(Vec::len),
        Some(4096)
    );
}

/// 下标越界的写入会补齐数组，长字段的额外预算按页合计封顶，写再多行也不再放大。
#[tokio::test]
async fn long_fields_share_one_page_budget_however_many_rows_are_written() {
    struct Rows;
    impl LiveComponent for Rows {
        async fn event(
            &mut self,
            _event: ComponentEvent,
            _ctx: &mut EventCtx<'_>,
        ) -> crate::LiveResult {
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            crate::store::rendered::long_value("rows.0.body", 1024);
            crate::PreEscaped("<form></form>")
        }
    }

    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_field_store_bytes: 2048,
        max_long_field_bytes: 4096,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/rows", || Rows).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/rows", None, viewer.clone()).await.unwrap();
    let mut written = 0;
    for round in 0..16 {
        let mut message = batch(&mounted, round);
        message.updates = vec![ComponentUpdate {
            path: format!("field:rows.{round}.body"),
            value: json!("v".repeat(1000)),
            part: None,
        }];
        let response = runtime.handle(message, &viewer).await.unwrap();
        if let Some(error) = response.error {
            assert_eq!(error.code, "resource_limit");
            break;
        }
        written += 1;
    }
    assert!((4..8).contains(&written), "{written} rows were accepted");
    assert!(store_len(&runtime, &mounted.page).await <= 2048 + 4096);
}
