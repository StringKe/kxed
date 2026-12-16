use super::*;
use crate::web_ssr::WebSsrPlugin;
use axum::body::Body;
use axum::http::header::{ACCEPT, CACHE_CONTROL};
use axum::http::StatusCode;
use futures_util::stream::{FuturesUnordered, StreamExt};
use garde::Validate;
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::Notify;

/// 失败降级用例：死循环渲染要尽快撞到预算。
const SHORT_BUDGET: Duration = Duration::from_millis(80);
/// 排队用例只等闸门信号，预算只是兜底上限，不参与先后判定。
const GATE_BUDGET: Duration = Duration::from_secs(10);

const SSR_JS: &str = r#"
    export async function render(req) {
        if (req.url.includes('/spin')) {
            while (true) {}
        }
        if (req.url.includes('/throw')) {
            throw new Error('render exploded');
        }
        const gate = req.url.match(/\/gate\/(\w+)/);
        if (gate) {
            await __kxed_ssr_call('web_ssr_degrade.gate', JSON.stringify({ gate: gate[1] }), '{}');
        }
        return { status: 200, html: '<p>rendered</p>' };
    }
"#;

/// 让一次渲染占住名额，直到测试放行；`Notify` 会存下先到的通知，先通知后等待也不会丢。
struct Gate {
    entered: Notify,
    release: Notify,
}

impl Gate {
    const fn new() -> Self {
        Self {
            entered: Notify::const_new(),
            release: Notify::const_new(),
        }
    }
}

static QUEUE_GATE: Gate = Gate::new();
static CONFIG_GATE: Gate = Gate::new();

#[derive(Deserialize, Serialize, Validate, ToSchema)]
struct GateInput {
    #[garde(skip)]
    gate: String,
}

#[kxed_runtime::procedure::query(name = "web_ssr_degrade.gate", public)]
async fn hold_at_gate(_ctx: &AppCtx, input: GateInput) -> Result<Value, AppErr> {
    let gate = match input.gate.as_str() {
        "queue" => &QUEUE_GATE,
        "config" => &CONFIG_GATE,
        other => panic!("unknown gate {other}"),
    };
    gate.entered.notify_one();
    gate.release.notified().await;
    Ok(Value::Null)
}

fn plugin(dir: &TempDir, budget: Duration) -> WebSsrPlugin {
    WebSsrPlugin::new()
        .with_dir(dir.path())
        .with_origin("https://app.test")
        .with_pool_size(1)
        .with_limits(1, budget)
        .unwrap()
}

async fn boot(budget: Duration, max_queued: usize) -> (TempDir, RunningPluginHarness, Router) {
    let dir = make_ssr_dir(SSR_JS);
    let plugin = plugin(&dir, budget).with_max_queued(max_queued).unwrap();
    let (running, router) = boot_web_ssr(plugin).await;
    (dir, running, router)
}

fn get(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

fn navigate(path: &str) -> Request<Body> {
    Request::get(path)
        .header(ACCEPT, "text/html,application/xhtml+xml")
        .body(Body::empty())
        .unwrap()
}

/// 发起一次停在 `gate` 上的渲染，等它确实占住唯一名额后返回它的句柄。
async fn hold_the_only_slot(
    router: &Router,
    gate: &'static Gate,
    name: &str,
) -> tokio::task::JoinHandle<Response> {
    let router = router.clone();
    let path = format!("/gate/{name}");
    let holder = tokio::spawn(async move { get_response(&router, get(&path)).await });
    gate.entered.notified().await;
    holder
}

#[tokio::test]
async fn a_full_renderer_queues_within_the_budget_and_rejects_past_the_queue_limit() {
    let (_dir, mut running, router) = boot(GATE_BUDGET, 1).await;
    let holder = hold_the_only_slot(&router, &QUEUE_GATE, "queue").await;

    // 名额被占住时再来两个请求：一个进唯一的排队位，一个立即 503，与谁先到无关。
    let mut waiting = [get("/"), get("/")]
        .into_iter()
        .map(|req| get_response(&router, req))
        .collect::<FuturesUnordered<_>>();
    let rejected = waiting.next().await.unwrap();
    assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);

    QUEUE_GATE.release.notify_one();
    let queued = waiting.next().await.unwrap();
    assert_eq!(queued.status(), StatusCode::OK);
    assert!(read_body_string(queued).await.contains("<p>rendered</p>"));
    assert_eq!(holder.await.unwrap().status(), StatusCode::OK);

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn max_queued_from_config_applies_and_an_out_of_range_value_fails_boot() {
    let dir = make_ssr_dir(SSR_JS);
    let mut running = PluginHarness::new()
        .config_override("web_ssr.max_queued", 0)
        .plugin(plugin(&dir, GATE_BUDGET))
        .boot_http(Router::new(), None)
        .await
        .expect("boot WebSsrPlugin");
    let router = running.http().expect("http router");
    let holder = hold_the_only_slot(&router, &CONFIG_GATE, "config").await;

    let rejected = get_response(&router, get("/")).await;
    assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
    CONFIG_GATE.release.notify_one();
    assert_eq!(holder.await.unwrap().status(), StatusCode::OK);
    running.shutdown().await.expect("shutdown");

    let too_many = u64::try_from(tokio::sync::Semaphore::MAX_PERMITS).unwrap() + 1;
    let failed = PluginHarness::new()
        .config_override("web_ssr.max_queued", too_many)
        .plugin(plugin(&dir, GATE_BUDGET))
        .boot_http(Router::new(), None)
        .await;
    let err = failed
        .err()
        .expect("out-of-range max_queued must fail boot");
    assert!(err.to_string().contains("max_queued"), "{err}");
}

#[tokio::test]
async fn failed_navigations_get_the_client_rendered_shell_and_api_calls_keep_the_error() {
    let (_dir, mut running, router) = boot(SHORT_BUDGET, 0).await;

    for (path, status) in [
        ("/spin", StatusCode::GATEWAY_TIMEOUT),
        ("/throw", StatusCode::INTERNAL_SERVER_ERROR),
    ] {
        let shell = get_response(&router, navigate(path)).await;
        assert_eq!(shell.status(), status, "{path}");
        assert_eq!(shell.headers()[CACHE_CONTROL], "no-store", "{path}");
        let body = read_body_string(shell).await;
        assert!(body.contains("<title>Test SSR</title>"), "{path}: {body}");
        assert!(!body.contains("<p>rendered</p>"), "{path}: {body}");

        let api = get_response(&router, get(path)).await;
        assert_eq!(api.status(), status, "{path}");
        assert!(
            !read_body_string(api)
                .await
                .contains("<title>Test SSR</title>"),
            "{path}"
        );
    }

    let rendered = get_response(&router, navigate("/")).await;
    assert_eq!(rendered.status(), StatusCode::OK);
    assert!(read_body_string(rendered).await.contains("<p>rendered</p>"));

    running.shutdown().await.expect("shutdown");
}
