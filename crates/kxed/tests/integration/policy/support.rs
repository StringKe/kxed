use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::auth::{
    AccessResource, ActionMeta, ActionSet, AttrValue, Authorizer, AuthzDecision, AuthzError,
    AuthzRequest, BoxFuture, DenyReason, FilterPlan, FilterRequest,
};
use kxed::net::Ws;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, AuthSessions,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio_tungstenite::tungstenite::Message;

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

pub(super) struct Post {
    id: u32,
    author: &'static str,
    hidden: bool,
}

impl AccessResource for Post {
    const ENTITY_TYPE: &'static str = "Post";

    fn resource_id(&self) -> String {
        self.id.to_string()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "author".to_owned(),
            AttrValue::String(self.author.to_owned()),
        );
        attrs.insert("hidden".to_owned(), AttrValue::Bool(self.hidden));
        attrs
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PostAction {
    View,
    Update,
    Export,
}

impl PostAction {
    pub(super) fn parse(action: &str) -> Result<Self, AppErr> {
        match action {
            "view" => Ok(Self::View),
            "update" => Ok(Self::Update),
            "export" => Ok(Self::Export),
            _ => Err(AppErr::bad_request("unknown action")),
        }
    }
}

impl ActionSet for PostAction {
    const NAMESPACE: &'static str = "Post";
    const RESOURCE_TYPE: Option<&'static str> = Some("Post");

    fn action_meta(self) -> ActionMeta {
        match self {
            Self::View => ActionMeta {
                id: "posts.view",
                namespace: Self::NAMESPACE,
                name: "View",
                resource_type: Self::RESOURCE_TYPE,
                read: true,
                write: false,
                sensitive: false,
            },
            Self::Update => ActionMeta {
                id: "posts.update",
                namespace: Self::NAMESPACE,
                name: "Update",
                resource_type: Self::RESOURCE_TYPE,
                read: false,
                write: true,
                sensitive: false,
            },
            Self::Export => ActionMeta {
                id: "posts.export",
                namespace: Self::NAMESPACE,
                name: "Export",
                resource_type: Self::RESOURCE_TYPE,
                read: true,
                write: false,
                sensitive: true,
            },
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        &[
            ActionMeta {
                id: "posts.view",
                namespace: Self::NAMESPACE,
                name: "View",
                resource_type: Self::RESOURCE_TYPE,
                read: true,
                write: false,
                sensitive: false,
            },
            ActionMeta {
                id: "posts.update",
                namespace: Self::NAMESPACE,
                name: "Update",
                resource_type: Self::RESOURCE_TYPE,
                read: false,
                write: true,
                sensitive: false,
            },
            ActionMeta {
                id: "posts.export",
                namespace: Self::NAMESPACE,
                name: "Export",
                resource_type: Self::RESOURCE_TYPE,
                read: true,
                write: false,
                sensitive: true,
            },
        ]
    }
}

/// 文章 1 属于 `7`，文章 2 属于 `7` 但对外隐藏，其余文章不存在。
fn find_post(id: u32) -> Result<Post, AppErr> {
    match id {
        1 => Ok(Post {
            id: 1,
            author: "7",
            hidden: false,
        }),
        2 => Ok(Post {
            id: 2,
            author: "7",
            hidden: true,
        }),
        _ => Err(AppErr::not_found()),
    }
}

/// `7` 有 `posts.*`，`9` 是 super-admin（无受限 token 时全局放行），其余账户无权限。
pub(super) struct PostAuthorizer;

impl Authorizer for PostAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let subject = request.principal.id();
            let unrestricted = !request.context.is_restricted_token
                || request.context.token_abilities.contains("*");
            if subject == "9" && unrestricted {
                return Ok(AuthzDecision::allow(vec!["super-admin".to_owned()], 0));
            }
            let hidden = matches!(
                request.resource_attrs.get("hidden"),
                Some(AttrValue::Bool(true))
            );
            let author = request.resource_attrs.get("author").and_then(|v| match v {
                AttrValue::String(s) => Some(s.as_str()),
                _ => None,
            });
            match request.action.as_str() {
                "posts.view" if hidden => Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                )),
                "posts.view" => Ok(AuthzDecision::allow(vec!["posts-view".to_owned()], 0)),
                "posts.update" => {
                    let scope_ok =
                        unrestricted || request.context.token_abilities.contains("posts.update");
                    if subject == "7" && author == Some("7") && scope_ok {
                        Ok(AuthzDecision::allow(vec!["posts-update".to_owned()], 0))
                    } else {
                        Ok(AuthzDecision::deny(
                            Vec::new(),
                            DenyReason::NoMatchingPermit,
                            0,
                        ))
                    }
                }
                "posts.export" => Err(AuthzError::Unavailable("export engine unavailable".into())),
                _ => Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                )),
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

async fn act(ctx: AppCtx, Path((id, action)): Path<(u32, String)>) -> Result<&'static str, AppErr> {
    let post = find_post(id)?;
    let action = PostAction::parse(&action)?;
    ctx.auth().authorize(action, &post).await?;
    Ok("done")
}

async fn can(ctx: AppCtx, Path((id, action)): Path<(u32, String)>) -> Result<String, AppErr> {
    let post = find_post(id)?;
    let action = PostAction::parse(&action)?;
    let allowed = match ctx.auth().inspect(action, &post).await {
        Ok(decision) => decision.is_allowed(),
        Err(err) if err.status() == StatusCode::UNAUTHORIZED => false,
        Err(err) => return Err(err),
    };
    Ok(allowed.to_string())
}

/// 每收一帧对文章 1 判定一次 `update`：放行回 `ok`，拒绝回状态码。
async fn editor(mut socket: Ws) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {
        let post = find_post(1)?;
        let reply = match socket
            .ctx()
            .auth()
            .authorize(PostAction::Update, &post)
            .await
        {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.status().as_u16().to_string(),
        };
        socket.send_text_wait(reply).await?;
    }
    Ok(())
}

pub(super) fn app() -> App {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_authorizer(Arc::new(PostAuthorizer));
    // 全站认证层放行匿名请求，使 401 来自 `authorize` 本身。
    let config = crate::ephemeral::config()
        .with_override("auth.default_policy", kxed::serde_json::json!("anonymous"))
        .unwrap();
    App::new().config(config).plugin(auth).routes(|router| {
        router
            .get("/posts/{id}/{action}", act)
            .get("/can/{id}/{action}", can)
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
