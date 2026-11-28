use super::support::{config_values, text, IO_LIMIT, SECURED_OVERRIDES};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::http::{get, post};
use kxed::plugins::auth::{AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use kxed::plugins::authz::AuthorizationPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::serde_json::json;
use kxed::{App, AppCtx, AppErr};
use kxed_bench::authz;
use kxed_bench::http::{KeepAlive, CAPACITY_REQUEST};
use std::net::SocketAddr;
use std::sync::Arc;

const LOGIN_REQUEST: &[u8] = b"POST /login HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nContent-Length: 0\r\n\r\n";

/// kxed 模式每个请求经 cookie session 读取、认证记录复查与路径授权；jwt 模式换成无状态 bearer 验签，plain 模式不装鉴权，secured 模式在 kxed 之外再装 `SecurityPlugin`，之差分别是有状态会话、鉴权链与安全层的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let mut overrides = authz::overrides(mode == "jwt");
    let mut app = App::new();
    match mode.as_str() {
        "kxed" | "secured" => {
            overrides.extend([
                ("auth.anonymous_paths", json!(["/login"])),
                ("authorization.public_paths", json!(["/login"])),
                ("auth.stateful.max_sessions_per_subject", json!(1024)),
            ]);
            if mode == "secured" {
                overrides.extend(
                    SECURED_OVERRIDES
                        .iter()
                        .map(|(key, value)| (*key, json!(value))),
                );
                app = app.plugin(SecurityPlugin::new());
            }
            let store = Arc::new(MemoryAuthStore::new(4096).map_err(text)?);
            app = app
                .plugin(SessionPlugin::new())
                .plugin(
                    AuthPlugin::new()
                        .with_store(store, Arc::new(authz::Accounts))
                        .with_sessions(),
                )
                .plugin(AuthorizationPlugin::new());
        }
        "jwt" => {
            app = app
                .plugin(AuthPlugin::new())
                .plugin(AuthorizationPlugin::new())
        }
        "plain" => overrides.clear(),
        other => return Err(format!("S4 has no mode {other}")),
    }
    let running = app
        .config(config_values(&overrides)?)
        .routes(|routes| {
            routes.route("/capacity", get(|| async { "ok" }));
            routes.route("/login", post(login));
        })
        .start()
        .await
        .map_err(text)?;
    let addr = running.http_addr();
    let bearer = Arc::new(authz::bearer_capacity_request()?);
    let stop: StopFuture = Box::pin(async move { running.shutdown().await.map_err(text) });
    Ok(Target::new(
        move || {
            let mode = mode.clone();
            let bearer = bearer.clone();
            Box::pin(async move {
                Ok(Box::new(Request::connect(addr, &mode, &bearer).await?) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

async fn login(ctx: AppCtx, session: Session) -> Result<&'static str, AppErr> {
    let auth = ctx
        .state::<AuthSessions>()
        .ok_or("AuthSessions is not installed")?;
    auth.login(
        &session,
        AuthPrincipal::new(authz::SUBJECT),
        LoginOptions::default(),
    )
    .await?;
    Ok("ok")
}

struct Request {
    connection: KeepAlive,
    request: Vec<u8>,
}

impl Request {
    async fn connect(addr: SocketAddr, mode: &str, bearer: &[u8]) -> Result<Self, String> {
        let mut connection = KeepAlive::connect(addr).await?;
        let request = match mode {
            "kxed" | "secured" => {
                let cookie = connection
                    .round_trip_cookie(LOGIN_REQUEST)
                    .await
                    .map_err(|error| format!("login: {error}"))?;
                format!("GET /capacity HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nCookie: {cookie}\r\n\r\n").into_bytes()
            }
            "jwt" => bearer.to_vec(),
            _ => CAPACITY_REQUEST.to_vec(),
        };
        Ok(Self {
            connection,
            request,
        })
    }
}

impl Client for Request {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            tokio::time::timeout(IO_LIMIT, self.connection.round_trip(&self.request))
                .await
                .map_err(|_| "HTTP request timed out".to_string())??;
            Ok(Outcome::Accepted)
        })
    }
}
