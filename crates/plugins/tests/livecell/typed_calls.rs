//! 组件里类型化的 `ctx.call`（`LiveProcedures`）在 mount、event、query 三种 ctx 上经同一条流水线：input 序列化、garde 违例落到字段、业务错误按 `into_live_error` 分档；页面声明的 procedure 用法与描述不符时 `LivecellPlugin::build` 按配置错误失败。

use kxed_core::testing::{PluginHarness, PluginHarnessError, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, ComponentOperation, EventCtx,
    LiveComponent, LiveProcedures, LiveResult, LivecellPlugin, LivecellRuntime, MountCtx,
    ProcedureUsage, QueryCtx, RenderCtx, RenderSink, Viewer, PROTOCOL_VERSION,
};
use kxed_runtime::procedure::query;
use serde_json::{json, Value};

#[derive(Debug, serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
struct Shout {
    #[garde(length(min = 1))]
    word: String,
    #[garde(range(min = 1, max = 3))]
    times: u8,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
struct Shouted {
    text: String,
}

#[query(name = "lc.typed.shout", public)]
async fn shout(_ctx: &AppCtx, input: Shout) -> Result<Shouted, AppErr> {
    if input.word == "taken" {
        return Err(AppErr::conflict("the word is taken").with_code("word_taken"));
    }
    Ok(Shouted {
        text: input.word.to_uppercase().repeat(usize::from(input.times)),
    })
}

/// 成功写出返回的文字，失败写出 kind、文案与出错的字段名，渲染进页面供断言。
fn outcome(result: LiveResult<Shouted>) -> String {
    match result {
        Ok(shouted) => shouted.text,
        Err(error) => {
            let fields: Vec<&str> = error.fields().keys().map(String::as_str).collect();
            format!(
                "{:?}/{}/{}",
                error.kind(),
                error.message(),
                fields.join(",")
            )
        }
    }
}

fn shout_of(params: &[Value]) -> Shout {
    Shout {
        word: params[0].as_str().unwrap_or_default().to_owned(),
        times: params[1].as_u64().map_or(0, |times| times as u8),
    }
}

#[derive(Default)]
struct Typed {
    lines: Vec<String>,
}

impl LiveComponent for Typed {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let shouted = ctx
            .call(
                shout,
                Shout {
                    word: "hi".into(),
                    times: 2,
                },
            )
            .await;
        self.lines.push(outcome(shouted));
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return Ok(());
        };
        let shouted = ctx.call(shout, shout_of(params)).await;
        self.lines.push(outcome(shouted));
        Ok(())
    }

    async fn query(&self, event: ComponentEvent, ctx: &mut QueryCtx<'_>) -> LiveResult {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return Ok(());
        };
        let shouted = ctx.call(shout, shout_of(params)).await;
        ctx.return_value(json!(outcome(shouted)));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&self.lines.join(" | "));
    }
}

async fn boot(plugin: LivecellPlugin) -> Result<RunningPluginHarness, PluginHarnessError> {
    PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(plugin)
        .boot()
        .await
}

async fn query(runtime: &LivecellRuntime, params: Vec<Value>) -> Value {
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/typed", None, viewer.clone()).await.unwrap();
    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "query-1".to_owned(),
        kind: ClientKind::Query,
        target: "shout".to_owned(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "shout".to_owned(),
            params,
            metadata: json!({}),
        }],
        last_applied_seq: None,
    };
    let response = runtime.handle(message, &viewer).await.unwrap();
    response.returns[0].clone()
}

#[tokio::test]
async fn typed_calls_encode_validate_and_map_errors_on_mount_event_and_query_contexts() {
    let plugin = LivecellPlugin::new()
        .page("/typed", Typed::default)
        .unwrap();
    let runtime = plugin.runtime();
    let mut running = boot(plugin).await.unwrap();
    let mut page = runtime.test("/typed", Viewer::anonymous()).await.unwrap();
    page.assert_see("HIHI");
    page.call("shout", [json!(""), json!(9)]).await.unwrap();
    page.assert_see("Invalid/").assert_see("/times,word");
    page.call("shout", [json!("taken"), json!(1)])
        .await
        .unwrap();
    page.assert_see("Conflict/the word is taken/");
    page.call("shout", [json!("ok"), json!(3)]).await.unwrap();
    page.assert_see("OKOKOK");
    assert_eq!(
        query(&runtime, vec![json!("yo"), json!(1)]).await,
        json!("YO")
    );
    let invalid = query(&runtime, vec![json!("yo"), json!(0)]).await;
    assert!(invalid.as_str().unwrap().ends_with("/times"), "{invalid}");
    running.shutdown().await.unwrap();
}

struct Misused;

impl LiveComponent for Misused {
    fn render(&self, _ctx: RenderCtx<'_>, _sink: &mut RenderSink<'_>) {}

    fn procedure_uses() -> Vec<(&'static str, ProcedureUsage)> {
        vec![(shout.into(), ProcedureUsage::Form)]
    }
}

#[tokio::test]
async fn a_page_that_binds_a_form_to_a_query_fails_the_build_as_a_configuration_error() {
    let plugin = LivecellPlugin::new().page("/misused", || Misused).unwrap();
    let error = boot(plugin).await.err().expect("the build fails closed");
    assert!(error.is_configuration(), "{error}");
    let message = error.to_string();
    assert!(
        message.contains("page /misused")
            && message.contains("lc.typed.shout")
            && message.contains("not a Mutation"),
        "{message}"
    );
}
