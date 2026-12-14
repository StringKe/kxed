//! 远程 kxed、本机嵌入 kxed 与 `Desktop` 的装配。远程把 `Authorization: Bearer <subject>` 当登录身份，真实部署由认证 plugin 完成同一件事；`hide_local` 让远程描述里没有 `test.local.` 的名字，模拟只在桌面存在的 procedure。

use axum::body::Body;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, Identity, RequestContext};
use kxed_runtime::procedure::ProcedurePlugin;
use kxed_tauri::{Desktop, DesktopOptions, Keychain, SnapshotPlugin, Source};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MAIN: Source<'static> = Source {
    label: "main",
    origin: "tauri://localhost",
};

pub fn guard() -> GuardName {
    GuardName::new("user").unwrap()
}

/// 远端观测与会话开关：`revoked` 置位后拒绝全部 Bearer 身份（模拟远端撤销会话），其余三项统计收到的 `session.current`、`_describe` 与 `test.logout` 请求数。
#[derive(Clone, Default)]
pub struct Probe {
    pub revoked: Arc<AtomicBool>,
    pub currents: Arc<AtomicU64>,
    pub describes: Arc<AtomicU64>,
    pub logouts: Arc<AtomicU64>,
}

impl Probe {
    pub fn currents(&self) -> u64 {
        self.currents.load(Ordering::SeqCst)
    }

    pub fn describes(&self) -> u64 {
        self.describes.load(Ordering::SeqCst)
    }

    pub fn logouts(&self) -> u64 {
        self.logouts.load(Ordering::SeqCst)
    }
}

pub async fn remote(hide_local: bool) -> (RunningPluginHarness, String) {
    remote_probed(hide_local, Probe::default()).await
}

pub async fn remote_probed(hide_local: bool, probe: Probe) -> (RunningPluginHarness, String) {
    let running = PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let app = running.app_state();
    let http = running.http().unwrap().layer(axum::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let app = app.clone();
            let probe = probe.clone();
            async move {
                match request.uri().path() {
                    "/_rpc/session.current" => probe.currents.fetch_add(1, Ordering::SeqCst),
                    "/_rpc/_describe" => probe.describes.fetch_add(1, Ordering::SeqCst),
                    _ => 0,
                };
                let bearer = request
                    .headers()
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.strip_prefix("Bearer "))
                    .map(str::to_owned)
                    .filter(|_| !probe.revoked.load(Ordering::SeqCst));
                if let Some(subject) = bearer {
                    let context = RequestContext::new("remote", app);
                    context
                        .set_identity(Arc::new(
                            Identity::new(guard(), subject.as_str(), "session").unwrap(),
                        ))
                        .unwrap();
                    request.extensions_mut().insert(context);
                }
                let path = request.uri().path();
                let describe = path == "/_rpc/_describe";
                let logout = path == "/_rpc/test.logout";
                let response = next.run(request).await;
                if logout && response.status().is_success() {
                    probe.logouts.fetch_add(1, Ordering::SeqCst);
                }
                if hide_local && describe {
                    without_local(response).await
                } else {
                    response
                }
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, http).await.unwrap() });
    (running, address)
}

async fn without_local(response: Response) -> Response {
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let mut document: Value = serde_json::from_slice(&bytes).unwrap();
    if let Some(listed) = document["procedures"].as_array_mut() {
        listed.retain(|entry| {
            !entry["name"]
                .as_str()
                .unwrap_or_default()
                .starts_with("test.local.")
        });
    }
    let mut response =
        Response::from_parts(parts, Body::from(serde_json::to_vec(&document).unwrap()));
    response.headers_mut().remove("content-length");
    response
}

pub struct Local {
    pub remote: Option<String>,
    pub prefixes: Vec<&'static str>,
    pub trust: bool,
    pub idle: Option<Duration>,
}

impl Local {
    pub fn only() -> Self {
        Self {
            remote: None,
            prefixes: Vec::new(),
            trust: false,
            idle: None,
        }
    }

    pub fn mixed(remote: &str) -> Self {
        Self {
            remote: Some(remote.to_owned()),
            prefixes: vec!["test.local."],
            trust: true,
            idle: None,
        }
    }

