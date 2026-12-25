//! `client` feature 的放置：配置了 `rpc.remote` 时，`rpc.local` 前缀下的名字在本机执行，其余带本机保管的 token 转发远程，`/_rpc` 与 `ctx.call` 结论相同，页面 cookie 里的身份不被采信。

use crate::support::{as_user, guard, post, spawn_http, sse_frames};
use kxed_core::http::middleware::{Next, from_fn};
use kxed_core::http::response::Json;
use kxed_core::http::router::{Router, get as http_get, post as http_post};
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, Identity, RequestContext, SecretString};
use kxed_runtime::procedure::{
    AppCtxProcedures, Placement, ProcedurePlugin, RpcConfig, RpcRouter, Streamed, query,
    subscription,
};
use std::sync::Arc;

/// 执行进程的标记：结果说明函数体在哪个进程里跑。
pub struct Side(&'static str);

fn running_on(ctx: &AppCtx) -> String {
    ctx.state::<Side>()
        .map_or("unknown", |marker| marker.0)
        .to_owned()
}

#[query(name = "test.local.side")]
async fn local_side(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(running_on(ctx))
}

#[query(name = "test.side")]
async fn side(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(running_on(ctx))
}

#[subscription(name = "test.local.never")]
async fn never(_ctx: &AppCtx) -> Result<Streamed<u8>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

async fn snapshot_side(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(running_on(ctx))
}

#[subscription(name = "test.snapshot", snapshot = snapshot_side)]
async fn snapshot_stream(_ctx: &AppCtx) -> Result<Streamed<String>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

/// 远程 kxed：`Authorization: Bearer <subject>` 就是登录身份，真实部署由认证 plugin 完成同一件事。
async fn remote() -> (RunningPluginHarness, String) {
    let running = PluginHarness::new()
        .state(Side("remote"))
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let app = running.app_state();
    let http = running
        .http()
        .unwrap()
        .layer(from_fn(move |mut request: Request, next: Next| {
            let app = app.clone();
            async move {
                let bearer = request
                    .headers()
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.strip_prefix("Bearer "))
                    .map(str::to_owned);
                if let Some(subject) = bearer {
                    let context = RequestContext::new("remote", app);
                    context
                        .set_identity(Arc::new(
                            Identity::new(guard(), subject.as_str(), "session").unwrap(),
                        ))
                        .unwrap();
                    request.extensions_mut().insert(context);
                }
                next.run(request).await
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let _server = spawn_http(listener, http);
    (running, address)
}

async fn local(remote: &str) -> RunningPluginHarness {
    PluginHarness::new()
        .state(Side("local"))
        .config_override("rpc.remote", remote)
        .config_override("rpc.local", serde_json::json!(["test.local."]))
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap()
}

fn signed_in(running: &RunningPluginHarness, subject: &str) -> Arc<RpcRouter> {
    let router = running
        .state::<RpcRouter>()
        .expect("rpc.remote publishes the router");
    router.set_token(Some(SecretString::from(subject.to_owned())));
    router
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_names_are_forwarded_with_the_router_token_and_local_names_stay() {
    let (mut far, address) = remote().await;
    let mut near = local(&address).await;
    let router = signed_in(&near, "ann");
    assert_eq!(router.placement("test.side"), Placement::Remote);
    assert_eq!(router.placement("test.local.side"), Placement::Local);
    assert_eq!(
        router.placement("test.internal"),
        Placement::Local,
        "internal procedures never leave the process"
    );
    let config = near.app().config::<RpcConfig>().unwrap();
    assert!(
        !config.is_local("test.side") && config.is_local("test.local.side"),
        "`rpc list` reads the same table"
    );

    let page = as_user(near.http().unwrap(), near.app_state(), "mallory");
    let (status, _, body) = post(&page, "test.whoami", &[], "null").await;
    assert_eq!(
        (status.as_u16(), body.as_str()),
        (200, "\"ann\""),
        "the cookie subject is not trusted for a remote call"
    );
    let (_, _, body) = post(&page, "test.side", &[], "null").await;
    assert_eq!(body, "\"remote\"");
    let (_, _, body) = post(&page, "test.local.side", &[], "null").await;
    assert_eq!(body, "\"local\"");

    let typed = near.app().call(side, ()).await.unwrap();
    assert_eq!(typed, "remote", "ctx.call follows the same placement table");
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forwarded_stream_keeps_its_frames() {
    let (mut far, address) = remote().await;
    let mut near = local(&address).await;
    signed_in(&near, "ann");
    let page = as_user(near.http().unwrap(), near.app_state(), "ann");
    let (status, _, body) =
        tokio::time::timeout(EVENT_LIMIT, post(&page, "test.ticks", &[], "null"))
            .await
            .expect("the stream finishes");
    assert_eq!(status.as_u16(), 200, "{body}");
    let frames = sse_frames(&body);
    assert_eq!(frames.len(), 4);
    for (n, (kind, data)) in frames[..3].iter().enumerate() {
        assert_eq!(kind, "item");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(data).unwrap(),
            serde_json::json!({"kind": "item", "payload": {"n": n}}),
            "{body}"
        );
    }
    assert_eq!(frames[3].0, "done");
    assert!(!body.lines().any(|line| line.starts_with("id:")), "{body}");
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_upstream_reads_the_snapshot_for_a_forwarded_subscription() {
    let (mut far, address) = remote().await;
    let mut near = local(&address).await;
    signed_in(&near, "ann");
    let page = as_user(near.http().unwrap(), near.app_state(), "ann");
    let (status, _, body) =
        tokio::time::timeout(EVENT_LIMIT, post(&page, "test.snapshot", &[], "null"))
            .await
            .expect("snapshot followed by done");
    assert_eq!(status, 200, "{body}");
    let frames = sse_frames(&body);
    assert_eq!(frames.len(), 2, "{body}");
    assert_eq!(frames[0].0, "item");
    let item = serde_json::from_str::<serde_json::Value>(&frames[0].1).unwrap();
    assert_eq!(
        item,
        serde_json::json!({"kind": "item", "payload": "remote"})
    );
    assert_eq!(frames[1].0, "done");
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

async fn forwarded_ticks(remote: Router) -> (StatusCode, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = spawn_http(listener, remote);
    let mut near = local(&address).await;
    signed_in(&near, "ann");
    let page = as_user(near.http().unwrap(), near.app_state(), "ann");
    let (status, _, body) =
        tokio::time::timeout(EVENT_LIMIT, post(&page, "test.ticks", &[], "null"))
            .await
            .expect("the malformed response ends the stream");
    near.shutdown().await.unwrap();
    server.abort();
    (status, body)
}

#[tokio::test]
async fn a_forwarded_sse_item_keeps_the_upstream_cursor_and_reports_a_malformed_successor() {
    let remote = Router::new().route(
        "/_rpc/test.ticks",
        http_post(|| async {
            let stream = concat!(
                "event: item\r\nid: room_1:42\r\n",
                "data: {\"kind\":\"item\",\"payload\":{\"n\":42},\"epoch\":\"room_1\",\"seq\":42}\r\n\r\n",
                "event: item\ndata: {\"kind\":\"item\"}\n\n",
                "event: done\ndata: {\"kind\":\"done\"}\n\n"
            );
            ([("content-type", "text/event-stream")], stream)
        }),
    );
    let (status, body) = forwarded_ticks(remote).await;
    assert_eq!(status, 200, "{body}");
    let frames = sse_frames(&body);
    assert_eq!(frames.len(), 2, "{body}");
    assert_eq!(frames[0].0, "item");
    let first = serde_json::from_str::<serde_json::Value>(&frames[0].1).unwrap();
    assert_eq!(first["payload"], serde_json::json!({"n": 42}));
    assert_eq!(first["seq"], 42);
    assert_eq!(first["epoch"], "room_1");
    assert!(
        body.lines()
            .any(|line| line == "id: room_1:42" || line == "id:room_1:42"),
        "{body}"
    );
    assert_eq!(frames[1].0, "error");
    let last = serde_json::from_str::<serde_json::Value>(&frames[1].1).unwrap();
    assert_eq!(last["payload"]["status"], 502);
    assert_eq!(last["payload"]["error"], "rpc_remote_mismatch");
}

#[tokio::test]
async fn a_forwarded_subscription_refuses_a_json_value_instead_of_a_stream() {
    let remote = Router::new().route(
        "/_rpc/test.ticks",
        http_post(|| async { Json(serde_json::json!({"n": 42})) }),
    );
    let (status, body) = forwarded_ticks(remote).await;
    assert_eq!(status, 502, "{body}");
    let error = serde_json::from_str::<serde_json::Value>(&body).unwrap();
    assert_eq!(error["error"], "rpc_remote_mismatch");
}

#[tokio::test]
async fn an_unreachable_remote_fails_at_once_with_offline() {
    let mut near = local("http://127.0.0.1:1").await;
    let error = near.app().call(side, ()).await.unwrap_err();
    assert_eq!(
        (error.status().as_u16(), error.code()),
        (503, Some("unavailable"))
    );
    assert_eq!(error.detail("reason"), Some("offline"));
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_name_the_remote_also_serves_is_reported_after_sign_in() {
    let (mut far, address) = remote().await;
    let mut near = local(&address).await;
    let router = signed_in(&near, "ann");
    let problems = router.verify_remote().await.unwrap_err();
    assert!(
        problems.contains("`test.local.side` runs locally"),
        "{problems}"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

/// 远程描述只列 `test.local.` 以外的一个名字：其余既不在本机前缀下、远程也没有的名字是误链接，全部点名。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn names_neither_local_nor_on_the_remote_are_all_reported_as_mislinked() {
    let describe = Router::new().route(
        "/_rpc/_describe",
        http_get(|| async {
            Json(serde_json::json!({
                "api_version": 1,
                "procedures": [{ "name": "test.side" }]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let _server = spawn_http(listener, describe);
    let mut near = local(&address).await;
    let router = signed_in(&near, "ann");
    let problems = router.verify_remote().await.unwrap_err();
    for name in ["test.whoami", "test.echo", "test.ticks"] {
        assert!(
            problems.contains(&format!(
                "`{name}` is linked into this binary, matches no rpc.local prefix and the remote does not have it"
            )),
            "{name}: {problems}"
        );
    }
    assert!(!problems.contains("`test.side`"), "{problems}");
    assert!(
        !problems.contains("`test.local.side`"),
        "local names are not mislinked: {problems}"
    );
    near.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_local_prefix_that_matches_nothing_stops_the_start() {
    let started = PluginHarness::new()
        .config_override("rpc.remote", "http://127.0.0.1:1")
        .config_override("rpc.local", serde_json::json!(["fs."]))
        .plugin(ProcedurePlugin::new())
        .boot()
        .await;
    let error = started.err().expect("the start fails");
    assert!(error.is_configuration(), "{error}");
    let kxed_core::testing::PluginHarnessError::Plugin(plugin_error) = &error else {
        panic!("the start fails in a plugin: {error}");
    };
    let rejected = plugin_error
        .app_err()
        .expect("the start carries placement_conflict");
    assert_eq!(rejected.code(), Some("rpc_placement_conflict"));
    assert_eq!(rejected.status(), 500);
    let text = error.to_string();
    assert!(
        text.contains(
            "rpc_placement_conflict: rpc.local prefix `fs.` matches no registered procedure"
        ),
        "{text}"
    );
}
