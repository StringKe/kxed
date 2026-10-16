//! `App::policy` 与 `App::gate_before` 经真实 App 与 `AuthPlugin`：handler 里 `ctx.authorize` 的四种结论各回各自的状态码，
//! before 规则先于 Policy 生效，未登记的资源类型 500 `policy_not_registered`，受限 token 只带收窄后的权限，WebSocket 撤销之后 401。

use futures_util::{SinkExt, StreamExt};
use kxed::access::{AccessError, Decision, Grants, GuardAccess, Policy};
use kxed::app::Running;
use kxed::identity::Identity;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, AuthSessions,
    LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::Arc;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// `7` 有 `posts.*`，`9` 是 super-admin、没有任何权限，其余账户没有角色与权限。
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

struct Post {
    author: &'static str,
    hidden: bool,
}

/// 没有登记 Policy 的资源类型。
struct Draft;

/// 文章 1 属于 `7`，文章 2 也属于 `7` 但对外隐藏，其余文章不存在。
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

struct PostPolicy;

impl Policy<Post> for PostPolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, post: &Post) -> Decision {
        match action {
            "view" if post.hidden => Decision::NotFound,
            "view" => Decision::Allow,
            "update" => {
                (grants.has_permission("posts.update") && post.author == who.subject()).into()
            }
            // 判定要读的外部依赖（例如导出额度服务）不可用时的写法。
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

fn app() -> App {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_access(Staff);
    // 全站认证层放行匿名请求，401 出自 `authorize` 本身。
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

async fn token(sessions: &AuthSessions, subject: &str, abilities: &[&str]) -> String {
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

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn check(socket: &mut Client) -> String {
    socket.send(Message::Text("check".into())).await.unwrap();
    let reply = tokio::time::timeout(EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket reply in time")
        .expect("WebSocket frame")
        .expect("WebSocket read");
    reply.to_text().unwrap().to_owned()
}

fn sessions(running: &Running) -> Arc<AuthSessions> {
    let guards = running.require_state::<AuthGuards>().unwrap();
    guards.get("user").expect("default guard").clone()
}

struct Http {
    client: reqwest::Client,
    base: String,
}

impl Http {
    fn new(running: &Running) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client");
        let base = format!("http://{}", running.http_addr());
        Self { client, base }
    }

    /// 返回状态码、`content-type` 与原样的响应体字节。
    async fn raw(&self, path: &str, token: Option<&str>) -> (u16, Option<String>, Vec<u8>) {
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

    /// 返回状态码与响应体；错误响应体是 JSON，`error` 是错误码。
    async fn get(&self, path: &str, token: Option<&str>) -> (u16, String) {
        let (status, _, body) = self.raw(path, token).await;
        (status, String::from_utf8(body).expect("UTF-8 body"))
    }

    async fn code(&self, path: &str, token: Option<&str>) -> (u16, String) {
        let (status, body) = self.get(path, token).await;
        let body: serde_json::Value = serde_json::from_str(&body).expect("JSON error body");
        (
            status,
            body["error"].as_str().unwrap_or_default().to_owned(),
        )
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_policy_decision_and_the_before_gate_reach_the_http_response() {
    let running = app().start().await.expect("start");
    let sessions = sessions(&running);
    let author = token(&sessions, "7", &["*"]).await;
    let stranger = token(&sessions, "8", &["*"]).await;
    let admin = token(&sessions, "9", &["*"]).await;
    let http = Http::new(&running);
    let (author, stranger, admin) = (
        Some(author.as_str()),
        Some(stranger.as_str()),
        Some(admin.as_str()),
    );

    assert_eq!(
        http.get("/posts/1/update", author).await,
        (200, "done".to_owned())
    );
    assert_eq!(
        http.code("/posts/1/update", stranger).await,
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        http.code("/posts/2/view", author).await,
        (404, "not_found".to_owned())
    );
    // 隐藏的文章 2 与不存在的文章 3 逐字节相同，调用方无从得知文章 2 存在。
    let hidden = http.raw("/posts/2/view", author).await;
    assert_eq!(hidden, http.raw("/posts/3/view", author).await);
    assert_eq!(hidden.2, br#"{"error":"not_found","message":"not found"}"#);
    assert_eq!(
        http.code("/posts/1/export", author).await,
        (503, "authorization_unavailable".to_owned())
    );
    assert_eq!(
        http.code("/posts/1/update", None).await,
        (401, "unauthorized".to_owned())
    );

    // super-admin 不是作者也没有权限，before 规则先放行，隐藏文章与依赖故障的动作也不再交给 Policy。
    assert_eq!(http.get("/posts/1/update", admin).await.0, 200);
    assert_eq!(http.get("/posts/2/view", admin).await.0, 200);
    assert_eq!(http.get("/posts/1/export", admin).await.0, 200);

    assert_eq!(
        http.get("/can/1/update", author).await,
        (200, "true".to_owned())
    );
    assert_eq!(
        http.get("/can/1/update", stranger).await,
        (200, "false".to_owned())
    );
    assert_eq!(
        http.get("/can/2/view", author).await,
        (200, "false".to_owned())
    );
    assert_eq!(
        http.get("/can/1/update", None).await,
        (200, "false".to_owned())
    );

    // 漏登记是装配错误：super-admin 的 before 规则也不能放行它。
    for caller in [author, admin, None] {
        assert_eq!(
            http.code("/draft", caller).await,
            (500, "policy_not_registered".to_owned())
        );
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restricted_token_reaches_the_policy_with_its_narrowed_grants() {
    let running = app().start().await.expect("start");
    let sessions = sessions(&running);
    // abilities 只含 `posts.read`：作者的 `posts.*` 收窄成 `posts.read`，super-admin 的角色整个不带。
    let author = token(&sessions, "7", &["posts.read"]).await;
    let admin = token(&sessions, "9", &["posts.read"]).await;
    let http = Http::new(&running);

    for restricted in [author.as_str(), admin.as_str()] {
        assert_eq!(
            http.code("/posts/1/update", Some(restricted)).await,
            (403, "forbidden".to_owned())
        );
        assert_eq!(http.get("/posts/1/view", Some(restricted)).await.0, 200);
        assert_eq!(http.get("/posts/2/view", Some(restricted)).await.0, 404);
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_token_fails_the_next_policy_check_on_an_upgraded_socket() {
    let running = app().start().await.expect("start");
    let sessions = sessions(&running);
    let author = token(&sessions, "7", &["*"]).await;
    let mut request = format!("ws://{}/editor", running.http_addr())
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {author}");
    request
        .headers_mut()
        .insert("authorization", bearer.parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket upgrade with the token");
    assert_eq!(check(&mut socket).await, "ok");

    assert_eq!(sessions.revoke("7", RevokeScope::All).await.unwrap(), 1);
    assert_eq!(check(&mut socket).await, "401");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn a_second_policy_for_the_same_resource_type_fails_start() {
    struct Lenient;

    impl Policy<Post> for Lenient {
        async fn check(&self, _: &Identity, _: &Grants, _: &str, _: &Post) -> Decision {
            Decision::Allow
        }
    }

    let started = App::new()
        .config(crate::ephemeral::config())
        .policy::<Post>(PostPolicy)
        .policy::<Post>(Lenient)
        .start()
        .await;
    let error = match started {
        Ok(running) => {
            running.shutdown().await.expect("shutdown");
            panic!("a second Policy for Post must fail start");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("App::policy::<"), "{error}");
    assert!(error.contains("Post>"), "{error}");
}