    pub fn remote_only(remote: &str) -> Self {
        Self {
            remote: Some(remote.to_owned()),
            prefixes: Vec::new(),
            trust: true,
            idle: None,
        }
    }

    pub async fn boot(self) -> RunningPluginHarness {
        let mut harness = PluginHarness::new();
        if let Some(remote) = &self.remote {
            let mut snapshot = SnapshotPlugin::new();
            if self.trust {
                snapshot = snapshot.trust_guard(guard());
            }
            if let Some(idle) = self.idle {
                snapshot = snapshot.idle_timeout(idle);
            }
            harness = harness
                .config_override("rpc.remote", remote.as_str())
                .config_override("rpc.local", serde_json::json!(self.prefixes))
                .plugin(snapshot);
        }
        harness
            .plugin(ProcedurePlugin::new())
            .boot_http(Router::new(), Some(socket_graph()))
            .await
            .unwrap()
    }
}

/// WebSocket 图上的探针，代表 `/_livecell`：证明页面句柄的中间件同样套在这张图上。
fn socket_graph() -> Router {
    async fn whoami(ctx: kxed_core::AppCtx) -> String {
        match ctx.require_identity().await {
            Ok(identity) => identity.subject().to_owned(),
            Err(_) => "anonymous".to_owned(),
        }
    }
    Router::new().route("/_livecell/whoami", axum::routing::get(whoami))
}

pub fn keychain() -> Keychain {
    Keychain::with_store(keyring_core::mock::Store::new().unwrap(), "dev.kxed.test")
}

pub fn desktop(running: &RunningPluginHarness, keychain: &Keychain) -> Desktop {
    let options = DesktopOptions::new()
        .login("test.login")
        .logout("test.logout");
    Desktop::new(running.app(), keychain.clone(), options).unwrap()
}

/// 非流式调用，与 `invoke` 的 resolve 与 reject 相同。
pub async fn call(desktop: &Desktop, name: &str, input: Value) -> Result<Value, Value> {
    call_as(desktop, name, input, "value").await
}

/// 同一时刻有多个非流式调用在途时各用自己的 `call_id`，取消按它找到调用。
pub async fn call_as(
    desktop: &Desktop,
    name: &str,
    input: Value,
    call_id: &str,
) -> Result<Value, Value> {
    desktop
        .run(&MAIN, name, input, call_id, None, None::<fn(Value) -> bool>)
        .await
}

pub async fn sign_in(desktop: &Desktop, subject: &str) {
    call(desktop, "test.login", json!({ "subject": subject }))
        .await
        .unwrap();
}

pub async fn whoami(desktop: &Desktop) -> Result<Value, Value> {
    call(desktop, "test.local.whoami", Value::Null).await
}

/// 本机快照已过 `idle_timeout`：需要身份的本机调用返回 401 `authentication_expired`。
pub async fn expired(desktop: &Desktop) -> bool {
    whoami(desktop)
        .await
        .err()
        .is_some_and(|error| code(&error) == (401, "authentication_expired"))
}

pub type Frames = Arc<Mutex<Vec<Value>>>;

/// 流式调用：帧按到达顺序收进 `Frames`，`call_id` 用于取消与确认。
pub async fn stream(
    desktop: &Desktop,
    name: &str,
    call_id: &str,
    frames: &Frames,
) -> Result<Value, Value> {
    let sink = {
        let frames = frames.clone();
        move |frame: Value| {
            frames.lock().unwrap().push(frame);
            true
        }
    };
    desktop
        .run(&MAIN, name, Value::Null, call_id, None, Some(sink))
        .await
}

pub fn kinds(frames: &Frames) -> Vec<String> {
    frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| frame["kind"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// 轮询到条件成立；`EVENT_LIMIT` 内不成立就失败。
pub async fn until(mut ready: impl AsyncFnMut() -> bool) {
    let polled = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    assert!(
        polled.is_ok(),
        "the condition did not hold within EVENT_LIMIT"
    );
}

const POLL: Duration = Duration::from_millis(5);

pub fn code(rejection: &Value) -> (u64, &str) {
    (
        rejection["status"].as_u64().unwrap_or_default(),
        rejection["error"].as_str().unwrap_or_default(),
    )
}
