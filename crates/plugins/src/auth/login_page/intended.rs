//! 登录后跳回原地址：未登录浏览器 GET 登录页时按 guard 在会话中记录合法 `return_to`，登录清空匿名会话数据时保留该键，并在登录成功后由 `AuthSessions::take_intended` 一次性取出。

use crate::auth::{AuthGuards, AuthSessions};
use crate::session::{Session, SessionError};
use kxed_core::http::Method;
use kxed_core::http::extract::{Query, Request};
use kxed_core::{GuardName, RequestContext};
use serde::Deserialize;

/// 按 guard 隔离的会话键，避免不同 guard 的登录流程互相读取或覆盖回跳地址。
pub(crate) fn intended_key(guard: &GuardName) -> String {
    format!("kxed.auth.intended.{guard}")
}

#[derive(Deserialize)]
struct Back {
    return_to: Option<String>,
    prompt: Option<String>,
}

/// 身份解析后处理登录页 GET 请求：目标 guard 未登录且不携带 Bearer 凭据时按校验结果更新或清除回跳地址。
pub(crate) fn remember_on_login_page<'a>(
    guards: &'a AuthGuards,
    request: &Request,
    path: &str,
    bearer: bool,
    session: Option<&'a Session>,
) -> impl std::future::Future<Output = Result<(), SessionError>> + Send + 'a {
    // 提前从非 Sync 的 `Request<Body>` 提取参数，保证返回的 Future 满足 `Send`。
    let target = intended_target(guards, request, path, bearer, session);
    async move {
        match target {
            Some((sessions, session, return_to)) => {
                sessions.store_intended(session, return_to.as_deref()).await
            }
            None => Ok(()),
        }
    }
}

fn intended_target<'a>(
    guards: &'a AuthGuards,
    request: &Request,
    path: &str,
    bearer: bool,
    session: Option<&'a Session>,
) -> Option<(&'a AuthSessions, &'a Session, Option<String>)> {
    let session = session.filter(|_| !bearer && request.method() == Method::GET)?;
    let guard = guards.login_page_guard(path)?;
    let sessions = guards.get(guard.as_str())?;
    let back = Query::<Back>::try_from_uri(request.uri())
        .ok()
        .map(|Query(b)| b);
    let force_login = back
        .as_ref()
        .and_then(|b| b.prompt.as_deref())
        .is_some_and(|p| p.split_whitespace().any(|token| token == "login"));
    let signed_in = request
        .extensions()
        .get::<RequestContext>()
        .is_some_and(|context| context.identity_of(guard.as_str()).is_some());
    if signed_in && !force_login {
        return None;
    }
    let return_to = back.and_then(|b| b.return_to);
    Some((sessions, session, return_to))
}

impl AuthSessions {
    /// 仅在目标回跳值发生变化时写入会话，避免无 `return_to` 的匿名访问或爬虫触发无谓的会话持久化。
    async fn store_intended(
        &self,
        session: &Session,
        return_to: Option<&str>,
    ) -> Result<(), SessionError> {
        let key = intended_key(self.guard());
        let routes = self.account_route_refs();
        let accepted = return_to.and_then(|path| crate::auth::return_path(path, &routes));
        let unchanged = match (session.get_value(&key).await?, accepted) {
            (None, None) => true,
            (Some(stored), Some(path)) => stored.as_str() == Some(path),
            _ => false,
        };
        if unchanged {
            return Ok(());
        }
        match accepted {
            Some(path) => session.insert(&key, path).await?,
            None => {
                session.remove_value(&key).await?;
            }
        }
        session.save().await?;
        Ok(())
    }

    /// 登录成功后取出并删除本 guard 暂存的回跳地址；取出时再次按账户路由排除规则校验，缺失或不合法时返回 `None`。
    pub async fn take_intended(&self, session: &Session) -> Result<Option<String>, SessionError> {
        let Some(stored) = session.remove_value(&intended_key(self.guard())).await? else {
            return Ok(None);
        };
        session.save().await?;
        let routes = self.account_route_refs();
        let accepted = stored
            .as_str()
            .and_then(|path| crate::auth::return_path(path, &routes));
        Ok(accepted.map(str::to_owned))
    }

    pub(crate) fn with_account_routes(mut self, routes: Vec<String>) -> Self {
        self.account_routes = routes.into();
        self
    }

    fn account_route_refs(&self) -> Vec<&str> {
        self.account_routes.iter().map(String::as_str).collect()
    }
}
