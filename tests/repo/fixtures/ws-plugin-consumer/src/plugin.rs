use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bytes::Bytes;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginFuture, PluginReady, PluginResult, PluginShutdown,
    PluginStart,
};
use kxed_core::{AppCtx, AppErr, RequestContext, Uid, Ws, WsRoutes, RESERVED_HTTP_PATHS};
use std::sync::{Arc, Mutex};

pub const ECHO_PATH: &str = "/ws/echo";
pub const PLAIN_PATH: &str = "/ws/plain";
pub const GREETING: &str = "kxed-core";

/// 记录 plugin 实际跑过的 lifecycle 阶段，让 main 用真实顺序断言而不是猜。
#[derive(Clone, Default)]
pub struct LifecycleLog(Arc<Mutex<Vec<&'static str>>>);

impl LifecycleLog {
    fn record(&self, phase: &'static str) {
        self.0.lock().expect("lifecycle log").push(phase);
    }

    pub fn phases(&self) -> Vec<&'static str> {
        self.0.lock().expect("lifecycle log").clone()
    }
}

/// 被拒绝的注册留下错误文本，被接受的注册留下路径，两者都交给 main 断言。
#[derive(Default)]
pub struct RouteAudit {
    pub rejected: Vec<String>,
    pub accepted: Vec<String>,
}

impl RouteAudit {
    fn record(&mut self, path: &str, outcome: PluginResult) {
        match outcome {
            Ok(()) => self.accepted.push(path.to_owned()),
            Err(error) => self.rejected.push(error.to_string()),
        }
    }
}

pub struct Greeting {
    pub prefix: &'static str,
}

pub struct ChatPlugin {
    log: LifecycleLog,
}

impl ChatPlugin {
    pub fn new(log: LifecycleLog) -> Self {
        Self { log }
    }
}

impl Plugin for ChatPlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let routes = ctx.require_state::<WsRoutes>()?;
        routes.ws_with_get(ECHO_PATH, echo, upgrade_required)?;
        routes.ws(PLAIN_PATH, echo)?;

        let mut audit = RouteAudit::default();
        audit.record(ECHO_PATH, routes.ws(ECHO_PATH, echo));
        for path in RESERVED_HTTP_PATHS {
            audit.record(path, routes.ws(path, echo));
        }
        ctx.provide(audit)?;
        ctx.provide(Greeting { prefix: GREETING })?;
        self.log.record("build");
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        let log = self.log.clone();
        Box::pin(async move {
            ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
                graphs.merge_main(http_routes())
            })?;
            log.record("start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        let log = self.log.clone();
        Box::pin(async move {
            ctx.require_state::<Greeting>()?;
            log.record("ready");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        let log = self.log.clone();
        Box::pin(async move {
            log.record("shutdown");
            Ok(())
        })
    }
}

fn http_routes() -> Router {
    Router::new()
        .route("/plugin/greeting", get(greeting))
        .route("/plugin/denied", get(denied))
}

async fn greeting(ctx: AppCtx) -> Result<String, AppErr> {
    let greeting = ctx
        .state::<Greeting>()
        .ok_or_else(|| AppErr::internal("greeting state is missing"))?;
    let subject = ctx
        .identity()
        .map(|identity| identity.subject().to_owned())
        .unwrap_or_else(|| "anonymous".to_owned());
    Ok(format!("{}: {subject}", greeting.prefix))
}

async fn denied(ctx: AppCtx) -> Result<String, AppErr> {
    match ctx.identity() {
        Some(identity) => Ok(identity.subject().to_owned()),
        None => Err(AppErr::new(StatusCode::FORBIDDEN, "identity is required")),
    }
}

/// 同路径上的 HTTP GET 降级：没有升级头的普通请求走这里而不是被路由表当作缺失。
async fn upgrade_required(_request: RequestContext) -> Response {
    (
        StatusCode::UPGRADE_REQUIRED,
        "websocket upgrade is required",
    )
        .into_response()
}

#[derive(serde::Deserialize)]
struct EchoRequest {
    text: String,
}

pub async fn echo(mut socket: Ws) -> Result<(), AppErr> {
    let greeting = socket
        .app()
        .state::<Greeting>()
        .ok_or_else(|| AppErr::internal("greeting state is missing"))?;
    socket.bind(Uid(Bytes::from_static(b"fixture-user")))?;
    socket.join("lobby")?;
    while let Some(frame) = socket.recv().await? {
        let request: EchoRequest = frame.json()?;
        socket
            .send_text_wait(format!("{}: {}", greeting.prefix, request.text))
            .await?;
    }
    socket.leave("lobby")?;
    socket.unbind()?;
    socket.close()?;
    Ok(())
}
