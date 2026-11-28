use futures_util::{SinkExt, StreamExt};
use kxed::access::{AccessError, Decision, Grants, GuardAccess, Policy};
use kxed::app::Running;
use kxed::identity::Identity;
use kxed::net::Ws;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, AuthSessions,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::Arc;
use tokio_tungstenite::tungstenite::Message;

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// `7` 有 `posts.*`，`9` 是 super-admin 且无具体权限，其余账户无角色与权限。
struct Staff;

impl GuardAccess for Staff {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        match identity.subject() {
            "7" => Ok(Grants::permissions_only(["posts.*"])?),
            "9" => Ok(Grants::roles_only(["super-admin"])?),
            _ => Ok(Grants::default()),
        }
    }
}

pub(super) struct Post {
    author: &'static str,
    hidden: bool,
}

/// 未登记 Policy 的资源类型。
struct Draft;

/// 文章 1 属于 `7`，文章 2 属于 `7` 但对外隐藏，其余文章不存在。
fn find_post(id: u32) -> Result<Post, AppErr> {
    match id {
        1 => Ok(Post {
            author: "7",
            hidden: false,
        }),
        2 => Ok(Post {
            author: "7",
            hidden: true,
        }),
        _ => Err(AppErr::not_found()),
    }
}

pub(super) struct PostPolicy;

impl Policy<Post> for PostPolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, post: &Post) -> Decision {
        match action {
            "view" if post.hidden => Decision::NotFound,
            "view" => Decision::Allow,
            "update" => {
                (grants.has_permission("posts.update") && post.author == who.subject()).into()
            }
            "export" => Decision::Unavailable,
            _ => Decision::Deny,
        }
    }
}

async fn act(ctx: AppCtx, Path((id, action)): Path<(u32, String)>) -> Result<&'static str, AppErr> {
    let post = find_post(id)?;
    ctx.authorize(&action, &post).await?;
    Ok("done")
}

async fn can(ctx: AppCtx, Path((id, action)): Path<(u32, String)>) -> Result<String, AppErr> {
    let post = find_post(id)?;
    Ok(ctx.can(&action, &post).await?.to_string())
}

async fn draft(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.authorize("view", &Draft).await?;
    Ok("done")
}

/// 每收一帧对文章 1 判定一次 `update`：放行回 `ok`，拒绝回状态码。
async fn editor(mut socket: Ws) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {
        let post = find_post(1)?;
        let reply = match socket.authorize("update", &post).await {
            Ok(()) => "ok".to_owned(),
            Err(error) => error.status().as_u16().to_string(),
        };
        socket.send_text_wait(reply).await?;
    }
    Ok(())
}

pub(super) fn app() -> App {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_access(Staff);
    // 全站认证层放行匿名请求，使 401 来自 `authorize` 本身。
    let config = crate::ephemeral::config()
        .with_override("auth.default_policy", kxed::serde_json::json!("anonymous"))
        .unwrap();
    App::new()
        .config(config)
        .plugin(auth)
        .policy::<Post>(PostPolicy)
        .gate_before(|_, grants| grants.has_role("super-admin").then_some(Decision::Allow))
        .routes(|router| {
            router
                .get("/posts/{id}/{action}", act)
                .get("/can/{id}/{action}", can)
                .get("/draft", draft)
                .ws("/editor", editor);
        })
}

pub(super) async fn token(sessions: &AuthSessions, subject: &str, abilities: &[&str]) -> String {
    let options = LoginOptions {
        abilities: abilities
            .iter()
            .map(|ability| (*ability).to_owned())
            .collect(),
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new(subject), options)
        .await
        .unwrap();
    issued.token.expose_secret().to_owned()
}

pub(super) type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) async fn check(socket: &mut Client) -> String {
    socket.send(Message::Text("check".into())).await.unwrap();
    let reply = tokio::time::timeout(EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket reply in time")
        .expect("WebSocket frame")
        .expect("WebSocket read");
    reply.to_text().unwrap().to_owned()
}

pub(super) fn sessions(running: &Running) -> Arc<AuthSessions> {
    let guards = running.require_state::<AuthGuards>().unwrap();
    guards.get("user").expect("default guard").clone()
}

pub(super) struct Http {
    client: reqwest::Client,
    base: String,
}

impl Http {
    pub(super) fn new(running: &Running) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client");
        let base = format!("http://{}", running.http_addr());
        Self { client, base }
    }

    pub(super) async fn raw(
        &self,
        path: &str,
        token: Option<&str>,
    ) -> (u16, Option<String>, Vec<u8>) {
        let request = self.client.get(format!("{}{path}", self.base));
        let request = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        let response = request.send().await.expect("response");
        let status = response.status().as_u16();
        let content_type = response.headers().get("content-type");
        let content_type = content_type.map(|value| value.to_str().unwrap().to_owned());
        let body = response.bytes().await.expect("body");
        (status, content_type, body.to_vec())
    }

    pub(super) async fn get(&self, path: &str, token: Option<&str>) -> (u16, String) {
        let (status, _, body) = self.raw(path, token).await;
        (status, String::from_utf8(body).expect("UTF-8 body"))
    }

    pub(super) async fn code(&self, path: &str, token: Option<&str>) -> (u16, String) {
        let (status, body) = self.get(path, token).await;
        let body: serde_json::Value = serde_json::from_str(&body).expect("JSON error body");
        (
            status,
            body["error"].as_str().unwrap_or_default().to_owned(),
        )
    }
}
